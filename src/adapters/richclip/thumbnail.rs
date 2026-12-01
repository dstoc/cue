//! Consume only the derived PNG named by a successful `richclip thumbnail ID` reply.
use super::{item_id, valid_id};
use crate::palette::Item;
use cairo::{ImageSurface, ImageSurfaceDataOwned};
use rustix::fs::{Mode, OFlags, open, openat};
use std::{
    env,
    fs::File,
    io::Read,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

const MAX_EDGE: u32 = 256;
const MAX_PNG: u64 = 1024 * 1024;

/// Richclip can generate PNG thumbnails for these four source MIME types.
pub fn target(item: &Item) -> Option<&str> {
    let image = item.preview_details.iter().any(|format| {
        matches!(
            format.as_str(),
            "image/png" | "image/webp" | "image/jpeg" | "image/bmp"
        )
    });
    item_id(&item.id).filter(|_| image)
}

pub fn cache_root() -> Option<PathBuf> {
    if let Ok(configured) = env::var("RICHCLIP_CACHE_DIR") {
        return (!configured.is_empty()).then(|| PathBuf::from(configured));
    }
    let cache = env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(".cache")))?;
    Some(cache.join("richclip"))
}

pub fn read(cache: &Path, id: &str, reply: &[u8]) -> Option<ImageSurfaceDataOwned> {
    if !valid_id(id) {
        return None;
    }
    let name = format!("{}.png", id.to_ascii_lowercase());
    let expected = cache.join("thumbs").join(&name);
    if reply.strip_suffix(b"\n")? != expected.as_os_str().as_bytes() {
        return None;
    }
    // The user configures the cache root. Open its children relative to pinned
    // directories. A replaced symlink or FIFO must never redirect or block a read.
    let dir = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY;
    let root = open(cache, dir, Mode::empty()).ok()?;
    let thumbs = openat(root, "thumbs", dir | OFlags::NOFOLLOW, Mode::empty()).ok()?;
    let flags =
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    let file = File::from(openat(thumbs, name.as_str(), flags, Mode::empty()).ok()?);
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > MAX_PNG {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_PNG + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_PNG || !bounded_png(&bytes) {
        return None;
    }
    ImageSurface::create_from_png(&mut bytes.as_slice())
        .ok()?
        .take_data()
        .ok()
}

fn bounded_png(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") || bytes.len() < 33 {
        return false;
    }
    let size = |b: &[u8]| u32::from_be_bytes(b.try_into().expect("four-byte PNG integer"));
    if !(1..=MAX_EDGE).contains(&size(&bytes[16..20]))
        || !(1..=MAX_EDGE).contains(&size(&bytes[20..24]))
    {
        return false;
    }
    // Accept image chunks and small rendering hints. Compressed text and color
    // profiles can expand independently of pixel dimensions and are unnecessary here.
    let mut chunks = &bytes[33..];
    while chunks.len() >= 12 {
        let len = size(&chunks[..4]) as usize;
        let kind = &chunks[4..8];
        if kind == b"IEND" {
            return len == 0 && chunks.len() == 12;
        }
        if !matches!(
            kind,
            b"IDAT" | b"PLTE" | b"tRNS" | b"sRGB" | b"gAMA" | b"cHRM" | b"pHYs" | b"bKGD"
        ) {
            return false;
        }
        let Some(rest) = len.checked_add(12).and_then(|n| chunks.get(n..)) else {
            return false;
        };
        chunks = rest;
    }
    false
}
