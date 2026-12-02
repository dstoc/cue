use super::*;

fn sizes(rows: [(&str, u16, u16); 3]) -> WindowSizes {
    rows.map(|(id, width, height)| (id.to_owned(), (width, height)))
        .into()
}

fn choose<'a>(chrome: &chrome::WindowDimensions, stile: &'a WindowSizes) -> Option<&'a str> {
    window_by_size(chrome, stile, Some(("source", "AA")), "target", false)
}

#[test]
fn learns_the_frame_from_the_focused_pair_and_returns_the_matching_id() {
    let stile = sizes([("ZZ", 723, 411), ("AA", 561, 321), ("MM", 641, 367)]);
    // The first offset comes from the two-output fixture. The other values exercise
    // different frame conventions with the same three window identities.
    for (width, height) in [(32, 42), (20, 20), (0, 0), (0, 34)] {
        let chrome = sizes([
            ("decoy", 641 + width, 367 + height),
            ("target", 723 + width, 411 + height),
            ("source", 561 + width, 321 + height),
        ]);
        assert_eq!(choose(&chrome, &stile), Some("ZZ"));
        assert_eq!(
            window_by_size(&chrome, &stile, Some(("source", "AA")), "decoy", false),
            Some("MM")
        );
        assert_eq!(
            window_by_size(&chrome, &stile, Some(("source", "AA")), "missing", false),
            None
        );
    }
}

#[test]
fn requires_one_comparable_set_and_rejects_equal_or_nearby_competitors() {
    let base = sizes([
        ("source", 593, 363),
        ("target", 755, 453),
        ("decoy", 673, 409),
    ]);
    let native = sizes([("AA", 561, 321), ("ZZ", 723, 411), ("MM", 641, 367)]);
    let mut incomplete = native.clone();
    incomplete.remove("MM");
    assert_eq!(choose(&base, &incomplete), None);
    let mut changed_frame = base.clone();
    changed_frame.insert("decoy".into(), (661, 387));
    assert_eq!(choose(&changed_frame, &native), None);
    for (width, height) in [(723, 411), (724, 412), (751, 411), (723, 425)] {
        let mut chrome = base.clone();
        let mut stile = native.clone();
        chrome.insert("decoy".into(), (width + 32, height + 42));
        stile.insert("MM".into(), (width, height));
        assert_eq!(choose(&chrome, &stile), None);
    }
    let mut smaller_outer = base;
    smaller_outer.insert("source".into(), (560, 321));
    assert_eq!(choose(&smaller_outer, &native), None);
}

#[test]
fn only_one_assignment_fits_two_reported_window_sizes() {
    // Test the arithmetic separately from the live eligibility checks. These two size pairs
    // were reported on Wayland. No window identifiers or focused pair came with the sample.
    let chrome: chrome::WindowDimensions = [
        ("first".to_owned(), (1804, 1382)),
        ("second".to_owned(), (1385, 1044)),
    ]
    .into();
    let stile: WindowSizes = [
        ("A".to_owned(), (1353, 1002)),
        ("B".to_owned(), (1772, 1340)),
    ]
    .into();
    // Try both possible counterparts for the first browser window. Only one translation
    // explains both windows, so it also determines the counterpart of the second window.
    let assignments: Vec<_> = stile
        .keys()
        .filter_map(|first| {
            let second = window_by_size(&chrome, &stile, Some(("first", first)), "second", false)?;
            Some((first.as_str(), second))
        })
        .collect();
    assert_eq!(assignments, [("B", "A")]);
    assert_eq!(
        window_by_size(&chrome, &stile, None, "first", true),
        Some("B")
    );
    assert_eq!(
        window_by_size(&chrome, &stile, None, "second", true),
        Some("A")
    );
}

#[test]
fn unanchored_assignment_checks_both_axes_for_every_window() {
    // Shared widths, opposite ordering on height, and a signed offset all preserve a
    // single assignment. The opaque IDs themselves carry no ordering information.
    let native = sizes([
        ("third", 1200, 500),
        ("second", 900, 800),
        ("first", 900, 600),
    ]);
    let chrome = sizes([("x", 888, 625), ("y", 1188, 525), ("z", 888, 825)]);
    for (reference, id) in [("x", "first"), ("z", "second"), ("y", "third")] {
        assert_eq!(
            window_by_size(&chrome, &native, None, reference, true),
            Some(id)
        );
    }
    let mut mismatched = chrome.clone();
    mismatched.get_mut("y").unwrap().1 += 1;
    assert_eq!(window_by_size(&mismatched, &native, None, "x", true), None);
    let mut missing = native.clone();
    missing.remove("third");
    assert_eq!(window_by_size(&chrome, &missing, None, "z", true), None);
    assert_eq!(window_by_size(&chrome, &native, None, "closed", true), None);
}

#[test]
fn unanchored_assignment_rejects_competing_unselected_windows() {
    for competitor in [(900, 600), (902, 601)] {
        // The would-be target sorts between the two competitors and is distinct from both.
        let native = sizes([
            ("a", 900, 600),
            ("target", 901, 1100),
            ("c", competitor.0, competitor.1),
        ]);
        let chrome = native
            .iter()
            .map(|(id, (w, h))| (id.clone(), (w + 7, h + 11)))
            .collect();
        assert_eq!(window_by_size(&chrome, &native, None, "target", true), None);
    }
    let single: WindowSizes = [("a".into(), (900, 600))].into();
    assert_eq!(window_by_size(&single, &single, None, "a", true), None);
}

#[test]
fn single_window_size_corroborates_only_comparable_scales() {
    assert!(compatible_size((755, 453), (723, 411)));
    assert!(compatible_size((1804, 1382), (1772, 1340)));
    assert!(compatible_size((1385, 1044), (1353, 1002)));
    assert!(!compatible_size((755, 453), (530, 301)));
    assert!(!compatible_size((720, 450), (723, 411)));
    assert!(!compatible_size((755, 505), (723, 411)));
}
