use std::sync::Arc;

use dither_base::clock::NoClock;
use dither_base::{CancelToken, Image, Layout, Plane, Transfer};
use dither_color::{Indexed, Palette};
use dither_graph::eval::Env;
use dither_graph::{
    Cache, Composition, NoAssets, NodeInstance, PortRef, Project, Quality, Rational, Request, StateStore, Value,
    evaluate,
};
use dither_nodes::builtins;
use dither_nodes::testing::{chart, ramp, run};
use serde_json::{Value as Json, json};

fn image_of(value: &Value) -> &Image {
    value.as_image().expect("an image")
}

fn indexed(width: u32, height: u32, palette: &str) -> Value {
    let palette = Palette::named(palette).unwrap();
    let len = palette.len() as u32;
    let indices = Plane::from_fn(width, height, |x, y| ((x + y * width) % len) as u8);
    Value::Indexed {
        image: Arc::new(Indexed::new(indices, palette)),
        scale: 1,
    }
}

/// Settings under which each effect leaves its input as it is.
fn identities() -> Vec<(&'static str, Vec<(&'static str, Json)>)> {
    vec![
        ("fx.upscale", vec![("factor", json!(1))]),
        (
            "fx.pixel_grid",
            vec![("cell", json!(1)), ("fill", json!(1.0)), ("grid", json!(0.0))],
        ),
        (
            "fx.crt",
            vec![
                ("curvature", json!(0.0)),
                ("convergence", json!([0.0, 0.0])),
                ("scanlines", json!(0.0)),
                ("mask", json!("none")),
                ("bloom", json!(0.0)),
                ("brightness", json!(1.0)),
                ("vignette", json!(0.0)),
                ("persistence", json!(0.0)),
            ],
        ),
        (
            "fx.lcd",
            vec![
                ("cell", json!(1)),
                ("gap", json!(0.0)),
                ("grid_opacity", json!(0.0)),
                ("ghosting", json!(0.0)),
            ],
        ),
        (
            "fx.led",
            vec![
                ("cell", json!(1)),
                ("radius", json!(0.5)),
                ("softness", json!(0.0)),
                ("levels", json!(0)),
                ("off", json!(0.0)),
                ("glow", json!(0.0)),
            ],
        ),
        (
            "fx.eink",
            vec![
                ("levels", json!(0)),
                ("black", json!(0.0)),
                ("white", json!(1.0)),
                ("saturation", json!(1.0)),
                ("ghosting", json!(0.0)),
            ],
        ),
        (
            "fx.print",
            vec![
                ("misregister_m", json!([0.0, 0.0])),
                ("misregister_y", json!([0.0, 0.0])),
                ("dot_gain", json!(0.0)),
                ("bleed", json!(0.0)),
                ("grain", json!(0.0)),
                ("paper", json!("#ffffff")),
                ("texture", json!(0.0)),
                ("fibres", json!(0.0)),
            ],
        ),
        (
            "fx.film",
            vec![
                ("grain", json!(0.0)),
                ("aberration", json!(0.0)),
                ("halation", json!(0.0)),
            ],
        ),
        (
            "fx.glitch",
            vec![
                ("shift", json!([0.0, 0.0])),
                ("jitter", json!(0.0)),
                ("block_shift", json!(0.0)),
            ],
        ),
    ]
}

/// The chart as the RGB image every effect returns.
fn chart_image() -> Value {
    chart(24, 16)
}

#[test]
fn identity_parameters_change_nothing() {
    let registry = builtins();
    let source = chart_image();
    for (kind, params) in identities() {
        let out = run(&registry, kind, &params, &[Some(source.clone())]).unwrap();
        assert_eq!(image_of(&out[0]), image_of(&source), "{kind}");
    }
}

#[test]
fn defaults_run_and_keep_the_size() {
    let registry = builtins();
    for (kind, _) in identities() {
        let out = run(&registry, kind, &[], &[Some(chart_image())]).unwrap();
        let size = image_of(&out[0]).width();
        let expected = if kind == "fx.upscale" { 48 } else { 24 };
        assert_eq!(size, expected, "{kind}");
        let meta = registry.latest(kind).unwrap().meta();
        assert!(meta.caps.display_stage, "{kind}");
    }
}

#[test]
fn upscale_is_exact() {
    let registry = builtins();
    let source = ramp(7, 5);
    let out = run(
        &registry,
        "fx.upscale",
        &[("factor", json!(3))],
        &[Some(source.clone())],
    )
    .unwrap();
    let (a, b) = (image_of(&source), image_of(&out[0]));
    assert_eq!((b.width(), b.height(), b.layout()), (21, 15, Layout::Gray));
    for y in 0..15 {
        for x in 0..21 {
            assert_eq!(
                b.planes()[0].get(x, y).to_bits(),
                a.planes()[0].get(x / 3, y / 3).to_bits()
            );
        }
    }

    // A result at pixel size 2, enlarged 4 more times: blocks of 8 in its palette's colours.
    let Value::Indexed { image, .. } = indexed(5, 3, "pico-8") else {
        unreachable!()
    };
    let with_scale = Value::Indexed {
        image: image.clone(),
        scale: 2,
    };
    let out = run(
        &registry,
        "fx.upscale_indexed",
        &[("factor", json!(4))],
        &[Some(with_scale)],
    )
    .unwrap();
    let rgb = image_of(&out[0]);
    assert_eq!((rgb.width(), rgb.height()), (40, 24));
    for y in 0..24 {
        for x in 0..40 {
            let color = image.palette().colors()[usize::from(image.indices().get(x / 8, y / 8))].linear();
            for (plane, c) in rgb.planes().iter().zip(color) {
                assert_eq!(plane.get(x, y).to_bits(), c.to_bits());
            }
        }
    }
}

#[test]
fn upscale_refuses_what_would_not_fit() {
    let registry = builtins();
    let huge = Value::Image(Arc::new(
        Image::new(Layout::Gray, Transfer::Linear, vec![Plane::new(8192, 4096, 0.5)]).unwrap(),
    ));
    let err = run(&registry, "fx.upscale", &[("factor", json!(16))], &[Some(huge)]).unwrap_err();
    assert!(err.to_string().contains("larger than"), "{err}");
}

#[test]
fn palette_cycling_returns_to_the_start_after_a_period() {
    let registry = builtins();
    let source = indexed(8, 4, "pico-8");
    let Value::Indexed { image: original, .. } = &source else {
        unreachable!()
    };
    let ranges = ("ranges", json!("1-4:2, 8-15:-4"));
    // The common period is 2 s: 4 steps at 2 per second, 8 steps at 4 per second.
    let def = registry.latest("fx.palette_cycle").unwrap();
    let cancel = CancelToken::new();
    let at = |seconds: f64, blend: bool| -> Arc<Indexed> {
        let mut params = def.meta().defaults(&[]);
        params.set(ranges.0, ranges.1.clone());
        params.set("blend", json!(blend));
        let mut cx = dither_graph::EvalCx::standalone(&cancel, &NoAssets);
        cx.time = Rational::new((seconds * 1000.0).round() as i64, 1000).unwrap();
        let out = def.eval(&mut cx, &[Some(source.clone())], &params).unwrap();
        match &out[0] {
            Value::Indexed { image, .. } => image.clone(),
            _ => panic!("not indexed"),
        }
    };
    for blend in [false, true] {
        let start = at(0.0, blend);
        assert_eq!(&*start, &**original, "t = 0");
        assert_ne!(at(0.5, blend).palette(), original.palette());
        assert_eq!(at(2.0, blend).palette(), original.palette(), "one period");
        assert_eq!(at(4.0, blend).palette(), original.palette(), "two periods");
        assert_eq!(at(1.3, blend).indices(), original.indices(), "indices stay");
    }
    // Through `run` (t = 0) it is the identity too.
    let out = run(&registry, "fx.palette_cycle", &[ranges], &[Some(source.clone())]).unwrap();
    let Value::Indexed { image, scale } = &out[0] else {
        panic!()
    };
    assert_eq!((&**image, *scale), (&**original, 1));
    assert!(
        run(
            &registry,
            "fx.palette_cycle",
            &[("ranges", json!("1-x"))],
            &[Some(source)]
        )
        .is_err()
    );
}

#[test]
fn seeded_effects_are_reproducible() {
    let registry = builtins();
    let source = chart_image();
    let cases: [(&str, Vec<(&str, Json)>); 4] = [
        ("fx.crt", vec![("noise", json!(0.3))]),
        ("fx.print", vec![("grain", json!(0.5)), ("fibres", json!(0.5))]),
        ("fx.film", vec![("grain", json!(0.5))]),
        (
            "fx.glitch",
            vec![
                ("jitter_rate", json!(0.5)),
                ("block_rate", json!(0.5)),
                ("block_width", json!(4)),
            ],
        ),
    ];
    for (kind, params) in cases {
        let a = run(&registry, kind, &params, &[Some(source.clone())]).unwrap();
        let b = run(&registry, kind, &params, &[Some(source.clone())]).unwrap();
        assert_eq!(image_of(&a[0]), image_of(&b[0]), "{kind}");
        let mut other = params.clone();
        other.push(("seed", json!(12345)));
        let c = run(&registry, kind, &other, &[Some(source.clone())]).unwrap();
        assert_ne!(image_of(&a[0]), image_of(&c[0]), "{kind}: the seed changes nothing");
        assert_eq!(
            registry.latest(kind).unwrap().meta().caps.determinism,
            dither_graph::Determinism::Seeded,
            "{kind}"
        );
    }
}

/// A composition where a solid that is white until `switch` seconds and black after feeds `kind`.
fn flash(kind: &str, params: &[(&str, Json)]) -> Project {
    let mut comp = Composition::new("main", 4, 4);
    comp.fps = Rational::from_int(10);
    let mut solid = NodeInstance::new("source.solid", 1);
    solid.params.insert(
        "color".into(),
        dither_graph::ParamValue::Keyed(vec![
            dither_graph::param::Keyframe {
                time: Rational::ZERO,
                value: json!("#ffffff"),
                interp: dither_graph::param::Interp::Step,
            },
            dither_graph::param::Keyframe {
                time: Rational::new(1, 10).unwrap(),
                value: json!("#000000"),
                interp: dither_graph::param::Interp::Step,
            },
        ]),
    );
    comp.nodes.insert("src".into(), solid);
    let mut fx = NodeInstance::new(kind, 1);
    for (id, value) in params {
        fx = fx.with(id, value.clone());
    }
    comp.nodes.insert("fx".into(), fx);
    comp.edges.push(dither_graph::doc::Edge {
        from: PortRef::new("src", "image"),
        to: PortRef::new("fx", "image"),
    });
    comp.outputs = vec![PortRef::new("fx", "image")];
    let mut project = Project::default();
    project.compositions.insert("main".into(), comp);
    project
}

/// The red channel at a pixel for frames 0 to `frames - 1`, evaluated in order with state.
fn play(project: &Project, frames: i64) -> Vec<f32> {
    let registry = builtins();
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
    (0..frames)
        .map(|frame| {
            let request = Request {
                comp: "main".into(),
                target: None,
                time: Rational::new(frame, 10).unwrap(),
                quality: Quality::Final,
            };
            let out = evaluate(project, &request, &env).unwrap();
            image_of(&out.value).planes()[0].get(1, 1)
        })
        .collect()
}

#[test]
fn stateful_persistence_decays_as_configured() {
    let crt = flash(
        "fx.crt",
        &[
            ("curvature", json!(0.0)),
            ("convergence", json!([0.0, 0.0])),
            ("scanlines", json!(0.0)),
            ("mask", json!("none")),
            ("bloom", json!(0.0)),
            ("brightness", json!(1.0)),
            ("vignette", json!(0.0)),
            ("persistence", json!(0.5)),
        ],
    );
    let red = play(&crt, 5);
    assert_eq!(red, [1.0, 0.5, 0.25, 0.125, 0.0625]);

    let lcd = flash(
        "fx.lcd",
        &[("cell", json!(1)), ("gap", json!(0.0)), ("ghosting", json!(0.25))],
    );
    let red = play(&lcd, 4);
    let expected = [1.0f32, 0.25, 0.0625, 0.015625];
    for (got, want) in red.iter().zip(expected) {
        assert!((got - want).abs() < 1e-6, "{red:?}");
    }

    let eink = flash(
        "fx.eink",
        &[
            ("levels", json!(0)),
            ("black", json!(0.0)),
            ("white", json!(1.0)),
            ("saturation", json!(1.0)),
            ("ghosting", json!(0.5)),
            ("refresh", json!(3)),
        ],
    );
    // Frame 3 is a full refresh, which clears the ghost.
    assert_eq!(play(&eink, 5), [1.0, 0.5, 0.25, 0.0, 0.0]);

    for kind in ["fx.crt", "fx.lcd", "fx.eink"] {
        let caps = builtins().latest(kind).unwrap().meta().caps;
        assert!(
            matches!(caps.temporal, dither_graph::Temporal::Stateful { .. }),
            "{kind}"
        );
    }
}

#[test]
fn effects_look_like_their_devices() {
    let registry = builtins();
    let white = Value::Image(Arc::new(
        Image::new(Layout::Gray, Transfer::Linear, vec![Plane::new(12, 12, 1.0)]).unwrap(),
    ));
    // Scanlines darken alternate rows of a white screen.
    let out = run(
        &registry,
        "fx.crt",
        &[
            ("scanlines", json!(1.0)),
            ("scanline_period", json!(4.0)),
            ("mask", json!("none")),
            ("curvature", json!(0.0)),
            ("bloom", json!(0.0)),
            ("vignette", json!(0.0)),
            ("brightness", json!(1.0)),
            ("convergence", json!([0.0, 0.0])),
        ],
        &[Some(white.clone())],
    )
    .unwrap();
    let g = &image_of(&out[0]).planes()[1];
    assert_eq!((g.get(5, 0), g.get(5, 2)), (0.0, 1.0));

    // An LED board shows dots with dark corners.
    let out = run(
        &registry,
        "fx.led",
        &[("cell", json!(6)), ("glow", json!(0.0))],
        &[Some(white.clone())],
    )
    .unwrap();
    let r = &image_of(&out[0]).planes()[0];
    assert!(r.get(3, 3) > 0.9 && r.get(0, 0) < 0.1);

    // E-ink cannot show white whiter than its paper.
    let out = run(&registry, "fx.eink", &[], &[Some(white)]).unwrap();
    assert!((image_of(&out[0]).planes()[0].get(0, 0) - 0.6).abs() < 1e-6);
}
