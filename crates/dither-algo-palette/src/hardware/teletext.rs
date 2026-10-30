//! Teletext (Level 1, as in ETSI EN 300 706): each character cell is a 2×3 mosaic of foreground and
//! background, both changed only by control characters that themselves take a cell.
//!
//! A row starts in text mode with a white foreground on black. A graphics color code (`0x11` to
//! `0x17`) switches to mosaics in that color from the next cell on; New Background (`0x1d`) makes
//! the background the foreground color from its own cell on; Black Background (`0x1c`) makes it
//! black. Control cells show as background (Hold Mosaics is not used). The solver finds, for each
//! row, the sequence of mosaics and control codes that costs least by dynamic programming over the
//! 128 states of foreground, background and mode.

use dither_base::{CancelToken, Plane};
use dither_color::Palette;

use super::cells::Grid;
use super::cost::PairTable;
use super::{Attributes, Constrained, Options, dither, palette_coords, per_cell};
use crate::Error;

const WHITE: usize = 7;
const NEW_BACKGROUND: u8 = 0x1d;
const BLACK_BACKGROUND: u8 = 0x1c;
/// Graphics color `c` (1 red to 7 white) is `0x10 + c`.
const GRAPHICS: u8 = 0x10;
const SPACE: u8 = 0x20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct State {
    foreground: usize,
    background: usize,
    graphics: bool,
}

impl State {
    const START: Self = Self {
        foreground: WHITE,
        background: 0,
        graphics: false,
    };

    fn index(self) -> usize {
        (self.foreground * 8 + self.background) * 2 + usize::from(self.graphics)
    }

    fn from_index(i: usize) -> Self {
        Self {
            foreground: i / 16,
            background: i / 2 % 8,
            graphics: i % 2 == 1,
        }
    }
}

/// What a cell holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    /// A mosaic in the current colors, or a space in text mode.
    Show,
    /// A control code, shown as one solid color.
    Control(u8),
}

/// The next state and the one color a control cell shows, or `None` for [`Action::Show`].
fn apply(state: State, action: Action) -> (State, Option<usize>) {
    match action {
        Action::Show => (state, None),
        Action::Control(NEW_BACKGROUND) => {
            let next = State {
                background: state.foreground,
                ..state
            };
            (next, Some(next.background))
        }
        Action::Control(BLACK_BACKGROUND) => {
            let next = State { background: 0, ..state };
            (next, Some(0))
        }
        Action::Control(code) => (
            State {
                foreground: usize::from(code - GRAPHICS),
                graphics: true,
                ..state
            },
            Some(state.background),
        ),
    }
}

const ACTIONS: [Action; 10] = [
    Action::Show,
    Action::Control(GRAPHICS + 1),
    Action::Control(GRAPHICS + 2),
    Action::Control(GRAPHICS + 3),
    Action::Control(GRAPHICS + 4),
    Action::Control(GRAPHICS + 5),
    Action::Control(GRAPHICS + 6),
    Action::Control(GRAPHICS + 7),
    Action::Control(NEW_BACKGROUND),
    Action::Control(BLACK_BACKGROUND),
];

/// The colors a cell may show under `state` and `action`.
fn shown(state: State, action: Action) -> Vec<u8> {
    match apply(state, action) {
        (_, Some(solid)) => vec![solid as u8],
        (s, None) if s.graphics && s.foreground != s.background => vec![s.foreground as u8, s.background as u8],
        (s, None) => vec![s.background as u8],
    }
}

/// What a cell costs showing each pair of colors (`8 · a + b`; a color with itself for one color).
fn pair_costs(table: &PairTable) -> [f64; 64] {
    let mut costs = [0.0; 64];
    for a in 0..8 {
        for b in a..8 {
            let members: &[usize] = if a == b { &[a] } else { &[a, b] };
            let c = table.cost(members);
            costs[a * 8 + b] = c;
            costs[b * 8 + a] = c;
        }
    }
    costs
}

/// The cost of a cell under `state` and `action`, from its [`pair_costs`].
fn action_cost(costs: &[f64; 64], state: State, action: Action) -> f64 {
    match apply(state, action) {
        (_, Some(solid)) => costs[solid * 9],
        (s, None) if s.graphics => costs[s.foreground * 8 + s.background],
        (s, None) => costs[s.background * 9],
    }
}

/// The least-cost actions for one row of cells, given each cell's [`pair_costs`].
fn row_actions(tables: &[[f64; 64]]) -> Vec<(State, Action)> {
    const STATES: usize = 128;
    let columns = tables.len();
    let mut cost = vec![f64::INFINITY; STATES];
    cost[State::START.index()] = 0.0;
    // For each column and state reached: the state before it and the action taken.
    let mut back = vec![[(usize::MAX, Action::Show); STATES]; columns];
    for (column, table) in tables.iter().enumerate() {
        let mut next = vec![f64::INFINITY; STATES];
        for (from, &so_far) in cost.iter().enumerate() {
            if so_far.is_infinite() {
                continue;
            }
            let state = State::from_index(from);
            for action in ACTIONS {
                let total = so_far + action_cost(table, state, action);
                let to = apply(state, action).0.index();
                if total < next[to] {
                    next[to] = total;
                    back[column][to] = (from, action);
                }
            }
        }
        cost = next;
    }
    let mut at = (0..STATES).fold(0, |best, s| if cost[s] < cost[best] { s } else { best });
    let mut actions = vec![(State::START, Action::Show); columns];
    for column in (0..columns).rev() {
        let (from, action) = back[column][at];
        actions[column] = (State::from_index(from), action);
        at = from;
    }
    actions
}

/// The mosaic character for the sextels of a cell set to the foreground. Bits run left to right,
/// top to bottom, with the last sextel on bit 6.
fn mosaic(bits: [bool; 6]) -> u8 {
    const WEIGHTS: [u8; 6] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x40];
    bits.iter()
        .zip(WEIGHTS)
        .fold(SPACE, |code, (&on, w)| if on { code | w } else { code })
}

/// Teletext: 2×3 cells, one sextel per pixel, a character row per three pixel rows.
pub(super) fn teletext(input: &[Plane<f32>; 3], options: &Options, cancel: &CancelToken) -> Result<Constrained, Error> {
    let palette = Palette::named("teletext").expect("built in");
    let coords = palette_coords(&palette, options.space);
    let grid = Grid::new(input[0].width(), input[0].height(), [2, 3]);
    let planes = input.each_ref();
    let columns = grid.columns as usize;
    let rows: Vec<Vec<(State, Action)>> = per_cell(grid.rows as usize, cancel, |row| {
        let tables: Vec<[f64; 64]> = (0..columns)
            .map(|c| pair_costs(&PairTable::new(&grid.pixels(planes, row * columns + c), &coords)))
            .collect();
        row_actions(&tables)
    })?;
    let plan: Vec<(State, Action)> = rows.into_iter().flatten().collect();
    let allowed: Vec<Vec<u8>> = plan.iter().map(|&(state, action)| shown(state, action)).collect();
    let indices = dither::dither(input, &coords, &grid, &allowed, options, cancel)?;
    let page = plan
        .iter()
        .enumerate()
        .map(|(i, &(state, action))| match action {
            Action::Control(code) => code,
            Action::Show if !state.graphics => SPACE,
            Action::Show => {
                let [x0, y0, x1, y1] = grid.bounds(i);
                let mut bits = [false; 6];
                for y in y0..y1 {
                    for x in x0..x1 {
                        let sextel = ((y - y0) * 2 + (x - x0)) as usize;
                        bits[sextel] =
                            usize::from(indices.get(x, y)) == state.foreground && state.foreground != state.background;
                    }
                }
                mosaic(bits)
            }
        })
        .collect();
    Ok(Constrained {
        indices,
        palette,
        columns: grid.columns,
        rows: grid.rows,
        cell: grid.cell,
        cell_colors: allowed,
        attributes: Attributes::Teletext { page },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mosaic_codes() {
        assert_eq!(mosaic([false; 6]), 0x20);
        assert_eq!(mosaic([true; 6]), 0x7f);
        assert_eq!(mosaic([false, false, false, false, false, true]), 0x60);
        assert_eq!(mosaic([true, false, false, false, false, false]), 0x21);
    }

    #[test]
    fn states_round_trip_and_controls_apply() {
        for i in 0..128 {
            assert_eq!(State::from_index(i).index(), i);
        }
        let red = apply(State::START, Action::Control(GRAPHICS + 1)).0;
        assert_eq!((red.foreground, red.background, red.graphics), (1, 0, true));
        let (on_red, solid) = apply(red, Action::Control(NEW_BACKGROUND));
        assert_eq!((on_red.background, solid), (1, Some(1)));
        // Set-after: the graphics code cell still shows the old background.
        assert_eq!(shown(on_red, Action::Control(GRAPHICS + 4)), [1]);
    }
}
