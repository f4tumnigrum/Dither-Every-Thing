//! Median cut (Paul Heckbert, "Color image quantization for frame buffer display", SIGGRAPH 1982).

use dither_color::Rgb8;

use super::mean;
use crate::Histogram;

fn channel(c: Rgb8, axis: usize) -> u8 {
    [c.r, c.g, c.b][axis]
}

/// The widest channel of a box and its range.
fn widest(entries: &[(Rgb8, u32)]) -> (usize, u8) {
    let mut best = (0, 0);
    for axis in 0..3 {
        let (low, high) = entries.iter().fold((u8::MAX, 0u8), |(lo, hi), &(c, _)| {
            let v = channel(c, axis);
            (lo.min(v), hi.max(v))
        });
        let range = high.saturating_sub(low);
        if range > best.1 {
            best = (axis, range);
        }
    }
    best
}

/// Up to `count` colors: the box with the widest range (then the most pixels) is split at the
/// weighted median of that channel until there are `count` boxes or none can split; each box gives
/// its weighted mean.
pub(super) fn median_cut(histogram: &Histogram, count: usize) -> Vec<Rgb8> {
    let mut entries: Vec<(Rgb8, u32)> = histogram.iter().collect();
    let mut boxes: Vec<std::ops::Range<usize>> = Vec::with_capacity(count);
    boxes.push(0..entries.len());
    while boxes.len() < count {
        let pick = boxes
            .iter()
            .enumerate()
            .filter(|(_, r)| r.len() > 1)
            .map(|(i, r)| {
                let (_, range) = widest(&entries[r.clone()]);
                let pixels: u64 = entries[r.clone()].iter().map(|e| u64::from(e.1)).sum();
                (i, range, pixels)
            })
            .max_by(|a, b| a.1.cmp(&b.1).then(a.2.cmp(&b.2)).then(b.0.cmp(&a.0)));
        let Some((i, _, total)) = pick else { break };
        let range = boxes[i].clone();
        let slice = &mut entries[range.clone()];
        let (axis, _) = widest(slice);
        slice.sort_unstable_by_key(|&(c, _)| (channel(c, axis), c));
        // The first index past half the pixels, kept inside the box so both halves have a color.
        let mut seen = 0u64;
        let mut split = slice.len() - 1;
        for (k, &(_, w)) in slice.iter().enumerate() {
            seen += u64::from(w);
            if seen * 2 >= total {
                split = k + 1;
                break;
            }
        }
        let split = split.clamp(1, slice.len() - 1);
        boxes[i] = range.start..range.start + split;
        boxes.insert(i + 1, range.start + split..range.end);
    }
    boxes
        .into_iter()
        .filter_map(|r| mean(entries[r].iter().map(|&(c, w)| (c, u64::from(w)))))
        .collect()
}
