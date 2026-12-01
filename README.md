# Cue

Cue is a keyboard-first command palette for Wayland. The first prototype opens on River with Stile, filters 24 sample rows as you type, and closes on Escape. The samples let you test input and scrolling without reading desktop data.

Run `cargo run --locked` in a River session managed by Stile. The compositor owns the shortcut that starts Cue. Stile places the overlay on the keyboard-focused output. Use the arrow keys or the pointer to select a row. Use the wheel to scroll. The sample rows have no actions.

- [Proposal and implementation milestones](docs/proposal.md)
- [Product principles](manifesto.md)
- [Contributor guide](AGENTS.md)
- [chromectl](https://github.com/dstoc/chromectl), the separate Chrome CLI and extension

## Development

Install Rustup, pkg-config, and the development files for Cairo and xkbcommon. The repository pins the Rust toolchain. Run `scripts/all-checks.sh` for formatting, Clippy, renderer and input checks. These checks run without a desktop session. Set `CUE_SCREENSHOT_DIR=target/screenshots` to save the synthetic renderer cases as PNGs.

Set `CUE_TEST_RIVER=1` to run the two-output River fixture as well. The [CI workflow](.github/workflows/ci.yml) lists its packages and pins the Stile binary.
