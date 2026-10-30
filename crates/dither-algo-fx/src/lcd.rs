//! LCDs of handhelds (§9.7): the dot matrix of the Game Boy with its gaps, ghosting, a backlight
//! tint and the colour of the Game Boy Advance's screen. `shaders/lcd.wgsl`.
//!
//! Passes: `composite` (cells, colour correction, backlight, gaps), then `ghost` from the previous
//! output.

use dither_base::{CancelToken, Cancelled, Image};
use dither_color::transfer::linear_to_srgb;

use crate::grid::in_cell;
use crate::pixel::{Px, Rgba, lerp3, pass, rgb, with_rgb};
use crate::temporal::{History, ghost};

/// How the GBA's panel mixes channels: each row sums to 1, so grays stay gray and only saturation
/// drops. An approximation chosen by eye for this project, not a measurement: it gives the dim,
/// washed-out look of the unlit screen that games were drawn to make up for.
pub const GBA_CROSSTALK: [[f32; 3]; 3] = [[0.80, 0.15, 0.05], [0.10, 0.75, 0.15], [0.08, 0.12, 0.80]];

crate::uniform! {
    pub struct Lcd as "LcdParams" {
        /// Output pixels per LCD pixel.
        pub cell: u32,
        /// Width of the gap along the right and bottom of each LCD pixel, in pixels.
        pub gap: f32,
        /// How much the gaps show `grid_color`, 0 to 1.
        pub grid_opacity: f32,
        pub grid_color: [f32; 3],
        /// The backlight's colour, multiplied in.
        pub tint: [f32; 3],
        /// Light that leaks through dark pixels, 0 to 1.
        pub leak: f32,
        /// How much of the GBA colour correction to apply, 0 to 1.
        pub gba: f32,
        /// What each frame keeps of the previous output, 0 to 1.
        pub ghosting: f32,
    }
}

impl Lcd {
    /// Changes nothing.
    pub const IDENTITY: Self = Self {
        cell: 1,
        gap: 0.0,
        grid_opacity: 0.0,
        grid_color: [0.0; 3],
        tint: [1.0; 3],
        leak: 0.0,
        gba: 0.0,
        ghosting: 0.0,
    };
}

/// What a game's colour looks like on the GBA's screen. The game's 5-bit values were meant as
/// sRGB-like code values; the panel answers them with a steep gamma of about 4 (so midtones come out
/// dark) and mixes neighbouring channels ([`GBA_CROSSTALK`]).
pub fn gba_color(c: [f32; 3]) -> [f32; 3] {
    let panel = c.map(|v| {
        let e = linear_to_srgb(v.clamp(0.0, 1.0));
        let e2 = e * e;
        e2 * e2
    });
    GBA_CROSSTALK.map(|row| row[0] * panel[0] + row[1] * panel[1] + row[2] * panel[2])
}

/// The `composite` pass at one pixel.
pub fn composite_at(src: &Rgba, p: &Lcd, x: u32, y: u32) -> Px {
    let cell = p.cell.max(1);
    let (_, centre) = in_cell(x, y, cell);
    let c = src.load(centre[0], centre[1]);
    let color = lerp3(rgb(c), gba_color(rgb(c)), p.gba);
    let lit = color.map(|v| p.leak + (1.0 - p.leak) * v);
    let lit = [lit[0] * p.tint[0], lit[1] * p.tint[1], lit[2] * p.tint[2]];
    let open = |i: u32| (cell as f32 - p.gap - (i % cell) as f32).clamp(0.0, 1.0);
    let cover = open(x) * open(y);
    with_rgb(lerp3(lit, p.grid_color, (1.0 - cover) * p.grid_opacity), c[3])
}

/// The LCD for one frame. `history` holds the previous output for ghosting.
pub fn lcd(image: &Image, p: &Lcd, history: &mut History, cancel: &CancelToken) -> Result<Image, Cancelled> {
    let src = Rgba::from_image(image);
    let lit = pass(src.width(), src.height(), cancel, |x, y| composite_at(&src, p, x, y))?;
    let shown = ghost(&lit, history.last(), p.ghosting, cancel)?;
    Ok(history.show(shown, image.layout().has_alpha()))
}

#[cfg(test)]
mod tests {
    use dither_base::{Layout, Plane, Transfer};

    use super::*;
    use crate::grid::{Upscale, upscale};

    fn chart() -> Image {
        let planes = (0..3)
            .map(|c| Plane::from_fn(6, 4, |x, y| ((x * 3 + y * 5 + c * 2) % 11) as f32 / 10.0))
            .collect();
        Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()
    }

    fn run(image: &Image, p: &Lcd) -> Image {
        lcd(image, p, &mut History::new(), &CancelToken::never()).unwrap()
    }

    #[test]
    fn identity_changes_nothing() {
        assert_eq!(run(&chart(), &Lcd::IDENTITY), chart());
        assert_eq!(Lcd::IDENTITY.tint, [1.0; 3]);
    }

    #[test]
    fn gaps_show_the_grid_color() {
        let big = upscale(&chart(), &Upscale { scale: 4 });
        let p = Lcd {
            cell: 4,
            gap: 1.0,
            grid_opacity: 1.0,
            grid_color: [0.5, 0.6, 0.7],
            ..Lcd::IDENTITY
        };
        let out = run(&big, &p);
        assert_eq!(out.planes()[2].get(3, 1), 0.7);
        assert_eq!(out.planes()[2].get(1, 3), 0.7);
        assert_eq!(out.planes()[2].get(2, 2), big.planes()[2].get(2, 2));
    }

    #[test]
    fn gba_keeps_gray_gray_and_darkens_midtones() {
        let gray = gba_color([0.2; 3]);
        assert!((gray[0] - gray[1]).abs() < 1e-6 && (gray[1] - gray[2]).abs() < 1e-6);
        assert!(gray[0] < 0.2);
        let white = gba_color([1.0; 3]);
        assert!(white.iter().all(|v| (v - 1.0).abs() < 1e-6));
        let red = gba_color([1.0, 0.0, 0.0]);
        assert!(red[1] > 0.0 && red[0] < 1.0);
    }

    #[test]
    fn backlight_tints_and_leaks() {
        let black = Image::new(Layout::Gray, Transfer::Linear, vec![Plane::new(2, 2, 0.0)]).unwrap();
        let p = Lcd {
            tint: [0.5, 1.0, 1.0],
            leak: 0.1,
            ..Lcd::IDENTITY
        };
        let out = run(&black, &p);
        assert!((out.planes()[0].get(0, 0) - 0.05).abs() < 1e-7);
        assert!((out.planes()[1].get(0, 0) - 0.1).abs() < 1e-7);
    }
}
