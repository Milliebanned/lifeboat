#!/usr/bin/env python3
"""Prints the README's own block of code that has a text in it: readme.py TEXT. With --agent COMMAND..., asks Lifeboat's tools
as an AI agent does: every line of standard input is a tool's name and its arguments as JSON."""
import json, pathlib, re, subprocess, sys

if sys.argv[1] != "--agent":
    text = (pathlib.Path(__file__).parents[2] / "README.md").read_text()
    blocks = [b for b in re.findall(r"^```\w+\n(.*?)^```$", text, re.S | re.M) if sys.argv[1] in b]
    assert blocks, f"the README has no block with {sys.argv[1]}"
    sys.exit(print(blocks[0], end=""))

server = subprocess.Popen(sys.argv[2:], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
number = 0
def ask(method, **params):
    global number
    number += 1
    server.stdin.write(json.dumps({"jsonrpc": "2.0", "id": number, "method": method, "params": params}) + "\n")
    server.stdin.flush()
    while True:
        line = server.stdout.readline()
        assert line, "Lifeboat closed the connection"
        said = json.loads(line)
        if said.get("id") == number:
            assert "error" not in said, said
            return said["result"]
ask("initialize", protocolVersion="2025-06-18", capabilities={}, clientInfo={"name": "test", "version": "1"})
server.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
print("tools:", *sorted(tool["name"] for tool in ask("tools/list")["tools"]))
for line in sys.stdin:
    name, _, arguments = line.strip().partition(" ")
    said = ask("tools/call", name=name, arguments=json.loads(arguments or "{}"))
    print(f"--- {line.strip()}", *(part["text"] for part in said["content"]), sep="\n")
    assert not said.get("isError"), f"{name} failed"
server.stdin.close()
assert server.wait(20) == 0
