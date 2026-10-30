use dither_base::CancelToken;
use dither_base::clock::NoClock;
use dither_graph::eval::Env;
use dither_graph::{
    Cache, Composition, NoAssets, NodeInstance, PortRef, Project, Quality, Rational, Request, Value, evaluate,
};
use dither_nodes::builtins;
use dither_nodes::testing::{chart, indices, ramp, run};
use serde_json::json;

#[test]
fn source_fit_does_not_mix_hidden_colors_into_visible_pixels() {
    use dither_base::{Image, Layout, Plane, Transfer};

    let planes = [vec![1.0, 0.0], vec![0.0, 0.0], vec![0.0, 1.0], vec![1.0, 0.0]]
        .into_iter()
        .map(|v| Plane::from_vec(2, 1, v).unwrap())
        .collect();
    let image = Image::new(Layout::Rgba, Transfer::Linear, planes).unwrap();
    let fitted = dither_nodes::source::fit(&image, "stretch", 1, 1);
    let pixel: Vec<f32> = fitted.planes().iter().map(|p| p.get(0, 0)).collect();
    assert_eq!(pixel, [1.0, 0.0, 0.0, 0.5]);

    let mut other = image.clone();
    other.samples_mut(2)[1] = 0.0;
    for mode in ["stretch", "contain", "cover"] {
        let a = dither_nodes::source::fit(&image, mode, 3, 2);
        let b = dither_nodes::source::fit(&other, mode, 3, 2);
        assert_eq!(a.alpha(), b.alpha());
        for (x, y) in a.color_planes().iter().zip(b.color_planes()) {
            for ((&x, &y), &alpha) in x.as_slice().iter().zip(y.as_slice()).zip(a.alpha().unwrap().as_slice()) {
                assert!(alpha == 0.0 || (x - y).abs() < 1e-6, "{mode}: hidden RGB leaked");
            }
        }
    }
}

#[test]
fn every_builtin_has_a_valid_schema() {
    let registry = builtins();
    assert!(registry.len() >= 10);
    let schema = serde_json::to_value(registry.schema()).unwrap();
    for node in schema.as_array().unwrap() {
        let kind = node["kind"].as_str().unwrap();
        assert!(kind.contains('.'), "{kind}");
        assert!(!node["outputs"].as_array().unwrap().is_empty(), "{kind} has no outputs");
    }
}

#[test]
fn dither_quantizes_to_the_palette_at_the_pixel_size() {
    let registry = builtins();
    let out = run(
        &registry,
        "halftone.dither",
        &[
            ("algorithm", json!("atkinson")),
            ("palette", json!("gameboy")),
            ("scale", json!(4)),
        ],
        &[Some(ramp(64, 32)), None],
    )
    .unwrap();
    let Value::Indexed { image, scale } = &out[0] else {
        panic!("not indexed")
    };
    assert_eq!((*scale, image.width(), image.height()), (4, 16, 8));
    assert!(image.indices().as_slice().iter().all(|&i| i < 4));

    let colored = run(
        &registry,
        "halftone.dither",
        &[("algorithm", json!("bayer-8")), ("palette", json!("pico-8"))],
        &[Some(chart(48, 32)), None],
    )
    .unwrap();
    let used: std::collections::BTreeSet<u8> = indices(&colored[0]).as_slice().iter().copied().collect();
    assert!(used.len() > 6, "{used:?}");
}

#[test]
fn a_palette_port_overrides_the_parameter() {
    let registry = builtins();
    let palette = run(
        &registry,
        "source.palette",
        &[("palette", json!("#ff0000,#0000ff"))],
        &[],
    )
    .unwrap();
    let out = run(
        &registry,
        "halftone.dither",
        &[],
        &[Some(chart(16, 16)), Some(palette[0].clone())],
    )
    .unwrap();
    let Value::Indexed { image, .. } = &out[0] else {
        panic!()
    };
    assert_eq!(image.palette().len(), 2);
    assert_eq!(image.palette().colors()[0].to_string(), "#ff0000");
}

#[test]
fn a_graph_renders_and_resizing_is_shared_between_dithers() {
    let registry = builtins();
    let mut comp = Composition::new("main", 96, 64);
    comp.nodes.insert("src".into(), NodeInstance::new("source.gradient", 1));
    for (id, algorithm) in [("a", "floyd-steinberg"), ("b", "bayer-4")] {
        comp.nodes.insert(
            id.into(),
            NodeInstance::new("halftone.dither", 1)
                .with("algorithm", json!(algorithm))
                .with("scale", json!(2)),
        );
        comp.edges.push(dither_graph::doc::Edge {
            from: PortRef::new("src", "image"),
            to: PortRef::new(id, "image"),
        });
    }
    comp.outputs = vec![PortRef::new("a", "indexed"), PortRef::new("b", "indexed")];
    let mut project = Project::default();
    project.compositions.insert("main".into(), comp);
    project.check(&registry).unwrap();

    let cache = Cache::new(64 << 20);
    let cancel = CancelToken::new();
    let env = Env {
        registry: &registry,
        cache: &cache,
        assets: &NoAssets,
        expressions: None,
        cancel: &cancel,
        clock: &NoClock,
        states: None,
        partial: None,
    };
    let mut request = Request {
        comp: "main".into(),
        target: Some(PortRef::new("a", "indexed")),
        time: Rational::ZERO,
        quality: Quality::Preview,
    };
    let a = evaluate(&project, &request, &env).unwrap();
    assert_eq!(a.value.size(), Some((48, 32)));
    let misses = cache.stats().misses;
    request.target = Some(PortRef::new("b", "indexed"));
    evaluate(&project, &request, &env).unwrap();
    // b misses its own key and finds the source and the shared working image cached.
    assert_eq!(cache.stats().misses - misses, 1);
}
