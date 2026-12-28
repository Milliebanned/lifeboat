# What the round scripts share.
. ~/virtax-one/env.sh; mkdir -p ~/shop; cd ~/shop
export LIFEBOAT_STORE=$HOME/shop/backups LIFEBOAT_KEY=$HOME/shop/lifeboat.key
CPU=$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | xargs)
L(){ sudo --preserve-env=VIRTAX_API,VIRTAX_API_KEY,LIFEBOAT_STORE,LIFEBOAT_KEY env PATH="$PATH" timeout ${LIMIT:-300} lifeboat "$@"; }
X(){ timeout 15 vx machine exec "$@" 2>/dev/null; }
id(){ vx machine list --json | jq -r ".machines[]|select(.name==\"$1\").id" | head -1; }
gone(){ for i in $(seq 1 20); do vx machine stop --force $1 >/dev/null 2>&1; vx machine remove $1 >/dev/null 2>&1 && return; sleep 0.5; done; }
# Destroys all that is on the server: machines with their memory, disks, points, networks, ports and host names.
# Only the small helper disk stays, so that no round waits for a download.
wipe(){
  for h in $(vx host list --json | jq -r '.hosts[].id'); do vx host remove $h >/dev/null; done
  for p in $(vx port list --json | jq -r '.ports[].id'); do vx port release $p >/dev/null; done
  for m in $(vx machine list --json | jq -r '.machines[].id'); do gone $m & done; wait
  for p in $(vx point list --json | jq -r '.points[].id'); do vx point remove $p >/dev/null 2>&1; done
  for d in $(vx disk list --json | jq -r '.disks[]|select(.name!="lifeboat-helper").id'); do for i in $(seq 1 12); do vx disk remove $d >/dev/null 2>&1 && break; sleep 0.5; done; done
  for n in $(vx network list --json | jq -r '.networks[].id'); do vx network remove $n >/dev/null 2>&1; done
}
# How many things of the shop are on the server: 0 after a wipe.
here(){ echo $(( $(vx machine list --json | jq '.machines|length') + $(vx disk list --json | jq '[.disks[]|select(.name!="lifeboat-helper")]|length') + $(vx network list --json | jq '.networks|length') + $(vx port list --json | jq '.ports|length') + $(vx host list --json | jq '.hosts|length') )); }
helper(){ local h; vx disk list --json | jq -e '.disks[]|select(.name=="lifeboat-helper")' >/dev/null && return; h=$(vx disk from-image docker.io/library/busybox:1.37 --name lifeboat-helper --json | jq -r .id); timeout 90 vx disk wait $h >/dev/null; }
newest(){ X "$(id app)" -- tail -n 1 /ram/orders; }
memory(){ X "$(id app)" -- cat /ram/status | sed -E 's/ last=[0-9]*//'; }
# Looks whether the shop went on from the backup. Sets the variables that `line` writes.
look(){ # the shop's memory, and the newest order just before and just after the backup
  A=$(id app); D=$(id db); W=$(id web); same=false; [ -n "$1" ] && [ "$(memory)" = "$1" ] && same=true
  local first last; first=$(X $D -- psql -U postgres -Atc 'select max(n) from orders'); sleep 1.5
  last=$(X $D -- psql -U postgres -Atc 'select count(*), max(n), (select count(*) from held) from orders'); IFS='|' read -r count max held <<< "$last"
  errors=$(X $A -- sh -c 'wc -l < /ram/orders.err'); gaps=$(X $A -- sh -c 'cp /ram/orders /ram/o; awk "NR!=\$1{b++} END{print b+0}" /ram/o; rm /ram/o')
  went_on=false; [ "${first:-0}" -gt 0 ] && [ "${max:-0}" -gt "$first" ] && went_on=true
  # The newest order must be at least the one from before the backup: what was sold is not forgotten.
  kept=false; [ -n "${first:-}" ] && [ "$first" -ge "$2" ] && kept=true
  web=false; for i in 1 2 3; do X $W -- wget -qO- -T 3 http://127.0.0.1/ | grep -q "$(cut -d' ' -f1 <<< "$1")" && { web=true; break; }; sleep 0.4; done
  good=false; [ "$code" = 0 ] && $same && $went_on && $kept && $web && [ "$count" = "$max" ] && [ "$gaps" = 0 ] && [ "$errors" = 0 ] && [ "$held" = 0 ] && good=true; return 0
}
line(){ # more fields, as JSON, first
  jq -cn --argjson more "$1" --arg cpu "$CPU" --arg backup "$B" --arg s "$seconds" --arg c "$code" --argjson before "${2:-0}" --argjson after "${3:-0}" \
   --argjson good $good --argjson same $same --argjson on $went_on --argjson kept $kept --argjson web $web --arg count "$count" --arg max "$max" --arg gaps "$gaps" --arg errors "$errors" --arg held "$held" --rawfile told restore.log \
   '$more + {good:$good, backup:$backup, exit:($c|tonumber), seconds:($s|tonumber), same_memory:$same, orders_go_on:$on, orders_at_backup:[$before,$after], nothing_sold_is_lost:$kept, orders:($max|tonumber? // null), orders_counted:($count|tonumber? // null), gaps:($gaps|tonumber? // null), connection_errors:($errors|tonumber? // null), open_purchase_unseen:($held=="0"), web_answers:$web, processor:$cpu} + (if $good then {} else {told:($told[-1500:])} end)'
}
bring(){ local t0; t0=$(date +%s.%N); L restore "$@" $B > restore.log 2>&1; code=$?; seconds=$(date +%s.%N | awk -v a=$t0 '{printf "%.1f",$1-a}'); }
