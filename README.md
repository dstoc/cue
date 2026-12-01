# Cue

Cue is a proposed keyboard-first command palette for Wayland. Search local applications, Stile windows and workspaces, Chrome tabs and clipboard history in one list, or enter a scope to narrow the results.

**Status:** repository foundation only. The `cue` binary prints a status message; it does not open an overlay or read any desktop data yet.

- [Proposal, milestones and open questions](docs/proposal.md)
- [Product principles](manifesto.md)
- [Contributor guide](AGENTS.md)
- [chromectl](https://github.com/dstoc/chromectl), the separate Chrome CLI and extension

## Development

With Rustup installed, run `scripts/all-checks.sh` for the same formatting, line count, Clippy and tests used in CI. Run `cargo run --locked` to exercise the bootstrap binary. No Wayland session is required for these checks.

The first implementation milestone is a focusable overlay on the keyboard-focused output. Compositor and screenshot tests belong with that milestone, not this scaffold.
