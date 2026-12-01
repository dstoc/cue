#!/usr/bin/env python3
"""Serve the producer's synthetic v1 fixtures to Cue inside the isolated River test."""
import json
import os
from pathlib import Path
import subprocess
import sys


runtime = Path(os.environ["XDG_RUNTIME_DIR"])
fixtures = Path(__file__).resolve().parent / "fixtures" / "chromectl-v1"
list_reply, focus_reply = (runtime / "chrome-replies").read_text().split()
args = sys.argv[1:]
call = {"args": args}
if args == ["tabs", "--json"]:
    reply = list_reply
elif len(args) == 2 and args[0] == "focus":
    # Observe the real compositor at entry to the fake focus operation.
    state = subprocess.check_output(["stile", "get", "state"], timeout=1)
    call["exclusive"] = json.loads(state)["result"]["exclusive_layer_focus"]
    reply = focus_reply
else:
    sys.exit(2)

with (runtime / "chrome-calls").open("a") as log:
    print(json.dumps(call), file=log)
payload = (fixtures / f"{reply}.json").read_bytes()
sys.stdout.buffer.write(payload)
sys.exit(1 if "error" in json.loads(payload) else 0)
