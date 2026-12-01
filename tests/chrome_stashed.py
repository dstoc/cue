"""Compare a Chrome tab activation with a direct Stashed window selection on River."""
from contextlib import contextmanager
import json
import os
import re
import secrets
import threading

from chrome_handoff import wait


@contextmanager
def activation_counter():
    """Count public Wayland requests without saving the disposable browser's protocol stream."""
    read_fd, write_fd = os.pipe()
    begin, end = b"cue-start-activation\n", b"cue-end-activation\n"
    done = threading.Event()
    def drain():
        totals = globals_seen = advertised = binds = actions = 0
        measuring = continued = False
        with os.fdopen(read_fd, "rb") as stream:
            while chunk := stream.readline(8192):
                first, continued = not continued, not chunk.endswith(b"\n")
                if chunk == begin:
                    actions = 0
                    measuring = True
                elif chunk == end:
                    if not globals_seen or totals > 16 * 1024 * 1024:
                        print("Wayland activation observation inconclusive (missing or oversized trace).", flush=True)
                    else:
                        print(f"Twins browser Wayland trace: registry global events={globals_seen}, "
                              f"xdg_activation_v1 advertisements={advertised}, binds={binds}, "
                              f"outbound activate requests during the selected tab action={actions}.", flush=True)
                    done.set()
                    measuring = False
                elif first and totals <= 16 * 1024 * 1024:
                    if re.search(rb'wl_registry[#@]\d+\.global\(', chunk):
                        globals_seen += 1
                        advertised += b'"xdg_activation_v1"' in chunk
                    binds += bool(re.search(rb'->\s*wl_registry[#@]\d+\.bind\(\d+,\s*"xdg_activation_v1"', chunk))
                    if measuring:
                        actions += bool(re.search(rb'->\s*xdg_activation_v1[#@]\d+\.activate\(', chunk))
                totals += len(chunk)
    reader = threading.Thread(target=drain, daemon=True)
    reader.start()
    with os.fdopen(write_fd, "wb", buffering=0) as sink:
        # Markers share the child's pipe, so the reader observes them in kernel write order.
        def mark(start):
            if start:
                done.clear()
            sink.write(b"\n" + (begin if start else end))
            if not start and not done.wait(2):
                print("Wayland activation observation inconclusive (reader did not finish).", flush=True)
        yield sink, mark
    reader.join(timeout=1)


def exercise(binary, browser, run, stile, source_output, target_output, evidence, exit_file,
             focus_actions, float_actions, protocol):
    def chrome(*args):
        return json.loads(run(binary, *args, desktop=False))

    def tabs():
        reply = chrome("tabs", "--json")
        assert not reply["warnings"]
        return {row["tab_ref"]: row for row in reply["tabs"]}

    def windows():
        return {row["id"]: row for row in stile("get", "windows")}

    def stashed():
        return {i for i, row in windows().items() if row["placement"] == "stashed"}

    def chrome_window(row):
        reply = chrome("windows", "--json")
        assert not reply["warnings"]
        return next(w for p in reply["profiles"] if p["profile_id"] == row["profile_id"]
                    for w in p["windows"] if w["window_id"] == row["window_id"])

    def focus_tab(ref):
        assert chrome("focus", ref, "--json")["tab_activated"]
        wait("fixture tab activated", lambda: tabs()[ref]["active"])

    def key_to(ref, label):
        before = tabs()
        token = "k" + secrets.token_hex(4)
        prior = before[ref]["title"]
        prefix = prior if " / " in prior else prior + " / "
        run("wtype", "-d", "20", token)
        def delivered():
            rows = tabs()
            assert rows.keys() == before.keys()
            assert all(row["title"] == before[r]["title"] for r, row in rows.items() if r != ref)
            return rows[ref]["title"] == prefix + token
        wait(f"trusted key in {label} only", delivered)
        assert delivered()
        print(f"Trusted DOM token {token} reached {label} only.", flush=True)

    def palette(scope, query, *, observe=False):
        # The Chrome query includes a fixture URL fragment that only the intended tab has.
        # The Windows query is the visible title of the unique Stashed row after the decoy changes tabs.
        exit_file.unlink(missing_ok=True)
        (evidence / "list").unlink(missing_ok=True)
        run("wtype", "-k", "F8")
        wait("Cue acquired exclusive focus", lambda: stile("get", "state")["exclusive_layer_focus"])
        wait("Cue loaded Chrome", (evidence / "list").is_file)
        run("wtype", "-d", "20", scope, "-k", "Return")
        run("wtype", "-d", "20", query)
        if observe:
            mark(True)
        run("wtype", "-k", "Return")
        wait("Cue exited", exit_file.is_file)
        if observe:
            mark(False)
        assert exit_file.read_text().strip() == "0"
        assert not stile("get", "state")["exclusive_layer_focus"]

    caps = json.loads(run("stile", "get", "capabilities"))
    assert caps["result"]["targeted_float_restore"]
    instance = caps["instance"]
    sink, mark = protocol
    target = browser("twins", ["Apricot", "Juniper"], target_output, fragment="#pick-", protocol_sink=sink)
    first = tabs()
    juniper, = [r for r, row in first.items() if row["title"] == "Juniper"]
    apricot, = [r for r, row in first.items() if row["title"] == "Apricot"]
    decoy = browser("twins", ["Juniper", "Elm"], target_output, new_window=True)
    def new_tabs():
        added = tabs().keys() - first.keys()
        return added if len(added) == 2 else None
    decoy_rows = wait("two more tabs in the same running Chrome profile", new_tabs)
    rows = tabs()
    twin, = [r for r in decoy_rows if rows[r]["title"] == "Juniper"]
    elm, = [r for r in decoy_rows if rows[r]["title"] == "Elm"]
    assert rows[twin]["profile_id"] == rows[juniper]["profile_id"]
    assert rows[twin]["window_id"] != rows[juniper]["window_id"]
    target_ref = chrome_window(rows[juniper])["window_ref"]
    assert target_ref != chrome_window(rows[twin])["window_ref"]
    source = browser("source", ["Cobalt"], source_output)
    cobalt, = [r for r, row in tabs().items() if row["title"] == "Cobalt"]

    stile("workspace", str(target_output["visible_workspace"]))
    focus_tab(apricot)
    focus_tab(twin)
    for window in (target, decoy):
        stile("floating", "on", "--window", window)
    stile("floats", "stash")
    wait("two Chrome floats stashed", lambda: stashed() == {target, decoy})
    exact = ({"op": "restore_float", "window": target, "instance": instance}, False)
    for attempt, active in enumerate((False, True), start=1):
        if active:
            # A separate user invocation, after the first handoff's key receipt.
            focus_tab(cobalt)
        stile("--no-warp", "focus", "--window", source)
        key_to(cobalt, "Cobalt before Cue")
        if not active:
            wait("ordinary Cobalt reported by stock Chrome", lambda: chrome_window(tabs()[cobalt])["focused"])
        assert tabs()[juniper]["active"] is active
        label = "already active" if active else "inactive"
        print(f"Explicit Cue invocation {attempt}: selected Juniper starts {label}.", flush=True)
        (evidence / "focus").unlink(missing_ok=True)
        palette("Chrome Tabs", "#pick-Juniper", observe=True)
        focus = json.loads((evidence / "focus").read_text())
        enriched = focus["args"] == ["focus", juniper, "--window-receipt", "--json"]
        assert enriched or (active and focus["args"] == ["focus", juniper])
        assert not focus["exclusive"] and focus["exit"] == 0
        reply = focus["response"]
        assert reply["tab_activated"]
        if enriched:
            assert reply["activated_window_ref"] == target_ref
        assert [json.loads(s) for s in (evidence / "focus-refs").read_text().splitlines()] == [juniper] * attempt
        rows = tabs()
        assert rows[juniper]["active"] and rows[twin]["active"] and not rows[apricot]["active"]
        assert chrome_window(rows[juniper])["window_ref"] == target_ref
        def matching_titles():
            visible = windows()
            return "Juniper" in visible[target]["title"] and visible[target]["title"] == visible[decoy]["title"]
        assert wait("identical native titles on the two Chrome windows", matching_titles)
        print(f"Chrome activated the selected Juniper once after overlay release. "
              f"window_focus_requested={reply['window_focus_requested']}, exact window receipt={enriched}. "
              "Both same-profile windows have the same native title.", flush=True)

        assert not focus_actions and decoy in stashed()
        if target in stashed():
            assert not float_actions
            key_to(cobalt, "Cobalt after tab activation")
            print("The tab action left both Chrome floats stashed.", flush=True)
        else:
            # A future positive binding must restore exactly the selected float and deliver its keys.
            assert float_actions == [exact]
            key_to(juniper, "Juniper after tab activation")
            stile("floats", "stash")
            assert stashed() == {target, decoy}
            break

    # The next selection is through the Windows provider. Give the decoy a distinct existing
    # tab title so a user can identify the intended row without knowing its ID or list order.
    focus_tab(elm)
    wait("decoy's native title is distinct", lambda: "Elm" in windows()[decoy]["title"])
    assert stashed() == {target, decoy}
    stile("--no-warp", "focus", "--window", source)
    key_to(cobalt, "Cobalt before the Stashed window selection")
    prior_actions = len(float_actions)
    palette("Windows", "Juniper")
    assert float_actions[prior_actions:] == [exact] and not focus_actions
    state = windows()
    assert stashed() == {decoy} and state[target]["workspace"] == source_output["visible_workspace"]
    assert state[target]["placement"] == "floating" and state[target]["focused"]
    key_to(juniper, "Juniper after targeted restore")
    print("The Stashed row restored the exact float on the active workspace after release. "
          "The other Chrome float stayed stashed.", flush=True)
