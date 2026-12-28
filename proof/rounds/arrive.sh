#!/bin/bash
# The second half: another server, which never saw the shop, has only the backup and the key. (The key is one made for this
# test. A real key is never kept beside the backups.)
here_dir=$(cd "$(dirname "$0")" && pwd); . "$here_dir/common.sh"; IN=$1; N=$2; OUT=$3; mkdir -p $OUT
tar -C ~/shop -xf $IN/boat.tar; g(){ jq -r .$1 $IN/shop.json; }; B=$(g backup)
left=$(here); bring; look "$(g memory)" "$(g before)"; [ "$left" = 0 ] || good=false
A=$(id app); X $A -- touch /ram/finish; sleep 1.5; fin=$(X $A -- cat /ram/held); ok=false; [[ $fin == *"finished: reserved"* ]] && ok=true
line "$(jq -cn --argjson n $N --argjson l $left --argjson ok $ok --arg f "$(g processor)" '{new_server:$n, on_it_before:$l, open_purchase_finished:$ok, processor_before:$f}')" "$(g before)" "$(g after)" | tee $OUT/arrive-$N.jsonl
$good || { cat restore.log; sudo journalctl -u 'virtax-*' --since '-5 min' --no-pager -o short-iso | tail -400 > $OUT/bad-arrive-$N.virtax.log; }
