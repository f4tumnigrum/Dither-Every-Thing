//! Sessions driven through protocol messages: by hand, one step at a time, and on their threads.

use std::collections::VecDeque;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dither_base::clock::NoClock;
use dither_base::{Plane, hash};
use dither_color::{Indexed, Palette};
use dither_engine::native::{Session, Sink};
use dither_engine::protocol::{FrameFormat, PROTOCOL, SignalValue};
use dither_engine::session::{Core, Done, Frame, Input, Output, Work};
use dither_engine::{Engine, Options};
use dither_graph::node::EvalCx;
use dither_graph::{Capabilities, FnNode, NodeMeta, ParamSpec, PortType, Registry, Signal, Value};
use serde_json::{Value as Json, json};

/// The built-in nodes, plus `test.boom`, which panics, and `test.progressive`, which sends two
/// partial results before its answer.
fn registry() -> Registry {
    let mut r = dither_nodes::builtins();
    r.register(FnNode::new(
        NodeMeta::new("test.boom", 1, "Boom")
            .output("out", "Out", PortType::Signal)
            .param(ParamSpec::float("value", "Value", 0.0, 0.0, 1.0)),
        |_, _, _| panic!("kaboom"),
    ))
    .unwrap();
    r.register(FnNode::new(
        NodeMeta::new("test.progressive", 1, "Progressive")
            .output("out", "Out", PortType::Signal)
            .caps(Capabilities::POINTWISE.progressive()),
        |cx: &mut EvalCx<'_>, _, _| {
            cx.partial(&Value::Signal(Signal::Scalar(1.0)));
            cx.partial(&Value::Signal(Signal::Scalar(2.0)));
            Ok(vec![Value::Signal(Signal::Scalar(3.0))])
        },
    ))
    .unwrap();
    r
}

fn engine() -> Arc<Engine> {
    Engine::with_registry(
        registry(),
        Options {
            cache_bytes: 256 << 20,
            threads: Some(2),
        },
    )
}

/// A 64×32 gradient as a PNG file.
fn png() -> Vec<u8> {
    let indices = Plane::from_fn(64, 32, |x, y| ((x * 4 + y * 2) % 256) as u8);
    let gray = Palette::gray(256);
    dither_io::encode_png(&Indexed::new(indices, gray), 1).unwrap()
}

fn noise_png(seed: u64) -> Vec<u8> {
    let indices = Plane::from_fn(64, 32, |x, y| (hash::coord(seed, x, y, 0) >> 56) as u8);
    dither_io::encode_png(&Indexed::new(indices, Palette::gray(256)), 1).unwrap()
}

/// `image → dither`, showing the dither's result.
fn project(palette: &str, algorithm: &str) -> Json {
    json!({
        "schema_version": 1,
        "compositions": {"main": {
            "name": "Main", "width": 64, "height": 32, "fps": [30, 1], "duration": [10, 1],
            "nodes": {
                "image": {"kind": "source.image", "version": 1, "params": {"asset": {"const": "photo"}}},
                "dither": {"kind": "halftone.dither", "version": 1, "params": {
                    "palette": {"const": palette}, "algorithm": {"const": algorithm}
                }},
            },
            "edges": [{"from": {"node": "image", "port": "image"}, "to": {"node": "dither", "port": "image"}}],
            "outputs": [{"node": "dither", "port": "indexed"}],
        }},
    })
}

fn set_param(param: &str, value: impl Into<Json>) -> Json {
    let value: Json = value.into();
    json!({"op": "set_param", "comp": "main", "node": "dither", "param": param, "value": {"const": value}})
}

/// A session driven by hand: jobs wait in a queue until a test runs them.
struct Hand {
    core: Core,
    jobs: VecDeque<Work>,
    control: Vec<Json>,
    frames: Vec<Frame>,
    next_id: u32,
    now: f64,
}

impl Hand {
    fn new(engine: &Arc<Engine>) -> Self {
        Self {
            core: engine.session(),
            jobs: VecDeque::new(),
            control: Vec::new(),
            frames: Vec::new(),
            next_id: 0,
            now: 0.0,
        }
    }

    fn take(&mut self, outputs: Vec<Output>) {
        for output in outputs {
            match output {
                Output::Control(json) => self.control.push(serde_json::from_str(&json).unwrap()),
                Output::Frame(frame) => self.frames.push(frame),
                Output::Run(work) => self.jobs.push_back(work),
            }
        }
    }

    fn input(&mut self, input: Input) {
        let outputs = self.core.handle(input, self.now);
        self.take(outputs);
    }

    /// Sends a request and returns its id.
    fn request(&mut self, method: &str, params: impl Into<Json>) -> u32 {
        self.next_id += 1;
        let id = self.next_id;
        let params: Json = params.into();
        let text = json!({"id": id, "method": method, "params": params}).to_string();
        self.input(Input::Control(text));
        id
    }

    fn answer(&self, id: u32) -> Option<&Json> {
        self.control.iter().find(|m| m["id"] == json!(id))
    }

    fn result(&mut self, method: &str, params: Json) -> Json {
        let id = self.request(method, params);
        self.run_all();
        let answer = self
            .answer(id)
            .unwrap_or_else(|| panic!("no answer to {method}"))
            .clone();
        assert!(answer.get("error").is_none(), "{method}: {answer}");
        answer["result"].clone()
    }

    fn put(&mut self, id: &str, bytes: Vec<u8>) -> Json {
        self.input(Input::Blob { id: id.into(), bytes });
        self.result(
            "asset/put",
            json!({"id": id, "kind": "image", "name": format!("{id}.png")}),
        )
    }

    /// Runs the oldest waiting job and hands back what it sent.
    fn run_one(&mut self) -> bool {
        let Some(work) = self.jobs.pop_front() else {
            return false;
        };
        let partials = Mutex::new(Vec::new());
        let done = work.run(&NoClock, &|frame| partials.lock().unwrap().push(frame));
        for frame in partials.into_inner().unwrap() {
            self.input(Input::Done(Box::new(Done::Partial(frame))));
        }
        self.input(Input::Done(Box::new(done)));
        true
    }

    fn run_all(&mut self) {
        while self.run_one() {}
    }

    fn events(&self, method: &str) -> Vec<&Json> {
        self.control.iter().filter(|m| m["method"] == json!(method)).collect()
    }
}

fn hello_and_photo(hand: &mut Hand) {
    let hello = hand.result("engine/hello", json!({"protocol": PROTOCOL}));
    assert_eq!(hello["protocol"], json!(PROTOCOL));
    let put = hand.put("photo", png());
    assert_eq!(
        put["image"],
        json!({"width": 64, "height": 32, "format": "png", "alpha": false})
    );
    assert_eq!(put["hash"].as_str().unwrap().len(), 64);
}

#[test]
fn color_management_follows_each_project_and_invalidates_cached_renders() {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder};
    use moxcms::{ColorProfile, ToneReprCurve};

    let mut profile = ColorProfile::new_srgb();
    let linear = ToneReprCurve::Parametric(vec![1.0]);
    profile.red_trc = Some(linear.clone());
    profile.green_trc = Some(linear.clone());
    profile.blue_trc = Some(linear);
    profile.cicp = None;
    let mut png = Vec::new();
    let mut encoder = PngEncoder::new(&mut png);
    encoder.set_icc_profile(profile.encode().unwrap()).unwrap();
    encoder
        .write_image(&[128, 128, 128], 1, 1, ExtendedColorType::Rgb8)
        .unwrap();

    let engine = engine();
    let mut managed = Hand::new(&engine);
    let mut plain = Hand::new(&engine);
    for (hand, enabled) in [(&mut managed, true), (&mut plain, false)] {
        let mut doc = project("1bit", "threshold");
        doc["settings"] = json!({"seed":0, "color_management":enabled});
        doc["compositions"]["main"]["width"] = json!(1);
        doc["compositions"]["main"]["height"] = json!(1);
        doc["compositions"]["main"]["outputs"] = json!([{"node":"image", "port":"image"}]);
        hand.put("photo", png.clone());
        hand.result("doc/set", json!({"rev":1, "project":doc}));
        hand.result("view/open", json!({"view":1, "spec":{"comp":"main"}}));
    }
    assert_eq!(engine.assets().len(), 1, "raw bytes remain shared");
    assert_eq!(managed.frames.last().unwrap().payload, [188, 188, 188, 255]);
    assert_eq!(plain.frames.last().unwrap().payload, [128, 128, 128, 255]);
    for (rev, enabled, expected) in [(2, false, 128), (3, true, 188)] {
        managed.result(
            "doc/patch",
            json!({"rev":rev, "ops":[{
                "op":"set_settings", "settings":{"seed":0, "color_management":enabled}
            }]}),
        );
        assert_eq!(
            managed.frames.last().unwrap().payload,
            [expected, expected, expected, 255]
        );
    }
    plain.result("view/open", json!({"view":1, "spec":{"comp":"main"}}));
    assert_eq!(plain.frames.last().unwrap().payload, [128, 128, 128, 255]);
}

#[test]
fn release_cancels_waiting_puts_and_rejects_in_flight_completions() {
    for bytes_first in [false, true] {
        let engine = engine();
        let mut hand = Hand::new(&engine);
        if bytes_first {
            hand.input(Input::Blob {
                id: "photo".into(),
                bytes: png(),
            });
        }
        let id = hand.request("asset/put", json!({"id":"photo", "kind":"image", "name":"photo.png"}));
        let release = hand.request("asset/release", json!({"id":"photo"}));
        assert!(hand.answer(release).unwrap().get("result").is_some());
        if !bytes_first {
            hand.input(Input::Blob {
                id: "photo".into(),
                bytes: png(),
            });
        }
        hand.run_all();
        assert_eq!(hand.answer(id).unwrap()["error"]["code"], json!("failed"));
        assert_eq!(engine.assets().len(), 0);
        hand.now = 20_000.0;
        hand.input(Input::Tick);
        assert_eq!(hand.control.iter().filter(|m| m["id"] == json!(id)).count(), 1);
        // Other uploads and reimports still work with bytes sent before control.
        assert!(hand.put("photo", png()).get("hash").is_some());
    }
}

#[test]
fn a_newer_put_supersedes_an_old_job_before_the_new_bytes_arrive() {
    let engine = engine();
    let mut hand = Hand::new(&engine);
    hand.input(Input::Blob {
        id: "photo".into(),
        bytes: png(),
    });
    let params = json!({"id":"photo", "kind":"image", "name":"photo.png"});
    let old = hand.request("asset/put", params.clone());
    let new = hand.request("asset/put", params);
    hand.run_all();
    assert_eq!(hand.answer(old).unwrap()["error"]["code"], json!("failed"));
    assert!(hand.answer(new).is_none());
    hand.input(Input::Blob {
        id: "photo".into(),
        bytes: noise_png(17),
    });
    hand.run_all();
    assert!(hand.answer(new).unwrap().get("result").is_some());
}

#[test]
fn messages_in_frames_out() {
    let engine = engine();
    let mut hand = Hand::new(&engine);
    hello_and_photo(&mut hand);
    let applied = hand.result("doc/set", json!({"rev": 1, "project": project("gameboy", "bayer-8")}));
    assert_eq!(applied, json!({"status": "applied", "rev": 1}));
    hand.result("view/open", json!({"view": 7, "spec": {"comp": "main"}}));

    let frame = hand.frames.last().expect("a frame");
    assert_eq!(frame.header.view, 7);
    assert_eq!(frame.header.rev, 1);
    assert_eq!(frame.header.format, FrameFormat::Indexed8 { colors: 4 });
    assert_eq!((frame.header.size, frame.header.scale), ([64, 32], 1));
    assert_eq!(frame.payload.len(), 4 * 3 + 64 * 32);
    assert!(frame.payload[12..].iter().all(|&i| i < 4));
    assert!(!frame.header.partial);
    let kinds: Vec<&str> = frame.header.timings.iter().map(|t| t.kind.as_str()).collect();
    assert_eq!(kinds, ["source.image", "halftone.dither"]);
    // The header goes out on control too.
    let event = hand.events("view/frame");
    assert_eq!(
        event.last().unwrap()["params"]["generation"],
        json!(frame.header.generation)
    );

    // A patch renders again without being asked.
    let applied = hand.result("doc/patch", json!({"rev": 2, "ops": [set_param("scale", json!(2))]}));
    assert_eq!(applied["status"], json!("applied"));
    let frame = hand.frames.last().unwrap();
    assert_eq!(
        (frame.header.rev, frame.header.size, frame.header.scale),
        (2, [32, 16], 2)
    );
    let timings = &frame.header.timings;
    assert!(
        timings.iter().any(|t| t.kind == "source.image" && t.cached),
        "{timings:?}"
    );

    // Refused patches name the operation at fault and change nothing.
    let bad = hand.result(
        "doc/patch",
        json!({"rev": 3, "ops": [set_param("scale", json!(3)), set_param("nope", json!(1))]}),
    );
    assert_eq!(bad["status"], json!("rejected"));
    assert_eq!(bad["op"], json!(1));
    let stale = hand.result("doc/patch", json!({"rev": 2, "ops": []}));
    assert_eq!(
        (stale["status"].as_str(), stale["op"].as_null()),
        (Some("rejected"), Some(()))
    );
    assert_eq!(hand.core.rev(), 2);

    let stats = hand.result("cache/stats", json!({}));
    assert!(stats["entries"].as_u64().unwrap() >= 2);
    assert_eq!(stats["assets"], json!(1));
    let caps = hand.result("system/capabilities", json!({}));
    assert_eq!(caps["protocol"], json!(PROTOCOL));
    assert!(caps["frame_formats"].as_array().unwrap().contains(&json!("indexed8")));
    let list = hand.result("registry/list", json!({}));
    let nodes = list["nodes"].as_array().unwrap();
    assert!(nodes.iter().any(|n| n["kind"] == json!("halftone.dither")));
    assert!(
        list["palettes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == json!("gameboy"))
    );
}

#[test]
fn bad_requests_are_refused() {
    let engine = engine();
    let mut hand = Hand::new(&engine);
    let id = hand.request("engine/hello", json!({"protocol": PROTOCOL + 1}));
    assert_eq!(hand.answer(id).unwrap()["error"]["code"], json!("bad_params"));
    let id = hand.request("view/render", json!({}));
    assert_eq!(hand.answer(id).unwrap()["error"]["code"], json!("unknown_method"));
    let id = hand.request(
        "doc/set",
        json!({"rev": 1, "project": {"schema_version": 1, "compositions": 5}}),
    );
    assert_eq!(hand.answer(id).unwrap()["error"]["code"], json!("bad_params"));
    let id = hand.request("doc/patch", json!({"rev": 1, "ops": [{"op": "explode"}]}));
    assert_eq!(hand.answer(id).unwrap()["error"]["code"], json!("bad_params"));
    hand.input(Input::Control("{nope".into()));
    assert_eq!(hand.events("engine/log").len(), 1);
}

#[test]
fn patches_during_a_job_coalesce() {
    let engine = engine();
    let mut hand = Hand::new(&engine);
    hello_and_photo(&mut hand);
    hand.result(
        "doc/set",
        json!({"rev": 1, "project": project("1bit", "floyd-steinberg")}),
    );
    hand.request("view/open", json!({"view": 1, "spec": {"comp": "main"}}));
    assert_eq!(hand.jobs.len(), 1);
    // A drag: three patches while the first job runs. None starts a job of its own.
    for (rev, strength) in [(2, 0.9), (3, 0.8), (4, 0.7)] {
        hand.request(
            "doc/patch",
            json!({"rev": rev, "ops": [set_param("strength", json!(strength))]}),
        );
    }
    assert_eq!(hand.jobs.len(), 1);
    assert!(!hand.jobs[0].cancel().unwrap().is_cancelled(), "a drag shows something");
    // The first job's frame shows, then one job renders the latest document.
    hand.run_one();
    assert_eq!(hand.frames.iter().map(|f| f.header.rev).collect::<Vec<_>>(), [1]);
    assert_eq!(hand.jobs.len(), 1);
    hand.run_all();
    assert_eq!(hand.frames.iter().map(|f| f.header.rev).collect::<Vec<_>>(), [1, 4]);
}

#[test]
fn closing_a_view_cancels_its_job() {
    let engine = engine();
    let mut hand = Hand::new(&engine);
    hello_and_photo(&mut hand);
    hand.result("doc/set", json!({"rev": 1, "project": project("1bit", "atkinson")}));
    hand.request("view/open", json!({"view": 1, "spec": {"comp": "main"}}));
    let cancel = hand.jobs[0].cancel().unwrap().clone();
    hand.request("view/close", json!({"view": 1}));
    assert!(cancel.is_cancelled());
    hand.run_all();
    assert!(hand.frames.is_empty());
    assert!(hand.events("view/failed").is_empty());

    // Moving a view in time cancels its job and starts another.
    hand.request("view/open", json!({"view": 2, "spec": {"comp": "main"}}));
    let first = hand.jobs[0].cancel().unwrap().clone();
    hand.request(
        "view/open",
        json!({"view": 2, "spec": {"comp": "main", "time": [1, 2]}}),
    );
    assert!(first.is_cancelled());
    hand.run_all();
    assert_eq!(hand.frames.len(), 1);
    assert_eq!(hand.frames[0].header.time, dither_graph::Rational::new(1, 2).unwrap());
}

#[test]
fn an_expression_drives_a_parameter() {
    let engine = engine();
    let mut hand = Hand::new(&engine);
    let project = json!({
        "schema_version": 1,
        "compositions": {"main": {
            "name": "Main", "width": 8, "height": 8, "fps": [30, 1], "duration": [10, 1],
            "nodes": {
                "base": {"kind": "source.value", "version": 1, "params": {"value": {"const": 3}}},
                "wave": {"kind": "source.value", "version": 1, "params": {
                    "value": {"expr": "t * 2 + param(\"base.value\") + frame / 100.0"}
                }},
            },
            "outputs": [{"node": "wave", "port": "value"}],
        }},
    });
    hand.result("doc/set", json!({"rev": 1, "project": project}));
    hand.result(
        "view/open",
        json!({"view": 1, "spec": {"comp": "main", "time": [1, 2]}}),
    );
    let value = |frame: &Frame| match &frame.header.format {
        FrameFormat::Signal {
            value: SignalValue::Scalar(v),
        } => *v,
        other => panic!("not a scalar: {other:?}"),
    };
    assert!((value(hand.frames.last().unwrap()) - 4.15).abs() < 1e-9);
    hand.result(
        "view/open",
        json!({"view": 1, "spec": {"comp": "main", "time": [2, 1]}}),
    );
    assert!((value(hand.frames.last().unwrap()) - 7.6).abs() < 1e-9);

    // A broken expression blames its node.
    let op = json!({"op": "set_param", "comp": "main", "node": "wave", "param": "value", "value": {"expr": "t +"}});
    hand.result("doc/patch", json!({"rev": 2, "ops": [op]}));
    let failed = hand.events("view/failed");
    assert_eq!(failed.last().unwrap()["params"]["node"], json!("wave"));
}

#[test]
fn an_asset_feeds_the_image_node() {
    let engine = engine();
    let mut hand = Hand::new(&engine);
    hand.result("doc/set", json!({"rev": 1, "project": project("1bit", "bayer-4")}));
    hand.result("view/open", json!({"view": 1, "spec": {"comp": "main"}}));
    // No asset yet: the view fails, blaming the image node.
    let failed = hand.events("view/failed");
    assert_eq!(failed.last().unwrap()["params"]["node"], json!("image"));
    assert!(hand.frames.is_empty());

    // The request comes before its bytes: it waits for them, and the view renders once they land.
    let id = hand.request(
        "asset/put",
        json!({"id": "photo", "kind": "image", "name": "photo.png"}),
    );
    assert!(hand.answer(id).is_none());
    hand.input(Input::Blob {
        id: "photo".into(),
        bytes: noise_png(1),
    });
    hand.run_all();
    assert_eq!(hand.answer(id).unwrap()["result"]["image"]["width"], json!(64));
    assert_eq!(hand.frames.len(), 1);
    let first = hand.frames[0].payload.clone();

    // New bytes under the same id render again, differently.
    hand.put("photo", noise_png(2));
    assert_eq!(hand.frames.len(), 2);
    assert_ne!(hand.frames[1].payload, first);

    // Bytes that never come are given up on.
    let id = hand.request("asset/put", json!({"id": "late", "kind": "image", "name": "late.png"}));
    hand.now = 20_000.0;
    hand.input(Input::Tick);
    assert_eq!(hand.answer(id).unwrap()["error"]["code"], json!("bad_params"));

    // Files that are not images are refused, and released assets are gone.
    hand.input(Input::Blob {
        id: "junk".into(),
        bytes: vec![1, 2, 3],
    });
    let id = hand.request("asset/put", json!({"id": "junk", "kind": "image", "name": "junk.png"}));
    hand.run_all();
    assert_eq!(hand.answer(id).unwrap()["error"]["code"], json!("failed"));
    hand.result("asset/release", json!({"id": "photo"}));
    hand.result("doc/patch", json!({"rev": 2, "ops": [set_param("scale", json!(2))]}));
    assert_eq!(hand.events("view/failed").len(), 2);
}

#[test]
fn a_panic_fails_the_view_and_the_session_goes_on() {
    let engine = engine();
    let mut hand = Hand::new(&engine);
    hello_and_photo(&mut hand);
    let mut doc = project("gameboy", "bayer-4");
    doc["compositions"]["main"]["nodes"]["boom"] = json!({"kind": "test.boom", "version": 1});
    hand.result("doc/set", json!({"rev": 1, "project": doc}));
    hand.result(
        "view/open",
        json!({"view": 1, "spec": {"comp": "main", "target": {"node": "boom", "port": "out"}}}),
    );
    let failed = hand.events("view/failed");
    let failed = &failed.last().unwrap()["params"];
    assert_eq!(failed["node"], json!("boom"));
    assert_eq!(failed["error"]["type"], json!("panic"));
    assert!(failed["message"].as_str().unwrap().contains("kaboom"));
    assert!(hand.frames.is_empty());

    hand.result("view/open", json!({"view": 1, "spec": {"comp": "main"}}));
    assert_eq!(hand.frames.len(), 1);
    hand.result("doc/patch", json!({"rev": 2, "ops": [set_param("scale", json!(4))]}));
    assert_eq!(hand.frames.len(), 2);
}

#[test]
fn progressive_nodes_send_partial_frames() {
    let engine = engine();
    let mut hand = Hand::new(&engine);
    let project = json!({
        "schema_version": 1,
        "compositions": {"main": {
            "name": "Main", "width": 8, "height": 8, "fps": [30, 1], "duration": [10, 1],
            "nodes": {"p": {"kind": "test.progressive", "version": 1}},
            "outputs": [{"node": "p", "port": "out"}],
        }},
    });
    hand.result("doc/set", json!({"rev": 1, "project": project}));
    hand.result("view/open", json!({"view": 1, "spec": {"comp": "main"}}));
    let seen: Vec<(bool, Json)> = hand
        .frames
        .iter()
        .map(|f| {
            (
                f.header.partial,
                serde_json::to_value(&f.header.format).unwrap()["value"]["scalar"].clone(),
            )
        })
        .collect();
    assert_eq!(seen, [(true, json!(1.0)), (true, json!(2.0)), (false, json!(3.0))]);
    let generation = hand.frames[0].header.generation;
    assert!(hand.frames.iter().all(|f| f.header.generation == generation));

    // A cancelled job's partial results do not show.
    hand.request(
        "view/open",
        json!({"view": 1, "spec": {"comp": "main", "time": [1, 1]}}),
    );
    hand.request("view/close", json!({"view": 1}));
    let before = hand.frames.len();
    hand.run_all();
    assert_eq!(hand.frames.len(), before);
}

/// Collects what a threaded session sends.
struct Channel(mpsc::Sender<Result<String, Frame>>);

impl Sink for Channel {
    fn control(&self, json: String) {
        let _ = self.0.send(Ok(json));
    }
    fn frame(&self, frame: Frame) {
        let _ = self.0.send(Err(frame));
    }
}

#[test]
fn a_session_on_its_thread() {
    let engine = engine();
    let (tx, rx) = mpsc::channel();
    let session = Session::start(&engine, Channel(tx)).unwrap();
    // Bytes first, then the request, as the two channels allow.
    session.put_asset("photo".into(), png());
    session.send(
        json!({"id": 1, "method": "asset/put", "params": {"id": "photo", "kind": "image", "name": "p.png"}})
            .to_string(),
    );
    session.send(
        json!({"id": 2, "method": "doc/set", "params": {"rev": 1, "project": project("pico-8", "floyd-steinberg")}})
            .to_string(),
    );
    session.send(json!({"id": 3, "method": "view/open", "params": {"view": 1, "spec": {"comp": "main"}}}).to_string());
    let mut answers = Vec::new();
    let frame = loop {
        match rx.recv_timeout(Duration::from_secs(30)).expect("the session answers") {
            Ok(json) => answers.push(serde_json::from_str::<Json>(&json).unwrap()),
            Err(frame) => break frame,
        }
    };
    assert_eq!(frame.header.format, FrameFormat::Indexed8 { colors: 16 });
    assert!(
        answers
            .iter()
            .any(|a| a["id"] == json!(1) && a["result"]["image"]["width"] == json!(64))
    );
    assert!(
        answers
            .iter()
            .any(|a| a["id"] == json!(2) && a["result"]["status"] == json!("applied"))
    );

    // Dropping the session ends its thread, which lets go of the sink.
    drop(session);
    loop {
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("the session thread did not end"),
        }
    }
}

#[test]
fn an_animated_image_plays_as_a_video() {
    // Four frames of a twelfth of a second, the first all black and each after it one shade lighter.
    let shades: Vec<Indexed> = (0..4u8)
        .map(|k| Indexed::new(Plane::new(8, 4, k), Palette::gray(4)))
        .collect();
    let twelfth = dither_graph::Rational::new(1, 12).unwrap();
    let frames: Vec<_> = shades.iter().map(|p| dither_io::Frame::new(p, twelfth)).collect();
    // APNG keeps the delays exactly; GIF would round them to hundredths.
    let apng = dither_io::encode_animation(&frames, dither_io::Format::Png, &Default::default()).unwrap();

    let engine = engine();
    let mut hand = Hand::new(&engine);
    hand.result("engine/hello", json!({"protocol": PROTOCOL}));
    let put = hand.put("clip", apng.bytes);
    assert_eq!(
        put["image"]["motion"],
        json!({"frames": 4, "duration": [1, 3], "fps": [12, 1]})
    );
    // A still image says nothing of motion.
    assert!(hand.put("photo", png())["image"].get("motion").is_none());

    let project = json!({
        "schema_version": 1,
        "compositions": {"main": {
            "name": "Main", "width": 8, "height": 4, "fps": [12, 1], "duration": [1, 3],
            "nodes": {"clip": {"kind": "source.video", "version": 1, "params": {"asset": {"const": "clip"}}}},
            "outputs": [{"node": "clip", "port": "image"}],
        }},
    });
    hand.result("doc/set", json!({"rev": 1, "project": project}));
    let mut lightness = Vec::new();
    for (view, time) in [
        (1, json!([0, 1])),
        (2, json!([1, 6])),
        (3, json!([1, 4])),
        (4, json!([5, 12])),
    ] {
        hand.result(
            "view/open",
            json!({"view": view, "spec": {"comp": "main", "time": time}}),
        );
        let frame = hand
            .frames
            .iter()
            .rev()
            .find(|f| f.header.view == view)
            .expect("a frame");
        assert_eq!(frame.header.format, FrameFormat::Rgba8);
        lightness.push(frame.payload[0]);
    }
    // Frames 0, 2 and 3, then the loop comes round to frame 1 again.
    assert!(
        lightness[0] < lightness[1] && lightness[1] < lightness[2],
        "{lightness:?}"
    );
    assert!(
        lightness[3] > lightness[0] && lightness[3] < lightness[1],
        "{lightness:?}"
    );
}
