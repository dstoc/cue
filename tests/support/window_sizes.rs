use super::*;

fn sizes(rows: [(&str, u16, u16); 3]) -> WindowSizes {
    rows.map(|(id, width, height)| (id.to_owned(), (width, height)))
        .into()
}

fn choose<'a>(chrome: &chrome::WindowDimensions, stile: &'a WindowSizes) -> Option<&'a str> {
    window_by_size(chrome, "source", stile, "AA", "target")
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
            window_by_size(&chrome, "source", &stile, "AA", "decoy"),
            Some("MM")
        );
        assert_eq!(
            window_by_size(&chrome, "source", &stile, "AA", "missing"),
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
            let second = window_by_size(&chrome, "first", &stile, first, "second")?;
            Some((first.as_str(), second))
        })
        .collect();
    assert_eq!(assignments, [("B", "A")]);
}
