use super::*;
use std::{thread, time::Duration};

fn wire(steps: Vec<(Value, Value)>, test: impl FnOnce(&mut Desktop)) {
    let (client, server) = UnixStream::pair().unwrap();
    server
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let responder = thread::spawn(move || {
        let mut stream = BufReader::new(server);
        for (i, (command, response)) in steps.into_iter().enumerate() {
            let mut line = String::new();
            stream.read_line(&mut line).unwrap();
            let req: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(
                req,
                json!({"version":1,"id":i+1,"command":command,"warp":false})
            );
            writeln!(stream.get_mut(), "{response}").unwrap();
        }
        // Any unexpected focus request is a failure, even if the client ignores its reply.
        assert_eq!(stream.read_line(&mut String::new()).unwrap(), 0);
    });
    let mut desktop = Desktop {
        reader: BufReader::new(client),
        next_id: 1,
        healthy: true,
    };
    test(&mut desktop);
    drop(desktop);
    responder.join().unwrap();
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(2)
}

fn reply(id: u64, revision: u64, result: Value) -> Value {
    json!({"id":id,"version":1,"instance":"stile-7","revision":revision,"ok":true,"result":result})
}

fn get(what: &str) -> Value {
    json!({"op":"get","what":what})
}

fn state(id: u64, revision: u64, target: &str) -> Value {
    reply(
        id,
        revision,
        json!({"instance":"stile-7","revision":revision, "locked":false,
                   "exclusive_layer_focus":false,"focused_window":target}),
    )
}

fn window(focused: bool) -> Value {
    json!({"id":"A","parent":null,"workspace":1,"visible":true,"app_id":"chromium-browser","focused":focused})
}

fn candidate() -> Ordinary {
    Ordinary {
        id: "A".into(),
        instance: "stile-7".into(),
        revision: 3,
        app: "chromium-browser".into(),
    }
}

#[test]
fn learns_and_rechecks_the_same_window_across_an_overlay() {
    wire(
        vec![
            (get("state"), state(1, 3, "A")),
            (get("focused"), reply(2, 3, json!({"window":window(true)}))),
            (get("state"), state(3, 6, "B")),
            (get("windows"), reply(4, 6, json!([window(false)]))),
            (
                json!({"op":"focus_window","window":"A"}),
                reply(5, 7, json!({"changed":true})),
            ),
        ],
        |desktop| {
            let learned = desktop.ordinary(deadline()).unwrap();
            assert_eq!(learned, candidate());
            assert!(desktop.focus_if_live(&learned, None, deadline()));
        },
    );
}

#[test]
fn rejects_transitions_and_disqualified_windows_before_focus() {
    for field in ["locked", "exclusive_layer_focus"] {
        let mut unavailable = state(1, 3, "B");
        unavailable["result"][field] = json!(true);
        wire(vec![(get("state"), unavailable)], |desktop| {
            assert!(!desktop.focus_if_live(&candidate(), None, deadline()));
        });
    }
    let mut other_instance = state(1, 3, "B");
    other_instance["instance"] = json!("other");
    other_instance["result"]["instance"] = json!("other");
    wire(vec![(get("state"), other_instance)], |desktop| {
        assert!(!desktop.focus_if_live(&candidate(), None, deadline()));
    });
    for change in [
        json!({"app_id":"chromium-browser-lookalike"}),
        json!({"parent":"modal"}),
        json!({"visible":false}),
        json!({"id":"replacement"}),
        json!({"workspace":null}),
    ] {
        let mut changed = window(false);
        changed
            .as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        wire(
            vec![
                (get("state"), state(1, 4, "B")),
                (get("windows"), reply(2, 4, json!([changed]))),
            ],
            |desktop| {
                assert!(!desktop.focus_if_live(&candidate(), None, deadline()));
            },
        );
    }
    wire(
        vec![
            (get("state"), state(1, 4, "B")),
            (get("windows"), reply(2, 5, json!([window(false)]))),
        ],
        |desktop| {
            assert!(!desktop.focus_if_live(&candidate(), None, deadline()));
        },
    );
}

#[test]
fn declines_unmatched_reply_ids_and_sampling_across_revisions() {
    wire(vec![(get("state"), state(9, 3, "A"))], |desktop| {
        assert!(desktop.ordinary(deadline()).is_none());
        assert!(!desktop.focus_if_live(&candidate(), None, deadline()));
    });
    wire(
        vec![
            (get("state"), state(1, 3, "A")),
            (get("focused"), reply(2, 4, json!({"window":window(true)}))),
        ],
        |desktop| {
            assert!(desktop.ordinary(deadline()).is_none());
        },
    );
}

#[test]
fn declines_duplicate_ids_and_expired_requests() {
    wire(
        vec![
            (get("state"), state(1, 4, "B")),
            (
                get("windows"),
                reply(2, 4, json!([window(false), window(false)])),
            ),
        ],
        |desktop| {
            assert!(!desktop.focus_if_live(&candidate(), None, deadline()));
        },
    );
    wire(vec![], |desktop| {
        assert!(desktop.ordinary(Instant::now()).is_none())
    });
}

#[test]
fn incomplete_and_oversized_lines_cannot_trigger_a_later_action() {
    for large in [false, true] {
        let (client, mut server) = UnixStream::pair().unwrap();
        let mut desktop = Desktop {
            reader: BufReader::new(client),
            next_id: 1,
            healthy: true,
        };
        let responder = thread::spawn(move || {
            let mut req = String::new();
            BufReader::new(&server).read_line(&mut req).unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&req).unwrap()["command"],
                get("state")
            );
            if large {
                // The server need not provide a newline for the size bound to apply.
                let _ = server.write_all(&vec![b' '; 512 * 1024 + 1]);
            } else {
                server.write_all(b"{").unwrap();
            }
            let mut trailing = String::new();
            assert_eq!(BufReader::new(server).read_line(&mut trailing).unwrap(), 0);
        });
        assert!(
            desktop
                .ordinary(Instant::now() + Duration::from_millis(150))
                .is_none()
        );
        assert!(!desktop.focus_if_live(&candidate(), None, deadline()));
        drop(desktop);
        responder.join().unwrap();
    }
}

#[test]
fn visible_transient_of_target_blocks_the_focus_request() {
    let mut dialog = window(false);
    dialog["id"] = json!("dialog");
    dialog["parent"] = json!("A");
    wire(
        vec![
            (get("state"), state(1, 4, "B")),
            (get("windows"), reply(2, 4, json!([window(false), dialog]))),
        ],
        |desktop| assert!(!desktop.focus_if_live(&candidate(), None, deadline())),
    );
}

fn named(id: &str, app: &str, focused: bool) -> Value {
    let mut row = window(focused);
    row["id"] = json!(id);
    row["app_id"] = json!(app);
    row
}

#[test]
fn observes_two_chrome_windows_and_rechecks_the_preselected_id() {
    let a = candidate();
    let b = named("B", &a.app, false);
    let terminal = named("terminal", "foot", false);
    let rows = json!([terminal, b, window(true)]);
    wire(
        vec![
            (get("windows"), reply(1, 4, rows.clone())),
            (get("state"), state(2, 7, "A")),
            (get("windows"), reply(3, 7, rows)),
            (
                json!({"op":"focus_window","window":"B"}),
                reply(4, 8, json!({"changed":true})),
            ),
        ],
        |desktop| {
            let target = desktop.other_chrome(&a, deadline()).unwrap();
            assert_eq!(
                target,
                Ordinary {
                    id: "B".into(),
                    ..a.clone()
                }
            );
            assert!(desktop.focus_if_live(&target, Some(&a), deadline()));
        },
    );
}

#[test]
fn extra_chrome_windows_count_even_when_hidden_or_from_other_profiles() {
    let a = candidate();
    for extra in [
        json!({}),
        json!({"visible": false, "workspace":null}),
        json!({"parent":"B", "visible":false}),
        json!({"app_id":"google-chrome"}),
    ] {
        // Stile has no profile connection information. An unconnected Chrome window
        // is counted just like a connected one.
        let mut third = named("unconnected", &a.app, false);
        third
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let rows = json!([window(true), named("B", &a.app, false), third]);
        wire(
            vec![(get("windows"), reply(1, 3, rows.clone()))],
            |desktop| {
                assert!(desktop.other_chrome(&a, deadline()).is_none());
            },
        );
        let target = Ordinary {
            id: "B".into(),
            ..a.clone()
        };
        wire(
            vec![
                (get("state"), state(1, 5, "A")),
                (get("windows"), reply(2, 5, rows)),
            ],
            |desktop| {
                assert!(!desktop.focus_if_live(&target, Some(&a), deadline()));
            },
        );
    }
}

#[test]
fn declines_a_changed_origin_or_complement_after_observation() {
    let a = candidate();
    let target = Ordinary {
        id: "B".into(),
        ..a.clone()
    };
    for rows in [
        json!([window(true), named("replacement", &a.app, false)]),
        json!([
            named("replacement", &a.app, true),
            named("B", &a.app, false)
        ]),
        json!([
            window(true),
            named("B", "foot", false),
            named("other", &a.app, false)
        ]),
        json!([window(true), named("B", "google-chrome", false)]),
        json!([
            window(true),
            named("B", &a.app, false),
            named("B", "foot", false)
        ]),
    ] {
        wire(
            vec![
                (get("state"), state(1, 5, "A")),
                (get("windows"), reply(2, 5, rows)),
            ],
            |desktop| {
                assert!(!desktop.focus_if_live(&target, Some(&a), deadline()));
            },
        );
    }
}

#[test]
fn requires_the_same_stile_instance_and_ordinary_focus_to_observe_a_pair() {
    let a = candidate();
    let rows = json!([window(true), named("B", &a.app, false)]);
    let mut restart = reply(1, 3, rows.clone());
    restart["instance"] = json!("another");
    for response in [
        reply(1, 2, rows),
        restart,
        reply(1, 3, json!([window(true), named("B", &a.app, true)])),
        reply(1, 3, json!([window(false), named("B", &a.app, true)])),
        reply(1, 3, json!([window(true), named("B", "foot", false)])),
    ] {
        wire(vec![(get("windows"), response)], |desktop| {
            assert!(desktop.other_chrome(&a, deadline()).is_none());
        });
    }
}

#[test]
fn pre_overlay_bracket_compares_focus_identity_without_pinning_a_render_revision() {
    let first = candidate();
    let later = Ordinary {
        revision: 8,
        ..first.clone()
    };
    assert!(first.same_window_as(&later));
    assert!(!later.same_window_as(&first));
    let intervening_window = Ordinary {
        id: "B".into(),
        revision: 5,
        ..first.clone()
    };
    assert!(!first.same_window_as(&intervening_window));
    assert!(!intervening_window.same_window_as(&later));
    assert!(!first.same_window_as(&Ordinary {
        app: "foot".into(),
        ..later.clone()
    }));
    assert!(!first.same_window_as(&Ordinary {
        instance: "another".into(),
        ..later
    }));
    // Equal Stile endpoints alone cannot prove the absence of an unobserved A→B→A.
    // The caller also compares the epochs of the two ordinary Chrome observations.
}

fn sized_windows() -> Vec<Value> {
    ["A", "B", "C"]
        .into_iter()
        .zip([640, 800, 1024])
        .map(|(id, width)| {
            let mut row = named(id, "chromium-browser", id == "A");
            row["placement"] = json!(if id == "B" { "floating" } else { "tiled" });
            row["observed_dimensions"] = json!({"width":width,"height":540});
            row["requested_rect"] = json!({"width":5,"height":6});
            row["float_rect"] = json!({"width":7,"height":8});
            row
        })
        .collect()
}

#[test]
fn rechecks_the_observed_sizes_by_window_id_before_focus() {
    let rows = sized_windows();
    let mut reordered = rows.clone();
    reordered.reverse();
    wire(
        vec![
            (get("windows"), reply(1, 3, json!(rows))),
            (get("state"), state(2, 5, "A")),
            (get("windows"), reply(3, 5, json!(reordered))),
            (
                json!({"op":"focus_window","window":"B"}),
                reply(4, 6, json!({"changed":true})),
            ),
        ],
        |desktop| {
            let anchor = candidate();
            let sizes = desktop.chrome_sizes(&anchor, deadline()).unwrap();
            assert_eq!(sizes.sizes["A"], (640, 540));
            assert_eq!(sizes.sizes["B"], (800, 540));
            assert!(desktop.focus_if_sizes_match(&anchor, "B", &sizes, deadline()));
        },
    );
}

#[test]
fn an_unrelated_application_can_coexist_but_its_dialog_on_chrome_blocks_matching() {
    let mut rows = sized_windows();
    rows.push(named("terminal", "foot", false));
    let read_sizes = |rows: &[Value]| {
        let windows = serde_json::from_value::<Vec<Window>>(json!(rows)).unwrap();
        observed_sizes(&windows, &candidate())
    };
    assert_eq!(read_sizes(&rows).unwrap().sizes.len(), 3);
    rows[3]["parent"] = json!("B");
    assert!(read_sizes(&rows).is_none());
}

#[test]
fn changed_competitors_or_hidden_targets_cancel_size_based_focus() {
    let initial = sized_windows();
    for (index, patch) in [
        (0, json!({"visible":false})),
        (1, json!({"placement":"stashed"})),
        (1, json!({"app_id":"foot"})),
        (2, json!({"id":"replacement"})),
        (2, json!({"id":"A"})),
        (2, json!({"parent":"B", "app_id":"foot"})),
        (
            2,
            json!({"observed_dimensions":{"width":1025,"height":540}}),
        ),
        (2, json!({"observed_dimensions":null})),
    ] {
        let mut changed = initial.clone();
        changed[index]
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        wire(
            vec![
                (get("windows"), reply(1, 3, json!(initial))),
                (get("state"), state(2, 5, "A")),
                (get("windows"), reply(3, 5, json!(changed))),
            ],
            |desktop| {
                let anchor = candidate();
                let sizes = desktop.chrome_sizes(&anchor, deadline()).unwrap();
                assert!(!desktop.focus_if_sizes_match(&anchor, "B", &sizes, deadline()));
            },
        );
    }
}

#[test]
fn optional_size_fields_do_not_disable_the_observed_focus_pair() {
    for value in [
        Value::Null,
        json!({"width":64,"height":0}),
        json!({"width":65536,"height":1}),
        json!({"height":1}),
        json!({"width":"640","height":540}),
    ] {
        let mut rows = sized_windows();
        rows[0]["observed_dimensions"] = value;
        wire(
            vec![
                (get("windows"), reply(1, 3, json!(rows))),
                (get("state"), state(2, 5, "A")),
                (get("windows"), reply(3, 5, json!(rows))),
                (
                    json!({"op":"focus_window","window":"A"}),
                    reply(4, 5, json!({"changed":false})),
                ),
            ],
            |desktop| {
                let anchor = candidate();
                assert!(desktop.chrome_sizes(&anchor, deadline()).is_none());
                assert!(desktop.focus_if_live(&anchor, None, deadline()));
            },
        );
    }
}

fn terminal_and_two_browsers() -> Vec<Value> {
    let mut rows = sized_windows();
    rows[0]["app_id"] = json!("foot");
    rows[2]["app_id"] = json!("google-chrome");
    rows
}

#[test]
fn ordinary_non_chrome_focus_can_identify_a_visible_chrome_target_only() {
    let rows = terminal_and_two_browsers();
    let mut after = rows.clone();
    after[0]["focused"] = json!(false);
    after[1]["focused"] = json!(true);
    wire(
        vec![
            (get("state"), state(1, 3, "A")),
            (get("focused"), reply(2, 3, json!({"window":rows[0]}))),
            (get("windows"), reply(3, 4, json!(rows))),
            (get("state"), state(4, 5, "B")),
            (get("windows"), reply(5, 5, json!(after))),
            (
                json!({"op":"focus_window","window":"C"}),
                reply(6, 6, json!({"changed":true})),
            ),
        ],
        |desktop| {
            let origin = desktop.ordinary(deadline()).unwrap();
            assert!(!origin.is_chrome());
            let observed = desktop.chrome_sizes(&origin, deadline()).unwrap();
            assert_eq!(observed.sizes.len(), 2);
            assert!(!desktop.focus_if_sizes_match(&origin, "A", &observed, deadline()));
            assert!(desktop.focus_if_sizes_match(&origin, "C", &observed, deadline()));
        },
    );
}

#[test]
fn hidden_transient_and_unidentified_origins_are_ineligible() {
    for patch in [
        json!({"app_id":null}),
        json!({"app_id":"  "}),
        json!({"app_id":"bad\napp"}),
        json!({"parent":"chrome-parent","app_id":"chromium"}),
        json!({"parent":"dialog-parent"}),
        json!({"visible":false}),
        json!({"placement":"stashed"}),
        json!({"workspace":null}),
    ] {
        let mut source = terminal_and_two_browsers().remove(0);
        source
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        wire(
            vec![
                (get("state"), state(1, 3, "A")),
                (get("focused"), reply(2, 3, json!({"window":source}))),
            ],
            |desktop| assert!(desktop.ordinary(deadline()).is_none()),
        );
    }
}

#[test]
fn unanchored_focus_declines_an_incomplete_or_changed_source_or_browser_set() {
    let before = terminal_and_two_browsers();
    let origin = Ordinary {
        app: "foot".into(),
        ..candidate()
    };
    let mut with_dialog = before.clone();
    let mut dialog = named("dialog", "foot", false);
    dialog["parent"] = json!("A");
    with_dialog.push(dialog);
    let mut unknown = before.clone();
    unknown.push(named("unknown", "", false));
    let mut changed_rosters = vec![before[1..].to_vec(), with_dialog, unknown];
    for (index, patch) in [
        (0, json!({"app_id":"other-application"})),
        (0, json!({"visible":false})),
        (1, json!({"app_id":"google-chrome"})),
        (1, json!({"id":"X"})),
        (1, json!({"observed_dimensions":{"width":970,"height":540}})),
        (2, json!({"placement":"stashed","visible":false})),
    ] {
        let mut after = before.clone();
        after[index]
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        changed_rosters.push(after);
    }
    for after in changed_rosters {
        wire(
            vec![
                (get("windows"), reply(1, 3, json!(before))),
                (get("state"), state(2, 5, "A")),
                (get("windows"), reply(3, 5, json!(after))),
            ],
            |desktop| {
                let observed = desktop.chrome_sizes(&origin, deadline()).unwrap();
                assert!(!desktop.focus_if_sizes_match(&origin, "C", &observed, deadline()));
            },
        );
    }
}

#[test]
fn restores_only_an_observed_stashed_chrome_window_and_rechecks_its_inventory() {
    let mut before = terminal_and_two_browsers();
    for row in &mut before[1..] {
        row["placement"] = json!("stashed");
        row["workspace"] = json!(null);
        row["visible"] = json!(false);
    }
    let origin = Ordinary {
        app: "foot".into(),
        ..candidate()
    };
    let caps = |id, enabled| {
        (
            get("capabilities"),
            reply(id, 3, json!({"targeted_float_restore":enabled})),
        )
    };
    let mut resized = before.clone();
    resized[2]["observed_dimensions"] = json!({"width":1410,"height":700});
    let mut moved = before.clone();
    moved[2]["placement"] = json!("floating");
    moved[2]["workspace"] = json!(2);
    moved[2]["visible"] = json!(true);
    let mut transient = before.clone();
    let mut child = named("prompt", "foot", false);
    child["parent"] = json!("C");
    child["visible"] = json!(false);
    transient.push(child);
    let mut manager_changed = state(4, 5, "A");
    manager_changed["instance"] = json!("stile-8");
    manager_changed["result"]["instance"] = json!("stile-8");
    for (enabled, current, rows, restore) in [
        (true, state(4, 5, "A"), before.clone(), true),
        (true, state(4, 5, "A"), before[..2].to_vec(), false),
        (true, state(4, 5, "A"), resized, false),
        (true, state(4, 5, "A"), moved, false),
        (true, state(4, 5, "A"), transient, false),
        (true, manager_changed, before.clone(), false),
        (false, state(4, 5, "A"), before.clone(), false),
    ] {
        let same_instance = current["instance"] == "stile-7";
        let mut steps = vec![
            (get("windows"), reply(1, 3, json!(before))),
            caps(2, true),
            caps(3, enabled),
        ];
        if enabled {
            steps.push((get("state"), current));
            if same_instance {
                steps.push((get("windows"), reply(5, 5, json!(rows))));
            }
        }
        if restore {
            steps.push((
                json!({"op":"restore_float","window":"C","instance":"stile-7"}),
                reply(6, 6, json!({"changed":true})),
            ));
        }
        wire(steps, |desktop| {
            let sizes = desktop.chrome_sizes(&origin, deadline()).unwrap();
            assert!(sizes.is_stashed("C"));
            assert!(
                desktop
                    .restore_if_sizes_match(&origin, "A", &sizes, deadline())
                    .is_none()
            );
            assert_eq!(
                desktop
                    .restore_if_sizes_match(&origin, "C", &sizes, deadline())
                    .is_some(),
                restore
            );
        });
    }
    wire(
        vec![
            (get("windows"), reply(1, 3, json!(before))),
            (get("capabilities"), reply(2, 3, json!({}))),
        ],
        |desktop| {
            assert!(desktop.chrome_sizes(&origin, deadline()).is_none());
        },
    );
}

#[test]
fn singleton_restore_rechecks_exact_stashed_identity_without_dimensions_or_focus() {
    let mut target = named("B", "chromium", false);
    target.as_object_mut().unwrap().extend(
        json!({
            "workspace":null,"placement":"stashed","visible":false
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    let before = vec![target.clone()];
    let mut after = target.clone();
    after["focused"] = json!(true);
    after["observed_dimensions"] = json!({"width":700,"height":500});
    let mut replacement = after.clone();
    replacement["id"] = json!("new");
    let added = named("decoy", "google-chrome", false);
    let mut moved = after.clone();
    moved["workspace"] = json!(2);
    moved["placement"] = json!("floating");
    let mut unrelated = after.clone();
    unrelated["app_id"] = json!("editor");
    let mut child = named("modal", "editor", false);
    child["parent"] = json!("B");
    for (rows, allow) in [
        (vec![after.clone()], true),
        (vec![], false),
        (vec![replacement], false),
        (vec![after.clone(), added], false),
        (vec![after.clone(), child], false),
        (vec![moved], false),
        (vec![unrelated], false),
    ] {
        let caps = |id| {
            (
                get("capabilities"),
                reply(id, 5, json!({"targeted_float_restore":true})),
            )
        };
        let state_without_focus = reply(
            4,
            5,
            json!({
                "instance":"stile-7","revision":5,"locked":false,"exclusive_layer_focus":false,"focused_window":null
            }),
        );
        let mut steps = vec![
            (get("windows"), reply(1, 3, json!(before))),
            caps(2),
            caps(3),
            (get("state"), state_without_focus),
            (get("windows"), reply(5, 5, json!(rows))),
        ];
        if allow {
            steps.push((
                json!({"op":"restore_float","window":"B","instance":"stile-7"}),
                reply(6, 5, json!({"changed":true})),
            ));
        }
        wire(steps, |desktop| {
            let Some(ChromeInventory::Single(window)) = desktop.chrome_inventory(None, deadline())
            else {
                panic!("sole stashed Chrome window should be eligible");
            };
            assert_eq!(desktop.restore_single(&window, deadline()).is_some(), allow);
        });
    }
}
