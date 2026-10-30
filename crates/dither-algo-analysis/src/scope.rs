//! Waveform monitor and vectorscope pictures, as video tools draw them: from sRGB-encoded values,
//! with Rec. 709 luma and color difference.

use dither_base::{CancelToken, Image, Layout, Plane, Transfer};
use dither_color::transfer::{linear_to_srgb_fast, srgb_to_linear};

use crate::{BAND, Error, rgb_row};

/// Rec. 709 luma from encoded R′G′B′.
#[inline]
fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// How bright a cell with `count` hits looks, for a scope where `expected` hits is a typical cell.
#[inline]
fn level(count: u32, expected: f32, gain: f32) -> f32 {
    if count == 0 {
        0.0
    } else {
        1.0 - libm::expf(-gain * count as f32 / expected.max(1e-6))
    }
}

/// A waveform monitor `width × height`: across, the image's columns; up, the encoded level of
/// each pixel (black at the bottom, white at the top), brighter where more pixels share it.
///
/// `parade` draws red, green and blue side by side in their colors; otherwise luma in white.
/// `gain` brightens the trace: at 1, a column whose values spread evenly over the height shows at
/// about 63 %.
pub fn waveform(
    image: &Image,
    width: u32,
    height: u32,
    parade: bool,
    gain: f32,
    cancel: &CancelToken,
) -> Result<Image, Error> {
    let (w, h) = (width.max(1), height.max(1));
    let (iw, ih) = (image.width().max(1), image.height());
    let traces: &[[f32; 3]] = if parade {
        &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    } else {
        &[[1.0, 1.0, 1.0]]
    };
    let section = (w / traces.len() as u32).max(1);
    let mut counts = vec![0u32; w as usize * h as usize];
    for y in 0..ih {
        if (y as usize).is_multiple_of(BAND) {
            cancel.check()?;
        }
        let rows = rgb_row(image, y);
        for x in 0..image.width() {
            let rgb = [0, 1, 2].map(|c| linear_to_srgb_fast(rows[c][x as usize]).clamp(0.0, 1.0));
            let column = (u64::from(x) * u64::from(section) / u64::from(iw)) as u32;
            for (t, _) in traces.iter().enumerate() {
                let v = if parade { rgb[t] } else { luma(rgb) };
                let row = ((1.0 - v) * (h - 1) as f32).round() as u32;
                let ox = (t as u32 * section + column).min(w - 1);
                counts[(row * w + ox) as usize] += 1;
            }
        }
    }
    let expected = ih as f32 * iw as f32 / section as f32 / h as f32;
    let mut planes = [0, 1, 2].map(|_| Plane::new(w, h, 0.0f32));
    for (i, &count) in counts.iter().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let trace = traces[((x / section) as usize).min(traces.len() - 1)];
        let l = level(count, expected, gain);
        for (plane, t) in planes.iter_mut().zip(trace) {
            plane.set(x, y, srgb_to_linear(l * t));
        }
    }
    // Faint lines at 0 %, 50 % and 100 %.
    for v in [0.0f32, 0.5, 1.0] {
        let y = ((1.0 - v) * (h - 1) as f32).round() as u32;
        for x in 0..w {
            for plane in &mut planes {
                let old = plane.get(x, y);
                plane.set(x, y, old.max(0.02));
            }
        }
    }
    Ok(Image::new(Layout::Rgb, Transfer::Linear, planes.into()).expect("three planes"))
}

/// Where a color sits on a vectorscope: Rec. 709 `(Cb, Cr)` of its encoded values, each in
/// `-0.5..=0.5`.
pub fn chroma(rgb: [f32; 3]) -> [f32; 2] {
    let e = rgb.map(|v| linear_to_srgb_fast(v).clamp(0.0, 1.0));
    let y = luma(e);
    [(e[2] - y) / 1.8556, (e[0] - y) / 1.5748]
}

/// A vectorscope `size × size`: each pixel plotted by its color difference, neutral in the middle,
/// saturation outwards and hue around, the traces tinted by the hue they stand for. Small marks
/// show where red, yellow, green, cyan, blue and magenta at 75 % fall, as on a broadcast scope.
pub fn vectorscope(image: &Image, size: u32, gain: f32, cancel: &CancelToken) -> Result<Image, Error> {
    let s = size.max(8);
    let place = |[cb, cr]: [f32; 2]| {
        let x = ((0.5 + cb) * (s - 1) as f32).round().clamp(0.0, (s - 1) as f32) as u32;
        let y = ((0.5 - cr) * (s - 1) as f32).round().clamp(0.0, (s - 1) as f32) as u32;
        (x, y)
    };
    let mut counts = vec![0u32; s as usize * s as usize];
    for y in 0..image.height() {
        if (y as usize).is_multiple_of(BAND) {
            cancel.check()?;
        }
        let [r, g, b] = rgb_row(image, y);
        for x in 0..image.width() as usize {
            let (px, py) = place(chroma([r[x], g[x], b[x]]));
            counts[(py * s + px) as usize] += 1;
        }
    }
    // A typical cell holds the mean count of the cells hit.
    let pixels = image.width() as f32 * image.height() as f32;
    let hit = counts.iter().filter(|&&c| c > 0).count().max(1);
    let expected = pixels / hit as f32;
    let mut planes = [0, 1, 2].map(|_| Plane::new(s, s, 0.0f32));
    for (i, &count) in counts.iter().enumerate() {
        if count == 0 {
            continue;
        }
        let (x, y) = (i as u32 % s, i as u32 / s);
        let cb = x as f32 / (s - 1) as f32 - 0.5;
        let cr = 0.5 - y as f32 / (s - 1) as f32;
        // The color at mid luma with this color difference, brightened to full scale.
        let e_r = 0.5 + 1.5748 * cr;
        let e_b = 0.5 + 1.8556 * cb;
        let e_g = (0.5 - 0.2126 * e_r - 0.0722 * e_b) / 0.7152;
        let tint = [e_r, e_g, e_b].map(|v| v.clamp(0.0, 1.0));
        let top = tint.iter().copied().fold(0.0f32, f32::max).max(1e-3);
        // Even a single pixel shows, as a phosphor trace would.
        let l = level(count, expected, gain).max(0.4);
        for (plane, t) in planes.iter_mut().zip(tint) {
            plane.set(x, y, srgb_to_linear((0.35 + 0.65 * t / top) * l));
        }
    }
    let mark = 0.08f32;
    let dot = |planes: &mut [Plane<f32>; 3], x: u32, y: u32| {
        for plane in planes {
            if plane.get(x, y) < mark {
                plane.set(x, y, mark);
            }
        }
    };
    for c in [
        [0.75, 0.0, 0.0],
        [0.75, 0.75, 0.0],
        [0.0, 0.75, 0.0],
        [0.0, 0.75, 0.75],
        [0.0, 0.0, 0.75],
        [0.75, 0.0, 0.75],
    ] {
        let (x, y) = place(chroma(c.map(srgb_to_linear)));
        for (dx, dy) in [(-1i32, -1i32), (1, -1), (-1, 1), (1, 1)] {
            let (mx, my) = (x as i32 + dx, y as i32 + dy);
            if mx >= 0 && my >= 0 && (mx as u32) < s && (my as u32) < s {
                dot(&mut planes, mx as u32, my as u32);
            }
        }
    }
    let middle = (s - 1) / 2;
    for d in 0..s / 16 {
        for (x, y) in [
            (middle + d, middle),
            (middle - d, middle),
            (middle, middle + d),
            (middle, middle - d),
        ] {
            dot(&mut planes, x, y);
        }
    }
    Ok(Image::new(Layout::Rgb, Transfer::Linear, planes.into()).expect("three planes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(rgb: [f32; 3], w: u32, h: u32) -> Image {
        let planes = rgb.iter().map(|&v| Plane::new(w, h, v)).collect();
        Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()
    }

    #[test]
    fn a_flat_gray_is_one_line_on_the_waveform() {
        let never = CancelToken::never();
        let gray = solid([srgb_to_linear(0.5); 3], 40, 30);
        let scope = waveform(&gray, 40, 101, false, 1.0, &never).unwrap();
        let lit: Vec<u32> = (0..101).filter(|&y| scope.planes()[1].get(10, y) > 0.5).collect();
        assert_eq!(lit, [50]);
        let parade = waveform(&solid([1.0, 0.0, 0.0], 30, 10), 90, 11, true, 1.0, &never).unwrap();
        // Red at the top of the first section, green and blue at the bottom of theirs.
        assert!(parade.planes()[0].get(5, 0) > 0.5);
        assert!(parade.planes()[1].get(35, 10) > 0.5);
        assert!(parade.planes()[2].get(75, 10) > 0.5);
    }

    #[test]
    fn grays_sit_in_the_middle_and_hues_around() {
        let never = CancelToken::never();
        assert_eq!(chroma([0.3, 0.3, 0.3]).map(|v| (v * 1e4).round()), [0.0, 0.0]);
        let [cb, cr] = chroma([1.0, 0.0, 0.0]);
        assert!(cr > 0.49 && cb < 0.0);
        let [cb, _] = chroma([0.0, 0.0, 1.0]);
        assert!(cb > 0.49);
        let scope = vectorscope(&solid([1.0, 0.0, 0.0], 8, 8), 65, 1.0, &never).unwrap();
        let (x, y) = (
            ((0.5 + chroma([1.0, 0.0, 0.0])[0]) * 64.0).round() as u32,
            ((0.5 - chroma([1.0, 0.0, 0.0])[1]) * 64.0).round() as u32,
        );
        // Every pixel in one cell: the mean count, shown at 1 − 1/e of full scale, in red.
        let encoded = dither_color::transfer::linear_to_srgb(scope.planes()[0].get(x, y));
        assert!((encoded - (1.0 - (-1.0f32).exp())).abs() < 1e-3, "{encoded}");
        let rgb = [0, 1, 2].map(|c| scope.planes()[c].get(x, y));
        assert!(rgb[0] > 2.0 * rgb[1] && rgb[0] > 2.0 * rgb[2], "{rgb:?}");
    }
}
