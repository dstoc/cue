use cue::adapters::{Error, chrome};
use serde_json::{Value, json};

// These four specimens are copied from dstoc/chromectl at 8a74690a0b5a6b81f44373316697c738e9115f62.
const WINDOWS: &[u8] = include_bytes!("fixtures/chromectl-windows-v1/windows.json");
const PARTIAL: &[u8] = include_bytes!("fixtures/chromectl-windows-v1/windows-partial.json");
const RECEIPT: &[u8] = include_bytes!("fixtures/chromectl-windows-v1/focus-window-receipt.json");
const UNKNOWN: &[u8] =
    include_bytes!("fixtures/chromectl-windows-v1/focus-window-receipt-unknown.json");
// dstoc/chromectl 8132930e6c61f6532ef96f1734fdaa349bd792c8, including an unmeasured window.
const WITH_DIMENSIONS: &[u8] =
    include_bytes!("fixtures/chromectl-windows-v1/windows-with-dimensions.json");

fn observed(data: &Value) -> Option<chrome::WindowObservation> {
    chrome::focused_window(Some(0), &serde_json::to_vec(data).unwrap())
}

fn changed(path: &str, replacement: Value) -> Value {
    let mut data: Value = serde_json::from_slice(WINDOWS).unwrap();
    *data.pointer_mut(path).unwrap() = replacement;
    data
}

fn measured_windows() -> Value {
    let mut data: Value = serde_json::from_slice(WITH_DIMENSIONS).unwrap();
    data["profiles"][0]["windows"][0]["width"] = json!(1);
    data["profiles"][0]["windows"][0]["height"] = json!(65535);
    data["profiles"][1]["windows"][1]["width"] = json!(970);
    data["profiles"][1]["windows"][1]["height"] = json!(640);
    data
}

#[test]
fn complete_dimensions_follow_window_lifetimes_across_profiles_and_resizes() {
    let mut data = measured_windows();
    let before = observed(&data).unwrap();
    let background = data["profiles"][0]["windows"][0]["window_ref"]
        .as_str()
        .unwrap();
    let measurements = before.window_dimensions().unwrap();
    assert_eq!(measurements.len(), 3);
    // These two normal windows share numeric ID 7 in different profiles.
    assert_eq!(measurements[background], (1, 65535));
    let focused = before.focused_ref().unwrap();
    assert_eq!(measurements[focused], (1280, 720));
    data["profiles"][1]["windows"][0]["width"] = json!(1440);
    assert_eq!(observed(&data), Some(before.clone()));
    data["profiles"][1]["windows"][0]["focused"] = json!(false);
    let resized = serde_json::to_vec(&data).unwrap();
    assert!(before.still_live(Some(0), &resized));
    assert_eq!(
        before.live_dimensions(Some(0), &resized).unwrap()[focused],
        (1440, 720)
    );

    data["profiles"][1]["windows"][0]["window_ref"] = json!("replacement");
    assert!(
        before
            .live_dimensions(Some(0), &serde_json::to_vec(&data).unwrap())
            .is_none()
    );
    assert!(before.live_dimensions(Some(1), &resized).is_none());
}

#[test]
fn incomplete_or_invalid_dimensions_preserve_ordinary_focus_and_lifetime_checks() {
    let original = chrome::focused_window(Some(0), WINDOWS).unwrap();
    for bytes in [WINDOWS, WITH_DIMENSIONS] {
        let next = chrome::focused_window(Some(0), bytes).unwrap();
        assert_eq!(original, next);
        assert!(next.window_dimensions().is_none());
        assert!(original.still_live(Some(0), bytes));
        assert!(original.live_dimensions(Some(0), bytes).is_none());
    }
    for field in ["width", "height"] {
        let mut data = measured_windows();
        data["profiles"][1]["windows"][0]
            .as_object_mut()
            .unwrap()
            .remove(field);
        for invalid in [
            None,
            Some(json!(0)),
            Some(json!(-1)),
            Some(json!(65536)),
            Some(json!(720.5)),
            Some(json!("720")),
            Some(json!(true)),
            Some(Value::Null),
        ] {
            if let Some(value) = invalid {
                data["profiles"][1]["windows"][0][field] = value;
            }
            let bytes = serde_json::to_vec(&data).unwrap();
            let next = chrome::focused_window(Some(0), &bytes).unwrap();
            assert_eq!(original, next);
            assert!(next.window_dimensions().is_none());
            assert!(original.still_live(Some(0), &bytes));
        }
    }
}

#[test]
fn complete_observations_compare_all_connections_and_ignore_wire_order() {
    assert_eq!(chrome::WINDOWS_ARGS, ["windows", "--json"]);
    let data: Value = serde_json::from_slice(WINDOWS).unwrap();
    let baseline = observed(&data).unwrap();
    assert_eq!(
        baseline.focused_ref(),
        data["profiles"][1]["windows"][0]["window_ref"].as_str()
    );
    let mut reordered = data.clone();
    reordered["profiles"][1]["windows"]
        .as_array_mut()
        .unwrap()
        .reverse();
    reordered["profiles"].as_array_mut().unwrap().reverse();
    assert_eq!(Some(&baseline), observed(&reordered).as_ref());

    // Each replacement leaves the focused window in place and its focused flag true.
    for modified in [
        changed("/profiles/0/focus_epoch", json!("another interval")),
        changed(
            "/profiles/1/focus_epoch",
            json!("focus returned after A-B-A"),
        ),
        changed("/profiles/0/windows/0/window_ref", json!("reopened")),
        changed("/profiles/1/windows/1/window_id", json!(12)),
        changed("/profiles/0/profile_id", json!("reconnected")),
        changed(
            "/profiles/1/profile_id",
            json!("focused connection replaced"),
        ),
        changed("/profiles/0/windows", json!([])),
        changed("/profiles", json!([data["profiles"][1]])),
    ] {
        let next = observed(&modified).unwrap();
        assert_eq!(baseline.focused_ref(), next.focused_ref());
        assert_ne!(baseline, next);
    }
}

#[test]
fn only_one_focused_normal_window_in_a_complete_valid_read_can_be_a_candidate() {
    let data: Value = serde_json::from_slice(WINDOWS).unwrap();
    assert!(chrome::focused_window(Some(0), PARTIAL).is_none());
    for status in [None, Some(1), Some(2)] {
        assert!(chrome::focused_window(status, WINDOWS).is_none());
    }
    for invalid in [
        changed("/profiles/1/windows/0/focused", json!(false)),
        changed("/profiles/0/windows/0/focused", json!(true)),
        changed("/profiles/1/windows/1/focused", json!(true)),
        changed(
            "/profiles/0/profile_id",
            data["profiles"][1]["profile_id"].clone(),
        ),
        changed("/profiles/0/profile_id", json!("")),
        changed("/profiles/0/focus_epoch", json!(null)),
        changed("/profiles/1/focus_epoch", json!("\n")),
        changed("/profiles/1/windows/1/window_id", json!(7)),
        changed("/profiles/0/windows/0/window_id", json!(-1)),
        changed("/profiles/0/windows/0/window_id", json!(2147483648_u64)),
        changed(
            "/profiles/0/windows/0/window_ref",
            data["profiles"][1]["windows"][0]["window_ref"].clone(),
        ),
        changed("/profiles/1/windows/0/window_ref", json!("bad\0reference")),
        changed("/profiles/0/windows/0/focused", json!(1)),
        changed("/schema_version", json!(2)),
    ] {
        assert!(observed(&invalid).is_none());
    }
    let mut mixed = data;
    mixed["error"] = json!({"code": "timeout", "message": "synthetic"});
    assert!(observed(&mixed).is_none());
}

#[test]
fn the_other_normal_window_can_be_in_the_same_profile_or_another_profile() {
    let data: Value = serde_json::from_slice(WINDOWS).unwrap();
    let same_profile = changed("/profiles/0/windows", json!([]));
    assert_eq!(
        observed(&same_profile).unwrap().other_window_ref(),
        data["profiles"][1]["windows"][1]["window_ref"].as_str(),
    );
    // Both profiles use numeric window ID 7. Only the opaque references distinguish them.
    let two_profiles = changed(
        "/profiles/1/windows",
        json!([data["profiles"][1]["windows"][0]]),
    );
    assert_eq!(
        observed(&two_profiles).unwrap().other_window_ref(),
        data["profiles"][0]["windows"][0]["window_ref"].as_str(),
    );
}

#[test]
fn one_or_three_windows_have_no_complement_and_two_require_a_known_source() {
    let mut data: Value = serde_json::from_slice(WINDOWS).unwrap();
    assert!(observed(&data).unwrap().other_window_ref().is_none());
    data["profiles"][0]["windows"] = json!([]);
    data["profiles"][1]["windows"][0]["focused"] = json!(false);
    let unfocused =
        chrome::window_observation(Some(0), &serde_json::to_vec(&data).unwrap()).unwrap();
    assert!(unfocused.other_window_ref().is_none());
    data["profiles"][1]["windows"][0]["focused"] = json!(true);
    data["profiles"][1]["windows"].as_array_mut().unwrap().pop();
    assert!(observed(&data).unwrap().other_window_ref().is_none());
}

#[test]
fn zero_focus_claims_preserve_the_roster_but_warnings_and_conflicts_reject_it() {
    let mut data = measured_windows();
    data["profiles"][1]["windows"][0]["focused"] = json!(false);
    let read =
        |value: &Value| chrome::window_observation(Some(0), &serde_json::to_vec(value).unwrap());
    let first = read(&data).unwrap();
    assert!(first.focused_ref().is_none());
    assert!(first.other_window_ref().is_none());
    assert!(observed(&data).is_none());
    assert_eq!(first.window_dimensions().unwrap().len(), 3);
    data["profiles"].as_array_mut().unwrap().reverse();
    assert_eq!(first, read(&data).unwrap());
    data["profiles"][0]["focus_epoch"] = json!("later interval");
    assert_ne!(first, read(&data).unwrap());
    data["profiles"][1]["windows"][0]["focused"] = json!(true);
    let after = serde_json::to_vec(&data).unwrap();
    assert!(first.still_live(Some(0), &after));
    assert_eq!(
        first.live_dimensions(Some(0), &after).as_ref(),
        first.window_dimensions()
    );
    data["profiles"][0]["windows"][0]["focused"] = json!(true);
    assert!(read(&data).is_none());
    assert!(
        first
            .live_dimensions(Some(0), &serde_json::to_vec(&data).unwrap())
            .is_none()
    );
    assert!(chrome::window_observation(Some(0), PARTIAL).is_none());
    assert!(chrome::window_observation(Some(1), WINDOWS).is_none());
}

#[test]
fn post_activation_read_allows_focus_to_move_but_requires_every_window_lifetime() {
    let original = chrome::focused_window(Some(0), WINDOWS).unwrap();
    let mut data = changed("/profiles/1/windows/0/focused", json!(false));
    let check = |value: &Value| original.still_live(Some(0), &serde_json::to_vec(value).unwrap());
    assert!(check(&data));
    data["profiles"][0]["windows"][0]["focused"] = json!(true);
    data["profiles"][0]["focus_epoch"] = json!("action time");
    assert!(check(&data));
    data["profiles"][1]["windows"][0]["focused"] = json!(true);
    assert!(!check(&data));
    assert!(!original.still_live(Some(0), PARTIAL));
    assert!(!original.still_live(Some(1), WINDOWS));
    for modified in [
        changed("/profiles/1/profile_id", json!("new connection")),
        changed("/profiles/1/windows", json!([])),
        changed("/profiles/0/windows/0/window_ref", json!("new lifetime")),
        changed("/profiles/1/windows/1/window_id", json!(7)),
    ] {
        assert!(!check(&modified));
    }
    let mut added_empty: Value = serde_json::from_slice(WINDOWS).unwrap();
    added_empty["profiles"].as_array_mut().unwrap().push(json!({
        "profile_id": "new empty profile", "focus_epoch": "initial", "windows": []
    }));
    assert!(!check(&added_empty));
}

#[test]
fn receipt_keeps_the_exact_opaque_reference_and_the_original_focus_outcome() {
    let reply = chrome::focus_with_receipt(Some(0), RECEIPT).unwrap();
    assert_eq!(reply.outcome, chrome::Focus::WindowRequested);
    let data: Value = serde_json::from_slice(WINDOWS).unwrap();
    assert_eq!(
        reply.activated_window_ref.unwrap(),
        data["profiles"][1]["windows"][1]["window_ref"]
    );
    let mut partial: Value =
        serde_json::from_slice(include_bytes!("fixtures/chromectl-v1/focus-partial.json")).unwrap();
    partial["activated_window_ref"] = json!("opaque reference . ; ");
    let reply =
        chrome::focus_with_receipt(Some(0), &serde_json::to_vec(&partial).unwrap()).unwrap();
    assert_eq!(
        reply.activated_window_ref.as_deref(),
        Some("opaque reference . ; ")
    );
    assert_eq!(reply.outcome, chrome::Focus::TabActivatedOnly);
    assert!(reply.outcome.notice().is_some());
    partial["warnings"] = json!([]);
    assert_eq!(
        chrome::focus_with_receipt(Some(0), &serde_json::to_vec(&partial).unwrap()),
        Err(Error::InvalidResponse)
    );
    assert_eq!(
        chrome::focus_with_receipt(
            Some(1),
            include_bytes!("fixtures/chromectl-v1/stale_target.json")
        ),
        Err(Error::StaleTarget)
    );
}

#[test]
fn unusable_receipt_preserves_a_successful_activation() {
    for bytes in [UNKNOWN, include_bytes!("fixtures/chromectl-v1/focus.json")] {
        let reply = chrome::focus_with_receipt(Some(0), bytes).unwrap();
        assert_eq!(reply.outcome, chrome::Focus::WindowRequested);
        assert!(reply.activated_window_ref.is_none());
    }
    let mut data: Value = serde_json::from_slice(RECEIPT).unwrap();
    for unusable in [
        json!(""),
        json!(" \t "),
        json!("bad\0reference"),
        json!(7),
        json!({"ref":"invalid"}),
    ] {
        data["activated_window_ref"] = unusable;
        let reply =
            chrome::focus_with_receipt(Some(0), &serde_json::to_vec(&data).unwrap()).unwrap();
        assert_eq!(reply.outcome, chrome::Focus::WindowRequested);
        assert!(reply.activated_window_ref.is_none());
    }
}

#[test]
fn singleton_tracks_its_lifetime_without_dimensions_or_focus() {
    let base = json!({"schema_version":1,"warnings":[],"profiles":[{"profile_id":"local",
        "focus_epoch":"before","windows":[{"window_id":9,"window_ref":"one","focused":false}]}]});
    let observation =
        |rows: &Value| chrome::window_observation(Some(0), &serde_json::to_vec(rows).unwrap());
    let initial = observation(&base).unwrap();
    assert_eq!(initial.single_window_ref(), Some("one"));
    assert!(initial.window_dimensions().is_none());

    let mut updated = base.clone();
    updated["profiles"][0]["focus_epoch"] = json!("after");
    updated["profiles"][0]["windows"][0]["focused"] = json!(true);
    updated["profiles"][0]["windows"][0]["width"] = json!(800);
    updated["profiles"][0]["windows"][0]["height"] = json!(600);
    let still_live = |rows: &Value| initial.still_live(Some(0), &serde_json::to_vec(rows).unwrap());
    assert!(still_live(&updated));

    let mut added = updated.clone();
    added["profiles"][0]["windows"]
        .as_array_mut()
        .unwrap()
        .push(json!({"window_id":10,"window_ref":"decoy","focused":false}));
    assert!(observation(&added).unwrap().single_window_ref().is_none());
    assert!(!still_live(&added));

    updated["profiles"][0]["windows"][0]["window_ref"] = json!("reopened");
    assert!(!still_live(&updated));
    updated["profiles"][0]["windows"] = json!([]);
    assert!(!still_live(&updated));
}
