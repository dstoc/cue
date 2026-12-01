"""Verify cross-output Chrome tab activation and report which page receives keyboard input."""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import secrets
import shutil
import signal
import subprocess
import tempfile
import time
from urllib.parse import quote


def wait(label, probe, timeout=20):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = probe()
        if value:
            return value
        time.sleep(0.05)
    raise AssertionError(f"Timed out waiting for {label}")


def synthetic_page(name):
    # Only trusted DOM events update the title. Chrome's tabs API lets the test
    # read the result without a debugger connection or extension changes.
    page = f"""<meta charset=utf-8><title>{name}</title><input autofocus>
    <script>const base = document.title;
    let received = "";
    document.addEventListener("keydown", (event) => {{
        if (event.isTrusted && /^[a-z0-9]$/.test(event.key)) {{
            received += event.key;
            document.title = base + " / " + received;
        }}
    }});</script>"""
    return "data:text/html," + quote(page, safe="")


def stop(process):
    if process.poll() is None:
        try:
            os.killpg(process.pid, signal.SIGTERM)
            process.wait(timeout=4)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()
        except ProcessLookupError:
            pass


def write_probe(path, binary, evidence):
    # Interpose only on Cue's real CLI invocation, forwarding the byte streams
    # and exit status. The registered native host still runs the original binary.
    path.write_text(f"""#!/usr/bin/env python3
import json, pathlib, subprocess, sys
args = sys.argv[1:]
focus = len(args) > 1 and args[0] == "focus"
if focus:
    with (pathlib.Path({str(evidence)!r}) / "focus-refs").open("a") as trace:
        print(json.dumps(args[1]), file=trace)
    state = subprocess.run(["stile", "get", "state"], capture_output=True, timeout=3)
    exclusive = json.loads(state.stdout)["result"]["exclusive_layer_focus"]
result = subprocess.run([{str(binary)!r}, *args], capture_output=True, timeout=5)
if focus or args == ["tabs", "--json"]:
    payload = json.loads(result.stdout)
    record = ({{"ref":args[1], "exclusive":exclusive,
               "response":payload,
               "exit":result.returncode}} if focus else {{"listed":result.returncode == 0}})
    dest = pathlib.Path({str(evidence)!r}) / ("focus" if focus else "list")
    temp = dest.with_suffix(".new")
    temp.write_text(json.dumps(record))
    temp.replace(dest)
sys.stdout.buffer.write(result.stdout)
sys.stderr.buffer.write(result.stderr)
sys.exit(result.returncode)
""")
    path.chmod(0o755)


def same_focus(trace):
    # Only the observations available to this fixture count; a missed switch is undetectable.
    return bool(trace and trace[0] and all(value == trace[0] for value in trace))


def focus_context(stile):
    state = stile("get", "state")
    if state["locked"] or state["exclusive_layer_focus"] or not state["focused_window"]:
        return None
    return state["instance"], state["focused_window"]


def candidate(trace, claims):
    if same_focus(trace) and len(claims) == 1:
        return claims[0], trace[0]


def generations(profile_ids, sample_profile):
    result = []
    for profile in sorted(profile_ids):
        rows, measurement = sample_profile(profile)
        assert {row["profile_id"] for row in rows} == {profile}
        result.append((profile, measurement["worker_generation"], measurement["host_generation"]))
    return tuple(result)


def observe_focus(label, stile_window, profile_ids, sample_profile, stile):
    """Take three bounded observations before Cue opens. Return no pair when no window is focused."""
    last = []
    sequences = {}
    for index in range(3):
        bracket = [focus_context(stile)]
        claim = []
        generation = []
        for profile in sorted(profile_ids):
            rows, measurement = sample_profile(profile)
            assert {row["profile_id"] for row in rows} == {profile}
            gen = (measurement["worker_generation"], measurement["host_generation"])
            seq = measurement["sequence"]
            assert seq > sequences.get((profile, gen), 0), "Replayed browser sample"
            sequences[profile, gen] = seq
            generation.append((profile, *gen))
            claim.extend((profile, w["id"]) for w in measurement["windows"] if w["focused"])
        bracket.append(focus_context(stile))
        bounded = same_focus(bracket) and bracket[0][1] == stile_window
        pair = candidate(bracket, claim) if bounded else None
        print(f"{label} sample {index + 1}: Stile bracket={bracket}, "
              f"Chrome focus claims={claim}, pair={pair}", flush=True)
        last.append((bounded and len(claim) <= 1, pair, tuple(generation)))
        if index < 2:
            time.sleep(0.12)
    # A test settling criterion, not a guarantee about independent desktop clients.
    assert last[-1][0] and last[-1] == last[-2], f"Declined unsettled/ambiguous fixture sample at {label}"
    assert len({record[2] for record in last}) == 1, "Native or worker generation changed during read"
    return last[-1][1], last[-1][2]


def pairing_control(browser, close_browser, restart_host, snapshot, stile, profiles, check_stale, outputs,
                    sample_profile):
    # Window creation order labels the fixture. The tested CLI has no access to that order.
    page = ["Duplicate"]
    a = browser("connected", page, outputs[0])
    def first_window():
        rows = snapshot(starting=True)
        return rows[0] if len(rows) == 1 else None
    a_tab = wait("first connected tab", first_window)
    b = browser("connected", page, outputs[1], new_window=True)
    wait("second connected window", lambda: len(snapshot(starting=True)) == 2)
    unconnected = browser("unconnected", page, outputs[0], connected=False)
    assert len({a, b, unconnected}) == 3

    def windows():
        rows = stile("get", "windows")
        return {w["id"]: (w["app_id"], w["title"], w["workspace"]) for w in rows}

    def labeled_windows():
        rows = windows()
        if len(rows) == 3 and all("Duplicate" in row[1] for row in rows.values()):
            return rows
    known = wait("all three windows have their duplicate title", labeled_windows)
    assert set(known) == {a, b, unconnected}
    assert known[a][:2] == known[b][:2], "Connected windows must have identical titles and app IDs"
    assert known[a][2] == outputs[0]["visible_workspace"] and known[b][2] == outputs[1]["visible_workspace"]

    expected_keys = {"tab_ref", "profile_id", "profile_label", "window_id", "tab_id",
                     "title", "url", "active", "last_accessed_ms"}
    def read():
        rows = sorted(snapshot(), key=lambda row: row["tab_ref"])
        assert len(rows) == 2 and all(set(row) == expected_keys for row in rows)
        assert len({row["profile_id"] for row in rows}) == 1
        assert len({row["window_id"] for row in rows}) == len({row["tab_ref"] for row in rows}) == 2
        assert {row["title"] for row in rows} == {"Duplicate"}
        assert len({row["url"] for row in rows}) == 1 and all(row["active"] is True for row in rows)
        return rows

    initial = read()
    print("Fixture Stile windows (app ID, title, workspace):", json.dumps(known), flush=True)
    ids = {row["window_id"] for row in initial}
    b_id, = ids - {a_tab["window_id"]}
    profile = a_tab["profile_id"]
    oracle = {a: (profile, a_tab["window_id"]), b: (profile, b_id), unconnected: None}
    print(f"v1 connected profile={profile}, window IDs={sorted(ids)}, "
          f"tab IDs={[row['tab_id'] for row in initial]}, title and URL identical.", flush=True)
    print("Fixture setup uses explicit Stile focus commands. Cue is closed.", flush=True)
    held_a = None
    for label, window in [("A", a), ("B", b), ("A again", a), ("unconnected", unconnected)]:
        stile("--no-warp", "focus", "--window", window)
        def focused():
            return (stile("get", "focused")["window"] or {}).get("id") == window
        wait(f"Stile focus on {label}", focused)
        observed, _ = observe_focus(label, window, [profile], sample_profile, stile)
        measured = observed[0] if observed else None
        assert measured == oracle[window], f"Fixture ground truth differs from the observed claim at {label}"
        if window == a:
            held_a = observed
        if window == unconnected:
            assert held_a and observed is None
            assert candidate([held_a[1], focus_context(stile)], [held_a[0]]) is None
            print("Held A reading rejected after focus changed to the unconnected window.", flush=True)
        # Sample twice to expose any change in recency after focus settles.
        for sample in range(2):
            assert focused() and not stile("get", "state")["exclusive_layer_focus"]
            rows = read()
            assert focused() and not stile("get", "state")["exclusive_layer_focus"]
            assert windows() == known
            assert {profile["profile_id"] for profile in profiles()} == {initial[0]["profile_id"]}
            changes = sorted({key for before, now in zip(initial, rows) for key in now
                              if before[key] != now[key]})
            assert set(changes) <= {"last_accessed_ms"}, f"v1 focus projection changed: {changes}"
            print(f"{label} Stile ID {window}, sample {sample + 1}: active={[r['active'] for r in rows]}, "
                  f"last_accessed_ms={[r['last_accessed_ms'] for r in rows]}, "
                  f"changed fields from initial snapshot={changes}", flush=True)
            if sample == 0:
                time.sleep(0.15)

    # Hold an actual browser result across a recorded A→B→A transition.
    def set_and_read(window):
        stile("--no-warp", "focus", "--window", window)
        def arrived():
            ctx = focus_context(stile)
            return ctx if ctx and ctx[1] == window else None
        return wait("commanded Stile window", arrived)
    trace = [set_and_read(a), set_and_read(b)]
    held, _ = observe_focus("B (hold reply)", b, [profile], sample_profile, stile)
    trace.append(set_and_read(a))
    assert held and held[0] == oracle[b] and held[0] != oracle[a]
    assert candidate([trace[0], trace[-1]], [held[0]]) == (oracle[b], trace[0])
    assert candidate(trace, [held[0]]) is None
    print("Equal A endpoints enclosed a B result. The recorded B transition rejected the held sample.",
          flush=True)

    # Restart only the fixture's stock native host. Both browser windows stay open.
    _, old_measurement = sample_profile(profile)
    restart_host("connected")
    def new_connection():
        rows = snapshot(starting=True)
        if len(rows) == 2 and all(row["profile_id"] != profile for row in rows):
            return rows
    host_restart_tabs = wait("new connection to the same open windows", new_connection)
    new_profile = host_restart_tabs[0]["profile_id"]
    now, new_measurement = sample_profile(new_profile)
    assert windows() == known and {r["profile_id"] for r in now} == {new_profile}
    assert {(r["window_id"], r["tab_id"]) for r in initial} == {(r["window_id"], r["tab_id"]) for r in now}
    assert {r["tab_ref"] for r in now}.isdisjoint(r["tab_ref"] for r in initial)
    assert old_measurement["host_generation"] != new_measurement["host_generation"]
    for old in initial:
        check_stale(old["tab_ref"])
    print("Host-only restart preserved Chrome and Stile window IDs, changed connection and tab refs, "
          "and rejected the old refs.", flush=True)

    # Separately close the whole browser and observe both compositor windows disappearing.
    close_browser("connected")
    wait("both connected compositor windows closed", lambda: set(windows()) == {unconnected})
    wait("the native host disconnected", lambda: not profiles())
    reopened = browser("connected", page, outputs[1])
    assert reopened not in known
    def reopened_tabs():
        rows = snapshot(starting=True)
        return rows if len(rows) == 1 and rows[0]["title"] == page[0] else None
    fresh, = wait("a fresh connection for the reopened browser", reopened_tabs)
    assert fresh["profile_id"] not in {profile, new_profile}
    assert fresh["active"] and fresh["tab_ref"] not in {r["tab_ref"] for r in host_restart_tabs}
    for old in host_restart_tabs:
        check_stale(old["tab_ref"])
    after = snapshot()
    assert len(after) == 1 and after[0]["tab_ref"] == fresh["tab_ref"] and after[0]["active"]
    print(f"Reopened window has new Stile ID {reopened} and new connection {fresh['profile_id']}. "
          "Both closed-connection refs returned stale_target.", flush=True)


def test(args, root):
    root = root.resolve()
    desktop_container = args.desktop_container
    binary = root / "bin/chromectl-real"
    binary.parent.mkdir(mode=0o700)
    shutil.copy2(args.chromectl, binary)
    cue = root / "bin/cue"
    shutil.copy2(args.cue, cue)
    runtime = root / "runtime"
    if len(bytes(runtime / "chromectl" / ("0" * 32 + ".sock"))) >= 108:
        raise ValueError("Choose a shorter --shared directory for Unix socket paths")
    evidence = root / "evidence"
    evidence.mkdir(mode=0o700)
    write_probe(root / "bin/chromectl", binary, evidence)
    paths = {"HOME": "home", "XDG_RUNTIME_DIR": runtime.name, "XDG_CONFIG_HOME": "config",
             "XDG_CACHE_HOME": "cache", "XDG_DATA_HOME": "data"}
    env = {"PATH": f"{binary.parent}:/usr/local/bin:/usr/bin:/bin", "LANG": "C.UTF-8"}
    for name, directory in paths.items():
        folder = root / directory
        folder.mkdir(mode=0o700)
        env[name] = str(folder)
    extension = root / "data/chromectl/extension"
    desktop_env = dict(WLR_BACKENDS="headless", WLR_RENDERER="pixman", WLR_HEADLESS_OUTPUTS="2")

    def command(argv, desktop, additional=None):
        child_env = dict(env, **(additional or {}))
        if desktop:
            child_env.update(desktop_env)
        argv = list(map(str, argv))
        if desktop and desktop_container:
            options = ["docker", "exec", "-i", "--user", f"{os.getuid()}:{os.getgid()}"]
            for k, v in child_env.items():
                options.extend(["--env", f"{k}={v}"])
            return [*options, desktop_container, *argv], os.environ
        return argv, child_env

    with ExitStack() as children:
        def start(*args, desktop=True, additional=None, stdin=None, error_log=None):
            if desktop and desktop_container:
                pidfile = root / f"child-{args[0]}.pid"
                args = ("sh", "-c", 'echo $$ > "$1"; shift; exec "$@"', "runner", pidfile, *args)
            else:
                pidfile = None
            argv, proc_env = command(args, desktop, additional)
            log = children.enter_context(error_log.open("wb")) if error_log else subprocess.DEVNULL
            child = subprocess.Popen(argv, env=proc_env, cwd=root, stdin=stdin,
                                     stdout=subprocess.DEVNULL, stderr=log, start_new_session=True)
            children.callback(stop, child)
            if pidfile:
                # Terminating a docker exec client does not stop its remote process.
                def stop_remote():
                    if child.poll() is None and pidfile.is_file():
                        pid = int(pidfile.read_text())
                        kill, e = command(["kill", "-TERM", str(pid)], True)
                        subprocess.run(kill, env=e, timeout=4, capture_output=True)
                children.callback(stop_remote)
            return child

        def run(*args, desktop=True):
            argv, proc_env = command(args, desktop)
            result = subprocess.run(argv, env=proc_env, cwd=root, capture_output=True, timeout=8)
            result.check_returncode()
            return result.stdout

        def stile(*args):
            return json.loads(run("stile", *args))["result"]

        def outputs():
            try:
                rows = stile("get", "outputs")
            except (subprocess.CalledProcessError, json.JSONDecodeError):
                return None
            return rows if len(rows) == 2 and all(x.get("visible_workspace") for x in rows) else None

        initial_tabs = None
        initial_windows = None
        expected_active = {}

        def windows():
            return {w["id"]: (w["app_id"], w["workspace"], w["visible"])
                    for w in stile("get", "windows")}

        def identity(row):
            return tuple(row[field] for field in ("profile_id", "window_id", "tab_id", "tab_ref", "url"))

        def snapshot(*, starting=False, profile=None):
            selector = ["--profile", profile] if profile else []
            argv, e = command([binary, *selector, "tabs", "--json"], False)
            r = subprocess.run(argv, env=e, cwd=root, capture_output=True, timeout=5)
            if r.returncode == 1 and json.loads(r.stdout).get("error", {}).get("code") == "not_connected":
                assert starting, "Fixture disconnected after setup"
                return []
            r.check_returncode()
            data = json.loads(r.stdout)
            assert data["schema_version"] == 1
            if data["warnings"]:
                assert starting, "Partial Chrome snapshot after setup"
                return []
            return data["tabs"]

        def tabs():
            listing = snapshot(starting=initial_tabs is None)
            rows = {row["title"].split(" / ", 1)[0]: row for row in listing}
            if initial_tabs is not None:
                assert len(rows) == len(listing) == len(initial_tabs), "Changed fixture tab count"
                assert rows.keys() == initial_tabs.keys(), "Changed fixture tab set"
                assert windows() == initial_windows, "Changed Stile window set, workspace or visibility"
                workspaces = {o["name"]: o["visible_workspace"] for o in stile("get", "outputs")}
                assert workspaces == initial_workspaces, "Moved a workspace to another output"
                for name, row in rows.items():
                    assert identity(row) == identity(initial_tabs[name]), f"Changed {name} tab identity"
                    assert row["active"] is expected_active[name], f"Unexpected {name} activation"
            return rows

        browsers = {}
        ledgers_by_root = {}
        ledgers_by_connection = {}
        instrumented = args.pairing_control or args.paired_handoff_control

        def live_profiles():
            return json.loads(run(binary, "status", "--json", desktop=False))["profiles"]

        def sample_profile(profile):
            from chrome_focus_probe import sample
            if profile not in ledgers_by_connection:
                # The reconnect control has one installed profile and one live connection.
                assert len(ledgers_by_root) == 1 and [p["profile_id"] for p in live_profiles()] == [profile]
                ledgers_by_connection[profile] = next(iter(ledgers_by_root.values()))
            return sample(ledgers_by_connection[profile], lambda: snapshot(profile=profile))

        def browser(profile, names, output, *, connected=True, new_window=False):
            workspace = output["visible_workspace"]
            stile("workspace", str(workspace))
            old = {w["id"] for w in stile("get", "windows")}
            browser_env = dict(env, CHROME_USER_DATA_DIR=str(root / profile))
            if connected and not new_window:
                subprocess.run([binary, "install"], env=browser_env, cwd=root, check=True,
                               capture_output=True, timeout=8)
                if instrumented:
                    from chrome_focus_probe import install
                    previous = {p["profile_id"] for p in live_profiles()}
                    ledgers_by_root[profile] = install(root, profile)
            flags = [f"--load-extension={extension}"] if connected else ["--disable-extensions"]
            if new_window:
                flags.append("--new-window")
            if args.pairing_control:
                pages = ["data:text/html," + quote(f"<title>{n}</title>") for n in names]
            else:
                pages = [synthetic_page(n) for n in names]
            browser_log = root / f"{profile}-{len(old)}.log"
            proc = start(args.browser, "--ozone-platform=wayland", "--no-first-run",
                         "--no-default-browser-check", "--disable-background-networking",
                         "--disable-component-update", "--disable-sync", "--no-proxy-server",
                         "--host-resolver-rules=MAP * ~NOTFOUND", f"--user-data-dir={root / profile}",
                         *flags, *pages,
                         additional={"CHROME_USER_DATA_DIR": str(root / profile)}, desktop=False,
                         error_log=browser_log)
            if not new_window:
                browsers[profile] = proc

            def ready():
                if proc.poll() is not None and not (new_window and proc.returncode == 0):
                    diagnostic = browser_log.read_text(errors="replace")
                    sandbox = "sandbox" in diagnostic.lower() or "namespace" in diagnostic.lower()
                    raise RuntimeError(f"Chromium exited {proc.returncode} before opening a window"
                                       + (" (sandbox startup failure)" if sandbox else ""))
                found = [w for w in stile("get", "windows")
                         if w["id"] not in old and w["workspace"] == workspace]
                return found[0]["id"] if len(found) == 1 else None
            window = wait(f"{profile} Wayland window on {output['name']}", ready)
            if instrumented and connected and not new_window:
                def connected_id():
                    added = {p["profile_id"] for p in live_profiles()} - previous
                    return next(iter(added)) if len(added) == 1 else None
                connection = wait("one new native connection for this fixture host", connected_id)
                ledgers_by_connection[connection] = ledgers_by_root[profile]
            if connected and not args.pairing_control:
                wait(f"{profile} native host returned its test pages", lambda: set(names) <= tabs().keys())
            return window

        marker = runtime / "display"
        start("river", "-no-xwayland", "-c", 'echo "$WAYLAND_DISPLAY" > "$XDG_RUNTIME_DIR/display"')
        env["WAYLAND_DISPLAY"] = wait("River socket", lambda: marker.exists() and marker.read_text().strip())
        config = root / "stile.toml"
        exit_file = evidence / "cue-exit"
        launch = ["sh", "-c", '"$1"; code=$?; echo "$code" > "$2.new" && mv "$2.new" "$2"; exit "$code"',
                  "cue-fixture", str(cue), str(exit_file)]
        config.write_text('version = 1\n[mouse]\nfocus_follows_mouse = false\n[bindings.press]\n'
                          'F8 = { command = { op = "spawn", argv = ' + json.dumps(launch)
                          + ' }, warp = false }\n')
        start("stile", "run", "--session", "nested", "--config", config)
        source_output, target_output = wait("two River outputs", outputs)
        # Attach a virtual keyboard without sending a key to either browser.
        start("wtype", "-", stdin=subprocess.PIPE)
        if args.pairing_control:
            def check_stale(ref):
                # Both old refs belong to a connection that demonstrably closed.
                r = subprocess.run([binary, "focus", ref], env=env, capture_output=True, timeout=5)
                assert r.returncode == 1 and r.stderr == b""
                expected = json.loads((args.specimens / "stale_target.json").read_text())
                assert json.loads(r.stdout) == expected
            def restart_host(profile):
                # The pinned producer fixture finds the exact executable in this disposable
                # browser's descendants. The pidfd is used only to control the test lifecycle.
                import runpy
                producer = args.specimens.resolve().parents[1]
                helpers = runpy.run_path(str(producer / "scripts/live-native.py"))
                fd = helpers["find_host"](browsers[profile], binary)
                try:
                    signal.pidfd_send_signal(fd, signal.SIGTERM)
                    assert helpers["exited"](fd, 5000), "Fixture native host did not exit"
                finally:
                    os.close(fd)
            pairing_control(browser, lambda profile: stop(browsers.pop(profile)), restart_host, snapshot,
                            stile, live_profiles, check_stale, (source_output, target_output), sample_profile)
            return
        initial_workspaces = {o["name"]: o["visible_workspace"] for o in (source_output, target_output)}
        # The first window has two pages. Select its initially inactive page.
        names = ["Apricot", "Juniper"]
        target_window = browser("target-profile", names, target_output)
        source_window = browser("source-profile", ["Cobalt"], source_output)
        initial_tabs = tabs()
        assert set(initial_tabs) == {"Cobalt", *names}
        assert all(row["title"] == name for name, row in initial_tabs.items())
        assert len({row["tab_ref"] for row in initial_tabs.values()}) == 3
        target, sibling = sorted([initial_tabs[n] for n in names], key=lambda row: row["active"])
        assert target["active"] is False and sibling["active"] is True
        source = initial_tabs["Cobalt"]
        assert source["active"] is True and source["profile_id"] != target["profile_id"]
        assert (sibling["profile_id"], sibling["window_id"]) == (target["profile_id"], target["window_id"])
        assert sibling["tab_id"] != target["tab_id"]
        expected_active = {name: row["active"] for name, row in initial_tabs.items()}
        initial_windows = windows()
        assert set(initial_windows) == {target_window, source_window}
        assert initial_windows[source_window][1:] == (source_output["visible_workspace"], True)
        assert initial_windows[target_window][1:] == (target_output["visible_workspace"], True)

        learned = {}
        if args.paired_handoff_control:
            source_key = (source["profile_id"], source["window_id"])
            target_key = (target["profile_id"], target["window_id"])
            profiles = {source_key[0], target_key[0]}
            for label, window, oracle in [("source", source_window, source_key),
                                          ("target", target_window, target_key),
                                          ("source again", source_window, source_key)]:
                # Commands set fixture ground truth. The in-memory table uses only the independently
                # observed browser focus plus Stile's reported current window, never titles or the oracle.
                stile("--no-warp", "focus", "--window", window)
                wait("fixture focus for measurement",
                     lambda: (stile("get", "focused")["window"] or {}).get("id") == window)
                pair, epochs = observe_focus(label, window, profiles, sample_profile, stile)
                assert pair is not None
                key, context = pair
                assert context[1] == window and key == oracle, "Pre-action observation disagreed with oracle"
                assert learned.get(key, (context, epochs)) == (context, epochs)
                learned[key] = context, epochs
            assert len(learned) == 2 and len({ctx for ctx, _ in learned.values()}) == 2

        stile("--no-warp", "focus", "--window", source_window)
        run("wtype", "p")
        current = wait("source DOM received the setup key",
                       lambda: (rows := tabs()) and rows["Cobalt"]["title"] == "Cobalt / p" and rows)
        assert all(current[n]["title"] == n for n in names)
        assert stile("get", "focused")["output"] == source_output["name"]
        print("Two Ozone Wayland windows are on separate outputs. Two native hosts listed three pages. "
              "The source DOM received the setup key. The target tab is inactive.", flush=True)

        if args.preflight:
            return
        if args.paired_handoff_control:
            # Revalidate the observed lifetimes before launching Cue. Discard all focus flags here.
            pre_context = focus_context(stile)
            fresh_epochs = generations(profiles, sample_profile)
            assert same_focus([pre_context, focus_context(stile)]) and pre_context[1] == source_window
            assert all(ctx[0] == pre_context[0] and epochs == fresh_epochs for ctx, epochs in learned.values())

        run("wtype", "-k", "F8")
        wait("Cue held exclusive focus", lambda: stile("get", "state")["exclusive_layer_focus"])
        wait("Cue loaded the real Chrome snapshot", lambda: (evidence / "list").exists())
        run("wtype", "-d", "15", target["title"])
        prior = tabs()
        assert all(prior[name]["title"] == row["title"] for name, row in current.items())
        run("wtype", "-k", "Return")
        result = wait("Cue called chromectl focus", lambda: (evidence / "focus").exists()
                      and json.loads((evidence / "focus").read_text()))
        assert result["ref"] == target["tab_ref"] and result["exclusive"] is False, result
        response = result["response"]
        print(f"Cue released exclusive focus before calling chromectl. exit={result['exit']}, "
              f"tab_activated={response.get('tab_activated')}, "
              f"window_focus_requested={response.get('window_focus_requested')}", flush=True)
        assert result["exit"] == 0, response
        # The pinned worker sets true only after windows.update(tab.windowId, {focused: true})
        # returns that same window ID for the tab it just activated.
        assert response == json.loads((args.specimens / "focus.json").read_text()), response
        status = wait("the F8-launched Cue process exited",
                      lambda: exit_file.is_file() and exit_file.read_text().strip())
        assert int(status) == 0, f"Cue exited {status} after the focus reply"
        expected_active[target["title"]] = True
        expected_active[sibling["title"]] = False
        before = tabs()
        assert all(before[name]["title"] == row["title"] for name, row in current.items())
        print(f"Chrome acknowledged the request for window {target['window_id']} in profile "
              f"{target['profile_id']} after activating tab {target['tab_id']}.", flush=True)

        def send_and_observe(token, before):
            run("wtype", "-d", "20", token)
            def receiver():
                rows = tabs()
                seen = {}
                for name, row in rows.items():
                    title = before[name]["title"]
                    if row["title"] != title:
                        prefix = title if " / " in title else title + " / "
                        assert row["title"].startswith(prefix), f"Unexpected title change in {name}"
                        suffix = row["title"][len(prefix):]
                        assert suffix and token.startswith(suffix), f"Unexpected keys in {name}"
                        seen[name] = suffix
                assert len(seen) <= 1, f"Keyboard token reached multiple pages: {list(seen)}"
                if seen:
                    name, keys = next(iter(seen.items()))
                    if keys == token:
                        return name
                return None
            received = wait("one page received the complete trusted DOM token", receiver)
            assert receiver() == received, "Keyboard receipt changed on the next snapshot"
            print(f"Trusted DOM token {token} reached {received} only.", flush=True)
            return received

        if args.paired_handoff_control:
            # Reuse the pre-overlay observation only after Cue exited and this exact ref was active.
            row = before[target["title"]]
            (instance, window), _ = learned[(row["profile_id"], row["window_id"])]
            current_context = focus_context(stile)
            assert current_context and current_context[0] == instance
            assert row["active"] and row["tab_ref"] == target["tab_ref"] and window in windows()
            print(f"Fixture-only control focuses previously observed Stile ID {window}.", flush=True)
            stile("--no-warp", "focus", "--window", window)
        received = send_and_observe("k" + secrets.token_hex(4), before)
        refs = (evidence / "focus-refs").read_text().splitlines()
        assert [json.loads(ref) for ref in refs] == [target["tab_ref"]], "Unexpected focus invocation"
        if received == target["title"]:
            return
        assert not args.paired_handoff_control, f"Paired fixture delivered the token to {received}"
        assert received == "Cobalt", f"Unexpected destination: {received}"
        message = f"Keyboard remained on source Cobalt after Chrome activated {target['title']}."
        print(message, flush=True)
        if args.strict_key_delivery:
            # Diagnostic only. The fixture recorded the Stile ID when it created the window.
            try:
                before = tabs()
                print(f"Explicit ID diagnostic: Stile window {target_window} on {target_output['name']}.",
                      flush=True)
                stile("--no-warp", "focus", "--window", target_window)
                assert send_and_observe("d" + secrets.token_hex(4), before) == target["title"]
                print("Explicit ID diagnostic passed.", flush=True)
            except Exception as diagnostic_error:
                print(f"Explicit ID diagnostic failed: {diagnostic_error}", flush=True)
            raise AssertionError(message)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cue", type=Path)
    parser.add_argument("chromectl", type=Path)
    parser.add_argument("browser", type=Path)
    parser.add_argument("--specimens", type=Path, required=True,
                        help="fixtures/v1 from the pinned chromectl producer")
    parser.add_argument("--desktop-container",
                        help="Run River, Stile and Cue here. Bind --shared at the same path.")
    parser.add_argument("--shared", type=Path, default=None)
    parser.add_argument("--strict-key-delivery", action="store_true",
                        help="Require the compositor to deliver keys to the newly activated tab.")
    parser.add_argument("--pairing-control", action="store_true",
                        help="Sample the v1 CLI at known compositor focus transitions before invoking Cue.")
    parser.add_argument("--paired-handoff-control", action="store_true",
                        help="Use a pre-overlay test measurement for one fixture-only Stile focus request.")
    parser.add_argument("--preflight", action="store_true",
                        help="Verify the profiles, windows, native hosts and original key receiver.")
    args = parser.parse_args()
    if os.getuid() == 0:
        parser.error("Run with a disposable non-root user")
    with tempfile.TemporaryDirectory(prefix="cue-chrome-", dir=args.shared) as directory:
        test(args, Path(directory))
