#!/usr/bin/env python3
"""Record synthetic list and restore commands. Never access the clipboard."""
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

if args == ["list", "--json", "--limit", "50"]:
    mode = listing
elif len(args) == 2 and args[0] == "restore":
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
