"""Observe Cue's Stile requests on the disposable desktop without supplying any window IDs."""
from contextlib import contextmanager
import itertools
import json
import os
import socket
import socketserver
import threading
import time


@contextmanager
def trace_stile(path, upstream, chrome_receipt, drop_size_read=None):
    mutations = []
    reads = []
    connections = itertools.count()

    class Relay(socketserver.StreamRequestHandler):
        def handle(self):
            with socket.socket(socket.AF_UNIX) as real:
                real.connect(str(upstream))
                first = next(connections) == 0
                connected = time.monotonic()
                pending = {}

                def replies():
                    try:
                        with real.makefile("rb") as stream:
                            while row := stream.readline(512 * 1024 + 2):
                                assert row.endswith(b"\n") and len(row) <= 512 * 1024 + 1
                                self.request.sendall(row)
                                if not first:
                                    continue
                                reply = json.loads(row)
                                record = pending.pop(reply.get("id"), None)
                                if record is None:
                                    continue
                                record.update(reply_ms=round(1000 * (time.monotonic() - connected)),
                                              revision=reply.get("revision"))
                                result = reply.get("result")
                                if record["get"] == "state" and isinstance(result, dict):
                                    record.update(window=result.get("focused_window"), locked=result.get("locked"),
                                                  exclusive=result.get("exclusive_layer_focus"))
                                elif record["get"] == "focused" and isinstance(result, dict):
                                    record["window"] = (result.get("window") or {}).get("id")
                    except (BrokenPipeError, ConnectionResetError):
                        pass
                    finally:
                        try:
                            self.request.shutdown(socket.SHUT_WR)
                        except OSError:
                            pass

                thread = threading.Thread(target=replies, daemon=True)
                thread.start()
                try:
                    while row := self.rfile.readline(256 * 1024 + 2):
                        assert row.endswith(b"\n") and len(row) <= 256 * 1024 + 1
                        message = json.loads(row)
                        cmd = message["command"]
                        if (drop_size_read and message["id"] == 1 and message.get("warp") is False
                                and cmd == {"op": "get", "what": "windows"} and drop_size_read.is_file()):
                            # Only the optional observation opens a new no-warp socket with this request.
                            drop_size_read.unlink()
                            break
                        if first and cmd.get("op") == "get" and len(reads) < 8:
                            record = {"get": cmd["what"], "request_ms": round(1000 * (time.monotonic() - connected))}
                            pending[message["id"]] = record
                            reads.append(record)
                        if cmd.get("op") in ("focus_window", "restore_float"):
                            mutations.append((cmd, message.get("warp"), chrome_receipt.is_file()))
                        real.sendall(row)
                finally:
                    try:
                        real.shutdown(socket.SHUT_RDWR)
                    except OSError:
                        pass
                    thread.join(timeout=2)

    with socketserver.ThreadingUnixStreamServer(str(path), Relay) as server:
        server.daemon_threads = True
        os.chmod(path, 0o600)
        runner = threading.Thread(target=server.serve_forever, daemon=True)
        runner.start()
        try:
            yield mutations, reads
        finally:
            server.shutdown()
            runner.join(timeout=2)
