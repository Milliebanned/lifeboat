#!/bin/bash
# One shop lives through ROUNDS disasters on one server. Each round: the shop, taking orders, is backed up; everything on the
# server is destroyed; `lifeboat restore` brings it back; it is checked; and the next round backs up what came back.
# So the database connection opened before round 1 has to live through all of them. One line of JSON for each round, good or
# bad. After a bad round the newest backup that came back well is brought back, and the rounds go on.
here_dir=$(cd "$(dirname "$0")" && pwd); . "$here_dir/common.sh"; ROUNDS=${1:-5}; RUNNER=${2:-0}; OUT=${3:-$HOME/out}; mkdir -p $OUT; R=$OUT/rounds-$RUNNER.jsonl; : > $R
bash "$here_dir/../shop.sh" >/dev/null; helper; L init >/dev/null 2>&1 || true
for i in $(seq 1 60); do [ "$(newest || echo 0)" -gt 20 ] 2>/dev/null && break; sleep 0.5; done
# A fourth machine, which its owner switched off. It notes each time it is started, so none may go unseen.
KD=$(vx disk copy $(vx disk list --json | jq -r '.disks[]|select(.name=="lifeboat-helper").id') --name archive-boot --json | jq -r .id)
KX=$(vx disk create 1G --name archive-data --json | jq -r .id); timeout 60 vx disk wait $KD >/dev/null; timeout 60 vx disk wait $KX >/dev/null
K=$(vx machine create $KD --name archive --memory 256M --block data=$KX:/data --label part=archive --command sh --json -- -c 'echo started >> /data/starts; sync; exec sleep 86400' | jq -r .id)
for i in $(seq 1 40); do X $K -- sh -c 'dd if=/dev/urandom of=/data/files bs=1M count=20 2>/dev/null; sync; sha256sum /data/files' > archive.sum; [ -s archive.sum ] && break; sleep 0.5; done
timeout 30 vx machine stop --wait $K >/dev/null; [ "$(vx machine get $K --json | jq -r .phase)" = stopped ] || { echo "the archive is not switched off"; exit 1; }
M=$(memory); echo "the shop runs, and has sold $(newest)"; kept_backup=
for r in $(seq 1 $ROUNDS); do
  before=$(newest); L backup > backup.log 2>&1; bcode=$?; after=$(newest); B=$(grep -oE '^[0-9]{12}-[0-9]{3}-[0-9a-f]{8}$' backup.log | tail -1)
  paused=$(grep -oE 'paused for [0-9.]+' backup.log | cut -d' ' -f3); took=$(grep -oE 'backed up in [0-9.]+' backup.log | cut -d' ' -f4)
  wipe; left=$(here); bring; look "$M" "${before:-0}"
  [ "$bcode" = 0 ] && [ "$left" = 0 ] || good=false
  off=$(vx machine get "$(id archive)" --json | jq -r .phase); [ "$off" = stopped ] && [ "$(grep -c 'archive.*switched off, as it was' restore.log)" = 1 ] || good=false
  line "{\"runner\":$RUNNER,\"round\":$r,\"backup_exit\":$bcode,\"backup_seconds\":${took:-null},\"paused_seconds\":${paused:-null},\"left_after_the_wipe\":$left,\"switched_off_machine_is\":\"$off\"}" "$before" "$after" >> $R
  tail -1 $R | jq -r '"round \(.round): \(if .good then "good" else "BAD" end), \(.seconds) s, orders \(.orders)"'
  if $good; then kept_backup=$B; bpre=$before
  else cp restore.log $OUT/bad-$RUNNER-$r.restore.log; cp backup.log $OUT/bad-$RUNNER-$r.backup.log; sudo journalctl -u 'virtax-*' --since '-3 min' --no-pager -o short-iso | tail -400 > $OUT/bad-$RUNNER-$r.virtax.log
    [ -n "$kept_backup" ] || { echo "no backup came back well yet: ending"; break; }
    wipe; B=$kept_backup; bring; look "$M" "$bpre"; $good || { echo "the last good backup does not come back either: ending"; break; }; fi
done
# The purchase begun before round 1 and never finished is finished now.
A=$(id app); X $A -- touch /ram/finish; sleep 1.5; fin=$(X $A -- cat /ram/held); ok=false; [[ $fin == *"finished: reserved"* ]] && ok=true
# The archive is switched on now: for the second time in its life, after all those rounds, and with the files it had.
K=$(id archive); vx machine start --wait $K >/dev/null; for i in $(seq 1 40); do n=$(X $K -- cat /data/starts | wc -l); [ "$n" -gt 0 ] && break; sleep 0.5; done
files=false; [ -s archive.sum ] && [ "$(X $K -- sha256sum /data/files)" = "$(cat archive.sum)" ] && files=true
# The same machines backed up six times, seconds apart: how long do they stand still when little was written in between?
row=$(for i in 1 2 3 4 5 6; do L backup 2>&1 | grep -oE 'paused for [0-9.]+' | cut -d' ' -f3; sleep 5; done | jq -cs .)
jq -cn --argjson row "${row:-[]}" --argjson files $files --argjson starts "${n:-0}" --argjson r $RUNNER --argjson ok $ok --arg o "$(newest)" --arg mb "$(sudo du -sm backups | cut -f1)" '{runner:$r, purchase_open_since_before_round_1_finished:$ok, orders_in_all:($o|tonumber? // null), store_mb:($mb|tonumber), switched_off_machine:{started_in_all:$starts, files_are_the_same:$files}, paused_seconds_in_backups_right_after_one_another:$row}' | tee $OUT/end-$RUNNER.json
