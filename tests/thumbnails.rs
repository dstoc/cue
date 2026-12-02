use cairo::{Context, Format, ImageSurface};
use cue::{
    adapters::richclip::{list, thumbnail},
    palette::Palette,
    render,
};
use rustix::fs::{CWD, Mode, mkfifoat};
use std::{
    env, fs,
    os::unix::fs::{DirBuilderExt, symlink},
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const ID: &str = "77c23722-a33b-435f-bbc5-000000000001";

struct Cache(PathBuf);

impl Cache {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = env::temp_dir().join(format!("cue-thumb-{}-{nonce}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        fs::create_dir(root.join("thumbs")).unwrap();
        Self(root)
    }

    fn png(&self) -> PathBuf {
        self.0.join("thumbs").join(format!("{ID}.png"))
    }

    fn read(&self) -> Option<ImageSurface> {
        let path = format!("{}\n", self.png().display());
        thumbnail::read(&self.0, ID, path.as_bytes()).map(|image| image.into_inner())
    }
}

impl Drop for Cache {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn png(w: i32, h: i32) -> Vec<u8> {
    let image = ImageSurface::create(Format::ARgb32, w, h).unwrap();
    let context = Context::new(&image).unwrap();
    context.set_source_rgb(1.0, 0.0, 1.0);
    context.paint().unwrap();
    let mut data = vec![];
    image.write_to_png(&mut data).unwrap();
    data
}

#[test]
fn only_supported_formats_on_real_clipboard_items_can_request_a_thumbnail() {
    for (mime, eligible) in [
        ("image/png", true),
        ("image/webp", true),
        ("image/jpeg", true),
        ("image/bmp", true),
        ("image/tiff", false),
        ("text/plain", false),
    ] {
        let rows = serde_json::json!([{"id":ID, "label":null, "formats":[{"mime":mime}],
                                      "thumbnail":"/not-a-preview"}]);
        let items = list(Some(0), &serde_json::to_vec(&rows).unwrap()).unwrap();
        assert_eq!(thumbnail::target(&items[0]), eligible.then_some(ID));
        assert_eq!(thumbnail::target(&items[1]), None, "scope shortcut");
    }
    assert!(render::has_thumbnail_space(600, 240));
    assert!(!render::has_thumbnail_space(599, 464));
    assert!(!render::has_thumbnail_space(840, 239));
}

#[test]
fn reads_only_the_named_regular_thumbnail_inside_the_producer_cache() {
    let cache = Cache::new();
    let bytes = png(42, 21);
    fs::write(cache.png(), &bytes).unwrap();
    assert_eq!(cache.read().unwrap().width(), 42);
    for stdout in [
        b"".as_slice(),
        b"other\n",
        b"/tmp/other.png\n",
        b"two\nlines\n",
    ] {
        assert!(thumbnail::read(&cache.0, ID, stdout).is_none());
    }
    let reply = format!("{}\n", cache.png().display());
    assert!(thumbnail::read(&cache.0, "../wrong", reply.as_bytes()).is_none());
    let other = cache.0.join("outside.png");
    fs::rename(cache.png(), &other).unwrap();
    symlink(&other, cache.png()).unwrap();
    assert!(cache.read().is_none(), "file symlink");
    fs::remove_file(cache.png()).unwrap();
    fs::hard_link(&other, cache.png()).unwrap();
    assert!(cache.read().is_none(), "file with another link");
    fs::remove_file(cache.png()).unwrap();
    mkfifoat(CWD, cache.png(), Mode::RUSR | Mode::WUSR).unwrap();
    assert!(cache.read().is_none(), "FIFO without a writer");
    fs::remove_file(cache.png()).unwrap();
    fs::rename(&other, cache.png()).unwrap();
    fs::rename(cache.0.join("thumbs"), cache.0.join("elsewhere")).unwrap();
    symlink("elsewhere", cache.0.join("thumbs")).unwrap();
    assert!(cache.read().is_none(), "directory symlink");
}

#[test]
fn excessive_dimensions_files_and_compressed_ancillary_data_fall_back() {
    let cache = Cache::new();
    for data in [
        png(257, 1),
        png(1, 257),
        vec![0; 1024 * 1024 + 1],
        b"invalid PNG".to_vec(),
    ] {
        fs::write(cache.png(), data).unwrap();
        assert!(cache.read().is_none());
    }
    let mut text = png(32, 32);
    // Valid, empty compressed text chunk with its CRC. Cairo does not need text.
    text.splice(
        33..33,
        [
            0, 0, 0, 11, b'z', b'T', b'X', b't', b'x', 0, 0, 120, 156, 3, 0, 0, 0, 0, 1, 30, 77,
            217, 175,
        ],
    );
    ImageSurface::create_from_png(&mut text.as_slice())
        .expect("valid PNG with compressed metadata");
    fs::write(cache.png(), text).unwrap();
    assert!(cache.read().is_none());
    fs::write(cache.png(), png(256, 256)).unwrap();
    assert_eq!(cache.read().unwrap().height(), 256);
}

#[test]
fn actual_png_draws_below_mime_details_at_both_scales_and_disappears_in_compact_mode() {
    let cache = Cache::new();
    fs::write(cache.png(), png(256, 128)).unwrap();
    let image = cache.read().unwrap();
    let mut palette = Palette::empty();
    let rows =
        serde_json::json!([{"id":ID,"label":"Synthetic image","formats":[{"mime":"image/png"}]}]);
    let mut items = list(Some(0), &serde_json::to_vec(&rows).unwrap()).unwrap();
    for item in &mut items {
        item.icon = cue::palette::Icon::Clipboard;
    }
    let ticket = palette.start_snapshot("clipboard");
    palette.finish_snapshot(ticket, Ok(items));
    for (width, height, scale, show_image) in [
        (840, 464, 1., true),
        (700, 240, 1.25, true),
        (360, 230, 1., false),
        (840, 464, 1., false),
    ] {
        let mut frame = ImageSurface::create(
            Format::ARgb32,
            (width as f64 * scale) as i32,
            (height as f64 * scale) as i32,
        )
        .unwrap();
        let ctx = Context::new(&frame).unwrap();
        ctx.scale(scale, scale);
        palette.set_capacity(render::visible_capacity(height));
        let preview = if width == 840 && !show_image {
            None
        } else {
            Some(&image)
        };
        render::draw_with_thumbnail(&ctx, &palette, width, height, Duration::ZERO, preview)
            .unwrap();
        drop(ctx);
        if let Some(dir) = env::var_os("CUE_SCREENSHOT_DIR") {
            let dir = PathBuf::from(dir);
            fs::create_dir_all(&dir).unwrap();
            frame
                .write_to_png(
                    &mut fs::File::create(
                        dir.join(format!("richclip-thumbnail-{width}-{show_image}.png")),
                    )
                    .unwrap(),
                )
                .unwrap();
        }
        let mut bounds = None;
        let stride = frame.stride() as usize;
        for (y, row) in frame.data().unwrap().chunks_exact(stride).enumerate() {
            for (x, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
                if u32::from_ne_bytes(*pixel) == 0xffff00ff {
                    let (left, top, right, bottom) = bounds.get_or_insert((x, y, x, y));
                    *left = (*left).min(x);
                    *right = (*right).max(x);
                    *top = (*top).min(y);
                    *bottom = (*bottom).max(y);
                }
            }
        }
        if show_image {
            let (left, top, right, bottom) = bounds.unwrap();
            assert!(left as f64 >= (f64::from(width) * 0.56 + 23.) * scale);
            assert!(
                top as f64 >= 139. * scale && (bottom as f64) < (f64::from(height) - 46.) * scale
            );
            assert!((right - left).abs_diff(2 * (bottom - top)) <= 3);
        } else {
            assert!(bounds.is_none());
        }
    }
}

#[test]
fn loaded_thumbnail_uses_the_title_once_and_keeps_other_mime_types() {
    let preview = ImageSurface::create_from_png(&mut png(42, 21).as_slice()).unwrap();
    let draw = |formats: &[&str], loaded: bool| {
        let rows = serde_json::json!([{
            "id": ID, "label": "image/png",
            "formats": formats.iter().map(|mime| serde_json::json!({"mime": mime})).collect::<Vec<_>>()
        }]);
        let mut palette = Palette::empty();
        let ticket = palette.start_snapshot("clipboard");
        palette.finish_snapshot(
            ticket,
            Ok(list(Some(0), &serde_json::to_vec(&rows).unwrap()).unwrap()),
        );
        let frame = ImageSurface::create(Format::ARgb32, 840, 464).unwrap();
        let ctx = Context::new(&frame).unwrap();
        render::draw_with_thumbnail(
            &ctx,
            &palette,
            840,
            464,
            Duration::ZERO,
            loaded.then_some(&preview),
        )
        .unwrap();
        drop(ctx);
        frame.take_data().unwrap().to_vec()
    };
    let both = ["image/png", "image/tiff"];
    assert!(
        draw(&both, true) == draw(&["image/tiff"], true),
        "duplicate title took a line"
    );
    assert!(
        draw(&both, true) != draw(&[], true),
        "the other MIME type disappeared"
    );
    assert!(
        draw(&both, false) != draw(&["image/tiff"], false),
        "fallback lost a format"
    );
}
