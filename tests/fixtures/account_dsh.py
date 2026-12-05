#!/usr/bin/env python3
"""Loopback-only web protocol fixture; never opens a browser or credentials."""
import json
import os
from pathlib import Path
import socket
import sys

args = sys.argv[1:]
assert args[:3] == ["--profile", "web", "--patch"]
patch = Path(args[3])
assert args[4:] == ["--host", "127.0.0.1", "--port", "0", "--no-open"]
options = json.loads(patch.read_text())
assert options == [{"id":"credentials", "config":{"path":str(patch.parent / ".credentials.yaml")}}]
assert Path(os.environ["DSH_HOME"]).parent == patch.parent
assert "OPENANIMATES_DSH_API_KEY" not in os.environ
secret = "account-fixture-private"
print("discard arbitrary SDK output " + secret, file=sys.stderr, flush=True)
if os.environ.get("OA_ACCOUNT_FAIL"):
    sys.exit(4)
sock = socket.socket()
sock.bind(("127.0.0.1", 0))
sock.listen()
print(f"dsh web: http://127.0.0.1:{sock.getsockname()[1]}/owner?code={secret}#{secret}", flush=True)
while True:
    peer, _ = sock.accept()
    peer.close()
