# Proposal: Cue command palette for Wayland

*Draft specification — v0.1*

## Motivation

Cue is a system-wide, keyboard-first command palette for Linux/Wayland. Its design borrows the visual style and interaction mechanics of `dstoc/pkmapp`.

The palette should provide a unified interface for switching among open windows, workspaces and browser tabs, restoring clipboard items and navigating information.

## Design principles

- Written in Rust.
- Native Wayland application, without a browser or webview.
- Extremely responsive.
- Keyboard-first, with mouse support.
- Support multiple built-in providers behind a common interface. Defer external providers until the built-in integrations are working.
- Minimal dependencies and implementation complexity.
- Independent of any particular window manager where possible.

## User interface

Borrow from the existing pkmapp command palette:

Use the rounded, wide split-pane layout of the Paper mock with a matte dark palette, readable light text, and a muted green selection.

- Search input spanning the top of the interface.
- Scrollable results with icons and descriptions.
- Rounded, highlighted selection.
- Optional preview pane alongside results.
- Subtle separators and accent colours.
- Responsive layout based on available screen space.
- Minimal visual clutter.

Cue opens as an overlay on the monitor that has keyboard focus, even when the pointer is on another monitor. It takes keyboard focus immediately. On dismissal or after a successful terminal action, it closes and returns focus to the previously focused window if it still exists. When the user chooses a window, workspace or Chrome tab, release Cue's exclusive focus before the action. Let the destination and compositor handle keyboard focus.

In the details pane, put the item icon beside its title. Show the selected item’s Enter action as a fixed text label in the bottom-right corner. While any provider for the current search is still loading, show a thin indeterminate bar immediately below the last visible result in the list. The bar moves back and forth; it is not a selectable row and never blocks typing or navigation. Remove it once providers finish, fail, or time out.

## Interaction mechanics

### Navigation

- Up/Down: change selected result.
- Backspace: delete one character. When a filter or action menu has an empty field, a new Backspace press returns to its parent query and selection. Holding the key preserves that restored query. Backspace in an empty top-level field does nothing.
- Enter: run the selected result’s primary action, or enter its scope if it is a shortcut.
- Escape: go back from a nested scope or action menu; close Cue from the top level.
- Ctrl+Enter: open a searchable palette of actions for the selected result without running its primary action. Enter runs the chosen action. Escape returns to the original query and selection. If the result has no secondary actions, do nothing.
- Mouse movement: change selection.
- Click: execute result.
- Typing: update search results.

### Command bundles

Adapt pkmapp's `CommandBundle` abstraction.

A bundle defines a searchable collection of commands. Executing a command can either perform a terminal action or return another bundle.

Proposed workflows include:

- Browse browser tabs.
  - Browse open tabs.
  - Browse recently closed tabs.
  - Browse tabs on another device.
- Manage audio.
  - Select output device.
  - Select input device.
- Switch to an open window.
- Execute system commands.

Bundles may supply an initial search query, enabling context-sensitive navigation.

Some results change the search scope instead of executing a terminal action. Scope shortcuts appear as ordinary searchable entries in the top-level results.

- **Chrome Tabs** narrows the list to Chrome tab results.
- **Recently Closed** opens a fresh list of local Chrome tabs and windows from profiles that opted in. Global search exposes the shortcut. Closed entries are searchable inside the scope.
- **Chrome on SL4** narrows the list to tabs reported for that device. The Chrome provider supplies device entries from the sessions available through `chromectl`. A synced tab can be opened locally; the palette does not focus a window on another device.
- **Windows** narrows the list to Stile windows.
- **Workspaces** narrows the list to Stile workspaces.

Selecting a shortcut starts a fresh query within that scope and shows the scope name next to the search field. Escape returns to the previous scope and restores its query and selection when the result is still present. Global search continues to include Chrome matches directly. If a scoped list is still loading, it uses the same bar below the results.

### Freeform commands

Bundles can provide commands based on arbitrary input, even when the search has no matching results.

Examples:

- Open a URL.
- Search the web.
- Open a file by path.

### Previews

Results may provide optional previews, including:

- Text and metadata.
- Images.
- Application icons.
- URLs and device information.
- Command execution output.

Preview generation must not block navigation.

Chrome tab previews show the title, available URL, source, and profile. Synced tabs also show the device. A closed window shows its tab count. Chrome’s last-modified time does not establish when an entry closed, so Cue skips the age. Cue does not capture or display tab screenshots, request browser capture permissions, or activate a tab to preview it.

## Initial providers

| Provider     | Functionality                                       |
| ------------ | --------------------------------------------------- |
| Stile | Find and switch to windows and workspaces |
| Chrome       | Find, activate, restore and open tabs via chromectl |
| System       | Access common desktop actions                       |
| Clipboard | Search and restore clipboard history via richclip |

Chrome functionality must remain in the independent chromectl project.

User-configured commands are deferred pending a decision on the command format and argument handling.

### Stile windows and workspaces

Cue switches among open windows and workspaces through Stile. Launching applications from `.desktop` files and adding GIO for that purpose are outside Cue’s scope. Load Stile windows and workspaces asynchronously. Both appear directly in global search as well as in their own scopes. Show the application and workspace on window results, and the monitor on workspace results when available. If Stile is unavailable, omit its results without blocking the other providers.

Enter on a window switches to its workspace and focuses the window, including across monitors. Enter on a workspace switches to that workspace. For either action, release Cue’s keyboard focus before asking Stile to switch, and do not restore focus to the old window afterward.

When Stile reports support for targeted float restore, include stashed windows and label them **Stashed**. Enter asks Stile to restore the selected window and its stashed transient family to the active workspace and focus the selected window. Application-modal input rules still apply. Unrelated windows stay stashed. On older versions of Stile, omit stashed windows and keep ordinary window switching available. Escape without running an action still restores the previous focus.

With Stile v0.1.1, Cue reads the workspace list and requests the switch in separate calls. A workspace can disappear after any client-side recheck. Stile can then recreate it when handling the switch. An atomic switch to an existing workspace would prevent this race.

Verify Stile window and workspace switching across two monitors by checking which window receives keyboard input after Cue closes.

For a Chrome tab, pass its exact reference to chromectl. Chrome activates the tab and requests focus for the window that contains it. Treat window focus as best effort. On River 0.5.2 with Stile v0.1.1, the previously focused window can still receive keys even after Chrome acknowledges the request. Verify tab activation and the window request separately, and record which page receives keyboard input on the two-output fixture.

Before opening its overlay, Cue checks whether Stile and Chrome agree about ordinary focus. Stile must report an unlocked desktop with an identified, visible, parentless application window focused. Cue recognizes the Stile application IDs `chromium`, `chromium-browser`, `google-chrome`, and `google-chrome-stable`. If that window belongs to Chrome, chromectl must report exactly one focused normal window. If another application has focus, chromectl must report zero focused windows. A warning from any profile rules out both paths. Two Chrome readings must agree on every connection, window identity and focus epoch. Two surrounding Stile readings must identify the same manager instance, focused window ID and application ID. Stile increments its revision after each completed render. A later revision is valid when those fields still match. The whole observation has a 150 ms budget.

Cue keeps the observed association in memory. If Chrome reports exactly two normal browser windows and Stile has exactly two visible, parentless Chrome windows with the same application ID, Cue can also associate the remaining two windows by elimination. An extra recognized Chrome window, including a hidden window or transient, rules out that second association. This two-window inference uses only the window inventories.

When Chrome has focus and there are three or more windows, Cue can use sizes to focus a visible Chrome window. It compares Chrome’s optional outer width and height with Stile’s `observed_dimensions`. Cue measures the difference on each axis at the normally focused window. After subtracting those differences, the complete set of Chrome sizes must match the complete set of Stile sizes, including duplicates. The target must match exactly. Its width or height must differ from each alternative by at least 5% of the larger measurement on that axis. Unknown sizes, incompatible decorations, and equal or closely spaced candidates suppress this inference. Hidden windows and transient dialogs can also rule it out. Cue uses neither window positions nor titles for pairing. [Chrome window dimensions](https://github.com/dstoc/chromectl/blob/8132930e6c61f6532ef96f1734fdaa349bd792c8/docs/cli-v1.md#observe-normal-browser-windows)

When another application has focus, two visible Chrome windows can suffice. Cue sorts both complete inventories by width and then height. Adding the same offsets to every width and height preserves that order, so the first pair gives the only possible offsets. Every other pair must fit those offsets exactly. Each Stile size must differ from every other size by at least 5% along one axis. Equal or nearly equal windows anywhere in the inventory rule out this inference, even if the selected size is distinct. Cue skips the size match if the two systems disagree about the starting focus.

Cue releases its overlay before activating the exact tab once. The receipt identifies the window that contains the tab at activation time. Before requesting Stile focus, Cue rechecks the Chrome connections and window identities, and the target's eligibility on its original Stile IPC connection. For the two-window inference it rechecks both Stile identities. For a size match it rechecks every Chrome and Stile window identity and size. A change cancels the extra Stile request. The request specifies the observed window ID and leaves the pointer in place.

If Stile advertises targeted float restore, the size inventory can also include parentless, stashed Chrome windows. Require at least two eligible windows and the same size separation for every pair, even when ordinary Chrome focus provides a known pair. Every Chrome window must fit the same width and height offsets. Reject unknown application IDs, attached dialogs, missing dimensions and hidden windows outside the stash. Before an automatic restore, recheck the Chrome window receipt and the complete inventories, including the Stile manager instance, capabilities, each window’s placement and workspace, and the original focused window. Then request a targeted restore with the identified window ID and manager instance. Stile rechecks that the target is still stashed and restores it on the active workspace. Unrelated floats stay stashed.

A single stashed Chrome window can use a distinct title transition. After releasing Cue, take one bounded profile-scoped tab reading. The active tab title must match the local Stile title with Chrome's application suffix. Chrome's outer dimensions must be at least the Stile client dimensions and differ by no more than one eighth along either axis. Activate the selected tab once and verify its exact window receipt and unchanged dimensions. Restore only if the same local stashed window changes to the selected tab's distinct title and the inventories still match. Identical titles, already-active tabs and unsupported title formats leave the float stashed.

Pairing is best effort. Chrome and Stile have independent event streams and can describe different sets of windows. An inference can choose the wrong Chrome window. A nonexclusive layer can receive keys while Stile and Chrome still identify the underlying browser window as focused. Cue cannot distinguish that case from ordinary focus using these interfaces. Incomplete or contradictory readings suppress the extra Stile request. Observations expire after 15 seconds or when Cue exits. `CUE_CHROME_PAIRING=0` disables pairing. [chromectl window contract](https://github.com/dstoc/chromectl/blob/8a74690a0b5a6b81f44373316697c738e9115f62/docs/cli-v1.md#observe-normal-browser-windows)

### Recently closed Chrome tabs and windows

On entry to **Recently Closed**, run `chromectl recent --json` once and filter its snapshot as the user types. Keep accessible entries when another profile returns a warning. Distinguish an enabled profile with no entries from a profile that has not granted access. The user manages access in the chromectl extension for each profile. Leaving the scope discards the snapshot.

Enter on a selected entry releases Cue's exclusive focus and runs `chromectl restore SESSION_REF` once. Use the session reference from that row and verify Chrome restored the selected kind (tab or window). A timeout can leave the outcome unknown. Restore returns no window identifier or keyboard-focus receipt. [Producer contract](https://github.com/dstoc/chromectl/blob/f0a2ccb49dd582c005fc1c74330cf865b1dd96df/docs/cli-v1.md#list-and-restore-recently-closed-entries)

### Synced Chrome tabs

Global search exposes the **Synced Tabs** shortcut. Entering the scope runs `chromectl synced-tabs --json` once. Keep the results in memory until the user leaves the scope. Filter by title, URL, device name or local Chrome profile. List tabs by the remote window’s last modification time, newest first. **Chrome on _device_** narrows the same snapshot by issuing profile and device name. Chrome can give two devices the same name. Those devices share a group when they belong to the same profile.

Each profile has its own synced-access setting. Keep rows from participating profiles when another profile reports an error. Distinguish access off, an available empty list and a failed request. If the combined snapshot exceeds 32 MiB, report the size limit. Before opening a selected tab, release exclusive focus and run `chromectl open-synced SYNCED_TAB_REF --json` once. The reference identifies the remote selection and its issuing local profile. Chrome confirms local creation with `opened: true`. A timeout leaves the result unknown. [Producer contract](https://github.com/dstoc/chromectl/blob/60c82e6daf439bd186ecdbf74cd579207b27812c/docs/cli-v1.md#list-and-open-synced-tabs-locally)

### Clipboard history

The built-in clipboard provider uses [richclip](https://github.com/dstoc/richclip#usage). Fetch a bounded, recent list asynchronously with `richclip list --json --limit 50`. Include matches in global search when the provider is enabled, and expose a **Clipboard History** shortcut for searching only these entries. Use the label when available, or the first reported MIME type for an unlabeled entry. Show the available MIME types in the detail pane. Build these details from the list response.

When the detail pane has room and a selected clipboard entry offers PNG, WebP, JPEG, or BMP, run `richclip thumbnail ID` in the background. Richclip writes a PNG under its configured cache and prints the path. Accept only the selected ID’s regular file under the cache’s `thumbs` directory. Bound command output to 4 KiB and the command deadline to two seconds. Accept up to 1 MiB of PNG data and at most 256 pixels on either edge. Keep one request in flight. Discard superseded results and the previous image when the selection changes or the detail pane closes. Keep the MIME details available when a preview fails. Cue uses the cache path from the thumbnail command and writes no thumbnail cache.

For a selected text entry with room for a preview, run `richclip decode ID MIME` asynchronously. Accept up to 16 KiB of UTF-8 text within two seconds and discard the preview when selection changes. The first non-blank line becomes the details title. Show the decoded MIME type and wrap the body while keeping line breaks. Page Up, Page Down and scrolling over the body move the preview. If decode fails, show the list metadata.

Pressing Enter on an item runs `richclip restore <id>`. Close the palette after a successful restore. The item becomes the current clipboard; the user pastes it normally. Do not synthesize a paste, duplicate the history, or write clipboard contents to palette logs or disk. If richclip is missing, the restore daemon is unavailable, or the item no longer exists, report an error in the palette without affecting other providers.

Ctrl+Enter and the muted ellipsis open a searchable action menu for a clipboard entry. Choose **Remove from history** and confirm before Cue runs `richclip delete ID`. On success, return to the prior query and remove that row from its snapshot. On failure, show how to check or refresh history. Removing a row does not run a clipboard restore.

## Search and ranking

The top-level search combines matches from all enabled providers in one ranked list. Users do not need to pick a provider first. Provider bundles remain available for narrower browsing, such as viewing only Chrome tabs. Start provider requests asynchronously and merge results as they arrive. For providers that return a snapshot, such as open Chrome tabs, fetch once when the palette opens and filter the snapshot locally as the query changes.

- Case-insensitive fuzzy matching.
- Match titles, descriptions, keywords and secondary metadata.
- Prefer exact and prefix matches.
- Consider usage frequency and recency.
- Highlight the first ranked match as the query changes and providers return results. Once the user navigates to a row or activates it, keep that item selected while it still matches.
- Discard stale search responses.
- Support provider-specific result limits.

With an empty query at the top level, show a short ranked list of likely picks, drawing on recent Chrome tabs, recent clipboard items, and recently used internal scope shortcuts. Blend suggestions across available providers rather than letting one provider fill the list. Show available items immediately. Distinguish tabs, clipboard items, windows and workspaces by icon. Add a chevron to shortcuts that enter a scope. Use provider-supplied recency and keep any palette-owned usage record to internal shortcut IDs and timestamps, not clipboard contents or browsing history.

## Provider architecture

Providers share a common interface for loading and searching results and running actions. The palette owns ranking, selection and loading state. Each provider owns its data access, result IDs and actions. Built-in adapters may call existing executables such as chromectl or richclip.

Each result may contain:

- Stable identifier.
- Title.
- Subtitle.
- Icon.
- Search keywords.
- Preview.
- Available actions.

The initial providers are built into the palette and can be enabled independently.

A general external provider protocol is deferred. Calling an existing tool from a built-in adapter does not require a plugin system.

## Wayland integration

The initial target is Stile running under River.

Start with the [Glance panel stack](https://github.com/dstoc/glance/blob/main/Cargo.toml): Rust, `wayland-client` and layer-shell for the overlay, `calloop` for Wayland events and asynchronous provider results, and Cairo for drawing into a `wl_shm` shared-memory buffer. Keep Cue independent of Glance at runtime. Cue does not use Glance’s shader or effects stack: no `wgpu`, Vulkan, custom shaders, or desktop effects. Basic interface feedback, including the loading bar, stays part of regular panel drawing.

Requirements:

- Use the monitor with keyboard focus at invocation, not the pointer’s monitor.
- Fractional scaling support.
- Take keyboard focus immediately and restore it on dismissal or a successful action, unless the action chooses a new focus target.
- Reliable dismissal.
- No unwanted interference with window layout.
- Compositor-independent core logic.

Window enumeration and activation may require compositor-specific adapters.

## Configuration

Proposed location: `~/.config/command-palette/config.toml`.

Configurable properties:

- Appearance and typography.
- Dimensions and positioning.
- Enabled providers.
- Keybindings.
- Search behaviour.

The compositor should be responsible for the global shortcut that invokes the palette.

## Process lifecycle

Start Cue as a new process on each invocation. After connecting to Wayland, claim the display before opening a surface or starting providers. A second invocation on the same display exits successfully and leaves the first palette in place. The operating system releases the lock when the palette exits. Draw the input and accept typing without waiting for providers. Exit when the palette closes. Measure shortcut-to-usable-input latency before considering a resident process.

## Non-goals

- Discovering or launching installed applications from desktop entries.
- Becoming a window manager.
- Implementing browser communication directly.
- Requiring an Electron or web-based runtime.
- Creating a complex plugin framework before initial providers are working.

## Repository setup

The [manifesto](../manifesto.md) records Cue’s product principles. The [contributor guide](../AGENTS.md) defines the development and verification workflow.

### CI and releases

- **CI:** Follow [Glance’s CI](https://github.com/dstoc/glance/blob/main/.github/workflows/ci.yml): run on PRs and pushes to `main`, use the pinned toolchain and Rust cache, and invoke the same `scripts/all-checks.sh` locally and in CI. Check formatting, report handwritten production Rust line count separately from test code, run locked Clippy on all targets with warnings denied, and run locked tests. Keep the count informational until a budget is agreed.
- **Headless checks:** Reuse Glance’s Arch-based River test setup where practical, with a version- and checksum-pinned Stile binary. Once the Cue compositor test exists, run it in CI and upload renderer screenshots. Keep Cairo and compositor dependencies; omit Vulkan, the software GPU driver and shader checks.
- **Release Please:** Follow [Glance’s release workflow](https://github.com/dstoc/glance/blob/main/.github/workflows/release-please.yml). Use the Rust release type, root package, draft releases and plain `v…` tags. On a release creation event, check out the tagged commit, build the single `cue` binary with `cargo build --release --locked`, archive it as `cue-$TAG-x86_64-unknown-linux-gnu.tar.gz`, upload it to the verified draft, and publish only after upload succeeds. Start with Linux x86-64 and reuse Glance’s Cairo build dependencies; no GPU stack in the release.

## Implementation milestones

1. Prototype the focused native Wayland overlay, editable search and result scrolling. Verify focus handoff on two monitors and rendering at fractional scale. Measure shortcut-to-usable-input latency.
2. Search, selection and nested command bundles.
3. User-configured commands (deferred).
4. Stile integration for window and workspace switching.
5. Built-in chromectl and richclip integrations.
6. Previews, usage-based ranking and visual refinement.

## Open design questions

- Text input and shaping for the editable search field; verify keyboard layouts and composed text in the prototype.
- Overlay size and positioning.
- Which result types should each provider contribute to the top-level search by default?
- Which secondary actions should each provider offer in the first release?
- External provider protocol.

## References

- [https://github.com/dstoc/pkmapp/blob/main/src/command-palette.ts](https://github.com/dstoc/pkmapp/blob/main/src/command-palette.ts)
- [https://github.com/dstoc/pkmapp/blob/main/src/command-palette-dialog.ts](https://github.com/dstoc/pkmapp/blob/main/src/command-palette-dialog.ts)
- [https://github.com/dstoc/pkmapp/blob/main/src/commands/find-open-create.ts](https://github.com/dstoc/pkmapp/blob/main/src/commands/find-open-create.ts)
