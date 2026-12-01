use crate::palette::Palette;
use cairo::{Context, FontSlant, FontWeight, LineCap, Operator};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

const SEARCH_HEIGHT: u32 = 64;
const ROW_HEIGHT: u32 = 48;
const INSET: u32 = 8;
const PAPER: u32 = 0x242620;
const PREVIEW: u32 = 0x20221d;
const RULE: u32 = 0x41443c;
const INK: u32 = 0xf1f0e7;
const MUTED: u32 = 0xacafa2;
const SELECTION: u32 = 0x455740;
const CARET: u32 = 0xc6dea8;

pub fn visible_capacity(height: u32) -> usize {
    (height.saturating_sub(SEARCH_HEIGHT + 2 * INSET) / ROW_HEIGHT) as usize
}

fn list_width(width: u32) -> f64 {
    if width < 600 {
        f64::from(width)
    } else {
        (f64::from(width) * 0.56).round()
    }
}

/// Returns the row's offset within the visible list. The palette checks that the row exists.
pub fn row_at(width: u32, height: u32, x: f64, y: f64) -> Option<usize> {
    let inset = f64::from(INSET);
    let top = f64::from(SEARCH_HEIGHT + INSET);
    if !(inset..list_width(width) - inset).contains(&x) || y < top {
        return None;
    }
    let row = ((y - top) / f64::from(ROW_HEIGHT)).floor();
    (row < visible_capacity(height) as f64).then_some(row as usize)
}

fn color(ctx: &Context, rgb: u32) {
    let channel = |shift: u32| f64::from((rgb >> shift) & 255) / 255.0;
    ctx.set_source_rgb(channel(16), channel(8), channel(0));
}

fn rounded(ctx: &Context, x: f64, y: f64, w: f64, h: f64, radius: f64) {
    let r = radius.min(w * 0.5).min(h * 0.5);
    ctx.new_sub_path();
    ctx.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    ctx.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    ctx.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    ctx.arc(x + r, y + r, r, PI, PI + FRAC_PI_2);
    ctx.close_path();
}

fn search(ctx: &Context, palette: &Palette, width: f64) -> Result<(), cairo::Error> {
    color(ctx, MUTED);
    ctx.set_line_width(1.8);
    ctx.set_line_cap(LineCap::Round);
    ctx.arc(28.0, 30.0, 7.0, 0.0, TAU);
    ctx.move_to(33.0, 35.0);
    ctx.line_to(39.0, 41.0);
    ctx.stroke()?;

    let left = 54.0;
    let field_width = (width - left - 20.0).max(0.0);
    ctx.save()?;
    ctx.rectangle(left, 8.0, field_width, 48.0);
    ctx.clip();
    ctx.set_font_size(21.0);
    let query = palette.query();
    let prefix_width = ctx.text_extents(&query[..palette.caret()])?.x_advance();
    let caret_x = left + prefix_width.min((field_width - 2.0).max(0.0));
    if query.is_empty() {
        ctx.move_to(left + 4.0, 40.0);
        ctx.show_text("Search")?;
    } else {
        color(ctx, INK);
        ctx.move_to(caret_x - prefix_width, 40.0);
        ctx.show_text(query)?;
    }
    color(ctx, CARET);
    ctx.rectangle(caret_x, 20.0, 1.5, 25.0);
    ctx.fill()?;
    ctx.restore()
}

fn item_icon(ctx: &Context, x: f64, y: f64) -> Result<(), cairo::Error> {
    ctx.set_line_width(1.4);
    rounded(ctx, x, y, 17.0, 19.0, 3.0);
    ctx.move_to(x + 4.0, y + 6.0);
    ctx.line_to(x + 13.0, y + 6.0);
    ctx.move_to(x + 4.0, y + 10.0);
    ctx.line_to(x + 10.0, y + 10.0);
    ctx.stroke()
}

fn label(ctx: &Context, text: &str, width: f64) -> Result<(), cairo::Error> {
    // Cairo's text API takes C strings. Keep one malformed title from closing the palette.
    let sanitized;
    let text = if text.contains('\0') {
        sanitized = text.replace('\0', "�");
        &sanitized
    } else {
        text
    };
    if ctx.text_extents(text)?.x_advance() <= width {
        return ctx.show_text(text);
    }
    let available = width - ctx.text_extents("…")?.x_advance();
    if available < 0.0 {
        return Ok(());
    }
    // Find the longest UTF-8 prefix that leaves room for the ellipsis.
    let mut start = 0;
    let mut end = text.len();
    while start < end {
        let mid = text.ceil_char_boundary(start + (end - start).div_ceil(2));
        if ctx.text_extents(&text[..mid])?.x_advance() <= available {
            start = mid;
        } else {
            end = text.floor_char_boundary(mid - 1);
        }
    }
    ctx.show_text(&text[..start])?;
    ctx.show_text("…")
}

fn results(ctx: &Context, palette: &Palette, width: f64, height: u32) -> Result<(), cairo::Error> {
    let inset = f64::from(INSET);
    ctx.save()?;
    ctx.rectangle(
        inset,
        f64::from(SEARCH_HEIGHT),
        (width - 2.0 * inset).max(0.0),
        f64::from(height),
    );
    ctx.clip();
    ctx.set_font_size(16.0);
    if palette.selected_title().is_none() {
        color(ctx, MUTED);
        ctx.move_to(22.0, 106.0);
        ctx.show_text("No matches")?;
    }
    for (index, (title, selected)) in palette
        .visible_rows()
        .take(visible_capacity(height))
        .enumerate()
    {
        let top = f64::from(SEARCH_HEIGHT + INSET) + index as f64 * f64::from(ROW_HEIGHT);
        if selected && width > 2.0 * inset {
            color(ctx, SELECTION);
            rounded(
                ctx,
                inset,
                top + 2.0,
                width - 2.0 * inset,
                f64::from(ROW_HEIGHT) - 4.0,
                8.0,
            );
            ctx.fill()?;
        }
        color(ctx, if selected { INK } else { MUTED });
        item_icon(ctx, 23.0, top + 14.0)?;
        color(ctx, INK);
        ctx.move_to(56.0, top + 30.0);
        label(ctx, title, width - 56.0 - 20.0)?;
    }
    ctx.restore()
}

pub fn draw(ctx: &Context, palette: &Palette, width: u32, height: u32) -> Result<(), cairo::Error> {
    ctx.save()?;
    ctx.set_operator(Operator::Clear);
    ctx.paint()?;
    ctx.set_operator(Operator::Over);
    let list = list_width(width);
    let w = f64::from(width);
    let h = f64::from(height);
    rounded(ctx, 0.0, 0.0, w, h, 16.0);
    ctx.clip();
    color(ctx, PAPER);
    ctx.paint()?;
    ctx.select_font_face("sans-serif", FontSlant::Normal, FontWeight::Normal);
    search(ctx, palette, w)?;
    results(ctx, palette, list, height)?;

    if list < w {
        color(ctx, PREVIEW);
        ctx.rectangle(list, f64::from(SEARCH_HEIGHT), w - list, h);
        ctx.fill()?;
        color(ctx, RULE);
        ctx.rectangle(list, f64::from(SEARCH_HEIGHT), 1.0, h);
        ctx.fill()?;
        if let Some(title) = palette.selected_title() {
            ctx.save()?;
            ctx.rectangle(list + 24.0, f64::from(SEARCH_HEIGHT), w - list - 48.0, h);
            ctx.clip();
            color(ctx, MUTED);
            item_icon(ctx, list + 24.0, 92.0)?;
            ctx.select_font_face("sans-serif", FontSlant::Normal, FontWeight::Bold);
            ctx.set_font_size(22.0);
            color(ctx, INK);
            ctx.move_to(list + 24.0, 147.0);
            label(ctx, title, w - list - 48.0)?;
            ctx.restore()?;
        }
    }
    color(ctx, RULE);
    ctx.rectangle(0.0, f64::from(SEARCH_HEIGHT) - 1.0, w, 1.0);
    ctx.fill()?;
    rounded(ctx, 0.5, 0.5, (w - 1.0).max(0.0), (h - 1.0).max(0.0), 15.5);
    ctx.set_line_width(1.0);
    ctx.stroke()?;
    ctx.restore()
}
