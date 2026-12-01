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
    record = ({{"ref":args[1], "exclusive":exclusive,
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

        def browser(profile, names, output):
            workspace = output["visible_workspace"]
            stile("workspace", str(workspace))
            old = {w["id"] for w in stile("get", "windows")}
            browser_env = dict(env, CHROME_USER_DATA_DIR=str(root / profile))
            subprocess.run([binary, "install"], env=browser_env, cwd=root, check=True,
                           capture_output=True, timeout=8)
            browser_log = root / f"{profile}.log"
            proc = start(args.browser, "--ozone-platform=wayland", "--no-first-run",
                         "--no-default-browser-check", "--disable-background-networking",
                         "--disable-component-update", "--disable-sync", "--no-proxy-server",
                         "--host-resolver-rules=MAP * ~NOTFOUND", f"--user-data-dir={root / profile}",
                         f"--load-extension={extension}", *map(synthetic_page, names),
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
        initial_workspaces = {o["name"]: o["visible_workspace"] for o in (source_output, target_output)}
        start("wtype", "-", stdin=subprocess.PIPE)
        if args.recent_sessions:
            from chrome_recent import exercise
            exercise(args, root, binary, runtime, evidence, exit_file, children, run, stile)
            return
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

        # Observe automatic delivery before any further activation, pointer or focus command.
        received = send_and_observe("k" + secrets.token_hex(4), before)
        refs = (evidence / "focus-refs").read_text().splitlines()
        assert [json.loads(ref) for ref in refs] == [target["tab_ref"]], "Unexpected focus invocation"
        if received == target["title"]:
            return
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
