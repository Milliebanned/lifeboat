#!/bin/bash
# The second half: another server, which never saw the shops, has only the backups and their keys. (The keys are made for this
# test. A real key is never kept beside the backups.) It brings back each shop, one after another, and says how it went:
#   went on      the shop goes on where it was, with its memory and its open connection
#   refused      this processor cannot take the machines' memory. Lifeboat must say so and leave nothing behind; then the shop
#                must come back with --or-fresh: started from its disks, with every order that was sold before the backup
#   BAD          anything else
here_dir=$(cd "$(dirname "$0")" && pwd); . "$here_dir/common.sh"; IN=$1; N=$2; OUT=$3; mkdir -p $OUT; helper; : > $OUT/arrive-$N.jsonl
for boat in $IN/*/; do
  g(){ jq -r .$1 $boat/shop.json; }; from=$(basename $boat); B=$(g backup)
  wipe; sudo rm -rf ~/shop/backups ~/shop/lifeboat.key*; tar -C ~/shop -xf $boat/boat.tar
  left=$(here); bring; look "$(g memory)" "$(g before)"; how=BAD; more='{}'
  if $good && [ "$left" = 0 ]; then
    A=$(id app); X $A -- touch /ram/finish; sleep 1.5; fin=$(X $A -- cat /ram/held); ok=false; [[ $fin == *"finished: reserved"* ]] && ok=true
    $ok && how="went on"; more="{\"open_purchase_finished\":$ok}"
  elif [ "$code" != 0 ] && [ "$(grep -c 'NOT RESTORED .*processor lacks features' restore.log)" = 3 ] && [ "$(here)" = 0 ]; then
    first=$seconds; why=$(grep -m1 -oE 'processor [0-9]+: .*\)' restore.log); bring --or-fresh; D=$(id db)
    for i in $(seq 1 30); do all=$(X $D -- psql -U postgres -Atc 'select count(*), max(n) from orders') && [ -n "$all" ] && break; sleep 1; done
    IFS='|' read -r c m <<< "$all"; said=$(grep -c 'STARTED FRESH' restore.log)
    [ "$code" = 0 ] && [ "$said" = 3 ] && [ -n "$c" ] && [ "$c" = "$m" ] && [ "$m" -ge "$(g before)" ] && how=refused
    more=$(jq -cn --arg w "$why" --arg f "$first" --arg s "$seconds" --arg c "$c" --arg m "$m" --argjson code $code '{refused_because:$w, refused_after_seconds:($f|tonumber), or_fresh:{exit:$code, seconds:($s|tonumber), orders_counted:($c|tonumber? // null), newest_order:($m|tonumber? // null)}}')
    # What `line` writes is of the first try.
    code=1; seconds=$first
  fi
  line "$(jq -cn --argjson n $N --arg from "$from" --arg how "$how" --arg f "$(g processor)" --argjson l $left --argjson more "$more" '{new_server:$n, shop:$from, how:$how, processor_before:$f, on_it_before:$l} + $more')" "$(g before)" "$(g after)" >> $OUT/arrive-$N.jsonl
  tail -1 $OUT/arrive-$N.jsonl | jq -r '"\(.shop), from \(.processor_before) to \(.processor): \(.how), \(.seconds) s"'
  [ "$how" != BAD ] || { cat restore.log; cp restore.log $OUT/bad-$N-$from.restore.log; sudo journalctl -u 'virtax-*' --since '-5 min' --no-pager -o short-iso | tail -400 > $OUT/bad-$N-$from.virtax.log; }
done
