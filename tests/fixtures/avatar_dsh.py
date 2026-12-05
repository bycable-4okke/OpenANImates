#!/usr/bin/env python3
"""Exercise a real stdio MCP helper from a deterministic SDK peer."""
import json
import os
from pathlib import Path
import subprocess
import sys

assert "OPENANIMATES_MEMORY_BRIDGE" not in os.environ
policy = Path(sys.argv[4]).read_text()
assert policy.count("disabled: true") == 7
assert "args: [avatar-mcp]" in policy and "args: [memory-mcp]" not in policy
cli = json.loads(next(s.split("command:", 1)[1] for s in policy.splitlines() if "command:" in s))
helper = subprocess.Popen([cli, "avatar-mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

def rpc(method, args):
    print(json.dumps({"jsonrpc":"2.0","id":1,"method":method,"params":args}), file=helper.stdin,flush=True)
    return json.loads(helper.stdout.readline())["result"]

def tool(name, args, error=False):
    reply = rpc("tools/call", {"name":name,"arguments":args})
    assert reply["isError"] == error, reply
    text = reply["content"][0]["text"]
    return text if error else json.loads(text)

def send(**msg):
    print(json.dumps(dict(jsonrpc="2.0",**msg)),flush=True)

def change(value, tag="pick", error=False):
    return tool("avatar_apply", {"action":"outfit","value":value,"request_id":tag},error)

rpc("initialize",{"protocolVersion":"2025-06-18"})
assert {v["name"] for v in rpc("tools/list",{})["tools"]} == {"avatar_apply","avatar_state"}
tool("avatar_state", {}, True)
sequence=0
for line in sys.stdin:
    req=json.loads(line)
    method,key,params=req["method"],req["id"],req["params"]
    if method=="initialize":
        send(id=key,result={"serverInfo":{"name":"deepseek-harness-sdk-runtime","version":"local"}})
    elif method=="session/resume":
        change("road","old",True)
        sequence=100
        send(id=key,result={})
    elif method=="session/prompt":
        state=tool("avatar_state",{})
        assert [o["id"] for o in state["outfits"]]==["home","road","broken"]
        assert "asset" not in json.dumps(state)
        if os.environ.get("OA_AVATAR_FAIL"):
            change("broken",error=True)
            assert tool("avatar_state",{})["outfit"]==state["outfit"]
        else:
            first=change("road")
            assert change("road")==first
            change("home",error=True)
            for action,value in [("hair","purple"),("pose","back")]:
                assert tool("avatar_apply",{"action":action,"value":value,"request_id":action})["state"]["outfit"]=="road"
            assert tool("avatar_state",{})["pose"]=="back"
            if os.environ.get("OA_AVATAR_MIXED"):
                change("home",error=True)
        sequence+=1
        event={"seq":sequence,"type":"assistant/message","data":{"message":{"content":[{"type":"text","text":"Образ выбран."}]}}}
        send(method="session.event",params={"sessionId":params["sessionId"],"event":event})
        send(id=key,result={"messageId":"message"})
    elif method=="session/wait":
        send(id=key,result={})
    elif method=="shutdown":
        change("home","old",True)
        helper.stdin.close()
        assert helper.wait(timeout=2)==0
        send(id=key,result={})
        break
