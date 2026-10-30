use crate::{Error, Plane};

/// The channels of an [`Image`]. Alpha, when present, is the last plane and is not premultiplied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Layout {
    Gray,
    GrayAlpha,
    Rgb,
    Rgba,
}

impl Layout {
    pub const fn channels(self) -> usize {
        match self {
            Self::Gray => 1,
            Self::GrayAlpha => 2,
            Self::Rgb => 3,
            Self::Rgba => 4,
        }
    }

    pub const fn has_alpha(self) -> bool {
        matches!(self, Self::GrayAlpha | Self::Rgba)
    }

    pub const fn color_channels(self) -> usize {
        self.channels() - self.has_alpha() as usize
    }
}

/// How the samples of an [`Image`] encode light.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Transfer {
    /// Proportional to light, with sRGB (Rec. 709) primaries. The engine's working space.
    Linear,
    /// The sRGB transfer curve, as in most files.
    Srgb,
}

/// A planar `f32` image. Samples are nominally `0..=1` but may leave that range while processing.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    layout: Layout,
    transfer: Transfer,
    planes: Vec<Plane<f32>>,
}

impl Image {
    pub fn new(layout: Layout, transfer: Transfer, planes: Vec<Plane<f32>>) -> Result<Self, Error> {
        let Some(first) = planes.first() else {
            return Err(Error::Mismatch);
        };
        let size = (first.width(), first.height());
        if planes.len() != layout.channels() || planes.iter().any(|p| (p.width(), p.height()) != size) {
            return Err(Error::Mismatch);
        }
        Ok(Self {
            layout,
            transfer,
            planes,
        })
    }

    pub fn width(&self) -> u32 {
        self.planes[0].width()
    }

    pub fn height(&self) -> u32 {
        self.planes[0].height()
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    pub fn transfer(&self) -> Transfer {
        self.transfer
    }

    pub fn planes(&self) -> &[Plane<f32>] {
        &self.planes
    }

    /// The samples of plane `index`, to change in place.
    pub fn samples_mut(&mut self, index: usize) -> &mut [f32] {
        self.planes[index].as_mut_slice()
    }

    pub fn color_planes(&self) -> &[Plane<f32>] {
        &self.planes[..self.layout.color_channels()]
    }

    pub fn alpha(&self) -> Option<&Plane<f32>> {
        self.layout.has_alpha().then(|| &self.planes[self.planes.len() - 1])
    }

    pub fn into_planes(self) -> Vec<Plane<f32>> {
        self.planes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_checks_count_and_sizes() {
        let plane = || Plane::new(2, 2, 0.0);
        assert!(Image::new(Layout::Rgb, Transfer::Linear, vec![plane(), plane(), plane()]).is_ok());
        assert_eq!(
            Image::new(Layout::Rgb, Transfer::Linear, vec![plane()]),
            Err(Error::Mismatch)
        );
        let odd = vec![plane(), Plane::new(3, 2, 0.0)];
        assert_eq!(
            Image::new(Layout::GrayAlpha, Transfer::Linear, odd),
            Err(Error::Mismatch)
        );
    }
}
