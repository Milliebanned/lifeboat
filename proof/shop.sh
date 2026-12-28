#!/bin/bash
# A small shop of three machines: web (nginx) -> app -> db (Postgres), with a public port and a host name.
. ~/virtax-one/env.sh; j(){ jq -r '.id // empty'; }
mkdir -p ~/shop; cd ~/shop
N=$(vx network create --name shop --range 10.150.9.0/24 --json | j)
D=$(vx disk from-image docker.io/library/postgres:17-alpine --name db-boot --json | j)
X=$(vx disk create 2G --name db-data --json | j)
A=$(vx disk from-image docker.io/library/postgres:17-alpine --name app-boot --json | j)
W=$(vx disk from-image docker.io/library/nginx:1.29-alpine --name web-boot --json | j)
for d in $D $X $A $W; do timeout 60 vx disk wait $d >/dev/null; done
DB=$(vx machine create $D --name db --memory 512M --block data=$X:/data --net eth0=$N:10.150.9.10 --known-as eth0=db --egress "eth0=allow 10.150.9.0/24" --env POSTGRES_HOST_AUTH_METHOD=trust --env PGDATA=/data/pg --label part=database --json | j)
cat > app.sh <<'S'
mkdir -p /ram; mount -t tmpfs none /ram
until psql -h db -U postgres -c 'create table if not exists orders(n bigint primary key, at timestamptz default now()); create table if not exists held(what text)' ; do sleep 0.3; done
# One order after another through one connection, which is never opened again: if it breaks, psql ends and so do the orders.
( n=0; while :; do n=$((n+1)); echo "insert into orders(n) values($n) returning n;"; sleep 0.05; done ) | (psql -h db -U postgres -qAt -v ON_ERROR_STOP=1 > /ram/orders 2> /ram/orders.err; echo "ended $?" >> /ram/orders.err) &
# A purchase that is begun and not yet finished: it waits for /ram/finish.
( echo "begin; insert into held values('reserved before the disaster');"; until [ -e /ram/finish ]; do sleep 0.2; done; echo "commit; select 'finished: '||what from held;" ) | psql -h db -U postgres -qAt > /ram/held 2>&1 &
S=$(head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n')
while :; do echo "secret=$S last=$(tail -n 1 /ram/orders) boot=$(cat /proc/sys/kernel/random/boot_id)" > /ram/s; mv /ram/s /ram/status; sleep 0.1; done &
while :; do { printf 'HTTP/1.0 200 OK\r\nConnection: close\r\n\r\n'; cat /ram/status; } | nc -l -p 8081 >/dev/null; done
S
AP=$(vx machine create $A --name app --net eth0=$N:10.150.9.11 --known-as eth0=app --memory 256M --label part=app --command sh --json -- -c "$(cat app.sh)" | j)
WE=$(vx machine create $W --name web --net eth0=$N:10.150.9.12 --memory 256M --label part=web --tag public --command sh --json -- -c 'printf "server { listen 80; location / { proxy_pass http://10.150.9.11:8081; } }" > /etc/nginx/conf.d/default.conf; exec nginx -g "daemon off;"' | j)
P=$(vx port allocate ports tcp --port 30080 --name front --label for=customers --to $WE:eth0:80 --json | j)
H=$(vx host create shop.example.com --name shop --to $WE:80 --json | j)
echo "DB=$DB AP=$AP WE=$WE P=$P H=$H N=$N" | tee ids
