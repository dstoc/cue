use cue::{
    adapters::{Error, chrome},
    palette::{Action, Effect, Palette},
};
use serde_json::{Value, json};

const TABS: &[u8] = include_bytes!("fixtures/chromectl-v1/tabs.json");
const TABS_PARTIAL: &[u8] = include_bytes!("fixtures/chromectl-v1/tabs-partial.json");
const FOCUS: &[u8] = include_bytes!("fixtures/chromectl-v1/focus.json");
const FOCUS_PARTIAL: &[u8] = include_bytes!("fixtures/chromectl-v1/focus-partial.json");
const STALE: &[u8] = include_bytes!("fixtures/chromectl-v1/stale_target.json");
const NOT_CONNECTED: &[u8] = include_bytes!("fixtures/chromectl-v1/not_connected.json");
const TIMEOUT: &[u8] = include_bytes!("fixtures/chromectl-v1/timeout.json");
const UNAVAILABLE: &[u8] = include_bytes!("fixtures/chromectl-v1/unavailable.json");

#[test]
fn chrome_uses_recency_and_keeps_same_numbered_tabs_from_distinct_connections() {
    assert_eq!(chrome::LIST_ARGS, ["tabs", "--json"]);
    let snapshot = chrome::tabs(Some(0), TABS).unwrap();
    assert_eq!(snapshot.notice(), None);
    let items = snapshot.items;
    assert_eq!(
        items
            .iter()
            .map(|item| item.title.as_str())
            .collect::<Vec<_>>(),
        ["Notes", "Reference", "Archive", "Chrome Tabs"]
    );
    assert_eq!(items[0].subtitle, "about:blank");
    assert_ne!(items[0].id, items[1].id);
    assert_ne!(items[0].metadata, items[1].metadata);
    assert_eq!(items[3].primary, Action::Scope("Chrome Tabs".into()));
}

#[test]
fn oversized_tab_snapshot_has_a_specific_palette_notice() {
    let mut palette = Palette::empty();
    let ticket = palette.start_snapshot("chrome");
    palette.finish_snapshot_with_notice(
        ticket,
        Err(cue::palette::LoadError::Unavailable),
        Some(chrome::load_error(Error::TooLarge)),
    );
    assert_eq!(
        palette.notices().collect::<Vec<_>>(),
        ["Chrome returned too much tab data to load."]
    );
    assert!(!palette.loading());
}

#[test]
fn chrome_passes_the_unmodified_reference_from_the_chosen_search_result() {
    let mut data: Value = serde_json::from_slice(TABS).unwrap();
    let reference = "tab:scope reference . 123; $(unused)";
    data["tabs"][0]["tab_ref"] = json!(reference);
    data["tabs"][0]["profile_label"] = json!("Engineering");
    let bytes = serde_json::to_vec(&data).unwrap();
    let mut palette = Palette::empty();
    let ticket = palette.start_snapshot("chrome");
    let snapshot = chrome::tabs(Some(0), &bytes).unwrap();
    assert_eq!(snapshot.items[0].metadata, ["Engineering"]);
    palette.finish_snapshot(ticket, Ok(snapshot.items));
    palette.insert("Engineering");
    let Effect::Run {
        provider,
        id,
        action,
    } = palette.activate(false)
    else {
        panic!("expected selected Chrome result")
    };
    assert_eq!((provider, action.as_str()), ("chrome", "focus"));
    assert_eq!(chrome::focus_args(&id), Ok(["focus", reference]));
    assert_eq!(chrome::focus_args("scope"), Err(Error::StaleTarget));
}

#[test]
fn partial_snapshot_keeps_available_rows_and_profiles_report_their_own_warning() {
    let snapshot = chrome::tabs(Some(0), TABS_PARTIAL).unwrap();
    assert_eq!(snapshot.items[0].title, "Reference");
    assert_eq!(snapshot.warnings.len(), 1);
    assert_eq!(snapshot.warnings[0].code, chrome::WarningCode::Timeout);
    assert_eq!(
        snapshot.warnings[0].profile_id,
        "d3a61272cddb8eebed9ecb43513dd363"
    );
    assert_eq!(
        snapshot.notice(),
        Some("Some Chrome profiles could not return tabs.")
    );
    let empty = br#"{"schema_version":1,"warnings":[],"tabs":[]}"#;
    assert_eq!(chrome::tabs(Some(0), empty).unwrap().items.len(), 1);
}

#[test]
fn tab_activation_and_window_request_are_distinct() {
    assert_eq!(
        chrome::focus(Some(0), FOCUS),
        Ok(chrome::Focus::WindowRequested)
    );
    let partial = chrome::focus(Some(0), FOCUS_PARTIAL).unwrap();
    assert_eq!(partial, chrome::Focus::TabActivatedOnly);
    assert_eq!(
        partial.notice(),
        Some("Chrome activated the tab. The window focus request failed.")
    );
    let mut result: Value = serde_json::from_slice(FOCUS_PARTIAL).unwrap();
    result["warnings"] = json!([]);
    assert_eq!(
        chrome::focus(Some(0), &serde_json::to_vec(&result).unwrap()),
        Err(Error::InvalidResponse)
    );
    result["tab_activated"] = json!(false);
    result["window_focus_requested"] = json!(true);
    assert_eq!(
        chrome::focus(Some(0), &serde_json::to_vec(&result).unwrap()),
        Err(Error::InvalidResponse)
    );
}

#[test]
fn chromectl_exit_status_and_v1_payload_must_agree() {
    for (fixture, error) in [
        (STALE, Error::StaleTarget),
        (NOT_CONNECTED, Error::NotConnected),
        (TIMEOUT, Error::TimedOut),
        (UNAVAILABLE, Error::Unavailable),
    ] {
        assert_eq!(chrome::focus(Some(1), fixture), Err(error));
        assert!(matches!(chrome::tabs(Some(1), fixture), Err(e) if e == error));
        assert_eq!(chrome::focus(Some(0), fixture), Err(Error::InvalidResponse));
    }
    assert!(matches!(
        chrome::tabs(Some(1), TABS),
        Err(Error::InvalidResponse)
    ));
    assert!(matches!(
        chrome::tabs(Some(2), &[]),
        Err(Error::InvalidCommand)
    ));
    assert!(matches!(
        chrome::tabs(Some(2), NOT_CONNECTED),
        Err(Error::InvalidResponse)
    ));
    assert!(matches!(chrome::tabs(None, TABS), Err(Error::Unavailable)));
    assert!(matches!(
        chrome::tabs(Some(7), TABS),
        Err(Error::Unavailable)
    ));
    let v2 = br#"{"schema_version":2,"tabs":[],"warnings":[]}"#;
    assert!(matches!(
        chrome::tabs(Some(0), v2),
        Err(Error::InvalidResponse)
    ));
    assert_eq!(
        chrome::focus_error(Error::TimedOut),
        "Chrome did not answer in time. The tab may already be active."
    );
}

#[test]
fn incomplete_tabs_and_duplicate_targets_cannot_enter_the_palette() {
    for (field, replacement) in [
        ("tab_ref", json!("")),
        ("profile_id", json!("")),
        ("window_id", json!(0)),
        ("tab_id", json!(0)),
        ("active", json!(null)),
    ] {
        let mut data: Value = serde_json::from_slice(TABS).unwrap();
        data["tabs"][0][field] = replacement;
        assert!(matches!(
            chrome::tabs(Some(0), &serde_json::to_vec(&data).unwrap()),
            Err(Error::InvalidResponse)
        ));
    }
    let mut data: Value = serde_json::from_slice(TABS).unwrap();
    data["tabs"][2]["tab_ref"] = data["tabs"][0]["tab_ref"].clone();
    assert!(matches!(
        chrome::tabs(Some(0), &serde_json::to_vec(&data).unwrap()),
        Err(Error::InvalidResponse)
    ));
}

#[test]
fn mixed_success_and_failure_envelopes_are_rejected_for_both_exit_codes() {
    let mut payload: Value = serde_json::from_slice(TABS).unwrap();
    payload["error"] = json!({"code": "unavailable", "message": "private diagnostic"});
    let bytes = serde_json::to_vec(&payload).unwrap();
    for status in [0, 1] {
        assert!(matches!(
            chrome::tabs(Some(status), &bytes),
            Err(Error::InvalidResponse)
        ));
    }
}

#[test]
fn single_window_restore_requires_distinct_titles_and_an_inactive_exact_tab() {
    let sample = serde_json::json!({
        "schema_version": 1, "warnings": [],
        "tabs": [
            {"tab_ref": "old", "profile_id": "P", "profile_label": null, "window_id": 2,
             "tab_id": 1, "active": true, "title": "Original", "url": "", "last_accessed_ms": null},
            {"tab_ref": "next", "profile_id": "P", "profile_label": null, "window_id": 2,
             "tab_id": 2, "active": false, "title": "Selected", "url": "", "last_accessed_ms": null}
        ]
    });
    let observe = |value: &serde_json::Value, selected| {
        chrome::tab_title_transition(
            Some(0),
            &serde_json::to_vec(value).unwrap(),
            "P",
            2,
            selected,
        )
    };
    assert_eq!(
        observe(&sample, "next"),
        Some(("Original".into(), "Selected".into()))
    );
    assert_eq!(observe(&sample, "old"), None);
    for (field, value) in [
        ("title", serde_json::json!("Original")),
        ("title", serde_json::json!("")),
        ("profile_id", serde_json::json!("decoy")),
        ("window_id", serde_json::json!(3)),
        ("active", serde_json::json!(true)),
    ] {
        let mut changed = sample.clone();
        changed["tabs"][1][field] = value;
        assert_eq!(observe(&changed, "next"), None);
    }
}
