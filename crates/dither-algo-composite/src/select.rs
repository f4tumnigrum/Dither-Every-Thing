//! Binary-safe compositing (§9.6): two quantized results never mix to a color neither has; each
//! pixel takes one result or the other.

use dither_base::Plane;
use dither_color::{Indexed, MAX_COLORS, Palette, Rgb8};

use crate::{Error, same_size};

/// One palette holding the colors of both, and where each old index lands in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    pub palette: Palette,
    pub from_a: Vec<u8>,
    pub from_b: Vec<u8>,
}

/// The colors of `a` in order, then those of `b` that `a` lacks. Only entries marked in `used_a`
/// and `used_b` are kept when given, which lets two large palettes fit in 256 when the results
/// use fewer; unkept entries map to index 0.
pub fn merge_palettes(
    a: &Palette,
    b: &Palette,
    used_a: Option<&[bool]>,
    used_b: Option<&[bool]>,
) -> Result<Merged, Error> {
    let mut colors: Vec<Rgb8> = Vec::new();
    let mut place = |palette: &Palette, used: Option<&[bool]>| -> Vec<u8> {
        palette
            .colors()
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if used.is_some_and(|u| !u.get(i).copied().unwrap_or(false)) {
                    return 0;
                }
                let at = colors.iter().position(|k| k == c).unwrap_or_else(|| {
                    colors.push(*c);
                    colors.len() - 1
                });
                // Indices past 255 are caught below, before the palette is built.
                at.min(255) as u8
            })
            .collect()
    };
    let from_a = place(a, used_a);
    let from_b = place(b, used_b);
    if colors.len() > MAX_COLORS {
        return Err(Error::TooManyColors(colors.len()));
    }
    if colors.is_empty() {
        // Only when nothing is kept, as for empty images: any one color will do.
        colors.push(Rgb8::BLACK);
    }
    let palette = Palette::new(colors).map_err(|_| Error::TooManyColors(MAX_COLORS + 1))?;
    Ok(Merged {
        palette,
        from_a,
        from_b,
    })
}

fn used(image: &Indexed) -> Vec<bool> {
    let mut used = vec![false; image.palette().len()];
    for &i in image.indices().as_slice() {
        used[usize::from(i)] = true;
    }
    used
}

/// `b` where `choose_b` is non-zero and `a` elsewhere, on a palette merged from both. Every output
/// pixel has exactly the color it had in the result it came from.
pub fn select(a: &Indexed, b: &Indexed, choose_b: &Plane<u8>) -> Result<Indexed, Error> {
    let size = (a.width(), a.height());
    same_size(size, (b.width(), b.height()))?;
    same_size(size, (choose_b.width(), choose_b.height()))?;
    let merged = match merge_palettes(a.palette(), b.palette(), None, None) {
        Ok(m) => m,
        Err(Error::TooManyColors(_)) => merge_palettes(a.palette(), b.palette(), Some(&used(a)), Some(&used(b)))?,
        Err(e) => return Err(e),
    };
    let data = a
        .indices()
        .as_slice()
        .iter()
        .zip(b.indices().as_slice())
        .zip(choose_b.as_slice())
        .map(|((&ia, &ib), &pick)| {
            if pick != 0 {
                merged.from_b[usize::from(ib)]
            } else {
                merged.from_a[usize::from(ia)]
            }
        })
        .collect();
    let indices = Plane::from_vec(size.0, size.1, data).expect("same size");
    Ok(Indexed::new(indices, merged.palette))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_colors_merge_once() {
        let a = Palette::named("#000,#fff").unwrap();
        let b = Palette::named("#ff0000,#000").unwrap();
        let m = merge_palettes(&a, &b, None, None).unwrap();
        assert_eq!(m.palette, Palette::named("#000,#fff,#f00").unwrap());
        assert_eq!(m.from_a, [0, 1]);
        assert_eq!(m.from_b, [2, 0]);
    }

    #[test]
    fn large_palettes_keep_only_used_colors() {
        let a = Palette::gray(256);
        let b = Palette::new((0..200).map(|i| Rgb8::new(i as u8, 0, 255)).collect()).unwrap();
        let a_img = Indexed::new(Plane::from_fn(4, 4, |x, _| x as u8), a);
        let b_img = Indexed::new(Plane::from_fn(4, 4, |_, y| y as u8 + 10), b);
        let choose = Plane::from_fn(4, 4, |x, y| u8::from((x + y) % 2 == 0));
        let out = select(&a_img, &b_img, &choose).unwrap();
        assert!(out.palette().len() <= 8);
        for y in 0..4 {
            for x in 0..4 {
                let color = out.palette().colors()[usize::from(out.indices().get(x, y))];
                let source = if (x + y) % 2 == 0 { &b_img } else { &a_img };
                assert_eq!(
                    color,
                    source.palette().colors()[usize::from(source.indices().get(x, y))]
                );
            }
        }
    }
}
