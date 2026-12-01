"""Exercise the built Cue on two isolated River outputs. All windows and data are synthetic."""
import json
import os
from io import BytesIO
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile
import time

from PIL import Image, ImageChops
from pywayland.client import Display


def eventually(description, probe):
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        value = probe()
        if value:
            return value
        time.sleep(0.02)
    raise AssertionError(f"timed out waiting for {description}")


def color_bounds(image, color):
    channels = ImageChops.difference(image, Image.new("RGB", image.size, color)).split()
    distance = ImageChops.lighter(ImageChops.lighter(channels[0], channels[1]), channels[2])
    return distance.point([255] + [0] * 255).getbbox()


def different(left, right):
    return ImageChops.difference(left, right).getbbox() is not None


def test(cue, runtime):
    env = os.environ.copy()
    for name in ("WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY", "STILE_SOCKET"):
        env.pop(name, None)
    env.update(XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(runtime), LANG="C.UTF-8",
               WLR_BACKENDS="headless", WLR_RENDERER="pixman", WLR_HEADLESS_OUTPUTS="2")
    children = []
    display = None

    def start(*args, **kwargs):
        child = subprocess.Popen(args, env=env, start_new_session=True, **kwargs)
        children.append(child)
        return child

    def run(*args):
        return subprocess.check_output(args, env=env, timeout=5)

    def stile(*args):
        return json.loads(run("stile", *args))["result"]

    def frame(output):
        with Image.open(BytesIO(run("grim", "-t", "ppm", "-o", output, "-"))) as image:
            return image.convert("RGB")

    def outputs_ready():
        try:
            rows = stile("get", "outputs")
        except subprocess.CalledProcessError:
            return None
        if len(rows) == 2 and all(o.get("visible_workspace") for o in rows):
            return rows

    def receiver(row, index):
        workspace = row["visible_workspace"]
        stile("workspace", str(workspace))
        known = {w["id"] for w in stile("get", "windows")}
        log = runtime / f"receiver-{index}"
        with log.open("wb") as output:
            start("stdbuf", "-oL", "wev", "-f", "wl_pointer:enter", "-f", "wl_pointer:leave",
                  "-f", "wl_keyboard:key", stdout=output)
        window = eventually("new receiver window", lambda: next(
            (w["id"] for w in stile("get", "windows")
             if w["id"] not in known and w["workspace"] == workspace), None))
        return window, log

    def key_reached(log, char):
        return f"utf8: '{char}'" in log.read_text()

    def has_pointer(log):
        changes = re.findall(r"wl_pointer\] (enter|leave):", log.read_text())
        return changes and changes[-1] == "enter"

    def exercise(focused, adjacent, before_key, after_key):
        output, original, source_log = focused
        other, neighbor, peer_log = adjacent
        stile("--warp", "focus", "--window", neighbor)
        stile("cursor", "warp", "focused")
        pointer.motion(1, 1, 0)
        pointer.frame()
        display.roundtrip()
        eventually("pointer entered the peer receiver", lambda: has_pointer(peer_log))
        stile("--no-warp", "focus", "--window", original)
        run("wtype", before_key)
        eventually("original receiver got the preflight key", lambda: key_reached(source_log, before_key))
        assert has_pointer(peer_log) and stile("get", "focused")["output"] == output
        peer_frame = frame(other)

        start_time = time.monotonic()
        run("wtype", "-k", "F8")
        eventually("exclusive layer focus", lambda: stile("get", "state")["exclusive_layer_focus"])

        run("wtype", "x")

        def no_match():
            image = frame(output)
            return color_bounds(image, "#242620") and not color_bounds(image, "#455740")
        eventually("first key filtered every sample row", no_match)
        elapsed = (time.monotonic() - start_time) * 1000
        print(f"{output}, F8 injection to observed filtering: {elapsed:.0f} ms "
              "(upper bound including wtype, polling and frame reads)", flush=True)
        assert not different(peer_frame, frame(other))
        assert not key_reached(source_log, "x") and not key_reached(peer_log, "x")

        def selected_frame(previous=None):
            image = frame(output)
            if color_bounds(image, "#455740") and (previous is None or different(previous, image)):
                # Wait for typing, incoming rows, and compositor repaint to settle.
                if not different(image, frame(output)):
                    return image

        def restored(description, expected):
            eventually(description, lambda: not different(expected, frame(output)))

        run("wtype", "-k", "BackSpace", "Sample results")
        outer = eventually("scope shortcut selected by its global query", selected_frame)
        run("wtype", "-k", "Return")
        initial = eventually("entered the sample scope", lambda: selected_frame(outer))
        first_row = color_bounds(initial, "#455740")
        left, top, right, bottom = color_bounds(initial, "#242620")
        assert abs(left - (initial.width - right)) <= 4, "overlay is not horizontally centered"
        assert abs(top - (initial.height - bottom)) <= 4, "overlay is not vertically centered"

        run("wtype", "e")

        def plain_e():
            image = frame(output)
            return image if color_bounds(image, "#455740") and different(initial, image) else None
        plain = eventually("plain e appeared in search", plain_e)
        run("wtype", "-k", "BackSpace")
        eventually("removed plain e", lambda: not different(initial, frame(output)))
        run("wtype", "é")
        eventually("literal accented input", no_match)
        literal = frame(output)
        header = (left, top, right, first_row[1])
        assert different(plain.crop(header), literal.crop(header)), "missing accent in the query"
        run("wtype", "-k", "BackSpace")
        eventually("deleted one accented character", lambda:
                   not different(initial, frame(output)))
        run("wtype", "-k", "dead_acute", "-k", "e")
        eventually("dead key and e rendered as é", lambda:
                   not different(literal, frame(output)))
        run("wtype", "-k", "BackSpace")
        eventually("deleted composed character", lambda:
                   not different(initial, frame(output)))
        run("wtype", "2")
        filtered = eventually("typed a query inside the sample scope", lambda: selected_frame(initial))
        run("wtype", "-k", "Down")
        target = eventually("selected another matching sample", lambda: selected_frame(filtered))
        assert color_bounds(target, "#455740")[1] > color_bounds(filtered, "#455740")[1]
        run("wtype", "-M", "ctrl", "-k", "Return", "-m", "ctrl")
        actions = eventually("opened actions for the selected sample", lambda: selected_frame(target))
        run("wtype", "Search")
        action_query = eventually("searched the action menu", lambda: selected_frame(actions))
        run("wtype", "-k", "Return")
        restored("action opened a fresh sample scope", initial)
        run("wtype", "-k", "Escape")
        restored("Escape restored the action search", action_query)
        run("wtype", "-k", "Escape")
        restored("Escape restored the scoped query and its nondefault selection", target)
        run("wtype", "-k", "Escape")
        restored("Escape restored the global query and selected shortcut", outer)

        run("wtype", "-k", "Return")
        restored("reopened the sample scope", initial)
        run("wtype", "-k", "Down")

        def next_row():
            image = frame(output)
            bounds = color_bounds(image, "#455740")
            return image if bounds and bounds[1] > first_row[1] else None
        second = eventually("selected second row", next_row)
        second_top = color_bounds(second, "#455740")[1]
        run("wtype", *(["-k", "Down"] * 22))

        def scrolled():
            image = frame(output)
            # Selection has moved away from row one in both frames. A change in the
            # first row's contents shows the viewport moved with the keyboard.
            bounds = color_bounds(image, "#455740")
            if bounds and bounds[1] > second_top:
                if different(second.crop(first_row), image.crop(first_row)):
                    return image
        last = eventually("scrolled list contents", scrolled)
        if directory := os.environ.get("CUE_SCREENSHOT_DIR"):
            path = Path(directory)
            path.mkdir(parents=True, exist_ok=True)
            initial.save(path / f"river-{output}.png")
            action_query.save(path / f"river-{output}-actions.png")
            last.save(path / f"river-{output}-scrolled.png")

        run("wtype", "-k", "Escape")
        restored("left the scrolled sample scope", outer)
        run("wtype", "-k", "Escape")
        eventually("exclusive focus released", lambda:
                   not stile("get", "state")["exclusive_layer_focus"])
        run("wtype", after_key)
        eventually("original receiver got the post-Escape key", lambda: key_reached(source_log, after_key))
        assert has_pointer(peer_log) and not key_reached(peer_log, after_key)
        print(f"{output}: nested Escape restored the action search, selected sample, and global "
              f"shortcut. Top-level Escape returned keys to the receiver with the pointer on {other}.",
              flush=True)

    try:
        start("river", "-no-xwayland", "-c",
              'echo "$WAYLAND_DISPLAY" > "$XDG_RUNTIME_DIR/display"')
        display_file = runtime / "display"
        env["WAYLAND_DISPLAY"] = eventually("River display", lambda:
                                            display_file.exists() and display_file.read_text().strip())
        config = runtime / "config.toml"
        config.write_text('version = 1\n[mouse]\nfocus_follows_mouse = false\n'
                          '[bindings.press]\nF8 = { command = { op = "spawn", argv = ['
                          + json.dumps(cue) + '] }, warp = false }\n')
        start("stile", "run", "--session", "nested", "--config", config)
        source, peer = eventually("two adopted outputs", outputs_ready)
        output, other = source["name"], peer["name"]
        stile("output", "configure", "--json", json.dumps({"name": output, "scale": 1.25}))
        eventually("source output at scale 1.25", lambda:
                   any(o["name"] == output and o.get("scale") == 1.25
                       for o in stile("get", "outputs")))

        # Keep a keyboard attached between individual wtype commands.
        start("wtype", "-", stdin=subprocess.PIPE)
        original, source_log = receiver(source, 0)
        neighbor, peer_log = receiver(peer, 1)
        # A headless seat has no pointer until a virtual device attaches. Keep the
        # connection open throughout the test so real wl_pointer events reach wev.
        run("pywayland-scanner", "-o", runtime / "protocols", "-i",
            "/usr/share/wayland/wayland.xml",
            "/usr/share/wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml")
        sys.path.insert(0, str(runtime))
        from protocols.wlr_virtual_pointer_unstable_v1 import ZwlrVirtualPointerManagerV1
        display = Display(str(runtime / env["WAYLAND_DISPLAY"]))
        display.connect()
        registry = display.get_registry()
        globals_by_name = {}
        registry.dispatcher["global"] = lambda _, name, interface, version: (
            globals_by_name.update({interface: name}))
        display.roundtrip()
        manager = registry.bind(globals_by_name[ZwlrVirtualPointerManagerV1.name],
                                ZwlrVirtualPointerManagerV1, 1)
        pointer = manager.create_virtual_pointer(None)
        display.roundtrip()
        for focused, adjacent, before_key, after_key in (
            ((output, original, source_log), (other, neighbor, peer_log), "q", "z"),
            ((other, neighbor, peer_log), (output, original, source_log), "b", "j"),
        ):
            exercise(focused, adjacent, before_key, after_key)
    finally:
        if display is not None:
            display.disconnect()
        for child in reversed(children):
            if child.poll() is None:
                os.killpg(child.pid, signal.SIGTERM)
            try:
                child.wait(timeout=2)
            except subprocess.TimeoutExpired:
                os.killpg(child.pid, signal.SIGKILL)
                child.wait()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="cue-river-") as temp:
        test(str(Path(sys.argv[1]).resolve()), Path(temp))
