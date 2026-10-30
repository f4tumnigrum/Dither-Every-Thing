//! The WGSL library in `shaders/` at the repository root, which the engine's wgpu runtime and the
//! renderer's WebGPU worker both load (§10, §12.5). See `shaders/README.md` for the conventions.
//!
//! Modules name the modules they build on in a first line `// import: a, b`; [`expand`] resolves
//! that into one self-contained WGSL source, each module once, dependencies first.

use crate::uniform::{Choice, Layout, Uniform};
use crate::{blur, crt, cycle, eink, film, glitch, grid, lcd, led, ordered, print};

/// One WGSL file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Module {
    pub name: &'static str,
    pub source: &'static str,
}

macro_rules! modules {
    ($($name:literal),* $(,)?) => {
        &[$(Module { name: $name, source: include_str!(concat!("../../../shaders/", $name, ".wgsl")) }),*]
    };
}

/// Every module, libraries first.
pub const MODULES: &[Module] = modules![
    "common",
    "cells",
    "color",
    "threshold",
    "upscale",
    "pixel_grid",
    "blur",
    "crt",
    "lcd",
    "led",
    "eink",
    "print",
    "film",
    "glitch",
    "ordered",
    "ordered_color",
    "nearest",
    "palette",
];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ShaderError {
    #[error("no shader module {0:?}")]
    Unknown(String),
    #[error("shader modules import each other in a cycle through {0:?}")]
    Cycle(String),
}

pub fn module(name: &str) -> Option<&'static Module> {
    MODULES.iter().find(|m| m.name == name)
}

/// The modules a source imports, from its `// import:` line.
pub fn imports(source: &str) -> Vec<&str> {
    source
        .lines()
        .take_while(|line| line.starts_with("//"))
        .filter_map(|line| line.strip_prefix("// import:"))
        .flat_map(|list| list.split(','))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect()
}

/// Module `name` with everything it imports, as one WGSL source.
pub fn expand(name: &str) -> Result<String, ShaderError> {
    fn visit(name: &str, done: &mut Vec<&'static str>, active: &mut Vec<String>) -> Result<(), ShaderError> {
        let module = module(name).ok_or_else(|| ShaderError::Unknown(name.into()))?;
        if done.contains(&module.name) {
            return Ok(());
        }
        if active.iter().any(|a| a == name) {
            return Err(ShaderError::Cycle(name.into()));
        }
        active.push(name.into());
        for dependency in imports(module.source) {
            visit(dependency, done, active)?;
        }
        active.pop();
        done.push(module.name);
        Ok(())
    }
    let mut done = Vec::new();
    visit(name, &mut done, &mut Vec::new())?;
    let mut out = String::new();
    for name in done {
        out.push_str(module(name).expect("visited").source);
        out.push('\n');
    }
    Ok(out)
}

/// A module that runs: its uniform at `@group(0) @binding(0)`, its fragment entry points in the
/// order they run, and the `u32` constants its choices travel as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub module: &'static str,
    pub uniform: Layout,
    pub passes: &'static [&'static str],
    pub constants: Vec<(String, u32)>,
}

fn constants<C: Choice>() -> Vec<(String, u32)> {
    C::ALL.iter().map(|c| (c.constant(), c.index())).collect()
}

/// Every runnable module.
pub fn programs() -> Vec<Program> {
    let program = |module, uniform, passes, constants| Program {
        module,
        uniform,
        passes,
        constants,
    };
    vec![
        program("upscale", grid::Upscale::layout(), &["fs_main"], vec![]),
        program(
            "pixel_grid",
            grid::PixelGrid::layout(),
            &["fs_main"],
            constants::<grid::Shape>(),
        ),
        program("blur", blur::Blur::layout(), &["fs_main"], constants::<blur::Axis>()),
        program(
            "crt",
            crt::Crt::layout(),
            &["fs_beam", "fs_composite", "fs_persist"],
            constants::<crt::Mask>(),
        ),
        program("lcd", lcd::Lcd::layout(), &["fs_composite", "fs_ghost"], vec![]),
        program("led", led::Led::layout(), &["fs_main"], vec![]),
        program("eink", eink::Eink::layout(), &["fs_composite", "fs_ghost"], vec![]),
        program("print", print::Print::layout(), &["fs_plates", "fs_composite"], vec![]),
        program("film", film::Film::layout(), &["fs_lens", "fs_composite"], vec![]),
        program("glitch", glitch::Glitch::layout(), &["fs_main"], vec![]),
        program(
            "ordered",
            ordered::Ordered::layout(),
            &["fs_main"],
            constants::<ordered::MapKind>(),
        ),
        program(
            "ordered_color",
            ordered::Ordered::layout(),
            &["fs_main"],
            constants::<ordered::MapKind>(),
        ),
        program(
            "nearest",
            ordered::NearestParams::layout(),
            &["fs_main"],
            constants::<ordered::ColorSpace>(),
        ),
        program("palette", cycle::PaletteMap::layout(), &["fs_map"], vec![]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_dependencies_once_and_first() {
        let crt = expand("crt").unwrap();
        assert_eq!(crt.matches("fn mix64(").count(), 1);
        assert!(crt.find("fn mix64(").unwrap() < crt.find("fn fs_beam(").unwrap());
        let ordered = expand("ordered_color").unwrap();
        assert!(ordered.find("fn threshold_at(").unwrap() < ordered.find("fn nearest_index(").unwrap());
        assert!(ordered.find("fn nearest_index(").unwrap() < ordered.find("fn fs_main(").unwrap());
        assert_eq!(expand("nope"), Err(ShaderError::Unknown("nope".into())));
    }

    #[test]
    fn every_program_has_a_module() {
        for program in programs() {
            assert!(module(program.module).is_some(), "{}", program.module);
        }
        assert_eq!(
            imports("// import: common, cells\n// x\nfn f() {}"),
            ["common", "cells"]
        );
    }
}
