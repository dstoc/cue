# Richclip list fixture

`richclip-list.json` contains synthetic entries for `richclip list --json --limit 50`. The labels test duplicates and missing previews. The formats test MIME details. Cue does not read the thumbnail path. The [upstream CLI at 6ac7f21e](https://github.com/dstoc/richclip/blob/6ac7f21e7d1db887ffbf7dc4de3f4097c05c09d2/src/bin/richclip.rs#L228-L242) defines the JSON shape.

The two-output River test uses a generated two-color image to check thumbnail selection, cancellation and compact mode. Set `CUE_TEST_RICHCLIP_BINARY` to the absolute path of the upstream `richclip` executable and run `CUE_TEST_RIVER=1 scripts/all-checks.sh` to exercise the producer. The test sets up a disposable data directory, cache and socket path. It checks the rendered colors after Richclip regenerates the selected item's thumbnail.
