//! `analysis.*` through `dither_nodes::testing::run`, and flicker through the evaluator so its
//! state carries from frame to frame.

use std::sync::Arc;

use dither_base::clock::NoClock;
use dither_base::{CancelToken, Cell, CharGrid, Plane, hash};
use dither_color::{Indexed, Palette};
use dither_graph::doc::Edge;
use dither_graph::eval::Env;
use dither_graph::{
    Cache, Composition, NoAssets, NodeInstance, PortRef, Project, Quality, Rational, Request, Signal, StateStore,
    Value, evaluate,
};
use dither_nodes::builtins;
use dither_nodes::common::image_of;
use dither_nodes::testing::{chart, ramp, run};
use serde_json::json;

fn scalar(value: &Value) -> f64 {
    match value.as_signal() {
        Some(Signal::Scalar(v)) => *v,
        other => panic!("not a scalar: {other:?}"),
    }
}

fn vector(value: &Value) -> Vec<f64> {
    match value.as_signal() {
        Some(Signal::Vector(v)) => v.clone(),
        other => panic!("not a vector: {other:?}"),
    }
}

fn gray(plane: Plane<f32>) -> Value {
    Value::Image(Arc::new(image_of(vec![plane], None).unwrap()))
}

fn indexed(palette: Palette, indices: Plane<u8>, scale: u32) -> Value {
    Value::Indexed {
        image: Arc::new(Indexed::new(indices, palette)),
        scale,
    }
}

#[test]
fn histogram_counts_sum_to_the_pixels() {
    let r = builtins();
    let out = run(&r, "analysis.histogram", &[("bins", json!(32))], &[Some(chart(40, 25))]).unwrap();
    let picture = out[0].as_image().unwrap();
    assert_eq!((picture.width(), picture.height()), (256, 128));
    let bins = vector(&out[1]);
    assert_eq!(bins.len(), 32);
    assert_eq!(bins.iter().sum::<f64>(), 1000.0);
    let rgb = run(
        &r,
        "analysis.histogram",
        &[("channel", json!("rgb"))],
        &[Some(chart(40, 25))],
    )
    .unwrap();
    let bins = vector(&rgb[1]);
    assert_eq!(bins.len(), 3 * 256);
    for channel in bins.chunks(256) {
        assert_eq!(channel.iter().sum::<f64>(), 1000.0);
    }
    // A ramp of sRGB code values fills the bins evenly.
    let even = run(&r, "analysis.histogram", &[("bins", json!(16))], &[Some(ramp(256, 2))]).unwrap();
    assert_eq!(vector(&even[1]), [32.0; 16]);
}

#[test]
fn scopes_draw() {
    let r = builtins();
    let wave = run(
        &r,
        "analysis.waveform",
        &[("parade", json!(true))],
        &[Some(chart(64, 32))],
    )
    .unwrap();
    let image = wave[0].as_image().unwrap();
    assert_eq!((image.width(), image.height()), (256, 128));
    assert!(image.planes()[0].as_slice().iter().any(|&v| v > 0.5));
    let scope = run(
        &r,
        "analysis.vectorscope",
        &[("size", json!(128))],
        &[Some(chart(64, 32))],
    )
    .unwrap();
    let image = scope[0].as_image().unwrap();
    assert_eq!((image.width(), image.height()), (128, 128));
    // A chart of every hue and lightness reaches far from the middle, all the way round.
    let mut quadrants = [0u32; 4];
    for y in 0..128u32 {
        for x in 0..128u32 {
            let (dx, dy) = (x as f32 - 63.5, y as f32 - 63.5);
            let lit = image.planes().iter().any(|p| p.get(x, y) > 0.05);
            if lit && dx.hypot(dy) > 24.0 {
                quadrants[usize::from(dx > 0.0) + 2 * usize::from(dy > 0.0)] += 1;
            }
        }
    }
    assert!(quadrants.iter().all(|&n| n > 10), "{quadrants:?}");
    // A gray image stays in the middle.
    let gray_scope = run(
        &r,
        "analysis.vectorscope",
        &[("size", json!(128))],
        &[Some(ramp(64, 8))],
    )
    .unwrap();
    let g = gray_scope[0].as_image().unwrap();
    let far = (0..128u32)
        .flat_map(|y| (0..128u32).map(move |x| (x, y)))
        .filter(|&(x, y)| (x as f32 - 63.5).hypot(y as f32 - 63.5) > 4.0)
        .filter(|&(x, y)| g.planes()[0].get(x, y) > 0.1)
        .count();
    assert_eq!(far, 0);
}

#[test]
fn perceptual_error_is_zero_for_identical_images_and_grows_with_noise() {
    let r = builtins();
    let base = Plane::from_fn(64, 48, |x, y| (x + 2 * y) as f32 / 160.0);
    let noisy = |amount: f32| {
        gray(Plane::from_fn(64, 48, |x, y| {
            base.get(x, y) + amount * (hash::to_unit(hash::coord(11, x, y, 0)) - 0.5)
        }))
    };
    let original = gray(base.clone());
    for model in ["nasanen", "gaussian"] {
        let same = run(
            &r,
            "analysis.error",
            &[("model", json!(model))],
            &[Some(original.clone()), Some(original.clone())],
        )
        .unwrap();
        assert_eq!(scalar(&same[1]), 0.0);
        assert_eq!(scalar(&same[2]), 0.0);
        let mut last = 0.0;
        for amount in [0.05, 0.2, 0.6] {
            let out = run(
                &r,
                "analysis.error",
                &[("model", json!(model))],
                &[Some(original.clone()), Some(noisy(amount))],
            )
            .unwrap();
            let mse = scalar(&out[1]);
            assert!(mse > last, "{model} {amount}: {mse} after {last}");
            last = mse;
            let heat = out[0].as_image().unwrap();
            assert_eq!((heat.width(), heat.height()), (64, 48));
        }
    }
    // A dithered result at half size is enlarged before comparing; a darker one shows its tone shift.
    let darker = gray(Plane::new(32, 24, 0.0));
    let out = run(&r, "analysis.error", &[], &[Some(original), Some(darker)]).unwrap();
    assert!(scalar(&out[2]) < -0.3);
}

#[test]
fn palette_and_character_usage() {
    let r = builtins();
    let image = indexed(Palette::gray(4), Plane::from_fn(4, 2, |x, _| u8::from(x == 0) * 3), 1);
    let fractions = run(&r, "analysis.palette_usage", &[], &[Some(image.clone())]).unwrap();
    assert_eq!(vector(&fractions[0]), [0.75, 0.0, 0.0, 0.25]);
    assert_eq!(scalar(&fractions[1]), 2.0);
    let counts = run(
        &r,
        "analysis.palette_usage",
        &[("fraction", json!(false))],
        &[Some(image)],
    )
    .unwrap();
    assert_eq!(vector(&counts[0]), [6.0, 0.0, 0.0, 2.0]);

    let mut grid = CharGrid::new(4, 1, (8, 16), 0);
    for (i, c) in "#. #".chars().enumerate() {
        grid.cells[i] = Cell::new(c, 0xffffff, 0);
    }
    let out = run(&r, "analysis.char_usage", &[], &[Some(Value::CharGrid(Arc::new(grid)))]).unwrap();
    // Two of '#', one each of '.' and ' ': 1.5 bits per cell.
    assert!((scalar(&out[0]) - 1.5).abs() < 1e-12);
    assert!((scalar(&out[1]) - 1.5 / 3f64.log2()).abs() < 1e-12);
    assert_eq!(scalar(&out[2]), 3.0);
}

/// Runs `analysis.flicker` over `frames` results (with `sources` connected when given) through
/// the evaluator, returning the rates.
fn flicker_rates(results: Vec<Value>, sources: Option<Vec<Value>>) -> Vec<f64> {
    use std::sync::Mutex;

    use dither_graph::{FnNode, NodeMeta, PortType, Registry};

    // A source node that plays back the given values one per frame.
    let mut registry: Registry = builtins();
    let results = Arc::new(Mutex::new(results));
    let sources = Arc::new(Mutex::new(sources));
    let (r2, s2) = (results.clone(), sources.clone());
    registry
        .register(FnNode::new(
            NodeMeta::new("test.frames", 1, "Frames")
                .output("indexed", "Result", PortType::Indexed)
                .output("image", "Source", PortType::Image)
                .caps(dither_graph::Capabilities::GLOBAL.time_varying()),
            move |cx, _, _| {
                let i = cx.frame as usize;
                let result = r2.lock().unwrap()[i].clone();
                let source = s2
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map_or_else(|| gray(Plane::new(1, 1, 0.0)), |s| s[i].clone());
                Ok(vec![result, source])
            },
        ))
        .unwrap();
    let frames = results.lock().unwrap().len();
    let connected = sources.lock().unwrap().is_some();
    let mut comp = Composition::new("main", 16, 16);
    comp.fps = Rational::from_int(10);
    comp.nodes.insert("frames".into(), NodeInstance::new("test.frames", 1));
    comp.nodes
        .insert("flicker".into(), NodeInstance::new("analysis.flicker", 1));
    comp.edges.push(Edge {
        from: PortRef::new("frames", "indexed"),
        to: PortRef::new("flicker", "indexed"),
    });
    if connected {
        comp.edges.push(Edge {
            from: PortRef::new("frames", "image"),
            to: PortRef::new("flicker", "source"),
        });
    }
    let mut project = Project::default();
    project.compositions.insert("main".into(), comp);
    project.check(&registry).unwrap();
    let cache = Cache::new(16 << 20);
    let cancel = CancelToken::new();
    let states = StateStore::default();
    let env = Env {
        registry: &registry,
        cache: &cache,
        assets: &NoAssets,
        expressions: None,
        cancel: &cancel,
        clock: &NoClock,
        states: Some(&states),
        partial: None,
    };
    (0..frames as i64)
        .map(|frame| {
            let request = Request {
                comp: "main".into(),
                target: Some(PortRef::new("flicker", "rate")),
                time: Rational::of_frame(frame, Rational::from_int(10)),
                quality: Quality::Preview,
            };
            scalar(&evaluate(&project, &request, &env).unwrap().value)
        })
        .collect()
}

#[test]
fn flicker_is_zero_for_identical_frames() {
    let palette = Palette::gray(2);
    let still = indexed(palette.clone(), Plane::from_fn(8, 8, |x, y| ((x + y) % 2) as u8), 2);
    assert_eq!(flicker_rates(vec![still.clone(); 4], None), [0.0; 4]);

    // A pattern that inverts each frame flickers everywhere.
    let other = indexed(palette.clone(), Plane::from_fn(8, 8, |x, y| ((x + y + 1) % 2) as u8), 2);
    let rates = flicker_rates(vec![still.clone(), other.clone(), still.clone()], None);
    assert_eq!(rates, [0.0, 1.0, 1.0]);

    // Changes where the source moved are not flicker: the right half of the source changes.
    let moving = |v: f32| gray(Plane::from_fn(16, 16, |x, _| if x >= 8 { v } else { 0.5 }));
    let half_change = indexed(
        palette,
        Plane::from_fn(8, 8, |x, y| ((x + y + u32::from(x >= 4)) % 2) as u8),
        2,
    );
    let rates = flicker_rates(vec![still, half_change], Some(vec![moving(0.1), moving(0.9)]));
    assert_eq!(rates, [0.0, 0.0]);

    // The heatmap comes out at the composition size of the result.
    let r = builtins();
    let one = indexed(Palette::gray(2), Plane::new(8, 4, 0), 3);
    let out = run(&r, "analysis.flicker", &[], &[Some(one), None]).unwrap();
    let heat = out[0].as_image().unwrap();
    assert_eq!((heat.width(), heat.height()), (24, 12));
    assert_eq!(scalar(&out[1]), 0.0);
}
