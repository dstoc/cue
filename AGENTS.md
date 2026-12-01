# Cue contributor guidelines

- Before substantial changes, read `manifesto.md` and `docs/proposal.md`. Keep the palette, rendering and provider adapters separate. Pin the Rust toolchain and commit `Cargo.lock`.
- Use Conventional Commits for commit subjects and PR titles. Update the proposal, configuration examples or tests when behavior changes. Run `scripts/all-checks.sh` before opening or updating a PR.
- Use deterministic provider fixtures. Cover independently arriving results, stable selection, stale replies, provider failures, nested Escape, Ctrl+Enter and loading-bar placement. Default tests must not use real tabs, clipboard contents or network services.
- Add headless renderer cases for the Dark Paper layout, long labels, clipping, loading and settled results, and fractional scaling. Save optional PNGs under `target/screenshots/`. For visual changes, open fresh renders, compare them with the approved mock, and note which cases were inspected in the PR.
- On River with Stile, test with two outputs. Put the pointer on the non-focused output, verify that Cue receives keys, then test both Escape restoration and a deliberate switch to a different window or workspace. Verify the destination by actual key delivery, not just its reported focus state.

## Repository conventions

Keep tests in `tests/` and production Rust in `src/` so the informational source-size report distinguishes them. The current bootstrap does not implement a renderer or compositor fixture. Add the headless checks with the features they verify.
