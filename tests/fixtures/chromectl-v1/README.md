# chromectl v1 fixtures

The eight live-tab, focus and shared error specimens are byte-for-byte copies from [chromectl commit 7d771aca](https://github.com/dstoc/chromectl/tree/7d771aca63f196562ada50d65b04f11ce2ae54d7/fixtures/v1). They contain synthetic tab data. The [CLI contract](https://github.com/dstoc/chromectl/blob/7d771aca63f196562ada50d65b04f11ce2ae54d7/docs/cli-v1.md) defines their fields and exit codes.

The nine `recent*.json` and `restore-*.json` specimens are byte-for-byte copies from [chromectl commit f0a2ccb4](https://github.com/dstoc/chromectl/tree/f0a2ccb49dd582c005fc1c74330cf865b1dd96df/fixtures/v1). They use disposable local sessions. The [Recently Closed contract](https://github.com/dstoc/chromectl/blob/f0a2ccb49dd582c005fc1c74330cf865b1dd96df/docs/cli-v1.md#list-and-restore-recently-closed-entries) defines listing, consent and restore outcomes.

The seven `synced-tabs*.json` and `open-synced*.json` specimens are byte-for-byte copies of the producer’s synthetic device and local-open responses. The two `Phone` entries in the complete listing belong to different local profile connections. [Fixture source](https://github.com/dstoc/chromectl/tree/7f24fcb4568fd246d1163d0db41fe7a735bdbd84/fixtures/v1) · [Synced Tabs contract](https://github.com/dstoc/chromectl/blob/7f24fcb4568fd246d1163d0db41fe7a735bdbd84/docs/cli-v1.md#list-and-open-synced-tabs-locally)
