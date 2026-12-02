use cue::{
    adapters::{Error, richclip},
    palette::{Action, Effect, Palette},
};
use serde_json::{Value, json};

const CLIPS: &[u8] = include_bytes!("fixtures/richclip-list.json");

#[test]
fn clipboard_labels_stay_in_list_order_and_duplicate_labels_restore_separate_items() {
    assert_eq!(richclip::LIST_ARGS, ["list", "--json", "--limit", "50"]);
    let items = richclip::list(Some(0), CLIPS).unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item.title.as_str())
            .collect::<Vec<_>>(),
        [
            "Synthetic note",
            "Synthetic note",
            "application/rtf",
            "Clipboard History"
        ]
    );
    assert_eq!(
        richclip::restore_args(&items[0].id),
        Ok(["restore", "de9a867c-dc31-4716-a25c-627485624704"])
    );
    assert_eq!(
        richclip::restore_args(&items[1].id),
        Ok(["restore", "32a627e4-44ed-4315-8d45-ccc94eec2b19"])
    );
    assert!(
        items
            .iter()
            .all(|item| item.subtitle.is_empty() && item.metadata.is_empty())
    );
    assert_eq!(items[0].preview_details, ["text/plain"]);
    assert_eq!(items[1].preview_details, ["image/png"]);
    assert_eq!(items[2].preview_details, ["application/rtf"]);
    assert_eq!(items[1].primary, Action::Run("restore".into()));
    assert_eq!(items[3].primary, Action::Scope("Clipboard History".into()));
}

#[test]
fn clipboard_failures_never_expose_content_or_turn_into_successful_actions() {
    assert_eq!(richclip::restore(Some(0)), Ok(()));
    assert_eq!(richclip::restore(Some(1)), Err(Error::Unavailable));
    assert_eq!(richclip::restore(Some(2)), Err(Error::StaleTarget));
    assert!(matches!(
        richclip::list(Some(0), b"private child output"),
        Err(Error::InvalidResponse)
    ));
    assert!(matches!(
        richclip::list(Some(1), CLIPS),
        Err(Error::Unavailable)
    ));
    assert!(matches!(
        richclip::list(Some(2), CLIPS),
        Err(Error::Unavailable)
    ));
    assert_eq!(richclip::restore(None), Err(Error::Unavailable));
    assert_eq!(richclip::restore_args("scope"), Err(Error::StaleTarget));
    assert_eq!(
        richclip::restore_args("item:--help"),
        Err(Error::StaleTarget)
    );
    let fixture: Value = serde_json::from_slice(CLIPS).unwrap();
    let many = serde_json::to_vec(&vec![&fixture[0]; 51]).unwrap();
    assert!(matches!(
        richclip::list(Some(0), &many),
        Err(Error::InvalidResponse)
    ));
}

#[test]
fn scoped_search_restores_the_selected_duplicate_by_id() {
    let mut palette = Palette::empty();
    let snapshot = palette.start_snapshot("clipboard");
    palette.finish_snapshot(snapshot, Ok(richclip::list(Some(0), CLIPS).unwrap()));
    palette.insert("Clipboard History");
    assert_eq!(palette.activate(false), Effect::Stay);
    assert_eq!(palette.scope_label(), Some("Clipboard History"));
    palette.insert("Synthetic note");
    palette.move_selection(1);
    let Effect::Run {
        provider,
        id,
        action,
    } = palette.activate(false)
    else {
        panic!("expected the second clipboard history item");
    };
    assert_eq!(provider, "clipboard");
    assert_eq!(action, "restore");
    assert_eq!(
        richclip::restore_args(&id),
        Ok(["restore", "32a627e4-44ed-4315-8d45-ccc94eec2b19"])
    );
    assert_eq!(palette.back(), Effect::Stay);
    assert_eq!(palette.scope_label(), None);
}

#[test]
fn full_multiline_clipboard_labels_are_searchable() {
    let mut row: Value = serde_json::from_slice::<Vec<Value>>(CLIPS)
        .unwrap()
        .remove(0);
    row["label"] = json!(format!("{}\nsecond line", "é".repeat(200)));
    let items = richclip::list(Some(0), &serde_json::to_vec(&[&row]).unwrap()).unwrap();
    let mut palette = Palette::empty();
    let snapshot = palette.start_snapshot("clipboard");
    palette.finish_snapshot(snapshot, Ok(items));
    palette.insert("second line");
    let selected = palette
        .selected_item()
        .expect("matched words after the newline");
    assert_eq!(selected.title, format!("{} second line", "é".repeat(200)));
    assert_eq!(
        richclip::restore_args(&selected.id),
        Ok(["restore", "de9a867c-dc31-4716-a25c-627485624704"])
    );
}

#[test]
fn duplicate_or_invalid_clipboard_ids_are_rejected() {
    let row: Value = serde_json::from_slice::<Vec<Value>>(CLIPS)
        .unwrap()
        .remove(0);
    let duplicate = serde_json::to_vec(&[&row, &row]).unwrap();
    assert!(matches!(
        richclip::list(Some(0), &duplicate),
        Err(Error::InvalidResponse)
    ));
    assert!(matches!(
        richclip::list(Some(0), br#"[{"id":"--help","label":"unused"}]"#),
        Err(Error::InvalidResponse)
    ));
}

#[test]
fn format_details_use_only_list_metadata_and_do_not_replace_existing_labels() {
    let id = "de9a867c-dc31-4716-a25c-627485624704";
    let formats = json!([
        {"mime":"image/png", "size":20},
        {"mime":"image/tiff", "size":40},
        {"mime":"image/png", "size":20}
    ]);
    let rows = json!([
        {"id":id, "label":"", "formats":formats, "thumbnail":"/missing/ignored.png"},
        {"id":"32a627e4-44ed-4315-8d45-ccc94eec2b19", "label":null},
        {"id":"2a0ac97c-e921-4c95-95cc-eee749721ee2", "label":"A named note", "formats":formats}
    ]);
    let items = richclip::list(Some(0), &serde_json::to_vec(&rows).unwrap()).unwrap();
    assert_eq!(items[0].title, "image/png");
    assert_eq!(items[0].preview_details, ["image/png", "image/tiff"]);
    assert_eq!(richclip::restore_args(&items[0].id), Ok(["restore", id]));
    assert_eq!(items[1].title, "Clipboard item");
    assert!(items[1].preview_details.is_empty());
    assert_eq!(items[2].title, "A named note");
    let mut p = Palette::empty();
    let ticket = p.start_snapshot("clipboard");
    p.finish_snapshot(ticket, Ok(items));
    p.insert("tiff");
    assert_eq!(
        p.selected_title(),
        None,
        "detail-only metadata does not change ranking"
    );
}

#[test]
fn removal_is_confirmed_and_bound_to_the_selected_duplicate() {
    let mut palette = Palette::empty();
    palette.set_capacity(8);
    let ticket = palette.start_snapshot("clipboard");
    palette.finish_snapshot(ticket, Ok(richclip::list(Some(0), CLIPS).unwrap()));
    palette.insert("Synthetic note");
    palette.move_selection(1);
    let id = palette.selected_item().unwrap().id.clone();
    assert!(cue::render::details_actions_at(
        &palette, 840, 464, 802.0, 436.0
    ));
    assert!(!cue::render::details_actions_at(
        &palette, 840, 464, 630.0, 436.0
    ));
    assert_eq!(palette.activate(true), Effect::Stay);
    assert_eq!(palette.scope_label(), Some("Actions"));
    assert!(!cue::render::details_actions_at(
        &palette, 840, 464, 802.0, 436.0
    ));
    palette.insert("remove");
    assert_eq!(palette.selected_title(), Some("Remove from history"));
    assert_eq!(palette.activate(false), Effect::Stay);
    assert!(palette.confirming_removal());
    palette.back();
    assert!(!palette.confirming_removal());
    palette.back();
    assert_eq!(palette.query(), "Synthetic note");
    assert_eq!(palette.selected_item().unwrap().id, id);
    palette.activate(true);
    assert_eq!(palette.activate(false), Effect::Stay);
    assert_eq!(
        palette.activate(false),
        Effect::Run {
            provider: "clipboard",
            id: id.clone(),
            action: "delete".into(),
        }
    );
    assert_eq!(
        richclip::delete_args(&id),
        Ok(["delete", "32a627e4-44ed-4315-8d45-ccc94eec2b19"])
    );
    palette.finish_removal("clipboard", &id);
    assert_eq!(palette.query(), "Synthetic note");
    assert_ne!(palette.selected_item().unwrap().id, id);
    assert_eq!(palette.visible_rows().count(), 1);
}
