//! Single-line drawings: an approximate travelling-salesman tour through a point set, which a
//! plotter draws without lifting the pen.
//!
//! A nearest-neighbour tour (found with a bucket grid) is improved by 2-opt and Or-opt moves
//! (Or 1976) over k-nearest-neighbour candidate lists with don't-look bits (Bentley 1992, "Fast
//! algorithms for geometric traveling salesman problems"). Every move is applied as a sequence of
//! 2-opt exchanges on an array tour, reversing the shorter side. An open tour is a cycle through
//! one extra "depot" city that is zero distance from every other, so the same moves also choose
//! the best two ends.

use std::collections::VecDeque;

use dither_base::clock::Clock;
use dither_base::{CancelToken, Path, PathSet, PointSet};

use crate::Error;
use crate::geom::{P2, dist64};
use crate::grid::Grid;

#[derive(Debug, Clone, PartialEq)]
pub struct TspOptions {
    /// Candidate neighbours per city.
    pub neighbours: usize,
    /// Improve with 2-opt.
    pub two_opt: bool,
    /// Improve with Or-opt: move runs of up to three cities elsewhere.
    pub or_opt: bool,
    /// The most improving moves, or 0 for no limit.
    pub max_moves: usize,
    /// The most milliseconds of improvement by the clock passed in, or 0 for no limit.
    pub time_ms: f64,
    /// Return to the start.
    pub closed: bool,
    /// Report the tour after every this many improving moves, or 0 for never.
    pub report_every: usize,
}

impl Default for TspOptions {
    fn default() -> Self {
        Self {
            neighbours: 8,
            two_opt: true,
            or_opt: true,
            max_moves: 0,
            time_ms: 0.0,
            closed: false,
            report_every: 0,
        }
    }
}

/// A finished tour.
#[derive(Debug, Clone, PartialEq)]
pub struct Tour {
    /// Point indices in drawing order.
    pub order: Vec<u32>,
    /// The drawn length, closing the loop when closed.
    pub length: f64,
    /// The nearest-neighbour tour's length, before improvement.
    pub initial_length: f64,
    /// Improving moves made.
    pub moves: usize,
}

/// A look at the tour while it improves.
#[derive(Debug)]
pub struct TourProgress<'a> {
    pub order: &'a [u32],
    pub moves: usize,
    pub length: f64,
}

/// The length of `order` through `points`.
pub fn tour_length(points: &[[f32; 2]], order: &[u32], closed: bool) -> f64 {
    let mut total: f64 = order
        .windows(2)
        .map(|w| dist64(points[w[0] as usize], points[w[1] as usize]))
        .sum();
    if closed && order.len() > 2 {
        total += dist64(points[order[0] as usize], points[order[order.len() - 1] as usize]);
    }
    total
}

/// The `k` nearest other points of each point, nearest first, flattened `k` per point (fewer
/// points than `k + 1` repeat the last).
pub fn neighbours(points: &[[f32; 2]], k: usize) -> Vec<u32> {
    let grid = Grid::new(points, 2.0);
    let mut out = Vec::with_capacity(points.len() * k);
    let mut found = Vec::new();
    for (i, &p) in points.iter().enumerate() {
        grid.k_nearest(p, k, Some(i as u32), &mut found);
        for j in 0..k {
            let pick = found.get(j).or(found.last()).map_or(i as u32, |e| e.1);
            out.push(pick);
        }
    }
    out
}

/// A tour that always goes to the nearest unvisited point, starting from the point nearest the
/// top-left corner.
pub fn nearest_neighbour_tour(points: &[[f32; 2]]) -> Vec<u32> {
    if points.is_empty() {
        return Vec::new();
    }
    let mut grid = Grid::new(points, 2.0);
    let start = (0..points.len() as u32)
        .min_by(|&a, &b| {
            let (pa, pb) = (points[a as usize], points[b as usize]);
            (pa[0] + pa[1]).total_cmp(&(pb[0] + pb[1])).then(a.cmp(&b))
        })
        .unwrap_or(0);
    let mut order = Vec::with_capacity(grid.len());
    let mut at = start;
    grid.remove(at);
    order.push(at);
    while let Some((next, _)) = grid.nearest(grid.pos(at), |_| true) {
        grid.remove(next);
        order.push(next);
        at = next;
    }
    order
}

/// An array tour over cities `0..n`, the last possibly the depot.
struct Search<'a> {
    points: &'a [P2],
    /// The depot city, zero distance from everyone, for open tours.
    depot: Option<u32>,
    order: Vec<u32>,
    pos: Vec<u32>,
    neigh: Vec<u32>,
    k: usize,
    queue: VecDeque<u32>,
    queued: Vec<bool>,
}

impl<'a> Search<'a> {
    fn new(points: &'a [P2], order: &[u32], closed: bool, k: usize) -> Self {
        let real = points.len();
        let mut order = order.to_vec();
        let depot = (!closed).then_some(real as u32);
        if let Some(d) = depot {
            order.push(d);
        }
        let n = order.len();
        let mut pos = vec![0; n];
        for (i, &c) in order.iter().enumerate() {
            pos[c as usize] = i as u32;
        }
        let k = k.clamp(1, real.saturating_sub(1).max(1));
        let neigh = neighbours(points, k);
        Self {
            points,
            depot,
            order,
            pos,
            neigh,
            k,
            queue: (0..real as u32).collect(),
            queued: vec![true; n],
        }
    }

    fn n(&self) -> usize {
        self.order.len()
    }

    fn d(&self, a: u32, b: u32) -> f64 {
        if Some(a) == self.depot || Some(b) == self.depot {
            0.0
        } else {
            dist64(self.points[a as usize], self.points[b as usize])
        }
    }

    fn next(&self, c: u32) -> u32 {
        self.order[(self.pos[c as usize] as usize + 1) % self.n()]
    }

    fn prev(&self, c: u32) -> u32 {
        let n = self.n();
        self.order[(self.pos[c as usize] as usize + n - 1) % n]
    }

    /// Reverses the cities from position `i` forward to position `j`, or the rest of the cycle
    /// when that is shorter: the same cycle either way.
    fn reverse(&mut self, i: usize, j: usize) {
        let n = self.n();
        let mut len = (j + n - i) % n + 1;
        let (mut a, mut b) = (i, j);
        if 2 * len > n {
            a = (j + 1) % n;
            b = (i + n - 1) % n;
            len = n - len;
        }
        for _ in 0..len / 2 {
            let (ca, cb) = (self.order[a], self.order[b]);
            self.order[a] = cb;
            self.order[b] = ca;
            self.pos[cb as usize] = a as u32;
            self.pos[ca as usize] = b as u32;
            a = (a + 1) % n;
            b = (b + n - 1) % n;
        }
    }

    /// Removes edges `{u1, v1}` and `{u2, v2}` and reconnects the only way that keeps one cycle.
    fn exchange(&mut self, (u1, v1): (u32, u32), (u2, v2): (u32, u32)) {
        let x = if self.next(u1) == v1 { u1 } else { v1 };
        let y = if self.next(u2) == v2 { u2 } else { v2 };
        let (nx, _) = (self.next(x), self.next(y));
        // Adds (x, y) and (next x, next y) by reversing next x ..= y.
        self.reverse(self.pos[nx as usize] as usize, self.pos[y as usize] as usize);
    }

    fn wake(&mut self, cities: &[u32]) {
        for &c in cities {
            if Some(c) != self.depot && !self.queued[c as usize] {
                self.queued[c as usize] = true;
                self.queue.push_back(c);
            }
        }
    }

    fn candidates(&self, a: u32) -> &[u32] {
        &self.neigh[a as usize * self.k..(a as usize + 1) * self.k]
    }

    /// The best-improving 2-opt move from `a`, applied. Returns whether one was found.
    fn improve_two_opt(&mut self, a: u32) -> bool {
        const EPS: f64 = 1e-7;
        for succ in [true, false] {
            let b = if succ { self.next(a) } else { self.prev(a) };
            let dab = self.d(a, b);
            let mut best: Option<(f64, u32, u32)> = None;
            for &c in self.candidates(a) {
                let dac = self.d(a, c);
                if dac >= dab {
                    break;
                }
                let d = if succ { self.next(c) } else { self.prev(c) };
                if c == b || d == a {
                    continue;
                }
                let gain = dab + self.d(c, d) - dac - self.d(b, d);
                if gain > EPS * (1.0 + dab) && best.is_none_or(|(g, _, _)| gain > g) {
                    best = Some((gain, c, d));
                }
            }
            if let Some((_, c, d)) = best {
                self.exchange((a, b), (c, d));
                self.wake(&[a, b, c, d]);
                return true;
            }
        }
        false
    }

    /// An improving Or-opt move of a run starting at `a`, applied.
    fn improve_or_opt(&mut self, a: u32) -> bool {
        const EPS: f64 = 1e-7;
        if self.n() < 8 {
            return false;
        }
        for len in 1..=3usize {
            // The run s1..=s2 forward from a.
            let s1 = a;
            let mut s2 = a;
            let mut ok = Some(s1) != self.depot;
            for _ in 1..len {
                s2 = self.next(s2);
                ok &= Some(s2) != self.depot;
            }
            if !ok {
                continue;
            }
            let (p1, n1) = (self.prev(s1), self.next(s2));
            if p1 == n1 {
                continue;
            }
            let removed = self.d(p1, s1) + self.d(s2, n1) - self.d(p1, n1);
            if removed <= EPS {
                continue;
            }
            let in_run = |s: &Self, c: u32| {
                let n = s.n();
                let off = (s.pos[c as usize] as usize + n - s.pos[s1 as usize] as usize) % n;
                off < len
            };
            let mut best: Option<(f64, u32, u32, bool)> = None;
            for end in [s1, s2] {
                for &c in self.candidates(end) {
                    for d in [self.next(c), self.prev(c)] {
                        let (c, d) = if self.next(c) == d { (c, d) } else { (d, c) };
                        if in_run(self, c) || in_run(self, d) || c == n1 || d == p1 {
                            continue;
                        }
                        let keep = self.d(c, d);
                        let forward = self.d(c, s1) + self.d(s2, d);
                        let backward = self.d(c, s2) + self.d(s1, d);
                        let (added, reversed) = if backward < forward {
                            (backward, true)
                        } else {
                            (forward, false)
                        };
                        let gain = removed + keep - added;
                        if gain > EPS * (1.0 + keep) && best.is_none_or(|b| gain > b.0) {
                            best = Some((gain, c, d, reversed));
                        }
                    }
                }
            }
            if let Some((_, c, d, reversed)) = best {
                self.exchange((p1, s1), (c, d));
                self.exchange((p1, c), (n1, s2));
                if !reversed {
                    self.exchange((c, s2), (s1, d));
                }
                self.wake(&[p1, n1, s1, s2, c, d]);
                return true;
            }
        }
        false
    }

    /// The tour as point indices, starting after the depot for open tours.
    fn tour(&self) -> Vec<u32> {
        match self.depot {
            None => self.order.clone(),
            Some(d) => {
                let n = self.n();
                let at = self.pos[d as usize] as usize;
                (1..n).map(|i| self.order[(at + i) % n]).collect()
            }
        }
    }
}

/// Improves `order` with 2-opt alone until no move helps; it never gets longer.
pub fn two_opt(points: &[[f32; 2]], order: &mut Vec<u32>, closed: bool, neighbours: usize) {
    let options = TspOptions {
        neighbours,
        two_opt: true,
        or_opt: false,
        closed,
        ..TspOptions::default()
    };
    *order = improve(points, order, &options, None, &mut |_| true, &CancelToken::never())
        .map_or_else(|_| order.clone(), |(o, _)| o);
}

/// Improves `order` with Or-opt alone until no move helps; it never gets longer.
pub fn or_opt(points: &[[f32; 2]], order: &mut Vec<u32>, closed: bool, neighbours: usize) {
    let options = TspOptions {
        neighbours,
        two_opt: false,
        or_opt: true,
        closed,
        ..TspOptions::default()
    };
    *order = improve(points, order, &options, None, &mut |_| true, &CancelToken::never())
        .map_or_else(|_| order.clone(), |(o, _)| o);
}

fn improve(
    points: &[P2],
    order: &[u32],
    options: &TspOptions,
    clock: Option<&dyn Clock>,
    progress: &mut dyn FnMut(&TourProgress<'_>) -> bool,
    cancel: &CancelToken,
) -> Result<(Vec<u32>, usize), Error> {
    if points.len() < 4 || !(options.two_opt || options.or_opt) {
        return Ok((order.to_vec(), 0));
    }
    let mut s = Search::new(points, order, options.closed, options.neighbours);
    let start = clock.map(Clock::now_ms);
    let mut moves = 0usize;
    let mut steps = 0usize;
    while let Some(a) = s.queue.pop_front() {
        s.queued[a as usize] = false;
        steps += 1;
        if steps.is_multiple_of(256) {
            cancel.check()?;
            if let (Some(clock), Some(start)) = (clock, start)
                && options.time_ms > 0.0
                && clock.now_ms() - start > options.time_ms
            {
                break;
            }
        }
        let improved = (options.two_opt && s.improve_two_opt(a)) || (options.or_opt && s.improve_or_opt(a));
        if !improved {
            continue;
        }
        s.wake(&[a]);
        moves += 1;
        if options.report_every > 0 && moves.is_multiple_of(options.report_every) {
            let order = s.tour();
            let length = tour_length(points, &order, options.closed);
            if !progress(&TourProgress {
                order: &order,
                moves,
                length,
            }) {
                break;
            }
        }
        if options.max_moves > 0 && moves >= options.max_moves {
            break;
        }
    }
    Ok((s.tour(), moves))
}

/// A short tour through `points`: nearest neighbour, then 2-opt and Or-opt within the move and
/// time budgets. `clock` is only read when `options.time_ms` is set.
pub fn tsp(
    points: &[[f32; 2]],
    options: &TspOptions,
    clock: Option<&dyn Clock>,
    progress: &mut dyn FnMut(&TourProgress<'_>) -> bool,
    cancel: &CancelToken,
) -> Result<Tour, Error> {
    let initial = nearest_neighbour_tour(points);
    let initial_length = tour_length(points, &initial, options.closed);
    let (order, moves) = improve(points, &initial, options, clock, progress, cancel)?;
    Ok(Tour {
        length: tour_length(points, &order, options.closed),
        order,
        initial_length,
        moves,
    })
}

impl Tour {
    /// The tour as one path through `set`, on layer 0.
    pub fn to_paths(&self, set: &PointSet, closed: bool) -> PathSet {
        let points = self
            .order
            .iter()
            .map(|&i| {
                let p = &set.points[i as usize];
                [p.x, p.y]
            })
            .collect();
        PathSet {
            width: set.width,
            height: set.height,
            paths: vec![Path {
                points,
                closed,
                layer: 0,
                width: 0.0,
            }],
            layers: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::Stream;
    use proptest::prelude::*;

    fn cloud(n: usize, seed: u64) -> Vec<P2> {
        let mut s = Stream::new(seed);
        (0..n).map(|_| [s.unit() * 200.0, s.unit() * 200.0]).collect()
    }

    fn is_permutation(order: &[u32], n: usize) -> bool {
        let mut seen = vec![false; n];
        order.len() == n && order.iter().all(|&i| !std::mem::replace(&mut seen[i as usize], true))
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        #[test]
        fn two_opt_never_lengthens(seed in 0u64..10_000, n in 4usize..160, closed: bool) {
            let points = cloud(n, seed);
            let mut s = Stream::new(seed ^ 77);
            // A random start, which leaves plenty to improve.
            let mut order: Vec<u32> = (0..n as u32).collect();
            for i in (1..n).rev() {
                order.swap(i, s.below(i + 1));
            }
            let before = tour_length(&points, &order, closed);
            two_opt(&points, &mut order, closed, 6);
            prop_assert!(is_permutation(&order, n));
            prop_assert!(tour_length(&points, &order, closed) <= before + 1e-9);
            let before = tour_length(&points, &order, closed);
            or_opt(&points, &mut order, closed, 6);
            prop_assert!(is_permutation(&order, n));
            prop_assert!(tour_length(&points, &order, closed) <= before + 1e-9);
        }
    }

    #[test]
    fn improvement_beats_nearest_neighbour() {
        let points = cloud(2000, 5);
        let tour = tsp(
            &points,
            &TspOptions::default(),
            None,
            &mut |_| true,
            &CancelToken::never(),
        )
        .unwrap();
        assert!(is_permutation(&tour.order, points.len()));
        assert!(
            tour.length < tour.initial_length * 0.93,
            "{} vs {}",
            tour.length,
            tour.initial_length
        );
        // A random uniform tour of N points in area A is about 0.7124·√(N·A) at best.
        let bound = 0.7124 * (2000.0f64 * 200.0 * 200.0).sqrt();
        assert!(tour.length < bound * 1.15, "{} vs {bound}", tour.length);
    }

    #[test]
    fn grid_points_get_an_optimal_snake() {
        let points: Vec<P2> = (0..100).map(|i| [(i % 10) as f32, (i / 10) as f32]).collect();
        let tour = tsp(
            &points,
            &TspOptions::default(),
            None,
            &mut |_| true,
            &CancelToken::never(),
        )
        .unwrap();
        assert!((tour.length - 99.0).abs() < 1e-6, "{}", tour.length);
    }

    #[test]
    fn budgets_and_progress_stop_early() {
        let points = cloud(500, 9);
        let mut seen = Vec::new();
        let options = TspOptions {
            report_every: 10,
            max_moves: 35,
            ..TspOptions::default()
        };
        let tour = tsp(
            &points,
            &options,
            None,
            &mut |p| {
                seen.push(p.moves);
                true
            },
            &CancelToken::never(),
        )
        .unwrap();
        assert_eq!(tour.moves, 35);
        assert_eq!(seen, vec![10, 20, 30]);
        let stopped = tsp(
            &points,
            &TspOptions {
                report_every: 5,
                ..TspOptions::default()
            },
            None,
            &mut |_| false,
            &CancelToken::never(),
        )
        .unwrap();
        assert_eq!(stopped.moves, 5);
    }
}
