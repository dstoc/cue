"""Verify cross-output Chrome tab activation and report which page receives keyboard input."""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import secrets
import shlex
import shutil
import signal
import subprocess
import tempfile
import time
from urllib.parse import quote

from chrome_stile_trace import trace_stile


def wait(label, probe, timeout=20):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = probe()
        if value:
            return value
        time.sleep(0.05)
    raise AssertionError(f"Timed out waiting for {label}")


def wait_for_ordinary_desktop(stile, window, observe):
    # The disposable browsers can still resize and wake their native hosts after mapping.
    # Sample only before F8. Cue gets no fixture data or retries.
    last_revision = since = None
    def ready():
        nonlocal last_revision, since
        before = stile("get", "state")
        start = time.monotonic()
        first, second = observe(), observe()
        elapsed = time.monotonic() - start
        after = stile("get", "state")
        if (not first or first != second or elapsed > 0.110
                or before["instance"] != after["instance"] or before["revision"] != after["revision"]
                or any(s["locked"] or s["exclusive_layer_focus"] or s["focused_window"] != window
                       for s in (before, after))):
            last_revision = None
            return
        revision = (after["instance"], after["revision"])
        if revision != last_revision:
            last_revision, since = revision, start
            return
        if time.monotonic() - since >= 0.3:
            print(f"Before F8: Stile revision {revision[1]} stable for at least 300 ms; "
                  f"two stock Chrome reads took {elapsed * 1000:.0f} ms.", flush=True)
            return second
    return wait("settled ordinary Stile window and bounded Chrome readings before F8", ready)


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
    # The startup sampler has a short budget. Forward observation calls directly.
    probe = path.with_name("record-chromectl.py")
    path.write_text("#!/bin/bash\n"
                    'if [ "$1" = windows ]; then\n'
                    f"  if [ -f {shlex.quote(str(evidence / 'focus'))} ]; then phase=after; else phase=before; fi\n"
                    f'  sample={shlex.quote(str(evidence))}/window-"$phase".$$."$EPOCHREALTIME"\n'
                    '  : > "$sample" || exit 1\n'
                    f'  printf "%s\\n" "$sample" >> {shlex.quote(str(evidence / "observations"))} || exit 1\n'
                    f'  exec {shlex.quote(str(binary))} "$@" > >(tee "$sample")\nfi\n'
                    f'exec python3 {shlex.quote(str(probe))} "$@"\n')
    probe.write_text(f"""#!/usr/bin/env python3
import json, pathlib, subprocess, sys
args = sys.argv[1:]
focus = len(args) > 1 and args[0] == "focus"
sessions = args[:1] in (["recent"], ["restore"], ["synced-tabs"], ["open-synced"])
if focus:
    with (pathlib.Path({str(evidence)!r}) / "focus-refs").open("a") as trace:
        print(json.dumps(args[1]), file=trace)
if focus or sessions:
    state = subprocess.run(["stile", "get", "state"], capture_output=True, timeout=3)
    exclusive = json.loads(state.stdout)["result"]["exclusive_layer_focus"]
result = subprocess.run([{str(binary)!r}, *args], capture_output=True, timeout=5)
if focus or args == ["tabs", "--json"]:
    payload = json.loads(result.stdout)
    record = ({{"args":args, "ref":args[1], "exclusive":exclusive,
               "response":payload,
               "exit":result.returncode}} if focus else {{"listed":result.returncode == 0}})
    dest = pathlib.Path({str(evidence)!r}) / ("focus" if focus else "list")
    temp = dest.with_suffix(".new")
    temp.write_text(json.dumps(record))
    temp.replace(dest)
if sessions:
    payload = json.loads(result.stdout)
    record = {{"args": args, "exclusive": exclusive, "exit": result.returncode,
               "error": payload.get("error", {{}}).get("code"), "warnings": [
                   [w["profile_id"], w["code"]] for w in payload.get("warnings", [])]}}
    if args[0] == "synced-tabs" and result.returncode == 0:
        record["count"] = len(payload["tabs"])
    if args[0] in ("restore", "open-synced"):
        record["receipt"] = payload
    with (pathlib.Path({str(evidence)!r}) / "sessions").open("a") as trace:
        print(json.dumps(record), file=trace)
sys.stdout.buffer.write(result.stdout)
sys.stderr.buffer.write(result.stderr)
sys.exit(result.returncode)
""")
    path.chmod(0o755)


def send_and_observe(run, tabs, token, before):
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

        def tabs():
            argv, e = command([binary, "tabs", "--json"], False)
            r = subprocess.run(argv, env=e, cwd=root, capture_output=True, timeout=5)
            if r.returncode == 1 and json.loads(r.stdout).get("error", {}).get("code") == "not_connected":
                assert initial_tabs is None, "Fixture disconnected after setup"
                return {}
            r.check_returncode()
            data = json.loads(r.stdout)
            assert data["schema_version"] == 1
            if data["warnings"]:
                assert initial_tabs is None, "Partial Chrome snapshot after setup"
                return {}
            rows = {row["title"].split(" / ", 1)[0]: row for row in data["tabs"]}
            if initial_tabs is not None:
                assert len(rows) == len(data["tabs"]) == len(initial_tabs), "Changed fixture tab count"
                assert rows.keys() == initial_tabs.keys(), "Changed fixture tab set"
                assert windows() == initial_windows, "Changed Stile window set, workspace or visibility"
                workspaces = {o["name"]: o["visible_workspace"] for o in stile("get", "outputs")}
                assert workspaces == initial_workspaces, "Moved a workspace to another output"
                for name, row in rows.items():
                    assert identity(row) == identity(initial_tabs[name]), f"Changed {name} tab identity"
                    assert row["active"] is expected_active[name], f"Unexpected {name} activation"
            return rows

        def browser(profile, names, output, *, connected=True):
            workspace = output["visible_workspace"]
            stile("workspace", str(workspace))
            old = {w["id"] for w in stile("get", "windows")}
            browser_env = dict(env, CHROME_USER_DATA_DIR=str(root / profile))
            if connected:
                subprocess.run([binary, "install"], env=browser_env, cwd=root, check=True,
                               capture_output=True, timeout=8)
            extension_args = [f"--load-extension={extension}"] if connected else ["--disable-extensions"]
            browser_log = root / f"{profile}.log"
            proc = start(args.browser, "--ozone-platform=wayland", "--no-first-run",
                         "--no-default-browser-check", "--disable-background-networking",
                         "--disable-component-update", "--disable-sync", "--no-proxy-server",
                         "--host-resolver-rules=MAP * ~NOTFOUND", f"--user-data-dir={root / profile}",
                         *extension_args, *map(synthetic_page, names),
                         additional={"CHROME_USER_DATA_DIR": str(root / profile)}, desktop=False,
                         error_log=browser_log)

            def ready():
                if proc.poll() is not None:
                    diagnostic = browser_log.read_text(errors="replace")
                    sandbox = "sandbox" in diagnostic.lower() or "namespace" in diagnostic.lower()
                    raise RuntimeError(f"Chromium exited {proc.returncode} before opening a window"
                                       + (" (sandbox startup failure)" if sandbox else ""))
                found = [w for w in stile("get", "windows")
                         if w["id"] not in old and w["workspace"] == workspace]
                return found[0]["id"] if len(found) == 1 else None
            window = wait(f"{profile} Wayland window on {output['name']}", ready)
            if connected:
                wait(f"{profile} native host returned its test pages", lambda: set(names) <= tabs().keys())
            return window

        marker = runtime / "display"
        start("river", "-no-xwayland", "-c", 'echo "$WAYLAND_DISPLAY" > "$XDG_RUNTIME_DIR/display"')
        env["WAYLAND_DISPLAY"] = wait("River socket", lambda: marker.exists() and marker.read_text().strip())
        # Only the F8-launched process uses the transparent relay. The fixture creates its
        # window oracle separately; Cue gets no mapping from the oracle.
        socket = runtime / "cue-stile.sock"
        mutations, stile_reads = children.enter_context(trace_stile(
            socket, runtime / f"stile-{env['WAYLAND_DISPLAY']}" / "stile.sock", evidence / "focus",
            drop_size_read=evidence / "drop-size-read" if args.case == "dimensions" else None))
        config = root / "stile.toml"
        exit_file = evidence / "cue-exit"
        launch = ["sh", "-c", '"$1"; code=$?; echo "$code" > "$2.new" && mv "$2.new" "$2"; exit "$code"',
                  "cue-fixture", str(cue), str(exit_file)]
        launch = ["env", f"STILE_SOCKET={socket}", *launch]
        if args.case in ("known", "off", "nonchrome-off", "stash-off", "stash-single-off"):
            launch.insert(1, "CUE_CHROME_PAIRING=0")
        config.write_text('version = 1\n[mouse]\nfocus_follows_mouse = false\n[bindings.press]\n'
                          'F8 = { command = { op = "spawn", argv = ' + json.dumps(launch)
                          + ' }, warp = false }\n')
        start("stile", "run", "--session", "nested", "--config", config)
        source_output, target_output = wait("two River outputs", outputs)
        initial_workspaces = {o["name"]: o["visible_workspace"] for o in (source_output, target_output)}
        start("wtype", "-", stdin=subprocess.PIPE)
        if args.recent_sessions:
            from chrome_recent import exercise
            exercise(args, root, binary, runtime, evidence, exit_file, children, run, stile)
            return
        if args.case in ("dimensions", "nonchrome", "nonchrome-off") or args.case.startswith("stash-"):
            from chrome_dimensions import exercise
            exercise(binary, browser, run, stile, tabs, source_output, target_output, evidence, exit_file, mutations,
                     editor_start=start if args.case != "dimensions" else None, disabled=args.case in ("nonchrome-off", "stash-off", "stash-single-off"),
                     stash_case=args.case if args.case.startswith("stash-") else None)
            return
        # The first window has two pages. Select its initially inactive page.
        names = ["Apricot", "Juniper"]
        target_window = browser("target-profile", names, target_output)
        source_window = browser("source-profile", ["Cobalt"], source_output)
        expected_windows = {target_window, source_window}
        if args.case in ("mismatch", "unconnected"):
            # Two connected Chrome windows plus an ordinary Chrome window without the extension.
            # The connected inventory cannot identify the other Stile window by elimination.
            extra = browser("unconnected-profile", ["Slate"], source_output, connected=False)
            expected_windows.add(extra)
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
        assert set(initial_windows) == expected_windows
        assert len({row[0] for row in initial_windows.values()}) == 1
        assert initial_windows[source_window][1:] == (source_output["visible_workspace"], True)
        assert initial_windows[target_window][1:] == (target_output["visible_workspace"], True)

        # In the positive and its controls, the target's inactive tab and the ordinarily
        # focused sibling belong to the same window. Both Chrome processes use stock #9.
        origin_is_target = args.case in ("learned", "expired", "layer")
        origin, witness = (target_window, sibling["title"]) if origin_is_target else (source_window, "Cobalt")
        if args.case == "unconnected":
            origin, witness = extra, "Slate"
        stile("--no-warp", "focus", "--window", origin)
        run("wtype", "p")
        if args.case == "unconnected":
            # The fixture knows Slate's Stile ID from creation; its page changes the toplevel
            # title on a trusted key. The unconnected browser is absent from stock tab listings.
            wait("unconnected Slate received p", lambda:
                 any(w["id"] == origin and "Slate / p" in w["title"] for w in stile("get", "windows")))
            current = tabs()
        else:
            current = wait("only the ordinarily focused DOM received the setup key", lambda:
                           (rows := tabs()) and rows[witness]["title"] == witness + " / p" and rows)
        assert all(row["title"] == name for name, row in current.items() if name != witness)
        print(f"Two outputs, {len(initial_windows)} disposable Wayland windows, app_id={initial_windows[origin][0]}. "
              f"Before Cue opened, the trusted setup key reached {witness} only.", flush=True)

        def browser_observation():
            data = json.loads(run(binary, "windows", "--json", desktop=False))
            assert data["schema_version"] == 1 and not data["warnings"], data.get("warnings")
            profiles = {p["profile_id"] for p in data["profiles"]}
            assert profiles == {source["profile_id"], target["profile_id"]}
            return {(p["profile_id"], w["window_id"]): w for p in data["profiles"] for w in p["windows"]}

        target_identity = (target["profile_id"], target["window_id"])
        source_identity = (source["profile_id"], source["window_id"])
        ordinary = target_identity if origin_is_target else source_identity
        def observes(claims):
            observation = browser_observation()
            if {key for key, window in observation.items() if window["focused"]} == claims:
                return observation
        if args.preflight:
            return
        starting_claims = set() if args.case == "unconnected" else {ordinary}
        if args.case in ("cross", "learned", "mismatch", "expired"):
            fixture_view = wait_for_ordinary_desktop(stile, origin, lambda: observes(starting_claims))
        else:
            fixture_view = wait("stock Chrome reports the expected ordinary focus", lambda: observes(starting_claims))
        target_ref = fixture_view[target_identity]["window_ref"]
        if args.case == "known":
            # The older research control acquired these pairs before Cue opened. Keep them
            # in fixture memory and run Cue with pairing disabled.
            known = {}
            for window, expected_id in ((target_window, target_identity), (source_window, source_identity)):
                stile("--no-warp", "focus", "--window", window)
                def paired():
                    before = stile("get", "state")
                    observed = observes({expected_id})
                    after = stile("get", "state")
                    if (observed and before["focused_window"] == after["focused_window"] == window
                            and not before["exclusive_layer_focus"] and not after["exclusive_layer_focus"]):
                        return observed[expected_id]["window_ref"]
                known[wait("fixture's pre-overlay pair for the actual focused window", paired)] = window
            assert known[target_ref] == target_window and len(known) == 2
        if args.case == "layer":
            helper = root / "chrome_layer_control.py"
            shutil.copy2(Path(__file__).with_name(helper.name), helper)
            ready, key_file = root / "layer-ready", root / "layer-key"
            layer = start("python3", helper, target_output["name"], ready, key_file,
                          error_log=root / "layer.log")
            wait("on-demand layer took the keyboard", ready.is_file)
            run("wtype", "q")
            wait("on-demand layer received q", lambda: key_file.is_file() and key_file.read_text().strip() == "q")
            state = stile("get", "state")
            assert state["focused_window"] == target_window and not state["exclusive_layer_focus"], state
            layer_view = browser_observation()
            layer_claims = {window["window_ref"] for window in layer_view.values() if window["focused"]}
            after_q = tabs()
            assert all(after_q[n]["title"] == row["title"] for n, row in current.items())
            print(f"On-demand layer received q. Stile still named the target Chrome window. "
                  f"Chrome reported {len(layer_claims)} focused window(s), "
                  f"including the ordinary target: {target_ref in layer_claims}.", flush=True)
        launch_time = time.monotonic()
        run("wtype", "-k", "F8")
        # The provider starts after Cue's bounded observation. Poll its local marker so
        # the fixture does not start additional docker exec processes during that observation.
        wait("Cue loaded the real Chrome snapshot", lambda: (evidence / "list").exists())
        wait("Cue held exclusive focus", lambda: stile("get", "state")["exclusive_layer_focus"])
        print(f"F8 to verified live list and exclusive focus: {(time.monotonic() - launch_time) * 1000:.0f} ms "
              "(includes input, provider completion, IPC and polling).", flush=True)
        print(f"First Cue Stile connection before typing (ms from connection): {stile_reads}", flush=True)
        observations = evidence / "observations"
        def samples(phase=None):
            readings = []
            for line in observations.read_text().splitlines() if observations.exists() else ():
                file = Path(line)
                if phase and not file.name.startswith(f"window-{phase}."):
                    continue
                try:
                    readings.append(json.loads(file.read_bytes()))
                except json.JSONDecodeError:
                    readings.append({})  # Empty output or a bounded command that ended early.
            return readings
        def view(sample):
            assert not sample["warnings"], sample["warnings"]
            return {p["profile_id"]: (p["focus_epoch"], {w["window_ref"]: w["focused"] for w in p["windows"]})
                    for p in sample["profiles"]}

        if args.case in ("learned", "cross", "mismatch", "expired"):
            wait("two ordinary pre-overlay Chrome observations", lambda: len(samples()) >= 2, timeout=3)
            first, second = (view(sample) for sample in samples()[:2])
            ordinary_ref = fixture_view[ordinary]["window_ref"]
            assert first == second and first[ordinary[0]][1][ordinary_ref]
            assert sum(flag for _, window_flags in first.values() for flag in window_flags.values()) == 1
        if args.case == "expired":
            time.sleep(16)  # Cue's invocation-local observation expires after 15 seconds.
        if args.case == "layer":
            key_file.with_suffix(".stop").touch()
            assert layer.wait(timeout=5) == 0
        if origin_is_target or args.case == "unconnected":
            # Cue keeps the exclusive keyboard; change the window that would receive keys on release.
            stile("--no-warp", "focus", "--window", source_window)
            def underlying_source():
                state = stile("get", "state")
                return state["exclusive_layer_focus"] and state["focused_window"] == source_window
            wait("Cobalt became underlying focus while Cue kept the exclusive keyboard", underlying_source)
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
        expected = json.loads((args.specimens / "focus.json").read_text())
        observed = response.copy()
        confirmed = observed.pop("activated_window_ref", None)
        assert observed == expected, response
        status = wait("the F8-launched Cue process exited",
                      lambda: exit_file.is_file() and exit_file.read_text().strip())
        assert int(status) == 0, f"Cue exited {status} after the focus reply"
        observed_windows = samples()
        summaries = []
        for sample in observed_windows:
            if "profiles" in sample:
                windows_in_view = [w for profile in sample["profiles"] for w in profile["windows"]]
                summaries.append((sum(w["focused"] for w in windows_in_view), len(sample["warnings"])))
            else:
                summaries.append((None, sample.get("error", {}).get("code", "unavailable")))
        print(f"Stock Chrome observation (focused windows, warnings): {summaries}", flush=True)
        enriched = ["focus", target["tab_ref"], "--window-receipt", "--json"]
        expect_focus = args.case in ("learned", "cross")
        if args.case == "layer":
            # The layer holds actual keys even if Chrome still advertises the underlying window.
            # A receipted action for that plausible pair may focus only the real selected target.
            if result["args"] == enriched:
                assert len(observed_windows) >= 2
                first, second = map(view, observed_windows[:2])
                claimed = {ref for _, flags in first.values() for ref, focused in flags.items() if focused}
                assert first == second and claimed == {target_ref}, (summaries, claimed)
                assert confirmed == target_ref, response
                ordinary_ref = target_ref
                after = samples("after")
                safe_after = False
                if len(after) == 1 and not after[0].get("warnings", True):
                    post = view(after[0])
                    post_ids = {(p["profile_id"], w["window_id"]): w["window_ref"]
                                for p in after[0]["profiles"] for w in p["windows"]}
                    before_ids = {key: w["window_ref"] for key, w in fixture_view.items()}
                    post_claims = sum(flag for _, flags in post.values() for flag in flags.values())
                    safe_after = post.keys() == first.keys() and post_ids == before_ids and post_claims <= 1
                assert safe_after or not mutations, "ambiguous or unavailable window check issued Stile focus"
                expect_focus = bool(mutations)
                print(f"Layer control: fresh unambiguous window inventory={safe_after}, "
                      f"Cue-issued Stile focus requests={len(mutations)}.", flush=True)
            else:
                assert result["args"] == ["focus", target["tab_ref"]], result
        if expect_focus or args.case == "mismatch":
            assert result["args"] == ["focus", target["tab_ref"], "--window-receipt", "--json"], result
            assert confirmed == target_ref, response
            assert (confirmed == ordinary_ref) == (args.case in ("learned", "layer"))
            if expect_focus:
                after = samples("after")
                assert after and any(confirmed in view(sample)[target["profile_id"]][1] for sample in after), (
                    "Missing fresh post-activation window lifetime observation")
        elif args.case in ("off", "known"):
            assert result["args"] == ["focus", target["tab_ref"]], result
            assert not observations.exists(), "opt-out observed Chrome windows"
        elif args.case in ("expired", "unconnected"):
            assert result["args"] == ["focus", target["tab_ref"]], "ineligible pair requested a receipt"
            if args.case == "unconnected":
                assert summaries and all(count == 0 and warnings == 0 for count, warnings in summaries), summaries
        expected_active[target["title"]] = True
        expected_active[sibling["title"]] = False
        before = tabs()
        assert all(before[name]["title"] == row["title"] for name, row in current.items())
        print(f"Chrome acknowledged the request for window {target['window_id']} in profile "
              f"{target['profile_id']} after activating tab {target['tab_id']}.", flush=True)

        # Observe automatic delivery before any further activation, pointer or focus command.
        received = send_and_observe(run, tabs, "k" + secrets.token_hex(4), before)
        refs = (evidence / "focus-refs").read_text().splitlines()
        assert [json.loads(ref) for ref in refs] == [target["tab_ref"]], "Unexpected focus invocation"
        if expect_focus:
            assert mutations == [({"op": "focus_window", "window": target_window}, False, True)], mutations
            assert received == target["title"], "Cue's learned handoff did not deliver the physical key"
            print(f"{args.case}: Cue validated the exact Chrome receipt and sent one Stile focus "
                  f"after release. Only {received} got the key.", flush=True)
            return
        assert not mutations, f"Unexpected Cue-issued Stile focus: {mutations}"
        assert received == "Cobalt", f"Unexpected fallback recipient: {received}"
        message = f"{args.case}: keyboard remained on Cobalt after Chrome activated {target['title']}."
        print(message, flush=True)
        if args.case == "known":
            # Recheck this reference before the fixture-only action, after the stock key receipt.
            before = tabs()
            live_ref = browser_observation()[target_identity]["window_ref"]
            assert live_ref == target_ref
            stile("--no-warp", "focus", "--window", known[live_ref])
            assert send_and_observe(run, tabs, "g" + secrets.token_hex(4), before) == target["title"]
            print("Separate known-target control: Stile's exact window ID redirected the trusted key.", flush=True)
        if args.strict_key_delivery:
            # Diagnostic only. The fixture recorded the Stile ID when it created the window.
            try:
                before = tabs()
                print(f"Explicit ID diagnostic: Stile window {target_window} on {target_output['name']}.",
                      flush=True)
                stile("--no-warp", "focus", "--window", target_window)
                assert send_and_observe(run, tabs, "d" + secrets.token_hex(4), before) == target["title"]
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
    parser.add_argument("--case", choices=("cross", "mismatch", "known", "learned", "off", "expired", "layer", "unconnected",
                                          "dimensions", "nonchrome", "nonchrome-off", "stash-distinct", "stash-equal",
                                          "stash-changed", "stash-old", "stash-off", "stash-single", "stash-single-changed",
                                          "stash-single-decoy", "stash-single-one-tab", "stash-single-active", "stash-single-off"),
                        default="cross")
    parser.add_argument("--recent-sessions", type=Path,
                        help="Run Cue's restore test with the pinned producer's scripts/live-sessions.py")
    parser.add_argument("--strict-key-delivery", action="store_true",
                        help="Require the compositor to deliver keys to the newly activated tab.")
    parser.add_argument("--preflight", action="store_true",
                        help="Verify the profiles, windows, native hosts and original key receiver.")
    args = parser.parse_args()
    if os.getuid() == 0:
        parser.error("Run with a disposable non-root user")
    with tempfile.TemporaryDirectory(prefix="cue-chrome-", dir=args.shared) as directory:
        test(args, Path(directory))
