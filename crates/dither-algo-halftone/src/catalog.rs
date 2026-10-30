//! Names for methods, as the CLI and the UI list them.

use crate::{
    Adaptive, Coefficients, Dbs, Diffusion, DotDiffusion, Kernel, LineScreen, Local, Map, Mask, Matrix, Method, Mix,
    Mixing, Riemersma, Spot, Variable, blue_noise, tone,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    Threshold,
    Ordered,
    Noise,
    Diffusion,
    /// Iterative searches for the best halftone: slow, for export and print.
    Optimization,
}

impl Family {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Threshold => "threshold",
            Self::Ordered => "ordered",
            Self::Noise => "noise",
            Self::Diffusion => "error diffusion",
            Self::Optimization => "optimization",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Algorithm {
    pub name: &'static str,
    pub family: Family,
    pub description: &'static str,
}

const fn algorithm(name: &'static str, family: Family, description: &'static str) -> Algorithm {
    Algorithm {
        name,
        family,
        description,
    }
}

pub const ALGORITHMS: &[Algorithm] = &[
    algorithm("nearest", Family::Threshold, "Nearest color, no dithering"),
    algorithm(
        "threshold",
        Family::Threshold,
        "Split each pair of tones at --threshold",
    ),
    algorithm(
        "adaptive-mean",
        Family::Threshold,
        "Light above the local mean, over ±--dot-size pixels",
    ),
    algorithm(
        "sauvola",
        Family::Threshold,
        "Local mean and deviation (Sauvola & Pietikäinen, 2000): documents",
    ),
    algorithm(
        "bradley",
        Family::Threshold,
        "15% below the local mean (Bradley & Roth, 2007): uneven light",
    ),
    algorithm(
        "otsu",
        Family::Threshold,
        "Thresholds from the histogram (Otsu, 1979), one class per color",
    ),
    algorithm("bayer-2", Family::Ordered, "Bayer 2×2 (Bayer, 1973)"),
    algorithm("bayer-4", Family::Ordered, "Bayer 4×4"),
    algorithm("bayer-8", Family::Ordered, "Bayer 8×8"),
    algorithm("bayer-16", Family::Ordered, "Bayer 16×16"),
    algorithm(
        "dot-round",
        Family::Ordered,
        "Clustered round dots, a halftone screen at 0°",
    ),
    algorithm("dot-diamond", Family::Ordered, "Clustered diamond dots"),
    algorithm("dot-square", Family::Ordered, "Clustered square dots"),
    algorithm("dot-line", Family::Ordered, "Horizontal line screen"),
    algorithm(
        "line-screen",
        Family::Ordered,
        "Line screen at 45°, --dot-size pixels between lines",
    ),
    algorithm(
        "yliluoma-1",
        Family::Ordered,
        "Bayer 8×8 over the best mix of two colors (Yliluoma): any palette",
    ),
    algorithm(
        "yliluoma-2",
        Family::Ordered,
        "Bayer 8×8 over mixes of many colors (Yliluoma's algorithm 2)",
    ),
    algorithm(
        "knoll",
        Family::Ordered,
        "Knoll's pattern dithering (Adobe's patent expired in 2019)",
    ),
    algorithm(
        "blue-noise",
        Family::Noise,
        "Void-and-cluster blue noise (Ulichney, 1993)",
    ),
    algorithm("white-noise", Family::Noise, "Seeded white noise"),
    algorithm("ign", Family::Noise, "Interleaved gradient noise (Jimenez, 2014)"),
    algorithm(
        "tpdf",
        Family::Noise,
        "Triangular-PDF white noise, as audio dither uses",
    ),
    algorithm("r2", Family::Noise, "R2 low-discrepancy dither mask (Roberts, 2018)"),
    algorithm(
        "stbn",
        Family::Noise,
        "Spatiotemporal blue noise: blue in every frame, even over time",
    ),
    algorithm("floyd-steinberg", Family::Diffusion, "Floyd & Steinberg, 1976"),
    algorithm(
        "false-floyd-steinberg",
        Family::Diffusion,
        "Three-weight shortcut of Floyd–Steinberg",
    ),
    algorithm(
        "jarvis-judice-ninke",
        Family::Diffusion,
        "Jarvis, Judice & Ninke, 1976: smooth, 3 rows",
    ),
    algorithm("stucki", Family::Diffusion, "Stucki, 1981: like JJN, a little sharper"),
    algorithm("burkes", Family::Diffusion, "Burkes, 1988: Stucki in 2 rows"),
    algorithm("sierra", Family::Diffusion, "Sierra, 1989: 3 rows"),
    algorithm("sierra-2", Family::Diffusion, "Two-row Sierra, 1990"),
    algorithm("sierra-lite", Family::Diffusion, "Sierra Lite: fast, 3 weights"),
    algorithm(
        "atkinson",
        Family::Diffusion,
        "Atkinson (Macintosh): passes on 3/4, crisp highlights",
    ),
    algorithm("fan", Family::Diffusion, "Zhigang Fan, 1992"),
    algorithm(
        "stevenson-arce",
        Family::Diffusion,
        "Stevenson & Arce, 1985: wide, 4 rows",
    ),
    algorithm(
        "shiau-fan",
        Family::Diffusion,
        "Shiau & Fan, 1996: 4 cells, fewer worms",
    ),
    algorithm("shiau-fan-2", Family::Diffusion, "Shiau & Fan's 5-cell filter, 1996"),
    algorithm(
        "ostromoukhov",
        Family::Diffusion,
        "Variable coefficients by tone (Ostromoukhov, 2001)",
    ),
    algorithm(
        "zhou-fang",
        Family::Diffusion,
        "Variable coefficients and threshold modulation (Zhou & Fang, 2003)",
    ),
    algorithm(
        "riemersma",
        Family::Diffusion,
        "Error diffusion along a Hilbert curve (Riemersma, 1998)",
    ),
    algorithm(
        "dot-diffusion",
        Family::Diffusion,
        "Knuth's dot diffusion, 1987: parallel by class",
    ),
    algorithm(
        "dbs",
        Family::Optimization,
        "Direct binary search (Analoui & Allebach, 1992): slow, finest",
    ),
];

/// Settings that some methods read.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// For `threshold`: where each pair of tones splits, `0..=1`.
    pub threshold: f32,
    pub seed: u64,
    pub frame: u32,
    pub serpentine: bool,
    pub strength: f32,
    pub clamp: Option<f32>,
    pub spread: Option<f32>,
    pub blue_noise_size: u32,
    pub dot_size: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            threshold: 0.5,
            seed: 0,
            frame: 0,
            serpentine: true,
            strength: 1.0,
            clamp: None,
            spread: None,
            blue_noise_size: 64,
            dot_size: 8,
        }
    }
}

/// The method an [`ALGORITHMS`] name stands for.
pub fn method(name: &str, options: &Options) -> Option<Method> {
    let ordered = |map| {
        Some(Method::Ordered {
            map,
            spread: options.spread,
        })
    };
    let matrix = |m: Matrix| ordered(Map::Matrix(m.into()));
    // Tiles beyond 128 would take long to build and gain nothing visible.
    let noise_size = options.blue_noise_size.clamp(4, 128);
    let mask = |mask| {
        Some(Method::Mask {
            mask,
            spread: options.spread,
        })
    };
    match name {
        "nearest" => ordered(Map::Constant(32768)),
        "adaptive-mean" | "sauvola" | "bradley" => {
            let local = match name {
                "adaptive-mean" => Local::Mean { offset: 0.0 },
                "sauvola" => Local::Sauvola { k: 0.2, range: 0.5 },
                _ => Local::Bradley { t: 0.15 },
            };
            Some(Method::Adaptive(Adaptive {
                local,
                radius: options.dot_size.max(1),
            }))
        }
        "otsu" => Some(Method::Otsu),
        "dbs" => Some(Method::Dbs(Dbs {
            seed: options.seed,
            ..Dbs::default()
        })),
        "yliluoma-1" | "yliluoma-2" | "knoll" => {
            let mixing = match name {
                "yliluoma-1" => Mixing::Yliluoma1,
                "yliluoma-2" => Mixing::Yliluoma2,
                _ => Mixing::Knoll { multiplier: 0.5 },
            };
            Some(Method::Mix(Mix {
                mixing,
                mask: Mask::Map(Map::Matrix(Matrix::bayer(3).into())),
                size: 64,
            }))
        }
        "threshold" => ordered(Map::Constant(tone::code(options.threshold))),
        "bayer-2" => matrix(Matrix::bayer(1)),
        "bayer-4" => matrix(Matrix::bayer(2)),
        "bayer-8" => matrix(Matrix::bayer(3)),
        "bayer-16" => matrix(Matrix::bayer(4)),
        "dot-round" => matrix(Matrix::clustered(options.dot_size, Spot::Round)),
        "dot-diamond" => matrix(Matrix::clustered(options.dot_size, Spot::Diamond)),
        "dot-square" => matrix(Matrix::clustered(options.dot_size, Spot::Square)),
        "dot-line" => matrix(Matrix::clustered(options.dot_size, Spot::Line)),
        "blue-noise" => ordered(Map::Matrix(blue_noise(noise_size, options.seed))),
        "white-noise" => ordered(Map::WhiteNoise {
            seed: options.seed,
            frame: options.frame,
        }),
        "ign" => ordered(Map::Ign { frame: options.frame }),
        "line-screen" => mask(Mask::LineScreen(LineScreen::new(options.dot_size as f32, 45.0))),
        "tpdf" => mask(Mask::Tpdf {
            seed: options.seed,
            frame: options.frame,
        }),
        "r2" => mask(Mask::R2 { frame: options.frame }),
        "stbn" => mask(Mask::spatiotemporal(
            blue_noise(noise_size, options.seed),
            options.frame,
        )),
        "ostromoukhov" | "zhou-fang" => {
            let coefficients = if name == "ostromoukhov" {
                Coefficients::Ostromoukhov
            } else {
                Coefficients::ZhouFang
            };
            Some(Method::Variable(Variable {
                serpentine: options.serpentine,
                strength: options.strength,
                clamp: options.clamp,
                seed: options.seed,
                frame: options.frame,
                ..Variable::new(coefficients)
            }))
        }
        "riemersma" => Some(Method::Riemersma(Riemersma {
            strength: options.strength,
        })),
        "dot-diffusion" => Some(Method::DotDiffusion(DotDiffusion {
            strength: options.strength,
            ..DotDiffusion::default()
        })),
        _ => {
            let kernel = Kernel::by_name(name)?;
            let mut diffusion = Diffusion::new(kernel);
            diffusion.serpentine = options.serpentine;
            diffusion.strength = options.strength;
            diffusion.clamp = options.clamp;
            Some(Method::Diffusion(diffusion))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::KERNELS;

    #[test]
    fn every_name_resolves_and_every_kernel_is_listed() {
        let options = Options {
            blue_noise_size: 8,
            ..Options::default()
        };
        for algorithm in ALGORITHMS {
            assert!(method(algorithm.name, &options).is_some(), "{}", algorithm.name);
        }
        for kernel in KERNELS {
            assert!(ALGORITHMS.iter().any(|a| a.name == kernel.name()), "{}", kernel.name());
        }
        assert!(method("nope", &options).is_none());
    }
}
