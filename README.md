# Cue

Cue is a keyboard-first command palette for Wayland. It opens on the keyboard-focused output and loads open Stile windows, Stile workspaces, Chrome tabs, and recent clipboard labels independently. Search all available results or select **Windows**, **Workspaces**, **Chrome Tabs**, or **Clipboard History** to narrow the search.

Run `cargo run --locked` in a River session managed by Stile. The compositor owns the shortcut that starts Cue. Enter releases the keyboard before switching to a window, workspace, or browser tab. Escape restores the previous query and selection inside a scope and closes Cue at the top level. The pointer and wheel also select and scroll results.

Cue checks that the selected Stile workspace still exists before switching. If the workspace disappears between that check and the switch, Stile v0.1.1 can recreate it.

Chrome support uses `chromectl tabs --json` once per invocation. Cue filters that snapshot while you type. It shows the tab title, URL and profile. Partial profile failures leave reachable tabs searchable. On Enter, Cue releases the keyboard and passes the selected tab's opaque reference to `chromectl focus`. Chrome activates that tab and attempts to focus its containing window. The CLI reports tab activation and acknowledgement of the window request separately. [Supported v1 CLI contract](https://github.com/dstoc/chromectl/blob/f0a2ccb49dd582c005fc1c74330cf865b1dd96df/docs/cli-v1.md)

Search for **Recently Closed** and press Enter to list local tabs and windows from Chrome profiles where you have enabled access in the chromectl extension. Search within the list, select an entry and press Enter to restore it. A closed window appears as one entry with its tab count. Opening the scope makes one list request. If the combined response exceeds 32 MiB, Cue shows “Recently Closed data is too large to load.” If a restore times out, check Chrome before trying again. [Recently closed and restore contract](https://github.com/dstoc/chromectl/blob/f0a2ccb49dd582c005fc1c74330cf865b1dd96df/docs/cli-v1.md#list-and-restore-recently-closed-entries)

Cue accepts up to 32 MiB for the combined list of open tabs across all profiles. If the list exceeds that limit, Cue omits the tab results and shows “Chrome returned too much tab data to load.” You can still search other providers.

**Known issue on River 0.5.2 with Stile v0.1.1.** When you select a Chrome tab on another output, the tab can become active while the previous window still receives your typing. Check which window has keyboard focus before typing.

The clipboard provider reads up to 50 labels with `richclip list --json --limit 50`. Enter restores the selected item with `richclip restore ID`. Cue closes after a successful restore. Paste normally in the destination application. If restore fails, Cue keeps the query and selection and shows an error. Escape stops Cue from waiting. Richclip can still apply a restore it already accepted. Cue never retries the restore automatically. Clipboard labels stay in memory for the invocation.

- [Proposal and implementation milestones](docs/proposal.md)
- [Product principles](manifesto.md)
- [Contributor guide](AGENTS.md)
- [chromectl](https://github.com/dstoc/chromectl), the separate Chrome CLI and extension

## Development

Install Rustup, pkg-config, and the development files for Cairo and xkbcommon. The repository pins the Rust toolchain. Run `scripts/all-checks.sh` for formatting, Clippy, renderer and input checks. These checks run without a desktop session. Set `CUE_SCREENSHOT_DIR=target/screenshots` to save the synthetic renderer cases as PNGs.

Set `CUE_TEST_RIVER=1` to run the two-output River fixture as well. The [CI workflow](.github/workflows/ci.yml) lists its packages and pins the Stile binary.

The [Chrome handoff workflow](.github/workflows/chrome-handoff.yml) runs a separate test with two disposable browser profiles on two River outputs. It verifies that Cue releases the keyboard before requesting the exact tab and window, checks the other tabs, and reports which page receives a test key sequence. To require delivery to the selected page, add `--strict-key-delivery` to the workflow's `python3 tests/chrome_handoff.py` command. That diagnostic fails when the previous window keeps keyboard focus.
