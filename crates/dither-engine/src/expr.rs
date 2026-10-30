//! Parameter expressions in Rhai (§6.3): `t`, `frame`, `fps`, `param("node.param")`, the constants
//! `PI`, `TAU` and `E`, and math functions.
//!
//! The sandbox has no I/O, no modules, no clock, no `eval` and no `print`, and stops a script after
//! [`MAX_OPERATIONS`] steps. Transcendental functions come from `libm`, so a script gives the same
//! bits on every platform (only the `**` operator uses the platform's `powf`; `pow` does not).
//! Compiled scripts are cached by their source.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dither_graph::node::{ExprVars, Expressions};
use rhai::packages::{ArithmeticPackage, BasicArrayPackage, LogicPackage, Package};
use rhai::{AST, Array, CallFnOptions, Dynamic, EvalAltResult, FLOAT, INT, Map, NativeCallContext, Scope};
use serde_json::{Value as Json, json};

/// The most steps a script may take before it is stopped.
pub const MAX_OPERATIONS: u64 = 100_000;
/// Compiled scripts kept; the cache empties when it fills.
const MAX_COMPILED: usize = 1024;
const ENTRY: &str = "__dither_expr";

type Fallible<T> = Result<T, Box<EvalAltResult>>;

struct Compiled {
    ast: AST,
    /// The literal paths the script passes to `param`, resolved before it runs.
    params: Vec<String>,
}

/// The engine's [`Expressions`]: Rhai with the sandbox above.
pub struct Rhai {
    engine: rhai::Engine,
    compiled: Mutex<HashMap<String, Result<Arc<Compiled>, String>>>,
}

impl Default for Rhai {
    fn default() -> Self {
        Self::new()
    }
}

fn number(v: &Dynamic) -> Fallible<f64> {
    v.as_float()
        .or_else(|_| v.as_int().map(|i| i as f64))
        .map_err(|t| format!("expected a number, not {t}").into())
}

impl Rhai {
    pub fn new() -> Self {
        let mut engine = rhai::Engine::new_raw();
        engine
            .register_global_module(ArithmeticPackage::new().as_shared_module())
            .register_global_module(LogicPackage::new().as_shared_module())
            .register_global_module(BasicArrayPackage::new().as_shared_module())
            .set_max_operations(MAX_OPERATIONS)
            .set_max_call_levels(16)
            .set_max_expr_depths(64, 32)
            .set_max_string_size(4096)
            .set_max_array_size(4096)
            .set_max_map_size(256)
            .set_strict_variables(true)
            .disable_symbol("eval")
            .on_print(|_| {})
            .on_debug(|_, _, _| {});

        macro_rules! unary {
            ($($name:literal => $f:expr),* $(,)?) => {$(
                engine.register_fn($name, |x: Dynamic| -> Fallible<FLOAT> { Ok($f(number(&x)?)) });
            )*};
        }
        macro_rules! binary {
            ($($name:literal => $f:expr),* $(,)?) => {$(
                engine.register_fn($name, |a: Dynamic, b: Dynamic| -> Fallible<FLOAT> {
                    Ok($f(number(&a)?, number(&b)?))
                });
            )*};
        }
        unary! {
            "sin" => libm::sin, "cos" => libm::cos, "tan" => libm::tan,
            "asin" => libm::asin, "acos" => libm::acos, "atan" => libm::atan,
            "sinh" => libm::sinh, "cosh" => libm::cosh, "tanh" => libm::tanh,
            "exp" => libm::exp, "ln" => libm::log, "log10" => libm::log10, "log2" => libm::log2,
            "sqrt" => libm::sqrt, "cbrt" => libm::cbrt,
            "floor" => libm::floor, "ceil" => libm::ceil, "round" => libm::round, "trunc" => libm::trunc,
            "fract" => |x: f64| x - libm::floor(x),
            "to_float" => |x: f64| x,
            "radians" => |x: f64| x.to_radians(),
            "degrees" => |x: f64| x.to_degrees(),
        }
        binary! {
            "atan2" => libm::atan2, "pow" => libm::pow, "hypot" => libm::hypot, "fmod" => libm::fmod,
            "log" => |x: f64, base: f64| libm::log(x) / libm::log(base),
            "min" => f64::min, "max" => f64::max,
            "step" => |edge: f64, x: f64| if x < edge { 0.0 } else { 1.0 },
        }
        engine.register_fn("abs", |x: Dynamic| -> Fallible<Dynamic> {
            match x.as_int() {
                Ok(i) => Ok(Dynamic::from_int(i.saturating_abs())),
                Err(_) => Ok(Dynamic::from_float(number(&x)?.abs())),
            }
        });
        engine.register_fn("to_int", |x: Dynamic| -> Fallible<INT> {
            Ok(libm::trunc(number(&x)?) as INT)
        });
        engine.register_fn("clamp", |x: Dynamic, lo: Dynamic, hi: Dynamic| -> Fallible<FLOAT> {
            let (x, lo, hi) = (number(&x)?, number(&lo)?, number(&hi)?);
            Ok(x.max(lo).min(hi))
        });
        engine.register_fn("lerp", |a: Dynamic, b: Dynamic, t: Dynamic| -> Fallible<FLOAT> {
            let (a, b, t) = (number(&a)?, number(&b)?, number(&t)?);
            Ok((b - a).mul_add(t, a))
        });
        engine.register_fn(
            "smoothstep",
            |e0: Dynamic, e1: Dynamic, x: Dynamic| -> Fallible<FLOAT> {
                let (e0, e1, x) = (number(&e0)?, number(&e1)?, number(&x)?);
                let span = e1 - e0;
                let t = if span == 0.0 {
                    f64::from(u8::from(x >= e1))
                } else {
                    ((x - e0) / span).clamp(0.0, 1.0)
                };
                Ok(t * t * (3.0 - 2.0 * t))
            },
        );
        engine.register_fn("param", |cx: NativeCallContext, path: &str| -> Fallible<Dynamic> {
            let values = cx.tag().and_then(|t| t.read_lock::<Map>());
            match values.as_ref().and_then(|v| v.get(path)) {
                Some(value) => Ok(value.clone()),
                None if path.split_once('.').is_none() => Err(format!("param({path:?}): use \"node.param\"").into()),
                None => Err(format!("param({path:?}): no constant or keyframed parameter there; the path must be written out as a string").into()),
            }
        });
        Self {
            engine,
            compiled: Mutex::new(HashMap::new()),
        }
    }

    fn compile(&self, source: &str) -> Result<Arc<Compiled>, String> {
        let mut cache = self.compiled.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.get(source) {
            return hit.clone();
        }
        // The body becomes a function so that `param` can reach the values resolved for this run
        // through the call's tag. Kept on one line so error positions stay on the user's lines.
        let wrapped = format!("fn {ENTRY}(t, frame, fps, PI, TAU, E) {{ {source}\n}}");
        let compiled = self
            .engine
            .compile(&wrapped)
            .map(|ast| {
                Arc::new(Compiled {
                    ast,
                    params: literal_params(source),
                })
            })
            .map_err(|e| e.to_string());
        if cache.len() >= MAX_COMPILED {
            cache.clear();
        }
        cache.insert(source.to_owned(), compiled.clone());
        compiled
    }
}

impl Expressions for Rhai {
    fn eval(&self, source: &str, vars: &ExprVars<'_>) -> Result<Json, String> {
        let compiled = self.compile(source)?;
        let mut values = Map::new();
        for path in &compiled.params {
            if let Some(value) = (vars.param)(path) {
                values.insert(path.as_str().into(), dynamic(&value));
            }
        }
        let options = CallFnOptions::new().eval_ast(false).with_tag(values);
        let args = (
            vars.t,
            vars.frame,
            vars.fps,
            std::f64::consts::PI,
            std::f64::consts::TAU,
            std::f64::consts::E,
        );
        let result: Dynamic = self
            .engine
            .call_fn_with_options(options, &mut Scope::new(), &compiled.ast, ENTRY, args)
            .map_err(|e| e.to_string())?;
        to_json(&result)
    }
}

/// The string literals passed straight to `param(…)` in `source`. A match inside a comment or a
/// string only costs a lookup.
fn literal_params(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (at, _) in source.match_indices("param") {
        let before = source[..at].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let Some(args) = source[at + 5..].trim_start().strip_prefix('(') else {
            continue;
        };
        let args = args.trim_start();
        for quote in ['"', '`'] {
            if let Some(body) = args.strip_prefix(quote)
                && let Some(end) = body.find(quote)
            {
                out.push(body[..end].to_owned());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn dynamic(value: &Json) -> Dynamic {
    match value {
        Json::Null => Dynamic::UNIT,
        Json::Bool(b) => Dynamic::from_bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Dynamic::from_int(i),
            None => Dynamic::from_float(n.as_f64().unwrap_or(0.0)),
        },
        Json::String(s) => s.clone().into(),
        Json::Array(items) => Dynamic::from_array(items.iter().map(dynamic).collect()),
        Json::Object(o) => Dynamic::from_map(o.iter().map(|(k, v)| (k.as_str().into(), dynamic(v))).collect()),
    }
}

fn to_json(value: &Dynamic) -> Result<Json, String> {
    if let Ok(i) = value.as_int() {
        return Ok(json!(i));
    }
    if let Ok(f) = value.as_float() {
        return if f.is_finite() {
            Ok(json!(f))
        } else {
            Err(format!("the expression gave {f}, not a finite number"))
        };
    }
    if let Ok(b) = value.as_bool() {
        return Ok(json!(b));
    }
    if let Ok(c) = value.as_char() {
        return Ok(json!(c.to_string()));
    }
    if value.is_string() {
        return Ok(json!(value.clone().into_string().unwrap_or_default()));
    }
    if value.is_array() {
        let items: Array = value.clone().into_array().unwrap_or_default();
        return items
            .iter()
            .map(to_json)
            .collect::<Result<Vec<_>, _>>()
            .map(Json::Array);
    }
    if let Some(map) = value.read_lock::<Map>() {
        return map
            .iter()
            .map(|(k, v)| Ok((k.to_string(), to_json(v)?)))
            .collect::<Result<serde_json::Map<_, _>, String>>()
            .map(Json::Object);
    }
    if value.is_unit() {
        return Err("the expression gave no value".into());
    }
    Err(format!(
        "the expression gave a {}, not a value a parameter can hold",
        value.type_name()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(rhai: &Rhai, source: &str, t: f64) -> Result<Json, String> {
        let lookup = |path: &str| match path {
            "blur.radius" => Some(json!(4)),
            "tint.color" => Some(json!("#ff0000")),
            _ => None,
        };
        let vars = ExprVars {
            t,
            frame: (t * 30.0) as i64,
            fps: 30.0,
            param: &lookup,
        };
        rhai.eval(source, &vars)
    }

    #[test]
    fn variables_parameters_and_math() {
        let rhai = Rhai::new();
        assert_eq!(eval(&rhai, "t * 2 + 1", 1.5), Ok(json!(4.0)));
        assert_eq!(eval(&rhai, "frame", 2.0), Ok(json!(60)));
        assert_eq!(eval(&rhai, "fps / 2", 0.0), Ok(json!(15.0)));
        assert_eq!(eval(&rhai, "param(\"blur.radius\") * 0.5", 0.0), Ok(json!(2.0)));
        assert_eq!(eval(&rhai, "param(`tint.color`)", 0.0), Ok(json!("#ff0000")));
        assert_eq!(
            eval(&rhai, "sin(PI / 2) + pow(2, 10) + clamp(7, 0, 5)", 0.0),
            Ok(json!(1.0 + 1024.0 + 5.0))
        );
        assert_eq!(
            eval(&rhai, "let x = t; if x > 1 { [x, 0.5] } else { [0, 0] }", 2.0),
            Ok(json!([2.0, 0.5]))
        );
        assert_eq!(eval(&rhai, "abs(-3)", 0.0), Ok(json!(3)));
        assert_eq!(eval(&rhai, "lerp(0, 10, 0.25)", 0.0), Ok(json!(2.5)));
    }

    #[test]
    fn errors_say_what_went_wrong() {
        let rhai = Rhai::new();
        assert!(eval(&rhai, "t +", 0.0).is_err());
        assert!(eval(&rhai, "nope * 2", 0.0).is_err(), "strict variables");
        assert!(
            eval(&rhai, "param(\"missing.value\")", 0.0)
                .unwrap_err()
                .contains("missing.value")
        );
        assert!(eval(&rhai, "1.0 / 0.0", 0.0).unwrap_err().contains("finite"));
        assert!(eval(&rhai, "()", 0.0).is_err());
    }

    #[test]
    fn the_sandbox_holds() {
        let rhai = Rhai::new();
        let endless = eval(&rhai, "let n = 0; loop { n += 1; } n", 0.0).unwrap_err();
        assert!(endless.to_lowercase().contains("operations"), "{endless}");
        assert!(eval(&rhai, "eval(\"1\")", 0.0).is_err());
        assert!(eval(&rhai, "import \"fs\" as fs; 1", 0.0).is_err());
        assert!(eval(&rhai, "sleep(1); 1", 0.0).is_err());
        assert!(eval(&rhai, "timestamp()", 0.0).is_err());
        assert!(eval(&rhai, "print(\"hi\"); 1", 0.0).is_err());
    }

    #[test]
    fn compiled_once() {
        let rhai = Rhai::new();
        for t in 0..10 {
            assert_eq!(eval(&rhai, "t", f64::from(t)), Ok(json!(f64::from(t))));
        }
        assert_eq!(rhai.compiled.lock().unwrap().len(), 1);
        assert_eq!(
            literal_params("param(\"a.b\") + param( `c.d` ) + myparam(\"x.y\")"),
            ["a.b", "c.d"]
        );
    }
}
