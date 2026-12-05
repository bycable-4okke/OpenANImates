"""Deterministic SDK protocol peer used only by tests. No network or tools."""
import json
import os
from pathlib import Path
import sys
import time

directory, mode, sentinel = sys.argv[1:]
assert sentinel == "arg with spaces ; $()"
path = Path(directory)
session = None

def record(name, value):
    with (path / name).open("a", encoding="utf8") as out:
        print(json.dumps(value, ensure_ascii=False), file=out)

def send(**value):
    print(json.dumps(dict(jsonrpc="2.0", **value), ensure_ascii=False), flush=True)

def event(identity, seq, text, interrupted=False):
    blocks = [{"type":"thinking","text":"private"}, {"type":"text","text":text}]
    data = {"interrupted":interrupted,"message":{"content":blocks}}
    send(method="session.event",params={"sessionId":identity,"event":{"type":"assistant/message","seq":seq,"time":1,"data":data}})

for line in sys.stdin:
    msg = json.loads(line)
    method, key = msg["method"], msg["id"]
    params = msg["params"]
    record("calls", method)
    if method == "initialize":
        assert params["provider"] == "test" and params["model"] == "test-model"
        assert params["approvalRequests"] and params["capabilities"]["userQuestions"]
        assert Path(params["cwd"]).is_dir()
        name = "wrong" if mode == "wrong" else "deepseek-harness-sdk-runtime"
        send(id=key,result={"serverInfo":{"name":name,"version":"fixture"}})
    elif method == "session/resume":
        session = params["sessionId"]
        record("resume",session)
        event(session, 1, "устаревшее сообщение")
        if mode == "broken":
            send(id=key,error={"code":-32000,"message":"Missing session"})
        else:
            send(id=key,result={})
    elif method == "session/prompt":
        session = params["sessionId"]
        record("prompt",params)
        if mode == "reject":
            send(id=key,error={"code":-32602,"message":"Invalid params"})
            continue
        if mode == "hang":
            record("pid",os.getpid())
            time.sleep(60)
            continue
        if mode == "overflow":
            print("x" * (1024*1024+1),flush=True)
            continue
        seq = len((path / "prompt").read_text(encoding="utf8").splitlines())*10
        event("other",seq+1,"чужое сообщение")
        event(session,seq,"частичный ответ",True)
        event(session,seq+1,"Сосна.")
        event(session,seq+1,"повтор")
        for rpc, expected in [("approval/request",{"outcome":"rejected"}),("user-question/ask",{"cancelled":True})]:
            send(id="server-1",method=rpc,params={})
            ack=json.loads(sys.stdin.readline())
            assert ack=={"jsonrpc":"2.0","id":"server-1","result":expected}
        send(id=key,result={"messageId":"receipt"})
    elif method == "session/wait":
        send(id=key,result={})
    elif method == "shutdown":
        if mode=="slow-exit": time.sleep(.55)
        send(id=key,result={})
        if mode=="slow-exit": time.sleep(.55)
        record("exited",mode)
        break
