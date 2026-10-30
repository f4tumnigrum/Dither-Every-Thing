//! `dither`: the engine from the command line.

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use dither_algo_halftone::{ALGORITHMS, KERNELS, Options};
use dither_algo_tone::Adjust;
use dither_base::CancelToken;
use dither_color::{BUILTINS, Palette, Rgb8, Space};
use dither_engine::{Mode, Recipe, Stage, render};

#[derive(Parser)]
#[command(name = "dither", version, about = "Dither images and turn them into palette art")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Dither an image into an indexed PNG.
    Convert(Convert),
    /// List algorithms, kernels, palettes or spaces.
    List {
        #[arg(value_enum)]
        what: Listing,
    },
    /// Show the colors of a palette: a built-in name, a hex list or a palette file.
    Palette { palette: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum Listing {
    Algorithms,
    Kernels,
    Palettes,
    Spaces,
}

#[derive(Clone, Copy, ValueEnum)]
enum ModeArg {
    Auto,
    Tone,
    Color,
}

#[derive(clap::Args)]
struct Convert {
    input: PathBuf,
    /// Where to write the PNG.
    #[arg(short, long)]
    output: PathBuf,
    /// See `dither list algorithms`.
    #[arg(short, long, default_value = "floyd-steinberg")]
    algorithm: String,
    /// A built-in name, `gray-<n>`, a hex list like `#1a1c2c,#f4f4f4`, or a .gpl/.pal/.txt/.act/.hex file.
    #[arg(short, long, default_value = "1bit")]
    palette: String,
    /// `tone` quantizes lightness against the palette ordered by tone; `color` takes the nearest color.
    #[arg(long, value_enum, default_value = "auto")]
    mode: ModeArg,
    /// Where colors are compared and errors spread: srgb, linear or oklab.
    #[arg(long, default_value = "srgb", value_parser = parse_space)]
    space: Space,
    /// Dither at 1/N of the input size, then blow each pixel up to N×N.
    #[arg(short = 's', long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=64))]
    pixel_size: u32,
    /// Enlarge the output by a further whole factor.
    #[arg(short = 'k', long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=64))]
    scale: u32,
    /// Stretch tones so 0.5% clip at each end.
    #[arg(long)]
    normalize: bool,
    /// Exposure in stops, applied in linear light.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    exposure: f32,
    /// -1 to 1.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    contrast: f32,
    /// -1 to 1.
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    brightness: f32,
    /// Above 1 lifts midtones.
    #[arg(long, default_value_t = 1.0)]
    gamma: f32,
    #[arg(long)]
    invert: bool,
    /// Unsharp-mask amount before dithering, e.g. 0.5.
    #[arg(long, default_value_t = 0.0)]
    sharpen: f32,
    /// For `threshold`: where tones split, 0 to 1.
    #[arg(long, default_value_t = 0.5)]
    threshold: f32,
    /// Scan every row left to right instead of alternating.
    #[arg(long)]
    raster: bool,
    /// Error-diffusion strength, 0 to 1 and beyond.
    #[arg(long, default_value_t = 1.0)]
    strength: f32,
    /// Seed for noise and blue noise.
    #[arg(long, default_value_t = 0)]
    seed: u64,
    /// Color ordered dithering: how far thresholds move colors. Defaults to the palette's spacing.
    #[arg(long)]
    spread: Option<f32>,
    /// Cell size of the `dot-*` screens.
    #[arg(long, default_value_t = 8, value_parser = clap::value_parser!(u32).range(2..=64))]
    dot_size: u32,
    /// Side of the blue-noise tile.
    #[arg(long, default_value_t = 64, value_parser = clap::value_parser!(u32).range(4..=128))]
    blue_noise_size: u32,
    /// What transparent pixels show.
    #[arg(long, default_value = "#ffffff", value_parser = parse_color)]
    matte: Rgb8,
    /// Print what was done and how long each step took.
    #[arg(short, long)]
    verbose: bool,
}

fn parse_space(text: &str) -> Result<Space, String> {
    Space::from_name(text).ok_or_else(|| format!("expected srgb, linear or oklab, not {text:?}"))
}

fn parse_color(text: &str) -> Result<Rgb8, String> {
    Rgb8::parse(text).ok_or_else(|| format!("not a hex color: {text:?}"))
}

fn load_palette(text: &str) -> Result<Palette> {
    let path = Path::new(text);
    if path.is_file() {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let extension = path.extension().and_then(|e| e.to_str());
        return Palette::read(&bytes, extension).with_context(|| format!("reading palette {}", path.display()));
    }
    Palette::named(text).context("see `dither list palettes`, or give a palette file")
}

fn convert(args: &Convert) -> Result<()> {
    if args
        .output
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
        != Some("png")
    {
        bail!("only .png output for now");
    }
    let started = Instant::now();
    let bytes = std::fs::read(&args.input).with_context(|| format!("reading {}", args.input.display()))?;
    let decoded = dither_io::decode(&bytes).with_context(|| format!("decoding {}", args.input.display()))?;
    let decode_time = started.elapsed();
    let recipe = Recipe {
        palette: load_palette(&args.palette)?,
        mode: match args.mode {
            ModeArg::Auto => Mode::Auto,
            ModeArg::Tone => Mode::Tone,
            ModeArg::Color => Mode::Color,
        },
        space: args.space,
        algorithm: args.algorithm.clone(),
        options: Options {
            threshold: args.threshold,
            seed: args.seed,
            frame: 0,
            serpentine: !args.raster,
            strength: args.strength,
            clamp: None,
            spread: args.spread,
            blue_noise_size: args.blue_noise_size,
            dot_size: args.dot_size,
        },
        pixel_size: args.pixel_size,
        exposure: args.exposure,
        adjust: Adjust {
            normalize: args.normalize.then_some((0.005, 0.005)),
            contrast: args.contrast,
            brightness: args.brightness,
            gamma: args.gamma,
            invert: args.invert,
        },
        sharpen: args.sharpen,
        matte: args.matte,
    };
    let mut marks: Vec<(Stage, Instant)> = Vec::new();
    let rendered = render(&decoded.image, &recipe, &CancelToken::never(), &mut |stage| {
        marks.push((stage, Instant::now()));
    })
    .with_context(|| format!("see `dither list algorithms` for {:?}", recipe.algorithm))?;
    let encode_start = Instant::now();
    let png = dither_io::encode_png(&rendered.indexed, rendered.pixel_size * args.scale)?;
    std::fs::write(&args.output, &png).with_context(|| format!("writing {}", args.output.display()))?;
    let done = Instant::now();

    if args.verbose {
        let mut err = std::io::stderr().lock();
        let (w, h) = (decoded.image.width(), decoded.image.height());
        let (dw, dh) = (rendered.indexed.width(), rendered.indexed.height());
        let scale = rendered.pixel_size * args.scale;
        writeln!(
            err,
            "input   {} {w}×{h}, {}-bit {:?}",
            decoded.format,
            decoded.bits,
            decoded.image.layout()
        )?;
        if decoded.icc.is_some() {
            writeln!(
                err,
                "        has an ICC profile; it is not applied yet, samples are read as sRGB"
            )?;
        }
        writeln!(
            err,
            "dither  {} in {} mode, {} space, {} colors, at {dw}×{dh}",
            recipe.algorithm,
            rendered.mode.name(),
            recipe.space.name(),
            recipe.palette.len()
        )?;
        writeln!(
            err,
            "output  {} {}×{} ({} bytes)",
            args.output.display(),
            dw * scale,
            dh * scale,
            png.len()
        )?;
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        write!(err, "time    decode {:.1} ms", ms(decode_time))?;
        for (i, (stage, at)) in marks.iter().enumerate() {
            let end = marks.get(i + 1).map_or(encode_start, |next| next.1);
            write!(err, ", {} {:.1} ms", stage.name(), ms(end - *at))?;
        }
        writeln!(
            err,
            ", encode {:.1} ms, total {:.1} ms",
            ms(done - encode_start),
            ms(done - started)
        )?;
    }
    Ok(())
}

fn swatch(color: Rgb8, ansi: bool) -> String {
    if ansi {
        format!("\x1b[48;2;{};{};{}m    \x1b[0m ", color.r, color.g, color.b)
    } else {
        String::new()
    }
}

fn list(what: Listing) -> Result<()> {
    let mut out = std::io::stdout().lock();
    let ansi = std::io::stdout().is_terminal();
    match what {
        Listing::Algorithms => {
            for a in ALGORITHMS {
                writeln!(out, "{:<22} {:<16} {}", a.name, a.family.name(), a.description)?;
            }
        }
        Listing::Kernels => {
            for k in KERNELS {
                let taps: Vec<String> = k
                    .taps()
                    .iter()
                    .map(|t| format!("({},{})={}", t.dx, t.dy, t.weight))
                    .collect();
                writeln!(out, "{:<22} /{:<4} {}", k.name(), k.divisor(), taps.join(" "))?;
            }
        }
        Listing::Palettes => {
            for b in BUILTINS {
                let palette = b.palette();
                let colors: String = palette
                    .colors()
                    .iter()
                    .map(|&c| swatch(c, ansi).trim_end().to_string())
                    .collect();
                writeln!(
                    out,
                    "{:<14} {:>3}  {:<48} {}",
                    b.name,
                    palette.len(),
                    b.description,
                    colors
                )?;
            }
            writeln!(out, "{:<14} {:>3}  n evenly spaced grays, 2 to 256", "gray-<n>", "n")?;
            writeln!(out, "{:<14} {:>3}  The 216 web-safe colors", "websafe", 216)?;
        }
        Listing::Spaces => {
            writeln!(out, "srgb    sRGB-encoded values, as classic tools work (default)")?;
            writeln!(out, "linear  linear light: keeps the average brightness of the source")?;
            writeln!(out, "oklab   OKLab, a perceptual space")?;
        }
    }
    Ok(())
}

fn show_palette(text: &str) -> Result<()> {
    let palette = load_palette(text)?;
    let ansi = std::io::stdout().is_terminal();
    let mut out = std::io::stdout().lock();
    for (i, &c) in palette.colors().iter().enumerate() {
        writeln!(out, "{i:>3}  {}{c}", swatch(c, ansi))?;
    }
    let shape = if palette.is_ramp() {
        "a ramp: auto mode quantizes by tone"
    } else {
        "auto mode takes nearest colors"
    };
    writeln!(out, "{} colors, {shape}", palette.len())?;
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Convert(args) => convert(&args),
        Command::List { what } => list(what),
        Command::Palette { palette } => show_palette(&palette),
    }
}
