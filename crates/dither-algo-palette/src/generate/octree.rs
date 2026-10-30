//! Octree quantization (Michael Gervautz and Werner Purgathofer, "A simple method for color
//! quantization: octree quantization", 1988).
//!
//! Every distinct color descends eight levels by the bits of its channels, so leaves are colors and
//! branches are boxes of halving size. Images with more than 65536 distinct colors stop at six
//! levels, which bounds the tree and still leaves at least 1024 leaves (a 6-bit box holds at most 64
//! colors), more than a palette needs. Leaves are then folded into their parents, deepest level
//! first and the least used branch first, until no more than the wanted number remain; the last
//! fold takes only as many children as it must, so the count comes out exact.

use dither_color::Rgb8;

use crate::Histogram;

const NONE: u32 = u32::MAX;

#[derive(Debug, Clone)]
struct Node {
    sum: [u64; 3],
    pixels: u64,
    children: [u32; 8],
    level: u8,
}

impl Node {
    fn new(level: u8) -> Self {
        Self {
            sum: [0; 3],
            pixels: 0,
            children: [NONE; 8],
            level,
        }
    }

    fn is_leaf(&self) -> bool {
        self.children.iter().all(|&c| c == NONE)
    }

    fn color(&self) -> Option<Rgb8> {
        let w = self.pixels;
        (w > 0).then(|| {
            let channel = |s: u64| ((s + w / 2) / w) as u8;
            Rgb8::new(channel(self.sum[0]), channel(self.sum[1]), channel(self.sum[2]))
        })
    }
}

fn branch(c: Rgb8, level: u8) -> usize {
    let shift = 7 - level;
    usize::from((c.r >> shift) & 1) << 2 | usize::from((c.g >> shift) & 1) << 1 | usize::from((c.b >> shift) & 1)
}

/// `count` colors, or as many as there are distinct colors if fewer.
pub(super) fn octree(histogram: &Histogram, count: usize) -> Vec<Rgb8> {
    let depth: u8 = if histogram.len() <= 1 << 16 { 8 } else { 6 };
    let mut nodes = vec![Node::new(0)];
    let mut leaves = 0;
    for (c, n) in histogram.iter() {
        let mut at = 0usize;
        for level in 0..depth {
            let node = &mut nodes[at];
            node.pixels += u64::from(n);
            node.sum[0] += u64::from(c.r) * u64::from(n);
            node.sum[1] += u64::from(c.g) * u64::from(n);
            node.sum[2] += u64::from(c.b) * u64::from(n);
            let slot = branch(c, level);
            let child = node.children[slot];
            at = if child == NONE {
                let index = nodes.len();
                nodes[at].children[slot] = index as u32;
                nodes.push(Node::new(level + 1));
                leaves += usize::from(level + 1 == depth);
                index
            } else {
                child as usize
            };
        }
        let leaf = &mut nodes[at];
        leaf.pixels += u64::from(n);
        leaf.sum[0] += u64::from(c.r) * u64::from(n);
        leaf.sum[1] += u64::from(c.g) * u64::from(n);
        leaf.sum[2] += u64::from(c.b) * u64::from(n);
    }
    // Every node at the deepest level that still has branches has only leaves below it.
    'levels: for level in (0..depth).rev() {
        if leaves <= count {
            break;
        }
        let mut branches: Vec<usize> = (0..nodes.len())
            .filter(|&i| nodes[i].level == level && !nodes[i].is_leaf())
            .collect();
        branches.sort_by_key(|&i| (nodes[i].pixels, i));
        for i in branches {
            let children: Vec<u32> = nodes[i].children.iter().copied().filter(|&c| c != NONE).collect();
            let folds = children.len() - 1;
            if leaves - folds >= count {
                nodes[i].children = [NONE; 8];
                leaves -= folds;
            } else {
                // Fold just enough of the least used children into one of them.
                let excess = leaves - count;
                let mut by_use = children;
                by_use.sort_by_key(|&c| (nodes[c as usize].pixels, c));
                let (keep, merged) = (by_use[0] as usize, &by_use[1..=excess]);
                for &m in merged {
                    let (sum, pixels) = (nodes[m as usize].sum, nodes[m as usize].pixels);
                    nodes[keep].pixels += pixels;
                    (0..3).for_each(|k| nodes[keep].sum[k] += sum[k]);
                    for slot in &mut nodes[i].children {
                        if *slot == m {
                            *slot = NONE;
                        }
                    }
                }
                break 'levels;
            }
            if leaves <= count {
                break 'levels;
            }
        }
    }
    // The leaves, depth first.
    let mut colors = Vec::with_capacity(count);
    let mut stack = vec![0usize];
    while let Some(i) = stack.pop() {
        if nodes[i].is_leaf() {
            colors.extend(nodes[i].color());
        } else {
            stack.extend(
                nodes[i]
                    .children
                    .iter()
                    .rev()
                    .filter(|&&c| c != NONE)
                    .map(|&c| c as usize),
            );
        }
    }
    colors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_exactly_the_count() {
        let px: Vec<Rgb8> = (0..500u32)
            .map(|i| Rgb8::from_u32(i.wrapping_mul(2_654_435_761) >> 8))
            .collect();
        let histogram = Histogram::new(&px);
        for count in [1, 2, 3, 7, 16, 100, 256] {
            assert_eq!(octree(&histogram, count).len(), count, "{count}");
        }
    }
}
