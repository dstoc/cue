"""Check Cue's synced scope against two signed-out, offline Chrome profiles."""
import json
import subprocess

from chrome_handoff import wait


def check_consent(f, ui, alpha_window, beta_window, open_scope, records, run, finished):
    alpha, a_win = alpha_window
    beta, b_win = beta_window

    def topology():
        return {r["tab_ref"]: (r["profile_id"], r["window_id"], r["tab_id"], r["url"], r["active"])
                for r in f.tabs()}

    def scope(*, all_denied=False, denied_profile=None):
        before = topology()
        start, listing = open_scope("Synced Tabs", "synced-tabs")
        if all_denied:
            assert listing["exit"] == 1 and listing["error"] == "permission_denied"
        else:
            assert listing["exit"] == 0 and listing["count"] == 0
            warnings = [[denied_profile, "permission_denied"]] if denied_profile else []
            assert listing["warnings"] == warnings
        run("wtype", "-k", "Return", "-k", "Escape", "-k", "Escape")
        finished()
        assert records()[start:] == [listing], "Cue ran another session command"
        assert topology() == before, "The empty or denied scope changed a live Chrome tab"

    def click(label):
        ui.click(label, lambda name: name == label)

    def close_settings(profile, window):
        f.desktop.focus_window(window)
        f.desktop.key("ctrl+w")
        wait("settings closed", lambda: all(r["profile_id"] != profile or
             r["title"] != "chromectl permissions" for r in f.tabs()))

    def grant(profile, window, keep, open_tab):
        f.settings(profile, window, keep, open_tab=open_tab)
        f.wait_settings("Synced tab access is off for this profile.")
        click("Enable synced tabs")

        def granted():
            result = subprocess.run([f.cli, "--profile", profile, "synced-tabs", "--json"],
                                    env=f.env, capture_output=True, timeout=5)
            data = json.loads(result.stdout)
            assert not result.stderr and data["schema_version"] == 1
            if result.returncode == 0:
                assert data["tabs"] == [] and data["warnings"] == []
                return True
            assert result.returncode == 1 and data["error"]["code"] == "permission_denied"
            f.desktop.allow_prompt()
            return False

        wait("explicit synced-tab grant for disposable profile", granted)
        f.wait_settings("Synced tab access is on for this profile.")
        close_settings(profile, window)

    # The running Recently Closed fixture granted only Alpha's independent recent permission.
    f.recent(alpha)
    f.error("permission_denied", "--profile", beta, "recent", "--json")
    scope(all_denied=True)
    grant(alpha, a_win, "A-Keep", open_tab=False)
    scope(denied_profile=beta)
    grant(beta, b_win, "B-Keep", open_tab=True)
    scope()

    f.settings(alpha, a_win, "A-Keep", open_tab=True)
    click("Disable synced tabs")
    f.wait_settings("Synced tab access is off for this profile.")
    close_settings(alpha, a_win)
    scope(denied_profile=alpha)
    f.recent(alpha)
    f.error("permission_denied", "--profile", beta, "recent", "--json")
    print("Cue listed signed-out synced tabs only on scope entry. Two denied profiles, "
          "partial consent, two enabled empty profiles and independent revocation passed. "
          "No local tab opened or changed.", flush=True)
