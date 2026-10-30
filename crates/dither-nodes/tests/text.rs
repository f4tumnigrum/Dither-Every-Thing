//! `text.*` nodes and `convert.chargrid_to_image`, run through the registry.

use std::collections::HashMap;
use std::sync::Arc;

use dither_algo_text::encode::ans::{self, AnsOptions};
use dither_algo_text::{AnsiColors, mosaic};
use dither_base::{CancelToken, Cell, CharGrid, Image, cell_flags};
use dither_graph::{Assets, EvalCx, NoAssets, NodeError, Registry, Value};
use dither_nodes::testing::{chart, ramp, run, run_with};
use serde_json::json;

/// Assets from memory.
#[derive(Default)]
struct Files(HashMap<String, Arc<[u8]>>);

impl Files {
    fn with(mut self, id: &str, bytes: &[u8]) -> Self {
        self.0.insert(id.into(), Arc::from(bytes));
        self
    }
}

impl Assets for Files {
    fn image(&self, id: &str) -> Result<Arc<Image>, String> {
        Err(format!("{id} is not an image"))
    }

    fn bytes(&self, id: &str) -> Result<Arc<[u8]>, String> {
        self.0.get(id).cloned().ok_or_else(|| format!("no asset {id}"))
    }

    fn hash(&self, id: &str) -> Option<u128> {
        self.0.get(id).map(|b| u128::from(xxhash_rust::xxh3::xxh3_64(b)))
    }
}

/// The text nodes and the sources they need, kept apart from the other families so a broken
/// node elsewhere cannot hide these results.
fn builtins() -> Registry {
    let mut r = Registry::new();
    dither_nodes::source::register(&mut r).unwrap();
    dither_nodes::text::register(&mut r).unwrap();
    r
}

fn grid(value: &Value) -> &CharGrid {
    match value {
        Value::CharGrid(g) => g,
        other => panic!("not a grid: {:?}", other.port_type()),
    }
}

fn row(g: &CharGrid, r: u32) -> String {
    g.row(r).iter().map(Cell::char).collect()
}

#[test]
fn ascii_follows_the_ramp() {
    let registry = builtins();
    let out = run(
        &registry,
        "text.ascii",
        &[
            ("matcher", json!("luminance")),
            ("roles", json!("mono")),
            ("charset", json!("custom")),
            ("custom", json!(" .:-=+*#%@")),
            ("columns", json!(20)),
        ],
        &[Some(ramp(160, 40)), None, None, None],
    )
    .unwrap();
    let g = grid(&out[0]);
    assert_eq!(g.cols, 20);
    let first = row(g, 0);
    assert!(first.starts_with(' ') && first.ends_with('@'), "{first}");
}

#[test]
fn every_matcher_and_mode_runs() {
    let registry = builtins();
    for matcher in ["luminance", "structure", "edges", "fit"] {
        for (roles, depth) in [
            ("mono", "truecolor"),
            ("foreground", "xterm256"),
            ("both", "ansi16"),
            ("both", "palette"),
        ] {
            for feedback in ["none", "diffuse", "ordered"] {
                let out = run(
                    &registry,
                    "text.ascii",
                    &[
                        ("matcher", json!(matcher)),
                        ("roles", json!(roles)),
                        ("depth", json!(depth)),
                        ("feedback", json!(feedback)),
                        ("columns", json!(12)),
                    ],
                    &[Some(chart(96, 64)), None, None, None],
                )
                .unwrap_or_else(|e| panic!("{matcher} {roles} {depth} {feedback}: {e}"));
                let g = grid(&out[0]);
                assert_eq!(g.cols, 12);
                if depth == "ansi16" {
                    assert!(
                        g.cells
                            .iter()
                            .all(|c| c.has(cell_flags::INDEXED) && c.fg < 16 && c.bg < 16)
                    );
                }
            }
        }
    }
}

#[test]
fn a_connected_atlas_and_palette_are_used() {
    let registry = builtins();
    // The built-in 8 × 8 font at 8 px, with only the height given: the width comes from the font.
    let atlas = run(
        &registry,
        "text.atlas",
        &[
            ("charset", json!("shades")),
            ("font_size", json!(8.0)),
            ("cell_height", json!(16)),
        ],
        &[],
    )
    .unwrap();
    let Value::Glyphs(glyphs) = &atlas[0] else { panic!() };
    assert_eq!(glyphs.cell, (8, 16));
    assert_eq!(glyphs.len(), 5);
    let palette = run(
        &registry,
        "source.palette",
        &[("palette", json!("#000000,#ff0000,#ffffff"))],
        &[],
    )
    .unwrap();
    let out = run(
        &registry,
        "text.ascii",
        &[
            ("matcher", json!("fit")),
            ("roles", json!("both")),
            ("columns", json!(10)),
        ],
        &[
            Some(chart(80, 80)),
            Some(atlas[0].clone()),
            Some(palette[0].clone()),
            None,
        ],
    )
    .unwrap();
    let g = grid(&out[0]);
    assert_eq!((g.cell, g.atlas), ((8, 16), glyphs.id));
    let allowed = [0x000000, 0xff0000, 0xffffff];
    assert!(
        g.cells
            .iter()
            .all(|c| allowed.contains(&c.fg) && allowed.contains(&c.bg))
    );
    assert!(g.cells.iter().all(|c| " ░▒▓█".contains(c.char())));
}

#[test]
fn hysteresis_keeps_state_between_frames() {
    let registry = builtins();
    let def = registry.latest("text.ascii").unwrap();
    assert_eq!(
        def.meta().caps.temporal,
        dither_graph::Temporal::Stateful { preroll: 0 }
    );
    // Two frames through one context, which keeps the node's state as the evaluator does.
    let frames = |hysteresis: f64| {
        let params = def
            .meta()
            .defaults(&[("hysteresis", json!(hysteresis)), ("columns", json!(10))]);
        let cancel = CancelToken::new();
        let mut cx = EvalCx::standalone(&cancel, &NoAssets);
        cx.comp_size = (80, 80);
        let mut eval = |image: Value| {
            let out = def.eval(&mut cx, &[Some(image), None, None, None], &params).unwrap();
            grid(&out[0]).clone()
        };
        (eval(chart(80, 80)), eval(ramp(80, 80)))
    };
    let (first, fresh) = frames(0.0);
    let (held_first, held) = frames(2.0);
    // The first frame has nothing to hold on to.
    assert_eq!(first, held_first);
    let same = |a: &CharGrid, b: &CharGrid| a.cells.iter().zip(&b.cells).filter(|(x, y)| x.ch == y.ch).count();
    assert_ne!(held, fresh);
    assert!(
        same(&held, &first) > same(&fresh, &first),
        "{} {}",
        same(&held, &first),
        same(&fresh, &first)
    );
}

#[test]
fn blocks_fit_two_colours_exactly() {
    let registry = builtins();
    // Quadrant halves of red and blue: every cell fits exactly with ▌ or ▐ (or ▀ ▄).
    let image = {
        let planes = (0..3)
            .map(|c| {
                dither_base::Plane::from_fn(32, 32, |x, _| match (x % 8 < 4, c) {
                    (true, 0) | (false, 2) => 1.0,
                    _ => 0.0,
                })
            })
            .collect();
        Value::Image(Arc::new(
            Image::new(dither_base::Layout::Rgb, dither_base::Transfer::Linear, planes).unwrap(),
        ))
    };
    for blocks in ["half", "quadrants", "sextants", "octants", "teletext"] {
        let out = run(
            &registry,
            "text.blocks",
            &[
                ("blocks", json!(blocks)),
                ("columns", json!(4)),
                ("cell_height", json!(8)),
            ],
            &[Some(image.clone()), None],
        )
        .unwrap();
        let g = grid(&out[0]);
        for c in &g.cells {
            let colours = [c.fg, c.bg];
            assert!(
                colours.contains(&0xff0000) && colours.contains(&0x0000ff),
                "{blocks} {c:?}"
            );
        }
    }
}

#[test]
fn braille_packs_dots() {
    let registry = builtins();
    let out = run(
        &registry,
        "text.braille",
        &[("columns", json!(16)), ("dither", json!("threshold"))],
        &[Some(ramp(64, 64))],
    )
    .unwrap();
    let g = grid(&out[0]);
    assert_eq!(g.cols, 16);
    assert!(g.cells.iter().all(|c| mosaic::braille_bits(c.char()).is_some()));
    assert_eq!(g.get(0, 0).char(), '\u{2800}');
    assert_eq!(g.get(15, 0).char(), '\u{28ff}');
}

#[test]
fn figlet_renders_inline_and_built_in_fonts() {
    let registry = builtins();
    let builtin = run(&registry, "text.figlet", &[("text", json!("Hi"))], &[]).unwrap();
    let g = grid(&builtin[0]);
    assert_eq!(g.rows, 4);
    assert!(g.cells.iter().any(|c| c.char() == '█'));

    let mut flf = String::from("flf2a$ 2 2 4 -1 1\nTiny font.\n");
    for code in 32u32..=126 {
        let rows = if code == u32::from(b'H') {
            ["H H", "HHH"]
        } else {
            ["", ""]
        };
        flf.push_str(&format!("{}@\n{}@@\n", rows[0], rows[1]));
    }
    let assets = Files::default().with("tiny", flf.as_bytes());
    let out = run_with(
        &registry,
        "text.figlet",
        &[("font", json!("tiny")), ("text", json!("HH"))],
        &[],
        &assets,
    )
    .unwrap();
    let g = grid(&out[0]);
    assert_eq!(row(g, 0), "H HH H");
    assert_eq!(row(g, 1), "HHHHHH");
}

#[test]
fn portrait_fills_text_in_order() {
    let registry = builtins();
    let out = run(
        &registry,
        "text.portrait",
        &[("text", json!("ABC")), ("columns", json!(8))],
        &[Some(chart(64, 32)), None],
    )
    .unwrap();
    let g = grid(&out[0]);
    assert_eq!(&row(g, 0)[..6], "ABCABC");
}

#[test]
fn ansi_art_imports_and_draws() {
    let registry = builtins();
    let mut art = CharGrid::new(80, 2, (8, 16), 0);
    for (i, c) in art.cells.iter_mut().enumerate() {
        let ch = ['░', '▒', '▓', '█', 'A'][i % 5];
        *c = Cell {
            ch: ch as u32 | cell_flags::INDEXED,
            fg: (i % 16) as u32,
            bg: (i % 8) as u32,
        };
    }
    let bytes = ans::write(
        &art,
        &AnsOptions {
            colors: AnsiColors::Vga,
            ..AnsOptions::default()
        },
    );
    let assets = Files::default().with("art", &bytes);
    let out = run_with(&registry, "text.import_ansi", &[("asset", json!("art"))], &[], &assets).unwrap();
    let g = grid(&out[0]);
    assert_eq!((g.cols, g.rows), (80, 2));
    for (a, b) in g.cells.iter().zip(&art.cells) {
        assert_eq!((a.char(), a.fg, a.bg), (b.char(), b.fg, b.bg));
    }

    // Drawn at glyph size, then at the composition size.
    let image = run(
        &registry,
        "convert.chargrid_to_image",
        &[("size", json!("glyphs")), ("ansi", json!("vga"))],
        &[Some(out[0].clone()), None],
    )
    .unwrap();
    let Value::Image(image) = &image[0] else { panic!() };
    assert_eq!((image.width(), image.height()), (640, 32));
    let fitted = run(
        &registry,
        "convert.chargrid_to_image",
        &[],
        &[Some(out[0].clone()), None],
    )
    .unwrap();
    assert_eq!(fitted[0].size(), Some((80, 2)));
}

#[test]
fn missing_assets_and_inputs_are_errors() {
    let registry = builtins();
    let err = run(&registry, "text.import_ansi", &[], &[]).unwrap_err();
    assert!(matches!(err, NodeError::Failed(_)));
    let err = run(&registry, "text.ascii", &[], &[None, None, None, None]).unwrap_err();
    assert!(matches!(err, NodeError::MissingInput(_)));
}
