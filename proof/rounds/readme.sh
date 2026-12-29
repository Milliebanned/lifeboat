#!/bin/bash
# Follows the README word for word on a server that cluster.sh made: the blocks of code are taken out of it and run by root,
# in a shell that knows nothing else. LIFEBOAT names the program to test; without it, it is the release the README installs.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); . ~/virtax-one/env.sh; address=$VIRTAX_API; key=$VIRTAX_API_KEY
say() { echo; echo "== $*"; }
block() { "$here/readme.py" "$1" | sed "s|203.0.113.10|$address|; s|^VIRTAX_API=.*|VIRTAX_API=$address|; s|VIRTAX_API_KEY=\.\.\.|VIRTAX_API_KEY=$key|"; }
load=$(block 'chmod 600 /etc/lifeboat.env' | grep '^set -a')
root() { sudo env -i HOME=/root PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin bash -euo pipefail -c "cd; $1"; }
none() { [ "$(vx "$1" list --json | jq ".$1s|length")" = 0 ] || { vx "$1" list; echo "a $1 was left"; exit 1; }; }
count() { root "$load"'; vx machine exec $(vx machine list --json | jq -r ".machines[]|select(.name==\"counter\").id") -- cat /count'; }

say "vx and Lifeboat, as the README installs them"
connect=$(block 'install-vx.sh')
root "$connect"
root "$(block 'releases/latest/download/install.sh')"
[ -z "${LIFEBOAT:-}" ] || sudo install "$LIFEBOAT" /usr/local/bin/lifeboat
root 'lifeboat --version'

say "Try it in two minutes"
root "$(grep -v install-vx <<< "$connect"); $(block 'a machine that counts'); $(block 'rm -r /root/try')" | tee try.log
read -r before after < <(grep -xE '[0-9]+' try.log | xargs); [ "$after" -ge "$before" ]; grep -q '^good  counter' try.log
none machine; none disk; none network; none point; root '! test -e /root/try'

say "The settings, for a bucket"
mkdir -p gateway/my-backups
docker run -d --name bucket -p 127.0.0.1:7070:7070 -v "$PWD/gateway:/data" -e ROOT_ACCESS_KEY=tester -e ROOT_SECRET_KEY=only-for-this-test versity/versitygw:latest --port :7070 posix /data > /dev/null
block 'LIFEBOAT_STORE=s3://' | sed 's|^AWS_ACCESS_KEY_ID=.*|AWS_ACCESS_KEY_ID=tester|; s|^AWS_SECRET_ACCESS_KEY=.*|AWS_SECRET_ACCESS_KEY=only-for-this-test|; s|^AWS_REGION=.*|AWS_REGION=us-east-1|; s|^AWS_ENDPOINT_URL=.*|AWS_ENDPOINT_URL=http://127.0.0.1:7070|' | sudo tee /etc/lifeboat.env > /dev/null
root "$(block 'chmod 600 /etc/lifeboat.env')"

say "By hand"
make=$(block 'a machine that counts' | sed -n '/^# a machine that counts/,/^# back it up/p')
root "$load; $make"
root "$load; $(block 'every machine, public ports and host names')
lifeboat verify counter; lifeboat extract counter --to /root/files; ls -la /root/files" | tee hand.log
grep -q '^good  counter' hand.log; root '[ "$(stat -c %a /root/files)" = 700 ]; rm -r /root/files'

say "As a service, with vx only where virtax's installer puts it without being told"
root 'mkdir -p .local/bin; mv /usr/local/bin/vx .local/bin/; ! command -v vx'
root "$(block 'systemctl enable --now lifeboat' | grep -v journalctl)"
for i in $(seq 1 60); do sudo journalctl -u lifeboat --no-pager > service.log; grep -q 'is proved' service.log && break; sleep 2; done
cat service.log; grep -q 'is proved' service.log; root 'systemctl disable --now lifeboat'

say "By an AI agent, over ssh"
sudo install -d -m 700 /root/.ssh; ssh-keygen -q -t ed25519 -N '' -f ~/.ssh/agent
sudo tee -a /root/.ssh/authorized_keys < ~/.ssh/agent.pub > /dev/null
sudo /usr/sbin/sshd -f /dev/null -p 2223 -h ~/virtax-one/host -o ListenAddress=127.0.0.1 -o AuthenticationMethods=publickey
echo "[127.0.0.1]:2223 $(cat ~/virtax-one/host.pub)" >> ~/.ssh/known_hosts
printf 'Host your-server new-server\n HostName 127.0.0.1\n Port 2223\n IdentityFile ~/.ssh/agent\n IdentitiesOnly yes\n BatchMode yes\n' >> ~/.ssh/config
words() { eval "args=($(block "$1" | sed 's/.* -- //'))"; }
agent() { words "$1"; "$here/readme.py" --agent "${args[@]}"; }
printf '%s\n' list backup prove 'verify {"backup":"counter"}' list | agent 'claude mcp add lifeboat ' | tee agent.log
grep -qx 'tools: backup list prove verify' agent.log; grep -q 'good  counter' agent.log
words 'claude mcp add lifeboat '; "$here/readme.py" '"mcpServers"' | jq -e --args '.mcpServers.lifeboat | [.command] + .args == $ARGS.positional' "${args[@]}"

say "The same in Claude Code itself"
npm install --silent --prefix claude @anthropic-ai/claude-code; PATH="$PWD/claude/node_modules/.bin:$PATH"
eval "$(block 'claude mcp add lifeboat ')"; claude mcp list | tee claude.log; grep -q 'lifeboat.*Connected' claude.log

say "The server is lost, and the agent brings it back"
before=$(count); . "$here/common.sh"; cd - > /dev/null; set +e; wipe; set -e; none machine; none disk; none network
printf '%s\n' list restore | agent 'claude mcp add lifeboat-new' | tee restored.log
grep -qx 'tools: backup list prove restore verify' restored.log; grep -q 'the whole server runs again' restored.log
newest=$(count); echo "it counted to $before before the loss, and to $newest now"; [ "$newest" -gt 5 ]

say "An agent whose key is held to Lifeboat"
"$here/readme.py" 'restrict,command=' | sed "s|ssh-ed25519 AAAA.*|$(cat ~/.ssh/agent.pub)|" | sudo tee /root/.ssh/authorized_keys > /dev/null
printf '%s\n' list | "$here/readme.py" --agent ssh root@your-server 'cat /etc/lifeboat.env' | tee held.log
grep -qx 'tools: backup list prove verify' held.log; ! grep -q AWS_ held.log

say "Everything the README says to run has run"
