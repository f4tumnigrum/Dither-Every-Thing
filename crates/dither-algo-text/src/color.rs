//! Colour modes and terminal palettes.

use dither_color::{Palette, Rgb8, Space, oklab_to_linear, transfer::srgb_to_linear};

/// Which colours a cell may choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Roles {
    /// Fixed ink and paper colours; only the character varies.
    Mono,
    /// A colour per cell for the ink over a fixed background.
    Foreground,
    /// Ink and background colours per cell, fitted jointly with the character.
    #[default]
    Both,
}

/// What the free colours are drawn from.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum Depth {
    #[default]
    Truecolor,
    /// The 16 ANSI colours, stored as indices.
    Ansi16,
    /// The xterm 256-colour palette, stored as indices.
    Xterm256,
    /// A palette of the user's, stored as RGB.
    Palette(Palette),
}

/// How cells are coloured: the free colours, what they come from, and the fixed ones.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorMode {
    pub roles: Roles,
    pub depth: Depth,
    /// The ink of [`Roles::Mono`].
    pub ink: Rgb8,
    /// The paper of [`Roles::Mono`] and [`Roles::Foreground`].
    pub paper: Rgb8,
    /// The RGB of the 16 ANSI colours, for matching and display.
    pub ansi: AnsiColors,
}

impl Default for ColorMode {
    fn default() -> Self {
        Self {
            roles: Roles::Both,
            depth: Depth::Truecolor,
            ink: Rgb8::WHITE,
            paper: Rgb8::BLACK,
            ansi: AnsiColors::Xterm,
        }
    }
}

/// Which RGB values the 16 ANSI colours stand for. Terminals differ; these are the two common
/// references.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AnsiColors {
    /// xterm's defaults.
    #[default]
    Xterm,
    /// The IBM VGA text-mode colours ANSI art was drawn for.
    Vga,
}

/// xterm's default 16 colours, in ANSI order (black, red, green, yellow, blue, magenta, cyan,
/// white, then the bright ones).
const XTERM_16: [u32; 16] = [
    0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5, 0x7f7f7f, 0xff0000, 0x00ff00,
    0xffff00, 0x5c5cff, 0xff00ff, 0x00ffff, 0xffffff,
];

/// The VGA text colours in ANSI order (so index 3 is brown, the VGA's dark yellow).
const VGA_16: [u32; 16] = [
    0x000000, 0xaa0000, 0x00aa00, 0xaa5500, 0x0000aa, 0xaa00aa, 0x00aaaa, 0xaaaaaa, 0x555555, 0xff5555, 0x55ff55,
    0xffff55, 0x5555ff, 0xff55ff, 0x55ffff, 0xffffff,
];

impl AnsiColors {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "xterm" => Some(Self::Xterm),
            "vga" => Some(Self::Vga),
            _ => None,
        }
    }

    pub fn sixteen(self) -> [u32; 16] {
        match self {
            Self::Xterm => XTERM_16,
            Self::Vga => VGA_16,
        }
    }

    /// The 256-colour table: these 16, the 6×6×6 cube with xterm's levels, then 24 grays.
    pub fn table(self) -> [u32; 256] {
        let mut out = [0u32; 256];
        out[..16].copy_from_slice(&self.sixteen());
        const LEVELS: [u32; 6] = [0, 95, 135, 175, 215, 255];
        for i in 0..216 {
            let (r, g, b) = (LEVELS[i / 36], LEVELS[i / 6 % 6], LEVELS[i % 6]);
            out[16 + i] = r << 16 | g << 8 | b;
        }
        for i in 0..24 {
            let v = 8 + 10 * i as u32;
            out[232 + i] = v << 16 | v << 8 | v;
        }
        out
    }
}

/// The colour of a cell colour field: RGB, or a palette index when `indexed`.
pub fn resolve(value: u32, indexed: bool, table: &[u32; 256]) -> Rgb8 {
    if indexed {
        Rgb8::from_u32(table[(value & 0xff) as usize])
    } else {
        Rgb8::from_u32(value & 0xff_ffff)
    }
}

pub fn rgb_u32(c: Rgb8) -> u32 {
    u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b)
}

/// Linear light from coordinates in `space`, inverting [`Space::color`].
pub fn to_linear(space: Space, c: [f32; 3]) -> [f32; 3] {
    match space {
        Space::Linear => c,
        Space::Srgb => c.map(srgb_to_linear),
        Space::Oklab => oklab_to_linear(c),
    }
}

/// Linear light from a tone in `space`, inverting [`Space::tone_of_luminance`] for grays.
pub fn tone_to_linear(space: Space, t: f32) -> f32 {
    match space {
        Space::Linear => t,
        Space::Srgb => srgb_to_linear(t),
        Space::Oklab => t * t * t,
    }
}

/// The range a colour coordinate may take in `space`, for clamping fitted colours. OKLab's
/// chroma axes are not boxed, so only lightness is clamped there.
pub fn bounds(space: Space, channel: usize, channels: usize) -> (f32, f32) {
    if space == Space::Oklab && channels == 3 && channel > 0 {
        (-0.5, 0.5)
    } else {
        (0.0, 1.0)
    }
}

/// The colours free roles may take, in fit-space coordinates, with what each stores as.
#[derive(Debug, Clone, PartialEq)]
pub struct Choices {
    /// Coordinates per channel.
    pub coords: Vec<[f32; 3]>,
    /// What a cell stores for each: an index with the INDEXED flag, or RGB.
    pub stored: Vec<u32>,
    pub indexed: bool,
}

impl Choices {
    /// The colours of `depth` in `space` (`channels` 1 for tones), or `None` for truecolour.
    pub fn new(depth: &Depth, ansi: AnsiColors, space: Space, channels: usize) -> Option<Self> {
        let (rgb, stored, indexed): (Vec<Rgb8>, Vec<u32>, bool) = match depth {
            Depth::Truecolor => return None,
            Depth::Ansi16 => (
                ansi.sixteen().iter().map(|&c| Rgb8::from_u32(c)).collect(),
                (0..16).collect(),
                true,
            ),
            Depth::Xterm256 => (
                ansi.table().iter().map(|&c| Rgb8::from_u32(c)).collect(),
                (0..256).collect(),
                true,
            ),
            Depth::Palette(p) => (
                p.colors().to_vec(),
                p.colors().iter().map(|&c| rgb_u32(c)).collect(),
                false,
            ),
        };
        let coords = rgb
            .iter()
            .map(|c| {
                let lin = c.linear();
                if channels == 1 {
                    [space.tone(lin), 0.0, 0.0]
                } else {
                    space.color(lin)
                }
            })
            .collect();
        Some(Self {
            coords,
            stored,
            indexed,
        })
    }

    /// The `k` colours closest to `c` (first `channels` coordinates), closest first, ties to the
    /// lower index.
    pub fn nearest(&self, c: [f32; 3], channels: usize, k: usize, out: &mut Vec<usize>) {
        out.clear();
        let mut best: Vec<(f32, usize)> = Vec::with_capacity(k + 1);
        for (i, p) in self.coords.iter().enumerate() {
            let d: f32 = (0..channels).map(|j| (p[j] - c[j]) * (p[j] - c[j])).sum();
            if best.len() < k || d < best[best.len() - 1].0 {
                let at = best.partition_point(|&(e, _)| e <= d);
                best.insert(at, (d, i));
                best.truncate(k);
            }
        }
        out.extend(best.iter().map(|&(_, i)| i));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_256_table_has_xterm_values() {
        let t = AnsiColors::Xterm.table();
        assert_eq!(t[16], 0x000000);
        assert_eq!(t[21], 0x0000ff);
        assert_eq!(t[196], 0xff0000);
        assert_eq!(t[231], 0xffffff);
        assert_eq!(t[232], 0x080808);
        assert_eq!(t[255], 0xeeeeee);
    }

    #[test]
    fn nearest_orders_by_distance() {
        let choices = Choices::new(&Depth::Ansi16, AnsiColors::Xterm, Space::Srgb, 3).unwrap();
        let mut out = Vec::new();
        choices.nearest([1.0, 0.0, 0.0], 3, 2, &mut out);
        assert_eq!(out[0], 9);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn spaces_invert() {
        for space in Space::ALL {
            let c = [0.2, 0.5, 0.7];
            let back = to_linear(space, space.color(c));
            for i in 0..3 {
                assert!((back[i] - c[i]).abs() < 1e-3, "{space:?}");
            }
        }
    }
}
