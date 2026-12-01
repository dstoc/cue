use cue::{
    adapters::{Error, chrome, recent},
    palette::{Action, Icon},
};
use serde_json::{Value, json};

const RECENT: &[u8] = include_bytes!("fixtures/chromectl-v1/recent.json");
const EMPTY: &[u8] = include_bytes!("fixtures/chromectl-v1/recent-empty.json");
const PARTIAL: &[u8] = include_bytes!("fixtures/chromectl-v1/recent-partial.json");
const MIXED: &[u8] = include_bytes!("fixtures/chromectl-v1/recent-mixed-permission.json");
const OFF: &[u8] = include_bytes!("fixtures/chromectl-v1/recent-permission-denied.json");
const RESTORE_TAB: &[u8] = include_bytes!("fixtures/chromectl-v1/restore-tab.json");
const RESTORE_WINDOW: &[u8] = include_bytes!("fixtures/chromectl-v1/restore-window.json");
const RESTORE_OFF: &[u8] = include_bytes!("fixtures/chromectl-v1/restore-permission-denied.json");
const RESTORE_STALE: &[u8] = include_bytes!("fixtures/chromectl-v1/restore-stale-target.json");
const TIMEOUT: &[u8] = include_bytes!("fixtures/chromectl-v1/timeout.json");
const DISCONNECTED: &[u8] = include_bytes!("fixtures/chromectl-v1/not_connected.json");

fn snapshot() -> Value {
    serde_json::from_slice(RECENT).unwrap()
}

#[test]
fn shows_each_top_level_session_once_and_restores_its_exact_ref_and_kind() {
    assert_eq!(recent::LIST_ARGS, ["recent", "--json"]);
    let mut data = snapshot();
    let window_ref = "session-tab: opaque $() /ref";
    data["sessions"][1]["session_ref"] = json!(window_ref);
    data["sessions"][1]["profile_label"] = json!("Other profile");
    data["sessions"][1]["last_modified_s"] = json!(1_700_000_002);
    let list = recent::list(Some(0), &serde_json::to_vec(&data).unwrap()).unwrap();
    assert_eq!(list.notice, None);
    let [window, tab] = list.items.as_slice() else {
        panic!("expected a closed window and a closed tab")
    };
    assert_eq!(window.icon, Icon::Window);
    assert_eq!(tab.icon, Icon::Tab);
    assert_eq!(window.title, "Closed window (2 tabs)");
    assert!(window.subtitle.is_empty());
    assert_eq!(window.metadata, ["Other profile"]);
    assert_eq!(tab.title, "Notebook");
    assert_eq!(tab.subtitle, "about:blank#notebook");
    assert_eq!(
        tab.metadata,
        [data["sessions"][0]["profile_id"].as_str().unwrap()]
    );
    for row in [window, tab] {
        assert_eq!(row.scope, recent::SCOPE);
        assert_eq!(row.primary, Action::Run("restore".into()));
        assert_eq!(chrome::focus_args(&row.id), Err(Error::StaleTarget));
    }
    assert_eq!(
        recent::restore_args(&window.id),
        Ok(["restore", window_ref])
    );
    assert_eq!(
        recent::restore_args(&tab.id),
        Ok([
            "restore",
            data["sessions"][0]["session_ref"].as_str().unwrap()
        ])
    );
    assert_eq!(
        recent::restored(&window.id, Some(0), RESTORE_WINDOW),
        Ok(())
    );
    assert_eq!(recent::restored(&tab.id, Some(0), RESTORE_TAB), Ok(()));
    assert_eq!(
        recent::restored(&window.id, Some(0), RESTORE_TAB),
        Err(Error::InvalidResponse)
    );
    assert_eq!(
        recent::restored(&tab.id, Some(0), RESTORE_WINDOW),
        Err(Error::InvalidResponse)
    );
}

#[test]
fn tab_metadata_can_be_null_and_a_window_never_exposes_child_tabs() {
    let mut data = snapshot();
    data["sessions"][0]["title"] = Value::Null;
    data["sessions"][0]["url"] = Value::Null;
    data["sessions"][1]["tab_count"] = json!(1);
    data["sessions"][1]["tabs"] = json!([{"title":"private child","url":"private child URL"}]);
    let list = recent::list(Some(0), &serde_json::to_vec(&data).unwrap()).unwrap();
    assert_eq!(list.items[0].title, "Closed tab");
    assert!(list.items[0].subtitle.is_empty());
    assert_eq!(list.items[1].title, "Closed window (1 tab)");
    assert!(list.items[1].subtitle.is_empty());
    assert_eq!(
        list.items[1].metadata,
        [data["sessions"][1]["profile_id"].as_str().unwrap()]
    );
    data["sessions"][0]["url"] = json!("about:blank#fallback");
    let list = recent::list(Some(0), &serde_json::to_vec(&data).unwrap()).unwrap();
    assert_eq!(list.items[0].title, "about:blank#fallback");
}

#[test]
fn distinguishes_empty_enabled_partial_permission_and_all_off() {
    let list = recent::list(Some(0), EMPTY).unwrap();
    assert!(list.items.is_empty());
    assert_eq!(list.notice, None);
    for (fixture, expected) in [
        (MIXED, "Recently Closed is off in some Chrome profiles."),
        (
            PARTIAL,
            "Some Chrome profiles could not return recently closed entries.",
        ),
    ] {
        let list = recent::list(Some(0), fixture).unwrap();
        assert_eq!(list.items[0].title, "Notebook");
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.notice, Some(expected));
    }
    let mut mixed: Value = serde_json::from_slice(MIXED).unwrap();
    mixed["sessions"] = json!([]);
    mixed["warnings"]
        .as_array_mut()
        .unwrap()
        .push(json!({"profile_id":"other","code":"timeout","message":"private diagnostic"}));
    let list = recent::list(Some(0), &serde_json::to_vec(&mixed).unwrap()).unwrap();
    assert!(list.items.is_empty());
    assert_eq!(
        list.notice,
        Some("Some profiles have Recently Closed access off or could not respond.")
    );
    assert_eq!(
        recent::list(Some(1), OFF).err(),
        Some(Error::PermissionDenied)
    );
    assert_eq!(
        recent::list_error(Error::PermissionDenied),
        "Recently Closed is off in the connected profiles."
    );
}

#[test]
fn oversized_recent_snapshots_have_a_size_specific_notice() {
    assert_eq!(
        recent::list_error(Error::TooLarge),
        "Recently Closed data is too large to load."
    );
    assert_ne!(
        recent::list_error(Error::TooLarge),
        recent::list_error(Error::InvalidResponse)
    );
}

#[test]
fn rejects_conflicting_exit_statuses_and_handles_unknown_restore_outcomes() {
    let id = &recent::list(Some(0), RECENT).unwrap().items[0].id;
    for (bytes, error) in [
        (RESTORE_OFF, Error::PermissionDenied),
        (RESTORE_STALE, Error::StaleTarget),
        (TIMEOUT, Error::TimedOut),
    ] {
        assert_eq!(recent::restored(id, Some(1), bytes), Err(error));
        assert_eq!(
            recent::restored(id, Some(0), bytes),
            Err(Error::InvalidResponse)
        );
    }
    assert_eq!(
        recent::restore_error(Error::TimedOut),
        "Chrome did not answer in time. The entry may already have been restored."
    );
    assert_eq!(
        recent::list(Some(1), DISCONNECTED).err(),
        Some(Error::NotConnected)
    );
    assert_eq!(
        recent::list(Some(2), &[]).err(),
        Some(Error::InvalidCommand)
    );
    assert_eq!(
        recent::list(Some(2), EMPTY).err(),
        Some(Error::InvalidResponse)
    );
    assert_eq!(
        recent::restored(id, Some(1), RESTORE_TAB),
        Err(Error::InvalidResponse)
    );
    for reply in [
        json!({"schema_version":2,"kind":"tab","restored":true}),
        json!({"schema_version":1,"kind":"tab","restored":false}),
        json!({"schema_version":1,"kind":"other","restored":true}),
        json!({"schema_version":1,"tab_activated":true,"window_focus_requested":true,"warnings":[]}),
    ] {
        assert_eq!(
            recent::restored(id, Some(0), &serde_json::to_vec(&reply).unwrap()),
            Err(Error::InvalidResponse)
        );
    }
}

#[test]
fn invalid_rows_and_foreign_action_ids_never_select_a_session() {
    for (index, name, value) in [
        (0, "session_ref", json!("")),
        (0, "session_ref", json!("nul\0ref")),
        (0, "session_ref", json!("--json")),
        (0, "profile_id", json!("")),
        (0, "tab_count", json!(2)),
        (0, "last_modified_s", json!(-1)),
        (1, "title", json!("private title")),
        (1, "url", json!("private url")),
        (1, "tab_count", json!(0)),
    ] {
        let mut data = snapshot();
        data["sessions"][index][name] = value;
        assert_eq!(
            recent::list(Some(0), &serde_json::to_vec(&data).unwrap()).err(),
            Some(Error::InvalidResponse)
        );
    }
    let mut data = snapshot();
    data["sessions"][1]["session_ref"] = data["sessions"][0]["session_ref"].clone();
    assert_eq!(
        recent::list(Some(0), &serde_json::to_vec(&data).unwrap()).err(),
        Some(Error::InvalidResponse)
    );
    for id in [
        "scope",
        "tab:live-id",
        "item:clipboard",
        "session-tab:",
        "session-window:nul\0ref",
    ] {
        assert_eq!(recent::restore_args(id), Err(Error::StaleTarget));
    }
}

#[test]
fn applies_the_25_entry_limit_to_each_profile() {
    let mut data = snapshot();
    let mut tab = data["sessions"][0].clone();
    let rows = data["sessions"].as_array_mut().unwrap();
    rows.clear();
    for index in 0..25 {
        tab["session_ref"] = json!(format!("opaque {index}"));
        rows.push(tab.clone());
    }
    tab["session_ref"] = json!("26th opaque reference");
    rows.push(tab);
    assert_eq!(
        recent::list(Some(0), &serde_json::to_vec(&data).unwrap()).err(),
        Some(Error::InvalidResponse)
    );
    data["sessions"][25]["profile_id"] = json!("second connection");
    let list = recent::list(Some(0), &serde_json::to_vec(&data).unwrap()).unwrap();
    assert_eq!(list.items.len(), 26);
}
