use cue::palette::{Action, Effect, Item, LoadError, Palette};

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
fn on_demand_scope_loads_on_entry_and_hides_private_rows_after_escape() {
    let mut palette = Palette::empty();
    let live = palette.start_snapshot("chrome");
    palette.add_on_demand_scope(
        "recent",
        "Recently Closed",
        "No recently closed tabs or windows",
    );
    palette.set_capacity(8);
    palette.insert("Recent");
    palette.move_left();
    assert_eq!(palette.selected_title(), Some("Recently Closed"));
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
    palette.add_on_demand_scope("recent", "Recently Closed", EMPTY);
    assert!(palette.selected_item().is_none());
    palette.insert("recent");
    let Effect::LoadScope(first) = palette.activate(false) else {
        panic!("expected request")
    };
    assert_eq!(palette.back(), Effect::CloseScope);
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
