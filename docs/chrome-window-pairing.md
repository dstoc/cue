# Passive Chrome and Stile window pairing

Cue opens on demand. Before taking exclusive focus, it can observe the window that the user is leaving. To direct the next key to a Chrome window on another output, Cue would need an earlier observation of that destination and evidence that it still contains the selected tab.

## What the tools expose

Stile reports a focused toplevel ID, lock state and exclusive layer focus. Chrome can enumerate normal windows with `chrome.windows.getAll({populate: false, windowTypes: ["normal"]})`. Each window has an ID and a `focused` flag. In the tested Chromium build with a Wayland keyboard, this flag reflects activation of the root window that has keyboard focus. A disconnected profile supplies no Chrome observations. [Stile state](https://github.com/dstoc/stile/blob/27b0a37d52c79909d62fc3bdb69d9694ca0ed096/src/model/query.rs#L30-L43) · [Chromium window projection](https://chromium.googlesource.com/chromium/src/+/refs/tags/158.0.8127.88/chrome/browser/extensions/browser_extension_window_controller.cc#206) · [Wayland keyboard focus](https://chromium.googlesource.com/chromium/src/+/refs/tags/158.0.8127.88/ui/ozone/platform/wayland/host/wayland_toplevel_window.cc#499)

Pinned chromectl v1 exposes the selected tab within each window. Several rows can have `active: true` at once. Its focus receipt reports activation of the exact tab and the outcome of requesting focus for the window in Chrome's activation reply. The receipt omits that window's ID. A user can move a tab between windows after Cue lists it. [v1 contract](https://github.com/dstoc/chromectl/blob/7d771aca63f196562ada50d65b04f11ce2ae54d7/docs/cli-v1.md) · [Activation implementation](https://github.com/dstoc/chromectl/blob/7d771aca63f196562ada50d65b04f11ce2ae54d7/extension/worker.js#L140-L166)

## Two-output experiment

The fixture ran Chrome for Testing 158.0.8127.88 on River 0.5.2 with Stile v0.1.1. With two identical window titles and URLs, the stock v1 tab snapshots stayed identical as focus went from A to B, back to A, and to a third window with no chromectl connection. [Stock CLI run](https://github.com/dstoc/cue/actions/runs/46619923977/job/142546655505)

The [Chrome workflow](../.github/workflows/chrome-handoff.yml) also runs two research controls. They instrument a temporary copy of the producer's worker with the same permissions. A private test host records focus flags and IDs only for explicitly sampled lists. It passes stock replies to the real producer. The fixture sets up ordinary toplevel focus with Stile, samples before starting Cue, and compares the resulting pairs with an independent window creation record.

- `--pairing-control` distinguished the two same-title windows and observed zero connected Chrome focus claims when the third window received focus. It rejected a held B sample delivered after an observed A→B→A switch. Restarting the native host kept the open windows but invalidated their old refs. Closing and reopening the browser produced a new Stile window ID.
- `--paired-handoff-control` observed both profiles before invoking Cue from the source window. After Cue released its overlay, activated the exact Juniper tab and exited, the **fixture** asked Stile to focus the previously observed target. Juniper alone received the next trusted DOM key sequence. With stock Cue and no fixture-issued Stile request, Cobalt alone received it. [Both key recipients and lifetime checks](https://github.com/dstoc/cue/actions/runs/46621317293/job/142551496760)

The fixture can hold desktop focus steady and keep earlier observations in memory. A cold Cue invocation has neither guarantee. No samples from Cue's exclusive layer or its action enter the experiment's pair table.

## When to discard a candidate

Consider a switch from connected window A to unconnected window B. Stile can already report B while Chrome is still processing the keyboard leave for A. Pairing those reads would teach Cue to send future keys for A to B. A switch from A to B and back between reads can also leave the two endpoint snapshots identical. Independent clocks, identical titles, a short delay or a second matching sample cannot exclude either history. Stile publishes changes at render boundaries. Its focus subscription lacks a shared Chrome focus generation and does not report every change of exclusive layer focus. [Stile publication](https://github.com/dstoc/stile/blob/27b0a37d52c79909d62fc3bdb69d9694ca0ed096/src/river/subscriptions.rs#L23-L89)

For production, require one ordinary focused Chrome window and one Stile toplevel observed in the same focus interval. Discard conflicting one-to-one associations, partial or delayed samples, and any interval that includes lock, exclusive focus, or Cue's action. Invalidate pairs on loss of the desktop connection, a closed window or a new browser connection generation. Stile can re-execute with the same PID and instance label. Rechecking a label alone cannot establish continuity. [Stile restart](https://github.com/dstoc/stile/blob/27b0a37d52c79909d62fc3bdb69d9694ca0ed096/src/river/mod.rs#L211-L230)

## Decisions before a product change

1. **Evidence for a pair.** First establish a causal link between Chrome's focus observation and the compositor's focus interval, or an exact native window identifier that both can expose. A Chrome `focused` field alone leaves the ordering problem open.
2. **Evidence at activation.** Ask the producer to expose the live connection and containing window from the exact tab activation. Check that the tab is still active there and the paired Stile ID is still live before issuing one Stile request. A re-list can detect some tab moves. The user can still move the tab after that check.
3. **Coverage between launches.** A fresh Cue process cannot learn a window it has never observed. Holding earlier pairs across launches would require session state and a way to detect lifetime gaps. A persistent observer would also see more desktop activity. Decide on either only after there is a trustworthy pair to retain. Sampling must preserve Cue's immediate keyboard capture on startup.

Until these decisions are resolved, Cue uses its existing best-effort action for every Chrome tab.
