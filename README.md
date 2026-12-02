# Cue

Cue is a keyboard-first command palette for Wayland. It opens on the keyboard-focused output and loads open Stile windows, Stile workspaces, Chrome tabs, and recent clipboard labels independently. Search all available results or select **Windows**, **Workspaces**, **Chrome Tabs**, or **Clipboard History** to narrow the search.

Run `cargo run --locked` in a River session managed by Stile. The compositor owns the shortcut that starts Cue. Enter releases the keyboard before switching to a window, workspace, or browser tab. Escape restores the previous query and selection inside a scope and closes Cue at the top level. The pointer and wheel also select and scroll results.

With a Stile build that supports targeted float restore, select a window labeled **Stashed** to bring it to the active workspace along with its stashed parents and dialogs. Unrelated windows stay stashed. With Stile v0.1.1, Cue lists ordinary windows and omits stashed ones.

Chrome support uses `chromectl tabs --json` once per invocation. Cue filters that snapshot while you type. It shows the tab title, URL and profile. Partial profile failures leave reachable tabs searchable. On Enter, Cue releases the keyboard and passes the selected tab's opaque reference to `chromectl focus`. Chrome activates that tab and attempts to focus its containing window. The CLI reports tab activation and acknowledgement of the window request separately. [Supported v1 CLI contract](https://github.com/dstoc/chromectl/blob/f0a2ccb49dd582c005fc1c74330cf865b1dd96df/docs/cli-v1.md)

Search for **Recently Closed** and press Enter to list local tabs and windows from Chrome profiles where you have enabled access in the chromectl extension. Search within the list, select an entry and press Enter to restore it. A closed window appears as one entry with its tab count. Opening the scope makes one list request. If the combined response exceeds 32 MiB, Cue shows “Recently Closed data is too large to load.” If a restore times out, check Chrome before trying again. [Recently closed and restore contract](https://github.com/dstoc/chromectl/blob/f0a2ccb49dd582c005fc1c74330cf865b1dd96df/docs/cli-v1.md#list-and-restore-recently-closed-entries)

On Stile, Cue also tries to focus the Chrome window that contains the selected tab. It observes the Chrome window you were using when you opened Cue. When you start in Chrome and both tools report exactly two eligible windows, Cue can also try the other one. With three or more visible Chrome windows, Cue can use window sizes when both tools report comparable measurements and the selected window has a distinct size. When you start in another app, two visible Chrome windows suffice if Chrome reports none focused and the relative sizes identify every window unambiguously. These inferences can choose the wrong visible Chrome window. If sizes change or cannot distinguish the remaining windows, Cue can still use its ordinary-focus and two-window matches. Each invocation keeps its observations for up to 15 seconds. Set `CUE_CHROME_PAIRING=0` in the command that starts Cue to turn pairing off. [Window observations and activation receipts](https://github.com/dstoc/chromectl/blob/8132930e6c61f6532ef96f1734fdaa349bd792c8/docs/cli-v1.md#observe-normal-browser-windows)

With Stile v0.1.2 or a compatible build, selecting a Chrome tab can also restore its stashed window to the active workspace. Cue needs at least two Chrome windows and a complete size match that distinguishes every window. If the sizes, window identities, or placements change, Cue leaves the stash alone. You can still select a **Stashed** row in **Windows** directly.

Search for **Synced Tabs** or **other devices** and press Enter to browse tabs shared by your other Chrome devices. Enable Synced Tabs in the chromectl extension for each local profile you want to include. This choice is separate from Recently Closed. Search by title, URL, device or profile, or select **Chrome on _device_** to narrow the list. Enter on a tab opens a new local copy in its issuing profile. If Chrome times out, check that profile before trying again. [Synced tabs contract](https://github.com/dstoc/chromectl/blob/60c82e6daf439bd186ecdbf74cd579207b27812c/docs/cli-v1.md#list-and-open-synced-tabs-locally)

Cue accepts up to 32 MiB for the combined list of open tabs across all profiles. If the list exceeds that limit, Cue omits the tab results and shows “Chrome returned too much tab data to load.” You can still search other providers.

**Known issue on River 0.5.2 with Stile v0.1.1.** When you select a Chrome tab on another output, the tab can become active while the previous window still receives your typing. Check which window has keyboard focus before typing.

The clipboard detail pane shows the available MIME types. When you select a PNG, JPEG, WebP, or BMP entry in the wide layout, Cue asks `richclip thumbnail ID` for a preview. Richclip writes the derived PNG to its thumbnail cache. Cue keeps the displayed image in memory until the selection changes or the pane closes. If the preview is unavailable, the MIME types remain visible. When an item has no label, Cue uses its first MIME type as the title, or “Clipboard item” if the list supplies no type. Cue reads up to 50 entries with `richclip list --json --limit 50`. Enter restores the selected item with `richclip restore ID`. Cue closes after a successful restore. Paste normally in the destination application. If restore fails, Cue keeps the query and selection and shows an error. Escape stops Cue from waiting. Richclip can still apply a restore it already accepted. Cue never retries the restore automatically. Clipboard labels stay in memory for the invocation.

- [Proposal and implementation milestones](docs/proposal.md)
- [Product principles](manifesto.md)
- [Contributor guide](AGENTS.md)
- [chromectl](https://github.com/dstoc/chromectl), the separate Chrome CLI and extension

## Development

Install Rustup, pkg-config, and the development files for Cairo and xkbcommon. The repository pins the Rust toolchain. Run `scripts/all-checks.sh` for formatting, Clippy, renderer and input checks. These checks run without a desktop session. Set `CUE_SCREENSHOT_DIR=target/screenshots` to save the synthetic renderer cases as PNGs.

The stashed-window fixture creates a modal dialog and checks which window receives a key after selection. It uses the River test tools, a C compiler, and GTK 3 development files. Run `python3 tests/stashed_floats.py target/debug/cue /path/to/stile --expect supported` with a Stile build that supports targeted restore. Use `--expect unsupported` with Stile v0.1.1 to check that ordinary window switching still works. The supported run used source tree `ef03a775550749d39906725033c24c60fabe6259`. [Tested Stile revision](https://github.com/dstoc/stile/commit/2292239bbe0b8790c8505be5602d170eb93d96c4)

Set `CUE_TEST_RIVER=1` to run the two-output River fixture as well. The [CI workflow](.github/workflows/ci.yml) lists its packages and pins the Stile binary.

The [Chrome handoff workflow](.github/workflows/chrome-handoff.yml) runs a separate test with two disposable browser profiles on two River outputs. It verifies that Cue releases the keyboard before requesting the exact tab and window, checks the other tabs, and reports which page receives a test key sequence. To require delivery to the selected page, add `--strict-key-delivery` to the workflow's `python3 tests/chrome_handoff.py` command. That diagnostic fails when the previous window keeps keyboard focus.
