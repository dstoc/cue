#!/usr/bin/env python3
"""Trace Cue's Richclip requests in a disposable test environment."""
import json
import os
from pathlib import Path
import sys
import time


runtime = Path(os.environ["XDG_RUNTIME_DIR"])
listing, restore = (runtime / "richclip-replies").read_text().split()
args = sys.argv[1:]
with (runtime / "richclip-calls").open("a") as log:
    print(json.dumps(args), file=log)

if len(args) == 3 and args[0] == "decode":
    assert args[2] == "text/plain"
    if listing == "text-oversized":
        sys.stdout.buffer.write(b"x" * 32768)
    else:
        sys.stdout.write("\n  \nActual clipboard title is longer than the history label " * 2)
        for i in range(30):
            print(f"Line {i:02}: preview preserves deliberate breaks and wraps words.")
        print("End of the synthetic preview.")
    sys.exit(0)

if listing == "thumbnails":
    producer = os.environ.get("CUE_TEST_RICHCLIP_BINARY")
    if args == ["list", "--json", "--limit", "50"]:
        if not producer:
            sys.stdout.buffer.write((runtime / "thumbnail-entries.json").read_bytes())
            sys.exit(0)
    elif len(args) == 2 and args[0] == "thumbnail":
        gate = runtime / "thumbnail-hold"
        if gate.exists():
            started = time.monotonic()
            (runtime / "thumbnail-pid").write_text(f"{os.getpid()} {started}")
            while gate.exists():
                if time.monotonic() - started >= 5:
                    sys.exit(1)
                time.sleep(0.01)
        if not producer:
            print(Path(os.environ["RICHCLIP_CACHE_DIR"]) / "thumbs" / (args[1] + ".png"))
            sys.exit(0)
    else:
        sys.exit(1)
    os.execv(producer, [producer, *args])

if args == ["list", "--json", "--limit", "50"]:
    mode = listing
elif len(args) == 2 and args[0] in ("restore", "delete"):
    mode = restore
else:
    sys.exit(1)

if mode == "hold":
    (runtime / "richclip-pid").write_text(str(os.getpid()))
    deadline = time.monotonic() + 5
    while not (runtime / "richclip-continue").exists():
        if time.monotonic() >= deadline:
            sys.exit(1)
        time.sleep(0.01)

if args[0] == "list":
    fixture = Path(__file__).resolve().parent / "fixtures" / "richclip-list.json"
    sys.stdout.buffer.write(b"[]" if mode == "empty" else fixture.read_bytes())
elif mode == "stale":
    print("synthetic private diagnostic", file=sys.stderr)
    sys.exit(2)
