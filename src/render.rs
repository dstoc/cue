use crate::palette::{Action, Icon, Item, Palette};
use cairo::{Context, FontSlant, FontWeight, ImageSurface, LineCap, Operator};
use std::{
    borrow::Cow,
    f64::consts::{FRAC_PI_2, PI, TAU},
    time::Duration,
};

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
const NOTICE: u32 = 0xe5c693;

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

/// A selection needs a detail pane and room below its first metadata line.
pub fn has_thumbnail_space(width: u32, height: u32) -> bool {
    list_width(width) < f64::from(width) && height >= 240
}

/// Returns the offset of a displayed result. Unused space and the loading bar have no target.
pub fn row_at(palette: &Palette, width: u32, height: u32, x: f64, y: f64) -> Option<usize> {
    let inset = f64::from(INSET);
    let top = f64::from(SEARCH_HEIGHT + INSET);
    if !(inset..list_width(width) - inset).contains(&x) || y < top {
        return None;
    }
    let row = ((y - top) / f64::from(ROW_HEIGHT)).floor();
    let displayed = palette
        .visible_items()
        .take(visible_capacity(height))
        .count();
    (row < displayed as f64).then_some(row as usize)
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
    ctx.new_sub_path();
    ctx.arc(28.0, 30.0, 7.0, 0.0, TAU);
    ctx.move_to(33.0, 35.0);
    ctx.line_to(39.0, 41.0);
    ctx.stroke()?;

    let mut left = 54.0;
    if let Some(scope) = palette.scope_label() {
        ctx.set_font_size(15.0);
        let limit = ((width - left - 20.0) * 0.38).max(0.0);
        let scope = cairo_text(scope);
        let scope_width = ctx.text_extents(&scope)?.x_advance().min(limit);
        color(ctx, CARET);
        ctx.move_to(left, 38.0);
        label(ctx, &scope, scope_width)?;
        left += scope_width + 12.0;
        color(ctx, RULE);
        ctx.rectangle(left, 21.0, 1.0, 23.0);
        ctx.fill()?;
        left += 13.0;
    }
    let field_width = (width - left - 20.0).max(0.0);
    ctx.save()?;
    ctx.rectangle(left, 8.0, field_width, 48.0);
    ctx.clip();
    ctx.set_font_size(21.0);
    let query = palette.query();
    let prefix_width = ctx.text_extents(&query[..palette.caret()])?.x_advance();
    let caret_x = left + prefix_width.min((field_width - 2.0).max(0.0));
    if query.is_empty() {
        color(ctx, MUTED);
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

fn item_icon(ctx: &Context, item: &Item, x: f64, y: f64) -> Result<(), cairo::Error> {
    ctx.save()?;
    ctx.translate(x, y);
    ctx.set_line_width(1.5);
    ctx.set_line_cap(LineCap::Round);
    match item.icon {
        Icon::Clipboard => {
            rounded(ctx, 2.0, 3.5, 13.0, 15.0, 1.8);
            ctx.stroke()?;
            rounded(ctx, 5.0, 1.0, 7.0, 4.5, 1.4);
            ctx.fill()?;
            ctx.move_to(5.5, 10.0);
            ctx.line_to(11.5, 10.0);
            ctx.move_to(5.5, 13.5);
            ctx.line_to(9.5, 13.5);
        }
        Icon::Tab => {
            // The browser wheel reads at small sizes without color or a font.
            ctx.new_sub_path();
            ctx.arc(9.0, 10.0, 8.0, 0.0, TAU);
            ctx.new_sub_path();
            ctx.arc(9.0, 10.0, 3.5, 0.0, TAU);
            for _ in 0..3 {
                ctx.move_to(9.0, 6.5);
                ctx.line_to(16.2, 6.5);
                ctx.translate(9.0, 10.0);
                ctx.rotate(TAU / 3.0);
                ctx.translate(-9.0, -10.0);
            }
        }
        Icon::Window => {
            rounded(ctx, 0.5, 3.0, 17.0, 14.0, 2.0);
            ctx.move_to(1.0, 7.5);
            ctx.line_to(17.0, 7.5);
        }
        Icon::Workspace => {
            rounded(ctx, 0.5, 3.0, 7.0, 14.0, 1.0);
            rounded(ctx, 10.5, 3.0, 7.0, 5.5, 1.0);
            rounded(ctx, 10.5, 11.5, 7.0, 5.5, 1.0);
        }
        Icon::Action => {
            ctx.move_to(2.0, 10.0);
            ctx.line_to(15.5, 10.0);
            ctx.move_to(9.5, 4.0);
            ctx.line_to(15.5, 10.0);
            ctx.line_to(9.5, 16.0);
        }
    }
    if matches!(item.primary, Action::Scope(_) | Action::EnterGroup) {
        ctx.move_to(21.0, 6.5);
        ctx.line_to(24.0, 10.0);
        ctx.line_to(21.0, 13.5);
    }
    ctx.stroke()?;
    ctx.restore()
}

fn cairo_text(text: &str) -> Cow<'_, str> {
    // Cairo's text API takes C strings. Keep one malformed title from closing the palette.
    if text.contains('\0') {
        Cow::Owned(text.replace('\0', "�"))
    } else {
        Cow::Borrowed(text)
    }
}

fn label(ctx: &Context, text: &str, width: f64) -> Result<(), cairo::Error> {
    let text = cairo_text(text);
    if ctx.text_extents(&text)?.x_advance() <= width {
        return ctx.show_text(&text);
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

fn loading_bar(ctx: &Context, width: f64, top: f64, elapsed: Duration) -> Result<(), cairo::Error> {
    let left = f64::from(INSET);
    let track = (width - 2.0 * left).max(0.0);
    let segment = track * 0.25;
    let phase = (elapsed.as_millis() % 1600) as f64 / 800.0;
    let progress = 1.0 - (phase - 1.0).abs();
    color(ctx, RULE);
    ctx.rectangle(left, top, track, 3.0);
    ctx.fill()?;
    color(ctx, CARET);
    ctx.rectangle(left + (track - segment) * progress, top, segment, 3.0);
    ctx.fill()
}

fn results(
    ctx: &Context,
    palette: &Palette,
    width: f64,
    height: u32,
    elapsed: Duration,
) -> Result<(), cairo::Error> {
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
    if let Some(message) = palette.empty_message() {
        color(ctx, MUTED);
        ctx.move_to(22.0, 106.0);
        label(ctx, message, width - 44.0)?;
    }
    let mut top = f64::from(SEARCH_HEIGHT + INSET);
    for (item, selected) in palette.visible_items().take(visible_capacity(height)) {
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
        item_icon(ctx, item, 23.0, top + 14.0)?;
        let detail = if item.subtitle.is_empty() {
            item.metadata.first().map(String::as_str).unwrap_or("")
        } else {
            &item.subtitle
        };
        let text_width = width - 56.0 - 20.0;
        ctx.set_font_size(16.0);
        color(ctx, INK);
        ctx.move_to(56.0, top + if detail.is_empty() { 30.0 } else { 22.0 });
        label(ctx, &item.title, text_width)?;
        if !detail.is_empty() {
            color(ctx, if selected { INK } else { MUTED });
            ctx.set_font_size(12.0);
            ctx.move_to(56.0, top + 38.0);
            label(ctx, detail, text_width)?;
        }
        top += f64::from(ROW_HEIGHT);
    }
    if palette.loading() {
        loading_bar(ctx, width, top, elapsed)?;
    }
    ctx.restore()
}

pub fn draw(
    ctx: &Context,
    palette: &Palette,
    width: u32,
    height: u32,
    elapsed: Duration,
) -> Result<(), cairo::Error> {
    draw_with_thumbnail(ctx, palette, width, height, elapsed, None)
}

pub fn draw_with_thumbnail(
    ctx: &Context,
    palette: &Palette,
    width: u32,
    height: u32,
    elapsed: Duration,
    thumbnail: Option<&ImageSurface>,
) -> Result<(), cairo::Error> {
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
    // Keep the status inside the header so it cannot displace a selected row or the loading bar.
    let notices: Vec<_> = palette.notices().collect();
    ctx.save()?;
    if !notices.is_empty() {
        ctx.set_font_size(13.0);
        color(ctx, NOTICE);
        ctx.move_to(19.0, 55.0);
        label(ctx, &notices.join(" · "), w - 38.0)?;
        ctx.translate(0.0, -9.0);
    }
    search(ctx, palette, w)?;
    ctx.restore()?;
    results(ctx, palette, list, height, elapsed)?;

    if list < w {
        color(ctx, PREVIEW);
        ctx.rectangle(list, f64::from(SEARCH_HEIGHT), w - list, h);
        ctx.fill()?;
        color(ctx, RULE);
        ctx.rectangle(list, f64::from(SEARCH_HEIGHT), 1.0, h);
        ctx.fill()?;
        if let Some(item) = palette.selected_item() {
            ctx.save()?;
            ctx.rectangle(list + 24.0, f64::from(SEARCH_HEIGHT), w - list - 48.0, h);
            ctx.clip();
            color(ctx, MUTED);
            item_icon(ctx, item, list + 24.0, 92.0)?;
            ctx.select_font_face("sans-serif", FontSlant::Normal, FontWeight::Bold);
            ctx.set_font_size(22.0);
            color(ctx, INK);
            ctx.move_to(list + 24.0, 147.0);
            let text_width = w - list - 48.0;
            label(ctx, &item.title, text_width)?;
            ctx.select_font_face("sans-serif", FontSlant::Normal, FontWeight::Normal);
            ctx.set_font_size(14.0);
            color(ctx, MUTED);
            let thumbnail = thumbnail.filter(|_| has_thumbnail_space(width, height));
            let details = std::iter::once(&item.subtitle)
                .chain(&item.metadata)
                .chain(&item.preview_details)
                .filter(|line| !line.is_empty() && (thumbnail.is_none() || **line != item.title));
            let last_baseline = if thumbnail.is_some() {
                h - 63.0
            } else {
                h - 8.0
            };
            let mut image_top = 169.0;
            for (line, detail) in details.enumerate() {
                let baseline = 177.0 + 23.0 * line as f64;
                if baseline > last_baseline {
                    break;
                }
                ctx.move_to(list + 24.0, baseline);
                label(ctx, detail, text_width)?;
                image_top = baseline + 15.0;
            }
            if let Some(image) = thumbnail {
                let width = f64::from(image.width());
                let height = f64::from(image.height());
                let fit = (text_width / width)
                    .min((h - 8.0 - image_top) / height)
                    .min(1.0);
                ctx.translate(list + 24.0, image_top);
                ctx.scale(fit, fit);
                ctx.set_source_surface(image, 0.0, 0.0)?;
                ctx.rectangle(0.0, 0.0, width, height);
                ctx.fill()?;
            }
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
