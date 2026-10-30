//! Asset contents: blobs the UI uploads, kept by content so windows that load the same file share
//! one copy and one decode.
//!
//! The engine keeps one [`AssetStore`]; each session keeps an [`AssetTable`] from its own asset ids
//! (which only mean something within its document) to blobs in the store. A blob lives while some
//! table holds it, and running jobs hold the table they started with, so releasing an asset never
//! pulls it from under a render.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use dither_base::Image;
use dither_graph::doc::AssetKind;
use dither_graph::{Assets, MediaInfo, Rational};

/// A BLAKE3 hash of an asset's bytes.
pub type Hash = [u8; 32];

/// Bytes of one asset, and their decoded image or frames once something asked for them.
pub struct Blob {
    hash: Hash,
    bytes: Arc<[u8]>,
    image: OnceLock<Result<Decoded, String>>,
    unmanaged_image: OnceLock<Result<Decoded, String>>,
    frames: OnceLock<Result<Arc<Frames>, String>>,
    unmanaged_frames: OnceLock<Result<Arc<Frames>, String>>,
}

/// The frames of an animated image, each with the time it starts, played as a video.
pub struct Frames {
    images: Vec<Arc<Image>>,
    starts: Vec<Rational>,
    pub duration: Rational,
    /// The rate of its quickest frame, which a composition plays it at.
    pub fps: Rational,
}

impl Frames {
    fn of(animation: dither_io::Animation) -> Self {
        // Frames held for less than a fiftieth of a second play for a tenth, as browsers play them.
        let quick = Rational::new(1, 50).unwrap_or(Rational::ZERO);
        let slow = Rational::new(1, 10).unwrap_or(Rational::ONE);
        let mut images = Vec::with_capacity(animation.frames.len());
        let mut starts = Vec::with_capacity(animation.frames.len());
        let mut at = Rational::ZERO;
        let mut quickest = slow;
        for frame in animation.frames {
            let delay = if frame.delay < quick { slow } else { frame.delay };
            quickest = quickest.min(delay);
            images.push(Arc::new(frame.image));
            starts.push(at);
            at = at + delay;
        }
        Self {
            images,
            starts,
            duration: at,
            fps: quickest.period().min(Rational::from_int(60)),
        }
    }

    pub fn len(&self) -> usize {
        self.images.len()
    }

    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    /// The frame showing at `time`: the first before the start, the last after the end. A frame
    /// starting within a microsecond after `time` counts as showing, since `source.video` loops in
    /// floating point and rounds to microseconds.
    pub fn at(&self, time: Rational) -> Option<&Arc<Image>> {
        let time = time + Rational::new(1, 1_000_000).unwrap_or(Rational::ZERO);
        let index = self.starts.partition_point(|start| *start <= time).saturating_sub(1);
        self.images.get(index)
    }

    pub fn width(&self) -> u32 {
        self.images.first().map_or(0, |image| image.width())
    }

    pub fn height(&self) -> u32 {
        self.images.first().map_or(0, |image| image.height())
    }
}

/// A decoded image and what the file said about it.
#[derive(Clone)]
pub struct Decoded {
    pub image: Arc<Image>,
    pub format: &'static str,
}

impl Blob {
    pub fn hash(&self) -> &Hash {
        &self.hash
    }

    /// The hash as lowercase hex, as documents store it.
    pub fn hex(&self) -> String {
        self.hash.iter().fold(String::with_capacity(64), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
    }

    pub fn bytes(&self) -> &Arc<[u8]> {
        &self.bytes
    }

    /// The image with its embedded profile applied, decoded the first time it is asked for.
    pub fn image(&self) -> Result<&Decoded, String> {
        self.decode_image(true)
    }

    fn decode_image(&self, color_management: bool) -> Result<&Decoded, String> {
        let image = if color_management {
            &self.image
        } else {
            &self.unmanaged_image
        };
        image
            .get_or_init(|| {
                dither_io::decode_with(
                    &self.bytes,
                    &dither_io::DecodeOptions {
                        color_management,
                        // Preserve scene-linear HDR values; tone mapping is a separate decision.
                        tone_map: dither_io::ToneMap::None,
                        ..dither_io::DecodeOptions::default()
                    },
                )
                .map(|d| Decoded {
                    image: Arc::new(d.image),
                    format: d.format,
                })
                .map_err(|e| e.to_string())
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// The frames of an animated image with its embedded profile applied, decoded the first time
    /// they are asked for; a still image is one frame.
    pub fn frames(&self) -> Result<&Arc<Frames>, String> {
        self.decode_frames(true)
    }

    fn decode_frames(&self, color_management: bool) -> Result<&Arc<Frames>, String> {
        let frames = if color_management {
            &self.frames
        } else {
            &self.unmanaged_frames
        };
        frames
            .get_or_init(|| {
                dither_io::decode_frames(
                    &self.bytes,
                    &dither_io::DecodeOptions {
                        color_management,
                        tone_map: dither_io::ToneMap::None,
                        ..dither_io::DecodeOptions::default()
                    },
                )
                .map(|animation| Arc::new(Frames::of(animation)))
                .map_err(|e| e.to_string())
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// The first 128 bits of the hash, for cache keys.
    fn key(&self) -> u128 {
        let mut first = [0; 16];
        first.copy_from_slice(&self.hash[..16]);
        u128::from_le_bytes(first)
    }
}

/// Every blob any session holds, by content.
#[derive(Default)]
pub struct AssetStore {
    blobs: Mutex<HashMap<Hash, Weak<Blob>>>,
}

impl AssetStore {
    /// The blob with these bytes: the one already held if some session has the same bytes.
    pub fn intern(&self, bytes: Vec<u8>) -> Arc<Blob> {
        let hash = *blake3::hash(&bytes).as_bytes();
        let mut blobs = self.blobs.lock().unwrap_or_else(|e| e.into_inner());
        blobs.retain(|_, b| b.strong_count() > 0);
        if let Some(blob) = blobs.get(&hash).and_then(Weak::upgrade) {
            return blob;
        }
        let blob = Arc::new(Blob {
            hash,
            bytes: Arc::from(bytes),
            image: OnceLock::new(),
            unmanaged_image: OnceLock::new(),
            frames: OnceLock::new(),
            unmanaged_frames: OnceLock::new(),
        });
        blobs.insert(hash, Arc::downgrade(&blob));
        blob
    }

    /// How many distinct blobs are alive.
    pub fn len(&self) -> usize {
        let blobs = self.blobs.lock().unwrap_or_else(|e| e.into_inner());
        blobs.values().filter(|b| b.strong_count() > 0).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// One asset as a session registered it.
#[derive(Clone)]
pub struct Entry {
    pub blob: Arc<Blob>,
    pub kind: AssetKind,
    pub name: String,
}

/// A session's assets by id. Cheap to clone: jobs take a snapshot.
#[derive(Clone, Default)]
pub struct AssetTable {
    entries: HashMap<String, Entry>,
}

impl AssetTable {
    /// A render's view of these assets under its project's decoding policy. Both policies
    /// share raw bytes, but never share a decoded image.
    pub fn with_color_management(&self, enabled: bool) -> impl Assets + '_ {
        Decoding {
            table: self,
            color_management: enabled,
        }
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.get(id)
    }

    pub fn insert(&mut self, id: String, entry: Entry) {
        self.entries.insert(id, entry);
    }

    pub fn remove(&mut self, id: &str) -> Option<Entry> {
        self.entries.remove(id)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn entry(&self, id: &str) -> Result<&Entry, String> {
        self.entries.get(id).ok_or_else(|| format!("no asset {id:?}"))
    }

    fn frames(&self, id: &str, color_management: bool) -> Result<&Arc<Frames>, String> {
        self.entry(id)?
            .blob
            .decode_frames(color_management)
            .map_err(|e| format!("asset {id:?}: {e}"))
    }
}

/// An animated image's frame at `time`.
fn frame_at(frames: &Frames, id: &str, time: Rational) -> Result<Arc<Image>, String> {
    frames
        .at(time)
        .cloned()
        .ok_or_else(|| format!("asset {id:?} has no frames"))
}

fn info_of(frames: &Frames) -> MediaInfo {
    MediaInfo {
        width: frames.width(),
        height: frames.height(),
        fps: frames.fps,
        duration: frames.duration,
        has_audio: false,
    }
}

struct Decoding<'a> {
    table: &'a AssetTable,
    color_management: bool,
}

impl Assets for Decoding<'_> {
    fn image(&self, id: &str) -> Result<Arc<Image>, String> {
        self.table
            .entry(id)?
            .blob
            .decode_image(self.color_management)
            .map(|d| d.image.clone())
            .map_err(|e| format!("asset {id:?}: {e}"))
    }

    fn bytes(&self, id: &str) -> Result<Arc<[u8]>, String> {
        self.table.bytes(id)
    }

    fn hash(&self, id: &str) -> Option<u128> {
        self.table.hash(id)
    }

    // Animated GIF, APNG and WebP play as videos; the engine decodes no other video yet.
    fn video_frame(&self, id: &str, time: Rational) -> Result<Arc<Image>, String> {
        frame_at(self.table.frames(id, self.color_management)?, id, time)
    }

    fn media_info(&self, id: &str) -> Option<MediaInfo> {
        self.table
            .frames(id, self.color_management)
            .ok()
            .map(|frames| info_of(frames))
    }
}

impl Assets for AssetTable {
    fn image(&self, id: &str) -> Result<Arc<Image>, String> {
        let entry = self.entry(id)?;
        entry
            .blob
            .image()
            .map(|d| d.image.clone())
            .map_err(|e| format!("asset {id:?}: {e}"))
    }

    fn bytes(&self, id: &str) -> Result<Arc<[u8]>, String> {
        Ok(self.entry(id)?.blob.bytes.clone())
    }

    fn hash(&self, id: &str) -> Option<u128> {
        self.entries.get(id).map(|e| e.blob.key())
    }

    fn video_frame(&self, id: &str, time: Rational) -> Result<Arc<Image>, String> {
        frame_at(self.frames(id, true)?, id, time)
    }

    fn media_info(&self, id: &str) -> Option<MediaInfo> {
        self.frames(id, true).ok().map(|frames| info_of(frames))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::Plane;
    use dither_color::{Indexed, Palette};

    fn png() -> Vec<u8> {
        let indices = Plane::from_fn(6, 4, |x, y| ((x + y) % 2) as u8);
        dither_io::encode_png(&Indexed::new(indices, Palette::gray(2)), 1).unwrap()
    }

    #[test]
    fn same_bytes_share_one_blob_until_released() {
        let store = AssetStore::default();
        let a = store.intern(png());
        let b = store.intern(png());
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(store.len(), 1);
        assert_eq!(a.hex().len(), 64);
        assert_eq!(a.hex(), blake3::hash(&png()).to_hex().as_str());
        drop((a, b));
        assert!(store.is_empty());
    }

    #[test]
    fn images_decode_once_and_serve_the_graph() {
        let store = AssetStore::default();
        let blob = store.intern(png());
        let mut table = AssetTable::default();
        table.insert(
            "photo".into(),
            Entry {
                blob: blob.clone(),
                kind: AssetKind::Image,
                name: "photo.png".into(),
            },
        );
        let image = table.image("photo").unwrap();
        assert_eq!((image.width(), image.height()), (6, 4));
        assert!(Arc::ptr_eq(&image, &table.image("photo").unwrap()));
        assert_eq!(blob.image().unwrap().format, "png");
        assert_eq!(table.bytes("photo").unwrap().len(), png().len());
        assert_eq!(table.hash("photo"), Some(blob.key()));
        assert!(table.image("nope").unwrap_err().contains("no asset"));

        let junk = store.intern(vec![1, 2, 3]);
        table.insert(
            "junk".into(),
            Entry {
                blob: junk,
                kind: AssetKind::Image,
                name: "junk.png".into(),
            },
        );
        assert!(table.image("junk").is_err());
        table.remove("photo");
        assert!(table.hash("photo").is_none());
    }

    #[test]
    fn animated_images_play_as_videos() {
        let r = |n, d| Rational::new(n, d).unwrap();
        // Three frames of a tenth, a fifth and a hundredth of a second; the last plays for a tenth.
        let pictures: Vec<Indexed> = (0..3)
            .map(|i| Indexed::new(Plane::from_fn(4, 2, |x, _| u8::from(x == i)), Palette::gray(2)))
            .collect();
        let delays = [r(1, 10), r(1, 5), r(1, 100)];
        let frames: Vec<_> = pictures
            .iter()
            .zip(delays)
            .map(|(p, d)| dither_io::Frame::new(p, d))
            .collect();
        let gif = dither_io::encode_animation(&frames, dither_io::Format::Gif, &Default::default()).unwrap();
        let store = AssetStore::default();
        let mut table = AssetTable::default();
        table.insert(
            "loop".into(),
            Entry {
                blob: store.intern(gif.bytes),
                kind: AssetKind::Image,
                name: "loop.gif".into(),
            },
        );
        let info = table.media_info("loop").unwrap();
        assert_eq!((info.width, info.height), (4, 2));
        assert_eq!(info.duration, r(2, 5));
        assert_eq!(info.fps, Rational::from_int(10));
        let lit = |t: Rational| {
            let frame = table.video_frame("loop", t).unwrap();
            (0..4).find(|&x| frame.planes()[0].get(x, 0) > 0.5)
        };
        assert_eq!(lit(Rational::ZERO), Some(0));
        assert_eq!(lit(r(1, 10)), Some(1));
        assert_eq!(lit(r(29, 100)), Some(1));
        assert_eq!(lit(r(3, 10)), Some(2));
        assert_eq!(lit(Rational::from_int(5)), Some(2));
        // The first frame is the still image of it.
        assert_eq!(table.image("loop").unwrap().width(), 4);
    }
}
