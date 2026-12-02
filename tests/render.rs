use cairo::{Context, Format, ImageSurface};
use cue::{
    adapters::recent,
    palette::{Action, Effect, Icon, Item, LoadError, Palette},
    render,
};
use std::{env, fs, path::PathBuf, time::Duration};

struct Frame {
    pixels: Vec<u8>,
    stride: usize,
    scale: f64,
}

fn entries(titles: impl IntoIterator<Item = String>) -> Palette {
    let mut palette = Palette::empty();
    let ticket = palette.start_snapshot("items");
    let items = titles
        .into_iter()
        .enumerate()
        .map(|(i, title)| Item::new(i.to_string(), title, "Items", Action::Dismiss))
        .collect();
    assert!(palette.finish_snapshot(ticket, Ok(items)));
    palette
}

fn sample() -> Palette {
    entries((1..=24).map(|i| format!("Sample {i:02}")))
}

impl Frame {
    fn draw(palette: &mut Palette, width: u32, height: u32, scale: f64, name: &str) -> Self {
        Self::at_time(palette, width, height, scale, name, Duration::ZERO)
    }

    fn at_time(
        palette: &mut Palette,
        width: u32,
        height: u32,
        scale: f64,
        name: &str,
        elapsed: Duration,
    ) -> Self {
        Self::with_preview(
            palette,
            width,
            height,
            scale,
            name,
            elapsed,
            Default::default(),
        )
    }

    fn with_preview(
        palette: &mut Palette,
        width: u32,
        height: u32,
        scale: f64,
        name: &str,
        elapsed: Duration,
        preview: render::DetailsPreview<'_>,
    ) -> Self {
        let mut surface = ImageSurface::create(
            Format::ARgb32,
            (f64::from(width) * scale).ceil() as i32,
            (f64::from(height) * scale).ceil() as i32,
        )
        .unwrap();
        let ctx = Context::new(&surface).unwrap();
        ctx.scale(scale, scale);
        palette.set_capacity(render::visible_capacity(height));
        render::draw_with_preview(&ctx, palette, width, height, elapsed, preview).unwrap();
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
    let mut palette = sample();
    for (scale, name) in [(1.0, "dark-paper"), (1.25, "dark-paper-125")] {
        let frame = Frame::draw(&mut palette, width, height, scale, name);
        assert_eq!(frame.pixel(0, 0), 0, "rounded corner should be transparent");
        assert_eq!(frame.pixel(200, 96), 0xff455740, "selected row");
        assert_eq!(frame.pixel(200, 144), 0xff242620, "second row");
        assert_eq!(frame.pixel(600, 300), 0xff20221d, "preview background");
        assert_eq!(
            render::row_at(&palette, width, height, 200.0, 96.0),
            Some(0)
        );
        assert_eq!(
            render::row_at(&palette, width, height, 200.0, 144.0),
            Some(1)
        );
        for (x, y) in [(200.0, 50.0), (600.0, 144.0), (200.0, 462.0)] {
            assert_eq!(render::row_at(&palette, width, height, x, y), None);
        }
    }
}

#[test]
fn long_titles_stay_inside_the_list_and_preview() {
    let mut palette = entries(["An unusually long item title\0 ".repeat(12)]);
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
    let mut palette = sample();
    let compact = Frame::draw(&mut palette, 360, 230, 1.0, "compact");
    assert_eq!(compact.pixel(310, 96), 0xff455740);
    assert_eq!(render::row_at(&palette, 360, 230, 310.0, 96.0), Some(0));
    palette.insert(&"Wé".repeat(40));
    let end = Frame::draw(&mut palette, 360, 230, 1.0, "query-end");
    assert_eq!(end.pixel(338, 21), 0xffc6dea8, "visible caret at end");
    assert_eq!(end.pixel(346, 32), 0xff242620, "clear search margin");
    palette.move_home();
    let start = Frame::draw(&mut palette, 360, 230, 1.0, "query-start");
    assert_eq!(start.pixel(54, 21), 0xffc6dea8, "visible caret at start");
    assert_eq!(start.pixel(346, 32), 0xff242620);
}

#[test]
fn loading_bar_tracks_visible_rows_and_leaves_no_hit_target() {
    for (rows, height, name) in [
        (0, 240, "pending-empty"),
        (2, 240, "pending-partial"),
        (20, 224, "pending-full"),
    ] {
        let mut palette = entries((0..rows).map(|i| format!("Item {i}")));
        let pending = palette.start_snapshot("late");
        let row_count = rows.min(render::visible_capacity(height));
        let bar_y = 72 + 48 * row_count as u32;
        let frame = Frame::draw(&mut palette, 440, height, 1.0, name);
        assert_eq!(frame.pixel(24, bar_y + 1), 0xffc6dea8);
        assert_eq!(frame.pixel(400, bar_y + 1), 0xff41443c);
        assert_eq!(
            render::row_at(&palette, 440, height, 24.0, f64::from(bar_y + 1)),
            None
        );
        let outcome = if rows == 0 {
            LoadError::TimedOut
        } else {
            LoadError::Unavailable
        };
        assert!(palette.finish_snapshot(pending, Err(outcome)));
        let settled = Frame::draw(&mut palette, 440, height, 1.0, &format!("{name}-settled"));
        assert_eq!(settled.pixel(24, bar_y + 1), 0xff242620);
    }
}

#[test]
fn loading_bar_reverses_and_stops_when_the_final_snapshot_arrives() {
    let mut palette = entries(["Visible item".into()]);
    let pending = palette.start_snapshot("late");
    let draw = |palette: &mut Palette, ms: u64| {
        Frame::at_time(
            palette,
            440,
            240,
            1.25,
            &format!("loading-{ms}"),
            Duration::from_millis(ms),
        )
    };
    let halfway = draw(&mut palette, 400);
    let far = draw(&mut palette, 800);
    let back = draw(&mut palette, 1200);
    assert_eq!(halfway.pixel(220, 121), 0xffc6dea8);
    assert_eq!(far.pixel(420, 121), 0xffc6dea8);
    assert_eq!(back.pixel(220, 121), halfway.pixel(220, 121));
    assert_eq!(back.pixel(420, 121), 0xff41443c);
    assert!(palette.finish_snapshot(pending, Ok(Vec::new())));
    assert_eq!(draw(&mut palette, 1600).pixel(24, 121), 0xff242620);
}

#[test]
fn scoped_search_shows_the_scope_and_selected_item_metadata() {
    let mut palette = Palette::empty();
    let ticket = palette.start_snapshot("browser");
    let shortcut = Item::new(
        "scope",
        "Chrome Tabs",
        "",
        Action::Scope("Chrome Tabs".into()),
    );
    let mut tab = Item::new("reference", "Reference", "Chrome Tabs", Action::Dismiss);
    tab.subtitle = "https://example.invalid/guide".into();
    tab.metadata = vec!["Work profile".into()];
    assert!(palette.finish_snapshot(ticket, Ok(vec![shortcut, tab])));
    palette.insert("Chrome Tabs");
    palette.activate(false);
    assert_eq!(palette.scope_label(), Some("Chrome Tabs"));
    let frame = Frame::draw(&mut palette, 840, 464, 1.25, "scoped-metadata-125");
    let has_text = |left, right, top, bottom, ink| {
        (top..bottom).any(|y| (left..right).any(|x| frame.pixel(x, y) == ink))
    };
    assert!(has_text(54, 145, 24, 39, 0xffc6dea8), "scope label");
    assert!(has_text(56, 220, 100, 112, 0xfff1f0e7), "row subtitle");
    assert!(has_text(494, 720, 114, 128, 0xffacafa2), "preview URL");
    assert!(has_text(494, 660, 135, 149, 0xffacafa2), "preview profile");
}

#[test]
fn compact_and_wide_headers_show_partial_results_without_covering_rows() {
    let mut palette = Palette::empty();
    let items = || {
        (1..=8)
            .map(|i| {
                Item::new(
                    i.to_string(),
                    format!("Open tab {i}"),
                    "Chrome Tabs",
                    Action::Dismiss,
                )
            })
            .collect()
    };
    for (width, size) in [(360, "compact"), (840, "wide")] {
        let initial = palette.start_snapshot("chrome");
        palette.finish_snapshot(initial, Ok(items()));
        let before = Frame::draw(&mut palette, width, 224, 1.0, &format!("{size}-clean"));
        let refresh = palette.start_snapshot("chrome");
        palette.finish_snapshot_with_notice(
            refresh,
            Ok(items()),
            Some("Some Chrome profiles are unavailable."),
        );
        let after = Frame::draw(&mut palette, width, 224, 1.0, &format!("{size}-partial"));
        assert!((42..57).any(|y| (19..width - 19).any(|x| after.pixel(x, y) == 0xffe5c693)));
        assert!(
            (33..42).all(|y| (134..159).all(|x| after.pixel(x, y) == 0xff242620)),
            "the area between the field and its notice should be clear"
        );
        assert_eq!(
            before.pixels[64 * before.stride..],
            after.pixels[64 * after.stride..]
        );
        assert_eq!(palette.selected_title(), Some("Open tab 1"));
        assert_eq!(palette.visible_rows().count(), 3);
        assert_eq!(render::row_at(&palette, width, 224, 24.0, 53.0), None);
    }
}

#[test]
fn compact_restore_error_replaces_the_background_notice_and_preserves_rows() {
    let mut palette = entries(["First label".into(), "Second label".into()]);
    let tabs = palette.start_snapshot("chrome");
    palette.finish_snapshot_with_notice(
        tabs,
        Err(LoadError::Unavailable),
        Some("Chrome is unavailable."),
    );
    palette.insert("label");
    palette.move_selection(1);
    let before = Frame::draw(&mut palette, 320, 224, 1.0, "compact-clipboard-before");
    palette.report_action_error("Richclip could not restore this item.");
    let failed = Frame::draw(&mut palette, 320, 224, 1.0, "compact-clipboard-error");
    let body = 64 * failed.stride;
    assert_ne!(before.pixels[..body], failed.pixels[..body]);
    assert_eq!(before.pixels[body..], failed.pixels[body..]);
    let tabs = palette.start_snapshot("chrome");
    palette.finish_snapshot(tabs, Ok(Vec::new()));
    let single_notice = Frame::draw(&mut palette, 320, 224, 1.0, "compact-clipboard-error-alone");
    assert_eq!(failed.pixels, single_notice.pixels);
}

#[test]
fn clipboard_mime_types_appear_as_separate_lines_in_the_detail_pane() {
    let mut p = Palette::empty();
    let draw = |p: &mut Palette, details: &[&str], name: &str| {
        let mut clip = Item::new("clip", "image/png", "Clipboard History", Action::Dismiss);
        clip.icon = Icon::Clipboard;
        clip.preview_details = details.iter().map(|format| format.to_string()).collect();
        let ticket = p.start_snapshot("clipboard");
        p.finish_snapshot(ticket, Ok(vec![clip]));
        Frame::draw(p, 840, 464, 1.25, name)
    };
    let empty = draw(&mut p, &[], "clipboard-without-formats-125");
    let multi = draw(&mut p, &["image/png", "image/tiff"], "clipboard-mime-125");
    for top in [114, 135] {
        let has_text = |frame: &Frame| {
            (top..top + 14).any(|y| (494..650).any(|x| frame.pixel(x, y) == 0xffacafa2))
        };
        assert!(!has_text(&empty));
        assert!(has_text(&multi), "missing MIME detail at y={top}");
    }
}

#[test]
fn each_result_kind_has_a_distinct_glyph_in_the_list_and_preview() {
    let kinds = [
        (Icon::Tab, "Chrome tab"),
        (Icon::Clipboard, "Clipboard item"),
        (Icon::Window, "Window"),
        (Icon::Workspace, "Workspace"),
        (Icon::Action, "Action"),
    ];
    let mut p = Palette::empty();
    let ticket = p.start_snapshot("fixture");
    let mut items: Vec<_> = kinds
        .into_iter()
        .map(|(icon, title)| {
            let mut item = Item::new(title, title, "", Action::Dismiss);
            item.icon = icon;
            item
        })
        .collect();
    let mut shortcut = Item::new("scope", "Chrome Tabs", "", Action::Scope("tabs".into()));
    shortcut.icon = Icon::Tab;
    items.push(shortcut);
    p.finish_snapshot(ticket, Ok(items));
    for (scale, name) in [(1.0, "result-icons"), (1.25, "result-icons-125")] {
        let mut list_glyphs = std::collections::HashSet::new();
        let mut preview_glyphs = std::collections::HashSet::new();
        p.move_selection(isize::MIN);
        for i in 0..=kinds.len() {
            let frame = Frame::draw(&mut p, 840, 464, scale, &format!("{name}-{i}"));
            let mask = |x: u32, y: u32, background: u32| {
                (0..22)
                    .flat_map(|dy| (0..27).map(move |dx| (dx, dy)))
                    .map(|(dx, dy)| frame.pixel(x + dx, y + dy) != background)
                    .collect::<Vec<_>>()
            };
            // A Cairo arc must not connect to the previous row's text cursor.
            let gutter_y = 72 + 5 * 48;
            assert!((9..120).all(|x| frame.pixel(x, gutter_y) == 0xff242620));
            let list = mask(22, 85 + i as u32 * 48, 0xff455740);
            let preview = mask(493, 87, 0xff20221d);
            assert!(list.contains(&true) && preview.contains(&true));
            assert!(list_glyphs.insert(list), "duplicate result glyph at {i}");
            assert!(
                preview_glyphs.insert(preview),
                "duplicate preview glyph at {i}"
            );
            p.move_selection(1);
        }
    }
}

#[test]
fn compact_recent_scope_distinguishes_pending_empty_denied_and_partial_snapshots() {
    const EMPTY: &str = "No recently closed tabs or windows";
    let mut palette = Palette::empty();
    palette.add_on_demand_scope("recent", recent::SCOPE, "", Icon::Tab, EMPTY);
    palette.insert("recent");
    for (case, status, fixture) in [
        (
            "empty",
            0,
            include_bytes!("fixtures/chromectl-v1/recent-empty.json").as_slice(),
        ),
        (
            "denied",
            1,
            include_bytes!("fixtures/chromectl-v1/recent-permission-denied.json").as_slice(),
        ),
        (
            "partial",
            0,
            include_bytes!("fixtures/chromectl-v1/recent-partial.json").as_slice(),
        ),
    ] {
        let Effect::LoadScope(request) = palette.activate(false) else {
            panic!("expected a fresh Recently Closed request");
        };
        if case == "empty" {
            let pending = Frame::draw(&mut palette, 360, 224, 1.25, "recent-pending-125");
            assert_eq!(pending.pixel(24, 73), 0xffc6dea8);
            assert_eq!(render::row_at(&palette, 360, 224, 24.0, 73.0), None);
            assert!(palette.empty_message().is_none());
        }
        let (items, notice) = match recent::list(Some(status), fixture) {
            Ok(reply) => (Ok(reply.items), reply.notice),
            Err(error) => (Err(LoadError::Unavailable), Some(recent::list_error(error))),
        };
        assert!(palette.finish_snapshot_with_notice(request, items, notice));
        let frame = Frame::draw(&mut palette, 360, 224, 1.25, &format!("recent-{case}-125"));
        let warning_ink = (42..57).any(|y| (20..340).any(|x| frame.pixel(x, y) == 0xffe5c693));
        assert_eq!(warning_ink, case != "empty");
        assert_eq!(frame.pixel(24, 73), 0xff242620, "settled loading bar");
        if case == "partial" {
            assert_eq!(palette.selected_title(), Some("Notebook"));
            assert_eq!(frame.pixel(270, 96), 0xff455740);
            assert!(palette.empty_message().is_none());
        } else {
            let has_body_text =
                (86..110).any(|y| (22..336).any(|x| frame.pixel(x, y) != 0xff242620));
            assert_eq!(has_body_text, case == "empty");
            assert_eq!(palette.empty_message(), (case == "empty").then_some(EMPTY));
        }
        assert_eq!(palette.back(), Effect::CloseScope);
    }
}

#[test]
fn recent_previews_show_the_tab_url_and_the_windows_profile() {
    let mut palette = Palette::empty();
    palette.add_on_demand_scope(
        "recent",
        recent::SCOPE,
        "",
        Icon::Tab,
        "No recently closed entries",
    );
    palette.insert("Recently Closed");
    let shortcut = Frame::draw(&mut palette, 840, 464, 1.25, "recent-shortcut-125");
    let Effect::LoadScope(ticket) = palette.activate(false) else {
        panic!("expected the Recently Closed scope")
    };
    let rows = recent::list(Some(0), include_bytes!("fixtures/chromectl-v1/recent.json")).unwrap();
    palette.finish_snapshot(ticket, Ok(rows.items));
    let tab = Frame::draw(&mut palette, 840, 464, 1.25, "recent-tab-125");
    palette.move_selection(1);
    let window = Frame::draw(&mut palette, 840, 464, 1.25, "recent-window-125");
    let has_detail =
        |frame: &Frame, y| (y..y + 17).any(|y| (494..800).any(|x| frame.pixel(x, y) == 0xffacafa2));
    assert!(!has_detail(&shortcut, 112));
    assert!(has_detail(&tab, 112) && has_detail(&tab, 133));
    assert!(has_detail(&window, 112) && !has_detail(&window, 133));
}

#[test]
fn long_clipboard_title_and_footer_stay_fixed_while_the_body_scrolls() {
    let mut palette = Palette::empty();
    let ticket = palette.start_snapshot("clipboard");
    let mut item = Item::new(
        "clip",
        "History label",
        "Clipboard History",
        Action::Run("restore".into()),
    );
    item.icon = Icon::Clipboard;
    palette.finish_snapshot(ticket, Ok(vec![item]));
    let title = "This first non-blank line is long enough to wrap in the body and ellipsize in the details title";
    let body = format!(
        "   \n{title}\n\n{}",
        (1..=48)
            .map(|i| format!("Line {i:02} • Kept as its own line\n"))
            .collect::<String>()
    );
    let mut draw = |scroll, name| {
        Frame::with_preview(
            &mut palette,
            840,
            464,
            1.25,
            name,
            Duration::ZERO,
            render::DetailsPreview {
                text: Some(("text/plain", &body)),
                scroll,
                ..Default::default()
            },
        )
    };
    let top = draw(0, "clipboard-text-125");
    let scrolled = draw(8, "clipboard-text-scrolled-125");
    let row = |y| (f64::from(y) * 1.25) as usize * top.stride;
    assert_eq!(top.pixels[..row(137)], scrolled.pixels[..row(137)]);
    assert_eq!(top.pixels[row(418)..], scrolled.pixels[row(418)..]);
    assert_ne!(
        top.pixels[row(140)..row(418)],
        scrolled.pixels[row(140)..row(418)]
    );
    assert!((429..440).any(|y| (650..821).any(|x| top.pixel(x, y) == 0xffc6dea8)));
}

#[test]
fn current_and_synced_tabs_render_distinct_metadata_and_action_labels() {
    let live =
        cue::adapters::chrome::tabs(Some(0), include_bytes!("fixtures/chromectl-v1/tabs.json"))
            .unwrap();
    let synced = cue::adapters::synced::list(
        Some(0),
        include_bytes!("fixtures/chromectl-v1/synced-tabs.json"),
    )
    .unwrap();
    for (name, row, source) in [
        (
            "open-tab-125",
            live.items.into_iter().next().unwrap(),
            "Chrome Tabs",
        ),
        (
            "synced-tab-125",
            synced.items.into_iter().next().unwrap(),
            "Synced Tabs",
        ),
    ] {
        assert_eq!(row.detail_source, Some(source));
        assert_eq!(row.icon, Icon::Tab);
        assert!(!row.subtitle.is_empty() && !row.metadata.is_empty());
        let mut palette = Palette::empty();
        let ticket = palette.start_snapshot("browser");
        palette.finish_snapshot(ticket, Ok(vec![row]));
        let f = Frame::draw(&mut palette, 840, 464, 1.25, name);
        assert!((120..128).any(|y| (494..810).any(|x| f.pixel(x, y) == 0xffacafa2)));
        assert!((135..149).any(|y| (494..810).any(|x| f.pixel(x, y) == 0xffacafa2)));
    }
}
