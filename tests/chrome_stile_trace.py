"""Observe Cue's Stile requests on the disposable desktop without supplying any window IDs."""
from contextlib import contextmanager
import json
import os
import socket
import socketserver
import threading


@contextmanager
def trace_stile(path, upstream, chrome_receipt):
    mutations = []

    class Relay(socketserver.StreamRequestHandler):
        def handle(self):
            with socket.socket(socket.AF_UNIX) as real:
                real.connect(str(upstream))

                def replies():
                    try:
                        while chunk := real.recv(65536):
                            self.request.sendall(chunk)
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
                        if cmd.get("op") == "focus_window":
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
            yield mutations
        finally:
            server.shutdown()
            runner.join(timeout=2)
