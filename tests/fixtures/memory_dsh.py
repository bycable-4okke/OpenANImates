#!/usr/bin/env python3
"""Local DSH protocol peer. Spawn the packaged MCP entrypoint, never a model."""
import json
import os
from pathlib import Path
import subprocess
import sys

mode = os.environ.get("OA_MCP_TEST_MODE", "stock")
if sys.argv[1:2]==["--telegram-fixture"]:
    mode="custom"
    log=Path(sys.argv[2])
else:
    log = Path(os.environ["OA_MCP_TEST_LOG"])

def record(**value):
    with log.open("a", encoding="utf-8") as f:
        print(json.dumps(value, ensure_ascii=False), file=f)

def send(**value):
    print(json.dumps(dict(jsonrpc="2.0", **value)), flush=True)

def request(helper, method, params):
    helper.stdin.write(json.dumps({"jsonrpc":"2.0","id":7,"method":method,"params":params})+"\n")
    helper.stdin.flush()
    return json.loads(helper.stdout.readline())

def connect():
    helper = subprocess.Popen([os.environ["OPENANIMATES_MEMORY_COMMAND"],"memory-mcp"], text=True,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    init = request(helper, "initialize", {"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"peer","version":"1"}})
    assert init["result"]["protocolVersion"] == "2025-06-18"
    helper.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
    listing = request(helper, "tools/list", {})
    assert {v["name"] for v in listing["result"]["tools"]} == {"memory_list","memory_search","memory_read","memory_note","memory_topic"}
    return helper

def call(helper, name, **arguments):
    return request(helper,"tools/call",{"name":name,"arguments":arguments})["result"]

armed = mode not in ("off","unavailable")
if armed:
    desc = Path(os.environ["OPENANIMATES_MEMORY_BRIDGE"])
    cred = json.loads(desc.read_text())
    assert desc.stat().st_mode & 0o777 == 0o600
    assert desc.parent.stat().st_mode & 0o777 == 0o700
    assert set(cred) == {"endpoint","token"}
    if mode != "custom":
        assert sys.argv[1:4] == ["--profile","sdk-minimal","--patch"]
        patch=Path(sys.argv[4]).read_text()
        assert patch.count("disabled: true")==7 and patch.count("- insert:")==1
        assert cred["token"] not in patch and "args: [memory-mcp]" in patch
        if mode == "compatible":
            assert sys.argv[5] == "--patch"
            route = Path(sys.argv[6]).read_text()
            providers = json.loads(route)[0]["insert"][0]["config"]["providers"]
            options = providers["openanimates-compatible"]
            assert options["baseURL"] == "http://127.0.0.1:1234/v1"
            assert options["models"] == [{"id": "test", "contextWindow": 8192}]
            secret = os.environ[options["apiKeyEnv"]]
            assert secret == "synthetic-route-key" and secret not in patch + route
    else:
        assert sys.argv[1:] == ["untouched argument"] or sys.argv[1:2]==["--telegram-fixture"]
    probe=connect()
    assert call(probe,"memory_list")["isError"]
    probe.stdin.close()
    assert probe.wait(timeout=3)==0
    helper=connect()
elif mode=="off":
    assert "OPENANIMATES_MEMORY_BRIDGE" not in os.environ
    assert "args: [memory-mcp]" not in Path(sys.argv[-1]).read_text()
seq=0
for line in sys.stdin:
    msg=json.loads(line)
    method,key,p=msg["method"],msg["id"],msg["params"]
    if method=="initialize":
        if mode == "compatible":
            assert p["provider"] == "openanimates-compatible" and p["model"] == "test"
        send(id=key,result={"serverInfo":{"name":"deepseek-harness-sdk-runtime","version":"local"}})
    elif method=="session/resume":
        if armed: assert call(helper,"memory_list")["isError"]
        seq=100*(1+sum(1 for row in (log.read_text().splitlines() if log.exists() else []) if json.loads(row).get("revoked")))
        send(id=key,result={})
    elif method=="session/prompt":
        text=p["contentBlocks"][-1]["text"]
        if armed:
            spoof=call(helper,"memory_note",body="Проверка",channel="telegram-3")
            assert spoof["isError"]
            if mode=="cancel":
                record(waiting=True,descriptor=str(desc))
                continue
            note=call(helper,"memory_note",title="Маяк",quote="белый маяк")
            if "не записывай" in text:
                assert note["isError"]
            else:
                assert not note["isError"]
                saved=json.loads(note["content"][0]["text"])
                assert saved["meta"]["session_id"]==p["sessionId"]
                assert saved["meta"]["turn_id"] in p["contentBlocks"][0]["text"]
                assert saved["body"]=="белый маяк"
                found=call(helper,"memory_search",query="маяк")
                assert not found["isError"]
                assert json.loads(found["content"][0]["text"])["results"]
                # Reopen the helper. The host owns the shared budget and context.
                helper.stdin.close()
                helper.wait(timeout=3)
                helper=connect()
                for _ in range(21): assert not call(helper,"memory_list")["isError"]
                assert call(helper,"memory_list")["isError"]
                record(session=p["sessionId"],turn=saved["meta"]["turn_id"],descriptor=str(desc))
        seq+=1
        data={"message":{"content":[{"type":"text","text":"Ответ тестового процесса."}]}}
        send(method="session.event",params={"sessionId":p["sessionId"],"event":{"seq":seq,"time":1,"type":"assistant/message","data":data}})
        send(id=key,result={"messageId":"local-receipt"})
    elif method=="session/wait": send(id=key,result={})
    elif method=="shutdown":
        if armed:
            assert call(helper,"memory_note",body="После хода")["isError"]
            helper.stdin.close()
            helper.wait(timeout=3)
            record(revoked=True,descriptor=str(desc))
        send(id=key,result={})
        break
