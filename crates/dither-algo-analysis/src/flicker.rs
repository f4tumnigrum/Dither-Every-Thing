//! Flicker: dithered video whose pattern changes where the picture does not. Each frame's
//! dither is compared with the last one's on the regions the source kept still.

use dither_base::{Image, Plane};
use dither_color::luminance;
use dither_color::transfer::linear_to_srgb_fast;

use crate::{Error, rgb_row, same_size};

/// How much a frame flickered against the one before.
#[derive(Debug, Clone, PartialEq)]
pub struct Flicker {
    /// Changed pixels as a fraction of the pixels counted, `0..=1`.
    pub rate: f64,
    pub changed: u64,
    /// Pixels on still regions, which are the ones counted.
    pub counted: u64,
    /// 1 where a counted pixel changed, else 0.
    pub map: Plane<f32>,
}

/// Compares two frames of palette colors (`0xRRGGBB` or any per-pixel identity): a pixel
/// flickers when its color changed while `still` (if given) says the source there did not.
/// Colors rather than indices are compared, so reordering a palette does not count.
pub fn flicker(previous: &Plane<u32>, current: &Plane<u32>, still: Option<&Plane<u8>>) -> Result<Flicker, Error> {
    let size = (current.width(), current.height());
    same_size(size, (previous.width(), previous.height()))?;
    if let Some(still) = still {
        same_size(size, (still.width(), still.height()))?;
    }
    let (mut changed, mut counted) = (0u64, 0u64);
    let mut map = Plane::new(size.0, size.1, 0.0f32);
    for y in 0..size.1 {
        let (p, c) = (previous.row(y), current.row(y));
        let s = still.map(|s| s.row(y));
        let out = map.row_mut(y);
        for x in 0..size.0 as usize {
            if s.is_some_and(|s| s[x] == 0) {
                continue;
            }
            counted += 1;
            if p[x] != c[x] {
                changed += 1;
                out[x] = 1.0;
            }
        }
    }
    let rate = if counted == 0 {
        0.0
    } else {
        changed as f64 / counted as f64
    };
    Ok(Flicker {
        rate,
        changed,
        counted,
        map,
    })
}

/// Where the source stayed still between two frames, at `width × height` (the dither's working
/// size): 1 where every source pixel under the target pixel changed by at most `tolerance` in
/// sRGB-encoded luminance.
pub fn still_regions(
    previous: &Image,
    current: &Image,
    tolerance: f32,
    width: u32,
    height: u32,
) -> Result<Plane<u8>, Error> {
    let (sw, sh) = (current.width(), current.height());
    same_size((sw, sh), (previous.width(), previous.height()))?;
    let mut still = Plane::new(width, height, 1u8);
    if width == 0 || height == 0 || sw == 0 || sh == 0 {
        return Ok(still);
    }
    for y in 0..sh {
        let (a, b) = (rgb_row(previous, y), rgb_row(current, y));
        let ty = (u64::from(y) * u64::from(height) / u64::from(sh)) as u32;
        for x in 0..sw as usize {
            let la = linear_to_srgb_fast(luminance([a[0][x], a[1][x], a[2][x]]));
            let lb = linear_to_srgb_fast(luminance([b[0][x], b[1][x], b[2][x]]));
            if (la - lb).abs() > tolerance {
                let tx = (x as u64 * u64::from(width) / u64::from(sw)) as u32;
                still.set(tx, ty, 0);
            }
        }
    }
    Ok(still)
}

/// Folds one frame's flicker `map` into a running `heat` map: an exponential moving average
/// whose memory is about `frames` frames.
pub fn accumulate(heat: &mut Plane<f32>, map: &Plane<f32>, frames: f32) -> Result<(), Error> {
    same_size((heat.width(), heat.height()), (map.width(), map.height()))?;
    let k = 1.0 / frames.max(1.0);
    for (h, &m) in heat.as_mut_slice().iter_mut().zip(map.as_slice()) {
        *h += (m - *h) * k;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::{Layout, Transfer};

    #[test]
    fn identical_frames_do_not_flicker() {
        let frame = Plane::from_fn(16, 9, |x, y| (x * 31 + y) % 3);
        let f = flicker(&frame, &frame, None).unwrap();
        assert_eq!((f.rate, f.changed, f.counted), (0.0, 0, 144));
        assert!(f.map.as_slice().iter().all(|&v| v == 0.0));
    }

    #[test]
    fn only_still_regions_count() {
        let a = Plane::new(4, 2, 0u32);
        let b = Plane::from_fn(4, 2, |x, _| u32::from(x >= 2));
        let all = flicker(&a, &b, None).unwrap();
        assert_eq!(all.rate, 0.5);
        // The right half moved in the source, so its changes are not flicker.
        let still = Plane::from_fn(4, 2, |x, _| u8::from(x < 2));
        let f = flicker(&a, &b, Some(&still)).unwrap();
        assert_eq!((f.changed, f.counted, f.rate), (0, 4, 0.0));
        let mut heat = Plane::new(4, 2, 0.0);
        accumulate(&mut heat, &all.map, 2.0).unwrap();
        assert_eq!(heat.row(0), &[0.0, 0.0, 0.5, 0.5]);
    }

    #[test]
    fn still_regions_follow_the_source() {
        let image = |v: f32| {
            let plane = Plane::from_fn(8, 4, |x, _| if x == 5 { v } else { 0.2 });
            Image::new(Layout::Gray, Transfer::Linear, vec![plane]).unwrap()
        };
        let still = still_regions(&image(0.2), &image(0.9), 0.02, 4, 2).unwrap();
        assert_eq!(still.row(0), &[1, 1, 0, 1]);
        assert_eq!(still.row(1), &[1, 1, 0, 1]);
    }
}
