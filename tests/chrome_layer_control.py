"""Click a synthetic on-demand layer on OUTPUT. Record its focus and its first q press."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import gi
gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
gi.require_version("GtkLayerShell", "0.1")
from gi.repository import Gdk, GLib, Gtk, GtkLayerShell
from pywayland.client import Display


def control(output, ready, receipt, generated):
    rows = json.loads(subprocess.check_output(["stile", "get", "outputs"], timeout=3))["result"]
    rects = {row["name"]: row["usable_rect"] for row in rows if row["visible_workspace"]}
    target = rects[output]
    x, y = (target["x"] + target["width"] // 2, target["y"] + target["height"] // 2)
    left = min(r["x"] for r in rects.values())
    top = min(r["y"] for r in rects.values())
    right = max(r["x"] + r["width"] for r in rects.values())
    bottom = max(r["y"] + r["height"] for r in rects.values())

    subprocess.run(["pywayland-scanner", "-o", generated / "protocols", "-i",
                    "/usr/share/wayland/wayland.xml",
                    "/usr/share/wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml"],
                   check=True, timeout=10)
    sys.path.insert(0, str(generated))
    from protocols.wlr_virtual_pointer_unstable_v1 import ZwlrVirtualPointerManagerV1
    with Display() as display:
        registry = display.get_registry()
        globals_by_name = {}
        registry.dispatcher["global"] = lambda _, name, iface, version: globals_by_name.update({iface: name})
        display.roundtrip()
        manager = registry.bind(globals_by_name[ZwlrVirtualPointerManagerV1.name], ZwlrVirtualPointerManagerV1, 1)
        pointer = manager.create_virtual_pointer(None)

        window = Gtk.Window()
        GtkLayerShell.init_for_window(window)
        GtkLayerShell.set_namespace(window, "cue-test-on-demand")
        GtkLayerShell.set_monitor(window, Gdk.Display.get_default().get_monitor_at_point(x, y))
        GtkLayerShell.set_layer(window, GtkLayerShell.Layer.OVERLAY)
        GtkLayerShell.set_keyboard_mode(window, GtkLayerShell.KeyboardMode.ON_DEMAND)
        window.set_default_size(240, 120)
        window.add(Gtk.Label(label="Synthetic layer receiver"))
        window.add_events(Gdk.EventMask.ENTER_NOTIFY_MASK)

        def move(*_):
            pointer.motion_absolute(0, x - left, y - top, right - left, bottom - top)
            pointer.frame()
            display.flush()

        def click(*_):
            # Click only once the pointer has entered this layer.
            window.disconnect_by_func(click)
            pointer.button(0, 0x110, 1)
            pointer.button(1, 0x110, 0)
            pointer.frame()
            display.flush()

        def key_press(_, event):
            if event.keyval == Gdk.KEY_q:
                receipt.write_text("q\n")

        def keep_running():
            if receipt.with_suffix(".stop").exists():
                Gtk.main_quit()
                return False
            return True

        GLib.timeout_add(50, keep_running)
        window.connect("map-event", move)
        window.connect("enter-notify-event", click)
        window.connect("focus-in-event", lambda *_: ready.touch())
        window.connect("key-press-event", key_press)
        window.show_all()
        Gtk.main()


if __name__ == "__main__":
    output, ready, receipt = sys.argv[1:]
    with tempfile.TemporaryDirectory(dir=os.environ["XDG_RUNTIME_DIR"]) as generated:
        control(output, Path(ready), Path(receipt), Path(generated))
