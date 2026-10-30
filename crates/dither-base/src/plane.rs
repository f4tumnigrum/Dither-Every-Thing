use std::fmt;
use std::slice::{ChunksExact, ChunksExactMut};

use crate::{Error, Rect};

/// A row-major 2D buffer whose rows are contiguous.
#[derive(Clone, PartialEq, Eq)]
pub struct Plane<T> {
    width: u32,
    height: u32,
    data: Vec<T>,
}

fn area(width: u32, height: u32) -> Option<usize> {
    usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)
}

impl<T> Plane<T> {
    pub fn from_vec(width: u32, height: u32, data: Vec<T>) -> Result<Self, Error> {
        match area(width, height) {
            Some(len) if len == data.len() => Ok(Self { width, height, data }),
            Some(_) => Err(Error::Size {
                width,
                height,
                actual: data.len(),
            }),
            None => Err(Error::TooLarge { width, height }),
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn rect(&self) -> Rect {
        Rect::of_size(self.width, self.height)
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn as_slice(&self) -> &[T] {
        &self.data
    }

    pub fn as_mut_slice(&mut self) -> &mut [T] {
        &mut self.data
    }

    pub fn into_vec(self) -> Vec<T> {
        self.data
    }

    pub fn row(&self, y: u32) -> &[T] {
        let width = self.width as usize;
        &self.data[y as usize * width..][..width]
    }

    pub fn row_mut(&mut self, y: u32) -> &mut [T] {
        let width = self.width as usize;
        &mut self.data[y as usize * width..][..width]
    }

    /// The rows from top to bottom. A plane of width 0 has no rows to yield.
    pub fn rows(&self) -> ChunksExact<'_, T> {
        self.data.chunks_exact((self.width as usize).max(1))
    }

    pub fn rows_mut(&mut self) -> ChunksExactMut<'_, T> {
        self.data.chunks_exact_mut((self.width as usize).max(1))
    }
}

impl<T: Copy> Plane<T> {
    /// # Panics
    /// If `width × height` does not fit in memory addresses.
    pub fn new(width: u32, height: u32, fill: T) -> Self {
        let len = area(width, height).expect("plane too large");
        Self {
            width,
            height,
            data: vec![fill; len],
        }
    }

    /// # Panics
    /// If `width × height` does not fit in memory addresses.
    pub fn from_fn(width: u32, height: u32, mut f: impl FnMut(u32, u32) -> T) -> Self {
        let len = area(width, height).expect("plane too large");
        let mut data = Vec::with_capacity(len);
        for y in 0..height {
            for x in 0..width {
                data.push(f(x, y));
            }
        }
        Self { width, height, data }
    }

    pub fn get(&self, x: u32, y: u32) -> T {
        self.row(y)[x as usize]
    }

    pub fn set(&mut self, x: u32, y: u32, value: T) {
        self.row_mut(y)[x as usize] = value;
    }

    pub fn map<U>(&self, f: impl FnMut(T) -> U) -> Plane<U> {
        Plane {
            width: self.width,
            height: self.height,
            data: self.data.iter().copied().map(f).collect(),
        }
    }

    /// A copy of the pixels inside `rect`.
    ///
    /// # Panics
    /// If `rect` is not inside the plane.
    pub fn crop(&self, rect: Rect) -> Plane<T> {
        assert!(
            self.rect().contains(&rect),
            "crop {rect:?} outside {}×{}",
            self.width,
            self.height
        );
        let mut data = Vec::with_capacity(rect.width as usize * rect.height as usize);
        for y in rect.y..rect.y + rect.height {
            data.extend_from_slice(&self.row(y)[rect.x as usize..][..rect.width as usize]);
        }
        Plane {
            width: rect.width,
            height: rect.height,
            data,
        }
    }
}

impl<T> fmt::Debug for Plane<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Plane")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_vec_checks_the_length() {
        assert!(Plane::from_vec(3, 2, vec![0u8; 6]).is_ok());
        assert_eq!(
            Plane::from_vec(3, 2, vec![0u8; 5]),
            Err(Error::Size {
                width: 3,
                height: 2,
                actual: 5
            })
        );
    }

    #[test]
    fn rows_and_crop() {
        let plane = Plane::from_fn(4, 3, |x, y| y * 10 + x);
        assert_eq!(plane.row(1), &[10, 11, 12, 13]);
        assert_eq!(plane.rows().count(), 3);
        let crop = plane.crop(Rect::new(1, 1, 2, 2));
        assert_eq!(crop.as_slice(), &[11, 12, 21, 22]);
    }
}
