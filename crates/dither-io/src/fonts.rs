//! Font discovery with `fontdb` (MIT): system fonts and user font directories (behind `native`),
//! and fonts given as bytes (embedded in a project or bundled), which also works on the Web.

use std::collections::BTreeMap;
use std::sync::Arc;

use fontdb::{Database, Family, Query, Stretch, Style, Weight};

/// Upright, italic or oblique.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum FontStyle {
    #[default]
    Normal,
    Italic,
    Oblique,
}

impl From<Style> for FontStyle {
    fn from(style: Style) -> Self {
        match style {
            Style::Normal => Self::Normal,
            Style::Italic => Self::Italic,
            Style::Oblique => Self::Oblique,
        }
    }
}

impl From<FontStyle> for Style {
    fn from(style: FontStyle) -> Self {
        match style {
            FontStyle::Normal => Self::Normal,
            FontStyle::Italic => Self::Italic,
            FontStyle::Oblique => Self::Oblique,
        }
    }
}

/// One face, as a font picker lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaceInfo {
    pub family: String,
    pub post_script_name: String,
    pub style: FontStyle,
    /// 100 (thin) to 900 (black); 400 is regular.
    pub weight: u16,
    pub monospaced: bool,
    /// The file the face is in, for fonts found on disk.
    pub path: Option<std::path::PathBuf>,
    /// The face's index in a collection (`.ttc`).
    pub index: u32,
}

/// A family and its faces, sorted by style and weight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFamily {
    pub name: String,
    pub faces: Vec<FaceInfo>,
}

/// The bytes of a face, ready for a rasterizer.
#[derive(Debug, Clone)]
pub struct FontFace {
    pub info: FaceInfo,
    /// The whole font file; for a collection, `info.index` says which face.
    pub data: Arc<[u8]>,
}

/// An index of fonts. Cheap to clone; changes copy the index if it is shared.
#[derive(Debug, Clone, Default)]
pub struct FontIndex {
    db: Arc<Database>,
}

impl FontIndex {
    /// An empty index.
    pub fn new() -> Self {
        Self::default()
    }

    /// The fonts installed on this machine (the platform's font directories, and fontconfig's on
    /// Linux and BSD).
    #[cfg(feature = "native")]
    pub fn system() -> Self {
        let mut index = Self::new();
        Arc::make_mut(&mut index.db).load_system_fonts();
        index
    }

    /// Adds every font under `dir`, recursively (TTF, OTF, TTC, OTC).
    #[cfg(feature = "native")]
    pub fn load_dir(&mut self, dir: &std::path::Path) {
        Arc::make_mut(&mut self.db).load_fonts_dir(dir);
    }

    /// Adds one font file.
    #[cfg(feature = "native")]
    pub fn load_file(&mut self, path: &std::path::Path) -> Result<(), crate::Error> {
        Arc::make_mut(&mut self.db).load_font_file(path)?;
        Ok(())
    }

    /// Adds a font from its bytes; a collection adds all its faces. Returns how many faces were
    /// added (0 for data that is not a font).
    pub fn add_font(&mut self, data: Vec<u8>) -> usize {
        let before = self.db.len();
        Arc::make_mut(&mut self.db).load_font_data(data);
        self.db.len() - before
    }

    pub fn len(&self) -> usize {
        self.db.len()
    }

    pub fn is_empty(&self) -> bool {
        self.db.is_empty()
    }

    /// The underlying database, for SVG text.
    #[cfg(feature = "svg")]
    pub(crate) fn database(&self) -> Arc<Database> {
        self.db.clone()
    }

    fn info(face: &fontdb::FaceInfo) -> FaceInfo {
        FaceInfo {
            family: face.families.first().map(|(name, _)| name.clone()).unwrap_or_default(),
            post_script_name: face.post_script_name.clone(),
            style: face.style.into(),
            weight: face.weight.0,
            monospaced: face.monospaced,
            path: match &face.source {
                #[cfg(feature = "native")]
                fontdb::Source::File(path) => Some(path.clone()),
                #[cfg(feature = "native")]
                fontdb::Source::SharedFile(path, _) => Some(path.clone()),
                fontdb::Source::Binary(_) => None,
            },
            index: face.index,
        }
    }

    /// Every family, sorted by name, each face listed once.
    pub fn families(&self) -> Vec<FontFamily> {
        let mut families: BTreeMap<String, Vec<FaceInfo>> = BTreeMap::new();
        for face in self.db.faces() {
            let info = Self::info(face);
            let list = families.entry(info.family.clone()).or_default();
            if !list.contains(&info) {
                list.push(info);
            }
        }
        families
            .into_iter()
            .map(|(name, mut faces)| {
                faces.sort_by(|a, b| {
                    (a.style, a.weight, &a.post_script_name).cmp(&(b.style, b.weight, &b.post_script_name))
                });
                FontFamily { name, faces }
            })
            .collect()
    }

    /// Only monospaced families, which character grids want.
    pub fn monospaced_families(&self) -> Vec<FontFamily> {
        self.families()
            .into_iter()
            .filter_map(|mut f| {
                f.faces.retain(|face| face.monospaced);
                (!f.faces.is_empty()).then_some(f)
            })
            .collect()
    }

    /// The face of `family` closest to `style` and `weight` by the CSS matching rules, with its
    /// bytes. `None` if the family is not in the index or its file cannot be read.
    pub fn face(&self, family: &str, style: FontStyle, weight: u16) -> Option<FontFace> {
        let families = [Family::Name(family)];
        let id = self.db.query(&Query {
            families: &families,
            weight: Weight(weight),
            stretch: Stretch::Normal,
            style: style.into(),
        })?;
        let info = Self::info(self.db.face(id)?);
        let data = self.db.with_face_data(id, |data, _| Arc::<[u8]>::from(data))?;
        Some(FontFace { info, data })
    }

    /// A face by its PostScript name, as documents store them.
    pub fn face_by_post_script_name(&self, name: &str) -> Option<FontFace> {
        let face = self.db.faces().find(|f| f.post_script_name == name)?;
        let info = Self::info(face);
        let data = self.db.with_face_data(face.id, |data, _| Arc::<[u8]>::from(data))?;
        Some(FontFace { info, data })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Space Mono Regular, Latin subset (SIL OFL 1.1; see tests/fonts/OFL.txt).
    const SPACE_MONO: &[u8] = include_bytes!("../tests/fonts/SpaceMono-Regular-latin.ttf");

    #[test]
    fn indexes_fonts_from_bytes() {
        let mut index = FontIndex::new();
        assert_eq!(index.add_font(SPACE_MONO.to_vec()), 1);
        assert_eq!(index.add_font(b"not a font".to_vec()), 0);
        let families = index.families();
        assert_eq!(families.len(), 1);
        assert_eq!(families[0].name, "Space Mono");
        assert!(families[0].faces[0].monospaced);
        assert_eq!(index.monospaced_families().len(), 1);
        let face = index.face("Space Mono", FontStyle::Italic, 700).unwrap();
        assert_eq!(face.info.weight, 400);
        assert_eq!(&face.data[..], SPACE_MONO);
        assert!(index.face("Nope", FontStyle::Normal, 400).is_none());
        let by_name = index.face_by_post_script_name(&face.info.post_script_name).unwrap();
        assert_eq!(by_name.info, face.info);
    }

    #[cfg(feature = "native")]
    #[test]
    fn loads_user_font_directories() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("nested")).unwrap();
        std::fs::write(dir.path().join("nested/mono.ttf"), SPACE_MONO).unwrap();
        let mut index = FontIndex::new();
        index.load_dir(dir.path());
        let face = index.face("Space Mono", FontStyle::Normal, 400).unwrap();
        assert_eq!(
            face.info.path.as_deref(),
            Some(dir.path().join("nested/mono.ttf").as_path())
        );
        assert_eq!(&face.data[..], SPACE_MONO);
    }

    #[cfg(feature = "native")]
    #[test]
    fn system_fonts_enumerate() {
        // Machines without fonts (minimal containers) give an empty list, which is fine.
        let index = FontIndex::system();
        for family in index.families().iter().take(3) {
            let face = &family.faces[0];
            assert!(index.face(&family.name, face.style, face.weight).is_some());
        }
    }
}
