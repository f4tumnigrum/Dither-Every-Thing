//! Images to character grids: the ASCII engine (§9.4), an instance of the symbol quantizer of
//! §9.5 with glyphs as the alphabet.
//!
//! Each cell's samples are compared with every glyph by one of four matchers, then the glyph's
//! colours are fitted (or fixed) by the colour mode. The residual can feed the next cells, and in
//! video the previous frame's characters can be kept to stop flicker.

use dither_base::par::try_for_each_band;
use dither_base::{CancelToken, Cell, CharGrid, Image, Plane, cell_flags};
use dither_color::{Rgb8, Space};

use crate::atlas::{GlyphSet, tensor_direction};
use crate::color::{self, Choices, ColorMode, Roles};
use crate::feedback::Feedback;
use crate::fit::{Bank, Bounds, CellSamples, Fit, Model, Scratch};
use crate::sample::resample;
use crate::search::{self, Index};
use crate::{Error, charset};

/// How a cell picks its character.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Matcher {
    /// By mean brightness, through a 256-step table from tone to glyph density. O(1) a cell.
    Luminance,
    /// By the least squared difference between the cell and the glyph's coverage.
    Structure { search: Search },
    /// Directional characters along edges, brightness elsewhere. `threshold` (0–1) is the edge
    /// strength from which a cell counts as an edge.
    Edges { threshold: f32, flow: FlowKind },
    /// Character and colours together, by the closed-form least-squares fit of §9.4.
    Fit,
}

/// How [`Matcher::Structure`] searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Search {
    /// Exhaustive below 1024 glyphs, else approximate.
    Auto,
    Exact,
    /// Principal components and a k-d tree, visiting at most `checks` leaves.
    Approximate {
        checks: usize,
    },
}

/// What the directions of a flow-field input mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlowKind {
    /// Along edges, as edge tangent flow gives them.
    #[default]
    Tangent,
    /// Across edges, as gradients point.
    Gradient,
}

/// How big the grid is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Layout {
    /// This many columns; rows follow from the image's and the cell's proportions.
    Columns(u32),
    /// Each cell stands for this many image pixels.
    Cell(u32, u32),
    /// Each cell stands for as many image pixels as the atlas cell has: text at the font's size.
    Atlas,
}

/// How finely cells are sampled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sampling {
    /// The atlas's exact block grid when it has one (2×3 for sextants), else the cell's pixels
    /// up to 8×16.
    Auto,
    /// This many samples across and down: 2, 3 and 4 compare the glyphs' region descriptors.
    Grid(u32, u32),
    /// Every pixel of the atlas cell.
    Full,
}

/// Everything about a conversion but the image and the glyphs.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub matcher: Matcher,
    pub color: ColorMode,
    /// Where colours are fitted and compared.
    pub space: Space,
    pub layout: Layout,
    pub sampling: Sampling,
    pub feedback: Feedback,
    /// Keep the previous frame's character while its error is within `1 + hysteresis` of the
    /// best (§9.4, matcher 6). 0 turns it off.
    pub hysteresis: f32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            matcher: Matcher::Fit,
            color: ColorMode::default(),
            space: Space::Srgb,
            layout: Layout::Columns(80),
            sampling: Sampling::Auto,
            feedback: Feedback::None,
            hysteresis: 0.0,
        }
    }
}

/// The grid for an image of `image` pixels and glyph cells of `cell` pixels, at least 1×1 and at
/// most 4096×4096.
pub fn grid_size(image: (u32, u32), cell: (u32, u32), layout: Layout) -> (u32, u32) {
    let (w, h) = (f64::from(image.0.max(1)), f64::from(image.1.max(1)));
    let (cw, ch) = (f64::from(cell.0.max(1)), f64::from(cell.1.max(1)));
    let (cols, rows) = match layout {
        Layout::Columns(n) => {
            let n = f64::from(n.max(1));
            (n, h * n * cw / (w * ch))
        }
        Layout::Cell(pw, ph) => (w / f64::from(pw.max(1)), h / f64::from(ph.max(1))),
        Layout::Atlas => (w / cw, h / ch),
    };
    let fit = |v: f64| (v.round() as u32).clamp(1, 4096);
    (fit(cols), fit(rows))
}

/// The samples across and down a half-width cell for these options.
pub fn sampling(set: &GlyphSet, options: &Options) -> (u32, u32) {
    let (cw, ch) = set.cell();
    match options.sampling {
        Sampling::Grid(x, y) => (x.clamp(1, 64), y.clamp(1, 64)),
        Sampling::Full => (cw.min(64), ch.min(64)),
        Sampling::Auto => match set.exact_grid {
            Some(grid) if !set.has_wide() => grid,
            _ => (cw.min(8), ch.min(16)),
        },
    }
}

/// Inputs besides the image.
#[derive(Debug, Clone, Copy, Default)]
pub struct Extra<'a> {
    /// A flow field for [`Matcher::Edges`]: R and G a unit direction, B a strength in `0..=1`.
    pub flow: Option<&'a Image>,
    /// The previous frame's grid, for hysteresis.
    pub previous: Option<&'a CharGrid>,
}

/// Converts a linear-light `image` to a grid of `set`'s characters.
pub fn convert(
    image: &Image,
    set: &GlyphSet,
    options: &Options,
    extra: Extra<'_>,
    cancel: &CancelToken,
) -> Result<CharGrid, Error> {
    let (cols, rows) = grid_size((image.width(), image.height()), set.cell(), options.layout);
    let job = Job::new(image, set, options, extra, cols, rows)?;
    let mut grid = CharGrid::new(cols, rows, set.cell(), set.atlas.id);
    let diffusing = matches!(options.feedback, Feedback::Diffuse { .. });
    if diffusing {
        job.diffuse(&mut grid.cells, cancel)?;
    } else {
        try_for_each_band(&mut grid.cells, cols as usize, 4, |first, band| {
            let mut scratch = Scratch::default();
            for (i, out) in band.chunks_mut(cols as usize).enumerate() {
                if (first + i) % 8 == 0 {
                    cancel.check()?;
                }
                let fits = job.row((first + i) as u32, None, &mut scratch);
                job.write_row(&fits, out);
            }
            Ok::<(), Error>(())
        })?;
    }
    Ok(grid)
}

/// A glyph chosen for a run of one or two cells.
#[derive(Debug, Clone, Copy)]
struct Placed {
    fit: Fit,
    wide: bool,
}

/// Directional glyphs and the edge field of the image, for [`Matcher::Edges`].
struct EdgeField {
    /// Per cell: tangent angle in atlas-cell pixels and strength.
    cells: Vec<(f32, f32)>,
    threshold: f32,
    /// Half-bank glyphs with a direction, and their angles.
    glyphs: Vec<(usize, f32)>,
}

struct Job<'a> {
    set: &'a GlyphSet,
    options: &'a Options,
    cols: u32,
    rows: u32,
    sx: u32,
    sy: u32,
    channels: usize,
    planes: Vec<Plane<f32>>,
    model: Model,
    bounds: Bounds,
    choices: Option<Choices>,
    half: Bank,
    wide: Option<Bank>,
    /// Tones of the ink and the paper, for brightness and structure.
    tones: (f32, f32),
    /// The lowest and highest glyph density, which brightness maps onto.
    densities: (f32, f32),
    /// Per bank, the glyph for each of 256 brightness steps.
    lut: [Vec<u16>; 2],
    index: Option<Index>,
    checks: usize,
    edges: Option<EdgeField>,
    previous: Option<&'a CharGrid>,
    /// Bank positions by atlas index, per bank.
    positions: [Vec<u32>; 2],
}

const NONE: u32 = u32::MAX;

/// Characters drawn as strokes, which edge cells use when the atlas has them.
const STROKES: &str = "-_|/\\─━│┃╱╲";

impl<'a> Job<'a> {
    fn new(
        image: &Image,
        set: &'a GlyphSet,
        options: &'a Options,
        extra: Extra<'a>,
        cols: u32,
        rows: u32,
    ) -> Result<Self, Error> {
        let space = options.space;
        let mode = &options.color;
        let (sx, sy) = sampling(set, options);
        let gray = image.color_planes().len() == 1;
        let gray_choices = match &mode.depth {
            color::Depth::Truecolor => true,
            color::Depth::Palette(p) => p.is_gray(),
            _ => false,
        };
        let fixed_gray = match mode.roles {
            Roles::Mono => mode.ink.is_gray() && mode.paper.is_gray(),
            Roles::Foreground => mode.paper.is_gray(),
            Roles::Both => true,
        };
        let channels = if gray && gray_choices && fixed_gray { 1 } else { 3 };
        let (w, h) = (cols * sx, rows * sy);
        let linear: Vec<Plane<f32>> = image.color_planes().iter().map(|p| resample(p, w, h)).collect();
        let planes = to_space(&linear, space, channels);
        let choices = Choices::new(&mode.depth, mode.ansi, space, channels);
        let coords = |c: Rgb8| -> [f32; 3] {
            let lin = c.linear();
            let v = if channels == 1 {
                [space.tone(lin), 0.0, 0.0]
            } else {
                space.color(lin)
            };
            match &choices {
                Some(ch) => {
                    let mut near = Vec::new();
                    ch.nearest(v, channels, 1, &mut near);
                    ch.coords[near[0]]
                }
                None => v,
            }
        };
        let (ink, paper) = (coords(mode.ink), coords(mode.paper));
        let model = match mode.roles {
            Roles::Mono => Model::Mono { ink, paper },
            Roles::Foreground => Model::Ink { paper },
            Roles::Both => Model::Both,
        };
        let bounds = std::array::from_fn(|c| color::bounds(space, c, channels));
        let tone = |c: Rgb8| space.tone(c.linear());
        let tones = (tone(mode.ink), tone(mode.paper));

        let half = Bank::new(set, false, sx, sy)
            .unwrap_or_else(|| Bank::from_alpha(vec![usize::MAX], (sx * sy) as usize, vec![0.0; (sx * sy) as usize]));
        let wide = Bank::new(set, true, sx, sy);
        let density = |bank: &Bank, k: usize| bank.mass(k) / bank.n as f32;
        let mut densities = (f32::INFINITY, f32::NEG_INFINITY);
        for bank in std::iter::once(&half).chain(wide.as_ref()) {
            for k in 0..bank.len() {
                let d = density(bank, k);
                densities = (densities.0.min(d), densities.1.max(d));
            }
        }
        let lut_of = |bank: &Bank| -> Vec<u16> {
            (0..256)
                .map(|step| {
                    let target = densities.0 + (densities.1 - densities.0) * step as f32 / 255.0;
                    let mut best = (0usize, f32::INFINITY);
                    for k in 0..bank.len() {
                        let e = (density(bank, k) - target).abs();
                        if e < best.1 {
                            best = (k, e);
                        }
                    }
                    best.0 as u16
                })
                .collect()
        };
        let lut = [lut_of(&half), wide.as_ref().map_or_else(Vec::new, lut_of)];
        let (index, checks) = match options.matcher {
            Matcher::Structure { search } => match search {
                Search::Approximate { checks } => (Some(Index::new(&half, 12)), checks),
                Search::Auto if half.len() >= 1024 => (Some(Index::new(&half, 12)), 32),
                _ => (None, 0),
            },
            _ => (None, 0),
        };
        let positions = [&Some(half.clone()), &wide].map(|bank| {
            let mut pos = vec![NONE; set.len()];
            if let Some(bank) = bank {
                for (k, &g) in bank.glyphs.iter().enumerate() {
                    if g < set.len() {
                        pos[g] = k as u32;
                    }
                }
            }
            pos
        });
        let edges = match options.matcher {
            Matcher::Edges { threshold, flow } => Some(edge_field(
                image, extra.flow, flow, set, &half, cols, rows, threshold, space,
            )),
            _ => None,
        };
        let previous = extra.previous.filter(|p| p.cols == cols && p.rows == rows);
        Ok(Self {
            set,
            options,
            cols,
            rows,
            sx,
            sy,
            channels,
            planes,
            model,
            bounds,
            choices,
            half,
            wide,
            tones,
            densities,
            lut,
            index,
            checks,
            edges,
            previous,
            positions,
        })
    }

    /// The samples of the cell(s) at `col` spanning `span` columns, channel-major, offset by `offset`.
    fn gather(&self, col: u32, row: u32, span: u32, offset: [f32; 3], out: &mut Vec<f32>) {
        out.clear();
        let (sx, sy) = (self.sx, self.sy);
        let mut extra = offset;
        if let Feedback::Ordered { size, amount } = self.options.feedback {
            let t = crate::feedback::bayer(size, col, row) * amount;
            if self.options.space == Space::Oklab && self.channels == 3 {
                extra[0] += t;
            } else {
                for e in extra.iter_mut().take(self.channels) {
                    *e += t;
                }
            }
        }
        for (c, plane) in self.planes.iter().enumerate() {
            for y in row * sy..(row + 1) * sy {
                let samples = &plane.row(y)[(col * sx) as usize..((col + span) * sx) as usize];
                out.extend(samples.iter().map(|v| v + extra[c]));
            }
        }
    }

    /// Coverage targets from colour samples: the tone of each, mapped from paper to ink onto
    /// the atlas's density range.
    fn targets(&self, samples: &[f32], n: usize, out: &mut Vec<f32>) {
        out.clear();
        let (ink, paper) = self.tones;
        let span = ink - paper;
        let (lo, hi) = self.densities;
        let space = self.options.space;
        for i in 0..n {
            let t = if self.channels == 1 {
                samples[i]
            } else {
                let c = [samples[i], samples[n + i], samples[2 * n + i]];
                match space {
                    Space::Oklab => c[0],
                    _ => 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2],
                }
            };
            let a = if span.abs() > 1e-3 { (t - paper) / span } else { t };
            out.push(lo + (hi - lo) * a.clamp(0.0, 1.0));
        }
    }

    fn previous_glyph(&self, col: u32, row: u32, wide: bool) -> Option<usize> {
        let prev = self.previous?;
        let cell = prev.get(col, row);
        if cell.has(cell_flags::CONTINUATION) || cell.has(cell_flags::WIDE) != wide {
            return None;
        }
        let g = self.set.index_of(cell.char())?;
        let k = self.positions[usize::from(wide)][g];
        (k != NONE).then_some(k as usize)
    }

    /// The best glyph of `bank` for the cell(s) at `col`, and its cost for comparing runs.
    fn choose(&self, wide: bool, col: u32, row: u32, offset: [f32; 3], scratch: &mut Scratch) -> (Fit, f32) {
        let bank = if wide {
            self.wide.as_ref().expect("wide bank")
        } else {
            &self.half
        };
        let span = if wide { 2 } else { 1 };
        let mut samples = std::mem::take(&mut scratch.samples);
        self.gather(col, row, span, offset, &mut samples);
        let cell = CellSamples::new(&samples, self.channels);
        let previous = (self.options.hysteresis > 0.0)
            .then(|| self.previous_glyph(col, row, wide))
            .flatten();
        let hysteresis = self.options.hysteresis;
        let choices = self.choices.as_ref();
        let result = match self.options.matcher {
            Matcher::Fit => {
                let fit = bank.best(&cell, &self.model, &self.bounds, choices, previous, hysteresis, scratch);
                (fit, fit.residual)
            }
            matcher => {
                let mut targets = std::mem::take(&mut scratch.targets);
                self.targets(&samples, cell.n, &mut targets);
                let (k, cost) = self.pick(matcher, bank, wide, col, row, &targets, previous, scratch);
                scratch.targets = targets;
                let fit = bank.eval(k, &cell, &self.model, &self.bounds, choices, &mut scratch.near);
                (fit, cost)
            }
        };
        scratch.samples = samples;
        result
    }

    /// Glyph and cost by brightness, structure or edges.
    #[expect(clippy::too_many_arguments, reason = "one cell's search")]
    fn pick(
        &self,
        matcher: Matcher,
        bank: &Bank,
        wide: bool,
        col: u32,
        row: u32,
        targets: &[f32],
        previous: Option<usize>,
        scratch: &mut Scratch,
    ) -> (usize, f32) {
        let n = targets.len();
        let hysteresis = self.options.hysteresis;
        let keep = |best: (usize, f32), prev_cost: f32, prev: usize| {
            if prev_cost <= best.1 * (1.0 + hysteresis) + 1e-6 {
                (prev, prev_cost)
            } else {
                best
            }
        };
        let brightness = || -> (usize, f32) {
            let mean = targets.iter().sum::<f32>() / n.max(1) as f32;
            let (lo, hi) = self.densities;
            let step = if hi > lo {
                ((mean - lo) / (hi - lo) * 255.0).round().clamp(0.0, 255.0)
            } else {
                0.0
            };
            let k = usize::from(self.lut[usize::from(wide)][step as usize]);
            let cost = |k: usize| {
                let d = bank.mass(k) / bank.n as f32 - mean;
                n as f32 * d * d
            };
            let best = (k, cost(k));
            match previous {
                Some(p) if p != k => keep(best, cost(p), p),
                _ => best,
            }
        };
        let structure = |scratch: &mut Scratch| -> (usize, f32) {
            let best = match (&self.index, wide) {
                (Some(index), false) => index.nearest(bank, targets, self.checks, &mut scratch.query),
                _ => search::exhaustive(bank, targets),
            };
            match previous {
                Some(p) if p != best.0 => keep(best, search::distance(bank, p, targets, f32::INFINITY), p),
                _ => best,
            }
        };
        match matcher {
            Matcher::Luminance => brightness(),
            Matcher::Structure { .. } => structure(scratch),
            Matcher::Edges { .. } => {
                let edges = self.edges.as_ref().expect("edge field");
                let (angle, strength) = edges.cells[(row * self.cols + col) as usize];
                if wide || strength < edges.threshold || edges.glyphs.is_empty() {
                    return brightness();
                }
                let diff = |a: f32| {
                    let d = (a - angle).rem_euclid(std::f32::consts::PI);
                    d.min(std::f32::consts::PI - d)
                };
                let near: Vec<usize> = edges
                    .glyphs
                    .iter()
                    .filter(|&&(_, a)| diff(a) <= std::f32::consts::FRAC_PI_8)
                    .map(|&(k, _)| k)
                    .collect();
                if near.is_empty() {
                    let k = edges
                        .glyphs
                        .iter()
                        .min_by(|a, b| diff(a.1).total_cmp(&diff(b.1)))
                        .map(|&(k, _)| k)
                        .expect("not empty");
                    return (k, search::distance(bank, k, targets, f32::INFINITY));
                }
                near.iter()
                    .map(|&k| (k, search::distance(bank, k, targets, f32::INFINITY)))
                    .fold((near[0], f32::INFINITY), |a, b| if b.1 < a.1 { b } else { a })
            }
            Matcher::Fit => unreachable!("handled by the caller"),
        }
    }

    /// The glyphs of one row, with `offsets` added per cell (or none).
    fn row(&self, row: u32, offsets: Option<&[[f32; 3]]>, scratch: &mut Scratch) -> Vec<Placed> {
        let cols = self.cols as usize;
        let offset = |c: usize| offsets.map_or([0.0; 3], |o| o[c]);
        let Some(_) = &self.wide else {
            return (0..cols)
                .map(|c| Placed {
                    fit: self.choose(false, c as u32, row, offset(c), scratch).0,
                    wide: false,
                })
                .collect();
        };
        // A dynamic program over the row: each position is reached by a half-width glyph from
        // the one before or a full-width glyph from two before, whichever costs less in total.
        let halves: Vec<(Fit, f32)> = (0..cols)
            .map(|c| self.choose(false, c as u32, row, offset(c), scratch))
            .collect();
        let wides: Vec<(Fit, f32)> = (0..cols.saturating_sub(1))
            .map(|c| {
                let o = [0, 1, 2].map(|i| (offset(c)[i] + offset(c + 1)[i]) / 2.0);
                self.choose(true, c as u32, row, o, scratch)
            })
            .collect();
        let mut total = vec![f32::INFINITY; cols + 1];
        let mut from_wide = vec![false; cols + 1];
        total[0] = 0.0;
        for i in 1..=cols {
            let half_cost = if self.half.glyphs[0] == usize::MAX && self.half.len() == 1 && i >= 2 {
                // No half-width glyph but the blank: use it only where a wide glyph cannot go.
                f32::INFINITY
            } else {
                total[i - 1] + halves[i - 1].1
            };
            total[i] = half_cost;
            if i >= 2 {
                let w = total[i - 2] + wides[i - 2].1;
                if w < total[i] {
                    total[i] = w;
                    from_wide[i] = true;
                }
            }
            if !total[i].is_finite() {
                total[i] = total[i - 1] + halves[i - 1].1;
                from_wide[i] = false;
            }
        }
        let mut placed = Vec::with_capacity(cols);
        let mut i = cols;
        while i > 0 {
            if from_wide[i] {
                placed.push(Placed {
                    fit: wides[i - 2].0,
                    wide: true,
                });
                i -= 2;
            } else {
                placed.push(Placed {
                    fit: halves[i - 1].0,
                    wide: false,
                });
                i -= 1;
            }
        }
        placed.reverse();
        placed
    }

    fn char_of(&self, wide: bool, k: usize) -> char {
        let bank = if wide {
            self.wide.as_ref().expect("wide")
        } else {
            &self.half
        };
        let g = bank.glyphs[k];
        if g == usize::MAX { ' ' } else { self.set.atlas.chars[g] }
    }

    fn store(&self, c: [f32; 3], choice: u32) -> u32 {
        if let Some(choices) = &self.choices {
            if choice != NONE {
                return choice;
            }
            let mut near = Vec::new();
            choices.nearest(c, self.channels, 1, &mut near);
            return choices.stored[near[0]];
        }
        let space = self.options.space;
        let c = if self.channels == 1 { [c[0]; 3] } else { c };
        if space == Space::Srgb {
            // Already sRGB-encoded: round to code values without going through linear light.
            let code = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            return color::rgb_u32(Rgb8::new(code(c[0]), code(c[1]), code(c[2])));
        }
        let lin = if self.channels == 1 {
            [color::tone_to_linear(space, c[0]); 3]
        } else {
            color::to_linear(space, c)
        };
        color::rgb_u32(Rgb8::from_linear(lin))
    }

    fn write_row(&self, placed: &[Placed], out: &mut [Cell]) {
        let indexed = self.choices.as_ref().is_some_and(|c| c.indexed);
        let mut col = 0;
        for p in placed {
            let ch = self.char_of(p.wide, p.fit.glyph) as u32;
            let mut flags = if indexed { cell_flags::INDEXED } else { 0 };
            if p.wide {
                flags |= cell_flags::WIDE;
            }
            let cell = Cell {
                ch: ch | flags,
                fg: self.store(p.fit.fg, p.fit.fg_choice),
                bg: self.store(p.fit.bg, p.fit.bg_choice),
            };
            out[col] = cell;
            if p.wide {
                out[col + 1] = Cell {
                    ch: (cell.ch & !cell_flags::WIDE) | cell_flags::CONTINUATION,
                    ..cell
                };
                col += 2;
            } else {
                col += 1;
            }
        }
    }

    /// Converts row by row in order, spreading each cell's error to the cells after it.
    fn diffuse(&self, cells: &mut [Cell], cancel: &CancelToken) -> Result<(), Error> {
        let Feedback::Diffuse {
            kernel,
            serpentine,
            amount,
        } = self.options.feedback
        else {
            unreachable!("diffusing");
        };
        let (cols, rows) = (self.cols as usize, self.rows as usize);
        let reach = kernel.taps.iter().map(|t| usize::from(t.dy)).max().unwrap_or(0) + 1;
        // Rows of accumulated error, reused round-robin.
        let mut errors = vec![vec![[0.0f32; 3]; cols]; reach];
        let mut scratch = Scratch::default();
        let divisor = f32::from(kernel.divisor);
        let spread =
            |errors: &mut [Vec<[f32; 3]>], row: usize, col: usize, e: [f32; 3], flip: bool, down_only: bool| {
                let below: f32 = kernel
                    .taps
                    .iter()
                    .filter(|t| t.dy > 0)
                    .map(|t| f32::from(t.weight))
                    .sum();
                for t in kernel.taps {
                    if down_only && t.dy == 0 {
                        continue;
                    }
                    let dx = if flip { -i32::from(t.dx) } else { i32::from(t.dx) };
                    let x = col as i32 + dx;
                    if x < 0 || x >= cols as i32 || row + usize::from(t.dy) >= rows {
                        continue;
                    }
                    let w = if down_only && below > 0.0 {
                        f32::from(t.weight) / below * kernel.taps.iter().map(|t| f32::from(t.weight)).sum::<f32>()
                            / divisor
                    } else {
                        f32::from(t.weight) / divisor
                    };
                    let slot = &mut errors[(row + usize::from(t.dy)) % reach][x as usize];
                    for c in 0..3 {
                        slot[c] = (slot[c] + e[c] * w * amount).clamp(-1.0, 1.0);
                    }
                }
            };
        for row in 0..rows {
            if row % 8 == 0 {
                cancel.check()?;
            }
            let out = &mut cells[row * cols..(row + 1) * cols];
            let flip = serpentine && row % 2 == 1;
            if self.wide.is_some() {
                let offsets = errors[row % reach].clone();
                let placed = self.row(row as u32, Some(&offsets), &mut scratch);
                self.write_row(&placed, out);
                let mut col = 0;
                for p in &placed {
                    for k in 0..if p.wide { 2 } else { 1 } {
                        spread(&mut errors, row, col + k, p.fit.error, false, true);
                    }
                    col += if p.wide { 2 } else { 1 };
                }
            } else {
                let order: Vec<usize> = if flip {
                    (0..cols).rev().collect()
                } else {
                    (0..cols).collect()
                };
                for col in order {
                    let offset = errors[row % reach][col];
                    let (fit, _) = self.choose(false, col as u32, row as u32, offset, &mut scratch);
                    self.write_row(&[Placed { fit, wide: false }], &mut out[col..=col]);
                    spread(&mut errors, row, col, fit.error, flip, false);
                }
            }
            errors[row % reach].iter_mut().for_each(|e| *e = [0.0; 3]);
        }
        Ok(())
    }
}

/// Planes in fit-space coordinates: tones for one channel, colours for three.
fn to_space(linear: &[Plane<f32>], space: Space, channels: usize) -> Vec<Plane<f32>> {
    let (w, h) = (linear[0].width(), linear[0].height());
    if channels == 1 {
        return vec![linear[0].map(|v| space.tone_of_luminance(v.max(0.0)))];
    }
    let source: [&Plane<f32>; 3] = match linear {
        [g] => [g, g, g],
        _ => [&linear[0], &linear[1], &linear[2]],
    };
    let mut out = [Vec::with_capacity((w * h) as usize), Vec::new(), Vec::new()];
    out[1].reserve((w * h) as usize);
    out[2].reserve((w * h) as usize);
    for i in 0..(w * h) as usize {
        let c = space.color([0, 1, 2].map(|k| source[k].as_slice()[i].clamp(0.0, 1.0)));
        for k in 0..3 {
            out[k].push(c[k]);
        }
    }
    out.into_iter()
        .map(|data| Plane::from_vec(w, h, data).expect("sized"))
        .collect()
}

/// Edge directions and strengths per cell, from a flow field or from Sobel gradients and the
/// structure tensor of the image's tones (Bigün & Granlund, 1987).
#[expect(clippy::too_many_arguments, reason = "the pieces of one field")]
fn edge_field(
    image: &Image,
    flow: Option<&Image>,
    kind: FlowKind,
    set: &GlyphSet,
    half: &Bank,
    cols: u32,
    rows: u32,
    threshold: f32,
    space: Space,
) -> EdgeField {
    let (cw, ch) = set.cell();
    let mut cells = vec![(0.0f32, 0.0f32); (cols * rows) as usize];
    // Directions measured on a working grid of `ex × ey` pixels a cell, turned into the atlas
    // cell's own proportions.
    let to_cell = |angle: f32, ex: f32, ey: f32| {
        let (s, c) = (libm::sinf(angle), libm::cosf(angle));
        libm::atan2f(s * ch as f32 / ey, c * cw as f32 / ex).rem_euclid(std::f32::consts::PI)
    };
    if let Some(flow) = flow.filter(|f| f.color_planes().len() == 3) {
        let (fw, fh) = (flow.width(), flow.height());
        let planes = flow.color_planes();
        let mut acc = vec![[0.0f64; 3]; cells.len()];
        for y in 0..fh {
            let row = (u64::from(y) * u64::from(rows) / u64::from(fh)) as u32;
            for x in 0..fw {
                let col = (u64::from(x) * u64::from(cols) / u64::from(fw)) as u32;
                let (dx, dy, s) = (planes[0].get(x, y), planes[1].get(x, y), planes[2].get(x, y));
                let mut angle = libm::atan2f(dy, dx);
                if kind == FlowKind::Gradient {
                    angle += std::f32::consts::FRAC_PI_2;
                }
                let a = &mut acc[(row * cols + col) as usize];
                a[0] += f64::from(s * libm::cosf(2.0 * angle));
                a[1] += f64::from(s * libm::sinf(2.0 * angle));
                a[2] += 1.0;
            }
        }
        let (ex, ey) = (fw as f32 / cols as f32, fh as f32 / rows as f32);
        for (cell, a) in cells.iter_mut().zip(&acc) {
            if a[2] > 0.0 {
                let angle = 0.5 * libm::atan2(a[1], a[0]) as f32;
                let strength = ((a[0] * a[0] + a[1] * a[1]).sqrt() / a[2]) as f32;
                *cell = (to_cell(angle, ex, ey), strength);
            }
        }
    } else {
        let ex = (image.width() as f32 / cols as f32).round().clamp(3.0, 12.0) as u32;
        let ey = (image.height() as f32 / rows as f32).round().clamp(3.0, 12.0) as u32;
        let luminance = match image.color_planes() {
            [g] => g.clone(),
            [r, g, b] => Plane::from_fn(r.width(), r.height(), |x, y| {
                dither_color::luminance([r.get(x, y), g.get(x, y), b.get(x, y)])
            }),
            _ => unreachable!("one or three colour planes"),
        };
        let tones = resample(&luminance, cols * ex, rows * ey).map(|v| space.tone_of_luminance(v.max(0.0)));
        let (w, h) = (i64::from(tones.width()), i64::from(tones.height()));
        let at = |x: i64, y: i64| tones.get(x.clamp(0, w - 1) as u32, y.clamp(0, h - 1) as u32);
        let mut acc = vec![[0.0f64; 4]; cells.len()];
        for y in 0..h {
            for x in 0..w {
                let gx = at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1)
                    - at(x - 1, y - 1)
                    - 2.0 * at(x - 1, y)
                    - at(x - 1, y + 1);
                let gy = at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1)
                    - at(x - 1, y - 1)
                    - 2.0 * at(x, y - 1)
                    - at(x + 1, y - 1);
                let a = &mut acc[((y as u32 / ey) * cols + x as u32 / ex) as usize];
                a[0] += f64::from(gx * gx);
                a[1] += f64::from(gx * gy);
                a[2] += f64::from(gy * gy);
                a[3] += f64::from((gx * gx + gy * gy).sqrt());
            }
        }
        let norm = 8.0 * f64::from(ex * ey).sqrt();
        for (cell, a) in cells.iter_mut().zip(&acc) {
            let (angle, coherence) = tensor_direction(a[0] as f32, a[1] as f32, a[2] as f32);
            let strength = (a[3] / norm) as f32 * coherence;
            *cell = (to_cell(angle, ex as f32, ey as f32), strength);
        }
    }
    // The atlas's stroke characters, or failing those, any glyph that clearly runs one way.
    let candidates = |strict: bool| -> Vec<(usize, f32)> {
        (0..half.len())
            .filter_map(|k| {
                let g = *half.glyphs.get(k)?;
                let info = set.info.get(g)?;
                let c = set.atlas.chars[g];
                let ok = if strict {
                    STROKES.contains(c) && info.density > 0.0
                } else {
                    info.coherence >= 0.5 && info.density > 0.01 && info.density < 0.7 && !charset::is_wide(c)
                };
                ok.then_some((k, info.orientation))
            })
            .collect()
    };
    let mut glyphs = candidates(true);
    if glyphs.is_empty() {
        glyphs = candidates(false);
    }
    EdgeField {
        cells,
        threshold,
        glyphs,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use dither_base::{Layout as Planes, Transfer};

    use super::*;
    use crate::atlas::{AtlasOptions, build};
    use crate::{Charset, Depth};

    fn glyphs(charset: Charset, cell: (u32, u32)) -> GlyphSet {
        // The built-in font at its own width, centred in the cell.
        let options = AtlasOptions {
            charset,
            size: cell.0 as f32,
            cell: Some(cell),
            ..AtlasOptions::default()
        };
        GlyphSet::new(Arc::new(build(None, &options).unwrap()))
    }

    fn rgb(w: u32, h: u32, f: impl Fn(u32, u32) -> [f32; 3]) -> Image {
        let planes = (0..3).map(|c| Plane::from_fn(w, h, |x, y| f(x, y)[c])).collect();
        Image::new(Planes::Rgb, Transfer::Linear, planes).unwrap()
    }

    #[test]
    fn sextant_fit_reproduces_a_two_colour_image_exactly() {
        let set = glyphs(Charset::Sextants, (8, 12));
        // 4×2 cells of 8×12; a diagonal pattern in two colours on the 2×3 sub-grid.
        let (a, b) = (Rgb8::new(200, 30, 90), Rgb8::new(10, 160, 220));
        let image = rgb(32, 24, |x, y| {
            if (x / 4 + y / 4) % 3 == 0 {
                a.linear()
            } else {
                b.linear()
            }
        });
        let options = Options {
            layout: Layout::Columns(4),
            ..Options::default()
        };
        let grid = convert(&image, &set, &options, Extra::default(), &CancelToken::never()).unwrap();
        assert_eq!((grid.cols, grid.rows), (4, 2));
        for cell in &grid.cells {
            let colours = [cell.fg, cell.bg];
            let bits = crate::mosaic::sextant_bits(cell.char()).unwrap();
            if bits != 0 {
                assert!(
                    colours.contains(&color::rgb_u32(a)) || colours.contains(&color::rgb_u32(b)),
                    "{cell:?}"
                );
            }
        }
        let rendered = crate::render::render(&grid, &set.atlas, &crate::render::RenderOptions::default());
        for y in 0..24 {
            for x in 0..32 {
                let want = if (x / 4 + y / 4) % 3 == 0 { a } else { b };
                let got = Rgb8::from_linear([0, 1, 2].map(|c| rendered.planes()[c].get(x, y)));
                assert_eq!(got, want, "{x},{y}");
            }
        }
    }

    #[test]
    fn luminance_follows_brightness_and_palettes_hold() {
        let set = glyphs(Charset::Shades, (8, 16));
        let image = rgb(80, 16, |x, _| {
            [dither_color::transfer::srgb_to_linear(x as f32 / 79.0); 3]
        });
        let options = Options {
            matcher: Matcher::Luminance,
            layout: Layout::Columns(10),
            color: ColorMode {
                roles: Roles::Mono,
                ..ColorMode::default()
            },
            ..Options::default()
        };
        let grid = convert(&image, &set, &options, Extra::default(), &CancelToken::never()).unwrap();
        let row: String = grid.row(0).iter().map(Cell::char).collect();
        assert!(row.starts_with(' ') && row.ends_with('█'), "{row}");
        let options = Options {
            color: ColorMode {
                depth: Depth::Ansi16,
                ..ColorMode::default()
            },
            ..options
        };
        let grid = convert(&image, &set, &options, Extra::default(), &CancelToken::never()).unwrap();
        assert!(
            grid.cells
                .iter()
                .all(|c| c.has(cell_flags::INDEXED) && c.fg < 16 && c.bg < 16)
        );
    }

    #[test]
    fn diffusion_keeps_the_mean_tone_with_two_glyphs() {
        // Only blank and full blocks in black and white: without feedback a 40% gray is all one;
        // with it, about 40% of cells are full.
        let set = glyphs(Charset::Custom(" █".into()), (4, 4));
        let image = rgb(64, 64, |_, _| [dither_color::transfer::srgb_to_linear(0.4); 3]);
        let mut options = Options {
            layout: Layout::Columns(16),
            color: ColorMode {
                roles: Roles::Mono,
                ..ColorMode::default()
            },
            ..Options::default()
        };
        let count = |options: &Options| {
            let grid = convert(&image, &set, options, Extra::default(), &CancelToken::never()).unwrap();
            grid.cells.iter().filter(|c| c.char() == '█').count()
        };
        let none = count(&options);
        assert!(none == 0 || none == 256);
        options.feedback = Feedback::Diffuse {
            kernel: crate::feedback::CellKernel::by_name("floyd-steinberg").unwrap(),
            serpentine: true,
            amount: 1.0,
        };
        let full = count(&options);
        assert!((90..=115).contains(&full), "{full}");
        options.feedback = Feedback::Ordered { size: 4, amount: 1.0 };
        let ordered = count(&options);
        assert!((80..=128).contains(&ordered), "{ordered}");
    }

    #[test]
    fn edges_get_directional_characters() {
        let set = glyphs(Charset::Custom(" .:-=+*#%@|/\\_".into()), (8, 16));
        // A vertical step: cells along it should be '|'.
        let image = rgb(160, 160, |x, _| if x < 80 { [0.0; 3] } else { [1.0; 3] });
        let options = Options {
            matcher: Matcher::Edges {
                threshold: 0.2,
                flow: FlowKind::Tangent,
            },
            layout: Layout::Columns(20),
            color: ColorMode {
                roles: Roles::Mono,
                ..ColorMode::default()
            },
            ..Options::default()
        };
        let grid = convert(&image, &set, &options, Extra::default(), &CancelToken::never()).unwrap();
        let middle: String = (0..grid.rows).map(|r| grid.get(10, r).char()).collect();
        let left: String = (0..grid.rows).map(|r| grid.get(9, r).char()).collect();
        assert!(
            middle.chars().chain(left.chars()).filter(|&c| c == '|').count() >= grid.rows as usize,
            "{left} {middle}"
        );
        assert_eq!(grid.get(2, 3).char(), ' ');
        let densest = set
            .info
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.density.total_cmp(&b.1.density))
            .unwrap()
            .0;
        assert_eq!(grid.get(17, 3).char(), set.atlas.chars[densest]);
    }

    #[test]
    fn hysteresis_keeps_the_previous_frame() {
        let set = glyphs(Charset::Ascii, (8, 16));
        let image = rgb(64, 64, |x, y| [((x * 7 + y * 3) % 64) as f32 / 64.0; 3]);
        let base = Options {
            matcher: Matcher::Structure { search: Search::Exact },
            layout: Layout::Columns(8),
            color: ColorMode {
                roles: Roles::Mono,
                ..ColorMode::default()
            },
            ..Options::default()
        };
        let first = convert(&image, &set, &base, Extra::default(), &CancelToken::never()).unwrap();
        let mut other = first.clone();
        for cell in &mut other.cells {
            cell.ch = '#' as u32;
        }
        let sticky = Options {
            hysteresis: 100.0,
            ..base.clone()
        };
        let extra = Extra {
            previous: Some(&other),
            ..Extra::default()
        };
        let kept = convert(&image, &set, &sticky, extra, &CancelToken::never()).unwrap();
        assert!(kept.cells.iter().all(|c| c.char() == '#'));
        let fresh = convert(&image, &set, &base, extra, &CancelToken::never()).unwrap();
        assert_eq!(fresh, first);
    }

    #[test]
    fn approximate_structure_search_agrees_mostly() {
        let set = glyphs(Charset::Octants, (8, 16));
        let image = rgb(128, 128, |x, y| [((x / 3 + y / 5) % 7) as f32 / 7.0; 3]);
        let run = |search| {
            let options = Options {
                matcher: Matcher::Structure { search },
                layout: Layout::Columns(16),
                sampling: Sampling::Grid(4, 8),
                ..Options::default()
            };
            convert(&image, &set, &options, Extra::default(), &CancelToken::never()).unwrap()
        };
        let exact = run(Search::Exact);
        let unlimited = run(Search::Approximate { checks: usize::MAX });
        let chars = |g: &CharGrid| g.cells.iter().map(Cell::char).collect::<Vec<_>>();
        assert_eq!(chars(&exact), chars(&unlimited));
    }
}
