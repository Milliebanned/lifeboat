#!/bin/bash
# The test of losing a real server, from a third computer. Both servers are machines at boxd with virtax and lifeboat set
# up, and with ~/r2/env, which names the bucket and the key.
#   lose-a-server.sh before OLD NEW   the last backup of OLD, which NEW then reads back whole. Writes ~/lost-server
#   (now OLD is deleted, by hand)
#   lose-a-server.sh after NEW        brings everything back on NEW and looks at it
set -euo pipefail
B=${BOXD:-$HOME/.local/bin/boxd}
on() {
  local at=$1; shift
  "$B" machine exec "$at" -- timeout 110 bash -c \
    ". ~/lifeboat/proof/rounds/common.sh; . ~/r2/env; l() { sudo -E env PATH=\$PATH lifeboat \"\$@\" 2>&1; }; $*" < /dev/null
}
say() { echo "$(date -u +%T) $*"; }
# How many orders are in the database, the newest number, and how much of an unfinished purchase others can see.
ORDERS='X $(id db) -- psql -U postgres -Atc "select count(*), max(n), (select count(*) from held) from orders"'

case $1 in
before)
  OLD=$2 NEW=$3
  say "the old server"; on "$OLD" 'vx machine list'
  MEMORY=$(on "$OLD" 'memory'); echo "in the app's memory: $MEMORY"
  say "the new server"; on "$NEW" 'vx machine list; test "$(vx machine list --json | jq ".machines|length")" = 0'
  BEFORE=$(on "$OLD" "$ORDERS"); say "orders just before the last backup: $BEFORE"
  say "the last backup"; on "$OLD" 'l backup | grep -E "whole|server is|rror"'
  say "orders just after it: $(on "$OLD" "$ORDERS")"
  NAMES=$(on "$NEW" 'l list' | grep -oE '^ *[0-9]{12}-[0-9]{3}-[0-9a-f]+  (db|app|web) ' | sort | tail -3 | awk '{print $1}')
  [ "$(wc -w <<< "$NAMES")" -eq 3 ]
  say "the new server reads all of it back"
  all=; for n in $NAMES; do on "$NEW" "l verify $n" & all="$all $!"; done; for j in $all; do wait "$j"; done
  printf '%s\n%s\n' "$MEMORY" "$(cut -d'|' -f2 <<< "$BEFORE")" > ~/lost-server
  say "every check passed: the old server may be deleted now" ;;
after)
  NEW=$2; { read -r MEMORY; read -r NEWEST; } < ~/lost-server
  T=$(date +%s); say "bringing everything back on $NEW"; on "$NEW" 'l restore'
  say "back after $(($(date +%s) - T)) s"
  on "$NEW" "vx machine list; code=0; look '$MEMORY' '$NEWEST'; "'echo "same memory: $same; orders: $count, newest $max, from before the backup still there: $kept, new ones coming: $went_on; gaps: $gaps; connection errors: $errors; rows of the once unfinished purchase: $held; website answers: $web"' ;;
esac
