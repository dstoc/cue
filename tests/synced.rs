use cue::{
    adapters::{Error, chrome, recent, synced},
    palette::{Action, Icon},
};
use serde_json::{Value, json};

const TABS: &[u8] = include_bytes!("fixtures/chromectl-v1/synced-tabs.json");
const EMPTY: &[u8] = include_bytes!("fixtures/chromectl-v1/synced-tabs-empty.json");
const PARTIAL: &[u8] = include_bytes!("fixtures/chromectl-v1/synced-tabs-partial.json");
const MIXED: &[u8] = include_bytes!("fixtures/chromectl-v1/synced-tabs-mixed-permission.json");
const OFF: &[u8] = include_bytes!("fixtures/chromectl-v1/synced-tabs-permission-denied.json");
const OPENED: &[u8] = include_bytes!("fixtures/chromectl-v1/open-synced.json");
const STALE: &[u8] = include_bytes!("fixtures/chromectl-v1/open-synced-stale.json");
const TIMEOUT: &[u8] = include_bytes!("fixtures/chromectl-v1/timeout.json");
const DISCONNECTED: &[u8] = include_bytes!("fixtures/chromectl-v1/not_connected.json");

fn snapshot() -> Value {
    serde_json::from_slice(TABS).unwrap()
}

fn tabs(data: &Value) -> Result<synced::Synced, Error> {
    synced::list(Some(0), &serde_json::to_vec(data).unwrap())
}

#[test]
fn groups_same_named_devices_by_profile_and_opens_the_exact_ref() {
    assert_eq!(synced::LIST_ARGS, ["synced-tabs", "--json"]);
    let data = snapshot();
    let list = synced::list(Some(0), TABS).unwrap();
    let [alpha, beta, phone_a, phone_b] = list.items.as_slice() else {
        panic!("expected two tabs and two device shortcuts")
    };
    assert_eq!(list.notice, None);
    assert_ne!(alpha.scope, beta.scope);
    for (i, (tab, device)) in [(alpha, phone_a), (beta, phone_b)].into_iter().enumerate() {
        let source = &data["tabs"][i];
        let profile = source["profile_id"].as_str().unwrap();
        assert_eq!(tab.title, "Notebook");
        assert_eq!(tab.subtitle, source["url"].as_str().unwrap());
        assert_eq!(tab.metadata, ["Phone", profile]);
        assert_eq!(tab.primary, Action::Run("open-synced".into()));
        assert_eq!(tab.icon, Icon::Tab);
        assert_eq!(device.scope, synced::SCOPE);
        assert_eq!(device.title, "Chrome on Phone");
        assert_eq!(device.metadata, [profile]);
        assert_eq!(device.primary, Action::EnterGroup);
        assert_eq!(device.id, tab.scope);
        assert_eq!(
            synced::open_args(&tab.id),
            Ok([
                "open-synced",
                source["synced_tab_ref"].as_str().unwrap(),
                "--json"
            ])
        );
        assert_eq!(synced::open_args(&device.id), Err(Error::StaleTarget));
        assert_eq!(chrome::focus_args(&tab.id), Err(Error::StaleTarget));
        assert_eq!(recent::restore_args(&tab.id), Err(Error::StaleTarget));
    }
}

#[test]
fn keeps_window_recency_and_groups_all_tabs_with_one_profile_and_device_name() {
    let mut data = snapshot();
    let opaque = "synced-tab:opaque / $() ref";
    data["tabs"][0]["synced_tab_ref"] = json!(opaque);
    data["tabs"][0]["title"] = json!("");
    data["tabs"][0]["profile_label"] = json!("Work");
    data["tabs"][0]["last_modified_s"] = json!(0);
    data["tabs"][0]["unrelated"] = json!("extra private data");
    data["tabs"][1]["profile_id"] = data["tabs"][0]["profile_id"].clone();
    data["tabs"][1]["profile_label"] = json!("Work");
    let list = tabs(&data).unwrap();
    let [newer, older, group] = list.items.as_slice() else {
        panic!("expected one tab per ref and a single shared device shortcut")
    };
    assert_eq!(newer.subtitle, "https://example.org/beta");
    assert_eq!(older.title, older.subtitle);
    assert_eq!(older.metadata, ["Phone", "Work"]);
    assert_eq!(older.scope, newer.scope);
    assert_eq!(group.metadata, ["Work"]);
    assert_eq!(
        synced::open_args(&older.id),
        Ok(["open-synced", opaque, "--json"])
    );
    for tab in [older, newer] {
        assert!(tab.preview_details.is_empty());
        assert!(tab.alternatives.is_empty());
    }
    data["tabs"][1]["last_modified_s"] = json!(0);
    assert_eq!(tabs(&data).unwrap().items[0].id, older.id);
}

#[test]
fn distinguishes_enabled_empty_permission_failures_and_usable_partial_results() {
    let empty = synced::list(Some(0), EMPTY).unwrap();
    assert!(empty.items.is_empty());
    assert_eq!(empty.notice, None);
    for (fixture, notice) in [
        (MIXED, "Synced Tabs is off in some Chrome profiles."),
        (
            PARTIAL,
            "Some Chrome profiles could not return synced tabs.",
        ),
    ] {
        let partial = synced::list(Some(0), fixture).unwrap();
        assert_eq!(partial.items.len(), 2);
        assert_eq!(partial.items[0].subtitle, "https://example.org/alpha");
        assert_eq!(partial.notice, Some(notice));
    }
    let mut mixed: Value = serde_json::from_slice(MIXED).unwrap();
    mixed["tabs"] = json!([]);
    mixed["warnings"]
        .as_array_mut()
        .unwrap()
        .push(json!({"profile_id":"other","code":"timeout","message":"secret error text"}));
    let empty = tabs(&mixed).unwrap();
    assert!(empty.items.is_empty());
    assert_eq!(
        empty.notice,
        Some("Some profiles have Synced Tabs access off or could not respond.")
    );
    for (status, fixture, error) in [
        (1, OFF, Error::PermissionDenied),
        (1, DISCONNECTED, Error::NotConnected),
        (1, TIMEOUT, Error::TimedOut),
        (2, &[][..], Error::InvalidCommand),
    ] {
        assert_eq!(synced::list(Some(status), fixture).err(), Some(error));
    }
    assert_eq!(
        synced::list_error(Error::PermissionDenied),
        "Synced Tabs is off in the connected profiles."
    );
    assert_eq!(
        synced::list_error(Error::InvalidCommand),
        "This chromectl version does not support Synced Tabs."
    );
    assert_ne!(
        synced::list_error(Error::TooLarge),
        synced::list_error(Error::InvalidResponse)
    );
}

#[test]
fn rejects_malformed_rows_credentials_and_rows_for_a_failed_profile() {
    for (field, value) in [
        ("synced_tab_ref", json!("--json")),
        ("synced_tab_ref", json!("\u{0000}")),
        ("synced_tab_ref", json!("  ")),
        ("profile_id", json!("")),
        ("device_name", Value::Null),
        ("last_modified_s", json!(-1)),
        ("url", json!("file:///private")),
        ("url", json!("https://user:password@example.org/")),
    ] {
        let mut data = snapshot();
        data["tabs"][0][field] = value;
        assert_eq!(
            tabs(&data).err(),
            Some(Error::InvalidResponse),
            "accepted {field}"
        );
    }
    let mut data = snapshot();
    data["tabs"][0]
        .as_object_mut()
        .unwrap()
        .remove("profile_label");
    assert_eq!(tabs(&data).err(), Some(Error::InvalidResponse));
    let mut data = snapshot();
    data["tabs"][1]["synced_tab_ref"] = data["tabs"][0]["synced_tab_ref"].clone();
    assert_eq!(tabs(&data).err(), Some(Error::InvalidResponse));
    let mut data: Value = serde_json::from_slice(MIXED).unwrap();
    data["tabs"][0]["profile_id"] = data["warnings"][0]["profile_id"].clone();
    assert_eq!(tabs(&data).err(), Some(Error::InvalidResponse));
    for id in [
        "scope",
        "device:Phone",
        "tab:live",
        "session-tab:closed",
        "synced-tab:",
        "synced-tab:--json",
        "synced-tab:x\0y",
    ] {
        assert_eq!(synced::open_args(id), Err(Error::StaleTarget));
    }
}

#[test]
fn accepts_only_a_confirmed_local_open_and_keeps_timeout_ambiguous() {
    assert_eq!(synced::opened(Some(0), OPENED), Ok(()));
    for (body, expected) in [
        (STALE, Error::StaleTarget),
        (OFF, Error::PermissionDenied),
        (TIMEOUT, Error::TimedOut),
    ] {
        assert_eq!(synced::opened(Some(1), body), Err(expected));
    }
    for reply in [
        json!({"schema_version":1,"opened":false}),
        json!({"schema_version":2,"opened":true}),
        json!({"schema_version":1,"restored":true,"kind":"tab"}),
    ] {
        assert_eq!(
            synced::opened(Some(0), &serde_json::to_vec(&reply).unwrap()),
            Err(Error::InvalidResponse)
        );
    }
    assert_eq!(
        synced::open_error(Error::TimedOut),
        "Chrome did not answer in time. The synced tab may already be open locally."
    );
}
