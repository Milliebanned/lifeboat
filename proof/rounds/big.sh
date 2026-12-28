#!/bin/bash
# One large machine: MEM GiB of memory, of which FILL GiB hold random bytes that do not compress, and as much again on its disk.
# It is backed up while it counts, destroyed and brought back, and every one of those bytes is compared by SHA-256.
here_dir=$(cd "$(dirname "$0")" && pwd); . "$here_dir/common.sh"; LIMIT=1500; MEM=$1; FILL=$2; OUT=$3; mkdir -p $OUT; helper; L init >/dev/null 2>&1 || true
D=$(vx disk from-image docker.io/library/busybox:1.37 --name big-boot --json | jq -r .id); timeout 90 vx disk wait $D >/dev/null
E=$(vx disk create $((FILL+2))G --name big-data --json | jq -r .id); timeout 90 vx disk wait $E >/dev/null
S='mkdir -p /mnt; mount -t tmpfs -o size='$((FILL*1024+64))'m none /mnt; n=0; while :; do n=$((n+1)); echo $n > /mnt/n.new; mv /mnt/n.new /mnt/n; sleep 0.1; done'
M=$(vx machine create $D --name big --cpus 2 --memory ${MEM}G --block data=$E:/data --command sh --json -- -c "$S" | jq -r .id)
for i in $(seq 1 40); do X $M -- test -s /mnt/n && break; sleep 0.5; done
long(){ timeout 900 vx machine exec "$@"; }
long $M -- sh -c "dd if=/dev/urandom of=/mnt/fill bs=1M count=$((FILL*1024)) 2>/dev/null & dd if=/dev/urandom of=/data/fill bs=1M count=$((FILL*1024)) 2>/dev/null; wait; sync"
sums(){ long $1 -- sh -c 'sha256sum /mnt/fill & sha256sum /data/fill; wait' | sort -k2 | cut -c1-64 | xargs; }
was=$(sums $M); n0=$(X $M -- cat /mnt/n); boot=$(X $M -- cat /proc/sys/kernel/random/boot_id)
t0=$(date +%s.%N); L backup > backup.log 2>&1; bcode=$?; t1=$(date +%s.%N); n1=$(X $M -- cat /mnt/n)
B=$(grep -oE '^[0-9]{12}-[0-9]{3}-[0-9a-f]{8}$' backup.log | tail -1); paused=$(grep -oE 'paused for [0-9.]+' backup.log | cut -d' ' -f3)
L backup > second.log 2>&1; again=$(grep -oE 'backed up in [0-9.]+' second.log | cut -d' ' -f4)
wipe; left=$(here); bring; M=$(id big); n2=$(X $M -- cat /mnt/n); is=$(sums $M); echo "$was / $is"; boot2=$(X $M -- cat /proc/sys/kernel/random/boot_id)
jq -cn --arg cpu "$CPU" --argjson mem $MEM --argjson fill $FILL --argjson bc $bcode --argjson c $code --arg bs "$(awk -v a=$t0 -v b=$t1 'BEGIN{printf "%.1f",b-a}')" --arg s "$seconds" --arg p "$paused" --arg again "$again" --arg was "$was" --arg is "$is" --arg n0 "$n0" --arg n1 "$n1" --arg n2 "$n2" --arg b0 "$boot" --arg b1 "$boot2" --arg mb "$(sudo du -sm backups | cut -f1)" --argjson left $left --rawfile told restore.log \
 '{memory_gib:$mem, random_gib_in_memory:$fill, random_gib_on_disk:$fill, backup_exit:$bc, backup_seconds:($bs|tonumber), paused_seconds:($p|tonumber? // null), second_backup_seconds:($again|tonumber? // null), store_mb:($mb|tonumber), left_after_the_wipe:$left, exit:$c, restore_seconds:($s|tonumber), all_bytes_same:($was==$is and ($was|length)==129), went_on:($b0==$b1 and ($n2|tonumber? // 0) >= ($n0|tonumber)), count_at_backup:[$n0,$n1], count_after:$n2, processor:$cpu} | . + {good:(.exit==0 and .backup_exit==0 and .left_after_the_wipe==0 and .all_bytes_same and .went_on)} | if .good then . else .+{told:$told[-1500:]} end' | tee $OUT/big-$MEM.json
