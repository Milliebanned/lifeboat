#!/bin/bash
# Where the time goes while machines stand still.
here_dir=$(cd "$(dirname "$0")" && pwd); . "$here_dir/common.sh"; OUT=$1; T=$OUT/times.txt; : > $T
now(){ date +%s.%N; }; since(){ now | awk -v a=$1 '{printf "%.3f",$1-a}'; }
sudo ls -lai --time-style=full-iso /var/lib/virtax/vmm-assets/seen /run/virtax/assets/seen >> $T 2>&1
ids=$(vx machine list --json | jq -r '.machines[].id')
step(){ local n=$1 t=$(now); shift; "$@"; echo "  $n $(since $t)" >> $T; }
all(){ for i in $ids; do ( t=$(now); vx machine $1 $2 $i >/dev/null 2>>$T; echo "    $1 $i $(since $t)" >> $T ) & done; wait; }
capture(){ for i in $ids; do ( t=$(now); p=$(vx machine capture $i --name t --json | jq -r .id); echo "    captured $i $(since $t)" >> $T; vx point wait $p >/dev/null; echo "    stored $i $(since $t)" >> $T ) & done; wait; }
drop(){ for p in $(vx point list --json | jq -r '.points[]|select(.name=="t").id'); do vx point remove $p >/dev/null; done; }
for k in 1 2 3; do echo "by hand $k, $(date -u +%T.%3N)" >> $T; step running capture; step pause all pause --wait; step paused capture; step resume all resume --wait; drop; done
for k in 1 2 3; do echo "lifeboat $k, $(date -u +%T.%3N)" >> $T; L backup 2>&1 | grep 'paused for' >> $T; done
lifeboat --version >> $T
sudo journalctl -u 'virtax-*' --since '-90 sec' --no-pager -o short-precise > $OUT/times.log
cat $T
