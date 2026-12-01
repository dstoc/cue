use cue::palette::{Action, Effect, Icon, Item, LoadError, Palette};

fn tab(id: &str, title: &str) -> Item {
    let mut item = Item::new(id, title, "Tabs", Action::Run("focus".into()));
    item.subtitle = "https://example.test/notes".into();
    item.metadata = vec!["Work profile".into()];
    item
}

fn run(provider: &'static str, id: &str, action: &str) -> Effect {
    Effect::Run {
        provider,
        id: id.to_owned(),
        action: action.to_owned(),
    }
}

#[test]
fn new_snapshots_preserve_the_selected_target_across_provider_id_collisions() {
    let mut palette = Palette::empty();
    let tabs = palette.start_snapshot("chrome");
    let apps = palette.start_snapshot("applications");
    palette.insert("Notes");
    assert!(palette.loading());
    assert!(palette.finish_snapshot(tabs, Ok(vec![tab("opaque", "My notes")])));
    palette.move_selection(-1); // Explicitly choose the currently available first row.
    let app = Item::new("opaque", "Notes", "Apps", Action::Run("launch".into()));
    assert!(palette.finish_snapshot(apps, Ok(vec![app])));
    palette.set_capacity(10);
    assert_eq!(
        palette.visible_rows().collect::<Vec<_>>(),
        [("Notes", false), ("My notes", true)]
    );
    assert_eq!(palette.activate(false), run("chrome", "opaque", "focus"));
    assert!(!palette.loading());
}

#[test]
fn a_ticket_settles_once_and_failure_preserves_other_providers() {
    let mut palette = Palette::empty();
    let apps = palette.start_snapshot("apps");
    palette.finish_snapshot(
        apps,
        Ok(vec![Item::new("a", "Editor", "Apps", Action::Dismiss)]),
    );
    let old = palette.start_snapshot("chrome");
    let next = palette.start_snapshot("chrome");
    assert!(!palette.finish_snapshot(old, Ok(vec![tab("gone", "Gone")])));
    assert!(palette.loading());
    assert!(palette.finish_snapshot(next, Err(LoadError::TimedOut)));
    assert!(!palette.finish_snapshot(next, Ok(vec![tab("gone", "Late tab")])));
    assert!(!palette.loading());
    assert_eq!(palette.selected_title(), Some("Editor"));
    let retry = palette.start_snapshot("chrome");
    assert!(palette.finish_snapshot(retry, Err(LoadError::Unavailable)));
    assert_eq!(palette.selected_title(), Some("Editor"));
}

#[test]
fn notices_follow_the_accepted_snapshot_and_current_provider_scope() {
    const PARTIAL: &str = "Some Chrome profiles are unavailable.";
    const TIMEOUT: &str = "Chrome tabs timed out.";
    let mut palette = Palette::empty();
    let windows = palette.start_snapshot("windows");
    let tabs = palette.start_snapshot("chrome");
    let rows = vec![
        Item::new("scope", "Chrome Tabs", "", Action::Scope("Tabs".into())),
        tab("open", "Readme"),
    ];
    palette.finish_snapshot_with_notice(tabs, Ok(rows), Some(PARTIAL));
    palette.finish_snapshot_with_notice(windows, Err(LoadError::Unavailable), Some("No windows."));
    assert_eq!(
        palette.notices().collect::<Vec<_>>(),
        [PARTIAL, "No windows."]
    );
    palette.insert("Chrome Tabs");
    palette.activate(false);
    assert_eq!(palette.selected_title(), Some("Readme"));
    assert_eq!(palette.notices().collect::<Vec<_>>(), [PARTIAL]);
    assert!(!palette.loading());
    let next = palette.start_snapshot("chrome");
    assert_eq!(palette.notices().next(), None);
    assert!(!palette.finish_snapshot_with_notice(tabs, Ok(Vec::new()), Some("Stale")));
    assert!(palette.loading());
    palette.finish_snapshot_with_notice(next, Err(LoadError::TimedOut), Some(TIMEOUT));
    assert_eq!(palette.notices().next(), Some(TIMEOUT));
    assert!(palette.selected_item().is_none());
    assert!(!palette.loading());
}

#[test]
fn action_failure_preserves_the_target_until_the_user_moves_edits_or_retries() {
    const FAILED: &str = "Richclip could not restore this item.";
    const BACKGROUND: &str = "Some Chrome profiles are unavailable.";
    let mut palette = Palette::empty();
    let clips = palette.start_snapshot("clipboard");
    palette.finish_snapshot(
        clips,
        Ok(["First", "Second"]
            .map(|name| {
                Item::new(
                    name,
                    format!("Clip {name}"),
                    "Clipboard History",
                    Action::Run("restore".into()),
                )
            })
            .into()),
    );
    palette.set_capacity(2);
    palette.insert("clip");
    palette.move_selection(1);
    palette.report_action_error(FAILED);
    let tabs = palette.start_snapshot("chrome");
    palette.finish_snapshot_with_notice(tabs, Err(LoadError::Unavailable), Some(BACKGROUND));
    palette.select_visible(1); // A pointer still over the selected row does not dismiss the error.
    assert_eq!(palette.selected_title(), Some("Clip Second"));
    assert_eq!(palette.query(), "clip");
    assert_eq!(palette.notices().collect::<Vec<_>>(), [FAILED]);
    assert_eq!(
        palette.activate(false),
        run("clipboard", "Second", "restore")
    );
    assert_eq!(palette.notices().next(), Some(BACKGROUND));
    palette.report_action_error(FAILED);
    palette.move_selection(-1);
    assert_eq!(palette.notices().next(), Some(BACKGROUND));
    palette.report_action_error(FAILED);
    palette.insert(" first");
    assert_eq!(palette.notices().next(), Some(BACKGROUND));
    assert_eq!(palette.selected_title(), Some("Clip First"));
}

#[test]
fn ranking_compares_title_subtitle_and_metadata_and_breaks_ties_deterministically() {
    let mut palette = Palette::empty();
    let ticket = palette.start_snapshot("chrome");
    let mut exact_url = Item::new("url", "A document", "Tabs", Action::Dismiss);
    exact_url.subtitle = "CUE".into();
    let mut prefix_profile = Item::new("profile", "Work item", "Tabs", Action::Dismiss);
    prefix_profile.metadata = vec!["Cue work".into()];
    let titles = ["c-u-e", "my cue", "cue manual", "CUE"];
    let mut rows: Vec<_> = titles.into_iter().map(|name| tab(name, name)).collect();
    rows.extend([prefix_profile, exact_url]);
    palette.finish_snapshot(ticket, Ok(rows));
    palette.insert("cUE");
    palette.set_capacity(10);
    let order: Vec<_> = palette.visible_rows().map(|(title, _)| title).collect();
    assert_eq!(
        order,
        [
            "CUE",
            "A document",
            "cue manual",
            "Work item",
            "my cue",
            "c-u-e"
        ]
    );
}

#[test]
fn likely_picks_mix_providers_and_keep_a_displaced_selection() {
    let mut palette = Palette::empty();
    let tabs = palette.start_snapshot("chrome");
    let apps = palette.start_snapshot("apps");
    let rows = (1..=20)
        .map(|n| tab(&n.to_string(), &format!("Tab {n}")))
        .collect();
    palette.finish_snapshot(tabs, Ok(rows));
    palette.set_capacity(20);
    palette.move_selection(7);
    assert_eq!(palette.selected_title(), Some("Tab 8"));
    let apps_rows = (1..=20)
        .map(|n| Item::new(n.to_string(), format!("App {n}"), "Apps", Action::Dismiss))
        .collect();
    palette.finish_snapshot(apps, Ok(apps_rows));
    assert_eq!(palette.visible_rows().count(), 8);
    assert!(palette.visible_rows().any(|(title, _)| title == "App 1"));
    assert_eq!(palette.activate(false), run("chrome", "8", "focus"));
}

#[test]
fn same_named_scopes_keep_their_provider_and_unrelated_loading_separate() {
    let mut palette = Palette::empty();
    let tabs = palette.start_snapshot("chrome");
    let windows = palette.start_snapshot("stile");
    palette.finish_snapshot(
        tabs,
        Ok(vec![
            Item::new("tabs", "Chrome Tabs", "", Action::Scope("Tabs".into())),
            tab("1", "Chrome note"),
        ]),
    );
    palette.activate(false);
    assert_eq!(palette.scope_label(), Some("Tabs"));
    assert!(!palette.loading());
    let reloading = palette.start_snapshot("chrome");
    assert!(palette.loading());
    palette.finish_snapshot(
        windows,
        Ok(vec![Item::new("1", "Stile note", "Tabs", Action::Dismiss)]),
    );
    palette.insert("note");
    palette.set_capacity(8);
    assert_eq!(
        palette.visible_rows().collect::<Vec<_>>(),
        [("Chrome note", true)]
    );
    palette.finish_snapshot(reloading, Err(LoadError::Unavailable));
    assert!(!palette.loading());
    palette.back();
    palette.insert("note");
    assert_eq!(palette.selected_title(), Some("Stile note"));
}

#[test]
fn entering_and_leaving_searchable_actions_restores_the_original_frame() {
    let mut palette = Palette::empty();
    let ticket = palette.start_snapshot("chrome");
    let mut item = tab("opaque", "Another note");
    item.alternatives
        .push(("Show in Tabs".into(), Action::Scope("Tabs".into())));
    item.alternatives
        .push(("Fixture action".into(), Action::Run("fixture".into())));
    palette.finish_snapshot(ticket, Ok(vec![tab("empty", "My note"), item]));
    palette.insert("note");
    assert_eq!(palette.activate(true), Effect::Stay);
    assert_eq!(palette.scope_label(), None);
    palette.move_selection(1);
    palette.move_left();
    palette.activate(true);
    assert_eq!(palette.scope_label(), Some("Actions"));
    assert_eq!(palette.query(), "");
    palette.insert("tabs");
    palette.activate(false);
    assert_eq!(palette.scope_label(), Some("Tabs"));
    assert_eq!(palette.query(), "");
    assert_eq!(palette.back(), Effect::Stay);
    assert_eq!(palette.query(), "tabs");
    assert_eq!(palette.selected_title(), Some("Show in Tabs"));
    palette.back();
    assert_eq!(palette.query(), "note");
    assert_eq!(palette.caret(), 3);
    assert_eq!(palette.selected_title(), Some("Another note"));
    palette.activate(true);
    palette.insert("fixture");
    assert_eq!(palette.activate(false), run("chrome", "opaque", "fixture"));
    palette.back();
    assert_eq!(palette.back(), Effect::Dismiss);
}

#[test]
fn an_action_menu_cannot_run_a_disappearing_target() {
    let mut palette = Palette::empty();
    let ticket = palette.start_snapshot("chrome");
    let mut item = tab("generation-one", "Same title");
    item.alternatives
        .push(("Fixture action".into(), Action::Run("fixture".into())));
    palette.finish_snapshot(ticket, Ok(vec![item]));
    palette.activate(true);
    let retry = palette.start_snapshot("chrome");
    assert!(!palette.loading());
    palette.finish_snapshot(retry, Ok(vec![tab("generation-two", "Same title")]));
    assert_eq!(palette.selected_title(), None);
    assert_eq!(palette.activate(false), Effect::Stay);
    palette.back();
    assert_eq!(
        palette.activate(false),
        run("chrome", "generation-two", "focus")
    );
}

#[test]
fn fresh_empty_search_selects_the_first_suggestion_in_either_arrival_order() {
    for chrome_first in [false, true] {
        let mut p = Palette::empty();
        p.set_capacity(8);
        let chrome = p.start_snapshot("chrome");
        let clip = p.start_snapshot("clipboard");
        let windows = p.start_snapshot("windows");
        let spaces = p.start_snapshot("workspaces");
        let tabs = || vec![tab("t", "Recent tab")];
        if chrome_first {
            p.finish_snapshot(chrome, Ok(tabs()));
        }
        for (ticket, title) in [(spaces, "Workspaces"), (windows, "Windows"), (clip, "Clip")] {
            p.finish_snapshot(ticket, Ok(vec![Item::new("i", title, "", Action::Dismiss)]));
        }
        if !chrome_first {
            assert_eq!(p.selected_title(), Some("Clip"));
            p.finish_snapshot(chrome, Ok(tabs()));
        }
        assert_eq!(p.visible_rows().next(), Some(("Recent tab", true)));
        assert_eq!(p.activate(false), run("chrome", "t", "focus"));
    }
}

#[test]
fn user_selected_first_row_keeps_its_identity_when_chrome_arrives() {
    let mut p = Palette::empty();
    p.set_capacity(8);
    let windows = p.start_snapshot("windows");
    let chrome = p.start_snapshot("chrome");
    p.finish_snapshot(
        windows,
        Ok(vec![Item::new("w", "Window", "", Action::Dismiss)]),
    );
    assert!(p.select_visible(0));
    p.finish_snapshot(chrome, Ok(vec![tab("t", "Recent tab")]));
    assert_eq!(p.selected_title(), Some("Window"));
    assert_eq!(p.visible_rows().next(), Some(("Recent tab", false)));
}

#[test]
fn backspace_pops_one_empty_scope_but_never_dismisses_global_search() {
    let mut p = Palette::empty();
    let ticket = p.start_snapshot("chrome");
    p.finish_snapshot(
        ticket,
        Ok(vec![
            Item::new("a", "Group Alpha", "", Action::Scope("A".into())),
            Item::new("b", "Group Beta", "", Action::Scope("B".into())),
            Item::new("sub", "Nested", "B", Action::Scope("Inner".into())),
            tab("t", "Recent tab"),
        ]),
    );
    p.insert("Group");
    p.move_selection(1);
    p.move_left();
    p.activate(false);
    p.activate(false);
    assert_eq!(p.scope_label(), Some("Inner"));
    p.backspace();
    assert_eq!(p.scope_label(), Some("B"));
    assert_eq!(p.selected_title(), Some("Nested"));
    p.insert("a");
    p.move_home();
    p.backspace();
    assert_eq!(
        p.query(),
        "a",
        "nonempty field at its left edge stays scoped"
    );
    p.move_end();
    p.backspace();
    assert_eq!(
        p.scope_label(),
        Some("B"),
        "deleting the last character does not pop"
    );
    p.backspace();
    assert_eq!(p.scope_label(), None);
    assert_eq!(p.query(), "Group");
    assert_eq!(p.caret(), 4);
    assert_eq!(p.selected_title(), Some("Group Beta"));
    let mut global = Palette::empty();
    global.backspace();
    assert_eq!(global.scope_label(), None);
    assert_eq!(
        global.back(),
        Effect::Dismiss,
        "Escape still closes global search"
    );
}

#[test]
fn typing_follows_the_best_rank_until_a_row_is_chosen() {
    let mut palette = Palette::empty();
    let first = palette.start_snapshot("chrome");
    let other = palette.start_snapshot("apps");
    palette.finish_snapshot(
        first,
        Ok(vec![
            tab("weaker", "My Notes"),
            tab("better", "Notes for work"),
        ]),
    );
    palette.insert("Notes");
    assert_eq!(palette.selected_title(), Some("Notes for work"));
    palette.finish_snapshot(
        other,
        Ok(vec![Item::new("a", "Notes", "", Action::Dismiss)]),
    );
    assert_eq!(palette.selected_title(), Some("Notes"));
}

#[test]
fn keyboard_activation_pins_a_pending_restore_across_late_results() {
    let mut palette = Palette::empty();
    let chrome = palette.start_snapshot("chrome");
    let clip = palette.start_snapshot("clipboard");
    palette.finish_snapshot(
        clip,
        Ok(vec![Item::new(
            "item",
            "Saved text",
            "",
            Action::Run("restore".into()),
        )]),
    );
    assert_eq!(palette.activate(false), run("clipboard", "item", "restore"));
    palette.finish_snapshot(chrome, Ok(vec![tab("tab", "New tab")]));
    palette.report_action_error("Clipboard restore failed.");
    assert_eq!(palette.selected_title(), Some("Saved text"));
    assert_eq!(palette.activate(false), run("clipboard", "item", "restore"));
}

#[test]
fn replacing_a_chosen_id_releases_the_automatic_highlight() {
    let mut palette = Palette::empty();
    let clip = palette.start_snapshot("clipboard");
    let chrome = palette.start_snapshot("chrome");
    palette.finish_snapshot(
        clip,
        Ok(vec![Item::new("old", "Saved text", "", Action::Dismiss)]),
    );
    palette.move_selection(1);
    let refresh = palette.start_snapshot("clipboard");
    palette.finish_snapshot(
        refresh,
        Ok(vec![Item::new("new", "Saved text", "", Action::Dismiss)]),
    );
    palette.finish_snapshot(chrome, Ok(vec![tab("tab", "New tab")]));
    assert_eq!(palette.selected_title(), Some("New tab"));
}

#[test]
fn backspace_returns_from_an_empty_action_menu_to_its_scope() {
    let mut palette = Palette::empty();
    let ticket = palette.start_snapshot("chrome");
    let mut row = tab("target", "Synthetic target");
    row.alternatives.push(("Other".into(), Action::Dismiss));
    palette.finish_snapshot(
        ticket,
        Ok(vec![
            Item::new("scope", "Browse", "", Action::Scope("Tabs".into())),
            row,
        ]),
    );
    palette.activate(false);
    palette.insert("Synthetic");
    palette.activate(true);
    assert_eq!(palette.scope_label(), Some("Actions"));
    assert_eq!(palette.backspace(), Some(Effect::Stay));
    assert_eq!(palette.scope_label(), Some("Tabs"));
    assert_eq!(palette.query(), "Synthetic");
    assert_eq!(palette.selected_title(), Some("Synthetic target"));
}

#[test]
fn on_demand_scope_loads_on_entry_and_hides_private_rows_after_escape() {
    let mut palette = Palette::empty();
    let live = palette.start_snapshot("chrome");
    palette.add_on_demand_scope(
        "recent",
        "Recently Closed",
        "",
        Icon::Tab,
        "No recently closed tabs or windows",
    );
    palette.set_capacity(8);
    palette.insert("Recent");
    palette.move_left();
    assert_eq!(palette.selected_title(), Some("Recently Closed"));
    assert_eq!(palette.selected_item().unwrap().icon, Icon::Tab);
    let Effect::LoadScope(ticket) = palette.activate(false) else {
        panic!("expected recent request")
    };
    assert!(palette.loading());
    assert_eq!(palette.scope_label(), Some("Recently Closed"));
    assert_eq!(palette.query(), "");
    assert!(palette.empty_message().is_none());
    palette.insert("book");
    let row = Item::new(
        "ref",
        "Notebook",
        "Recently Closed",
        Action::Run("restore".into()),
    );
    assert!(palette.finish_snapshot_with_notice(
        ticket,
        Ok(vec![row]),
        Some("One profile was unavailable.")
    ));
    assert!(!palette.loading()); // live tabs are still pending in global search
    assert_eq!(palette.query(), "book");
    assert_eq!(
        palette.notices().next(),
        Some("One profile was unavailable.")
    );
    assert_eq!(palette.activate(false), run("recent", "ref", "restore"));

    assert_eq!(palette.back(), Effect::CloseScope);
    assert_eq!(palette.query(), "Recent");
    assert_eq!(palette.caret(), 5);
    assert_eq!(palette.selected_title(), Some("Recently Closed"));
    assert!(palette.loading());
    assert!(palette.notices().next().is_none());
    palette.finish_snapshot(live, Ok(vec![tab("open", "Live tab")]));
    palette.move_home();
    for _ in 0..6 {
        palette.delete();
    }
    assert_eq!(
        palette.visible_rows().collect::<Vec<_>>(),
        [("Live tab", true)]
    );
    palette.insert("Notebook");
    assert!(palette.selected_item().is_none());
}

#[test]
fn rapid_reentry_ignores_late_responses_and_distinguishes_empty_from_denied() {
    const EMPTY: &str = "No recently closed tabs or windows";
    const DENIED: &str = "Permission denied";
    let mut palette = Palette::empty();
    palette.add_on_demand_scope("recent", "Recently Closed", "", Icon::Tab, EMPTY);
    assert!(palette.selected_item().is_none());
    palette.insert("recent");
    let Effect::LoadScope(first) = palette.activate(false) else {
        panic!("expected request")
    };
    assert_eq!(palette.backspace(), Some(Effect::CloseScope));
    assert!(!palette.loading());
    assert!(!palette.finish_snapshot_with_notice(first, Err(LoadError::TimedOut), Some(DENIED)));
    let Effect::LoadScope(second) = palette.activate(false) else {
        panic!("expected fresh request")
    };
    assert_ne!(first, second);
    assert!(!palette.finish_snapshot(
        first,
        Ok(vec![Item::new(
            "stale",
            "Notebook",
            "Recently Closed",
            Action::Dismiss
        )])
    ));
    assert!(palette.loading());
    palette.finish_snapshot_with_notice(second, Err(LoadError::Unavailable), Some(DENIED));
    assert!(!palette.loading());
    assert_eq!(palette.notices().next(), Some(DENIED));
    assert_eq!(palette.empty_message(), None);
    palette.back();
    let Effect::LoadScope(third) = palette.activate(false) else {
        panic!("expected retry")
    };
    palette.finish_snapshot(third, Ok(Vec::new()));
    assert_eq!(palette.notices().next(), None);
    assert_eq!(palette.empty_message(), Some(EMPTY));
    palette.insert("partial query");
    assert_eq!(palette.empty_message(), Some("No matches"));
}

#[test]
fn same_named_device_scopes_select_their_own_tab_without_reloading() {
    use cue::adapters::synced;

    let mut palette = Palette::empty();
    palette.set_capacity(8);
    palette.add_on_demand_scope(
        "synced",
        synced::SCOPE,
        "Tabs on other devices",
        Icon::Tab,
        "No synced tabs available",
    );
    palette.insert("other devices");
    assert_eq!(palette.selected_title(), Some("Synced Tabs"));
    let Effect::LoadScope(ticket) = palette.activate(false) else {
        panic!("scope must load on entry")
    };
    assert_eq!(ticket.provider(), "synced");
    let list = synced::list(
        Some(0),
        include_bytes!("fixtures/chromectl-v1/synced-tabs.json"),
    )
    .unwrap();
    palette.finish_snapshot(ticket, Ok(list.items));
    assert_eq!(palette.selected_title(), Some("Notebook"));
    palette.insert("Chrome on Phone");
    assert_eq!(palette.visible_items().count(), 2);
    for suffix in ["/alpha", "/beta"] {
        assert_eq!(palette.activate(false), Effect::Stay);
        assert_eq!(palette.scope_label(), Some("Chrome on Phone"));
        assert_eq!(palette.visible_items().count(), 1);
        let item = palette.selected_item().unwrap();
        assert!(item.subtitle.ends_with(suffix));
        let action = run("synced", &item.id, "open-synced");
        assert_eq!(palette.activate(false), action);
        assert_eq!(palette.backspace(), Some(Effect::Stay));
        assert_eq!(palette.query(), "Chrome on Phone");
        palette.move_selection(1);
    }
    assert_eq!(palette.back(), Effect::CloseScope);
    assert_eq!(palette.query(), "other devices");
    palette.move_home();
    while !palette.query().is_empty() {
        palette.delete()
    }
    palette.insert("Notebook");
    assert!(palette.selected_item().is_none());
}
