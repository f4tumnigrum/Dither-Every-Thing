use std::borrow::Cow;

/// One weight of an error-diffusion kernel: the share of the error that pixel `(x + dx, y + dy)`
/// receives, in units of the kernel's divisor. `dx` is mirrored on right-to-left rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tap {
    pub dx: i8,
    pub dy: u8,
    pub weight: u16,
}

const fn tap(dx: i8, dy: u8, weight: u16) -> Tap {
    Tap { dx, dy, weight }
}

/// An error-diffusion kernel. Kernels are data, so users can define their own.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Kernel {
    name: Cow<'static, str>,
    taps: Cow<'static, [Tap]>,
    divisor: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KernelError {
    #[error("a kernel needs at least one weight and a divisor above 0")]
    Empty,
    #[error("weight at ({dx}, {dy}) does not point at a pixel still to come")]
    Backward { dx: i8, dy: u8 },
    #[error("weight at ({dx}, {dy}) is further than {MAX_REACH} pixels away")]
    TooFar { dx: i8, dy: u8 },
    #[error("kernel text: {0}")]
    Parse(String),
}

/// How far a kernel may reach, sideways or down.
pub const MAX_REACH: u8 = 8;

impl Kernel {
    pub fn new(name: impl Into<String>, taps: Vec<Tap>, divisor: u16) -> Result<Self, KernelError> {
        if taps.is_empty() || divisor == 0 || taps.iter().all(|t| t.weight == 0) {
            return Err(KernelError::Empty);
        }
        for &Tap { dx, dy, .. } in &taps {
            if dy == 0 && dx <= 0 {
                return Err(KernelError::Backward { dx, dy });
            }
            if dy > MAX_REACH || dx.unsigned_abs() > MAX_REACH {
                return Err(KernelError::TooFar { dx, dy });
            }
        }
        Ok(Self {
            name: Cow::Owned(name.into()),
            taps: Cow::Owned(taps),
            divisor,
        })
    }

    const fn builtin(name: &'static str, taps: &'static [Tap], divisor: u16) -> Self {
        Self {
            name: Cow::Borrowed(name),
            taps: Cow::Borrowed(taps),
            divisor,
        }
    }

    /// Reads a kernel written as a grid of weights, the way papers print them:
    ///
    /// ```text
    /// - * 7
    /// 3 5 1
    /// /16
    /// ```
    ///
    /// - Rows are lines (or separated by `;`); cells are separated by spaces or commas. Every row
    ///   has the same number of cells, so columns line up without counting spaces.
    /// - `*` (or `X`) marks the pixel being quantized; it must be in the first row. Cells before
    ///   it on that row must be empty: `-`, `.`, `_` or `0`.
    /// - Weights are whole numbers from 0 to 65535; empty cells weigh 0.
    /// - `/N` anywhere sets the divisor. Without it the divisor is the sum of the weights, so the
    ///   kernel passes on all of the error.
    pub fn parse(name: impl Into<String>, text: &str) -> Result<Self, KernelError> {
        let fail = |message: String| Err(KernelError::Parse(message));
        let mut divisor = None;
        let mut rows: Vec<Vec<&str>> = Vec::new();
        for line in text.split(['\n', ';']) {
            let mut cells = Vec::new();
            for token in line.split([' ', '\t', ',', '\r']).filter(|t| !t.is_empty()) {
                if let Some(d) = token.strip_prefix('/') {
                    let Ok(d) = d.parse::<u16>() else {
                        return fail(format!("divisor {d:?} is not a whole number from 1 to 65535"));
                    };
                    if divisor.replace(d).is_some() {
                        return fail("more than one divisor".into());
                    }
                } else {
                    cells.push(token);
                }
            }
            if !cells.is_empty() || !rows.is_empty() {
                rows.push(cells);
            }
        }
        while rows.last().is_some_and(Vec::is_empty) {
            rows.pop();
        }
        let is_star = |t: &str| matches!(t, "*" | "X" | "x");
        let Some(first) = rows.first() else {
            return fail("no weights".into());
        };
        let Some(star) = first.iter().position(|t| is_star(t)) else {
            return fail("the first row must mark the current pixel with *".into());
        };
        if rows.iter().any(|row| row.len() != first.len()) {
            return fail("rows must have the same number of cells; mark empty ones with -".into());
        }
        let mut taps = Vec::new();
        for (dy, row) in rows.iter().enumerate() {
            for (column, &token) in row.iter().enumerate() {
                if is_star(token) {
                    if (dy, column) != (0, star) {
                        return fail("more than one *".into());
                    }
                    continue;
                }
                let weight = match token {
                    "-" | "." | "_" => 0,
                    t => match t.parse::<u16>() {
                        Ok(w) => w,
                        Err(_) => return fail(format!("{t:?} is not a weight")),
                    },
                };
                let dx = column as isize - star as isize;
                let (Ok(dx), Ok(dy)) = (i8::try_from(dx), u8::try_from(dy)) else {
                    return Err(KernelError::TooFar {
                        dx: i8::MAX,
                        dy: u8::MAX,
                    });
                };
                if weight > 0 {
                    taps.push(tap(dx, dy, weight));
                }
            }
        }
        let total: u32 = taps.iter().map(|t| u32::from(t.weight)).sum();
        let divisor = match divisor {
            Some(d) => d,
            None => u16::try_from(total).map_err(|_| KernelError::Parse("the weights add up past 65535".into()))?,
        };
        Self::new(name, taps, divisor)
    }

    /// The kernel as text that [`Kernel::parse`] reads back.
    pub fn to_text(&self) -> String {
        let reach = self.reach_x() as i32;
        let mut out = String::new();
        for dy in 0..=self.reach_y() as u8 {
            let cells: Vec<String> = (-reach..=reach)
                .map(|dx| {
                    if dy == 0 && dx == 0 {
                        return "*".into();
                    }
                    let w: u32 = self
                        .taps
                        .iter()
                        .filter(|t| i32::from(t.dx) == dx && t.dy == dy)
                        .map(|t| u32::from(t.weight))
                        .sum();
                    if w == 0 { "-".into() } else { w.to_string() }
                })
                .collect();
            out.push_str(&cells.join(" "));
            out.push('\n');
        }
        out.push_str(&format!("/{}", self.divisor));
        out
    }

    pub fn by_name(name: &str) -> Option<&'static Kernel> {
        KERNELS.iter().find(|k| k.name == name)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn taps(&self) -> &[Tap] {
        &self.taps
    }

    pub fn divisor(&self) -> u16 {
        self.divisor
    }

    /// The farthest sideways reach.
    pub fn reach_x(&self) -> usize {
        self.taps
            .iter()
            .map(|t| usize::from(t.dx.unsigned_abs()))
            .max()
            .unwrap_or(0)
    }

    /// The farthest downward reach.
    pub fn reach_y(&self) -> usize {
        self.taps.iter().map(|t| usize::from(t.dy)).max().unwrap_or(0)
    }

    /// The share of the error the kernel passes on. Below 1 for kernels such as Atkinson's.
    pub fn kept(&self) -> f32 {
        self.taps.iter().map(|t| f32::from(t.weight)).sum::<f32>() / f32::from(self.divisor)
    }
}

/// The built-in kernels.
pub const KERNELS: &[Kernel] = &[
    // Floyd & Steinberg, 1976.
    Kernel::builtin(
        "floyd-steinberg",
        &[tap(1, 0, 7), tap(-1, 1, 3), tap(0, 1, 5), tap(1, 1, 1)],
        16,
    ),
    // A cheaper variant often mistaken for the original.
    Kernel::builtin("false-floyd-steinberg", &[tap(1, 0, 3), tap(0, 1, 3), tap(1, 1, 2)], 8),
    // Jarvis, Judice & Ninke, 1976.
    Kernel::builtin(
        "jarvis-judice-ninke",
        &[
            tap(1, 0, 7),
            tap(2, 0, 5),
            tap(-2, 1, 3),
            tap(-1, 1, 5),
            tap(0, 1, 7),
            tap(1, 1, 5),
            tap(2, 1, 3),
            tap(-2, 2, 1),
            tap(-1, 2, 3),
            tap(0, 2, 5),
            tap(1, 2, 3),
            tap(2, 2, 1),
        ],
        48,
    ),
    // Stucki, 1981.
    Kernel::builtin(
        "stucki",
        &[
            tap(1, 0, 8),
            tap(2, 0, 4),
            tap(-2, 1, 2),
            tap(-1, 1, 4),
            tap(0, 1, 8),
            tap(1, 1, 4),
            tap(2, 1, 2),
            tap(-2, 2, 1),
            tap(-1, 2, 2),
            tap(0, 2, 4),
            tap(1, 2, 2),
            tap(2, 2, 1),
        ],
        42,
    ),
    // Burkes, 1988: Stucki without its third row.
    Kernel::builtin(
        "burkes",
        &[
            tap(1, 0, 8),
            tap(2, 0, 4),
            tap(-2, 1, 2),
            tap(-1, 1, 4),
            tap(0, 1, 8),
            tap(1, 1, 4),
            tap(2, 1, 2),
        ],
        32,
    ),
    // Frankie Sierra's three-row filter, 1989.
    Kernel::builtin(
        "sierra",
        &[
            tap(1, 0, 5),
            tap(2, 0, 3),
            tap(-2, 1, 2),
            tap(-1, 1, 4),
            tap(0, 1, 5),
            tap(1, 1, 4),
            tap(2, 1, 2),
            tap(-1, 2, 2),
            tap(0, 2, 3),
            tap(1, 2, 2),
        ],
        32,
    ),
    // Sierra's two-row filter, 1990.
    Kernel::builtin(
        "sierra-2",
        &[
            tap(1, 0, 4),
            tap(2, 0, 3),
            tap(-2, 1, 1),
            tap(-1, 1, 2),
            tap(0, 1, 3),
            tap(1, 1, 2),
            tap(2, 1, 1),
        ],
        16,
    ),
    // Sierra Lite ("filter lite"), 1990.
    Kernel::builtin("sierra-lite", &[tap(1, 0, 2), tap(-1, 1, 1), tap(0, 1, 1)], 4),
    // Bill Atkinson's, for the original Macintosh: passes on only 6/8 of the error.
    Kernel::builtin(
        "atkinson",
        &[
            tap(1, 0, 1),
            tap(2, 0, 1),
            tap(-1, 1, 1),
            tap(0, 1, 1),
            tap(1, 1, 1),
            tap(0, 2, 1),
        ],
        8,
    ),
    // Zhigang Fan, 1992.
    Kernel::builtin("fan", &[tap(1, 0, 7), tap(-2, 1, 1), tap(-1, 1, 3), tap(0, 1, 5)], 16),
    // Stevenson & Arce, 1985, designed for a hexagonal grid.
    Kernel::builtin(
        "stevenson-arce",
        &[
            tap(2, 0, 32),
            tap(-3, 1, 12),
            tap(-1, 1, 26),
            tap(1, 1, 30),
            tap(3, 1, 16),
            tap(-2, 2, 12),
            tap(0, 2, 26),
            tap(2, 2, 12),
            tap(-3, 3, 5),
            tap(-1, 3, 12),
            tap(1, 3, 12),
            tap(3, 3, 5),
        ],
        200,
    ),
    // Shiau & Fan, 1996: four cells, fewer worms than Floyd–Steinberg in highlights and shadows.
    Kernel::builtin(
        "shiau-fan",
        &[tap(1, 0, 4), tap(-2, 1, 1), tap(-1, 1, 1), tap(0, 1, 2)],
        8,
    ),
    // Shiau & Fan's five-cell filter, 1996.
    Kernel::builtin(
        "shiau-fan-2",
        &[tap(1, 0, 8), tap(-3, 1, 1), tap(-2, 1, 1), tap(-1, 1, 2), tap(0, 1, 4)],
        16,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_pass_on_all_error_except_atkinson() {
        for kernel in KERNELS {
            let expected = if kernel.name() == "atkinson" { 0.75 } else { 1.0 };
            assert!((kernel.kept() - expected).abs() < 1e-6, "{}", kernel.name());
            assert!(Kernel::new(kernel.name(), kernel.taps().to_vec(), kernel.divisor()).is_ok());
        }
    }

    #[test]
    fn rejects_backward_and_distant_weights() {
        assert_eq!(
            Kernel::new("x", vec![tap(0, 0, 1)], 1),
            Err(KernelError::Backward { dx: 0, dy: 0 })
        );
        assert_eq!(
            Kernel::new("x", vec![tap(-1, 0, 1)], 1),
            Err(KernelError::Backward { dx: -1, dy: 0 })
        );
        assert_eq!(
            Kernel::new("x", vec![tap(9, 1, 1)], 1),
            Err(KernelError::TooFar { dx: 9, dy: 1 })
        );
        assert_eq!(Kernel::new("x", vec![], 1), Err(KernelError::Empty));
    }

    #[test]
    fn parses_kernels_as_papers_print_them() {
        let fs = Kernel::parse("fs", "- * 7\n3 5 1\n/16").unwrap();
        assert_eq!(fs.divisor(), 16);
        let mut taps = fs.taps().to_vec();
        taps.sort_by_key(|t| (t.dy, t.dx));
        let mut expected = KERNELS[0].taps().to_vec();
        expected.sort_by_key(|t| (t.dy, t.dx));
        assert_eq!(taps, expected);
        // Rows by semicolons, cells by commas, and a divisor from the sum.
        let atkinson = Kernel::parse("a", "- *, 1, 1; 1 1 1 -; - 1 - -").unwrap();
        assert_eq!(atkinson.divisor(), 6);
        assert_eq!(atkinson.reach_y(), 2);
        for kernel in KERNELS {
            let back = Kernel::parse(kernel.name(), &kernel.to_text()).unwrap();
            assert_eq!(back.divisor(), kernel.divisor());
            let sorted = |k: &Kernel| {
                let mut t = k.taps().to_vec();
                t.sort_by_key(|t| (t.dy, t.dx));
                t
            };
            assert_eq!(sorted(&back), sorted(kernel), "{}", kernel.name());
        }
    }

    #[test]
    fn rejects_bad_kernel_text() {
        for text in [
            "",
            "1 2 3",
            "* 1 *",
            "1 * 2",
            "* a",
            "* 1 /0 ",
            "* 1 /2 /3",
            "3 5 1\n* 7",
            "  * 7\n3 5 1",
        ] {
            assert!(Kernel::parse("x", text).is_err(), "{text:?}");
        }
    }
}
