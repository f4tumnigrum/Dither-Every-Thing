//! E-ink (§9.7): few gray levels between a gray black and a dim paper white, muted or no colour,
//! and ghosts of earlier pages until a full refresh. `shaders/eink.wgsl`.
//!
//! Passes: `composite`, then `ghost` from the previous output.

use dither_base::{CancelToken, Cancelled, Image};
use dither_color::transfer::{linear_to_srgb, srgb_to_linear};

use crate::pixel::{Px, Rgba, lerp, lerp4, luminance, pass, rgb};
use crate::temporal::History;

crate::uniform! {
    pub struct Eink as "EinkParams" {
        /// Gray levels the panel can show, evenly spaced in sRGB code values; below 2 there is no limit.
        pub levels: u32,
        /// Reflectance of the darkest and lightest states, linear light.
        pub black: f32,
        pub white: f32,
        /// 0 for a gray panel, 1 to keep the colour.
        pub saturation: f32,
        /// What each frame keeps of the previous page, 0 to 1.
        pub ghosting: f32,
        /// A full refresh, which clears the ghosts, every this many frames; 0 never.
        pub refresh: u32,
        pub frame: u32,
    }
}

impl Eink {
    /// Changes nothing.
    pub const IDENTITY: Self = Self {
        levels: 0,
        black: 0.0,
        white: 1.0,
        saturation: 1.0,
        ghosting: 0.0,
        refresh: 0,
        frame: 0,
    };
}

/// `v` on `levels` steps evenly spaced in sRGB code values, nearest first.
pub fn gray_level(v: f32, levels: u32) -> f32 {
    if levels < 2 {
        return v;
    }
    let steps = (levels - 1) as f32;
    let e = linear_to_srgb(v.clamp(0.0, 1.0));
    srgb_to_linear((e * steps + 0.5).floor() / steps)
}

/// The `composite` pass at one pixel.
pub fn composite_at(src: &Rgba, p: &Eink, x: u32, y: u32) -> Px {
    let c = src.load(x as i32, y as i32);
    let gray = luminance(rgb(c));
    let mut out = c;
    for i in 0..3 {
        let v = gray_level(lerp(gray, c[i], p.saturation), p.levels);
        out[i] = p.black + (p.white - p.black) * v;
    }
    out
}

/// Whether frame `frame` is a full refresh, which shows the new page without ghosts.
pub fn is_refresh(p: &Eink) -> bool {
    p.refresh > 0 && p.frame.is_multiple_of(p.refresh)
}

/// The panel for one frame. `history` holds the previous output for ghosting.
pub fn eink(image: &Image, p: &Eink, history: &mut History, cancel: &CancelToken) -> Result<Image, Cancelled> {
    let src = Rgba::from_image(image);
    let page = pass(src.width(), src.height(), cancel, |x, y| composite_at(&src, p, x, y))?;
    let shown = match history.last() {
        Some(prev)
            if p.ghosting > 0.0 && !is_refresh(p) && (prev.width(), prev.height()) == (page.width(), page.height()) =>
        {
            pass(page.width(), page.height(), cancel, |x, y| {
                let (c, q) = (page.load(x as i32, y as i32), prev.load(x as i32, y as i32));
                let mut out = lerp4(c, q, p.ghosting);
                out[3] = c[3];
                out
            })?
        }
        _ => page,
    };
    Ok(history.show(shown, image.layout().has_alpha()))
}

#[cfg(test)]
mod tests {
    use dither_base::{Layout, Plane, Transfer};

    use super::*;

    fn chart() -> Image {
        let planes = (0..3)
            .map(|c| Plane::from_fn(7, 3, |x, y| ((x * 4 + y + c * 5) % 9) as f32 / 8.0))
            .collect();
        Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()
    }

    fn flat(v: f32) -> Image {
        Image::new(Layout::Gray, Transfer::Linear, vec![Plane::new(2, 2, v)]).unwrap()
    }

    #[test]
    fn identity_changes_nothing() {
        let out = eink(&chart(), &Eink::IDENTITY, &mut History::new(), &CancelToken::never()).unwrap();
        assert_eq!(out, chart());
    }

    #[test]
    fn levels_and_contrast() {
        let p = Eink {
            levels: 4,
            black: 0.05,
            white: 0.7,
            saturation: 0.0,
            ..Eink::IDENTITY
        };
        let out = eink(&chart(), &p, &mut History::new(), &CancelToken::never()).unwrap();
        let allowed: Vec<f32> = (0..4).map(|i| 0.05 + 0.65 * srgb_to_linear(i as f32 / 3.0)).collect();
        for plane in out.planes() {
            for &v in plane.as_slice() {
                assert!(allowed.iter().any(|a| (a - v).abs() < 1e-6), "{v}");
            }
        }
        // Gray: all channels agree.
        assert_eq!(out.planes()[0], out.planes()[2]);
    }

    #[test]
    fn ghosts_fade_and_refresh_clears() {
        let cancel = CancelToken::never();
        let mut history = History::new();
        let mut p = Eink {
            ghosting: 0.5,
            refresh: 4,
            ..Eink::IDENTITY
        };
        eink(&flat(1.0), &p, &mut history, &cancel).unwrap();
        for frame in 1..4 {
            p.frame = frame;
            let out = eink(&flat(0.0), &p, &mut history, &cancel).unwrap();
            assert_eq!(out.planes()[0].get(0, 0), 0.5f32.powi(frame as i32));
        }
        p.frame = 4;
        let out = eink(&flat(0.0), &p, &mut history, &cancel).unwrap();
        assert_eq!(out.planes()[0].get(1, 1), 0.0);
    }
}
