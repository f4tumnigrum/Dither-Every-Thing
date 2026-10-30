//! `filter.*`, `edge.*`, `geom.*` and `resize.*` through `dither_nodes::testing::run`: flat inputs
//! stay flat, alpha does not bleed, edges land where they should, geometry moves pixels exactly, and
//! neighbourhood nodes ask for the halo their parameters need.

#![expect(clippy::float_cmp, reason = "geometry and pixel art copy samples exactly")]

use std::sync::Arc;

use dither_base::{Image, Layout, Plane, Rect, Transfer};
use dither_graph::node::RoiNeed;
use dither_graph::{PortType, Spatial, Value};
use dither_nodes::builtins;
use dither_nodes::common::image_of;
use dither_nodes::testing::{chart, ramp, run};
use serde_json::{Value as Json, json};

const IMAGE_FILTERS: [&str; 9] = [
    "filter.blur",
    "filter.box_blur",
    "filter.bilateral",
    "filter.guided",
    "filter.median",
    "filter.kuwahara",
    "filter.unsharp",
    "filter.denoise",
    "filter.morphology",
];

fn out(kind: &str, params: &[(&str, Json)], inputs: &[Option<Value>]) -> Vec<Value> {
    run(&builtins(), kind, params, inputs).unwrap_or_else(|e| panic!("{kind}: {e}"))
}

fn image_out(kind: &str, params: &[(&str, Json)], inputs: &[Option<Value>]) -> Arc<Image> {
    out(kind, params, inputs)[0]
        .as_image()
        .unwrap_or_else(|| panic!("{kind}: not an image"))
        .clone()
}

fn gray(width: u32, height: u32, f: impl FnMut(u32, u32) -> f32) -> Value {
    Value::Image(Arc::new(
        image_of(vec![Plane::from_fn(width, height, f)], None).unwrap(),
    ))
}

fn rgb(width: u32, height: u32, color: [f32; 3]) -> Value {
    let planes = color.map(|c| Plane::new(width, height, c)).to_vec();
    Value::Image(Arc::new(image_of(planes, None).unwrap()))
}

fn max_difference(a: &Image, b: &Image) -> f32 {
    assert_eq!(a.planes().len(), b.planes().len());
    a.planes()
        .iter()
        .zip(b.planes())
        .flat_map(|(a, b)| a.as_slice().iter().zip(b.as_slice()).map(|(x, y)| (x - y).abs()))
        .fold(0.0, f32::max)
}

fn as_image(value: &Value) -> &Arc<Image> {
    value.as_image().expect("an image")
}

#[test]
fn every_node_is_registered_with_its_ports() {
    let registry = builtins();
    let kinds = [
        ("filter.blur", PortType::Image),
        ("filter.box_blur", PortType::Image),
        ("filter.bilateral", PortType::Image),
        ("filter.guided", PortType::Image),
        ("filter.median", PortType::Image),
        ("filter.kuwahara", PortType::Image),
        ("filter.unsharp", PortType::Image),
        ("filter.denoise", PortType::Image),
        ("filter.morphology", PortType::Image),
        ("filter.morphology_mask", PortType::Mask),
        ("filter.etf", PortType::Image),
        ("edge.sobel", PortType::Image),
        ("edge.canny", PortType::Mask),
        ("edge.dog", PortType::Image),
        ("edge.xdog", PortType::Image),
        ("edge.structure_tensor", PortType::Image),
        ("geom.crop", PortType::Image),
        ("geom.rotate", PortType::Image),
        ("geom.flip", PortType::Image),
        ("geom.perspective", PortType::Image),
        ("geom.tile", PortType::Image),
        ("geom.offset", PortType::Image),
        ("resize.resize", PortType::Image),
        ("resize.pixel_art", PortType::Image),
    ];
    for (kind, output) in kinds {
        let meta = registry.latest(kind).unwrap_or_else(|| panic!("no {kind}")).meta();
        assert_eq!(meta.outputs[0].ty, output, "{kind}");
    }
    assert_eq!(registry.latest("edge.sobel").unwrap().meta().outputs.len(), 2);
}

#[test]
fn neighbourhood_nodes_ask_for_the_halo_their_parameters_need() {
    let registry = builtins();
    let roi = |kind: &str, params: &[(&str, Json)]| {
        let def = registry.latest(kind).unwrap();
        let p = def.meta().defaults(params);
        def.input_roi(Rect::new(10, 10, 32, 32), &p)
    };
    assert_eq!(roi("filter.blur", &[("sigma", json!(2.0))]), RoiNeed::Grow(6));
    assert_eq!(roi("filter.blur", &[("sigma", json!(0.0))]), RoiNeed::Grow(0));
    assert_eq!(
        roi("filter.box_blur", &[("radius", json!(3)), ("passes", json!(2))]),
        RoiNeed::Grow(6)
    );
    assert_eq!(roi("filter.median", &[("radius", json!(5))]), RoiNeed::Grow(5));
    assert_eq!(
        roi("filter.kuwahara", &[("mode", json!("classic")), ("radius", json!(4))]),
        RoiNeed::Grow(4)
    );
    assert_eq!(
        roi(
            "filter.morphology",
            &[("operation", json!("open")), ("radius", json!(3))]
        ),
        RoiNeed::Grow(6)
    );
    assert_eq!(roi("filter.denoise", &[]), RoiNeed::Grow(4));
    assert_eq!(roi("edge.sobel", &[]), RoiNeed::Grow(1));
    assert_eq!(roi("edge.canny", &[]), RoiNeed::Whole);
    assert_eq!(
        roi("geom.crop", &[("x", json!(5)), ("y", json!(7))]),
        RoiNeed::Region(Rect::new(15, 17, 32, 32))
    );
    // The static radius covers every parameter setting.
    for kind in IMAGE_FILTERS
        .iter()
        .chain(&["filter.etf", "edge.dog", "edge.xdog", "edge.structure_tensor"])
    {
        let def = registry.latest(kind).unwrap();
        let Spatial::Neighborhood { radius } = def.meta().caps.spatial else {
            panic!("{kind} is not a neighbourhood node");
        };
        if let RoiNeed::Grow(r) = def.input_roi(Rect::new(0, 0, 8, 8), &def.meta().defaults(&[])) {
            assert!(r <= radius, "{kind}: {r} > {radius}");
        }
    }
}

#[test]
fn filters_keep_flat_images_flat() {
    let flat = rgb(24, 18, [0.2, 0.4, 0.6]);
    let flat_image = as_image(&flat).clone();
    for kind in IMAGE_FILTERS {
        for params in [vec![], vec![("mode", json!("classic"))]] {
            if kind != "filter.kuwahara" && !params.is_empty() {
                continue;
            }
            let result = image_out(kind, &params, &[Some(flat.clone()), None]);
            assert_eq!(result.layout(), Layout::Rgb, "{kind}");
            assert!(max_difference(&result, &flat_image) < 1e-4, "{kind} {params:?}");
        }
    }
    let mask = Value::Mask(Arc::new(Plane::new(9, 9, 0.5f32)));
    let result = out(
        "filter.morphology_mask",
        &[("operation", json!("close"))],
        &[Some(mask)],
    );
    assert!(
        result[0]
            .as_mask()
            .unwrap()
            .as_slice()
            .iter()
            .all(|&v| (v - 0.5).abs() < 1e-7)
    );
}

#[test]
fn blurs_do_not_bleed_transparent_color() {
    // Left half opaque gray, right half transparent but holding bright red.
    let (w, h) = (20, 10);
    let color = |c: f32| Plane::from_fn(w, h, move |x, _| if x < 10 { 0.5 } else { c });
    let alpha = Plane::from_fn(w, h, |x, _| if x < 10 { 1.0 } else { 0.0 });
    let image = Image::new(
        Layout::Rgba,
        Transfer::Linear,
        vec![color(1.0), color(0.0), color(0.0), alpha],
    )
    .unwrap();
    let value = Value::Image(Arc::new(image));
    for kind in [
        "filter.blur",
        "filter.box_blur",
        "filter.bilateral",
        "filter.median",
        "filter.kuwahara",
    ] {
        let result = image_out(kind, &[], &[Some(value.clone()), None]);
        assert_eq!(result.layout(), Layout::Rgba, "{kind}");
        let [r, g, ..] = result.planes() else { panic!() };
        let alpha = result.alpha().unwrap();
        for x in 0..10 {
            if alpha.get(x, 5) > 0.01 {
                assert!((r.get(x, 5) - 0.5).abs() < 1e-3, "{kind} red at {x}: {}", r.get(x, 5));
                assert!((g.get(x, 5) - 0.5).abs() < 1e-3, "{kind} green at {x}");
            }
        }
        // Alpha itself spreads across the boundary.
        if kind == "filter.blur" {
            assert!(alpha.get(10, 5) > 0.1 && alpha.get(9, 5) < 0.9);
        }
    }
}

#[test]
fn smoothing_reduces_noise() {
    let noisy = gray(40, 40, |x, y| {
        let base = if x < 20 { 0.2 } else { 0.7 };
        base + 0.15 * (dither_base::hash::to_unit(dither_base::hash::coord(3, x, y, 0)) - 0.5)
    });
    let roughness = |image: &Image| -> f32 {
        let p = &image.planes()[0];
        p.rows()
            .map(|r| r[..18].windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>())
            .sum()
    };
    let before = roughness(as_image(&noisy));
    for kind in [
        "filter.blur",
        "filter.bilateral",
        "filter.guided",
        "filter.median",
        "filter.denoise",
    ] {
        let result = image_out(kind, &[], &[Some(noisy.clone()), None]);
        assert!(
            roughness(&result) < 0.7 * before,
            "{kind}: {} vs {before}",
            roughness(&result)
        );
    }
}

#[test]
fn canny_marks_a_step_with_a_one_pixel_line() {
    let step = gray(30, 12, |x, _| if x < 15 { 0.05 } else { 0.9 });
    let result = out("edge.canny", &[], &[Some(step)]);
    let mask = result[0].as_mask().expect("a mask");
    for y in 0..12 {
        let on: Vec<usize> = (0..30).filter(|&x| mask.row(y)[x] > 0.5).collect();
        assert_eq!(on.len(), 1, "row {y}: {on:?}");
    }
}

#[test]
fn edge_flow_fields_run_along_a_straight_edge() {
    let step = gray(32, 24, |x, _| if x < 16 { 0.1 } else { 0.8 });
    let check = |flow: &Image, x: u32, y: u32| {
        assert_eq!(flow.layout(), Layout::Rgb);
        let [fx, fy, s] = flow.planes() else { panic!() };
        let (a, b) = (fx.get(x, y), fy.get(x, y));
        assert!((a * a + b * b - 1.0).abs() < 1e-4);
        assert!(b.abs() > 0.99, "({a}, {b}) at {x},{y}");
        assert!((0.0..=1.0).contains(&s.get(x, y)));
    };
    let etf = image_out("filter.etf", &[], &[Some(step.clone())]);
    for y in [0, 12, 23] {
        for x in [3, 15, 16, 28] {
            check(&etf, x, y);
        }
    }
    let tensor = image_out("edge.structure_tensor", &[], &[Some(step.clone())]);
    check(&tensor, 15, 12);
    assert!(tensor.planes()[2].get(15, 12) > 0.9);
    let sobel = out("edge.sobel", &[], &[Some(step.clone())]);
    let (magnitude, flow) = (as_image(&sobel[0]), as_image(&sobel[1]));
    check(flow, 15, 12);
    // A step of 0.55 in tone: half of it per pixel, doubled, back to linear light.
    let expected = dither_color::transfer::srgb_to_linear(0.55);
    let edge = magnitude.planes()[0].get(15, 12);
    assert!(
        (edge - expected).abs() < 0.02 && magnitude.planes()[0].get(3, 12) == 0.0,
        "{edge} vs {expected}"
    );
    let across = out("edge.sobel", &[("direction", json!("gradient"))], &[Some(step)]);
    // Across the edge, uphill: towards the lighter right side.
    assert!(as_image(&across[1]).planes()[0].get(15, 12) > 0.99);
}

#[test]
fn dog_and_xdog_draw_lines_on_white() {
    let step = gray(40, 10, |x, _| if x < 20 { 0.15 } else { 0.8 });
    for kind in ["edge.dog", "edge.xdog"] {
        let result = image_out(kind, &[], &[Some(step.clone())]);
        let p = &result.planes()[0];
        assert!(
            (p.get(35, 5) - 1.0).abs() < 1e-6,
            "{kind} stays white on the light side"
        );
        assert!(p.get(19, 5) < 0.2, "{kind} draws a line at the edge: {}", p.get(19, 5));
    }
    let raw = image_out(
        "edge.dog",
        &[("output", json!("raw")), ("tau", json!(1.0))],
        &[Some(step)],
    );
    assert!(raw.planes()[0].get(2, 5).abs() < 1e-5 && raw.planes()[0].get(19, 5) < 0.0);
}

#[test]
fn quarter_turns_move_pixels_exactly() {
    let picture = chart(17, 9);
    let source = as_image(&picture).clone();
    let params = |angle: f64| {
        vec![
            ("angle", json!(angle)),
            ("interpolation", json!("nearest")),
            ("expand", json!(true)),
        ]
    };
    let turned = image_out("geom.rotate", &params(90.0), &[Some(picture.clone())]);
    assert_eq!((turned.width(), turned.height()), (9, 17));
    assert_eq!(turned.layout(), Layout::Rgb, "nothing turned transparent");
    let back = image_out("geom.rotate", &params(-90.0), &[Some(Value::Image(turned))]);
    assert_eq!(*back, *source);
    // Turning by 45° leaves the corners transparent.
    let tilted = image_out(
        "geom.rotate",
        &[("angle", json!(45.0)), ("expand", json!(true))],
        &[Some(picture.clone())],
    );
    assert_eq!(tilted.layout(), Layout::Rgba);
    assert!(tilted.alpha().unwrap().get(0, 0) == 0.0);
    let extended = image_out(
        "geom.rotate",
        &[("angle", json!(45.0)), ("outside", json!("extend"))],
        &[Some(picture)],
    );
    assert_eq!(extended.layout(), Layout::Rgb);
}

#[test]
fn flips_crops_tiles_and_offsets() {
    let picture = gray(6, 4, |x, y| (y * 6 + x) as f32 / 24.0);
    let source = as_image(&picture).planes()[0].clone();
    let flipped = image_out("geom.flip", &[], &[Some(picture.clone())]);
    assert_eq!(
        flipped.planes()[0].row(1),
        &source.row(1).iter().rev().copied().collect::<Vec<_>>()[..]
    );
    let cropped = image_out(
        "geom.crop",
        &[("x", json!(2)), ("y", json!(1)), ("width", json!(3))],
        &[Some(picture.clone())],
    );
    assert_eq!((cropped.width(), cropped.height()), (3, 3));
    assert_eq!(cropped.planes()[0].get(0, 0), source.get(2, 1));
    assert!(run(&builtins(), "geom.crop", &[("x", json!(10))], &[Some(picture.clone())]).is_err());
    let grown = image_out(
        "geom.tile",
        &[("mode", json!("grow")), ("columns", json!(3))],
        &[Some(picture.clone())],
    );
    assert_eq!((grown.width(), grown.height()), (18, 8));
    assert_eq!(grown.planes()[0].get(13, 5), source.get(1, 1));
    let fit = image_out("geom.tile", &[], &[Some(picture.clone())]);
    assert_eq!((fit.width(), fit.height()), (6, 4));
    let wrapped = image_out(
        "geom.offset",
        &[("x", json!(2)), ("y", json!(-1))],
        &[Some(picture.clone())],
    );
    assert_eq!(wrapped.planes()[0].get(2, 0), source.get(0, 1));
    let moved = image_out(
        "geom.offset",
        &[("x", json!(2)), ("wrap", json!(false))],
        &[Some(picture)],
    );
    assert_eq!(moved.layout(), Layout::GrayAlpha);
    assert!(moved.alpha().unwrap().get(1, 0) == 0.0 && moved.alpha().unwrap().get(2, 0) == 1.0);
}

#[test]
fn perspective_with_the_image_corners_changes_nothing() {
    let picture = chart(20, 14);
    let same = image_out("geom.perspective", &[], &[Some(picture.clone())]);
    assert!(max_difference(&same, as_image(&picture)) < 1e-5);
    // Pulling the top corners in leaves transparent triangles at the top.
    let keystone = image_out(
        "geom.perspective",
        &[("top_left", json!([0.25, 0.0])), ("top_right", json!([0.75, 0.0]))],
        &[Some(picture.clone())],
    );
    assert_eq!(keystone.layout(), Layout::Rgba);
    let alpha = keystone.alpha().unwrap();
    assert!(alpha.get(0, 0) == 0.0 && alpha.get(10, 1) > 0.99 && alpha.get(10, 7) > 0.99);
    // Straightening the same quadrilateral undoes it, away from the resampled edges.
    let straight = image_out(
        "geom.perspective",
        &[
            ("mode", json!("rectify")),
            ("top_left", json!([0.25, 0.0])),
            ("top_right", json!([0.75, 0.0])),
            ("outside", json!("extend")),
        ],
        &[Some(Value::Image(keystone))],
    );
    assert_eq!((straight.width(), straight.height()), (20, 14));
    let collinear = [
        ("top_left", json!([0.0, 0.0])),
        ("top_right", json!([0.5, 0.5])),
        ("bottom_right", json!([1.0, 1.0])),
    ];
    assert!(run(&builtins(), "geom.perspective", &collinear, &[Some(picture)]).is_err());
}

#[test]
fn resize_by_factor_or_pixels_with_every_method() {
    let picture = ramp(40, 20);
    for method in ["area", "nearest", "bilinear", "bicubic", "mitchell", "lanczos3"] {
        let half = image_out("resize.resize", &[("method", json!(method))], &[Some(picture.clone())]);
        assert_eq!((half.width(), half.height()), (20, 10), "{method}");
        let flat = rgb(12, 8, [0.3, 0.3, 0.3]);
        let big = image_out(
            "resize.resize",
            &[("method", json!(method)), ("factor", json!(2.5))],
            &[Some(flat.clone())],
        );
        assert_eq!((big.width(), big.height()), (30, 20));
        assert!(
            big.planes()
                .iter()
                .all(|p| p.as_slice().iter().all(|v| (v - 0.3).abs() < 1e-5)),
            "{method}"
        );
    }
    let sized = image_out(
        "resize.resize",
        &[("by", json!("pixels")), ("width", json!(10))],
        &[Some(picture.clone())],
    );
    assert_eq!((sized.width(), sized.height()), (10, 5));
    let area = image_out("resize.resize", &[("factor", json!(0.3))], &[Some(picture.clone())]);
    let plane = &as_image(&picture).planes()[0];
    assert_eq!(area.planes()[0], dither_algo_filter::resize(plane, 12, 6));
}

#[test]
fn pixel_art_upscalers_copy_colors() {
    let pattern = [0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    let picture = gray(3, 3, |x, y| pattern[(y * 3 + x) as usize]);
    let doubled = image_out("resize.pixel_art", &[], &[Some(picture.clone())]);
    assert_eq!((doubled.width(), doubled.height()), (6, 6));
    assert_eq!(doubled.planes()[0].row(1), &[0.0, 1.0, 1.0, 1.0, 0.0, 0.0]);
    for (algorithm, size) in [("scale3x", 9), ("scale4x", 12)] {
        let big = image_out(
            "resize.pixel_art",
            &[("algorithm", json!(algorithm))],
            &[Some(picture.clone())],
        );
        assert_eq!((big.width(), big.height()), (size, size));
        assert!(big.planes()[0].as_slice().iter().all(|&v| v == 0.0 || v == 1.0));
    }
}

#[test]
fn kuwahara_modes_and_edges_run_on_color() {
    let picture = chart(32, 24);
    for mode in ["classic", "anisotropic"] {
        let result = image_out("filter.kuwahara", &[("mode", json!(mode))], &[Some(picture.clone())]);
        assert_eq!(
            (result.width(), result.height(), result.layout()),
            (32, 24, Layout::Rgb)
        );
        assert!(
            result
                .planes()
                .iter()
                .all(|p| p.as_slice().iter().all(|v| v.is_finite()))
        );
    }
    for kind in ["edge.xdog", "edge.dog", "filter.etf", "edge.structure_tensor"] {
        let result = image_out(kind, &[], &[Some(picture.clone())]);
        assert_eq!((result.width(), result.height()), (32, 24), "{kind}");
    }
    let guided = image_out("filter.guided", &[], &[Some(picture.clone()), Some(ramp(32, 24))]);
    assert_eq!(guided.layout(), Layout::Rgb);
    assert!(run(&builtins(), "filter.guided", &[], &[Some(picture), Some(ramp(8, 8))]).is_err());
}
