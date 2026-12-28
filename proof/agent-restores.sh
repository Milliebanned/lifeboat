#!/bin/bash
# An AI agent brings a lost server back. OLD runs the shop; NEW is an empty virtax server with lifeboat and its settings in
# /etc/lifeboat.env. OLD goes on running, so that what it had can be compared; the agent can only reach NEW.
#   agent-restores.sh OLD NEW
set -euo pipefail
B=${BOXD:-$HOME/.local/bin/boxd} OLD=$1 NEW=$2
on() { local at=$1; shift; "$B" machine exec "$at" -- timeout 100 bash -c ". ~/lifeboat/proof/rounds/common.sh; $*" < /dev/null; }
say() { echo "$(date -u +%T) $*"; }
say "the new server"; on "$NEW" 'vx machine list'
MEMORY=$(on "$OLD" memory); echo "in the app's memory on the old server: $MEMORY"
BEFORE=$(on "$OLD" 'X $(id db) -- psql -U postgres -Atc "select max(n) from orders"'); say "newest order before the last backup: $BEFORE"
say "the last backup of the old server"; "$B" machine exec "$OLD" -- sudo sh -c 'set -a; . /etc/lifeboat.env; lifeboat backup' < /dev/null 2>&1 | tail -3
D=$(mktemp -d); cat > "$D/mcp.json" <<J
{"mcpServers":{"lifeboat":{"command":"$B","args":["machine","exec","$NEW","--","sudo","sh","-c","set -a; . /etc/lifeboat.env; exec lifeboat mcp --allow-restore"]}}}
J
ASKED=${ASKED:-"My server died. You are connected to a new, empty one. Bring everything back, then tell me in a few short sentences what came back and what I lost."}
say "the agent is told: $ASKED"
(cd "$D" && claude -p "$ASKED" --mcp-config mcp.json --strict-mcp-config --tools "" --allowedTools "mcp__lifeboat" --model "${MODEL:-haiku}" --output-format stream-json --verbose < /dev/null) |
  while IFS= read -r line; do
    jq -r --arg t "$(date -u +%T)" 'if .type == "system" and .subtype == "init" then "\($t) model: \(.model); tools: \(.tools | join(", "))"
      elif .type == "assistant" then .message.content[] | if .type == "tool_use" then "\($t) AGENT USES \(.name) \(.input | tostring)" elif .type == "text" then "\($t) AGENT SAYS \(.text)" else empty end
      elif .type == "user" then .message.content[]? | select(.type == "tool_result") | "\($t) LIFEBOAT \(.content | if type == "array" then map(.text) | join("\n") else tostring end | split("\n") | if length > 14 then .[:2] + ["(\(length - 6) more lines)"] + .[-4:] else . end | join("\n    "))"
      else empty end' <<< "$line" 2>/dev/null || true
  done
rm -r "$D"
say "what runs on the new server"
on "$NEW" "vx machine list; code=0; look '$MEMORY' '$BEFORE'; "'echo "same memory: $same; orders: $count, newest $max, from before the backup still there: $kept, new ones coming: $went_on; gaps: $gaps; connection errors: $errors; website answers: $web"'
