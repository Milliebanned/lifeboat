#!/bin/bash
# The first half of a move to another server: a shop is backed up while it sells, and only the backup leaves the server.
here_dir=$(cd "$(dirname "$0")" && pwd); . "$here_dir/common.sh"; OUT=$1; mkdir -p $OUT
bash "$here_dir/../shop.sh" >/dev/null; L init >/dev/null 2>&1 || true
for i in $(seq 1 60); do [ "$(newest || echo 0)" -gt 200 ] 2>/dev/null && break; sleep 0.5; done
M=$(memory); before=$(newest); L backup | tee backup.log; after=$(newest); L verify | tail -1
B=$(grep -oE '^[0-9]{12}-[0-9]{3}-[0-9a-f]{8}$' backup.log | tail -1)
jq -cn --arg m "$M" --arg b "$B" --arg c "$CPU" --argjson before $before --argjson after $after '{memory:$m,backup:$b,before:$before,after:$after,processor:$c}' > $OUT/shop.json
sudo tar -C ~/shop -cf $OUT/boat.tar backups lifeboat.key; sudo chown $USER $OUT/boat.tar; ls -la $OUT
