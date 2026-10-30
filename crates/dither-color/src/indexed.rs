use dither_base::Plane;

use crate::Palette;

/// A dithered image: one palette index per pixel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Indexed {
    indices: Plane<u8>,
    palette: Palette,
}

impl Indexed {
    /// # Panics
    /// If an index is outside the palette.
    pub fn new(indices: Plane<u8>, palette: Palette) -> Self {
        let len = palette.len();
        assert!(
            indices.as_slice().iter().all(|&i| usize::from(i) < len),
            "index outside the palette"
        );
        Self { indices, palette }
    }

    pub fn width(&self) -> u32 {
        self.indices.width()
    }

    pub fn height(&self) -> u32 {
        self.indices.height()
    }

    pub fn indices(&self) -> &Plane<u8> {
        &self.indices
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    pub fn into_parts(self) -> (Plane<u8>, Palette) {
        (self.indices, self.palette)
    }
}
