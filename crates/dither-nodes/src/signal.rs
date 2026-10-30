//! `signal.*`: control signals (§6.3 drivers). Each evaluates at the current time to a
//! [`Signal`], which parameters follow through links: LFOs, smooth noise, time, arithmetic on
//! signals, audio features and an envelope follower.

use dither_base::hash;
use dither_graph::doc::AssetKind;
use dither_graph::node::optional;
use dither_graph::param::Unit;
use dither_graph::{
    AudioFeatures, Capabilities, EvalCx, FnNode, NodeError, NodeMeta, ParamSpec, Params, PortType, Rational, Registry,
    RegistryError, Signal, Value,
};
use serde_json::json;

use crate::common::one;

/// A signal as numbers, with what it was.
#[derive(Debug, Clone, PartialEq)]
struct Values {
    kind: Kind,
    v: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Scalar,
    Vector,
    Color,
}

impl Values {
    fn scalar(v: f64) -> Self {
        Self {
            kind: Kind::Scalar,
            v: vec![v],
        }
    }

    fn of(signal: &Signal) -> Self {
        match signal {
            Signal::Scalar(v) => Self::scalar(*v),
            Signal::Vector(v) => Self {
                kind: Kind::Vector,
                v: v.clone(),
            },
            Signal::Color(c) => Self {
                kind: Kind::Color,
                v: c.iter().map(|&c| f64::from(c)).collect(),
            },
        }
    }

    /// Back to a signal, with anything not finite as 0 so links never carry NaN.
    fn signal(self) -> Signal {
        let clean = |v: f64| if v.is_finite() { v } else { 0.0 };
        match self.kind {
            Kind::Scalar => Signal::Scalar(clean(self.v.first().copied().unwrap_or(0.0))),
            Kind::Vector => Signal::Vector(self.v.into_iter().map(clean).collect()),
            Kind::Color => {
                let at = |i: usize| clean(self.v.get(i).copied().unwrap_or(0.0)) as f32;
                Signal::Color([at(0), at(1), at(2)])
            }
        }
    }

    fn map(mut self, f: impl Fn(f64) -> f64) -> Self {
        self.v.iter_mut().for_each(|v| *v = f(*v));
        self
    }

    /// `f` element by element, a one-element side repeated to the other's length.
    fn zip(&self, other: &Self, f: impl Fn(f64, f64) -> f64) -> Result<Self, NodeError> {
        let (n, m) = (self.v.len(), other.v.len());
        if n != m && n != 1 && m != 1 {
            return Err(NodeError::failed(format!("signals of {n} and {m} values")));
        }
        let len = n.max(m);
        let at = |s: &Self, i: usize| if s.v.len() == 1 { s.v[0] } else { s.v[i] };
        let kind = match (self.kind, other.kind) {
            (Kind::Vector, _) | (_, Kind::Vector) => Kind::Vector,
            (Kind::Color, _) | (_, Kind::Color) => Kind::Color,
            _ => Kind::Scalar,
        };
        let kind = if kind == Kind::Color && len != 3 {
            Kind::Vector
        } else {
            kind
        };
        Ok(Self {
            kind,
            v: (0..len).map(|i| f(at(self, i), at(other, i))).collect(),
        })
    }
}

fn out(values: Values) -> Result<Vec<Value>, NodeError> {
    one(Value::Signal(values.signal()))
}

fn scalar_out(v: f64) -> Result<Vec<Value>, NodeError> {
    out(Values::scalar(v))
}

/// A signal input as numbers, or `default` when unconnected.
fn signal_in(inputs: &[Option<Value>], i: usize, default: f64) -> Values {
    optional(inputs, i, Value::as_signal).map_or_else(|| Values::scalar(default), Values::of)
}

fn smooth(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

/// A uniform value in `-1..1` for whole-numbered position `k` of a seeded sequence.
fn lattice(seed: u64, k: i64) -> f64 {
    let bits = k as u64;
    f64::from(hash::to_unit(hash::coord(seed, bits as u32, (bits >> 32) as u32, 0))) * 2.0 - 1.0
}

/// One cycle of an LFO wave at phase `u` (in cycles), `-1..=1`. Sine, triangle and the random
/// waves start at 0 or their first value; saw ramps up from −1; square is +1 for the first `duty`
/// of each cycle.
pub fn lfo(shape: &str, u: f64, duty: f64, seed: u64) -> f64 {
    let f = u - u.floor();
    match shape {
        "triangle" => 1.0 - 4.0 * ((u + 0.25) - (u + 0.25).floor() - 0.5).abs(),
        "saw" => 2.0 * f - 1.0,
        "square" => {
            if f < duty {
                1.0
            } else {
                -1.0
            }
        }
        "random" => lattice(seed, u.floor() as i64),
        "smooth_random" => {
            let k = u.floor() as i64;
            let (a, b) = (lattice(seed, k), lattice(seed, k + 1));
            a + (b - a) * smooth(f)
        }
        _ => libm::sin(std::f64::consts::TAU * u),
    }
}

/// Gradient noise in one dimension (Perlin, 1985, with his 2002 quintic fade): smooth, zero at
/// whole numbers, about `-1..1`.
fn perlin(seed: u64, x: f64) -> f64 {
    let k = x.floor();
    let f = x - k;
    let k = k as i64;
    let (g0, g1) = (lattice(seed, k), lattice(seed, k + 1));
    let fade = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    // The largest a pair of unit gradients can reach is 0.5; scale to about ±1.
    2.0 * (g0 * f + (g1 * (f - 1.0) - g0 * f) * fade)
}

/// Fractal noise: `octaves` layers of [`perlin`], each twice the frequency and `roughness` times
/// the amplitude of the last, normalized to about `-1..1`.
pub fn fractal_noise(seed: u64, x: f64, octaves: u32, roughness: f64) -> f64 {
    let (mut sum, mut norm, mut amp, mut freq) = (0.0, 0.0, 1.0, 1.0);
    for octave in 0..octaves.max(1) {
        sum += amp * perlin(hash::derive(seed, u64::from(octave)), x * freq);
        norm += amp;
        amp *= roughness;
        freq *= 2.0;
    }
    if norm > 0.0 { sum / norm } else { 0.0 }
}

fn amplitude_params() -> [ParamSpec; 2] {
    [
        ParamSpec::float("amplitude", "Amplitude", 0.5, -1e6, 1e6),
        ParamSpec::float("offset", "Offset", 0.5, -1e6, 1e6),
    ]
}

/// The time `seconds` as an exact enough rational, to the microsecond.
fn at_seconds(seconds: f64) -> Rational {
    Rational::new((seconds * 1_000_000.0).round() as i64, 1_000_000).unwrap_or(Rational::ZERO)
}

/// The state of an envelope follower: its level after the frame it last ran for.
#[derive(Default)]
struct Envelope {
    frame: Option<i64>,
    level: Vec<f64>,
}

/// One step of an attack/release follower over `dt` seconds: towards `x` with time constant
/// `attack` while rising and `release` while falling, so a step input covers 63 % of the way in
/// one time constant.
pub fn follow(level: f64, x: f64, dt: f64, attack: f64, release: f64) -> f64 {
    let tau = if x > level { attack } else { release };
    if tau <= 0.0 {
        return x;
    }
    level + (x - level) * -libm::expm1(-dt / tau)
}

/// The previous frame's state when it continues into this one, else a fresh one. In a graph the
/// evaluator keeps state only from frame to frame and replays the preroll after a seek, so this
/// only resets when run by hand.
pub(crate) fn continuing<T: Default + Send + 'static>(cx: &mut EvalCx<'_>, frame_of: fn(&T) -> Option<i64>) -> T {
    let frame = cx.frame;
    let state = std::mem::take(cx.state::<T>());
    if frame_of(&state) == Some(frame - 1) {
        state
    } else {
        T::default()
    }
}

fn audio_value(features: &AudioFeatures, p: &Params) -> Values {
    let gain = p.f64("gain");
    match p.str("feature") {
        "band" => Values::scalar(f64::from(features.bands.get(p.usize("band")).copied().unwrap_or(0.0)) * gain),
        "bands" => Values {
            kind: Kind::Vector,
            v: features.bands.iter().map(|&b| f64::from(b) * gain).collect(),
        },
        "onset" => Values::scalar(if features.onset { 1.0 } else { 0.0 }),
        _ => Values::scalar(f64::from(features.rms) * gain),
    }
}

pub fn register(r: &mut Registry) -> Result<(), RegistryError> {
    let random = [json!("random"), json!("smooth_random")];
    r.register(FnNode::new(
        NodeMeta::new("signal.lfo", 1, "LFO")
            .describe("A low-frequency oscillator: offset + amplitude × wave(rate × t + phase), the wave in −1..1.")
            .output("value", "Value", PortType::Signal)
            .param(ParamSpec::choice(
                "shape",
                "Wave",
                "sine",
                &[
                    ("sine", "Sine"),
                    ("triangle", "Triangle"),
                    ("saw", "Saw"),
                    ("square", "Square"),
                    ("random", "Random steps"),
                    ("smooth_random", "Smooth random"),
                ],
            ))
            .param(
                ParamSpec::float("rate", "Rate", 1.0, 0.0, 100.0)
                    .log()
                    .describe("Cycles per second."),
            )
            .param(ParamSpec::float("phase", "Phase", 0.0, -1.0, 1.0).describe("In cycles."))
            .params(amplitude_params())
            .param(ParamSpec::float("duty", "Pulse width", 0.5, 0.0, 1.0).when("shape", &[json!("square")]))
            .param(ParamSpec::seed("seed", "Seed").when("shape", &random))
            .caps(Capabilities::POINTWISE.time_varying().seeded()),
        |cx, _, p| {
            let u = p.f64("rate") * cx.time.to_f64() + p.f64("phase");
            let seed = cx.seed_for(p.seed("seed"), false);
            let wave = lfo(p.str("shape"), u, p.f64("duty"), seed);
            scalar_out(p.f64("offset") + p.f64("amplitude") * wave)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("signal.noise", 1, "Noise")
            .describe(
                "Seeded noise that wanders smoothly over time (fractal gradient noise). More than one channel \
                 gives a vector of independent values.",
            )
            .output("value", "Value", PortType::Signal)
            .param(
                ParamSpec::float("rate", "Speed", 1.0, 0.0, 100.0)
                    .log()
                    .describe("Features per second."),
            )
            .param(ParamSpec::int("octaves", "Detail", 2, 1, 8))
            .param(ParamSpec::float("roughness", "Roughness", 0.5, 0.0, 1.0))
            .params(amplitude_params())
            .param(ParamSpec::int("channels", "Channels", 1, 1, 16))
            .param(ParamSpec::seed("seed", "Seed"))
            .caps(Capabilities::POINTWISE.time_varying().seeded()),
        |cx, _, p| {
            let x = p.f64("rate") * cx.time.to_f64();
            let seed = cx.seed_for(p.seed("seed"), false);
            let (amplitude, offset) = (p.f64("amplitude"), p.f64("offset"));
            let channels = p.u32("channels").max(1);
            let v: Vec<f64> = (0..channels)
                .map(|c| {
                    let n = fractal_noise(
                        hash::derive(seed, u64::from(c)),
                        x,
                        p.u32("octaves"),
                        p.f64("roughness"),
                    );
                    offset + amplitude * n
                })
                .collect();
            let kind = if channels == 1 { Kind::Scalar } else { Kind::Vector };
            out(Values { kind, v })
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("signal.time", 1, "Time")
            .describe("The current time in seconds and the frame number, sped up, offset or looped.")
            .output("seconds", "Seconds", PortType::Signal)
            .output("frame", "Frame", PortType::Signal)
            .param(ParamSpec::float("speed", "Speed", 1.0, -100.0, 100.0))
            .param(ParamSpec::float("offset", "Offset", 0.0, -1e6, 1e6).unit(Unit::Seconds))
            .param(
                ParamSpec::float("loop", "Loop length", 0.0, 0.0, 1e6)
                    .unit(Unit::Seconds)
                    .describe("Starts again after this long; 0 never does."),
            )
            .caps(Capabilities::POINTWISE.time_varying()),
        |cx, _, p| {
            let mut t = cx.time.to_f64() * p.f64("speed") + p.f64("offset");
            let length = p.f64("loop");
            if length > 0.0 {
                t = t.rem_euclid(length);
            }
            let frame = at_seconds(t).frame(cx.fps) as f64;
            Ok(vec![
                Value::Signal(Signal::Scalar(t)),
                Value::Signal(Signal::Scalar(frame)),
            ])
        },
    ))?;

    let ops: &[(&str, &str)] = &[
        ("add", "a + b"),
        ("subtract", "a − b"),
        ("multiply", "a × b"),
        ("divide", "a ÷ b"),
        ("min", "Smaller"),
        ("max", "Larger"),
        ("power", "a to the power b"),
        ("mix", "Mix a to b"),
        ("map", "Map range"),
        ("clamp", "Clamp"),
        ("smoothstep", "Smoothstep"),
    ];
    let map = [json!("map")];
    r.register(FnNode::new(
        NodeMeta::new("signal.math", 1, "Math")
            .describe(
                "Arithmetic on signals, element by element for vectors and colors; a single number pairs \
                 with every element. Unconnected inputs take the a and b parameters.",
            )
            .optional_input("a", "A", PortType::Signal)
            .optional_input("b", "B", PortType::Signal)
            .output("value", "Value", PortType::Signal)
            .param(ParamSpec::choice("op", "Operation", "add", ops))
            .param(ParamSpec::float("a", "A", 0.0, -1e6, 1e6))
            .param(ParamSpec::float("b", "B", 0.0, -1e6, 1e6))
            .param(ParamSpec::float("t", "Mix", 0.5, 0.0, 1.0).when("op", &[json!("mix")]))
            .param(ParamSpec::float("in_min", "From low", 0.0, -1e6, 1e6).when("op", &map))
            .param(ParamSpec::float("in_max", "From high", 1.0, -1e6, 1e6).when("op", &map))
            .param(ParamSpec::float("out_min", "To low", 0.0, -1e6, 1e6).when("op", &map))
            .param(ParamSpec::float("out_max", "To high", 1.0, -1e6, 1e6).when("op", &map))
            .param(ParamSpec::bool("clamp_map", "Clamp to range", false).when("op", &map))
            .param(ParamSpec::float("low", "Low", 0.0, -1e6, 1e6).when("op", &[json!("clamp"), json!("smoothstep")]))
            .param(ParamSpec::float("high", "High", 1.0, -1e6, 1e6).when("op", &[json!("clamp"), json!("smoothstep")])),
        |_, inputs, p| {
            let a = signal_in(inputs, 0, p.f64("a"));
            let b = signal_in(inputs, 1, p.f64("b"));
            let (low, high) = (p.f64("low"), p.f64("high"));
            let result = match p.str("op") {
                "subtract" => a.zip(&b, |a, b| a - b)?,
                "multiply" => a.zip(&b, |a, b| a * b)?,
                "divide" => a.zip(&b, |a, b| if b == 0.0 { 0.0 } else { a / b })?,
                "min" => a.zip(&b, f64::min)?,
                "max" => a.zip(&b, f64::max)?,
                "power" => a.zip(&b, libm::pow)?,
                "mix" => {
                    let t = p.f64("t");
                    a.zip(&b, |a, b| a + (b - a) * t)?
                }
                "map" => {
                    let (i0, i1, o0, o1) = (p.f64("in_min"), p.f64("in_max"), p.f64("out_min"), p.f64("out_max"));
                    let clamp = p.bool("clamp_map");
                    a.map(|v| {
                        let span = i1 - i0;
                        let mut u = if span.abs() > 0.0 { (v - i0) / span } else { 0.0 };
                        if clamp {
                            u = u.clamp(0.0, 1.0);
                        }
                        o0 + (o1 - o0) * u
                    })
                }
                "clamp" => a.map(|v| v.clamp(low.min(high), low.max(high))),
                "smoothstep" => a.map(|v| {
                    if high <= low {
                        if v >= low { 1.0 } else { 0.0 }
                    } else {
                        smooth(((v - low) / (high - low)).clamp(0.0, 1.0))
                    }
                }),
                _ => a.zip(&b, |a, b| a + b)?,
            };
            out(result)
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("signal.audio", 1, "Audio")
            .describe(
                "A feature of the audio at the current time: level, one band, all bands or onsets. From the \
                 features input if connected, else the audio of an asset.",
            )
            .optional_input("features", "Features", PortType::AudioFeatures)
            .output("value", "Value", PortType::Signal)
            .param(ParamSpec::asset(
                "asset",
                "Audio",
                &[AssetKind::Audio, AssetKind::Video],
            ))
            .param(ParamSpec::choice(
                "feature",
                "Feature",
                "rms",
                &[
                    ("rms", "Level"),
                    ("band", "One band"),
                    ("bands", "All bands"),
                    ("onset", "Onsets"),
                ],
            ))
            .param(ParamSpec::int("band", "Band", 0, 0, 255).when("feature", &[json!("band")]))
            .param(ParamSpec::float("gain", "Gain", 1.0, 0.0, 64.0))
            .param(
                ParamSpec::float("offset", "Offset", 0.0, -10.0, 10.0)
                    .unit(Unit::Seconds)
                    .describe("Reads the audio this much later, to line up with the picture."),
            )
            .caps(Capabilities::POINTWISE.time_varying()),
        |cx, inputs, p| {
            if let Some(features) = optional(inputs, 0, |v| match v {
                Value::AudioFeatures(f) => Some(f),
                _ => None,
            }) {
                return out(audio_value(features, p));
            }
            let id = p.asset("asset").ok_or_else(|| NodeError::failed("no audio chosen"))?;
            let at = at_seconds(cx.time.to_f64() + p.f64("offset"));
            let features = cx.assets.audio_features(id, at).map_err(NodeError::Failed)?;
            out(audio_value(&features, p))
        },
    ))?;

    r.register(FnNode::new(
        NodeMeta::new("signal.envelope", 1, "Envelope follower")
            .describe(
                "Follows a signal, rising with the attack time and falling with the release time (each the \
                 time to cover 63 % of a step), as a level meter does. Smooths jittery audio features.",
            )
            .input("signal", "Signal", PortType::Signal)
            .output("value", "Value", PortType::Signal)
            .param(ParamSpec::float("attack", "Attack", 0.05, 0.0, 10.0).unit(Unit::Seconds))
            .param(ParamSpec::float("release", "Release", 0.3, 0.0, 30.0).unit(Unit::Seconds))
            .caps(Capabilities::POINTWISE.stateful(90)),
        |cx, inputs, p| {
            let x = optional(inputs, 0, Value::as_signal)
                .map(Values::of)
                .ok_or_else(|| NodeError::MissingInput("signal".into()))?;
            let mut state: Envelope = continuing(cx, |s: &Envelope| s.frame);
            if state.level.len() != x.v.len() {
                state.level = vec![0.0; x.v.len()];
            }
            let dt = cx.fps.period().to_f64();
            let (attack, release) = (p.f64("attack"), p.f64("release"));
            for (level, &v) in state.level.iter_mut().zip(&x.v) {
                *level = follow(*level, v, dt, attack, release);
            }
            state.frame = Some(cx.frame);
            let result = Values {
                kind: x.kind,
                v: state.level.clone(),
            };
            *cx.state::<Envelope>() = state;
            out(result)
        },
    ))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waves_at_known_phases() {
        let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
        assert!(close(lfo("sine", 0.25, 0.5, 0), 1.0));
        assert!(close(lfo("triangle", 0.0, 0.5, 0), 0.0));
        assert!(close(lfo("triangle", 0.25, 0.5, 0), 1.0));
        assert!(close(lfo("triangle", 0.75, 0.5, 0), -1.0));
        assert!(close(lfo("saw", 0.0, 0.5, 0), -1.0));
        assert!(close(lfo("saw", 0.75, 0.5, 0), 0.5));
        assert!(close(lfo("square", 0.2, 0.25, 0), 1.0));
        assert!(close(lfo("square", 0.3, 0.25, 0), -1.0));
        // Smooth random passes through its steps at whole cycles and stays within them between.
        for k in -3..3 {
            let (a, b) = (
                lfo("random", f64::from(k), 0.5, 9),
                lfo("random", f64::from(k + 1), 0.5, 9),
            );
            assert!(close(lfo("smooth_random", f64::from(k), 0.5, 9), a));
            let mid = lfo("smooth_random", f64::from(k) + 0.5, 0.5, 9);
            assert!(close(mid, (a + b) / 2.0));
        }
    }

    #[test]
    fn noise_is_smooth_and_bounded() {
        let mut last = fractal_noise(3, 0.0, 3, 0.5);
        for i in 1..2000 {
            let v = fractal_noise(3, f64::from(i) * 0.005, 3, 0.5);
            assert!(v.abs() <= 1.0, "{v}");
            assert!((v - last).abs() < 0.05, "jump at {i}");
            last = v;
        }
        assert_ne!(fractal_noise(3, 0.37, 1, 0.5), fractal_noise(4, 0.37, 1, 0.5));
    }

    #[test]
    fn follower_time_constants() {
        let mut level = 0.0;
        for _ in 0..10 {
            level = follow(level, 1.0, 0.01, 0.1, 1.0);
        }
        assert!((level - (1.0 - (-1.0f64).exp())).abs() < 1e-12);
        assert_eq!(follow(0.3, 1.0, 0.01, 0.0, 1.0), 1.0);
    }
}
