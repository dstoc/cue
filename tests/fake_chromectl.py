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
synced, opened = (runtime / "synced-replies").read_text().split()
args = sys.argv[1:]
call = {"args": args}
reply = "unsupported"
lists = {"tabs": tabs, "recent": recent, "synced-tabs": synced}
if len(args) == 2 and args[1] == "--json" and args[0] in lists:
    reply = lists[args[0]]
elif (len(args) == 2 and args[0] in ("focus", "restore")
      or len(args) == 3 and args[0] == "open-synced" and args[2] == "--json"):
    # Sample the real compositor at entry to the terminal Chrome action.
    state = subprocess.check_output(["stile", "get", "state"], timeout=1)
    call["exclusive"] = json.loads(state)["result"]["exclusive_layer_focus"]
    reply = {"focus": focus, "restore": restore, "open-synced": opened}[args[0]]

with (runtime / "chrome-calls").open("a") as log:
    print(json.dumps(call), file=log)
if reply == "unsupported":
    sys.exit(2)
if reply == "oversized-tabs":
    oversized_tabs(runtime)
    sys.exit(0)
if reply == "hang":
    if args in (["recent", "--json"], ["synced-tabs", "--json"]):
        (runtime / f"{args[0]}-list-pid").write_text(str(os.getpid()))
    time.sleep(12)
    sys.exit(1)
if reply == "oversized-recent":
    # Each profile fits in one native message with fewer than 25 entries.
    # Stream the valid aggregate without storing a 32 MiB fixture file.
    (runtime / "recent-overflow-pid").write_text(str(os.getpid()))
    out = sys.stdout.buffer
    out.write(b'{"schema_version":1,"sessions":[')
    long_url = "https://example.invalid/" + "a" * (40 * 1024)
    for profile in range(36):
        connection = f"{profile:032x}"
        for entry in range(24):
            if profile or entry:
                out.write(b",")
            row = {"session_ref": f"s1.{connection}.d0be403d-9770-446f-b5cf-{entry:012x}",
                   "profile_id": connection, "profile_label": None, "kind": "tab",
                   "last_modified_s": 1700000000, "title": "Oversized fixture entry",
                   "url": long_url, "tab_count": 1}
            out.write(json.dumps(row, separators=(",", ":")).encode())
    out.write(b'],"warnings":[]}\n')
    out.flush()
    time.sleep(12)  # The bounded reader must stop the command without waiting for EOF.
    sys.exit(0)
payload = (fixtures / f"{reply}.json").read_bytes()
sys.stdout.buffer.write(payload)
sys.exit(1 if "error" in json.loads(payload) else 0)
