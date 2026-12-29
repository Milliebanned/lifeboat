#!/bin/bash
# Makes a fresh GitHub runner (ubuntu-26.04, with /dev/kvm) a virtax server of its own: control, worker and ingress in one.
# Writes ~/virtax-one/env.sh, which says how `vx` reaches it. The runner and its key are gone when the job ends.
set -euo pipefail
# VIRTAX says which release, for example 0.1.26. Without it, the newest one.
V=${VIRTAX:-}; POOL=${POOL:-40GiB}
[ -n "$V" ] || V=$(curl -fsSL --retry 5 ${GH_TOKEN:+-H "Authorization: Bearer $GH_TOKEN"} https://api.github.com/repos/boxd-sh/virtax/releases/latest | jq -r '.tag_name|ltrimstr("v")')
[[ $V =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "no release: $V"; exit 1; }; echo "virtax $V"
sudo rm -rf /usr/local/lib/android /usr/share/dotnet /usr/share/swift /opt/ghc /usr/local/.ghcup /opt/hostedtoolcache/CodeQL
sudo apt-get update -qq
for p in openssh-server jq "linux-headers-$(uname -r)" "linux-modules-extra-$(uname -r)"; do
  if apt-cache show "$p" >/dev/null 2>&1; then sudo apt-get install -y -qq --no-install-recommends "$p" >/dev/null; fi
done
mkdir -p ~/virtax-one ~/.local/bin; cd ~/virtax-one
B=https://storage.googleapis.com/virtax-releases/releases/$V
curl -fsSL --retry 3 $B/virtax-install-linux-x86_64 -o virtax-install; curl -fsSL --retry 3 $B/vx-linux-x86_64.tar.gz -o vx.tar.gz
curl -fsSL --retry 3 $B/SHA256SUMS -o sums
for f in virtax-install-linux-x86_64:virtax-install vx-linux-x86_64.tar.gz:vx.tar.gz; do
  want=$(awk -v f="${f%%:*}" '{sub(/^\*/,"",$2)} $2==f{print $1}' sums); echo "${want:?no checksum of ${f%%:*}}  ${f##*:}" | sha256sum --check --quiet
done
chmod +x virtax-install; tar -xzf vx.tar.gz vx; mv vx ~/.local/bin/
# The installer reaches its own server over ssh: one that only listens here.
install -d -m 700 ~/.ssh; ssh-keygen -q -t ed25519 -N '' -f ~/.ssh/one; ssh-keygen -q -t ed25519 -N '' -f host
sudo mkdir -p /run/sshd
sudo /usr/sbin/sshd -f /dev/null -p 2222 -h "$PWD/host" -o ListenAddress=127.0.0.1 -o UsePAM=yes -o AuthenticationMethods=publickey -o AuthorizedKeysFile=.ssh/one.pub
echo "[127.0.0.1]:2222 $(cat host.pub)" >> ~/.ssh/known_hosts
printf 'Host one\n HostName 127.0.0.1\n Port 2222\n IdentityFile ~/.ssh/one\n IdentitiesOnly yes\n' >> ~/.ssh/config
ssh -o BatchMode=yes one sudo -n true
read -r card addr < <(ip -j -4 route get 1.1.1.1 | jq -r '.[0]|"\(.dev) \(.prefsrc)"')
cat > cluster.toml <<T
[release]
version = "$V"
[cluster]
ssh = "one"
at = "$addr"
name_servers = ["1.1.1.1", "8.8.8.8"]
addresses = "10.128.0.0/10"
[[cluster.ranges]]
name = "ports"
use = "ports"
blocks = ["$addr/32"]
only = [{ from = 30000, to = 32767 }]
[[cluster.ranges]]
name = "hosts"
use = "hosts"
blocks = ["$addr/32"]
[cluster.worker]
outside = "$card"
[[control]]
name = "ctl-0"
[[worker]]
name = "worker-0"
[worker.storage.pools.local]
file = "/var/lib/virtax/pool.img"
size = "$POOL"
[[ingress]]
name = "ingress-0"
addresses = ["$addr"]
T
./virtax-install up cluster.toml > up.log 2>&1 || { tail -30 up.log; exit 1; }
KEY=$(cat .virtax-state/api-key); echo "::add-mask::$KEY"
(umask 077; printf 'export PATH="$HOME/.local/bin:$PATH" VIRTAX_API=%s\nexport VIRTAX_API_KEY=%s\n' "$addr" "$KEY" > env.sh)
. ./env.sh; vx cluster version
echo "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2-), $(nproc) CPUs, $(free -g | awk '/Mem/{print $2}') GB, Linux $(uname -r)"
