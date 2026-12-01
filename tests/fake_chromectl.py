#!/usr/bin/env python3
"""Serve the producer's synthetic v1 fixtures to Cue inside the isolated River test."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time


def oversized_tabs(runtime):
    # Five ~7 MiB profiles. Each row fits a native message and each profile fits
    # the producer's 8 MiB snapshot budget, but their combined CLI output exceeds 32 MiB.
    output = sys.stdout.buffer
    url = "https://example.invalid/" + "x" * (512 * 1024)
    row = {"window_id": 1, "title": "Synthetic large tab", "url": url,
           "last_accessed_ms": None, "profile_label": None}
    sent = output.write(b'{"schema_version":1,"warnings":[],"tabs":[')
    try:
        for profile in range(1, 6):
            profile_id = f"{profile:032x}"
            for tab in range(1, 15):
                prefix = b"" if (profile, tab) == (1, 1) else b","
                data = prefix + json.dumps(dict(row, profile_id=profile_id, tab_id=tab,
                    tab_ref=f"{profile_id}.{tab}", active=tab == 1)).encode()
                if sent <= 32 * 1024 * 1024 < sent + len(data):
                    (runtime / "chrome-limit-writer").write_text(f"{os.getpid()} {time.monotonic()}")
                sent += output.write(data)
        output.write(b"]}")
        output.flush()
    except BrokenPipeError:
        pass
    # Closing the reader alone must not count as reaping a producer.
    time.sleep(15)


runtime = Path(os.environ["XDG_RUNTIME_DIR"])
fixtures = Path(__file__).resolve().parent / "fixtures" / "chromectl-v1"
tabs, focus = (runtime / "chrome-replies").read_text().split()
recent, restore = (runtime / "recent-replies").read_text().split()
args = sys.argv[1:]
call = {"args": args}
reply = "unsupported"
if args in (["tabs", "--json"], ["recent", "--json"]):
    reply = tabs if args[0] == "tabs" else recent
elif len(args) == 2 and args[0] in ("focus", "restore"):
    # Sample the real compositor at entry to either terminal Chrome action.
    state = subprocess.check_output(["stile", "get", "state"], timeout=1)
    call["exclusive"] = json.loads(state)["result"]["exclusive_layer_focus"]
    reply = focus if args[0] == "focus" else restore

with (runtime / "chrome-calls").open("a") as log:
    print(json.dumps(call), file=log)
if reply == "unsupported":
    sys.exit(2)
if reply == "oversized-tabs":
    oversized_tabs(runtime)
    sys.exit(0)
if reply == "hang":
    # Leave the outcome unknown after dispatch. Cue must bound the call and never repeat it.
    time.sleep(12)
    sys.exit(1)
payload = (fixtures / f"{reply}.json").read_bytes()
sys.stdout.buffer.write(payload)
sys.exit(1 if "error" in json.loads(payload) else 0)
