# Richclip list fixture

`richclip-list.json` contains synthetic entries for `richclip list --json --limit 50`. The labels test duplicates and missing previews. The formats test MIME details. Cue does not read the thumbnail path. The [upstream CLI at 6ac7f21e](https://github.com/dstoc/richclip/blob/6ac7f21e7d1db887ffbf7dc4de3f4097c05c09d2/src/bin/richclip.rs#L228-L242) defines the JSON shape.
