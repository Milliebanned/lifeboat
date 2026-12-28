#!/bin/bash
# Each round: an empty cluster, one restore, checks, everything removed again. One line of JSON for each round, good or bad.
cd ~/lbtest; . ./as.sh
wipe(){ for P in $(vx point list --json | jq -r '.points[].id'); do vx point remove $P >/dev/null 2>&1; done; for M in $(vx machine list --json | jq -r '.machines[].id'); do for i in 1 2 3 4 5 6 7 8; do vx machine stop --force $M >/dev/null 2>&1; vx machine remove $M >/dev/null 2>&1 && break; sleep 1; done; done; sleep 1; for d in $(vx disk list --json | jq -r '.disks[].id'); do for i in 1 2 3 4 5; do vx disk remove $d >/dev/null 2>&1 && break; sleep 1; done; done; for n in $(vx network list --json | jq -r '.networks[].id'); do vx network remove $n >/dev/null 2>&1; done; }
X(){ timeout 15 vx machine exec $M -- "$@" 2>/dev/null; }
wipe; rm -f rounds.jsonl
for r in $(seq 1 20); do
 [ $((r%2)) = 0 ] && { N=bank; S=fd3f7a2e5989a76f1bc1fca0; T=truth2.txt; } || { N=shop; S=964e7274f65e371a1afc1d26; T=<(head -1 truth.txt); }
 t0=$(date +%s.%N); lb restore $N > rr.log 2>&1; t1=$(date +%s.%N); M=$(grep -o '^mch_[0-9a-f]*' rr.log)
 mem=false; blob=false; ord=null; cap=false; up=false
 if [ -n "$M" ]; then
  a=$(X cat /ram/status); sleep 0.5; b=$(X cat /ram/status); [[ $a == *$S* && $b == *$S* ]] && mem=true; [ "$a" != "$b" ] && up=true
  h=$(X sha256sum /ram/blob); [ $N = bank ] && want=$(cat truth2.txt) || want=$(head -1 truth.txt); [ "$h" = "$want" ] && blob=true
  [ $N = bank ] && ord=$(X sh -c 'cp /data/orders /ram/o; awk "NR!=\$1{b++} END{print b+0}" /ram/o')
  P=$(vx machine capture $M --json | jq -r .id); timeout 20 vx point wait $P >/dev/null 2>&1 && cap=true
 fi
 echo "{\"round\":$r,\"machine\":\"$N\",\"seconds\":$(echo "$t1 $t0" | awk '{printf "%.1f",$1-$2}'),\"same_memory\":$mem,\"runs_on\":$up,\"ram_file_same\":$blob,\"orders_wrong\":${ord:-\"?\"},\"captured_again\":$cap,\"error\":$(grep -v '^ ' rr.log | grep -i error | head -1 | jq -Rs .)}" >> rounds.jsonl
 wipe
done; echo done >> rounds.jsonl
