#!/bin/bash
# One shop lives through ROUNDS disasters on one server. Each round: the shop, taking orders, is backed up; everything on the
# server is destroyed; `lifeboat restore` brings it back; it is checked; and the next round backs up what came back.
# So the database connection opened before round 1 has to live through all of them. One line of JSON for each round, good or
# bad. After a bad round the newest backup that came back well is brought back, and the rounds go on.
here_dir=$(cd "$(dirname "$0")" && pwd); . "$here_dir/common.sh"; ROUNDS=${1:-5}; RUNNER=${2:-0}; OUT=${3:-$HOME/out}; mkdir -p $OUT; R=$OUT/rounds-$RUNNER.jsonl; : > $R
bash "$here_dir/../shop.sh" >/dev/null; helper; L init >/dev/null 2>&1 || true
for i in $(seq 1 60); do [ "$(newest || echo 0)" -gt 20 ] 2>/dev/null && break; sleep 0.5; done
M=$(memory); echo "the shop runs, and has sold $(newest)"; kept_backup=
for r in $(seq 1 $ROUNDS); do
  before=$(newest); L backup > backup.log 2>&1; bcode=$?; after=$(newest); B=$(grep -oE '^[0-9]{12}-[0-9]{3}-[0-9a-f]{8}$' backup.log | tail -1)
  paused=$(grep -oE 'paused for [0-9.]+' backup.log | cut -d' ' -f3); took=$(grep -oE 'backed up in [0-9.]+' backup.log | cut -d' ' -f4)
  wipe; left=$(here); bring; look "$M" "${before:-0}"
  [ "$bcode" = 0 ] && [ "$left" = 0 ] || good=false
  line "{\"runner\":$RUNNER,\"round\":$r,\"backup_exit\":$bcode,\"backup_seconds\":${took:-null},\"paused_seconds\":${paused:-null},\"left_after_the_wipe\":$left}" "$before" "$after" >> $R
  tail -1 $R | jq -r '"round \(.round): \(if .good then "good" else "BAD" end), \(.seconds) s, orders \(.orders)"'
  if $good; then kept_backup=$B; bpre=$before
  else cp restore.log $OUT/bad-$RUNNER-$r.restore.log; cp backup.log $OUT/bad-$RUNNER-$r.backup.log; sudo journalctl -u 'virtax-*' --since '-3 min' --no-pager -o short-iso | tail -400 > $OUT/bad-$RUNNER-$r.virtax.log
    [ -n "$kept_backup" ] || { echo "no backup came back well yet: ending"; break; }
    wipe; B=$kept_backup; bring; look "$M" "$bpre"; $good || { echo "the last good backup does not come back either: ending"; break; }; fi
done
# The purchase begun before round 1 and never finished is finished now.
A=$(id app); X $A -- touch /ram/finish; sleep 1.5; fin=$(X $A -- cat /ram/held); ok=false; [[ $fin == *"finished: reserved"* ]] && ok=true
jq -cn --argjson r $RUNNER --argjson ok $ok --arg o "$(newest)" --arg mb "$(sudo du -sm backups | cut -f1)" '{runner:$r, purchase_open_since_before_round_1_finished:$ok, orders_in_all:($o|tonumber? // null), store_mb:($mb|tonumber)}' | tee $OUT/end-$RUNNER.json
