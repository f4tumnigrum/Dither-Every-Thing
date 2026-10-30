//! The stateful part of display effects: what a screen keeps of the frames before. Phosphors
//! fade ([`persist`]); liquid crystals and e-ink lag behind ([`ghost`]). Each returns the frame to
//! show, which is also the state to pass in with the next frame.

use dither_base::{CancelToken, Cancelled, Image};

use crate::pixel::{Rgba, lerp4, pass};

/// Phosphor persistence: each channel shows the brighter of the new frame and the previous output
/// times `decay`, so a lit pixel that goes dark fades as `decay^n` over `n` frames. `decay` 0, or no
/// previous frame (or one of another size), shows the new frame unchanged.
pub fn persist(current: &Rgba, previous: Option<&Rgba>, decay: f32, cancel: &CancelToken) -> Result<Rgba, Cancelled> {
    match previous {
        Some(prev) if decay > 0.0 && same_size(current, prev) => {
            pass(current.width(), current.height(), cancel, |x, y| {
                let (c, p) = (current.load(x as i32, y as i32), prev.load(x as i32, y as i32));
                [
                    c[0].max(p[0] * decay),
                    c[1].max(p[1] * decay),
                    c[2].max(p[2] * decay),
                    c[3],
                ]
            })
        }
        _ => Ok(current.clone()),
    }
}

/// Response lag: the output moves only `1 − amount` of the way from the previous output to the new
/// frame each frame, so after a step it is `amount^n` of the old value away. `amount` 0, or no
/// previous frame of the same size, shows the new frame unchanged.
pub fn ghost(current: &Rgba, previous: Option<&Rgba>, amount: f32, cancel: &CancelToken) -> Result<Rgba, Cancelled> {
    match previous {
        Some(prev) if amount > 0.0 && same_size(current, prev) => {
            pass(current.width(), current.height(), cancel, |x, y| {
                let (c, p) = (current.load(x as i32, y as i32), prev.load(x as i32, y as i32));
                let mut out = lerp4(c, p, amount);
                out[3] = c[3];
                out
            })
        }
        _ => Ok(current.clone()),
    }
}

fn same_size(a: &Rgba, b: &Rgba) -> bool {
    (a.width(), a.height()) == (b.width(), b.height())
}

/// What a stateful effect keeps between frames: the last frame it showed.
#[derive(Debug, Clone, Default)]
pub struct History {
    last: Option<Rgba>,
}

impl History {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn last(&self) -> Option<&Rgba> {
        self.last.as_ref()
    }

    /// Keeps `shown` for the next frame and returns it as an image.
    pub fn show(&mut self, shown: Rgba, alpha: bool) -> Image {
        let image = shown.clone().into_image(alpha);
        self.last = Some(shown);
        image
    }

    pub fn clear(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use dither_base::{Layout, Plane, Transfer};

    use super::*;

    fn flat(v: f32) -> Rgba {
        Rgba::from_image(&Image::new(Layout::Gray, Transfer::Linear, vec![Plane::new(3, 2, v)]).unwrap())
    }

    #[test]
    fn persistence_decays_geometrically() {
        let cancel = CancelToken::never();
        let mut shown = persist(&flat(1.0), None, 0.5, &cancel).unwrap();
        for n in 1..=4 {
            shown = persist(&flat(0.0), Some(&shown), 0.5, &cancel).unwrap();
            assert_eq!(shown.load(1, 1)[0], 0.5f32.powi(n));
        }
        // A brighter new frame wins at once.
        let lit = persist(&flat(0.9), Some(&shown), 0.5, &cancel).unwrap();
        assert_eq!(lit.load(0, 0)[1], 0.9);
    }

    #[test]
    fn ghosting_lags_geometrically() {
        let cancel = CancelToken::never();
        let mut shown = flat(1.0);
        for n in 1..=3 {
            shown = ghost(&flat(0.0), Some(&shown), 0.25, &cancel).unwrap();
            assert!((shown.load(2, 1)[2] - 0.25f32.powi(n)).abs() < 1e-7);
        }
        assert_eq!(ghost(&flat(0.3), Some(&shown), 0.0, &cancel).unwrap(), flat(0.3));
    }
}
