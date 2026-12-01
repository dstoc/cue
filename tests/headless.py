"""Exercise the built Cue on two isolated River outputs. All windows and data are synthetic."""
import json
import os
from io import BytesIO
from pathlib import Path
import re
import shutil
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


def color_mask(image, color):
    channels = ImageChops.difference(image, Image.new("RGB", image.size, color)).split()
    distance = ImageChops.lighter(ImageChops.lighter(channels[0], channels[1]), channels[2])
    return distance.point([255] + [0] * 255)


def color_bounds(image, color):
    return color_mask(image, color).getbbox()


def different(left, right):
    return ImageChops.difference(left, right).getbbox() is not None


def test(cue, runtime):
    env = os.environ.copy()
    for name in ("WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY", "STILE_SOCKET"):
        env.pop(name, None)
    env.update(XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(runtime), LANG="C.UTF-8",
               WLR_BACKENDS="headless", WLR_RENDERER="pixman", WLR_HEADLESS_OUTPUTS="2")
    for name in ("XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME", "XDG_DATA_DIRS", "XDG_CONFIG_DIRS"):
        directory = runtime / name.lower()
        directory.mkdir()
        env[name] = str(directory)
    commands = runtime / "bin"
    commands.mkdir()
    (commands / "chromectl").symlink_to(Path(__file__).with_name("fake_chromectl.py").resolve())
    richclip = commands / "richclip"
    fake_richclip = Path(__file__).with_name("fake_richclip.py").resolve()
    richclip.symlink_to(fake_richclip)
    for name in ("stile", "python3"):
        (commands / name).symlink_to(shutil.which(name))
    clip_replies = runtime / "richclip-replies"
    clip_replies.write_text("empty ok")
    clip_calls = runtime / "richclip-calls"
    clip_calls.touch()
    env["PATH"] = str(commands) + os.pathsep + env["PATH"]
    replies = runtime / "chrome-replies"
    replies.write_text("tabs focus")
    calls = runtime / "chrome-calls"
    calls.touch()
    children = []
    display = None

    def start(*args, **kwargs):
        child = subprocess.Popen(args, env=kwargs.pop("env", env), start_new_session=True, **kwargs)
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

    def receiver(workspace):
        stile("workspace", str(workspace))
        known = {w["id"] for w in stile("get", "windows")}
        log = runtime / f"receiver-{workspace}"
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

    def open_palette():
        run("wtype", "-k", "F8")
        eventually("exclusive layer focus", lambda: stile("get", "state")["exclusive_layer_focus"])

    def selected_frame(output, previous=None):
        image = frame(output)
        if color_bounds(image, "#455740") and (previous is None or different(previous, image)):
            # Wait for typing, incoming rows, and compositor repaint to settle.
            if not different(image, frame(output)):
                return image

    def exercise(focused, adjacent, before_key, after_key):
        output, _, original, source_log = focused
        other, _, neighbor, peer_log = adjacent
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
        open_palette()

        run("wtype", "x")

        def no_match():
            image = frame(output)
            return color_bounds(image, "#242620") and not color_bounds(image, "#455740")
        eventually("first key filtered the synthetic desktop", no_match)
        elapsed = (time.monotonic() - start_time) * 1000
        print(f"{output}, F8 injection to observed filtering: {elapsed:.0f} ms "
              "(upper bound including wtype, polling and frame reads)", flush=True)
        assert not different(peer_frame, frame(other))
        assert not key_reached(source_log, "x") and not key_reached(peer_log, "x")

        def restored(description, expected):
            eventually(description, lambda: not different(expected, frame(output)))

        run("wtype", "-k", "BackSpace", "Windows")
        outer = eventually("Windows shortcut selected by its global query", lambda: selected_frame(output))
        run("wtype", "-k", "Return")
        initial = eventually("entered the Windows scope", lambda: selected_frame(output, outer))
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
        run("wtype", "Workspace")
        filtered = eventually("found real windows by workspace metadata",
                              lambda: selected_frame(output, initial))
        run("wtype", "-k", "Down")
        target = eventually("selected another matching window", lambda: selected_frame(output, filtered))
        assert color_bounds(target, "#455740")[1] > color_bounds(filtered, "#455740")[1]
        # Stile windows only have a primary action. Ctrl+Enter must leave Cue open.
        run("wtype", "-M", "ctrl", "-k", "Return", "-m", "ctrl")
        restored("Ctrl+Enter left a window without secondary actions selected", target)
        assert stile("get", "state")["exclusive_layer_focus"]
        run("wtype", "-k", "Escape")
        restored("Escape restored the global query and Windows shortcut", outer)

        run("wtype", "-k", "Return")
        restored("reopened the Windows scope", initial)
        # Erasing two characters with one physical press proves that repeat reaches Cue.
        run("wtype", "zz")
        eventually("filtered out all windows", no_match)
        run("wtype", "-P", "BackSpace", "-s", "1000", "-p", "BackSpace")
        restored("held Backspace erased both characters and stayed in Windows", initial)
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
            last.save(path / f"river-{output}-scrolled.png")

        run("wtype", "-P", "BackSpace", "-s", "1000", "-p", "BackSpace")
        restored("held Backspace preserved the parent query and Windows shortcut", outer)
        run("wtype", "-k", "Escape")
        eventually("exclusive focus released", lambda:
                   not stile("get", "state")["exclusive_layer_focus"])
        run("wtype", after_key)
        eventually("original receiver got the post-Escape key", lambda: key_reached(source_log, after_key))
        assert has_pointer(peer_log) and not key_reached(peer_log, after_key)
        print(f"{output}: Escape restored the global query and then keyboard input. "
              f"The pointer stayed on {other}.", flush=True)

    def switch(source, dest, scope, marker):
        output, _, _, source_log = source
        other, workspace, window, dest_log = dest

        # Windows match their app ID globally. Workspaces match their output name.
        query = "wev" if scope == "Windows" else other
        run("wtype", query)
        global_results = eventually("global " + scope, lambda: selected_frame(output))
        run("wtype", *(["-k", "BackSpace"] * len(query)), scope)
        shortcut = eventually(scope + " shortcut", lambda: selected_frame(output, global_results))
        run("wtype", "-k", "Return", query)
        scoped_results = eventually(scope + " results", lambda: selected_frame(output, shortcut))
        _, first_y, _, _ = color_bounds(global_results, "#455740")
        rows = (0, first_y, global_results.width, global_results.height)
        assert not different(global_results.crop(rows), scoped_results.crop(rows)), (
            f"{scope} returned different rows for the same global and scoped query")

        run("wtype", *(["-k", "BackSpace"] * len(query)), f"Workspace {workspace}")
        eventually("destination workspace selected", lambda: selected_frame(output, scoped_results))
        run("wtype", "-k", "Return")
        eventually("exclusive focus released before key delivery", lambda:
                   not stile("get", "state")["exclusive_layer_focus"])
        def at_destination():
            focus = stile("get", "focused")
            return (focus["output"] == other and focus["workspace"] == workspace
                    and (focus.get("window") or {}).get("id") == window)
        eventually("Stile focused the destination window and workspace", at_destination)

        # Each marker is new for this switch. Only its destination may receive it.
        assert not key_reached(dest_log, marker) and not key_reached(source_log, marker)
        run("wtype", marker)
        eventually("destination receiver got " + marker, lambda: key_reached(dest_log, marker))
        assert all(not key_reached(log, marker) for log in runtime.glob("receiver-*")
                   if log != dest_log)
        print(f"{scope}: {other} received {marker} after Cue released focus on {output}.", flush=True)

    def chrome(output):
        fixture = Path(__file__).parent / "fixtures" / "chromectl-v1" / "tabs-partial.json"
        tab = json.loads(fixture.read_bytes())["tabs"][0]
        warning_ink = "#e5c693"

        def snapshot(reply, focus, query):
            replies.write_text(f"{reply} {focus}")
            offset = calls.stat().st_size
            proc = start(cue, stderr=subprocess.PIPE)
            eventually("Cue acquired keyboard for Chrome search", lambda:
                       stile("get", "state")["exclusive_layer_focus"])
            run("wtype", query)
            image = eventually(f"selected {query}", lambda: selected_frame(output))
            return proc, offset, image

        for reply, focus, code, diagnostic in (
            ("tabs", "focus", 0, b""),
            ("tabs-partial", "focus-partial", 0,
             b"cue: Chrome activated the tab. The window focus request failed."),
            ("tabs-partial", "stale_target", 1, b"cue: The selected item is no longer available."),
        ):
            scoped = focus == "stale_target"
            proc, offset, image = snapshot(reply, focus, "Chrome Tabs" if scoped else tab["title"])
            if scoped:
                run("wtype", "-k", "Return", tab["title"])
                image = eventually("filtered the Chrome Tabs scope", lambda: selected_frame(output, image))
            assert bool(color_bounds(image, warning_ink)) == (reply == "tabs-partial")
            run("wtype", "-k", "Return")
            _, stderr = proc.communicate(timeout=5)
            assert (proc.returncode, stderr.strip()) == (code, diagnostic)
            assert not stile("get", "state")["exclusive_layer_focus"]
            invocations = [json.loads(line) for line in calls.read_bytes()[offset:].splitlines()]
            assert invocations == [
                {"args": ["tabs", "--json"]},
                {"args": ["focus", tab["tab_ref"]], "exclusive": False},
            ], invocations

        proc, offset, image = snapshot("not_connected", "focus", "Windows")
        eventually("Chrome list failure is visible with usable Stile results", lambda:
                   color_bounds(frame(output), warning_ink))
        run("wtype", "-k", "Return")
        eventually("Stile remains usable after a fatal Chrome list reply",
                   lambda: selected_frame(output, image))
        run("wtype", "-k", "Escape", "-k", "Escape")
        assert proc.wait(timeout=5) == 0
        assert [json.loads(line) for line in calls.read_bytes()[offset:].splitlines()] == [
            {"args": ["tabs", "--json"]}]
        print("Synthetic chromectl: full and partial snapshots, focus after release, stale reference,"
              " and a disconnected provider passed.", flush=True)

    def chrome_overflow(source, destination):
        def warning():
            mask = color_mask(frame(source[0]), "#e5c693")
            return mask if mask.getbbox() else None

        # Compare rendered glyphs on this output, independent of its fonts. A successful
        # focus receipt is a deliberately malformed tabs reply; timeout has its own notice.
        other_warnings = []
        for reply in ("focus", "timeout"):
            replies.write_text(f"{reply} focus")
            open_palette()
            other_warnings.append(eventually("comparison warning for " + reply, warning))
            run("wtype", "-k", "Escape")
            eventually("comparison palette closed", lambda: not stile("get", "state")["exclusive_layer_focus"])

        replies.write_text("oversized-tabs focus")
        offset = calls.stat().st_size
        open_palette()
        writer = runtime / "chrome-limit-writer"
        pid, crossing = eventually("five-profile list crossing the 32 MiB limit",
                                   lambda: writer.exists() and writer.read_text()).split()
        eventually("oversized Chrome writer killed and reaped", lambda: not Path(f"/proc/{pid}").exists())
        elapsed = time.monotonic() - float(crossing)
        assert elapsed < 1.5, f"overproducing Chrome child survived the limit ({elapsed:.3f}s)"
        size_warning = eventually("visible Chrome size-limit notice", warning)
        assert all(different(size_warning, other) for other in other_warnings), (
            "Chrome size-limit notice rendered as a malformed response or timeout")
        switch(source, destination, "Windows", "v")
        assert [json.loads(line) for line in calls.read_bytes()[offset:].splitlines()] == [
            {"args": ["tabs", "--json"]}], "unexpected status, retry, or other Chrome command"
        print(f"Oversized Chrome list: one call; writer reaped {elapsed:.3f}s after crossing 32 MiB; "
              "Stile delivered the next key.", flush=True)

    def clipboard(output, receiver_log):
        entries = json.loads((Path(__file__).parent / "fixtures" / "richclip-list.json").read_bytes())
        label = entries[0]["label"]
        assert label == entries[1]["label"] and entries[0]["id"] != entries[1]["id"]
        list_args = ["list", "--json", "--limit", "50"]
        gate = runtime / "richclip-continue"
        pid = runtime / "richclip-pid"
        # Only allow the known Stile CLI, Python, and our two fakes in Cue's PATH.
        # Removing the fake cannot fall through to a real clipboard executable.
        isolated = {**env, "PATH": str(commands)}
        rect = next(o["usable_rect"] for o in stile("get", "outputs") if o["name"] == output)
        x = rect["x"] + (rect["width"] - 840) // 2
        y = rect["y"] + (rect["height"] - 464) // 2

        def ink(region, color):
            # Inspect only the fixed warning band or the row's left selection inset.
            # Neither region contains clipboard labels. Keep all pixels in memory.
            dx, dy, width, height = region
            geometry = f"{x + dx},{y + dy} {width}x{height}"
            with Image.open(BytesIO(run("grim", "-s", "1", "-g", geometry, "-t", "ppm", "-"))) as image:
                return color_bounds(image.convert("RGB"), color)

        def launch(mode):
            clip_replies.write_text(mode)
            gate.unlink(missing_ok=True)
            pid.unlink(missing_ok=True)
            offset = clip_calls.stat().st_size
            proc = start(cue, env=isolated, stderr=subprocess.PIPE)
            eventually("exclusive keyboard focus", lambda: stile("get", "state")["exclusive_layer_focus"])
            return proc, offset

        def seen(offset):
            calls = [json.loads(line) for line in clip_calls.read_bytes()[offset:].splitlines()]
            # The second duplicate is the only image in the restore fixture.
            return [args for args in calls if args != ["thumbnail", entries[1]["id"]]]

        def done(proc):
            _, stderr = proc.communicate(timeout=5)
            assert proc.returncode == 0 and not stderr, (proc.returncode, stderr)
            assert not stile("get", "state")["exclusive_layer_focus"]

        def first_selected():
            return ink((12, 91, 5, 3), "#455740")

        def warning():
            return ink((19, 44, 240, 13), "#e5c693")

        def search(query):
            # Observe a transition from no matches to a selected result. Otherwise
            # a prior frame could look ready while an independent source is pending.
            run("wtype", "~")
            eventually("no selected row for ~", lambda: not first_selected())
            run("wtype", "-k", "BackSpace", query)
            eventually("selected " + query, first_selected)

        replies.write_text("oversized-tabs focus")
        writer = runtime / "chrome-limit-writer"
        writer.unlink(missing_ok=True)
        chrome_offset = calls.stat().st_size
        proc, offset = launch("ok hold")
        producer_pid, _ = eventually("this Cue's oversized Chrome writer",
                                     lambda: writer.exists() and writer.read_text()).split()
        eventually("oversized Chrome writer reaped", lambda: not Path(f"/proc/{producer_pid}").exists())
        eventually("Chrome size warning with usable clipboard", warning)
        eventually("one bounded history list", lambda: seen(offset) == [list_args])
        search(label)
        run("wtype", "-k", "Return")
        restore = ["restore", entries[0]["id"]]
        eventually("restore is in flight", lambda: seen(offset) == [list_args, restore] and pid.exists())
        run("wtype", "-k", "Return")
        assert proc.poll() is None and stile("get", "state")["exclusive_layer_focus"]
        receiver_offset = receiver_log.stat().st_size
        gate.touch()
        done(proc)
        assert seen(offset) == [list_args, restore]
        run("wtype", "i")
        eventually("receiver accepts ordinary typing after restore", lambda:
                   b"utf8: 'i'" in receiver_log.read_bytes()[receiver_offset:])
        key_events = receiver_log.read_bytes()[receiver_offset:]
        pressed = set(re.findall(rb"\(pressed\)\n\s+sym: (\S+)", key_events))
        assert pressed == {b"i"}, f"unexpected post-restore keysyms: {pressed}"
        assert [json.loads(line) for line in calls.read_bytes()[chrome_offset:].splitlines()] == [
            {"args": ["tabs", "--json"]}]
        print("After Chrome's oversized live tab list, Richclip restored the exact entry and the "
              "original receiver got the next key.", flush=True)
        replies.write_text("tabs focus")

        for failure in ("stale", "missing"):
            proc, offset = launch("ok stale")
            search("Clipboard History")
            run("wtype", "-k", "Return", label, "-k", "Down")
            eventually("second scoped item with same label", lambda: ink((12, 139, 5, 3), "#455740"))
            if failure == "missing":
                richclip.unlink()
            run("wtype", "-k", "Return")
            eventually(f"safe in-palette {failure} restore error", warning)
            assert proc.poll() is None and stile("get", "state")["exclusive_layer_focus"]
            failed = [] if failure == "missing" else [["restore", entries[1]["id"]]]
            assert seen(offset) == [list_args, *failed]
            if failure == "missing":
                richclip.symlink_to(fake_richclip)
            clip_replies.write_text("ok ok")
            # Editing and retrying must retain the second item's UUID.
            run("wtype", "-k", "BackSpace", "-k", "Return")
            done(proc)
            assert seen(offset) == [list_args, *failed, ["restore", entries[1]["id"]]]

        # Back out of a scoped restore while the child is still blocked. A later
        # reply to that request must not dismiss Cue or run another action.
        proc, offset = launch("ok hold")
        search("Clipboard History")
        run("wtype", "-k", "Return", label, "-k", "Return")
        eventually("scoped restore is pending", lambda: pid.exists())
        child_pid = int(pid.read_text())
        run("wtype", "-k", "Escape")

        def reaped():
            try:
                os.kill(child_pid, 0)
            except ProcessLookupError:
                return True
            return False
        eventually("Escape reaped the restore child", reaped)
        assert proc.poll() is None
        gate.touch()
        chrome_offset = calls.stat().st_size
        run("wtype", *(["-k", "BackSpace"] * len("Clipboard History")), "Reference", "-k", "Return")
        done(proc)
        assert seen(offset) == [list_args, restore]
        assert json.loads(calls.read_bytes()[chrome_offset:])["args"][0] == "focus"

        proc, offset = launch("hold ok")
        eventually("history list is held", lambda: pid.exists())
        search("Reference")
        os.kill(int(pid.read_text()), 0)
        chrome_offset = calls.stat().st_size
        run("wtype", "-k", "Return")
        done(proc)
        assert seen(offset) == [list_args]
        assert json.loads(calls.read_bytes()[chrome_offset:])["args"][0] == "focus"

        richclip.unlink()
        proc, offset = launch("ok ok")
        eventually("safe missing-provider warning", warning)
        search("Windows")
        run("wtype", "-k", "Return")
        search("Workspace 2")
        run("wtype", "-k", "Return")
        done(proc)
        assert seen(offset) == []
        print("Synthetic Richclip: global and scoped restore, duplicate Enter, retained query after "
              "stale or missing restore, and independent provider progress passed.", flush=True)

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
        original, source_log = receiver(source["visible_workspace"])
        neighbor, peer_log = receiver(peer["visible_workspace"])
        # Extra clients keep workspaces allocated on the first head. Their numbers
        # distinguish window subtitles and put more rows in Cue than fit.
        stile("--no-warp", "focus", "--window", original)
        for workspace in (30, 33, 34, 35, 36, 37, 38, 39):
            receiver(workspace)
        hidden, hidden_log = receiver(40)
        stile("--no-warp", "focus", "--window", original)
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
        first = (output, source["visible_workspace"], original, source_log)
        second = (other, peer["visible_workspace"], neighbor, peer_log)
        exercise(first, second, "q", "z")
        exercise(second, first, "b", "j")
        hidden_dest = (output, 40, hidden, hidden_log)
        assert any(w["id"] == hidden and not w["visible"] for w in stile("get", "windows"))
        open_palette()
        switch(second, hidden_dest, "Windows", "k")
        open_palette()
        switch(hidden_dest, second, "Workspaces", "m")
        chrome(other)
        chrome_overflow(second, hidden_dest)
        stile("--no-warp", "focus", "--window", neighbor)
        clipboard(other, peer_log)
        richclip.symlink_to(fake_richclip)
        from thumbnail_river import check_thumbnails
        check_thumbnails(other, env, lambda **kwargs: start(cue, **kwargs), run, stile, frame)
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
