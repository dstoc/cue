"""Run Cue against a real Stile on two headless River outputs and synthetic GTK windows."""
import argparse
from contextlib import ExitStack
from io import BytesIO
import json
import os
from pathlib import Path
import shlex
import signal
import subprocess
import sys
import tempfile

from PIL import Image
from headless import color_bounds, different, eventually


def exercise(cue, manager, supported, root):
    client = root / "stash-windows"
    flags = subprocess.check_output(["pkg-config", "--cflags", "--libs", "gtk+-3.0"], text=True)
    source = Path(__file__).with_name("fixtures") / "stash_windows.c"
    subprocess.run(["cc", "-o", client, source, *shlex.split(flags)], check=True, timeout=20)
    env = dict(PATH=os.environ["PATH"], HOME=str(root), XDG_RUNTIME_DIR=str(root),
               XDG_CONFIG_HOME=str(root), XDG_CACHE_HOME=str(root), XDG_DATA_HOME=str(root),
               LANG="C.UTF-8", GDK_BACKEND="wayland", WLR_BACKENDS="headless",
               WLR_RENDERER="pixman", WLR_HEADLESS_OUTPUTS="2")

    # Only Cue sees the tracer. Forward its unmodified argv to this same real manager.
    commands = root / "bin"
    commands.mkdir()
    proxy = commands / "stile"
    calls = root / "cue-stile.jsonl"
    calls.touch()
    proxy.write_text(f"""#!{sys.executable}
import json, os, subprocess, sys
manager = {str(manager)!r}
args = sys.argv[1:]
event = {{"args": args}}
if args[:1] != ["get"]:
    state = subprocess.check_output([manager, "get", "state"], timeout=1)
    event["exclusive"] = json.loads(state)["result"]["exclusive_layer_focus"]
with open({str(calls)!r}, "a") as out:
    print(json.dumps(event), file=out)
os.execv(manager, [manager, *args])
""")
    proxy.chmod(0o700)

    def run(*args):
        return subprocess.check_output(args, env=env, timeout=5)

    def stile(*args):
        return json.loads(run(manager, *args))["result"]

    def windows():
        return {w["title"]: w for w in stile("get", "windows")}

    def frame(output):
        with Image.open(BytesIO(run("grim", "-t", "ppm", "-o", output, "-"))) as image:
            return image.convert("RGB")

    def trace():
        return [json.loads(line) for line in calls.read_text().splitlines()]

    def end(proc):
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=2)

    with ExitStack() as stack:
        def start(*args, child_env=None, **kwargs):
            proc = subprocess.Popen(args, env=child_env or env, **kwargs)
            stack.callback(end, proc)
            return proc

        marker = root / "display"
        start("river", "-no-xwayland", "-c", 'echo "$WAYLAND_DISPLAY" > "$XDG_RUNTIME_DIR/display"')
        env["WAYLAND_DISPLAY"] = eventually("River display", lambda: marker.exists() and marker.read_text().strip())
        config = root / "stile.toml"
        config.write_text("version = 1\n[mouse]\nfocus_follows_mouse = false\n")
        start(manager, "run", "--session", "nested", "--config", config)
        def ready():
            result = subprocess.run([manager, "get", "outputs"], env=env, timeout=2, capture_output=True)
            if result.returncode == 0:
                outputs = json.loads(result.stdout)["result"]
                if len(outputs) == 2 and all(o["visible_workspace"] for o in outputs):
                    return outputs
        src, dest = eventually("two active outputs", ready)
        old_ws, new_ws = src["visible_workspace"], dest["visible_workspace"]
        assert old_ws != new_ws
        caps = json.loads(run(manager, "get", "capabilities"))
        assert bool(caps["result"].get("targeted_float_restore")) == supported
        start("wtype", "-", stdin=subprocess.PIPE)
        log = root / "keys"
        keys = stack.enter_context(log.open("ab", buffering=0))

        def surface(*names):
            proc = start(client, *names, stdout=keys)
            # xdg_toplevel ignores an unmapped parent. Its title can arrive before its first buffer.
            eventually("mapped GTK window " + names[0],
                       lambda: windows().get(names[0], {}).get("observed_dimensions"))
            if len(names) == 2:
                proc.send_signal(signal.SIGUSR1)
                eventually("mapped GTK dialog " + names[1],
                           lambda: windows().get(names[1], {}).get("observed_dimensions"))
            return proc

        stile("workspace", str(old_ws))
        surface("Anchor")
        surface("Unrelated")
        family_process = surface("Family", "Prompt")
        shown = windows()
        ids = {name: w["id"] for name, w in shown.items()}
        assert all(w["workspace"] == old_ws for w in shown.values())
        eventually("Stile adopted the GTK transient relationship",
                   lambda: windows()["Prompt"]["parent"] == ids["Family"])
        for name in ("Family", "Prompt", "Unrelated"):
            stile("floating", "on", "--window", ids[name])
        stile("floats", "stash")
        family = {"Family", "Prompt", "Unrelated"}
        def stashed():
            return {n for n, w in windows().items() if w["placement"] == "stashed"}
        assert stashed() == family
        stile("workspace", str(new_ws))
        surface("Origin")
        ids["Origin"] = windows()["Origin"]["id"]
        stile("--no-warp", "focus", "--window", ids["Origin"])
        run("wtype", "q")
        eventually("preflight key in original receiver", lambda: "Origin q" in log.read_text().splitlines())

        def open_palette():
            proc = start(cue, child_env={**env, "PATH": str(commands)})
            eventually("Cue acquired exclusive focus", lambda: stile("get", "state")["exclusive_layer_focus"])
            return proc

        def match(query, found):
            # The empty-state label appears only when the scope's providers have settled.
            def empty(image):
                panel = color_bounds(image, "#242620")
                if not panel or color_bounds(image, "#455740"):
                    return False
                x, y = panel[:2]
                return color_bounds(image.crop((x + 22, y + 91, x + 100, y + 109)), "#acafa2")
            run("wtype", "~")
            def no_rows():
                image = frame(dest["name"])
                return image if empty(image) else None
            before = eventually("settled unmatched sentinel", no_rows)
            run("wtype", "-k", "BackSpace", query)
            def changed():
                image = frame(dest["name"])
                return different(before, image) and (color_bounds(image, "#455740") if found else empty(image))
            eventually("selection for " + query, changed)

        def mutations():
            return [event for event in trace() if event["args"][0] != "get"]

        def delivered(focused, receiver, token):
            eventually("Stile focused " + focused, lambda:
                       (stile("get", "focused")["window"] or {}).get("id") == ids[focused])
            assert not stile("get", "state")["exclusive_layer_focus"]
            offset = log.stat().st_size
            run("wtype", token)
            expected = [f"{receiver} {key}" for key in token]
            eventually("post-action keys only in " + receiver,
                       lambda: log.read_bytes()[offset:].decode().splitlines() == expected)
            print(f"Stile focused {focused}; GTK {receiver} alone received {token}.", flush=True)

        proc = open_palette()
        match("Prompt", supported)
        eventually("Cue checked manager capabilities", lambda:
                   any(e["args"] == ["get", "capabilities"] for e in trace()))
        if not supported:
            # Enter on the omitted item keeps Cue open. The old manager can still focus an ordinary window.
            run("wtype", "-k", "Return")
            assert proc.poll() is None and stile("get", "state")["exclusive_layer_focus"]
            run("wtype", *(["-k", "BackSpace"] * len("Prompt")))
            match("Anchor", True)
            run("wtype", "-k", "Return")
            assert proc.wait(timeout=5) == 0
            assert mutations() == [{"args": ["focus", "--window", ids["Anchor"]], "exclusive": False}]
            assert stashed() == family
            delivered("Anchor", "Anchor", "z7p")
        else:
            run("wtype", "-k", "Escape")
            assert proc.wait(timeout=5) == 0 and not mutations()
            expected = []
            for target, token in (("Prompt", "z7p"), ("Family", "h6")):
                if expected:
                    stile("floats", "stash")
                    assert stashed() == family
                    stile("--no-warp", "focus", "--window", ids["Origin"])
                proc = open_palette()
                if target == "Prompt":
                    match("Windows", True)
                    run("wtype", "-k", "Return")
                match(target, True)
                run("wtype", "-k", "Return")
                assert proc.wait(timeout=5) == 0
                expected.append({"args": ["floats", "restore", "--window", ids[target],
                                          "--instance", caps["instance"]], "exclusive": False})
                assert mutations() == expected
                assert stashed() == {"Unrelated"}
                restored = windows()
                for name in ("Family", "Prompt"):
                    assert restored[name]["id"] == ids[name]
                    assert restored[name]["workspace"] == new_ws and restored[name]["placement"] == "floating"
                delivered(target, "Prompt", token)
            stile("floats", "stash")
            assert stashed() == family
            stile("--no-warp", "focus", "--window", ids["Origin"])
            proc = open_palette()
            match("Prompt", True)
            end(family_process)
            eventually("selected stashed window closed", lambda: stashed() == {"Unrelated"})
            run("wtype", "-k", "Return")
            assert proc.wait(timeout=5) == 1
            assert mutations() == expected and stashed() == {"Unrelated"}
            delivered("Origin", "Origin", "s4")
            print("Closing the selected stashed window left the decoy hidden and issued no restore.", flush=True)
        print(f"targeted_float_restore={supported}, two outputs, "
              f"stashed={sorted(stashed())}, Cue actions={mutations()}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cue", type=Path)
    parser.add_argument("stile", type=Path)
    parser.add_argument("--expect", choices=["supported", "unsupported"], required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="cue-stash-") as root:
        exercise(args.cue.resolve(), args.stile.resolve(), args.expect == "supported", Path(root))
