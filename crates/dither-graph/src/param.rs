use std::collections::BTreeMap;

use dither_color::{Palette, Rgb8};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use crate::Rational;
use crate::doc::PortRef;

/// The kind of value a parameter holds, with its limits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ParamKind {
    Bool,
    /// Whole numbers in `min..=max`.
    Int {
        min: i64,
        max: i64,
    },
    /// Numbers in `min..=max`; `step` is the UI's increment and `log` asks for a logarithmic slider.
    Float {
        min: f64,
        max: f64,
        step: f64,
        log: bool,
    },
    /// One of `options`, by value.
    Enum {
        options: Vec<EnumOption>,
    },
    /// `"#rrggbb"`.
    Color,
    /// `[x, y]`, each in `min..=max`.
    Vec2 {
        min: f64,
        max: f64,
    },
    /// Control points `[[x, y], …]` in `0..=1`, sorted by x, through which a monotone spline passes.
    Curve,
    /// Stops `[[position, "#rrggbb"], …]`, sorted by position.
    Gradient,
    /// A built-in name (`"gameboy"`), a list of colors (`["#000", "#fff"]` or `"#000,#fff"`), or a
    /// palette asset (`{"asset": id}`). Nodes see the list of colors.
    Palette,
    /// An asset id of one of `kinds`, or null.
    Asset {
        kinds: Vec<crate::doc::AssetKind>,
    },
    String {
        multiline: bool,
    },
    /// A seed, `0..=2^32 − 1`, mixed with the project seed and the node id.
    Seed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnumOption {
    pub value: String,
    pub label: String,
}

/// The unit a number is in, for display and for converting between resolutions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    #[default]
    None,
    /// Composition pixels: scaled when the composition is.
    Pixels,
    Percent,
    Degrees,
    Seconds,
    Millimeters,
    Stops,
    /// Lines per inch, for halftone screens.
    Lpi,
}

/// How the UI should show a parameter, beyond what its kind implies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hint {
    Slider,
    Knob,
    Dropdown,
    Segmented,
    CurveEditor,
    GradientEditor,
    Code,
    Hidden,
}

/// A parameter of a node: what the UI builds its panel from and what evaluation checks values with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParamSpec {
    pub id: String,
    pub label: String,
    #[serde(flatten)]
    pub kind: ParamKind,
    pub default: Json,
    #[serde(default, skip_serializing_if = "is_default")]
    pub unit: Unit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<Hint>,
    /// Whether the value may change over time.
    pub animatable: bool,
    /// False for parameters that only change how a result looks on screen, which therefore stay out
    /// of the cache key.
    pub affects_output: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Shown only when another parameter has one of some values: `(param, values)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_when: Option<(String, Vec<Json>)>,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

impl ParamSpec {
    fn new(id: &str, label: &str, kind: ParamKind, default: Json) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind,
            default,
            unit: Unit::None,
            hint: None,
            animatable: true,
            affects_output: true,
            group: None,
            description: String::new(),
            visible_when: None,
        }
    }

    pub fn bool(id: &str, label: &str, default: bool) -> Self {
        Self::new(id, label, ParamKind::Bool, json!(default))
    }

    pub fn int(id: &str, label: &str, default: i64, min: i64, max: i64) -> Self {
        Self::new(id, label, ParamKind::Int { min, max }, json!(default))
    }

    pub fn float(id: &str, label: &str, default: f64, min: f64, max: f64) -> Self {
        let step = ((max - min) / 1000.0).max(1e-6);
        Self::new(
            id,
            label,
            ParamKind::Float {
                min,
                max,
                step,
                log: false,
            },
            json!(default),
        )
    }

    /// `options` as `(value, label)`; the first is the default unless `default` names another.
    pub fn choice(id: &str, label: &str, default: &str, options: &[(&str, &str)]) -> Self {
        let options = options
            .iter()
            .map(|(value, label)| EnumOption {
                value: (*value).into(),
                label: (*label).into(),
            })
            .collect();
        let mut spec = Self::new(id, label, ParamKind::Enum { options }, json!(default));
        spec.animatable = false;
        spec
    }

    /// Options named by their values.
    pub fn names(id: &str, label: &str, default: &str, names: &[&str]) -> Self {
        let options: Vec<(&str, &str)> = names.iter().map(|n| (*n, *n)).collect();
        Self::choice(id, label, default, &options)
    }

    pub fn color(id: &str, label: &str, default: Rgb8) -> Self {
        Self::new(id, label, ParamKind::Color, json!(default.to_string()))
    }

    pub fn vec2(id: &str, label: &str, default: [f64; 2], min: f64, max: f64) -> Self {
        Self::new(id, label, ParamKind::Vec2 { min, max }, json!(default))
    }

    pub fn curve(id: &str, label: &str) -> Self {
        let mut spec = Self::new(id, label, ParamKind::Curve, json!([[0.0, 0.0], [1.0, 1.0]]));
        spec.hint = Some(Hint::CurveEditor);
        spec
    }

    pub fn gradient(id: &str, label: &str, default: &[(f64, Rgb8)]) -> Self {
        let stops: Vec<Json> = default.iter().map(|(p, c)| json!([p, c.to_string()])).collect();
        let mut spec = Self::new(id, label, ParamKind::Gradient, Json::Array(stops));
        spec.hint = Some(Hint::GradientEditor);
        spec
    }

    pub fn palette(id: &str, label: &str, default: &str) -> Self {
        let mut spec = Self::new(id, label, ParamKind::Palette, json!(default));
        spec.animatable = false;
        spec
    }

    pub fn asset(id: &str, label: &str, kinds: &[crate::doc::AssetKind]) -> Self {
        let mut spec = Self::new(id, label, ParamKind::Asset { kinds: kinds.to_vec() }, Json::Null);
        spec.animatable = false;
        spec
    }

    pub fn string(id: &str, label: &str, default: &str, multiline: bool) -> Self {
        let mut spec = Self::new(id, label, ParamKind::String { multiline }, json!(default));
        spec.animatable = false;
        spec
    }

    pub fn seed(id: &str, label: &str) -> Self {
        let mut spec = Self::new(id, label, ParamKind::Seed, json!(0));
        spec.animatable = false;
        spec
    }

    pub fn unit(mut self, unit: Unit) -> Self {
        self.unit = unit;
        self
    }

    pub fn hint(mut self, hint: Hint) -> Self {
        self.hint = Some(hint);
        self
    }

    pub fn log(mut self) -> Self {
        if let ParamKind::Float { log, .. } = &mut self.kind {
            *log = true;
        }
        self
    }

    pub fn step(mut self, value: f64) -> Self {
        if let ParamKind::Float { step, .. } = &mut self.kind {
            *step = value;
        }
        self
    }

    pub fn group(mut self, group: &str) -> Self {
        self.group = Some(group.into());
        self
    }

    pub fn describe(mut self, text: &str) -> Self {
        self.description = text.into();
        self
    }

    pub fn display_only(mut self) -> Self {
        self.affects_output = false;
        self
    }

    pub fn fixed(mut self) -> Self {
        self.animatable = false;
        self
    }

    pub fn when(mut self, param: &str, values: &[Json]) -> Self {
        self.visible_when = Some((param.into(), values.to_vec()));
        self
    }

    /// Checks `value` against the spec, bringing numbers into range and spelling colors and
    /// palettes one way, so equal settings give equal cache keys.
    pub fn check(&self, value: &Json) -> Result<Json, String> {
        match &self.kind {
            ParamKind::Bool => value
                .as_bool()
                .map(Json::Bool)
                .ok_or_else(|| "expected true or false".into()),
            ParamKind::Int { min, max } => {
                let v = value
                    .as_i64()
                    .or_else(|| value.as_f64().filter(|f| f.is_finite()).map(|f| f.round() as i64))
                    .ok_or("expected a whole number")?;
                Ok(json!(v.clamp(*min, *max)))
            }
            ParamKind::Float { min, max, .. } => {
                let v = value.as_f64().filter(|f| f.is_finite()).ok_or("expected a number")?;
                Ok(json!(v.clamp(*min, *max)))
            }
            ParamKind::Enum { options } => {
                let v = value.as_str().ok_or("expected a name")?;
                if options.iter().any(|o| o.value == v) {
                    Ok(json!(v))
                } else {
                    Err(format!("{v:?} is not one of the options"))
                }
            }
            ParamKind::Color => color(value).map(|c| json!(c.to_string())),
            ParamKind::Vec2 { min, max } => {
                let v = numbers(value).filter(|v| v.len() == 2).ok_or("expected [x, y]")?;
                Ok(json!([v[0].clamp(*min, *max), v[1].clamp(*min, *max)]))
            }
            ParamKind::Curve => {
                let mut points = points(value).ok_or("expected [[x, y], …]")?;
                if points.len() < 2 {
                    return Err("a curve needs two points".into());
                }
                for p in &mut points {
                    *p = [p[0].clamp(0.0, 1.0), p[1].clamp(0.0, 1.0)];
                }
                points.sort_by(|a, b| a[0].total_cmp(&b[0]));
                Ok(json!(points))
            }
            ParamKind::Gradient => {
                let stops = value.as_array().ok_or("expected [[position, color], …]")?;
                let mut out: Vec<(f64, Rgb8)> = stops
                    .iter()
                    .map(|s| {
                        let pair = s
                            .as_array()
                            .filter(|p| p.len() == 2)
                            .ok_or("expected [position, color]")?;
                        let at = pair[0].as_f64().ok_or("expected a position")?;
                        Ok((at.clamp(0.0, 1.0), color(&pair[1])?))
                    })
                    .collect::<Result<_, String>>()?;
                if out.is_empty() {
                    return Err("a gradient needs a stop".into());
                }
                out.sort_by(|a, b| a.0.total_cmp(&b.0));
                Ok(Json::Array(
                    out.iter().map(|(p, c)| json!([p, c.to_string()])).collect(),
                ))
            }
            ParamKind::Palette => match value {
                Json::Object(o) if o.get("asset").is_some_and(Json::is_string) => Ok(value.clone()),
                Json::Array(items) => {
                    let colors: Vec<Json> = items
                        .iter()
                        .map(|c| color(c).map(|c| json!(c.to_string())))
                        .collect::<Result<_, _>>()?;
                    Palette::new(colors.iter().filter_map(|c| c.as_str().and_then(Rgb8::parse)).collect())
                        .map_err(|e| e.to_string())?;
                    Ok(Json::Array(colors))
                }
                Json::String(name) => {
                    let palette = Palette::named(name).map_err(|e| e.to_string())?;
                    Ok(json!(
                        palette.colors().iter().map(ToString::to_string).collect::<Vec<_>>()
                    ))
                }
                _ => Err("expected a palette name, a list of colors or an asset".into()),
            },
            ParamKind::Asset { .. } => match value {
                Json::Null | Json::String(_) => Ok(value.clone()),
                _ => Err("expected an asset id".into()),
            },
            ParamKind::String { .. } => value.as_str().map(|s| json!(s)).ok_or_else(|| "expected text".into()),
            ParamKind::Seed => {
                let v = value.as_u64().ok_or("expected a seed from 0 to 4294967295")?;
                Ok(json!(v.min(u64::from(u32::MAX))))
            }
        }
    }
}

fn color(value: &Json) -> Result<Rgb8, String> {
    value
        .as_str()
        .and_then(Rgb8::parse)
        .ok_or_else(|| format!("{value} is not a color"))
}

fn numbers(value: &Json) -> Option<Vec<f64>> {
    value
        .as_array()?
        .iter()
        .map(|v| v.as_f64().filter(|f| f.is_finite()))
        .collect()
}

fn points(value: &Json) -> Option<Vec<[f64; 2]>> {
    value
        .as_array()?
        .iter()
        .map(|p| numbers(p).filter(|p| p.len() == 2).map(|p| [p[0], p[1]]))
        .collect()
}

/// How a keyframe moves to the next.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Interp {
    /// Holds until the next keyframe.
    Step,
    #[default]
    Linear,
    /// A cubic easing through `(0, 0)`, `out`, `in`, `(1, 1)` in normalized time and value.
    Bezier { out: [f64; 2], r#in: [f64; 2] },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    pub time: Rational,
    pub value: Json,
    #[serde(default)]
    pub interp: Interp,
}

/// Where a parameter's value comes from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamValue {
    Const(Json),
    /// Keyframes, sorted by time.
    Keyed(Vec<Keyframe>),
    /// A Rhai expression over `t`, `frame`, `fps` and `param("node.param")`.
    Expr(String),
    /// The value of a control signal port.
    Link(PortRef),
}

impl ParamValue {
    /// The keyframed value at `time`. Discrete values (anything but numbers, lists of numbers and
    /// colors) step.
    pub fn sample(keys: &[Keyframe], time: Rational) -> Option<Json> {
        let after = keys.partition_point(|k| k.time <= time);
        let (Some(a), b) = (after.checked_sub(1).map(|i| &keys[i]), keys.get(after)) else {
            return keys.first().map(|k| k.value.clone());
        };
        let Some(b) = b else {
            return Some(a.value.clone());
        };
        let span = (b.time - a.time).to_f64();
        let mut u = if span > 0.0 {
            (time - a.time).to_f64() / span
        } else {
            1.0
        };
        u = match a.interp {
            Interp::Step => return Some(a.value.clone()),
            Interp::Linear => u,
            Interp::Bezier { out, r#in } => bezier_ease(u, out, r#in),
        };
        Some(lerp(&a.value, &b.value, u).unwrap_or_else(|| a.value.clone()))
    }
}

/// Solves a CSS-style cubic Bézier easing for time `u`.
fn bezier_ease(u: f64, p1: [f64; 2], p2: [f64; 2]) -> f64 {
    let curve = |t: f64, a: f64, b: f64| 3.0 * (1.0 - t) * (1.0 - t) * t * a + 3.0 * (1.0 - t) * t * t * b + t * t * t;
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if curve(mid, p1[0].clamp(0.0, 1.0), p2[0].clamp(0.0, 1.0)) < u {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    curve((lo + hi) / 2.0, p1[1], p2[1])
}

fn lerp(a: &Json, b: &Json, u: f64) -> Option<Json> {
    match (a, b) {
        (Json::Number(_), Json::Number(_)) => {
            // JSON does not preserve the parameter's type (JS writes 1.0 as 1). Keep the
            // interpolation continuous; ParamKind::Int rounds in ParamSpec::check.
            let (a, b) = (a.as_f64()?, b.as_f64()?);
            Some(json!(a + (b - a) * u))
        }
        (Json::Array(x), Json::Array(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .map(|(a, b)| lerp(a, b, u))
            .collect::<Option<Vec<_>>>()
            .map(Json::Array),
        (Json::String(x), Json::String(y)) => {
            let (x, y) = (Rgb8::parse(x)?, Rgb8::parse(y)?);
            let (x, y) = (x.linear(), y.linear());
            let mixed = [0, 1, 2].map(|i| x[i] + (y[i] - x[i]) * u as f32);
            Some(json!(Rgb8::from_linear(mixed).to_string()))
        }
        _ => None,
    }
}

/// A node's parameters at one moment, checked against its specs. Getters fall back to zero values
/// for ids the node does not declare.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Params {
    values: BTreeMap<String, Json>,
}

impl Params {
    pub fn new(values: BTreeMap<String, Json>) -> Self {
        Self { values }
    }

    /// Defaults for `specs`, overridden by `values`, which are not checked.
    pub fn with_defaults(specs: &[ParamSpec], values: &[(&str, Json)]) -> Self {
        let mut map: BTreeMap<String, Json> = specs.iter().map(|s| (s.id.clone(), s.default.clone())).collect();
        for (id, value) in values {
            map.insert((*id).into(), value.clone());
        }
        Self { values: map }
    }

    pub fn get(&self, id: &str) -> &Json {
        self.values.get(id).unwrap_or(&Json::Null)
    }

    pub fn values(&self) -> &BTreeMap<String, Json> {
        &self.values
    }

    pub fn set(&mut self, id: &str, value: Json) {
        self.values.insert(id.into(), value);
    }

    pub fn f64(&self, id: &str) -> f64 {
        self.get(id).as_f64().unwrap_or(0.0)
    }

    pub fn f32(&self, id: &str) -> f32 {
        self.f64(id) as f32
    }

    pub fn i64(&self, id: &str) -> i64 {
        self.get(id).as_i64().unwrap_or(0)
    }

    pub fn u32(&self, id: &str) -> u32 {
        u32::try_from(self.i64(id).max(0)).unwrap_or(u32::MAX)
    }

    pub fn usize(&self, id: &str) -> usize {
        usize::try_from(self.i64(id).max(0)).unwrap_or(usize::MAX)
    }

    pub fn bool(&self, id: &str) -> bool {
        self.get(id).as_bool().unwrap_or(false)
    }

    pub fn str(&self, id: &str) -> &str {
        self.get(id).as_str().unwrap_or("")
    }

    pub fn color(&self, id: &str) -> Rgb8 {
        self.get(id).as_str().and_then(Rgb8::parse).unwrap_or(Rgb8::BLACK)
    }

    pub fn vec2(&self, id: &str) -> [f64; 2] {
        numbers(self.get(id))
            .filter(|v| v.len() == 2)
            .map_or([0.0; 2], |v| [v[0], v[1]])
    }

    pub fn curve(&self, id: &str) -> Vec<[f64; 2]> {
        points(self.get(id)).unwrap_or_else(|| vec![[0.0, 0.0], [1.0, 1.0]])
    }

    pub fn gradient(&self, id: &str) -> Vec<(f64, Rgb8)> {
        self.get(id)
            .as_array()
            .map(|stops| {
                stops
                    .iter()
                    .filter_map(|s| Some((s.get(0)?.as_f64()?, Rgb8::parse(s.get(1)?.as_str()?)?)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A palette parameter, which evaluation has resolved to a list of colors.
    pub fn palette(&self, id: &str) -> Palette {
        let colors: Vec<Rgb8> = self
            .get(id)
            .as_array()
            .map(|c| c.iter().filter_map(|c| c.as_str().and_then(Rgb8::parse)).collect())
            .unwrap_or_default();
        Palette::new(colors).unwrap_or_else(|_| Palette::gray(2))
    }

    pub fn asset(&self, id: &str) -> Option<&str> {
        self.get(id).as_str()
    }

    pub fn seed(&self, id: &str) -> u64 {
        self.get(id).as_u64().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_bring_values_in_line() {
        let float = ParamSpec::float("a", "A", 0.5, 0.0, 1.0);
        assert_eq!(float.check(&json!(3)).unwrap(), json!(1.0));
        assert!(float.check(&json!("x")).is_err());
        let palette = ParamSpec::palette("p", "P", "1bit");
        assert_eq!(palette.check(&json!("1bit")).unwrap(), json!(["#000000", "#ffffff"]));
        assert_eq!(
            palette.check(&json!(["#000", "#FFF"])).unwrap(),
            json!(["#000000", "#ffffff"])
        );
        let choice = ParamSpec::names("k", "K", "a", &["a", "b"]);
        assert!(choice.check(&json!("c")).is_err());
        let curve = ParamSpec::curve("c", "C");
        assert_eq!(
            curve.check(&json!([[1, 1], [0, 0.2]])).unwrap(),
            json!([[0.0, 0.2], [1.0, 1.0]])
        );
    }

    #[test]
    fn keyframes_interpolate_numbers_and_colors() {
        let at = |s: i64| Rational::from_int(s);
        let keys = vec![
            Keyframe {
                time: at(0),
                value: json!(0.0),
                interp: Interp::Linear,
            },
            Keyframe {
                time: at(2),
                value: json!(1.0),
                interp: Interp::Step,
            },
            Keyframe {
                time: at(4),
                value: json!(5.0),
                interp: Interp::Linear,
            },
        ];
        assert_eq!(ParamValue::sample(&keys, at(-1)), Some(json!(0.0)));
        assert_eq!(ParamValue::sample(&keys, at(1)), Some(json!(0.5)));
        assert_eq!(ParamValue::sample(&keys, at(3)), Some(json!(1.0)));
        assert_eq!(ParamValue::sample(&keys, at(9)), Some(json!(5.0)));
        let colors = vec![
            Keyframe {
                time: at(0),
                value: json!("#000000"),
                interp: Interp::Linear,
            },
            Keyframe {
                time: at(1),
                value: json!("#ffffff"),
                interp: Interp::Linear,
            },
        ];
        let mid = ParamValue::sample(&colors, Rational::new(1, 2).unwrap()).unwrap();
        assert_eq!(mid, json!("#bcbcbc"));
    }

    #[test]
    fn json_number_spelling_does_not_decide_interpolation_type() {
        let keys: Vec<Keyframe> =
            serde_json::from_str(r#"[{"time":[0,1],"value":0}, {"time":[1,1],"value":1}]"#).unwrap();
        let at = Rational::new(3, 4).unwrap();
        let sampled = ParamValue::sample(&keys, at).unwrap();
        assert_eq!(
            ParamSpec::float("v", "Value", 0.0, 0.0, 1.0).check(&sampled).unwrap(),
            json!(0.75)
        );
        assert_eq!(ParamSpec::int("v", "Value", 0, 0, 1).check(&sampled).unwrap(), json!(1));
        let vectors: Vec<Keyframe> =
            serde_json::from_str(r#"[{"time":[0,1],"value":[0,0]}, {"time":[1,1],"value":[1,2]}]"#).unwrap();
        assert_eq!(ParamValue::sample(&vectors, at), Some(json!([0.75, 1.5])));
    }
}
