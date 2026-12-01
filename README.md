# Cue

Cue is a keyboard-first command palette for Wayland. It opens on the keyboard-focused output and loads Stile windows, Stile workspaces, and Chrome tabs independently. Search all available results or select **Windows**, **Workspaces**, or **Chrome Tabs** to narrow the search.

Run `cargo run --locked` in a River session managed by Stile. The compositor owns the shortcut that starts Cue. Enter releases the keyboard before switching to a window, workspace, or browser tab. Escape restores the previous query and selection inside a scope and closes Cue at the top level. The pointer and wheel also select and scroll results.

Chrome support uses `chromectl tabs --json` once per invocation. Cue filters that snapshot while you type. It shows the tab title, URL and profile. Partial profile failures leave reachable tabs searchable. Cue passes the selected tab's opaque reference to `chromectl focus`. A browser acknowledgement reports its window focus request. River and Stile control subsequent key delivery. See the [supported v1 CLI contract](https://github.com/dstoc/chromectl/blob/7d771aca63f196562ada50d65b04f11ce2ae54d7/docs/cli-v1.md).

- [Proposal and implementation milestones](docs/proposal.md)
- [Product principles](manifesto.md)
- [Contributor guide](AGENTS.md)
- [chromectl](https://github.com/dstoc/chromectl), the separate Chrome CLI and extension

## Development

Install Rustup, pkg-config, and the development files for Cairo and xkbcommon. The repository pins the Rust toolchain. Run `scripts/all-checks.sh` for formatting, Clippy, renderer and input checks. These checks run without a desktop session. Set `CUE_SCREENSHOT_DIR=target/screenshots` to save the synthetic renderer cases as PNGs.

Set `CUE_TEST_RIVER=1` to run the two-output River fixture as well. The [CI workflow](.github/workflows/ci.yml) lists its packages and pins the Stile binary.
