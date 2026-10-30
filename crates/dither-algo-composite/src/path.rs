//! Outlines from text: SVG path data (`M 10 10 C 20 0 40 0 50 10 Z`) and point lists
//! (`10,10 50,10 30,40`), so shapes travel in parameters as plain strings any editor can write.

/// A closed outline as a polygon, in order. The last point joins the first.
pub type Contour = Vec<[f32; 2]>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("at character {at}: {problem}")]
    Syntax { at: usize, problem: String },
}

fn syntax(at: usize, problem: impl Into<String>) -> PathError {
    PathError::Syntax {
        at,
        problem: problem.into(),
    }
}

struct Lexer<'a> {
    text: &'a [u8],
    at: usize,
}

impl Lexer<'_> {
    fn skip(&mut self) {
        while self
            .text
            .get(self.at)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b',')
        {
            self.at += 1;
        }
    }

    /// The next command letter, if the next token is one.
    fn command(&mut self) -> Option<u8> {
        self.skip();
        let b = *self.text.get(self.at)?;
        if b.is_ascii_alphabetic() && b != b'e' && b != b'E' {
            self.at += 1;
            Some(b)
        } else {
            None
        }
    }

    fn at_end(&mut self) -> bool {
        self.skip();
        self.at >= self.text.len()
    }

    fn number(&mut self) -> Result<f32, PathError> {
        self.skip();
        let start = self.at;
        let digits = |lexer: &mut Self| {
            let from = lexer.at;
            while lexer.text.get(lexer.at).is_some_and(u8::is_ascii_digit) {
                lexer.at += 1;
            }
            lexer.at > from
        };
        if matches!(self.text.get(self.at), Some(b'+' | b'-')) {
            self.at += 1;
        }
        let mut any = digits(self);
        if self.text.get(self.at) == Some(&b'.') {
            self.at += 1;
            any |= digits(self);
        }
        if !any {
            return Err(syntax(start, "expected a number"));
        }
        if matches!(self.text.get(self.at), Some(b'e' | b'E')) {
            let mark = self.at;
            self.at += 1;
            if matches!(self.text.get(self.at), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if !digits(self) {
                self.at = mark;
            }
        }
        let token = std::str::from_utf8(&self.text[start..self.at]).expect("ASCII");
        token
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| syntax(start, format!("{token:?} is not a number")))
    }

    fn pair(&mut self) -> Result<[f32; 2], PathError> {
        Ok([self.number()?, self.number()?])
    }
}

/// A list of points, `x,y x,y …` (any mix of spaces and commas), as in SVG's `points`.
pub fn parse_points(text: &str) -> Result<Vec<[f32; 2]>, PathError> {
    let mut lexer = Lexer {
        text: text.as_bytes(),
        at: 0,
    };
    let mut points = Vec::new();
    while !lexer.at_end() {
        points.push(lexer.pair()?);
    }
    Ok(points)
}

/// Straight segments that follow the cubic `p` within `tolerance` pixels, without its first point.
pub(crate) fn flatten_cubic(p: [[f32; 2]; 4], tolerance: f32, out: &mut Vec<[f32; 2]>) {
    let second = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| {
        let (x, y) = (a[0] - 2.0 * b[0] + c[0], a[1] - 2.0 * b[1] + c[1]);
        (x * x + y * y).sqrt()
    };
    // The chord of a parameter step h strays at most h²/8 · max|B''|, and |B''| ≤ 6 · the larger
    // second difference of the control points.
    let d = second(p[0], p[1], p[2]).max(second(p[1], p[2], p[3]));
    let n = (0.75 * d / tolerance.max(1e-3)).sqrt().ceil().clamp(1.0, 1024.0) as u32;
    for i in 1..=n {
        let t = i as f32 / n as f32;
        let u = 1.0 - t;
        let (a, b, c, e) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        out.push([
            a * p[0][0] + b * p[1][0] + c * p[2][0] + e * p[3][0],
            a * p[0][1] + b * p[1][1] + c * p[2][1] + e * p[3][1],
        ]);
    }
}

/// Parses SVG path data and flattens its curves into polygons within `tolerance` pixels.
///
/// Understands `M L H V C S Q T Z` in absolute (upper case) and relative (lower case) forms.
/// Every subpath is treated as closed, as a fill is; subpaths with fewer than three points are
/// dropped. Elliptical arcs (`A`) are not supported: write them as cubics.
pub fn parse_path(data: &str, tolerance: f32) -> Result<Vec<Contour>, PathError> {
    let mut lexer = Lexer {
        text: data.as_bytes(),
        at: 0,
    };
    let mut contours = Vec::new();
    let mut current: Contour = Vec::new();
    let mut finish = |current: &mut Contour| {
        current.dedup();
        if current.len() > 1 && current.first() == current.last() {
            current.pop();
        }
        if current.len() >= 3 {
            contours.push(std::mem::take(current));
        } else {
            current.clear();
        }
    };
    let (mut pos, mut start) = ([0.0f32; 2], [0.0f32; 2]);
    // The last control point of a cubic or a quadratic, for S and T to reflect.
    let (mut cubic_ctrl, mut quad_ctrl): (Option<[f32; 2]>, Option<[f32; 2]>) = (None, None);
    let mut command: Option<u8> = None;
    while !lexer.at_end() {
        let at = lexer.at;
        let cmd = match lexer.command() {
            Some(c) => c,
            None => match command {
                // Numbers after a moveto are linetos.
                Some(b'M') => b'L',
                Some(b'm') => b'l',
                Some(b'Z' | b'z') | None => return Err(syntax(at, "expected a command letter")),
                Some(c) => c,
            },
        };
        command = Some(cmd);
        let relative = cmd.is_ascii_lowercase();
        let origin = if relative { pos } else { [0.0, 0.0] };
        let offset = |p: [f32; 2]| [p[0] + origin[0], p[1] + origin[1]];
        let (mut next_cubic, mut next_quad) = (None, None);
        if current.is_empty() && !matches!(cmd, b'M' | b'm' | b'Z' | b'z') {
            // Drawing after a closepath starts a new subpath where the last one started.
            current.push(pos);
        }
        match cmd.to_ascii_uppercase() {
            b'M' => {
                finish(&mut current);
                pos = offset(lexer.pair()?);
                start = pos;
                current.push(pos);
            }
            b'L' => {
                pos = offset(lexer.pair()?);
                current.push(pos);
            }
            b'H' => {
                pos[0] = lexer.number()? + origin[0];
                current.push(pos);
            }
            b'V' => {
                pos[1] = lexer.number()? + origin[1];
                current.push(pos);
            }
            b'C' | b'S' => {
                let c1 = if cmd.eq_ignore_ascii_case(&b'C') {
                    offset(lexer.pair()?)
                } else {
                    cubic_ctrl.map_or(pos, |c| [2.0 * pos[0] - c[0], 2.0 * pos[1] - c[1]])
                };
                let c2 = offset(lexer.pair()?);
                let end = offset(lexer.pair()?);
                flatten_cubic([pos, c1, c2, end], tolerance, &mut current);
                next_cubic = Some(c2);
                pos = end;
            }
            b'Q' | b'T' => {
                let q = if cmd.eq_ignore_ascii_case(&b'Q') {
                    offset(lexer.pair()?)
                } else {
                    quad_ctrl.map_or(pos, |c| [2.0 * pos[0] - c[0], 2.0 * pos[1] - c[1]])
                };
                let end = offset(lexer.pair()?);
                // A quadratic is the cubic with controls two thirds of the way to its control.
                let lerp =
                    |a: [f32; 2], b: [f32; 2]| [a[0] + (b[0] - a[0]) * 2.0 / 3.0, a[1] + (b[1] - a[1]) * 2.0 / 3.0];
                flatten_cubic([pos, lerp(pos, q), lerp(end, q), end], tolerance, &mut current);
                next_quad = Some(q);
                pos = end;
            }
            b'Z' => {
                finish(&mut current);
                pos = start;
            }
            b'A' => return Err(syntax(at, "arcs are not supported; use cubic curves (C)")),
            other => return Err(syntax(at, format!("unknown command {:?}", other as char))),
        }
        cubic_ctrl = next_cubic;
        quad_ctrl = next_quad;
    }
    finish(&mut current);
    Ok(contours)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_in_any_spacing() {
        assert_eq!(
            parse_points("1,2 3 4,-5.5e1 .5").unwrap(),
            vec![[1.0, 2.0], [3.0, 4.0], [-55.0, 0.5]]
        );
        assert!(parse_points("1 2 3").is_err());
        assert!(parse_points("1 x").is_err());
    }

    #[test]
    fn lines_relative_and_implicit() {
        let contours = parse_path("M10 10 h10 v10 l-10 0 z m30 0 20 0 0 20", 0.1).unwrap();
        assert_eq!(contours.len(), 2);
        assert_eq!(
            contours[0],
            vec![[10.0, 10.0], [20.0, 10.0], [20.0, 20.0], [10.0, 20.0]]
        );
        // After `z` the pen is back at (10, 10); the implicit lineto follows the moveto.
        assert_eq!(contours[1], vec![[40.0, 10.0], [60.0, 10.0], [60.0, 30.0]]);
        assert!(parse_path("M0 0 A 1 1 0 0 1 2 2", 0.1).is_err());
        assert!(parse_path("10 10", 0.1).is_err());
    }

    #[test]
    fn curves_stay_within_tolerance() {
        // A quarter circle of radius 100 as one cubic, whose midpoint sits at the radius.
        let k = 0.552_284_8 * 100.0;
        let path = format!("M100 0 C100 {k} {k} 100 0 100 L0 0 Z");
        let contour = &parse_path(&path, 0.05).unwrap()[0];
        assert!(contour.len() > 10);
        for p in &contour[1..contour.len() - 1] {
            let r = p[0].hypot(p[1]);
            assert!((r - 100.0).abs() < 0.1, "{p:?} at {r}");
        }
        let quad = parse_path("M0 0 Q 10 20 20 0 T 40 0", 0.05).unwrap();
        assert!(quad[0].iter().any(|p| p[1] > 9.0) && quad[0].iter().any(|p| p[1] < -9.0));
    }
}
