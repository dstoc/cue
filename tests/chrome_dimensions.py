"""Measure the two window APIs using independent creation receipts on a disposable desktop."""
import json
import secrets
import time

from chrome_handoff import send_and_observe, wait, wait_for_ordinary_desktop


def exercise(binary, browser, run, stile, tabs, source_output, target_output, evidence, exit_file, mutations):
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

    def handoff(label, expect_target, before_enter=None, *, drop_size_read=False):
        origin, page = ("target", "Apricot") if drop_size_read else ("source", "Cobalt")
        for name in (("Cobalt", "Apricot") if drop_size_read else ("Apricot", "Cobalt")):
            ref = tabs()[name]["tab_ref"]
            assert json.loads(run(binary, "focus", ref, "--json", desktop=False))["tab_activated"]
        stile("--no-warp", "focus", "--window", pairs[origin][0])
        def ordinary_view():
            rows = chrome_windows()
            if {ref for ref, row in rows.items() if row["focused"]} == {pairs[origin][1]}:
                return rows
        wait("exactly the ordinary window claims Chrome focus", ordinary_view)
        assert send_and_observe(run, tabs, "p" + secrets.token_hex(3), tabs()) == page
        target = tabs()["Juniper"]
        assert not target["active"]
        refs = evidence / "focus-refs"
        prior_requests = refs.read_text().splitlines() if refs.exists() else []
        for marker in (exit_file, evidence / "focus", evidence / "list"):
            marker.unlink(missing_ok=True)
        start = len(mutations)
        drop = evidence / "drop-size-read"
        if drop_size_read:
            drop.touch()
        wait_for_ordinary_desktop(stile, pairs[origin][0], ordinary_view)
        run("wtype", "-k", "F8")
        wait("Cue took exclusive focus", lambda: stile("get", "state")["exclusive_layer_focus"])
        wait("Cue loaded the Chrome tabs", (evidence / "list").is_file)
        run("wtype", "-d", "20", "Chrome Tabs", "-k", "Return")
        run("wtype", "-d", "20", "Juniper")
        if drop_size_read:
            assert not drop.exists(), "the relay did not close the optional size connection"
            stile("--no-warp", "focus", "--window", pairs["source"][0])
            state = stile("get", "state")
            assert state["exclusive_layer_focus"] and state["focused_window"] == pairs["source"][0]
        if before_enter:
            before_enter()
            assert stile("get", "state")["exclusive_layer_focus"]
        run("wtype", "-k", "Return")
        wait("Cue exited", exit_file.is_file)
        assert exit_file.read_text().strip() == "0"
        assert not stile("get", "state")["exclusive_layer_focus"]
        focus = json.loads((evidence / "focus").read_text())
        assert focus["args"] == ["focus", target["tab_ref"], "--window-receipt", "--json"], focus
        assert focus["exit"] == 0 and not focus["exclusive"]
        reply = focus["response"]
        assert reply["tab_activated"] and reply["window_focus_requested"]
        assert reply["activated_window_ref"] == pairs["target"][1]
        assert refs.read_text().splitlines() == prior_requests + [json.dumps(target["tab_ref"])]
        before = tabs()
        assert before["Juniper"]["active"] and not before["Apricot"]["active"]
        recipient = send_and_observe(run, tabs, "k" + secrets.token_hex(4), before)
        print(f"{label}: Cue sent {len(mutations) - start} Stile focus request(s), "
              f"trusted key reached {recipient}.", flush=True)
        if expect_target:
            assert mutations[start:] == [({"op": "focus_window", "window": pairs["target"][0]}, False, True)]
            assert recipient == "Juniper"
        else:
            assert mutations[start:] == []
            assert recipient == "Cobalt"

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
        for name, (width, height) in sizes.items():
            window = pairs[name][0]
            stile("floating", "on", "--window", window)
            row = next(w for w in stile("get", "windows") if w["id"] == window)
            area = heads[row["workspace"]]["usable_rect"]
            rect = {"x": area["x"] + 16, "y": area["y"] + 16, "width": width, "height": height}
            stile("window", "geometry", "--window", window, "--json", json.dumps(rect))

    set_sizes(distinct)
    rows = measure("distinct")
    assert all(len({row[field] for row in rows}) == 3 for field in (4, 5))
    handoff("distinct floating windows", True)
    handoff("ordinary pair after the optional size connection closed", True, drop_size_read=True)
    set_sizes({**distinct, "decoy": distinct["target"]})
    rows = measure("equal-floating")
    assert rows[1][4:6] == rows[2][4:6]
    handoff("equal floating windows", False)
    set_sizes({**distinct, "decoy": (717, 407)})
    rows = measure("near-floating")
    for field in (4, 5):
        target, decoy = rows[1][field], rows[2][field]
        assert target != decoy and all(abs(a - b) < max(a, b) * 0.05 for a, b in zip(target, decoy))
    handoff("distinct but nearly equal floating windows", False)
    # One tiled window per equal-scale output and one independent float.
    for name in ("target", "decoy"):
        stile("floating", "off", "--window", pairs[name][0])
    rows = measure("equal-tiled")
    assert rows[1][4:6] == rows[2][4:6] and rows[1][3] == rows[2][3] == "tiled"
    handoff("equal tiled windows", False)
    set_sizes(distinct)
    before = measure("before-resize")
    set_sizes({"target": resized["target"]})
    after = measure("settled-resize")
    assert all(before[1][field] != after[1][field] for field in (4, 5))
    handoff("settled resize", True)
    def collide():
        set_sizes({"decoy": resized["target"]})
        rows = measure("collision-during-Cue")
        assert rows[1][4:6] == rows[2][4:6]
    handoff("size changed while Cue held the keyboard", False, before_enter=collide)
    stile("output", "configure", "--json", json.dumps({"name": target_output["name"], "scale": 1.5}))
    wait("different actual output scales", lambda:
         {head.get("scale") for head in outputs().values()} == {1, 1.5})
    set_sizes(resized)
    measure("mixed-scale")
    handoff("mixed 1x and 1.5x outputs", True)
