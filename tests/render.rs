use cairo::{Context, Format, ImageSurface};
use cue::{palette::Palette, render};
use std::{env, fs, path::PathBuf};

struct Frame {
    pixels: Vec<u8>,
    stride: usize,
    scale: f64,
}

impl Frame {
    fn draw(palette: &mut Palette, width: u32, height: u32, scale: f64, name: &str) -> Self {
        let mut surface = ImageSurface::create(
            Format::ARgb32,
            (f64::from(width) * scale).ceil() as i32,
            (f64::from(height) * scale).ceil() as i32,
        )
        .unwrap();
        let ctx = Context::new(&surface).unwrap();
        ctx.scale(scale, scale);
        palette.set_capacity(render::visible_capacity(height));
        render::draw(&ctx, palette, width, height).unwrap();
        drop(ctx);
        if let Some(dir) = env::var_os("CUE_SCREENSHOT_DIR") {
            let path = PathBuf::from(dir);
            fs::create_dir_all(&path).unwrap();
            let mut file = fs::File::create(path.join(format!("{name}.png"))).unwrap();
            surface.write_to_png(&mut file).unwrap();
        }
        let stride = surface.stride() as usize;
        Self {
            pixels: surface.data().unwrap().to_vec(),
            stride,
            scale,
        }
    }

    fn pixel(&self, x: u32, y: u32) -> u32 {
        let x = (f64::from(x) * self.scale) as usize;
        let y = (f64::from(y) * self.scale) as usize;
        let start = y * self.stride + x * 4;
        u32::from_ne_bytes(self.pixels[start..start + 4].try_into().unwrap())
    }
}

#[test]
fn split_pane_selection_and_pointer_targets_at_fractional_scale() {
    let (width, height) = (840, 464);
    let mut palette = Palette::sample();
    for (scale, name) in [(1.0, "dark-paper"), (1.25, "dark-paper-125")] {
        let frame = Frame::draw(&mut palette, width, height, scale, name);
        assert_eq!(frame.pixel(0, 0), 0, "rounded corner should be transparent");
        assert_eq!(frame.pixel(200, 96), 0xff455740, "selected row");
        assert_eq!(frame.pixel(200, 144), 0xff242620, "second row");
        assert_eq!(frame.pixel(600, 300), 0xff20221d, "preview background");
        assert_eq!(render::row_at(width, height, 200.0, 96.0), Some(0));
        assert_eq!(render::row_at(width, height, 200.0, 144.0), Some(1));
        for (x, y) in [(200.0, 50.0), (600.0, 144.0), (200.0, 462.0)] {
            assert_eq!(render::row_at(width, height, x, y), None);
        }
    }
}

#[test]
fn long_titles_stay_inside_the_list_and_preview() {
    let mut palette = Palette::new(vec!["An unusually long item title\0 ".repeat(12)]);
    let frame = Frame::draw(&mut palette, 700, 300, 1.25, "long-title-125");
    // The gutter between the row label and preview must stay clear, even at glyph height.
    for y in 82..112 {
        assert_eq!(frame.pixel(387, y), 0xff242620);
        assert_eq!(frame.pixel(399, y), 0xff20221d);
    }
    for y in 125..150 {
        assert_eq!(frame.pixel(680, y), 0xff20221d);
    }
}

#[test]
fn narrow_field_scrolls_to_the_caret_and_gives_results_the_full_width() {
    let mut palette = Palette::sample();
    let compact = Frame::draw(&mut palette, 360, 230, 1.0, "compact");
    assert_eq!(compact.pixel(310, 96), 0xff455740);
    assert_eq!(render::row_at(360, 230, 310.0, 96.0), Some(0));
    palette.insert(&"Wé".repeat(40));
    let end = Frame::draw(&mut palette, 360, 230, 1.0, "query-end");
    assert_eq!(end.pixel(338, 21), 0xffc6dea8, "visible caret at end");
    assert_eq!(end.pixel(346, 32), 0xff242620, "clear search margin");
    palette.move_home();
    let start = Frame::draw(&mut palette, 360, 230, 1.0, "query-start");
    assert_eq!(start.pixel(54, 21), 0xffc6dea8, "visible caret at start");
    assert_eq!(start.pixel(346, 32), 0xff242620);
}
