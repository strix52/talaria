//! Clipboard history: what was copied, kept so it can be pasted again.
//!
//! Off until the user turns it on (`clipboard_history_enabled`). While off
//! there is no thread and no listener. While on, one thread sleeps until
//! Windows reports a copy, and a second one decodes and stores it.
//!
//! Text lives in the app's database. An image lives as files in
//! `<data dir>/clipboard`, named by the hash of its pixels, with the database
//! holding the row. Nothing here is encrypted, so whatever an app marks as
//! private is never read, and everything expires.

use std::collections::HashSet;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageDecoder, ImageFormat, RgbaImage};
use look_storage::{CLIPBOARD_KIND_IMAGE, ClipboardEntry, MAX_CLIPBOARD_IMAGE_ROWS, SqliteStore};
use sha2::{Digest, Sha256};

use crate::host::LauncherWindow;
use crate::platform::windows::clip_watch::{self, Captured, RawClip, Watch};

pub const ENABLED_KEY: &str = "clipboard_history_enabled";
pub const KEEP_DAYS: u64 = 30;

const SECONDS_PER_DAY: u64 = 24 * 60 * 60;
/// Every image file together, thumbnails included. Oldest go first.
const MAX_IMAGE_BYTES: u64 = 200 * 1024 * 1024;
/// Past this a picture is a document, not a screenshot.
const MAX_PIXELS: u64 = 40_000_000;
/// The longest side of the small copy a row shows and of the one the preview
/// pane shows. Loading the original for either would cost tens of megabytes.
const THUMB_SIDE: u32 = 192;
const PREVIEW_SIDE: u32 = 1_000;
const HASH_CHARS: usize = 32;
/// A clip can only expire while nothing is being copied, so look now and then.
const SWEEP_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

static STORE: Mutex<Option<SqliteStore>> = Mutex::new(None);
static WATCH: Mutex<Option<Watch>> = Mutex::new(None);
static STARTED: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipKind {
    Text,
    Image,
}

/// One row of the history. `text` is an excerpt for a long clip.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub id: i64,
    pub kind: ClipKind,
    pub text: String,
    pub app: Option<String>,
    pub copied_at_unix_s: i64,
    hash: String,
}

impl Clip {
    fn new(entry: ClipboardEntry) -> Self {
        Self {
            id: entry.id,
            kind: if entry.kind == CLIPBOARD_KIND_IMAGE {
                ClipKind::Image
            } else {
                ClipKind::Text
            },
            text: entry.content,
            app: entry.app_bundle_id,
            copied_at_unix_s: entry.copied_at_unix_s,
            hash: entry.content_hash,
        }
    }

    pub fn thumb(&self) -> PathBuf {
        ImageFiles::new(&image_dir(), &self.hash).thumb
    }

    pub fn preview(&self) -> PathBuf {
        ImageFiles::new(&image_dir(), &self.hash).preview
    }
}

/// How images go out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImagesAs {
    /// All in one paste, as files. Chat apps, mail and folders take this.
    Files,
    /// One paste each, as pictures, for editors that will not take a file.
    Pictures,
}

/// One paste. Several clips can share one.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Text(String),
    Files(Vec<PathBuf>),
    Picture(PathBuf),
}

/// Call once, when the app is up. Forgets what has expired even while the
/// feature is off, because turning it off must not keep old clips for ever.
pub fn start() {
    STARTED.store(true, Ordering::Release);
    std::thread::spawn(|| {
        if image_dir().exists() || enabled() {
            sweep();
        }
        apply_config();
    });
}

/// Starts or stops listening to match the config file.
pub fn apply_config() {
    // Tests and command-line runs write config too, and must not listen.
    if !STARTED.load(Ordering::Acquire) {
        return;
    }
    let mut watch = lock(&WATCH);
    match (enabled(), watch.is_some()) {
        (true, false) => match listen() {
            Ok(started) => *watch = Some(started),
            Err(e) => eprintln!("[clipboard history] {e}"),
        },
        (false, true) => *watch = None,
        _ => {}
    }
    changed();
}

pub fn enabled() -> bool {
    crate::config::flag(ENABLED_KEY).unwrap_or(false)
}

pub fn set_enabled(on: bool) -> Result<(), String> {
    crate::config::set_config(vec![crate::config::ConfigUpdate {
        key: ENABLED_KEY.into(),
        value: on.to_string(),
    }])
}

/// Paused until resumed or until Talaria restarts.
pub fn paused() -> bool {
    PAUSED.load(Ordering::Relaxed)
}

pub fn set_paused(paused: bool) {
    PAUSED.store(paused, Ordering::Relaxed);
    changed();
}

/// Moves whenever the list may have. Cheap enough to poll.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

pub fn list(query: &str, limit: usize) -> Result<Vec<Clip>, String> {
    with_store(|store| {
        let entries = store.recent_clipboard_entries(query, limit)?;
        Ok(entries.into_iter().map(Clip::new).collect())
    })
}

pub fn delete(ids: &[i64]) -> Result<(), String> {
    with_store(|store| {
        for id in ids {
            store.delete_clipboard_entry(*id)?;
        }
        sweep_files(store, &image_dir())
    })?;
    changed();
    Ok(())
}

pub fn clear() -> Result<(), String> {
    with_store(|store| {
        store.clear_clipboard_entries()?;
        sweep_files(store, &image_dir())
    })?;
    changed();
    Ok(())
}

/// The pastes that put `ids` into an app, in the order they were copied.
pub fn steps(ids: &[i64], images: ImagesAs) -> Result<Vec<Step>, String> {
    // Ids only grow, and a re-copy takes a new one, so id order is copy order.
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    let clips = with_store(|store| {
        let mut clips = Vec::new();
        for id in &ids {
            clips.extend(store.clipboard_entry(*id)?.map(Clip::new));
        }
        Ok(clips)
    })?;
    if clips.is_empty() {
        return Err("That clip is no longer in the history.".into());
    }
    let dir = image_dir();
    let steps = plan(&clips, images, &dir);
    let missing = steps.iter().any(|step| match step {
        Step::Text(_) => false,
        Step::Files(paths) => paths.iter().any(|path| !path.exists()),
        Step::Picture(path) => !path.exists(),
    });
    if missing {
        return Err("The image file for that clip is missing.".into());
    }
    Ok(steps)
}

/// Neighbours of one kind share a paste, so a run of screenshots lands at once.
fn plan(clips: &[Clip], images: ImagesAs, dir: &Path) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for clip in clips {
        match (clip.kind, images, steps.last_mut()) {
            (ClipKind::Text, _, Some(Step::Text(text))) => {
                text.push('\n');
                text.push_str(&clip.text);
            }
            (ClipKind::Text, _, _) => steps.push(Step::Text(clip.text.clone())),
            (ClipKind::Image, ImagesAs::Files, last) => {
                let path = ImageFiles::new(dir, &clip.hash).full;
                match last {
                    Some(Step::Files(paths)) => paths.push(path),
                    _ => steps.push(Step::Files(vec![path])),
                }
            }
            (ClipKind::Image, ImagesAs::Pictures, _) => {
                steps.push(Step::Picture(ImageFiles::new(dir, &clip.hash).full));
            }
        }
    }
    steps
}

/// Puts one step on the clipboard.
pub fn place(step: &Step) -> Result<(), String> {
    match step {
        Step::Text(text) => clip_watch::write_text(text),
        Step::Files(paths) => {
            let paths: Vec<String> = paths
                .iter()
                .map(|path| path.to_string_lossy().replace('/', "\\"))
                .collect();
            clip_watch::write_files(&paths)
        }
        Step::Picture(path) => {
            let png = std::fs::read(path).map_err(|e| format!("Could not read the image: {e}"))?;
            let pixels = decode_png(&png)?;
            clip_watch::write_picture(&png, &encode_dib(&pixels))
        }
    }
}

/// Hides the launcher and pastes. The first step must already be placed: that
/// is the part that can fail while there is still a window to say so.
pub fn paste(window: Arc<dyn LauncherWindow>, steps: Vec<Step>) {
    crate::paste::paste_in_turn(window, steps.len(), move |index| place(&steps[index]));
}

fn listen() -> Result<Watch, String> {
    // The two threads end together: stopping the watch drops the sender.
    let (sender, receiver) = std::sync::mpsc::channel();
    let watch = clip_watch::watch(|| !paused(), sender)?;
    std::thread::Builder::new()
        .name("clipboard-store".into())
        .spawn(move || store_clips(receiver))
        .map_err(|e| format!("clipboard thread failed: {e}"))?;
    Ok(watch)
}

fn store_clips(receiver: Receiver<Captured>) {
    loop {
        match receiver.recv_timeout(SWEEP_EVERY) {
            Ok(captured) => {
                if let Err(e) = record(captured) {
                    // Never the content: this line can end up in a log.
                    eprintln!("[clipboard history] a clip was not kept: {e}");
                }
                changed();
            }
            Err(RecvTimeoutError::Timeout) => sweep(),
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn record(captured: Captured) -> Result<(), String> {
    let app = captured.app.as_deref();
    let (pixels, png) = match captured.clip {
        RawClip::Text(text) => {
            return with_store(|store| {
                store.record_clipboard_entry(&text, app)?;
                Ok(())
            });
        }
        RawClip::Png(bytes) => (decode_png(&bytes)?, Some(bytes)),
        RawClip::Dib(bytes) => (decode_dib(&bytes)?, None),
    };
    let label = format!("Image {} × {}", pixels.width(), pixels.height());
    let hash = pixel_hash(&pixels);
    let dir = image_dir();
    let files = ImageFiles::new(&dir, &hash);
    let encoded = if files.all_exist() {
        None
    } else {
        Some(EncodedImage::new(pixels, png)?)
    };
    with_store(|store| {
        // Files and row under one lock, or a sweep between the two would take
        // the files for leftovers.
        if let Some(encoded) = &encoded {
            encoded.write(&dir, &files)?;
        }
        store.record_clipboard_image(&label, &hash, app)?;
        trim_images(store, &dir, MAX_IMAGE_BYTES)?;
        sweep_files(store, &dir)
    })
}

struct ImageFiles {
    full: PathBuf,
    preview: PathBuf,
    thumb: PathBuf,
}

impl ImageFiles {
    fn new(dir: &Path, hash: &str) -> Self {
        Self {
            full: dir.join(format!("{hash}.png")),
            preview: dir.join(format!("{hash}.preview.png")),
            thumb: dir.join(format!("{hash}.thumb.png")),
        }
    }

    fn all(&self) -> [&PathBuf; 3] {
        [&self.full, &self.preview, &self.thumb]
    }

    fn all_exist(&self) -> bool {
        self.all().iter().all(|path| path.exists())
    }

    fn bytes(&self) -> u64 {
        self.all()
            .iter()
            .filter_map(|path| std::fs::metadata(path).ok())
            .map(|meta| meta.len())
            .sum()
    }
}

struct EncodedImage {
    full: Vec<u8>,
    preview: Vec<u8>,
    thumb: Vec<u8>,
}

impl EncodedImage {
    /// `png` is the copied file itself, kept as it came when there was one.
    fn new(pixels: RgbaImage, png: Option<Vec<u8>>) -> Result<Self, String> {
        let pixels = DynamicImage::ImageRgba8(pixels);
        let full = match png {
            Some(png) => png,
            None => encode_png(&DynamicImage::ImageRgb8(pixels.to_rgb8()))?,
        };
        Ok(Self {
            full,
            preview: encode_png(&shrink(&pixels, PREVIEW_SIDE))?,
            thumb: encode_png(&shrink(&pixels, THUMB_SIDE))?,
        })
    }

    fn write(&self, dir: &Path, files: &ImageFiles) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        std::fs::write(&files.full, &self.full)?;
        std::fs::write(&files.preview, &self.preview)?;
        std::fs::write(&files.thumb, &self.thumb)
    }
}

/// `thumbnail` would also enlarge a small picture.
fn shrink(pixels: &DynamicImage, side: u32) -> DynamicImage {
    if pixels.width() <= side && pixels.height() <= side {
        return pixels.clone();
    }
    pixels.thumbnail(side, side)
}

fn encode_png(pixels: &DynamicImage) -> Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::new());
    pixels
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|e| format!("the image could not be saved: {e}"))?;
    Ok(out.into_inner())
}

fn decode_png(bytes: &[u8]) -> Result<RgbaImage, String> {
    decode(image::codecs::png::PngDecoder::new(Cursor::new(bytes)))
}

fn decode_dib(bytes: &[u8]) -> Result<RgbaImage, String> {
    let mut pixels = decode(image::codecs::bmp::BmpDecoder::new_without_file_header(
        Cursor::new(bytes),
    ))?;
    // Most apps leave the fourth byte at 0 and mean "opaque", not "invisible".
    // The saved file drops alpha, so the hash must too.
    for pixel in pixels.pixels_mut() {
        pixel.0[3] = u8::MAX;
    }
    Ok(pixels)
}

fn decode(decoder: image::ImageResult<impl ImageDecoder>) -> Result<RgbaImage, String> {
    let unreadable = |e| format!("the image could not be read: {e}");
    let decoder = decoder.map_err(unreadable)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!("the image is too large ({width} × {height})"));
    }
    Ok(DynamicImage::from_decoder(decoder)
        .map_err(unreadable)?
        .into_rgba8())
}

/// A 32-bit bottom-up bitmap, the one layout every reader of `CF_DIB` knows.
fn encode_dib(pixels: &RgbaImage) -> Vec<u8> {
    const HEADER: u32 = 40;
    let (width, height) = pixels.dimensions();
    let row = width as usize * 4;
    let mut out = Vec::with_capacity(HEADER as usize + row * height as usize);
    out.extend(HEADER.to_le_bytes());
    out.extend((width as i32).to_le_bytes());
    out.extend((height as i32).to_le_bytes());
    out.extend(1u16.to_le_bytes()); // planes
    out.extend(32u16.to_le_bytes()); // bits per pixel
    out.extend(0u32.to_le_bytes()); // BI_RGB
    out.extend(((row * height as usize) as u32).to_le_bytes());
    out.extend([0u8; 16]); // resolution and palette: unused
    for line in pixels.as_raw().chunks_exact(row.max(4)).rev() {
        for pixel in line.as_chunks::<4>().0 {
            out.extend([pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    out
}

/// Names a picture by what it shows, so the same one copied as PNG and as a
/// bitmap is still one clip.
fn pixel_hash(pixels: &RgbaImage) -> String {
    let mut hasher = Sha256::new();
    hasher.update(pixels.width().to_le_bytes());
    hasher.update(pixels.height().to_le_bytes());
    hasher.update(pixels.as_raw());
    let mut hex: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    hex.truncate(HASH_CHARS);
    hex
}

/// Drops the oldest images until the rest fit in `max` bytes. The newest one
/// always stays.
fn trim_images(store: &SqliteStore, dir: &Path, max: u64) -> Result<(), StoreError> {
    let images = store.clipboard_entries(CLIPBOARD_KIND_IMAGE, "", MAX_CLIPBOARD_IMAGE_ROWS)?;
    let mut total = 0;
    for (index, image) in images.iter().enumerate() {
        total += ImageFiles::new(dir, &image.content_hash).bytes();
        if index > 0 && total > max {
            store.delete_clipboard_entry(image.id)?;
        }
    }
    Ok(())
}

/// Deletes every image file no row names.
fn sweep_files(store: &SqliteStore, dir: &Path) -> Result<(), StoreError> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(()); // no image was ever kept
    };
    let kept: HashSet<String> = store.clipboard_image_hashes()?.into_iter().collect();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let hash = name.split('.').next().unwrap_or_default();
        // Only names this module could have made. The folder is the user's too.
        let ours = name.ends_with(".png")
            && hash.len() == HASH_CHARS
            && hash.bytes().all(|byte| byte.is_ascii_hexdigit());
        if ours && !kept.contains(hash) {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

fn sweep() {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let oldest = now.saturating_sub(KEEP_DAYS * SECONDS_PER_DAY) as i64;
    let swept = with_store(|store| {
        store.expire_clipboard_entries(oldest)?;
        sweep_files(store, &image_dir())
    });
    if let Err(e) = swept {
        eprintln!("[clipboard history] old clips were not removed: {e}");
    }
    changed();
}

fn image_dir() -> PathBuf {
    crate::startup::data_dir().join("clipboard")
}

type StoreError = Box<dyn std::error::Error>;

/// One connection for the whole feature, opened on first use.
fn with_store<T>(work: impl FnOnce(&SqliteStore) -> Result<T, StoreError>) -> Result<T, String> {
    let mut slot = lock(&STORE);
    if slot.is_none() {
        let store = SqliteStore::open(crate::state::default_db_path())
            .map_err(|e| format!("Clipboard history could not be opened: {e}"))?;
        store
            .overwrite_deleted_content()
            .map_err(|e| e.to_string())?;
        *slot = Some(store);
    }
    let store = slot.as_ref().ok_or("Clipboard history is not open")?;
    work(store).map_err(|e| e.to_string())
}

fn changed() {
    GENERATION.fetch_add(1, Ordering::Release);
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(id: i64, kind: ClipKind, text: &str) -> Clip {
        Clip {
            id,
            kind,
            text: text.into(),
            app: None,
            copied_at_unix_s: 0,
            hash: format!("h{id}"),
        }
    }

    fn picture(width: u32, height: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([(x * 7) as u8, (y * 11) as u8, 90, 255])
        })
    }

    #[test]
    fn a_run_of_screenshots_is_one_paste() {
        let clips = [
            clip(1, ClipKind::Image, ""),
            clip(2, ClipKind::Image, ""),
            clip(3, ClipKind::Text, "a"),
            clip(4, ClipKind::Text, "b"),
            clip(5, ClipKind::Image, ""),
        ];
        let dir = Path::new("d");
        let file = |n: &str| dir.join(format!("{n}.png"));
        assert_eq!(
            plan(&clips, ImagesAs::Files, dir),
            [
                Step::Files(vec![file("h1"), file("h2")]),
                Step::Text("a\nb".into()),
                Step::Files(vec![file("h5")]),
            ]
        );
        assert_eq!(
            plan(&clips, ImagesAs::Pictures, dir),
            [
                Step::Picture(file("h1")),
                Step::Picture(file("h2")),
                Step::Text("a\nb".into()),
                Step::Picture(file("h5")),
            ]
        );
    }

    /// The same screenshot, offered as a bitmap and as a PNG, is one clip.
    #[test]
    fn a_picture_survives_both_encodings_with_one_hash() {
        // An odd width, so that a padding mistake would show.
        let original = picture(13, 7);
        let from_dib = decode_dib(&encode_dib(&original)).unwrap();
        assert_eq!(from_dib, original);
        let png = encode_png(&DynamicImage::ImageRgba8(original.clone())).unwrap();
        let from_png = decode_png(&png).unwrap();
        assert_eq!(pixel_hash(&from_png), pixel_hash(&from_dib));
        assert_ne!(pixel_hash(&picture(7, 13)), pixel_hash(&original));
    }

    #[test]
    fn a_bitmap_with_empty_alpha_is_opaque() {
        let mut dib = encode_dib(&picture(2, 2));
        for pixel in dib[40..].as_chunks_mut::<4>().0 {
            pixel[3] = 0;
        }
        assert_eq!(decode_dib(&dib).unwrap(), picture(2, 2));
    }

    #[test]
    fn damaged_and_oversized_images_are_refused() {
        assert!(decode_png(b"not a png").is_err());
        assert!(decode_dib(&[0; 12]).is_err());
        // Only the header claims the size: no pixels are read to find out.
        let mut huge = encode_dib(&picture(1, 1));
        huge[4..8].copy_from_slice(&30_000i32.to_le_bytes());
        huge[8..12].copy_from_slice(&30_000i32.to_le_bytes());
        assert!(decode_dib(&huge).unwrap_err().contains("too large"));
    }

    #[test]
    fn thumbnails_shrink_but_never_grow() {
        let small = shrink(&DynamicImage::ImageRgba8(picture(20, 10)), THUMB_SIDE);
        assert_eq!((small.width(), small.height()), (20, 10));
        let large = shrink(&DynamicImage::ImageRgba8(picture(800, 400)), THUMB_SIDE);
        assert_eq!((large.width(), large.height()), (192, 96));
    }

    #[test]
    fn the_byte_cap_drops_the_oldest_and_its_files() {
        let dir = std::env::temp_dir().join(format!("talaria-clips-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = SqliteStore::open_in_memory().unwrap();
        let mut sizes = Vec::new();
        for side in [30, 31, 32] {
            let pixels = picture(side, side);
            let hash = pixel_hash(&pixels);
            let files = ImageFiles::new(&dir, &hash);
            EncodedImage::new(pixels, None)
                .unwrap()
                .write(&dir, &files)
                .unwrap();
            store.record_clipboard_image("Image", &hash, None).unwrap();
            sizes.push((files.bytes(), files));
        }
        let stranger = dir.join("holiday.png");
        std::fs::write(&stranger, b"mine").unwrap();

        trim_images(&store, &dir, sizes[1].0 + sizes[2].0).unwrap();
        sweep_files(&store, &dir).unwrap();
        assert!(!sizes[0].1.full.exists() && !sizes[0].1.thumb.exists());
        assert!(sizes[1].1.all_exist() && sizes[2].1.all_exist());
        assert!(stranger.exists());

        // The newest stays even when it alone is over.
        trim_images(&store, &dir, 1).unwrap();
        assert_eq!(store.clipboard_image_hashes().unwrap().len(), 1);
        store.clear_clipboard_entries().unwrap();
        sweep_files(&store, &dir).unwrap();
        assert!(!sizes[2].1.full.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
