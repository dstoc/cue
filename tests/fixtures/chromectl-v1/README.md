# chromectl v1 fixtures

The eight live-tab, focus and shared error specimens are byte-for-byte copies from [chromectl commit 7d771aca](https://github.com/dstoc/chromectl/tree/7d771aca63f196562ada50d65b04f11ce2ae54d7/fixtures/v1). They contain synthetic tab data. The [CLI contract](https://github.com/dstoc/chromectl/blob/7d771aca63f196562ada50d65b04f11ce2ae54d7/docs/cli-v1.md) defines their fields and exit codes.

The nine `recent*.json` and `restore-*.json` specimens are byte-for-byte copies from [chromectl commit f0a2ccb4](https://github.com/dstoc/chromectl/tree/f0a2ccb49dd582c005fc1c74330cf865b1dd96df/fixtures/v1). They use disposable local sessions. The [Recently Closed contract](https://github.com/dstoc/chromectl/blob/f0a2ccb49dd582c005fc1c74330cf865b1dd96df/docs/cli-v1.md#list-and-restore-recently-closed-entries) defines listing, consent and restore outcomes.
