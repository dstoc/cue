"""Drive Cue on River and the producer's disposable Chrome consent UI on private Xvfb."""
import json
import runpy
import subprocess

from chrome_handoff import wait, write_probe


def exercise(args, root, binary, runtime, evidence, exit_file, children, run, stile):
    upstream = runpy.run_path(str(args.recent_sessions.resolve()))
    chrome_root = root / "profiles"
    chrome_root.mkdir(mode=0o700)
    f = upstream["Fixture"](chrome_root, binary, args.browser.resolve(), children)
    f.env["XDG_RUNTIME_DIR"] = str(runtime)
    # The producer's consent controls are inspected on this test's private accessibility bus.
    subprocess.run(["gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
                    "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
                    "org.a11y.Status", "IsEnabled", "<true>"], check=True, stdout=subprocess.DEVNULL)
    upstream["pyatspi"].Registry.getDesktop(0)
    f.env["ACCESSIBILITY_ENABLED"] = "1"
    # Cue and both native hosts use the same unmodified, fixture-owned executable.
    write_probe(root / "bin/chromectl", f.cli, evidence)

    def records():
        path = evidence / "sessions"
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

    def state():
        return stile("get", "state")["exclusive_layer_focus"]

    def open_scope(title="Recently Closed", command="recent"):
        exit_file.unlink(missing_ok=True)
        (evidence / "list").unlink(missing_ok=True)
        start = len(records())
        run("wtype", "-k", "F8")
        wait("Cue held exclusive focus", state)
        wait("Cue listed live tabs", lambda: (evidence / "list").exists())
        assert len(records()) == start, "Session data was queried before entering its scope"
        run("wtype", "-d", "15", title)
        assert len(records()) == start, "Global typing queried session data"
        run("wtype", "-k", "Return")
        wait("Cue requested " + title, lambda: len(records()) > start)
        listed, = records()[start:]
        assert listed["args"] == [command, "--json"] and listed["exclusive"] is True
        return start, listed

    def finished():
        status = wait("Cue process exit", lambda: exit_file.is_file() and exit_file.read_text().strip())
        assert int(status) == 0 and not state()

    def closed(kind, title=None):
        def entry():
            matches = [s for s in f.recent(alpha) if s["kind"] == kind and
                       (s["title"] == title if kind == "tab" else s["tab_count"] == 2)]
            assert len(matches) <= 1
            return matches[0]["session_ref"] if matches else None
        return wait(f"closed fixture {kind}", entry)

    def restore(query, ref, kind):
        start, listed = open_scope()
        assert listed["exit"] == 0 and listed["warnings"] == [[beta, "permission_denied"]]
        run("wtype", "-d", "20", query, "-k", "Return")
        finished()
        listed, action = records()[start:]
        assert action["args"] in (["restore", ref], ["restore", ref, "--json"])
        assert action["exclusive"] is False and action["exit"] == 0
        expected = json.loads((args.specimens / f"restore-{kind}.json").read_text())
        assert action["receipt"] == expected

    def topology():
        data = f.command("tabs", "--json")
        assert not data["warnings"]
        assert {row["profile_id"] for row in data["tabs"]} == {alpha, beta}
        return {row["tab_ref"]: (row["profile_id"], row["window_id"], row["tab_id"],
                                  row["title"], row["url"], row["active"]) for row in data["tabs"]}

    def verify_existing(before, after):
        for ref, row in before.items():
            if row[0] == beta:
                assert after[ref] == row, "Denied profile's tab or selection changed"
            else:
                assert after[ref][:-1] == row[:-1], "Existing fixture tab changed identity"

    a, a_window, _ = f.browser("alpha", "A-Keep", "Twin", "A-Decoy")
    _, b_window, _ = f.browser("beta", "B-Keep", "Twin")
    alpha, beta = f.tab("A-Keep")["profile_id"], f.tab("B-Keep")["profile_id"]
    assert alpha != beta
    for profile, wid in ((alpha, a_window), (beta, b_window)):
        f.select("Twin", profile, wid)
        f.desktop.key("ctrl+w")
        wait("fixture Twin closed", lambda: not any(r["profile_id"] == profile and r["title"] == "Twin"
                                                   for r in f.tabs()))
    before = topology()
    start, denied = open_scope()
    assert denied["exit"] == 1 and denied["error"] == "permission_denied"
    run("wtype", "Twin", "-k", "Return", "-k", "Escape", "-k", "Escape")
    finished()
    assert records()[start:] == [denied] and topology() == before
    print("Cue opened the denied scope and dismissed without restoring a tab in either profile.", flush=True)

    f.settings(alpha, a_window, "A-Keep", open_tab=True)
    f.grant("A-Keep")
    alpha = f.tab("A-Keep")["profile_id"]
    f.error("permission_denied", "--profile", beta, "recent", "--json")
    twin = closed("tab", "Twin")
    f.select("A-Keep", alpha, a_window)
    old_windows = f.desktop.windows(a.pid)
    f.desktop.key("ctrl+n")
    added = wait("second Alpha X window", lambda: f.desktop.windows(a.pid) - old_windows)
    assert len(added) == 1
    f.desktop.focus_window(added.pop())
    for index, title in enumerate(("A-Left", "A-Right")):
        if index:
            f.desktop.key("ctrl+t")
        f.desktop.navigate(f.page(title))
        f.tab(title, alpha)
    assert f.tab("A-Left", alpha)["window_id"] == f.tab("A-Right", alpha)["window_id"]
    f.desktop.key("ctrl+shift+w")
    window = closed("window")
    f.select("A-Decoy", alpha, a_window)
    f.desktop.key("ctrl+w")
    decoy = closed("tab", "A-Decoy")
    assert len({twin, window, decoy}) == 3

    before = topology()
    restore("Twin", twin, "tab")
    restored_tab = f.tab("Twin", alpha)
    after = topology()
    verify_existing(before, after)
    assert after.keys() - before.keys() == {restored_tab["tab_ref"]}
    assert restored_tab["url"] == f.page("Twin")
    assert window == closed("window") and decoy == closed("tab", "A-Decoy")
    before = after
    restore("2 tabs", window, "window")
    left, right = (f.tab(name, alpha) for name in ("A-Left", "A-Right"))
    after = topology()
    verify_existing(before, after)
    assert after.keys() - before.keys() == {left["tab_ref"], right["tab_ref"]}
    assert left["window_id"] == right["window_id"]
    assert left["window_id"] not in {row[1] for row in before.values() if row[0] == alpha}
    assert all(r["url"] == f.page(r["title"]) for r in (left, right))
    assert decoy == closed("tab", "A-Decoy")
    f.error("permission_denied", "--profile", beta, "recent", "--json")
    print("Cue restored the selected Alpha Twin, then the whole two-tab Alpha window. "
          "Both restores ran after overlay release. Beta and the later Alpha decoy stayed untouched.", flush=True)

    from chrome_synced import check_consent
    toolbar = runpy.run_path(str(args.recent_sessions.with_name("live-toolbar.py")))
    check_consent(f, toolbar["ChromeUI"](f.desktop), (alpha, a_window), (beta, b_window),
                  open_scope, records, run, finished)
