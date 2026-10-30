//! Every shader in `shaders/` parses and validates with naga, follows the binding convention of
//! `shaders/README.md`, and declares its uniform struct exactly as the Rust parameter struct is laid
//! out: the same fields in the same order at the same offsets with the same sizes.

use std::collections::BTreeSet;

use dither_algo_fx::shaders::{MODULES, Program, expand, programs};
use dither_algo_fx::uniform::{FieldType, Ty};
use naga::proc::Layouter;
use naga::valid::{Capabilities, ValidationFlags, Validator};
use naga::{AddressSpace, ArraySize, ImageClass, ImageDimension, ScalarKind, ShaderStage, TypeInner, VectorSize};

/// Modules other modules import, which declare no bindings.
const LIBRARIES: [&str; 4] = ["common", "cells", "color", "threshold"];

fn parse(name: &str) -> (String, naga::Module) {
    let source = expand(name).unwrap_or_else(|e| panic!("{name}: {e}"));
    let module = naga::front::wgsl::parse_str(&source)
        .unwrap_or_else(|e| panic!("{name} does not parse:\n{}", e.emit_to_string(&source)));
    (source, module)
}

#[test]
fn every_module_parses_and_validates() {
    for m in MODULES {
        let (source, module) = parse(m.name);
        Validator::new(ValidationFlags::all(), Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{} does not validate:\n{}", m.name, e.emit_to_string(&source)));
    }
}

#[test]
fn every_file_is_listed() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../shaders");
    let files: BTreeSet<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            e.ok()?
                .file_name()
                .into_string()
                .ok()?
                .strip_suffix(".wgsl")
                .map(String::from)
        })
        .collect();
    let listed: BTreeSet<String> = MODULES.iter().map(|m| m.name.to_owned()).collect();
    assert_eq!(files, listed);
    let runnable: BTreeSet<String> = programs().iter().map(|p| p.module.to_owned()).collect();
    let libraries: BTreeSet<String> = LIBRARIES.iter().map(|s| (*s).to_owned()).collect();
    assert_eq!(&runnable | &libraries, listed);
    assert!(runnable.is_disjoint(&libraries));
}

#[test]
fn libraries_declare_no_bindings_or_fragment_stages() {
    for name in LIBRARIES {
        let (_, module) = parse(name);
        assert!(
            module.global_variables.iter().all(|(_, g)| g.binding.is_none()),
            "{name}"
        );
        assert!(
            module.entry_points.iter().all(|e| e.stage == ShaderStage::Vertex),
            "{name}"
        );
    }
}

/// The field type of a naga type, if it is one the uniforms use.
fn field_type(module: &naga::Module, ty: naga::Handle<naga::Type>) -> Option<FieldType> {
    let one = |inner: &TypeInner| -> Option<Ty> {
        match *inner {
            TypeInner::Scalar(s) if s.width == 4 => match s.kind {
                ScalarKind::Float => Some(Ty::F32),
                ScalarKind::Uint => Some(Ty::U32),
                ScalarKind::Sint => Some(Ty::I32),
                _ => None,
            },
            TypeInner::Vector { size, scalar } if scalar.width == 4 => match (size, scalar.kind) {
                (VectorSize::Bi, ScalarKind::Float) => Some(Ty::Vec2F),
                (VectorSize::Bi, ScalarKind::Uint) => Some(Ty::Vec2U),
                (VectorSize::Bi, ScalarKind::Sint) => Some(Ty::Vec2I),
                (VectorSize::Tri, ScalarKind::Float) => Some(Ty::Vec3F),
                (VectorSize::Quad, ScalarKind::Float) => Some(Ty::Vec4F),
                (VectorSize::Quad, ScalarKind::Uint) => Some(Ty::Vec4U),
                _ => None,
            },
            _ => None,
        }
    };
    match module.types[ty].inner {
        TypeInner::Array {
            base,
            size: ArraySize::Constant(n),
            ..
        } => Some(FieldType::Array(one(&module.types[base].inner)?, n.get())),
        ref inner => one(inner).map(FieldType::One),
    }
}

fn check_uniform(program: &Program) {
    let name = program.module;
    let (_, module) = parse(name);
    let mut layouter = Layouter::default();
    layouter.update(module.to_ctx()).unwrap();
    let (_, global) = module
        .global_variables
        .iter()
        .find(|(_, g)| g.binding.is_some_and(|b| (b.group, b.binding) == (0, 0)))
        .unwrap_or_else(|| panic!("{name}: nothing at @group(0) @binding(0)"));
    assert_eq!(
        global.space,
        AddressSpace::Uniform,
        "{name}: binding 0 is not a uniform"
    );
    assert_eq!(global.name.as_deref(), Some("params"), "{name}");
    let ty = &module.types[global.ty];
    assert_eq!(
        ty.name.as_deref(),
        Some(program.uniform.name),
        "{name}: uniform struct name"
    );
    let TypeInner::Struct { members, span } = &ty.inner else {
        panic!("{name}: the uniform is not a struct");
    };
    let expected = &program.uniform.members;
    let wgsl: Vec<_> = members
        .iter()
        .map(|m| {
            (
                m.name.clone().unwrap_or_default(),
                m.offset,
                layouter[m.ty].size,
                field_type(&module, m.ty),
            )
        })
        .collect();
    let rust: Vec<_> = expected
        .iter()
        .map(|m| (m.name.to_owned(), m.offset, m.size, Some(m.ty)))
        .collect();
    assert_eq!(
        wgsl, rust,
        "{name}: {} differs from the Rust struct",
        program.uniform.name
    );
    assert_eq!(*span, program.uniform.size, "{name}: struct size");
}

#[test]
fn uniforms_match_the_rust_structs() {
    for program in programs() {
        check_uniform(&program);
    }
}

#[test]
fn bindings_and_entry_points_follow_the_convention() {
    for program in programs() {
        let name = program.module;
        let (_, module) = parse(name);
        let mut bindings = BTreeSet::new();
        for (_, g) in module.global_variables.iter() {
            let Some(b) = g.binding else { continue };
            assert_eq!(b.group, 0, "{name}: everything is in group 0");
            assert!(bindings.insert(b.binding), "{name}: binding {} twice", b.binding);
            match b.binding {
                0 => assert_eq!(g.space, AddressSpace::Uniform),
                1..=3 => {
                    let TypeInner::Image { dim, arrayed, class } = module.types[g.ty].inner else {
                        panic!("{name}: binding {} is not a texture", b.binding);
                    };
                    assert_eq!((dim, arrayed), (ImageDimension::D2, false), "{name}");
                    let ImageClass::Sampled { kind, multi: false } = class else {
                        panic!("{name}: binding {} is not a plain texture", b.binding);
                    };
                    // Palettes are colours; the other two are colours or integer data.
                    if b.binding == 3 {
                        assert_eq!(kind, ScalarKind::Float, "{name}: the palette is not a float texture");
                    }
                }
                other => panic!("{name}: binding {other} is outside the convention"),
            }
        }
        assert!(bindings.contains(&0) && bindings.contains(&1), "{name}: {bindings:?}");

        let stages: Vec<(&str, ShaderStage)> = module.entry_points.iter().map(|e| (e.name.as_str(), e.stage)).collect();
        assert!(stages.contains(&("vs_main", ShaderStage::Vertex)), "{name}");
        let fragments: Vec<&str> = stages
            .iter()
            .filter(|(_, s)| *s == ShaderStage::Fragment)
            .map(|(n, _)| *n)
            .collect();
        assert_eq!(
            fragments.iter().copied().collect::<BTreeSet<_>>(),
            program.passes.iter().copied().collect()
        );
    }
}

#[test]
fn choice_constants_match_the_rust_enums() {
    for program in programs() {
        let (_, module) = parse(program.module);
        for (constant, value) in &program.constants {
            let (_, c) = module
                .constants
                .iter()
                .find(|(_, c)| c.name.as_deref() == Some(constant.as_str()))
                .unwrap_or_else(|| panic!("{}: no constant {constant}", program.module));
            let naga::Expression::Literal(literal) = module.global_expressions[c.init] else {
                panic!("{}: {constant} is not a literal", program.module);
            };
            assert_eq!(literal, naga::Literal::U32(*value), "{}: {constant}", program.module);
        }
    }
}

/// `common.wgsl`'s 64-bit hashing on pairs of 32-bit words, transcribed operation for operation,
/// so the arithmetic the shaders do is checked against `dither_base::hash` here.
mod wgsl_hash {
    pub type U64 = [u32; 2];

    pub fn mul_wide(a: u32, b: u32) -> U64 {
        let (a0, a1, b0, b1) = (a & 0xffff, a >> 16, b & 0xffff, b >> 16);
        let (p00, p01, p10, p11) = (a0 * b0, a0 * b1, a1 * b0, a1 * b1);
        let mid = (p00 >> 16) + (p01 & 0xffff) + (p10 & 0xffff);
        let lo = (p00 & 0xffff) | (mid << 16);
        let hi = p11
            .wrapping_add(p01 >> 16)
            .wrapping_add(p10 >> 16)
            .wrapping_add(mid >> 16);
        [lo, hi]
    }

    pub fn mul64(a: U64, b: U64) -> U64 {
        let p = mul_wide(a[0], b[0]);
        [
            p[0],
            p[1].wrapping_add(a[0].wrapping_mul(b[1]))
                .wrapping_add(a[1].wrapping_mul(b[0])),
        ]
    }

    pub fn xorshift64(z: U64, n: u32) -> U64 {
        [z[0] ^ ((z[0] >> n) | (z[1] << (32 - n))), z[1] ^ (z[1] >> n)]
    }

    pub fn mix64(v: U64) -> U64 {
        let z = mul64(xorshift64(v, 30), [0x1ce4_e5b9, 0xbf58_476d]);
        let z = mul64(xorshift64(z, 27), [0x1331_11eb, 0x94d0_49bb]);
        xorshift64(z, 31)
    }

    fn xor(a: U64, b: U64) -> U64 {
        [a[0] ^ b[0], a[1] ^ b[1]]
    }

    pub fn derive(parent: U64, salt: U64) -> U64 {
        mix64(xor(parent, mix64(xor(salt, [0x7f4a_7c15, 0x9e37_79b9]))))
    }

    pub fn hash_coord(seed: U64, x: u32, y: u32, frame: u32) -> U64 {
        mix64(xor(mix64(xor(mix64(seed), [x, y])), [frame, 0]))
    }

    pub fn split(v: u64) -> U64 {
        [v as u32, (v >> 32) as u32]
    }

    pub fn join(v: U64) -> u64 {
        u64::from(v[0]) | u64::from(v[1]) << 32
    }
}

mod hash_agrees {
    use dither_base::hash;
    use proptest::prelude::*;

    use super::wgsl_hash::*;

    proptest! {
        #[test]
        fn mix_derive_and_coord(seed: u64, salt: u64, x: u32, y: u32, frame: u32) {
            prop_assert_eq!(join(mul64(split(seed), split(salt))), seed.wrapping_mul(salt));
            prop_assert_eq!(join(mix64(split(seed))), hash::mix64(seed));
            prop_assert_eq!(join(derive(split(seed), split(salt))), hash::derive(seed, salt));
            let h = hash_coord(split(seed), x, y, frame);
            prop_assert_eq!(join(h), hash::coord(seed, x, y, frame));
            // hash_unit and hash_u16 read the high word.
            prop_assert_eq!(h[1] >> 16, u32::from(hash::to_u16(join(h))));
            let unit = (h[1] >> 8) as f32 * (1.0 / 16_777_216.0);
            prop_assert_eq!(unit.to_bits(), hash::to_unit(join(h)).to_bits());
        }
    }

    #[test]
    fn known_values() {
        assert_eq!(join(hash_coord(split(1), 2, 3, 4)), 0xda60_4184_6ae7_79e0);
        assert_eq!(
            join(mul_wide(u32::MAX, u32::MAX)),
            u64::from(u32::MAX) * u64::from(u32::MAX)
        );
    }
}
