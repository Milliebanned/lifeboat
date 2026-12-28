#!/bin/bash
# The whole shop (web -> app -> Postgres) is lost and brought back, again and again, from five backups taken while it took
# orders. Each round: an emptied cluster, `lifeboat restore`, checks, everything removed. One line of JSON for each round,
# good or bad. The disk lifeboat-helper is made once beforehand and stays, so nothing is downloaded. `moments` says for each backup which order was the newest just before and just after it.
cd ~/shop; . ~/virtax-one/env.sh
L(){ sudo --preserve-env=VIRTAX_API,VIRTAX_API_KEY env PATH="$PATH" LIFEBOAT_STORE=$HOME/shop/backups LIFEBOAT_KEY=$HOME/shop/lifeboat.key lifeboat "$@"; }
gone(){ for i in $(seq 1 12); do vx machine stop --force $1 >/dev/null 2>&1; vx machine remove $1 >/dev/null 2>&1 && return; sleep 0.5; done; }
wipe(){ for h in $(vx host list --json | jq -r '.hosts[].id'); do vx host remove $h >/dev/null; done; for p in $(vx port list --json | jq -r '.ports[].id'); do vx port release $p >/dev/null; done; for M in $(vx machine list --json | jq -r '.machines[].id'); do gone $M & done; wait; for d in $(vx disk list --json | jq -r '.disks[]|select(.name!="lifeboat-helper").id'); do for i in 1 2 3 4 5 6 7 8; do vx disk remove $d >/dev/null 2>&1 && break; sleep 0.5; done; done; for n in $(vx network list --json | jq -r '.networks[].id'); do vx network remove $n >/dev/null 2>&1; done; }
left(){ echo "here: machines $(vx machine list --json | jq '.machines|length') disks $(vx disk list --json | jq '.disks|length') networks $(vx network list --json | jq '.networks|length') ports $(vx port list --json | jq '.ports|length') hosts $(vx host list --json | jq '.hosts|length') folders $(sudo ls /var/lib/lifeboat | wc -l)"; }
S=2ccbb006d1f5c90decd3d3df; BOOT=e8d4b6f5-e25e-4c10-8c19-b5de8f701c8d
X(){ timeout 15 vx machine exec "$@" 2>/dev/null; }
rm -f srounds.jsonl
for r in $(seq 1 20); do
 wipe; read -r name before after _ < <(sed -n "$(( (r-1)%5+1 ))p" moments)
 t0=$(date +%s.%N); L restore $name > rr.log 2>&1; code=$?; t1=$(date +%s.%N)
 id(){ grep -E "^mch_[0-9a-f]+  $1," rr.log | cut -d' ' -f1; }; A=$(id app); D=$(id db); W=$(id web)
 st=$(X $A -- cat /ram/status); same=false; [[ $st == *$S* && $st == *$BOOT* ]] && same=true
 n1=$(X $D -- psql -U postgres -Atc 'select max(n) from orders'); sleep 2
 db=$(X $D -- psql -U postgres -Atc 'select count(*), max(n), coalesce((select count(*) from held),0) from orders'); IFS='|' read -r count max held <<< "$db"
 broken=$(X $A -- sh -c 'cat /ram/orders.err | wc -l'); gaps=$(X $A -- sh -c 'cp /ram/orders /ram/o; awk "NR!=\$1{b++} END{print b+0}" /ram/o')
 fin=$(X $A -- sh -c 'touch /ram/finish; sleep 1; cat /ram/held'); web=$(X $W -- sh -c 'wget -qO- http://127.0.0.1/ >/dev/null; sleep 0.5; wget -qO- http://127.0.0.1/' | grep -c $S)
 cap=true; for m in $A $D $W; do P=$(vx machine capture $m --json | jq -r .id); timeout 20 vx point wait $P >/dev/null 2>&1 || cap=false; vx point remove $P >/dev/null 2>&1; done
 echo "{\"round\":$r,\"backup\":\"$name\",\"exit\":$code,\"seconds\":$(echo "$t1 $t0" | awk '{printf "%.1f",$1-$2}'),\"same_memory\":$same,\"orders_at_backup\":[$before,$after],\"orders_soon_after\":${n1:-null},\"orders_later\":${max:-null},\"orders_counted\":${count:-null},\"gaps\":${gaps:-null},\"connection_errors\":${broken:-null},\"open_purchase_unseen\":$([ "$held" = 0 ] && echo true || echo false),\"open_purchase_finished\":$([[ $fin == *"finished: reserved"* ]] && echo true || echo false),\"web_answers\":$([ "$web" = 1 ] && echo true || echo false),\"captured_again\":$cap,\"from\":$t1,\"to\":$(date +%s.%N)}" >> srounds.jsonl
done; wipe; echo done >> srounds.jsonl
