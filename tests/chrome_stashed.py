"""Compare a Chrome tab activation with a direct Stashed window selection on River."""
import json
import secrets

from chrome_handoff import wait


def exercise(binary, browser, run, stile, source_output, target_output, evidence, exit_file,
             focus_actions, float_actions):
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

    def palette(scope, query):
        # The Chrome query includes a fixture URL fragment that only the intended tab has.
        # The Windows query is the visible title of the unique Stashed row after the decoy changes tabs.
        exit_file.unlink(missing_ok=True)
        (evidence / "list").unlink(missing_ok=True)
        run("wtype", "-k", "F8")
        wait("Cue acquired exclusive focus", lambda: stile("get", "state")["exclusive_layer_focus"])
        wait("Cue loaded Chrome", (evidence / "list").is_file)
        run("wtype", "-d", "20", scope, "-k", "Return")
        run("wtype", "-d", "20", query, "-k", "Return")
        wait("Cue exited", exit_file.is_file)
        assert exit_file.read_text().strip() == "0"
        assert not stile("get", "state")["exclusive_layer_focus"]

    caps = json.loads(run("stile", "get", "capabilities"))
    assert caps["result"]["targeted_float_restore"]
    instance = caps["instance"]
    target = browser("twins", ["Apricot", "Juniper"], target_output, fragment="#pick-")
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
    stile("--no-warp", "focus", "--window", source)
    key_to(cobalt, "Cobalt before Cue")
    wait("ordinary Cobalt reported by stock Chrome", lambda: chrome_window(tabs()[cobalt])["focused"])
    assert not tabs()[juniper]["active"]

    palette("Chrome Tabs", "#pick-Juniper")
    focus = json.loads((evidence / "focus").read_text())
    assert focus["args"] == ["focus", juniper, "--window-receipt", "--json"]
    assert not focus["exclusive"] and focus["exit"] == 0
    reply = focus["response"]
    assert reply["tab_activated"] and reply["activated_window_ref"] == target_ref
    assert [json.loads(s) for s in (evidence / "focus-refs").read_text().splitlines()] == [juniper]
    rows = tabs()
    assert rows[juniper]["active"] and rows[twin]["active"] and not rows[apricot]["active"]
    def matching_titles():
        visible = windows()
        return "Juniper" in visible[target]["title"] and visible[target]["title"] == visible[decoy]["title"]
    assert wait("identical native titles on the two Chrome windows", matching_titles)
    print(f"Chrome activated the selected Juniper once after overlay release. "
          f"window_focus_requested={reply['window_focus_requested']}, window receipt matches the selected tab. "
          "Both same-profile windows have the same native title.", flush=True)

    exact = ({"op": "restore_float", "window": target, "instance": instance}, False)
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
