"""Read Chrome's focus flags for explicitly sampled v1 lists in disposable research profiles."""
import hashlib
import json
import os
from pathlib import Path
import select
import signal
import subprocess
import sys
import uuid


# The pinned stock host accepts native-endian lengths up to 1 MiB.
MAX_FRAME = 1024 * 1024
MAX_RECORD = 4096
ORIGIN = "chrome-extension://fbebcdbjhhaapckapokefcbliemflipo/"
STOCK_WORKER_SHA256 = "0202577aff2460406dc42ee353d65b1d72c28c1023a4bc565f174fe9d994c2e2"
FIELD = "cue_test_window_focus"
WORKER_PROBE = """
      if (cursor === null) {
        let timer;
        try {
          const windows = await Promise.race([
            chrome.windows.getAll({populate: false, windowTypes: ["normal"]}),
            new Promise((_, reject) => { timer = setTimeout(reject, 300); }),
          ]);
          if (windows.length <= 32) {
            reply.cue_test_window_focus = {
              worker_generation: cueTestWorker, sequence: ++cueTestSequence,
              windows: windows.map(({id, focused}) => ({id, focused})),
            };
          }
        } catch {
          // The research measurement will fail closed. Preserve the stock list reply.
        } finally {
          clearTimeout(timer);
        }
      }
"""


def install(root, profile):
    """Call after each fixture install, before this connected browser starts."""
    root = Path(root).resolve()
    binary = root / "bin/chromectl-real"
    registration = root / profile / "NativeMessagingHosts/dev.dstoc.chromectl.json"
    assert registration.resolve().is_relative_to(root)
    manifest = json.loads(registration.read_bytes())
    assert manifest["path"] == str(binary) and manifest["allowed_origins"] == [ORIGIN]
    worker = root / "data/chromectl/extension/worker.js"
    source = worker.read_bytes()
    assert hashlib.sha256(source).hexdigest() == STOCK_WORKER_SHA256, "unexpected installed worker"
    anchor = "reply.result = await tabReader.read(cursor);"
    source = source.decode()
    assert source.count(anchor) == 1
    worker.write_text("const cueTestWorker = crypto.randomUUID();\nlet cueTestSequence = 0;\n"
                      + source.replace(anchor, anchor + WORKER_PROBE))

    # Give each install a private sink. Another browser can recycle Chrome window IDs
    # and a running old host can outlive the registration that originally launched it.
    run_id = uuid.uuid4().hex
    ledger = root / "evidence" / f"focus-{run_id}.jsonl"
    ledger.touch(mode=0o600, exist_ok=False)
    proxy = root / "bin" / f"focus-observer-{run_id}"
    # Chrome starts this executable with the same extension-origin argv as the real host.
    proxy.write_text("#!/usr/bin/env python3\n" + Path(__file__).read_text() +
                     f"\nsys.exit(relay({str(binary)!r}, Path({str(ledger)!r}), sys.argv[1:]))\n")
    proxy.chmod(0o700)
    manifest["path"] = str(proxy)
    registration.write_text(json.dumps(manifest))
    return ledger


def sample(ledger, listing):
    """Wrap the only pending tabs request for this installed fixture profile.

    The caller closes Cue and runs one directed CLI list at a time. The stock CLI
    returns the connection's profile_id; the private marker selects a single installed
    host. Its native request ID and worker sequence identify the sampled reply.
    """
    armed = ledger.with_suffix(".armed")
    nonce = uuid.uuid4().hex
    offset = ledger.stat().st_size
    with armed.open("x") as request:
        request.write(nonce)
    try:
        rows = listing()
        with ledger.open("rb") as log:
            log.seek(offset)
            data = log.read(MAX_RECORD + 1)
        assert len(data) <= MAX_RECORD and len(data.splitlines()) == 1, "expected one fresh focus sample"
        observation = json.loads(data)
        assert observation.pop("nonce") == nonce
        assert len({row["profile_id"] for row in rows}) == 1, "sample one connected profile"
        assert {row["window_id"] for row in rows} == {w["id"] for w in observation["windows"]}, (
            "fixture tab and normal-window sets differ")
        return rows, observation
    finally:
        armed.unlink()


def record(ledger, request_id, diagnostic, host_generation):
    # Chrome sees unmodified native host stdout, so its fixture worker samples each
    # first page. Discard every unarmed sample before writing any evidence.
    try:
        nonce = ledger.with_suffix(".armed").read_text()
    except FileNotFoundError:
        return
    assert len(nonce) == 32 and uuid.UUID(hex=nonce).hex == nonce
    assert set(diagnostic) == {"worker_generation", "sequence", "windows"}
    generation = diagnostic["worker_generation"]
    assert str(uuid.UUID(generation)) == generation
    assert type(request_id) is int and request_id > 0
    assert type(diagnostic["sequence"]) is int and diagnostic["sequence"] > 0
    windows = diagnostic["windows"]
    assert isinstance(windows, list) and len(windows) <= 32
    for w in windows:
        assert set(w) == {"id", "focused"} and type(w["id"]) is int and 0 < w["id"] <= 0x7fffffff
        assert type(w["focused"]) is bool
    assert len({w["id"] for w in windows}) == len(windows)
    line = json.dumps(dict(diagnostic, nonce=nonce, request_id=request_id,
                           host_generation=host_generation)).encode() + b"\n"
    assert len(line) <= MAX_RECORD
    with ledger.open("ab", buffering=0) as log:
        log.write(line)


def exact(stream, n):
    data = bytearray()
    while len(data) < n:
        chunk = stream.read(n - len(data))
        if not chunk:
            raise ValueError("truncated native frame")
        data.extend(chunk)
    return bytes(data)


def redact(payload, ledger, host_generation):
    message = json.loads(payload)
    if not isinstance(message, dict):
        raise ValueError("invalid native message")
    if FIELD not in message:
        return payload
    diagnostic = message.pop(FIELD)
    assert message["protocol_version"] == 1 and isinstance(message["result"]["tabs"], list)
    record(ledger, message["id"], diagnostic, host_generation)
    return json.dumps(message, ensure_ascii=False, separators=(",", ":"), allow_nan=False).encode()


def relay(binary, ledger, args):
    """Keep stock stdout connected to Chrome. Strip test fields on the opposite pipe."""
    def timeout(_signum, _frame):
        raise TimeoutError("incomplete native frame or blocked host")

    signal.signal(signal.SIGALRM, timeout)
    generation = uuid.uuid4().hex
    with subprocess.Popen([binary, *args], stdin=subprocess.PIPE, bufsize=0) as host:
        # A killed stock host must disconnect Chrome even when no new frame arrives.
        child_fd = os.pidfd_open(host.pid)
        try:
            with os.fdopen(os.dup(0), "rb", buffering=0) as source:
                while True:
                    ready, _, _ = select.select([source, child_fd], [], [])
                    if child_fd in ready:
                        break
                    first = source.read(1)
                    if not first:
                        break
                    signal.alarm(2)
                    size = int.from_bytes(first + exact(source, 3), sys.byteorder)
                    if not 0 < size <= MAX_FRAME:
                        raise ValueError("invalid native frame size")
                    data = redact(exact(source, size), ledger, generation)
                    assert 0 < len(data) <= MAX_FRAME
                    packet = memoryview(len(data).to_bytes(4, sys.byteorder) + data)
                    while packet:
                        packet = packet[host.stdin.write(packet):]
                    signal.alarm(0)
        finally:
            signal.alarm(0)
            os.close(child_fd)
            host.stdin.close()
            try:
                host.wait(timeout=2)
            except subprocess.TimeoutExpired:
                host.kill()
                host.wait()
    return host.returncode
