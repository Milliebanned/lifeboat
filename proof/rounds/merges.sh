#!/bin/bash
# merges.sh BACKUPS OUT: virtax merges the layers of a machine's memory once there are eight, and writes all of it again.
# Backs up a machine with 2 GB of random bytes in memory, and a small one beside it, over and over, each time into a new store,
# so that none counts as made right after another. Writes down how long the machines stood still, with virtax's merges between.
here_dir=$(cd "$(dirname "$0")" && pwd); . "$here_dir/common.sh"; N=$1; OUT=$2; mkdir -p "$OUT"; helper
D=$(vx disk from-image docker.io/library/busybox:1.37 --name merges --json | jq -r .id); timeout 90 vx disk wait "$D" >/dev/null
C=$(vx disk copy "$D" --name merges-small --json | jq -r .id); timeout 90 vx disk wait "$C" >/dev/null
S='mkdir -p /m; mount -t tmpfs -o size=2200m none /m; n=0; while :; do n=$((n+1)); echo $n > /m/n; dd if=/dev/urandom of=/m/some bs=1M count=8 2>/dev/null; sleep 0.2; done'
M=$(vx machine create "$D" --name large --cpus 2 --memory 3G --command sh --json -- -c "$S" | jq -r .id)
vx machine create "$C" --name small --memory 128M --command sh -- -c "${S/2200m/20m}" >/dev/null; sleep 4
timeout 200 vx machine exec "$M" -- dd if=/dev/urandom of=/m/fill bs=1M count=2048 2>/dev/null
began=$(date '+%F %T'); : > "$OUT/merges.txt"
for i in $(seq 1 "$N"); do
  export LIFEBOAT_STORE=$HOME/shop/m$i; L init >/dev/null 2>&1; L backup 2>&1 | grep -E 'server is backed|rror|aused by' | tee -a "$OUT/merges.txt"; sudo rm -rf "$LIFEBOAT_STORE"
done
merges=$(sudo journalctl -u virtax-worker --since "$began" --no-pager -o cat | grep -c 'memory are merged into one')
most=$(grep -oE 'paused for [0-9.]+' "$OUT/merges.txt" | awk '$3>m{m=$3} END{print m+0}')
done_=$(grep -c 'server is backed' "$OUT/merges.txt"); echo "$done_ of $N backups, $merges merges meanwhile, paused for $most s at most" | tee -a "$OUT/merges.txt"
wipe
[ "$done_" = "$N" ] && [ "$merges" -ge 2 ] && awk -v m="$most" 'BEGIN{exit !(m < 1.5)}'
