"""Verify key delivery to a disposable Chrome tab on a different River output."""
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

        def tabs():
            argv, e = command([binary, "tabs", "--json"], False)
            r = subprocess.run(argv, env=e, cwd=root, capture_output=True, timeout=5)
            if r.returncode == 1 and json.loads(r.stdout).get("error", {}).get("code") == "not_connected":
                return {}
            r.check_returncode()
            data = json.loads(r.stdout)
            assert data["schema_version"] == 1
            if data["warnings"]:
                return {}
            return {row["title"].split(" / ")[0]: row for row in data["tabs"]}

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
        config.write_text('version = 1\n[mouse]\nfocus_follows_mouse = false\n[bindings.press]\n'
                          'F8 = { command = { op = "spawn", argv = [' + json.dumps(str(cue))
                          + '] }, warp = false }\n')
        start("stile", "run", "--session", "nested", "--config", config)
        source_output, target_output = wait("two River outputs", outputs)
        start("wtype", "-", stdin=subprocess.PIPE)
        # The first window has two pages. Select its initially inactive page.
        names = ["Apricot", "Juniper"]
        target_window = browser("target-profile", names, target_output)
        source_window = browser("source-profile", ["Cobalt"], source_output)
        stile("--no-warp", "focus", "--window", source_window)
        run("wtype", "p")
        current = wait("source DOM received the setup key",
                       lambda: (rows := tabs()) and rows["Cobalt"]["title"] == "Cobalt / p" and rows)
        target, sibling = sorted([current[n] for n in names], key=lambda row: row["active"])
        assert target["active"] is False and sibling["active"] is True
        assert target["profile_id"] != current["Cobalt"]["profile_id"]
        assert target["window_id"] == sibling["window_id"]
        assert stile("get", "focused")["output"] == source_output["name"]
        print("Two Ozone Wayland windows are on separate outputs. Two native hosts listed three pages. "
              "The source DOM received the setup key. The target tab is inactive.", flush=True)

        if args.preflight:
            return
        run("wtype", "-k", "F8")
        wait("Cue held exclusive focus", lambda: stile("get", "state")["exclusive_layer_focus"])
        wait("Cue loaded the real Chrome snapshot", lambda: (evidence / "list").exists())
        run("wtype", "-d", "15", target["title"])
        run("wtype", "-k", "Return")
        result = wait("Cue called chromectl focus", lambda: (evidence / "focus").exists()
                      and json.loads((evidence / "focus").read_text()))
        assert result["ref"] == target["tab_ref"] and result["exclusive"] is False, result
        response = result["response"]
        print(f"Cue released exclusive focus before calling chromectl. exit={result['exit']}, "
              f"tab_activated={response.get('tab_activated')}, "
              f"window_focus_requested={response.get('window_focus_requested')}", flush=True)
        assert result["exit"] == 0, response
        if response.get("window_focus_requested") is False:
            expected = json.loads((args.specimens / "focus-partial.json").read_text())
            expected["warnings"][0]["profile_id"] = target["profile_id"]
        else:
            expected = json.loads((args.specimens / "focus.json").read_text())
        assert response == expected, response
        wait("selected tab became active", lambda: tabs()[target["title"]]["active"])
        # Observe automatic delivery before any further activation, pointer or focus command.
        token = "k" + secrets.token_hex(4)
        run("wtype", "-d", "20", token)
        def got_token():
            rows = tabs()
            receiver = [name for name, row in rows.items() if row["title"].endswith(token)]
            if receiver and receiver != [target["title"]]:
                raise AssertionError(f"Keyboard token reached {receiver}, expected {target['title']}")
            return rows if receiver else None
        try:
            rows = wait("trusted DOM keys in the exact selected tab", got_token)
            assert rows["Cobalt"]["title"] == "Cobalt / p"
            assert rows[sibling["title"]]["title"] == sibling["title"]
            assert rows[target["title"]]["tab_ref"] == target["tab_ref"]
        except AssertionError as error:
            print(f"Automatic delivery failed: {error}", flush=True)
            # The fixture recorded this ID when it created the synthetic window.
            # Production Cue has no such mapping from Chrome window to Stile ID.
            try:
                before = tabs()
                print(f"Explicit ID diagnostic: Stile window {target_window} on {target_output['name']}, "
                      f"Chrome profile {target['profile_id']}, window {target['window_id']}.", flush=True)
                stile("--no-warp", "focus", "--window", target_window)
                second_token = "d" + secrets.token_hex(4)
                run("wtype", "-d", "20", second_token)

                def explicit_delivery():
                    rows = tabs()
                    row = rows.get(target["title"])
                    if row and row["title"].endswith(second_token):
                        assert row["tab_ref"] == target["tab_ref"] and row["active"]
                        for other in ("Cobalt", sibling["title"]):
                            assert rows[other]["title"] == before[other]["title"]
                        return True

                wait("explicit Stile focus delivered keys to the exact tab", explicit_delivery)
                print("Explicit ID diagnostic passed: only the requested tab received the second token.",
                      flush=True)
            except Exception as diagnostic_error:
                print(f"Explicit ID diagnostic failed: {diagnostic_error}", flush=True)
            raise
        print("Only the selected tab on the other output received the token.", flush=True)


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
    parser.add_argument("--preflight", action="store_true",
                        help="Verify the profiles, windows, native hosts and original key receiver.")
    args = parser.parse_args()
    if os.getuid() == 0:
        parser.error("Run with a disposable non-root user")
    with tempfile.TemporaryDirectory(prefix="cue-chrome-", dir=args.shared) as directory:
        test(args, Path(directory))
