"""Measure the two window APIs using independent creation receipts on a disposable desktop."""
import json
from pathlib import Path
import secrets
import shlex
import shutil
import time

from chrome_handoff import send_and_observe, wait, wait_for_ordinary_desktop


def start_editor(start, run, stile, directory, output):
    client = directory / "key-receiver"
    source = directory / "key-receiver.c"
    shutil.copyfile(Path(__file__).with_name("fixtures") / "stash_windows.c", source)
    flags = shlex.split(run("pkg-config", "--cflags", "--libs", "gtk+-3.0").decode())
    run("cc", "-o", client, source, *flags)
    stile("workspace", str(output["visible_workspace"]))
    before = {row["id"] for row in stile("get", "windows")}
    keys = directory / "editor-keys"
    start("sh", "-c", 'exec "$1" "Slate editor" > "$2"', "receiver", client, keys,
          additional={"GDK_BACKEND": "wayland"})
    def mapped():
        rows = [row for row in stile("get", "windows") if row["id"] not in before]
        if len(rows) == 1 and rows[0]["visible"] and rows[0]["workspace"] == output["visible_workspace"]:
            assert rows[0]["title"] == "Slate editor" and rows[0]["app_id"], rows[0]
            assert rows[0]["app_id"] not in {"chrome", "chromium", "google-chrome", "google-chrome-unstable"}
            print(f"GTK key receiver mapped as {rows[0]['app_id']}.", flush=True)
            return rows[0]["id"]
    return wait("mapped GTK input client", mapped), keys


def exercise(binary, browser, run, stile, tabs, source_output, target_output, evidence,
             exit_file, mutations, *, editor_start=None, disabled=False, stash_case=None):
    def chrome_windows():
        data = json.loads(run(binary, "windows", "--json", desktop=False))
        assert not data["warnings"]
        return {w["window_ref"]: w for profile in data["profiles"] for w in profile["windows"]}

    # Only the fixture sees this map. Each addition to the two inventories identifies a
    # known pair independently of titles, dimensions, positions, focus flags or list order.
    pairs = {}
    existing = set()
    plans = [("target", ["Apricot", "Juniper"], target_output), ("decoy", ["Elm"], source_output)]
    single = stash_case and stash_case.startswith("stash-single")
    if single:
        names = ["Juniper"] if stash_case == "stash-single-one-tab" else ["Apricot", "Juniper"]
        plans = [("target", names, target_output)]
    if editor_start is None:
        plans.insert(0, ("source", ["Cobalt"], source_output))
    for label, names, output in plans:
        window = browser(label, names, output)
        added = wait("new Chrome window lifetime", lambda: chrome_windows().keys() - existing)
        ref, = added
        pairs[label] = (window, ref)
        existing.add(ref)

    editor = None
    if editor_start:
        editor, keys = start_editor(editor_start, run, stile, evidence, source_output)

    def outputs():
        return {row["visible_workspace"]: row for row in stile("get", "outputs")}

    def size(row):
        return (row.get("width"), row.get("height"))

    def select(origin_id, ordinary_view, *, during=None, drop_size_read=False, already_active=False):
        target = tabs()["Juniper"]
        assert target["active"] == already_active
        refs = evidence / "focus-refs"
        prior_requests = refs.read_text().splitlines() if refs.exists() else []
        for marker in (exit_file, evidence / "focus", evidence / "list"):
            marker.unlink(missing_ok=True)
        drop = evidence / "drop-size-read"
        if drop_size_read:
            drop.touch()
        wait_for_ordinary_desktop(stile, origin_id, ordinary_view)
        run("wtype", "-k", "F8")
        wait("Cue loaded the Chrome tabs", (evidence / "list").is_file)
        wait("Cue took exclusive focus", lambda: stile("get", "state")["exclusive_layer_focus"])
        run("wtype", "-d", "20", "Chrome Tabs", "-k", "Return")
        run("wtype", "-d", "20", "Juniper")
        if drop_size_read:
            assert not drop.exists(), "the relay did not close the optional size connection"
            stile("--no-warp", "focus", "--window", pairs["source"][0])
            state = stile("get", "state")
            assert state["exclusive_layer_focus"] and state["focused_window"] == pairs["source"][0]
        if during:
            during()
            assert stile("get", "state")["exclusive_layer_focus"]
        run("wtype", "-k", "Return")
        wait("Cue exited", exit_file.is_file)
        assert exit_file.read_text().strip() == "0"
        assert not stile("get", "state")["exclusive_layer_focus"]
        focus = json.loads((evidence / "focus").read_text())
        assert focus["exit"] == 0 and not focus["exclusive"]
        reply = focus["response"]
        assert reply["tab_activated"] and reply["window_focus_requested"]
        assert refs.read_text().splitlines() == prior_requests + [json.dumps(target["tab_ref"])]
        before = tabs()
        assert before["Juniper"]["active"]
        if "Apricot" in before:
            assert not before["Apricot"]["active"]
        enriched = focus["args"] == ["focus", target["tab_ref"], "--window-receipt", "--json"]
        if enriched:
            assert reply["activated_window_ref"] == pairs["target"][1]
        else:
            assert focus["args"] == ["focus", target["tab_ref"]]
        return before, enriched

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
        start = len(mutations)
        before, enriched = select(pairs[origin][0], ordinary_view, during=before_enter, drop_size_read=drop_size_read)
        assert enriched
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
            assert set(desktop) == {window for window, _ in pairs.values()} | ({editor} if editor is not None else set())
            assert browser_rows.keys() == existing
            rows = []
            for name, (window, ref) in pairs.items():
                w = desktop[window]
                assert not w["parent"]
                if w["placement"] == "stashed":
                    assert stash_case and not w["visible"] and w["workspace"] is None
                else:
                    assert w["visible"]
                head = heads.get(w["workspace"], {})
                rows.append((name, head.get("name"), head.get("scale"), w["placement"],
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

    if editor is not None:
        def editor_token(before):
            token = "k" + secrets.token_hex(4)
            prior = keys.read_text().splitlines()
            run("wtype", "-d", "20", token)
            expected = prior + [f"Slate editor {key}" for key in token]
            wait("complete token in the GTK editor", lambda: keys.read_text().splitlines() == expected)
            assert {name: r["title"] for name, r in tabs().items()} == {name: r["title"] for name, r in before.items()}
            print(f"GTK received {token} and all Chrome page titles stayed unchanged.", flush=True)

        def no_chrome_focus():
            rows = chrome_windows()
            if rows.keys() == existing and not any(w["focused"] for w in rows.values()):
                return rows

        def dimensions_equal(label, equal):
            target, decoy = measure(label)
            for field in (4, 5):  # Actual Chrome and observed Stile dimensions
                assert (target[field] == decoy[field]) == equal

        def collide():
            set_sizes({"decoy": distinct["target"]})
            dimensions_equal("GTK collision during Cue", True)

        if single:
            target_id = pairs["target"][0]
            set_sizes({"target": distinct["target"]})
            measure("single Chrome float before stashing")
            def activate_page(name):
                ref = tabs()[name]["tab_ref"]
                assert json.loads(run(binary, "focus", ref, "--json", desktop=False))["tab_activated"]
            def target():
                return next(w for w in stile("get", "windows") if w["id"] == target_id)
            already_active = stash_case in ("stash-single-active", "stash-single-one-tab")
            activate_page("Juniper" if already_active else "Apricot")
            stile("workspace", str(target_output["visible_workspace"]))
            stile("floats", "stash")
            wait("target stashed", lambda: target()["placement"] == "stashed")
            if stash_case == "stash-single-decoy":
                # A similar local but unconnected browser must make the inventory incomplete.
                browser("unconnected", ["Juniper"], source_output, connected=False)
            stile("--no-warp", "focus", "--window", editor)
            wait("GTK focus and one unfocused Chrome window", no_chrome_focus)
            editor_token(tabs())
            before, enriched = select(
                editor, no_chrome_focus, already_active=already_active,
                during=(lambda: activate_page("Juniper")) if stash_case == "stash-single-changed" else None,
            )
            if stash_case not in ("stash-single-decoy", "stash-single-off"):
                caps = json.loads(run("stile", "get", "capabilities"))
                assert enriched
                assert mutations == [({"op": "restore_float", "window": target_id,
                                       "instance": caps["instance"]}, False, True)]
                assert target()["placement"] == "floating" and target()["visible"]
                assert send_and_observe(run, tabs, "k" + secrets.token_hex(4), before) == "Juniper"
            else:
                assert not mutations and target()["placement"] == "stashed"
                if disabled:
                    assert not enriched and not (evidence / "observations").exists()
                editor_token(before)
            print(f"{stash_case}: exact tab activation, targeted restores={len(mutations)}.", flush=True)
            return

        target_id, decoy_id = (pairs[name][0] for name in ("target", "decoy"))
        if stash_case:
            equal = stash_case == "stash-equal"
            set_sizes({"target": distinct["target"], "decoy": distinct["target" if equal else "decoy"]})
            dimensions_equal(stash_case + " before stashing", equal)
            ref = tabs()["Apricot"]["tab_ref"]
            assert json.loads(run(binary, "focus", ref, "--json", desktop=False))["tab_activated"]
            for output in (target_output, source_output):
                stile("workspace", str(output["visible_workspace"]))
                stile("floats", "stash")
            stile("--no-warp", "focus", "--window", editor)
            wait("two stashed Chrome windows and no Chrome focus", no_chrome_focus)
            dimensions_equal(stash_case, equal)

            def close_decoy():
                stile("close", "--window", decoy_id)
                wait("closed stashed decoy", lambda: decoy_id not in {w["id"] for w in stile("get", "windows")})

            def stashed():
                return {w["id"] for w in stile("get", "windows") if w["placement"] == "stashed"}

            editor_token(tabs())
            prior = keys.read_bytes()
            before, enriched = select(editor, no_chrome_focus,
                                      during=close_decoy if stash_case == "stash-changed" else None)
            assert keys.read_bytes() == prior
            if stash_case == "stash-distinct":
                caps = json.loads(run("stile", "get", "capabilities"))
                assert caps["result"]["targeted_float_restore"]
                assert enriched
                assert mutations == [({"op": "restore_float", "window": target_id,
                                       "instance": caps["instance"]}, False, True)]
                assert stashed() == {decoy_id}
                row = next(w for w in stile("get", "windows") if w["id"] == target_id)
                assert row["placement"] == "floating" and row["visible"]
                assert row["workspace"] == source_output["visible_workspace"]
                assert send_and_observe(run, tabs, "k" + secrets.token_hex(4), before) == "Juniper"
                assert keys.read_bytes() == prior
                # The existing Windows result must still restore the unrelated float directly.
                for marker in (exit_file, evidence / "list"):
                    marker.unlink(missing_ok=True)
                run("wtype", "-k", "F8")
                wait("Cue took exclusive focus for the Windows scope",
                     lambda: stile("get", "state")["exclusive_layer_focus"])
                wait("Cue provider results", (evidence / "list").is_file)
                run("wtype", "-d", "30", "Windows", "-k", "Return")
                run("wtype", "-d", "30", "Elm", "-k", "Return")
                wait("Cue exited after the direct Stashed selection", exit_file.is_file)
                assert exit_file.read_text().strip() == "0" and not stashed()
                assert send_and_observe(run, tabs, "k" + secrets.token_hex(4), tabs()) == "Elm"
                print("The Windows scope restored the remaining stashed float and Elm alone received the keys.", flush=True)
            else:
                assert not mutations
                assert stashed() == ({target_id} if stash_case == "stash-changed" else {target_id, decoy_id})
                if stash_case in ("stash-old", "stash-off"):
                    assert not enriched
                if disabled:
                    assert not (evidence / "observations").exists()
                editor_token(before)
            print(f"{stash_case}: exact tab activation after overlay release. "
                  f"Automatic restore={stash_case == 'stash-distinct'}.", flush=True)
            return

        cases = [("pairing disabled", False)] if disabled else [
            ("distinct windows", True), ("equal windows", False), ("resize during Cue", False)]
        for label, expect_target in cases:
            equal = label == "equal windows"
            set_sizes({"target": distinct["target"], "decoy": distinct["target" if equal else "decoy"]})
            dimensions_equal("GTK " + label, equal)
            ref = tabs()["Apricot"]["tab_ref"]
            assert json.loads(run(binary, "focus", ref, "--json", desktop=False))["tab_activated"]
            stile("--no-warp", "focus", "--window", pairs["target"][0])
            wait("ordinary Apricot window really has Chrome focus",
                 lambda: {ref for ref, w in chrome_windows().items() if w["focused"]} == {pairs["target"][1]})
            stile("--no-warp", "focus", "--window", editor)
            wait("neither Chrome window claims focus after switching to GTK", no_chrome_focus)
            editor_token(tabs())
            prior_keys = keys.read_bytes()
            start = len(mutations)
            before, enriched = select(editor, no_chrome_focus, during=collide if label == "resize during Cue" else None)
            assert keys.read_bytes() == prior_keys, "Palette input leaked to the GTK client"
            assert mutations[start:] == ([({"op": "focus_window", "window": pairs["target"][0]}, False, True)]
                                         if expect_target else [])
            if disabled:
                assert not enriched and not (evidence / "observations").exists()
            elif not equal:
                assert enriched, f"{label} is missing the exact Chrome window receipt"
            if expect_target:
                assert send_and_observe(run, tabs, "k" + secrets.token_hex(4), before) == "Juniper"
                assert keys.read_bytes() == prior_keys
            else:
                editor_token(before)
            print(f"GTK {label}: no ordinary Chrome focus, one activation, window receipt={enriched}, "
                  f"{len(mutations) - start} Stile focus request(s).", flush=True)
        return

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
