use cue::palette::{Action, LoadError};
use cue::stile::Source;
use serde_json::{Value, json};

fn reply(instance: &str, result: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({"version":1, "id":1, "ok":true, "instance":instance,
        "revision":4, "result":result}))
    .unwrap()
}

fn windows() -> Value {
    json!([
        {"id":"win-1", "title":"Project notes", "app_id":"org.example.Editor", "workspace":2,
         "placement":"tiled", "focused":false, "visible":true},
        {"id":"win-2", "title":null, "app_id":"org.example.Terminal", "workspace":1,
         "placement":"floating"},
        {"id":"win-3", "title":null, "app_id":null, "workspace":3, "placement":"tiled"},
        {"id":"stashed", "title":"Hidden", "app_id":null, "workspace":null, "placement":"stashed"}
    ])
}

fn workspaces() -> Value {
    json!([
        {"number":1, "output":"HEADLESS-1", "visible":true, "tiled_count":1, "float_count":0, "focus_history":["win-2"]},
        {"number":2, "output":"HEADLESS-2", "visible":true, "tiled_count":1, "float_count":0, "focus_history":["win-1"]},
        {"number":3, "output":null, "visible":false}
    ])
}

#[test]
fn windows_project_searchable_title_app_and_workspace() {
    let items = Source::Windows
        .load(|args| match args {
            ["get", "windows"] => Ok(reply("stile-12", windows())),
            ["get", "capabilities"] => Ok(reply("stile-12", json!({}))),
            _ => panic!("unexpected command: {args:?}"),
        })
        .unwrap();
    assert_eq!(items.len(), 4);
    assert_eq!(items[0].title, "Windows");
    assert_eq!(items[0].primary, Action::Scope("Windows".into()));
    assert_eq!(items[1].scope, "Windows");
    assert_eq!(items[1].title, "Project notes");
    assert_eq!(items[1].subtitle, "org.example.Editor · Workspace 2");
    assert_eq!(items[2].title, "org.example.Terminal");
    assert_eq!(items[3].title, "Untitled window");
}

#[test]
fn workspaces_carry_output_names_when_available() {
    let rows = Source::Workspaces
        .load(|args| {
            assert_eq!(args, ["get", "workspaces"]);
            Ok(reply("stile-12", workspaces()))
        })
        .unwrap();
    assert_eq!(rows[0].primary, Action::Scope("Workspaces".into()));
    assert_eq!(rows[2].title, "Workspace 2");
    assert_eq!(rows[2].subtitle, "HEADLESS-2");
    assert_eq!(rows[3].subtitle, "");

    for source in [Source::Windows, Source::Workspaces] {
        let empty = source.load(|_| Ok(reply("stile-12", json!([])))).unwrap();
        assert_eq!(empty.len(), 1);
    }
}

#[test]
fn actions_revalidate_identity_and_use_stile_argv() {
    for (source, snapshot, target, action) in [
        (
            Source::Windows,
            windows(),
            1,
            vec!["focus", "--window", "win-1"],
        ),
        (Source::Workspaces, workspaces(), 2, vec!["workspace", "2"]),
    ] {
        let list = reply("stile-12", snapshot);
        let rows = source.load(|_| Ok(list.clone())).unwrap();
        let mut calls = vec![];
        source
            .activate(&rows[target].id, "focus", |args| {
                calls.push(args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>());
                match args {
                    ["get", "capabilities"] => Ok(reply("stile-12", json!({}))),
                    ["get", _] => Ok(list.clone()),
                    _ => Ok(reply("stile-12", json!({"changed":false}))),
                }
            })
            .unwrap();
        assert_eq!(calls[0], ["get", source.provider()]);
        assert_eq!(calls.last().unwrap(), &action);
        assert_eq!(
            calls.len(),
            if source.provider() == "windows" { 3 } else { 2 }
        );
    }
}

#[test]
fn disappeared_workspace_or_replaced_manager_never_receives_a_switch_command() {
    let source = Source::Workspaces;
    let rows = source
        .load(|_| Ok(reply("stile-12", workspaces())))
        .unwrap();
    for current in [
        reply("stile-12", json!([])),
        reply("stile-13", workspaces()),
    ] {
        assert_eq!(
            source.activate(&rows[1].id, "focus", |args| {
                assert_eq!(args, ["get", "workspaces"]);
                Ok(current.clone())
            }),
            Err(LoadError::Unavailable)
        );
    }
}

#[test]
fn protocol_and_command_failures_omit_the_source() {
    let denied = json!({"version":1,"id":1,"ok":false,"instance":"stile-12","revision":4,
        "error":{"code":"locked","message":"session is locked"}});
    let future =
        json!({"version":2,"id":1,"ok":true,"instance":"stile-12","revision":4,"result":[]});
    for bytes in [
        denied.to_string().into_bytes(),
        future.to_string().into_bytes(),
        b"oops".to_vec(),
    ] {
        assert!(matches!(
            Source::Windows.load(|_| Ok(bytes.clone())),
            Err(LoadError::Unavailable)
        ));
    }
    assert!(matches!(
        Source::Workspaces.load(|_| Err(LoadError::TimedOut)),
        Err(LoadError::TimedOut)
    ));
}

#[test]
fn focus_failure_and_replaced_instance_are_reported() {
    let source = Source::Windows;
    let list = reply("stile-12", windows());
    let rows = source.load(|_| Ok(list.clone())).unwrap();
    for response in [
        Err(LoadError::TimedOut),
        Ok(reply("stile-13", json!({"changed":true}))),
        Ok(reply("stile-12", json!({}))),
    ] {
        assert!(
            source
                .activate(&rows[1].id, "focus", |args| {
                    match args {
                        ["get", "capabilities"] => Ok(reply("stile-12", json!({}))),
                        ["get", "windows"] => Ok(list.clone()),
                        _ => response.clone(),
                    }
                })
                .is_err()
        );
    }
}

fn capabilities(instance: &str) -> Vec<u8> {
    reply(instance, json!({"targeted_float_restore": true}))
}

#[test]
fn stashed_window_is_searchable_and_restores_by_exact_id_and_instance() {
    let source = Source::Windows;
    let rows = source
        .load(|args| match args {
            ["get", "windows"] => Ok(reply("stile-12", windows())),
            ["get", "capabilities"] => Ok(capabilities("stile-12")),
            _ => panic!("unexpected command: {args:?}"),
        })
        .unwrap();
    let stashed = rows.last().unwrap();
    assert_eq!(stashed.id, "stile-12\0stashed");
    assert_eq!(stashed.title, "Hidden");
    assert_eq!(stashed.scope, "Windows");
    assert_eq!(stashed.subtitle, "Stashed");
    assert_eq!(stashed.primary, Action::Run("restore".into()));
    for changed in [true, false] {
        assert_eq!(
            source.activate(&stashed.id, "restore", |args| match args {
                ["get", "windows"] => Ok(reply("stile-12", windows())),
                ["get", "capabilities"] => Ok(capabilities("stile-12")),
                [
                    "floats",
                    "restore",
                    "--window",
                    "stashed",
                    "--instance",
                    "stile-12",
                ] => {
                    Ok(reply("stile-12", json!({"changed": changed})))
                }
                _ => panic!("unexpected command: {args:?}"),
            }),
            if changed {
                Ok(())
            } else {
                Err(LoadError::Unavailable)
            }
        );
    }
}

#[test]
fn stale_or_unsupported_restore_does_not_run_a_mutation() {
    let source = Source::Windows;
    for (list, capability) in [
        (reply("stile-12", windows()), Ok(capabilities("stile-13"))),
        (
            reply("stile-12", windows()),
            Ok(reply("stile-12", json!({}))),
        ),
        (reply("stile-12", windows()), Err(LoadError::TimedOut)),
        (reply("stile-13", windows()), Ok(capabilities("stile-13"))),
        (reply("stile-12", json!([])), Ok(capabilities("stile-12"))),
        (
            reply(
                "stile-12",
                json!([{"id":"stashed", "workspace":1, "placement":"floating"}]),
            ),
            Ok(capabilities("stile-12")),
        ),
    ] {
        assert_eq!(
            source.activate("stile-12\0stashed", "restore", |args| match args {
                ["get", "windows"] => Ok(list.clone()),
                ["get", "capabilities"] => capability.clone(),
                _ => panic!("unexpected command: {args:?}"),
            }),
            Err(LoadError::Unavailable)
        );
    }
}
