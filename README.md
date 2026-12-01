# Cue

Cue is a keyboard-first command palette for Wayland. It opens on the keyboard-focused output and loads Stile's windows and workspaces independently. Search by window title, application, workspace or monitor. Select **Windows** or **Workspaces** to narrow the search.

Run `cargo run --locked` in a River session managed by Stile. The compositor owns the shortcut that starts Cue. Enter switches to the selected window or workspace after Cue releases the keyboard. Escape restores the previous query and selection inside a scope and closes Cue at the top level. The pointer and wheel also select and scroll results.

- [Proposal and implementation milestones](docs/proposal.md)
- [Product principles](manifesto.md)
- [Contributor guide](AGENTS.md)
- [chromectl](https://github.com/dstoc/chromectl), the separate Chrome CLI and extension

## Development

Install Rustup, pkg-config, and the development files for Cairo and xkbcommon. The repository pins the Rust toolchain. Run `scripts/all-checks.sh` for formatting, Clippy, renderer and input checks. These checks run without a desktop session. Set `CUE_SCREENSHOT_DIR=target/screenshots` to save the synthetic renderer cases as PNGs.

Set `CUE_TEST_RIVER=1` to run the two-output River fixture as well. The [CI workflow](.github/workflows/ci.yml) lists its packages and pins the Stile binary.
