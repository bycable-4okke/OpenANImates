"""Deterministic test peer for transport and cancellation. No model or weights."""
import json
import sys
import time
from pathlib import Path

events = Path(sys.argv[1])
mode = sys.argv[2]

def log(text):
    with events.open("a", encoding="utf-8") as stream:
        print(text, file=stream)

def send(value):
    print(json.dumps(value), flush=True)

for line in sys.stdin:
    request = json.loads(line)
    kind = request["type"]
    if kind == "init":
        assert set(request) == {"type", "version", "bones"}
        assert request["version"] == 1 and "leftUpperArm" in request["bones"]
        send({"type": "ready", "version": 1})
    elif kind == "stop":
        log("stop")
        break
    elif kind == "sample":
        assert set(request) == {"type", "time_ms", "state"}
        assert set(request["state"]) == {"activity", "reaction", "pose", "contact"}
        timestamp = request["time_ms"]
        log(str(timestamp))
        if mode == "hang":
            time.sleep(10)
        elif timestamp == 0:
            time.sleep(0.15)
        send({"type": "pose", "time_ms": timestamp + int(mode == "wrong"),
              "rotations": {"leftUpperArm": [0, 0, 0.258819, 0.965926]}})
log("exit")
