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
            assert!(desktop.focus_if_live(&learned, deadline()));
        },
    );
}

#[test]
fn rejects_transitions_and_disqualified_windows_before_focus() {
    for field in ["locked", "exclusive_layer_focus"] {
        let mut unavailable = state(1, 3, "B");
        unavailable["result"][field] = json!(true);
        wire(vec![(get("state"), unavailable)], |desktop| {
            assert!(!desktop.focus_if_live(&candidate(), deadline()));
        });
    }
    let mut other_instance = state(1, 3, "B");
    other_instance["instance"] = json!("other");
    other_instance["result"]["instance"] = json!("other");
    wire(vec![(get("state"), other_instance)], |desktop| {
        assert!(!desktop.focus_if_live(&candidate(), deadline()));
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
                assert!(!desktop.focus_if_live(&candidate(), deadline()));
            },
        );
    }
    wire(
        vec![
            (get("state"), state(1, 4, "B")),
            (get("windows"), reply(2, 5, json!([window(false)]))),
        ],
        |desktop| {
            assert!(!desktop.focus_if_live(&candidate(), deadline()));
        },
    );
}

#[test]
fn declines_unmatched_reply_ids_and_sampling_across_revisions() {
    wire(vec![(get("state"), state(9, 3, "A"))], |desktop| {
        assert!(desktop.ordinary(deadline()).is_none());
        assert!(!desktop.focus_if_live(&candidate(), deadline()));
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
            assert!(!desktop.focus_if_live(&candidate(), deadline()));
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
        assert!(!desktop.focus_if_live(&candidate(), deadline()));
        drop(desktop);
        responder.join().unwrap();
    }
}
