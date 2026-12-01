# Cue

Cue is a keyboard-first command palette for Wayland. Cue opens on River with Stile. This prototype searches a sample snapshot that arrives independently of keyboard input. The sample data lets you try scopes and actions without reading desktop data.

Run `cargo run --locked` in a River session managed by Stile. The compositor owns the shortcut that starts Cue. Stile places the overlay on the keyboard-focused output. Type to search the full snapshot, or select **Sample results** to narrow the search. The empty global query shows up to eight suggestions. Use the arrow keys or pointer to select a result. Ctrl+Enter opens its available actions. Escape returns to the previous query and selection, then closes Cue at the top level. Enter on a sample row dismisses the prototype.

- [Proposal and implementation milestones](docs/proposal.md)
- [Product principles](manifesto.md)
- [Contributor guide](AGENTS.md)
- [chromectl](https://github.com/dstoc/chromectl), the separate Chrome CLI and extension

## Development

Install Rustup, pkg-config, and the development files for Cairo and xkbcommon. The repository pins the Rust toolchain. Run `scripts/all-checks.sh` for formatting, Clippy, renderer and input checks. These checks run without a desktop session. Set `CUE_SCREENSHOT_DIR=target/screenshots` to save the synthetic renderer cases as PNGs.

Set `CUE_TEST_RIVER=1` to run the two-output River fixture as well. The [CI workflow](.github/workflows/ci.yml) lists its packages and pins the Stile binary.
