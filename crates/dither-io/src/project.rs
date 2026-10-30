//! Project files (`.dither`, design §6.7): a zip holding `manifest.json`, `project.json` (the
//! [`Project`]), `assets/<blake3>.<ext>` for embedded assets and blobs, and `thumbs/`. Caches are
//! never saved.
//!
//! Loading treats the file as hostile (§12.8): entry names that could escape a folder are refused,
//! as are encrypted entries, symlinks, methods other than stored and deflate, more than
//! [`MAX_ENTRIES`] entries and more than [`MAX_TOTAL`] bytes unpacked; asset bytes must match their
//! hash. With the `native` feature this module also saves atomically, keeps an autosave journal and
//! relinks moved assets.

use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Read, Write};

use dither_graph::doc::{Asset, AssetId, AssetKind, AssetSource, MigrateError, SCHEMA_VERSION, migrate};
use dither_graph::{Project, Registry};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

use crate::Error;
use crate::decode::MAX_ALLOC;

/// What `manifest.json` says a file is.
pub const FORMAT: &str = "dither-project";
/// The version of the container layout. Each step up keeps reading the ones before.
pub const CONTAINER_VERSION: u32 = 1;
/// The most entries a project file may have.
pub const MAX_ENTRIES: usize = 10_000;
/// The most bytes all entries may unpack to.
pub const MAX_TOTAL: u64 = MAX_ALLOC;
/// The most bytes `manifest.json` and `project.json` may unpack to.
pub const MAX_JSON: u64 = 256 << 20;

const MANIFEST: &str = "manifest.json";
const PROJECT: &str = "project.json";

/// `manifest.json`: enough to tell what a file is without reading the project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Always [`FORMAT`]; files from before it was written lack it.
    #[serde(default)]
    pub format: Option<String>,
    /// [`CONTAINER_VERSION`] when written; 0 for files from before the field.
    #[serde(default)]
    pub container: u32,
    /// The document format version of `project.json`. Early files called it `version`.
    #[serde(default, alias = "version")]
    pub schema_version: Option<u32>,
    #[serde(default)]
    pub app_version: String,
    /// The names of the files under `thumbs/`.
    #[serde(default)]
    pub thumbnails: Vec<String>,
}

/// A project with the bytes of its embedded assets and its thumbnails: what a `.dither` file holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectFile {
    pub project: Project,
    /// Embedded asset contents by BLAKE3 hash (hex).
    pub assets: BTreeMap<String, Vec<u8>>,
    /// Thumbnail files (PNG) by name, such as `main.png`.
    pub thumbnails: BTreeMap<String, Vec<u8>>,
    /// Embedded assets the file did not hold, when loading a damaged file. The document keeps
    /// them, so nothing is lost by saving again; renders that need them fail.
    pub missing: Vec<AssetId>,
}

/// The BLAKE3 hash of `bytes` as lowercase hex, as assets are named.
pub fn content_hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The extension an asset is stored with: from its name when short and plain, else `bin`.
fn extension_for(name: &str) -> String {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext {
        Some(e) if (1..=8).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()) => e,
        _ => "bin".into(),
    }
}

/// Whether a stored entry would gain nothing from deflate.
fn compressed_already(ext: &str) -> bool {
    matches!(
        ext,
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "avif"
            | "heic"
            | "mp4"
            | "mov"
            | "mkv"
            | "webm"
            | "mp3"
            | "aac"
            | "ogg"
            | "opus"
            | "flac"
            | "woff2"
            | "zip"
    )
}

/// A thumbnail or other file name: letters, digits, `-`, `_` and `.`, not starting with a dot.
fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

impl ProjectFile {
    pub fn new(project: Project) -> Self {
        Self {
            project,
            ..Self::default()
        }
    }

    /// Adds an embedded asset under `id`, returning it. The same bytes under two ids are stored once.
    pub fn embed(&mut self, id: &str, kind: AssetKind, name: &str, bytes: Vec<u8>) -> &Asset {
        let hash = content_hash(&bytes);
        self.assets.insert(hash.clone(), bytes);
        let asset = Asset {
            kind,
            name: name.into(),
            hash,
            source: AssetSource::Embedded,
            meta: Json::Null,
        };
        self.project.assets.insert(id.into(), asset);
        &self.project.assets[id]
    }

    /// The bytes of embedded asset `id`.
    pub fn asset_bytes(&self, id: &str) -> Option<&[u8]> {
        let asset = self.project.assets.get(id)?;
        match asset.source {
            AssetSource::Embedded => self.assets.get(&asset.hash).map(Vec::as_slice),
            AssetSource::Linked { .. } => None,
        }
    }

    /// The hashes of embedded assets, with the extension each is stored under.
    fn embedded(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for asset in self.project.assets.values() {
            if asset.source == AssetSource::Embedded {
                out.entry(asset.hash.clone())
                    .or_insert_with(|| extension_for(&asset.name));
            }
        }
        out
    }

    /// Writes the `.dither` zip. The same project gives the same bytes: entries come in a fixed
    /// order with a fixed time.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        self.write(true)
    }

    fn write(&self, with_assets: bool) -> Result<Vec<u8>, Error> {
        let options = SimpleFileOptions::default().last_modified_time(DateTime::DEFAULT);
        let deflate = options.compression_method(CompressionMethod::Deflated);
        let store = options.compression_method(CompressionMethod::Stored);
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for name in self.thumbnails.keys() {
            if !is_plain_name(name) {
                return Err(Error::Invalid(format!("thumbnail name {name:?}")));
            }
        }
        let manifest = Manifest {
            format: Some(FORMAT.into()),
            container: CONTAINER_VERSION,
            schema_version: Some(self.project.schema_version),
            app_version: self.project.meta.app_version.clone(),
            thumbnails: self.thumbnails.keys().cloned().collect(),
        };
        zip.start_file(MANIFEST, deflate)?;
        zip.write_all(&serde_json::to_vec_pretty(&manifest)?)?;
        zip.start_file(PROJECT, deflate)?;
        zip.write_all(&serde_json::to_vec_pretty(&self.project)?)?;
        if with_assets {
            for (hash, ext) in self.embedded() {
                let bytes = self
                    .assets
                    .get(&hash)
                    .ok_or_else(|| Error::Invalid(format!("embedded asset {hash} has no data")))?;
                if content_hash(bytes) != hash {
                    return Err(Error::Invalid(format!("embedded asset {hash} does not match its hash")));
                }
                let method = if compressed_already(&ext) { store } else { deflate };
                zip.start_file(
                    format!("assets/{hash}.{ext}"),
                    method.large_file(bytes.len() >= u32::MAX as usize),
                )?;
                zip.write_all(bytes)?;
            }
        }
        for (name, bytes) in &self.thumbnails {
            zip.start_file(format!("thumbs/{name}"), store)?;
            zip.write_all(bytes)?;
        }
        Ok(zip.finish()?.into_inner())
    }

    /// Reads a `.dither` file, migrating the document to the current format and node versions
    /// `registry` has.
    pub fn from_bytes(bytes: &[u8], registry: &Registry) -> Result<Self, Error> {
        let entries = read_entries(bytes)?;
        let manifest = match &entries.manifest {
            Some(json) => serde_json::from_slice::<Manifest>(json)
                .map_err(|e| MigrateError::NotAProject(format!("manifest.json: {e}")))?,
            None => Manifest {
                format: None,
                container: 0,
                schema_version: None,
                app_version: String::new(),
                thumbnails: Vec::new(),
            },
        };
        if let Some(format) = &manifest.format
            && format != FORMAT
        {
            return Err(MigrateError::NotAProject(format!("a {format:?} file")).into());
        }
        if manifest.container > CONTAINER_VERSION {
            return Err(Error::Unsupported(format!(
                "project container version {} is newer than this build reads ({CONTAINER_VERSION})",
                manifest.container
            )));
        }
        if let Some(v) = manifest.schema_version
            && v > SCHEMA_VERSION
        {
            return Err(MigrateError::TooNew(v).into());
        }
        let json = entries
            .project
            .as_deref()
            .ok_or_else(|| MigrateError::NotAProject("no project.json".into()))?;
        let mut json: Json = serde_json::from_slice(json).map_err(|e| MigrateError::NotAProject(e.to_string()))?;
        // Container 0 left the format version to the manifest, or out entirely (format 1).
        if json.get("schema_version").is_none()
            && let Some(map) = json.as_object_mut()
        {
            map.insert("schema_version".into(), manifest.schema_version.unwrap_or(1).into());
        }
        let project = migrate(json, registry)?;
        let mut file = Self::new(project);
        let wanted = file.embedded();
        let mut assets = entries.assets;
        assets.retain(|hash, _| wanted.contains_key(hash));
        file.assets = assets;
        file.missing = file
            .project
            .assets
            .iter()
            .filter(|(_, a)| a.source == AssetSource::Embedded && !file.assets.contains_key(&a.hash))
            .map(|(id, _)| id.clone())
            .collect();
        file.thumbnails = entries.thumbnails;
        Ok(file)
    }
}

/// The entries of a project zip that this build understands.
struct Entries {
    manifest: Option<Vec<u8>>,
    project: Option<Vec<u8>>,
    assets: BTreeMap<String, Vec<u8>>,
    thumbnails: BTreeMap<String, Vec<u8>>,
}

/// Refuses names that are absolute, go up a level, use backslashes or drive letters, or hold
/// control characters, so that nothing read here could be written outside a folder.
fn check_entry_name(name: &str) -> Result<(), Error> {
    let bad = || Error::Invalid(format!("unsafe entry name {name:?}"));
    if name.is_empty() || name.starts_with('/') || name.contains(['\\', ':']) || name.chars().any(char::is_control) {
        return Err(bad());
    }
    let trimmed = name.strip_suffix('/').unwrap_or(name);
    if trimmed
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(bad());
    }
    Ok(())
}

fn read_entries(bytes: &[u8]) -> Result<Entries, Error> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    if archive.len() > MAX_ENTRIES {
        return Err(Error::Limit(format!(
            "{} entries, more than {MAX_ENTRIES}",
            archive.len()
        )));
    }
    let mut out = Entries {
        manifest: None,
        project: None,
        assets: BTreeMap::new(),
        thumbnails: BTreeMap::new(),
    };
    let mut names = HashSet::new();
    let mut total = 0u64;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name()?.into_owned();
        check_entry_name(&name)?;
        if entry.enclosed_name().is_none() {
            return Err(Error::Invalid(format!("unsafe entry name {name:?}")));
        }
        if !names.insert(name.clone()) {
            return Err(Error::Invalid(format!("{name:?} twice")));
        }
        if entry.encrypted() || entry.is_symlink() {
            return Err(Error::Unsupported(format!("{name:?} is encrypted or a link")));
        }
        if entry.is_dir() {
            continue;
        }
        if !matches!(
            entry.compression(),
            CompressionMethod::Stored | CompressionMethod::Deflated
        ) {
            return Err(Error::Unsupported(format!("{name:?} uses {:?}", entry.compression())));
        }
        enum Kind {
            Manifest,
            Project,
            Asset(String),
            Thumb(String),
        }
        let kind = if name == MANIFEST {
            Kind::Manifest
        } else if name == PROJECT {
            Kind::Project
        } else if let Some(file) = name.strip_prefix("assets/") {
            let hash = file.split_once('.').map_or(file, |(h, _)| h);
            if !is_hash(hash) {
                return Err(Error::Invalid(format!("asset entry {name:?} is not named by a hash")));
            }
            Kind::Asset(hash.to_owned())
        } else if let Some(thumb) = name.strip_prefix("thumbs/")
            && is_plain_name(thumb)
        {
            Kind::Thumb(thumb.to_owned())
        } else {
            // From a newer build, or not ours: left alone.
            continue;
        };
        let limit = match kind {
            Kind::Manifest | Kind::Project => MAX_JSON,
            _ => MAX_TOTAL,
        }
        .min(MAX_TOTAL - total);
        if entry.size() > limit {
            return Err(Error::Limit(format!("{name:?} unpacks to more than {limit} bytes")));
        }
        let mut data = Vec::with_capacity(entry.size().min(limit) as usize);
        (&mut entry).take(limit + 1).read_to_end(&mut data)?;
        if data.len() as u64 > limit {
            return Err(Error::Limit(format!("{name:?} unpacks to more than {limit} bytes")));
        }
        total += data.len() as u64;
        match kind {
            Kind::Manifest => out.manifest = Some(data),
            Kind::Project => out.project = Some(data),
            Kind::Asset(hash) => {
                if content_hash(&data) != hash {
                    return Err(Error::Invalid(format!("asset {hash} is damaged")));
                }
                if out.assets.insert(hash.clone(), data).is_some() {
                    return Err(Error::Invalid(format!("asset {hash} twice")));
                }
            }
            Kind::Thumb(name) => {
                out.thumbnails.insert(name, data);
            }
        }
    }
    Ok(out)
}

/// A thumbnail of `picture` as PNG, no larger than `max_side`, for [`ProjectFile::thumbnails`].
pub fn thumbnail_png(picture: crate::Picture<'_>, max_side: u32) -> Result<Vec<u8>, Error> {
    let small = crate::thumbnail(picture, max_side)?;
    Ok(crate::encode_png_with((&small).into(), &crate::encode::EncodeOptions::default())?.bytes)
}

#[cfg(feature = "native")]
pub use native::*;

#[cfg(feature = "native")]
mod native {
    use std::collections::BTreeSet;
    use std::fs::{self, File, OpenOptions};
    use std::io::{self, Read, Write};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    /// Writes `bytes` to `path` so that readers see the old file or the new one, never part of
    /// one: a temporary file in the same folder is written, flushed to disk and renamed over
    /// `path`, and the folder is flushed too where the platform allows.
    pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?
            .to_string_lossy();
        let temp = dir.join(format!(
            ".{name}.{}-{}.tmp",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let result = (|| {
            let mut file = OpenOptions::new().write(true).create_new(true).open(&temp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
            return result;
        }
        // Makes the rename itself durable; folders cannot be opened for this on Windows.
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    }

    /// The BLAKE3 hash of a file, read in pieces.
    pub fn hash_file(path: &Path) -> io::Result<String> {
        let mut hasher = blake3::Hasher::new();
        hasher.update_reader(File::open(path)?)?;
        Ok(hasher.finalize().to_hex().to_string())
    }

    fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>, Error> {
        let file = File::open(path)?;
        if file.metadata()?.len() > limit {
            return Err(Error::Limit(format!("{} is larger than {limit} bytes", path.display())));
        }
        let mut bytes = Vec::new();
        file.take(limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err(Error::Limit(format!("{} is larger than {limit} bytes", path.display())));
        }
        Ok(bytes)
    }

    /// Saves a project atomically.
    pub fn save_project(path: &Path, file: &ProjectFile) -> Result<(), Error> {
        write_atomic(path, &file.to_bytes()?)?;
        Ok(())
    }

    /// Opens a project file.
    pub fn open_project(path: &Path, registry: &Registry) -> Result<ProjectFile, Error> {
        ProjectFile::from_bytes(&read_limited(path, MAX_TOTAL)?, registry)
    }

    /// Crash-recovery snapshots in a folder of the app's data directory, keeping the newest
    /// `keep`. Snapshots hold the document; embedded assets go to a shared `assets/` folder by
    /// hash, so an unchanged image is written once, not every few seconds.
    #[derive(Debug, Clone)]
    pub struct Journal {
        dir: PathBuf,
        keep: usize,
    }

    const SNAPSHOT_PREFIX: &str = "snapshot-";
    const SNAPSHOT_SUFFIX: &str = ".dither";

    impl Journal {
        /// Opens (creating it if needed) the journal in `dir`, keeping at least one snapshot.
        pub fn open(dir: impl Into<PathBuf>, keep: usize) -> Result<Self, Error> {
            let dir = dir.into();
            fs::create_dir_all(dir.join("assets"))?;
            Ok(Self { dir, keep: keep.max(1) })
        }

        pub fn dir(&self) -> &Path {
            &self.dir
        }

        /// The snapshots, oldest first, by sequence number.
        pub fn snapshots(&self) -> Result<Vec<(u64, PathBuf)>, Error> {
            let mut out = Vec::new();
            for entry in fs::read_dir(&self.dir)? {
                let entry = entry?;
                let name = entry.file_name();
                let Some(n) = name
                    .to_str()
                    .and_then(|n| n.strip_prefix(SNAPSHOT_PREFIX))
                    .and_then(|n| n.strip_suffix(SNAPSHOT_SUFFIX))
                    .and_then(|n| n.parse::<u64>().ok())
                else {
                    continue;
                };
                out.push((n, entry.path()));
            }
            out.sort();
            Ok(out)
        }

        fn asset_path(&self, hash: &str, ext: &str) -> PathBuf {
            self.dir.join("assets").join(format!("{hash}.{ext}"))
        }

        /// Writes a snapshot and drops the oldest beyond `keep`, with assets no snapshot uses.
        pub fn snapshot(&self, file: &ProjectFile) -> Result<PathBuf, Error> {
            for (hash, ext) in file.embedded() {
                let path = self.asset_path(&hash, &ext);
                if path.is_file() {
                    continue;
                }
                if let Some(bytes) = file.assets.get(&hash) {
                    write_atomic(&path, bytes)?;
                }
            }
            let existing = self.snapshots()?;
            let next = existing.last().map_or(1, |(n, _)| n + 1);
            let path = self.dir.join(format!("{SNAPSHOT_PREFIX}{next:08}{SNAPSHOT_SUFFIX}"));
            write_atomic(&path, &file.write(false)?)?;
            self.rotate()?;
            Ok(path)
        }

        fn rotate(&self) -> Result<(), Error> {
            let snapshots = self.snapshots()?;
            let drop = snapshots.len().saturating_sub(self.keep);
            for (_, path) in &snapshots[..drop] {
                fs::remove_file(path)?;
            }
            let mut used = BTreeSet::new();
            for (_, path) in &snapshots[drop..] {
                // A snapshot that cannot be read keeps nothing alive.
                if let Ok(entries) = read_limited(path, MAX_TOTAL).and_then(|b| read_entries(&b))
                    && let Some(json) = entries.project
                    && let Ok(project) = serde_json::from_slice::<Json>(&json)
                    && let Some(assets) = project.get("assets").and_then(Json::as_object)
                {
                    used.extend(
                        assets
                            .values()
                            .filter_map(|a| a.get("hash").and_then(Json::as_str))
                            .map(str::to_owned),
                    );
                }
            }
            for entry in fs::read_dir(self.dir.join("assets"))? {
                let entry = entry?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let hash = name.split_once('.').map_or(&*name, |(h, _)| h);
                if is_hash(hash) && !used.contains(hash) {
                    fs::remove_file(entry.path())?;
                }
            }
            Ok(())
        }

        /// The newest snapshot that loads, with its assets back in place.
        pub fn recover(&self, registry: &Registry) -> Result<Option<(PathBuf, ProjectFile)>, Error> {
            for (_, path) in self.snapshots()?.into_iter().rev() {
                let Ok(mut file) = open_project(&path, registry) else {
                    continue;
                };
                let mut still_missing = Vec::new();
                for id in std::mem::take(&mut file.missing) {
                    let asset = &file.project.assets[&id];
                    let stored = self.asset_path(&asset.hash, &extension_for(&asset.name));
                    match read_limited(&stored, MAX_TOTAL) {
                        Ok(bytes) if content_hash(&bytes) == asset.hash => {
                            file.assets.insert(asset.hash.clone(), bytes);
                        }
                        _ => still_missing.push(id),
                    }
                }
                file.missing = still_missing;
                return Ok(Some((path, file)));
            }
            Ok(None)
        }

        /// Removes every snapshot and stored asset, after a clean save or close.
        pub fn clear(&self) -> Result<(), Error> {
            for (_, path) in self.snapshots()? {
                fs::remove_file(path)?;
            }
            for entry in fs::read_dir(self.dir.join("assets"))? {
                fs::remove_file(entry?.path())?;
            }
            Ok(())
        }
    }

    /// How far [`relink`] looks.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct RelinkOptions {
        /// How many folders above the project folder to search from.
        pub parents: usize,
        /// How deep to go below each place searched.
        pub depth: usize,
        /// The most files to hash before giving up.
        pub max_files: usize,
    }

    impl Default for RelinkOptions {
        fn default() -> Self {
            Self {
                parents: 1,
                depth: 4,
                max_files: 20_000,
            }
        }
    }

    /// What [`relink`] found for a linked asset.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Relinked {
        /// The file is where the project says, unchanged.
        InPlace { id: AssetId },
        /// A file with the same contents was found elsewhere; the project now points there.
        Moved { id: AssetId, from: String, to: String },
        /// Nothing with these contents was found; the user has to locate it.
        Missing { id: AssetId },
    }

    /// A linked path as the project stores it: relative to the project folder with `/` when inside
    /// it, absolute otherwise.
    fn stored_path(path: &Path, project_dir: &Path) -> String {
        match path.strip_prefix(project_dir) {
            Ok(rel) => rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/"),
            Err(_) => path.to_string_lossy().into_owned(),
        }
    }

    fn resolve(path: &str, project_dir: &Path) -> PathBuf {
        let p = Path::new(path);
        if p.is_absolute() {
            p.to_owned()
        } else {
            project_dir.join(p)
        }
    }

    /// Checks every linked asset and, for those missing or changed, searches near the project
    /// (its folder and `parents` folders up, `depth` levels down, skipping hidden folders and
    /// links) for a file with the same BLAKE3 hash, updating the asset's path when found. Files
    /// with the asset's name are hashed first, then those with its extension.
    pub fn relink(project: &mut Project, project_dir: &Path, options: &RelinkOptions) -> Result<Vec<Relinked>, Error> {
        let project_dir = project_dir.canonicalize()?;
        let mut report = Vec::new();
        let mut wanted: BTreeMap<String, Vec<AssetId>> = BTreeMap::new();
        for (id, asset) in &project.assets {
            let AssetSource::Linked { path } = &asset.source else {
                continue;
            };
            let at = resolve(path, &project_dir);
            if at.is_file() && hash_file(&at).is_ok_and(|h| h == asset.hash) {
                report.push(Relinked::InPlace { id: id.clone() });
            } else {
                wanted.entry(asset.hash.clone()).or_default().push(id.clone());
            }
        }
        if wanted.is_empty() {
            return Ok(report);
        }
        let mut names = HashSet::new();
        let mut extensions = HashSet::new();
        for ids in wanted.values() {
            for id in ids {
                if let AssetSource::Linked { path } = &project.assets[id].source {
                    let p = Path::new(path);
                    if let Some(n) = p.file_name() {
                        names.insert(n.to_owned());
                    }
                    if let Some(e) = p.extension() {
                        extensions.insert(e.to_ascii_lowercase());
                    }
                }
            }
        }
        let mut root = project_dir.clone();
        for _ in 0..options.parents {
            match root.parent() {
                Some(p) => root = p.to_owned(),
                None => break,
            }
        }
        let candidates = walk(
            &root,
            options.depth + options.parents,
            options.max_files.saturating_mul(4),
        );
        let rank = |p: &PathBuf| {
            if p.file_name().is_some_and(|n| names.contains(n)) {
                0
            } else if p
                .extension()
                .is_some_and(|e| extensions.contains(&e.to_ascii_lowercase()))
            {
                1
            } else {
                2
            }
        };
        let mut ordered: Vec<(u8, PathBuf)> = candidates.into_iter().map(|p| (rank(&p), p)).collect();
        ordered.sort();
        let mut found: BTreeMap<String, PathBuf> = BTreeMap::new();
        for (_, path) in ordered.into_iter().take(options.max_files) {
            if found.len() == wanted.len() {
                break;
            }
            let Ok(hash) = hash_file(&path) else {
                continue;
            };
            if wanted.contains_key(&hash) {
                found.entry(hash).or_insert(path);
            }
        }
        for (hash, ids) in wanted {
            for id in ids {
                match found.get(&hash) {
                    Some(path) => {
                        let to = stored_path(path, &project_dir);
                        let asset = project.assets.get_mut(&id).expect("asset listed above");
                        let from = match &mut asset.source {
                            AssetSource::Linked { path } => std::mem::replace(path, to.clone()),
                            AssetSource::Embedded => unreachable!("only linked assets are wanted"),
                        };
                        report.push(Relinked::Moved { id, from, to });
                    }
                    None => report.push(Relinked::Missing { id }),
                }
            }
        }
        Ok(report)
    }

    /// Regular files under `root`, breadth first, at most `depth` levels down and `limit` files.
    fn walk(root: &Path, depth: usize, limit: usize) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut level = vec![root.to_owned()];
        for _ in 0..=depth {
            let mut next = Vec::new();
            for dir in level {
                let Ok(entries) = fs::read_dir(&dir) else {
                    continue;
                };
                let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
                entries.sort_by_key(fs::DirEntry::file_name);
                for entry in entries {
                    let hidden = entry.file_name().to_string_lossy().starts_with('.');
                    let Ok(kind) = entry.file_type() else {
                        continue;
                    };
                    if kind.is_dir() && !hidden {
                        next.push(entry.path());
                    } else if kind.is_file() {
                        files.push(entry.path());
                        if files.len() >= limit {
                            return files;
                        }
                    }
                }
            }
            level = next;
        }
        files
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_graph::doc::{Composition, Edge, NodeInstance, PortRef};

    pub(crate) fn sample() -> ProjectFile {
        let mut project = Project::default();
        project.meta.name = "Test".into();
        project.meta.app_version = "0.1.0".into();
        project.settings.seed = 42;
        let mut comp = Composition::new("Main", 64, 48);
        comp.nodes.insert(
            "src".into(),
            NodeInstance::new("source.image", 1).with("asset", Json::from("photo")),
        );
        comp.nodes.insert(
            "dither".into(),
            NodeInstance::new("dither.ordered", 2).with("levels", Json::from(4)),
        );
        comp.edges.push(Edge {
            from: PortRef::new("src", "image"),
            to: PortRef::new("dither", "image"),
        });
        comp.outputs.push(PortRef::new("dither", "indexed"));
        project.compositions.insert("main".into(), comp);
        let mut file = ProjectFile::new(project);
        file.embed("photo", AssetKind::Image, "photo.png", vec![1, 2, 3, 4, 5]);
        file.embed("edits", AssetKind::Blob, "edits", vec![9; 1000]);
        file.project.assets.insert(
            "clip".into(),
            Asset {
                kind: AssetKind::Video,
                name: "clip.mp4".into(),
                hash: content_hash(b"video"),
                source: AssetSource::Linked {
                    path: "media/clip.mp4".into(),
                },
                meta: Json::Null,
            },
        );
        file.thumbnails.insert("main.png".into(), vec![0x89, b'P', b'N', b'G']);
        file
    }

    #[test]
    fn save_and_load_round_trip() {
        let file = sample();
        let bytes = file.to_bytes().unwrap();
        assert_eq!(bytes, file.to_bytes().unwrap(), "saving is deterministic");
        let loaded = ProjectFile::from_bytes(&bytes, &Registry::new()).unwrap();
        assert_eq!(loaded, file);
        assert_eq!(loaded.asset_bytes("photo"), Some(&[1, 2, 3, 4, 5][..]));
        let names: Vec<String> = ZipArchive::new(Cursor::new(&bytes))
            .unwrap()
            .file_names()
            .map(|n| n.unwrap().into_owned())
            .collect();
        let photo = content_hash(&[1, 2, 3, 4, 5]);
        assert!(names.contains(&format!("assets/{photo}.png")));
        assert!(names.contains(&"thumbs/main.png".to_owned()));
    }

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// A node type whose version 2 renamed parameter `size` to `radius`.
    struct Renamed(dither_graph::NodeMeta);

    impl dither_graph::NodeDef for Renamed {
        fn meta(&self) -> &dither_graph::NodeMeta {
            &self.0
        }

        fn eval(
            &self,
            _: &mut dither_graph::EvalCx<'_>,
            _: &[Option<dither_graph::Value>],
            _: &dither_graph::Params,
        ) -> Result<Vec<dither_graph::Value>, dither_graph::NodeError> {
            Ok(Vec::new())
        }

        fn migrate(&self, from: u32, params: &mut serde_json::Map<String, Json>) -> Result<(), String> {
            if from < 2
                && let Some(v) = params.remove("size")
            {
                params.insert("radius".into(), v);
            }
            Ok(())
        }
    }

    #[test]
    fn older_manifests_migrate() {
        // An early file: the manifest says `version`, the project has no schema_version and only
        // some fields, and its node is at a version this build replaced.
        let manifest = br#"{"version": 1}"#;
        let project = br#"{
            "meta": {"name": "Old"},
            "compositions": {"c": {
                "name": "C", "width": 8, "height": 8, "fps": [24, 1], "duration": [1, 1],
                "nodes": {"blur": {"kind": "filter.blur", "version": 1, "params": {"size": {"const": 3}}}}
            }}
        }"#;
        let bytes = zip_of(&[("manifest.json", manifest), ("project.json", project)]);
        let mut registry = Registry::new();
        registry
            .register(Renamed(
                dither_graph::NodeMeta::new("filter.blur", 2, "Blur")
                    .param(dither_graph::ParamSpec::float("radius", "Radius", 1.0, 0.0, 10.0)),
            ))
            .unwrap();
        let loaded = ProjectFile::from_bytes(&bytes, &registry).unwrap();
        assert_eq!(loaded.project.schema_version, SCHEMA_VERSION);
        assert_eq!(loaded.project.meta.name, "Old");
        assert!(loaded.project.settings.color_management);
        let node = &loaded.project.compositions["c"].nodes["blur"];
        assert_eq!(node.version, 2);
        assert_eq!(
            node.params.get("radius"),
            Some(&dither_graph::ParamValue::Const(Json::from(3)))
        );
        // `dither_graph::doc::migrate` keeps parameters a migration removed (`size` here); that is
        // dither-graph's to change, so this test does not depend on it either way.
        // No manifest at all reads too.
        let bare = zip_of(&[("project.json", project)]);
        assert!(ProjectFile::from_bytes(&bare, &registry).is_ok());
        // A newer file does not.
        let newer = zip_of(&[
            ("manifest.json", br#"{"schema_version": 999}"#),
            ("project.json", project),
        ]);
        assert!(matches!(
            ProjectFile::from_bytes(&newer, &registry),
            Err(Error::Migrate(MigrateError::TooNew(999)))
        ));
        let other = zip_of(&[("manifest.json", br#"{"format": "other"}"#), ("project.json", project)]);
        assert!(ProjectFile::from_bytes(&other, &registry).is_err());
    }

    #[test]
    fn hostile_archives_are_refused() {
        let project = serde_json::to_vec(&Project::default()).unwrap();
        for name in [
            "../evil.json",
            "/abs.json",
            "assets/../../x",
            "a\\b",
            "c:/x",
            "a//b",
            "./x",
        ] {
            let bytes = zip_of(&[("project.json", &project), (name, b"x")]);
            assert!(
                matches!(
                    ProjectFile::from_bytes(&bytes, &Registry::new()),
                    Err(Error::Invalid(_))
                ),
                "{name}"
            );
        }
        // An asset that does not match its name.
        let fake = format!("assets/{}.png", content_hash(b"real"));
        let bytes = zip_of(&[("project.json", &project), (&fake, b"fake")]);
        assert!(ProjectFile::from_bytes(&bytes, &Registry::new()).is_err());
        // Too many entries.
        let many: Vec<(String, Vec<u8>)> = (0..=MAX_ENTRIES).map(|i| (format!("x/{i}"), Vec::new())).collect();
        let refs: Vec<(&str, &[u8])> = many.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
        assert!(matches!(
            ProjectFile::from_bytes(&zip_of(&refs), &Registry::new()),
            Err(Error::Limit(_))
        ));
        // Truncated and not-a-zip.
        let good = sample().to_bytes().unwrap();
        for cut in [0, 10, good.len() / 2, good.len() - 1] {
            assert!(
                ProjectFile::from_bytes(&good[..cut], &Registry::new()).is_err(),
                "{cut}"
            );
        }
        // A project.json that unpacks past the JSON limit (a small zip bomb).
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(
            "project.json",
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
        let block = vec![b' '; 1 << 20];
        for _ in 0..=(MAX_JSON >> 20) {
            zip.write_all(&block).unwrap();
        }
        let bomb = zip.finish().unwrap().into_inner();
        assert!(bomb.len() < 2 << 20);
        assert!(matches!(
            ProjectFile::from_bytes(&bomb, &Registry::new()),
            Err(Error::Limit(_))
        ));
    }

    #[test]
    fn missing_embedded_assets_are_reported() {
        let file = sample();
        let mut light = file.clone();
        light.assets.clear();
        let bytes = light.write(false).unwrap();
        let loaded = ProjectFile::from_bytes(&bytes, &Registry::new()).unwrap();
        assert_eq!(loaded.missing, ["edits", "photo"]);
        assert_eq!(loaded.project, file.project);
        assert!(light.to_bytes().is_err(), "saving without the data would lose it");
    }

    #[cfg(feature = "native")]
    #[test]
    fn atomic_saves_replace_whole_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.dither");
        let file = sample();
        save_project(&path, &file).unwrap();
        save_project(&path, &file).unwrap();
        assert_eq!(open_project(&path, &Registry::new()).unwrap(), file);
        let leftovers: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(leftovers.len(), 1, "no temporary files left");
    }

    #[cfg(feature = "native")]
    use std::fs;

    #[cfg(feature = "native")]
    #[test]
    fn journal_rotates_and_recovers() {
        let dir = tempfile::tempdir().unwrap();
        let journal = Journal::open(dir.path().join("autosave"), 3).unwrap();
        assert!(journal.recover(&Registry::new()).unwrap().is_none());
        let mut file = sample();
        for i in 0..5 {
            file.project.settings.seed = i;
            if i == 3 {
                // An asset that only older snapshots used goes once they rotate out.
                file.project.assets.remove("edits");
            }
            journal.snapshot(&file).unwrap();
        }
        let snapshots = journal.snapshots().unwrap();
        assert_eq!(snapshots.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [3, 4, 5]);
        let stored = fs::read_dir(journal.dir().join("assets")).unwrap().count();
        assert_eq!(stored, 2, "photo, and edits still used by snapshot 3");
        journal.snapshot(&file).unwrap();
        assert_eq!(fs::read_dir(journal.dir().join("assets")).unwrap().count(), 1);
        let (path, recovered) = journal.recover(&Registry::new()).unwrap().unwrap();
        assert!(path.ends_with("snapshot-00000006.dither"));
        assert_eq!(recovered.missing, Vec::<String>::new());
        assert_eq!(recovered.project, file.project);
        assert_eq!(recovered.asset_bytes("photo"), file.asset_bytes("photo"));
        // A damaged newest snapshot falls back to the one before.
        fs::write(&path, b"garbage").unwrap();
        let (older, _) = journal.recover(&Registry::new()).unwrap().unwrap();
        assert!(older.ends_with("snapshot-00000005.dither"));
        journal.clear().unwrap();
        assert!(journal.snapshots().unwrap().is_empty());
    }

    #[cfg(feature = "native")]
    #[test]
    fn relink_finds_moved_files_by_hash() {
        let root = tempfile::tempdir().unwrap();
        let project_dir = root.path().join("project");
        fs::create_dir_all(project_dir.join("sub/deeper")).unwrap();
        fs::create_dir_all(root.path().join("elsewhere")).unwrap();
        fs::create_dir_all(project_dir.join("media")).unwrap();
        let link = |hash: &[u8], path: &str| Asset {
            kind: AssetKind::Image,
            name: path.rsplit('/').next().unwrap().into(),
            hash: content_hash(hash),
            source: AssetSource::Linked { path: path.into() },
            meta: Json::Null,
        };
        let mut project = Project::default();
        project.assets.insert("kept".into(), link(b"kept", "media/kept.png"));
        project
            .assets
            .insert("inside".into(), link(b"inside", "media/inside.png"));
        project
            .assets
            .insert("outside".into(), link(b"outside", "media/outside.png"));
        project.assets.insert("gone".into(), link(b"gone", "media/gone.png"));
        fs::write(project_dir.join("media/kept.png"), b"kept").unwrap();
        fs::write(project_dir.join("sub/deeper/renamed.png"), b"inside").unwrap();
        fs::write(root.path().join("elsewhere/outside.png"), b"outside").unwrap();
        // Same name, other contents: not a match.
        fs::write(project_dir.join("sub/gone.png"), b"not it").unwrap();
        let report = relink(&mut project, &project_dir, &RelinkOptions::default()).unwrap();
        assert!(report.contains(&Relinked::InPlace { id: "kept".into() }));
        assert!(report.contains(&Relinked::Moved {
            id: "inside".into(),
            from: "media/inside.png".into(),
            to: "sub/deeper/renamed.png".into(),
        }));
        assert!(report.contains(&Relinked::Missing { id: "gone".into() }));
        let AssetSource::Linked { path } = &project.assets["outside"].source else {
            panic!("linked")
        };
        let expected = root.path().canonicalize().unwrap().join("elsewhere/outside.png");
        assert_eq!(Path::new(path), expected);
        // Running again finds everything in place.
        let again = relink(&mut project, &project_dir, &RelinkOptions::default()).unwrap();
        assert_eq!(
            again.iter().filter(|r| matches!(r, Relinked::InPlace { .. })).count(),
            3
        );
    }

    #[cfg(feature = "native")]
    use std::path::Path;
}
