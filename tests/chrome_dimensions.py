"""Measure the two window APIs using independent creation receipts on a disposable desktop."""
import json
import subprocess
import time

from chrome_handoff import wait


def exercise(binary, browser, run, stile, source_output, target_output):
    def chrome_windows():
        data = json.loads(run(binary, "windows", "--json", desktop=False))
        assert not data["warnings"]
        return {w["window_ref"]: w for profile in data["profiles"] for w in profile["windows"]}

    # Only the fixture sees this map. Each addition to the two inventories identifies a
    # known pair independently of titles, dimensions, positions, focus flags or list order.
    pairs = {}
    existing = set()
    for label, names, output in (("source", ["Cobalt"], source_output),
                                 ("target", ["Apricot", "Juniper"], target_output),
                                 ("decoy", ["Elm"], source_output)):
        window = browser(label, names, output)
        added = wait("new Chrome window lifetime", lambda: chrome_windows().keys() - existing)
        ref, = added
        pairs[label] = (window, ref)
        existing.add(ref)

    def outputs():
        return {row["visible_workspace"]: row for row in stile("get", "outputs")}

    def size(row):
        return (row.get("width"), row.get("height"))

    def measure(label):
        previous = None
        since = 0
        def settled():
            nonlocal previous, since
            desktop = {w["id"]: w for w in stile("get", "windows")}
            browser_rows = chrome_windows()
            heads = outputs()
            assert set(desktop) == {window for window, _ in pairs.values()}
            assert browser_rows.keys() == existing
            rows = []
            for name, (window, ref) in pairs.items():
                w = desktop[window]
                assert w["visible"] and not w["parent"]
                head = heads[w["workspace"]]
                rows.append((name, head["name"], head.get("scale"), w["placement"],
                             size(browser_rows[ref]), size(w["observed_dimensions"] or {}),
                             size(w["requested_rect"] or {})))
            if rows != previous:
                previous, since = rows, time.monotonic()
            if time.monotonic() - since >= 0.4:
                return rows
        rows = wait("settled " + label, settled)
        for name, output, scale, placement, chrome, observed, requested in rows:
            print(f"{label} {name} {output} scale={scale} {placement}: Chrome={chrome}, "
                  f"Stile observed={observed}, requested={requested}", flush=True)
        return rows

    distinct = {"source": (561, 321), "target": (723, 411), "decoy": (641, 367)}
    resized = {**distinct, "target": (691, 381)}
    def set_sizes(sizes):
        heads = outputs()
        for name, (window, _) in pairs.items():
            stile("floating", "on", "--window", window)
            row = next(w for w in stile("get", "windows") if w["id"] == window)
            area = heads[row["workspace"]]["usable_rect"]
            width, height = sizes[name]
            rect = {"x": area["x"] + 16, "y": area["y"] + 16, "width": width, "height": height}
            stile("window", "geometry", "--window", window, "--json", json.dumps(rect))

    set_sizes(distinct)
    measure("distinct")
    # One tiled window per equal-scale output and one independent float.
    for name in ("target", "decoy"):
        stile("floating", "off", "--window", pairs[name][0])
    measure("equal-tiled")
    set_sizes(distinct)
    measure("before-resize")
    set_sizes(resized)
    measure("settled-resize")
    try:
        stile("output", "configure", "--json", json.dumps({"name": target_output["name"], "scale": 1.5}))
    except subprocess.CalledProcessError:
        print("Mixed-scale configuration was rejected by the test desktop.", flush=True)
        return
    wait("different actual output scales", lambda:
         {head.get("scale") for head in outputs().values()} == {1, 1.5})
    set_sizes(resized)
    measure("mixed-scale")
