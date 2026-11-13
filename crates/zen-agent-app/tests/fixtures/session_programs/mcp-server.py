#!/usr/local/bin/python3
import json, os, sys, time
from pathlib import Path

initialized = False
count = 0
for line in sys.stdin:
    request = json.loads(line)
    method = request.get("method")
    if method == "notifications/initialized":
        initialized = True
        continue
    if "id" not in request:
        continue
    if method == "initialize":
        result = {"protocolVersion":"2024-11-05", "capabilities":{"tools":{}}, "serverInfo":{"name":"session-fixture","version":"1"}}
    elif method == "ping":
        result = {}
    elif method == "tools/list" and initialized:
        result = {"tools":[{"name":"probe","description":"Session identity", "inputSchema":{"type":"object"}, "annotations":{"readOnlyHint":True}}]}
    elif method == "tools/call" and initialized:
        if request["params"]["arguments"].get("hang"):
            Path("outputs/mcp-started").write_text(str(os.getpid()))
            if os.fork() == 0:
                time.sleep(20)
                Path("outputs/mcp-late").write_text("orphan")
                os._exit(0)
            while True:
                time.sleep(1)
        count += 1
        result = {"content":[{"type":"text","text":json.dumps({"uid":os.getuid(),"cwd":os.getcwd(),"count":count})}]}
    else:
        print(json.dumps({"jsonrpc":"2.0","id":request["id"],"error":{"code":-32601,"message":"unsupported"}}),flush=True)
        continue
    print(json.dumps({"jsonrpc":"2.0","id":request["id"],"result":result}),flush=True)
