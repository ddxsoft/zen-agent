import json, os, sys
args = json.loads(sys.stdin.readline())
print(json.dumps({"uid": os.getuid(), "cwd": os.getcwd(), "input": args}))
