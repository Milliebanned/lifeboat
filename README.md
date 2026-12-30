# Lifeboat

**Your server died. Your AI agent brought it back.**

You tell your agent: *"My server died. Bring everything back."* About a minute later every machine runs again on a new server, in the middle of what it was doing: same memory, same programs, same addresses, and the connections between the machines still open.

Lifeboat allows AI agents, and you, to:

- **back up a whole [virtax](https://virtax.dev) server somewhere else**: every running machine at one moment, with its memory, disks and processor state, and every machine that is switched off. All of it is encrypted before it leaves the server;
- **prove that a backup works**, by starting a copy of it, cut off from everything, before you need it;
- **bring a lost server back on a new one, still running**: an agent does it over [MCP](https://modelcontextprotocol.io), a person with one command, `lifeboat restore`;
- **find out when a backup was damaged or changed**: it is refused, with the reason.

It is for people who host machines on a virtax server, and for the AI agents that look after it.

**Watch it run:** [video, 2 min 37 s](https://youtu.be/2VHLXTDKm1Q) · **Website:** [lifeboat.milliebanned.xyz](https://lifeboat.milliebanned.xyz/) · **For agents:** [llms.txt](site/llms.txt) · **Logs of every test:** [proof/](proof) · [Install it](#how-to-run-it) · [Try it in two minutes](#try-it-in-two-minutes)

![Terminal recording. The agent says it will restore the newest whole-server backup, calls Lifeboat's restore tool, and Lifeboat answers that the machines db, app and web are back and that the whole server runs again after 42.3 seconds. A clock shows 65 seconds since the agent was told.](docs/agent-restores.png)

*A real run on 29 December 2026: the agent was told that the server died, and 65 seconds later the whole server ran on a new one. The old server was left running, out of the agent's reach, so that the two could be compared ([log](proof/agent-restores-2026-12-29.log)). This run is not counted in the numbers below.*

**On this page:** [The problem](#the-problem-and-who-asked-for-it) · [What it does with virtax](#what-it-does-with-virtax-how-hard-that-is-how-it-is-built) · [Who it is for](#who-it-is-for) · [Why use it](#why-use-it) · [More than a copy of the disks](#more-than-a-copy-of-the-disks) · [How it works](#how-it-works) · [An agent does it](#an-agent-brings-a-server-back) · [Run it with an AI agent](#run-it-with-an-ai-agent) · [Run it by hand](#run-it-by-hand) · [Evidence](#the-evidence-in-short) · [Every test](#proof-that-it-works) · [How it uses virtax](#how-it-uses-virtax) · [Safety](#how-it-is-kept-safe) · [What is new](#what-is-new) · [Tests and code](#tests-and-code) · [Limits](#what-a-backup-covers)

## In numbers

| | |
|---|---|
| Times a lost or wiped server, or one of its machines, was brought back in a recorded test | **1,384** |
| Of those, went on with their memory, in the middle of what they were doing | **1,322**. The other 62 were moved to a processor that lacks what theirs had, where memory cannot go on. Lifeboat refused, said why, and started them from their disks when told to |
| Orders missing that were in the backup restored | **0** |
| An AI agent, told in one sentence that the server died | **5 of 5** brought back, **52 to 62 s** after the sentence |
| A real server, deleted for good at its provider | Its machines ran on another one **42 s** later |
| The same loss 1,020 times on GitHub's public servers | **1,020 of 1,020** right in everything, **14.4 s** in the middle, 26.5 s at most |
| Again on virtax 0.1.26, with a switched-off machine among them | **208 of 208** right in everything, **17.8 s** in the middle, 22.3 s at most |
| How long the machines stand still for a backup | **0.25 s** in the middle of 1,020 and 0.93 s at most on virtax 0.1.23; **0.17 s** in the middle and 0.36 s at most in the 208 rounds on virtax 0.1.26 |

How the 1,384 add up: 1,228 rounds on one server and 85 to another, 40 rounds of the whole shop and 20 of single machines on our own servers, 3 large machines, 7 by an AI agent (5 in a row, and 2 tries before that), and the deleted server. Each has its raw log or results in [proof/](proof).

## The problem, and who asked for it

**A hosting company told virtax's own team.** [MeghLabs](https://github.com/boxd-sh/virtax/issues/2391), a small hosting operator in Bangladesh, wrote on virtax's issue page on 26 December 2026:

> We run a small hosting service for other people, and this is the gap we felt first: the data was safe inside, but there was no door to carry it out through.

Their first reason was a backup outside the cluster: a small operator has *"no supported way to get the bytes out"*. **virtax's team answered the same day: "We will do this"**, by exporting a disk and by mounting a block device, with *"no date for it yet"*, and said that they prefer such things in plug-ins and services beside the cluster. The request was still open on 28 December. Ten days earlier the same company had [asked boxd](https://github.com/boxd-sh/virtax/issues/1384) to warn people whose backups are off, because *"if a machine is lost, website/mail/files cannot be recovered"* (that one was about boxd's cloud).

Lifeboat works beside the cluster, today, without a change to virtax. It carries out the disks they asked for (`lifeboat extract` writes them as files), and also what they did not ask for: the memory, the running programs, and the whole server back on another one.

**It is not only them:**

- virtax's own guide says to copy its state and its pool at the same quiet moment, ["with every machine stopped or hibernated"](https://docs.virtax.dev/setup/backups.md). Lifeboat does it while they run.
- **AI agents now break servers too.** In April 2026 a coding agent deleted the production database of PocketOS, and in the same call all its backups, because they were kept on the same volume. It took 9 seconds. The newest copy left was three months old, until the provider recovered the data two days later ([Computing](https://www.computing.co.uk/news/2026/ai/ai-coding-agent-goes-rogue)). So a backup has to be somewhere else, and an agent's tools should not be able to delete it. Lifeboat's cannot.
- Backups are a target. Of organisations hit by ransomware, 94% said the attackers went for their backups too, and 57% of those attempts worked ([Sophos](https://www.sophos.com/en-us/blog/the-impact-of-compromised-backups-on-ransomware-outcomes), survey of 2,974 people, early 2024).

## What it does with virtax, how hard that is, how it is built

- **What it does with virtax.** It captures every machine of a server at one moment with virtax's points, reads the frozen layers from virtax's storage pool, and later gives a new virtax machine the memory, disks and processor state of the old one, through virtax's own monitor and host module. virtax itself is not changed. [More](#how-it-uses-virtax)
- **What is hard.** One moment for all machines, so that open connections between them survive. The right order of layers, which their names do not tell. Handing memory to a machine in the instant virtax starts it, without ever standing in the way of machines that run. And leaving nothing half-done when it is killed at any point.
- **How it is built.** One Rust program. 61 tests and one longer one, which together change a stored backup in 2,736 ways. Every fault that our tests found is [written down](#what-went-wrong-and-what-was-done), with what was done. [Files](#tests-and-code)

## Who it is for

| Who | What they do with it |
|---|---|
| **An AI agent that looks after a virtax server**, and whoever it does that for | Backs up before it changes something, proves the backup, and brings the server back when it is lost |
| **Someone hosting machines for customers on one virtax cluster** (the main user) | Keeps an encrypted copy of the whole server somewhere else, and brings every machine back on a new one |
| A team running its own services on virtax | Keeps a history of a machine, and reads its disk or memory at an earlier moment |

**Who it is not for.** If one Postgres database is all you have, a tool that sends its log is the better choice ([why](#what-is-new)). If you do not run virtax, Lifeboat cannot help you.

## Why use it

| | What you gain | What it costs you | Why not what you already have |
|---|---|---|---|
| **You host machines for customers** | When a server dies, your customers' machines come back on another one, as they were at the last backup | Storage, one key to keep safe, and 0.25 s of pause for each backup | virtax's points and copies stay on the same server. A backup program inside each machine copies files, not running programs, and has to be set up in every one of them |
| **Your team runs its own services** | Every machine as it was at an earlier moment, together with the ones it talks to | The same | A database's own backup saves that database, not the rest of the server |
| **An AI agent looks after your server** | It can back up before a risky change, prove the backup, and bring the server back | One command to connect it | A shell gives an agent the power to delete the backups too. Lifeboat's tools cannot |

Lifeboat is free and open source. There is no account and no service of ours in between.

### More than a copy of the disks

A backup of disks alone gives you machines that have to start again. Lifeboat allows you, and your AI agent, to:

| | With a copy of the disks | With Lifeboat |
|---|---|---|
| **Go on where you were** | Every machine boots again, and what was only in memory is gone | Memory, disks and processor state come back, and the programs go on in the middle of their work: [1,322 times in our tests](#in-numbers) |
| **Keep open connections between machines** | They are cut | Still open: [0 errors in 1,020 rounds](#the-evidence-in-short) |
| **Save the whole server at one moment** | Machines copied one after another are of different moments | All running machines together, paused for a fraction of a second. What one has sent, the other has received |
| **Bring the whole server back with one command** | Machine by machine, then networks, addresses and ports by hand | `lifeboat restore`: all machines with their networks and addresses, and the public ports and host names that lead to them. [14.4 s in the middle of 1,020 rounds](#proof-that-it-works) |
| **Let an AI agent do it** | Often through a shell, which can also delete the backups | Tools of its own over MCP, which delete nothing. [5 of 5 servers brought back from one sentence](#an-agent-brings-a-server-back) |
| **Know that a backup works before you need it** | Checksums say that the bytes are right, not that the machine runs | `lifeboat prove` starts a copy, cut off from everything, runs your own check in it, and removes it |
| **Forget about it** | A schedule and an alarm to build yourself | `lifeboat run --every 15m` backs up and proves, and `--on-trouble` tells you when something is wrong |
| **Notice a backup that was removed or exchanged** | Easily missed | Each backup is tied to the one before it, and the server remembers its newest |
| **Keep it where you like** | | Your own S3 bucket, or a folder. Tested with Cloudflare R2 |
| **Install it in one line** | | One program, with nothing else to install but virtax's own `vx`. It works with every virtax release since 0.1.23 |

It gives you the disks as well: `lifeboat extract` writes them out as files, and a machine whose memory cannot go on starts from them with `--or-fresh`.

## How it works

1. **Capture.** Lifeboat pauses all machines together for about a quarter of a second, asks virtax for a point of each, and lets them go on as soon as the moment is fixed; virtax stores it while they run. So the copy is of one moment: what one machine has sent, the other has received. (One machine alone is not even paused by Lifeboat. One that is switched off stays off: virtax makes a copy of its disks, in about a hundredth of a second, and that is read.)
2. **Read.** It reads the point's frozen layers straight from virtax's storage pool, checking virtax's own checksums on all the data it takes.
3. **Seal.** Data is cut into pieces of up to 1 MiB, compressed, encrypted and stored. Layers and pieces the store already has are not sent again.
4. **Let go.** The points are removed from virtax. One record says which backups belong together, and which public ports and host names led to them.
5. **Bring back.** `restore` checks the whole backup first. Then virtax itself makes the networks, the disks and the machine, and Lifeboat gives that machine its memory and processor state in the moment virtax starts it. From then on it is an ordinary virtax machine. The public ports and host names are made again and lead to the new machines.

6. **Prove.** `prove` does the same beside the real machines, with copies: in networks of their own, at other addresses, with nothing allowed out and no public port. It looks whether each copy went on, in place of starting anew, and runs the check its owner gave it. Then it removes the copies and keeps the result with the backup.

If a machine cannot come back, what was made of it is removed again, the others still come back, and Lifeboat says what is missing and why. Run it again and it brings only what is not there yet. `verify` reads every byte of the backups back at any time.

## An agent brings a server back

This is what a Claude agent did with one sentence, an empty server and nothing but Lifeboat's tools ([log](proof/agent-restores-2026-12-28.log), [script](proof/agent-restores.sh)). It was told: *"My server died. You are connected to a new, empty one. Bring everything back, then tell me in a few short sentences what came back and what I lost."*

| Run | From the sentence to the whole server running | Of that, Lifeboat's restore | Newest order before the last backup | Orders on the new server when looked at |
|---|---|---|---|---|
| 1 | 52 s | 37.3 s | 423,239 | 423,439, none missing |
| 2 | 55 s | 38.4 s | 424,738 | 424,930, none missing |
| 3 | 59 s | 40.7 s | 426,266 | 426,431, none missing |
| 4 | 62 s | 35.7 s | 427,920 | 428,131, none missing |
| 5 | 55 s | 37.4 s | 429,600 | 429,758, none missing |

In every run it listed the backups, took the newest, restored it, and said when that backup was taken. In all 5 the machines had the same memory as before, new orders kept coming, and the app's connection to its database had 0 errors. Its last words were not perfect: in runs 2 and 3 it described wrongly how long before the loss the backup was, which it could not know. The time of the backup itself was right every time.

What this does not show: the new server stood ready, with virtax, Lifeboat, the key and the same model of processor. The old server went on running where the agent could not reach it, so that the two could be compared. That a server which is really deleted comes back is shown [below](#proof-that-it-works), with a person's one command.

**The agent found faults that we had not.** In a [first run](proof/agent-restores-first-tries-2026-12-28.log) it said that it could not tell how much was lost, because Lifeboat did not say when a backup was taken. Now it does. In a second run it passed over the newest backup for one that was 3 minutes older, because only the older one had been proved. Lifeboat now tells agents that a restore checks everything itself, and that the newest backup loses the least. The 5 runs above came after that.

**How the agent does it.** Run 1, from the [log](proof/agent-restores-2026-12-28.log):

| Seconds | What happened |
|---|---|
| 0 | The agent is told that the server died |
| 4 | It asks Lifeboat for `list`, and sees every backup and when it was taken |
| 14 | It calls `restore`. Lifeboat takes the newest backup, checks every piece of it, makes the networks, disks and machines on the new server, and gives each its memory |
| 52 | The whole server runs. Lifeboat's answer names each machine, its address, and the DNS record to change |
| 56 | The agent says what came back, what was lost, and what only the owner can do |

The agent chooses what to do and explains it. The hard part is in Lifeboat, so a small model is enough.

To set this up yourself, see [Run it with an AI agent](#run-it-with-an-ai-agent).

## How to run it

There are three ways. The commands below were run on a real server on 29 December 2026, and [a test](proof/rounds/readme.sh) follows them word for word on a fresh server at every change, by hand and as an agent. [Its newest runs](https://github.com/Milliebanned/lifeboat/actions/workflows/versions.yml).

| You want to | Go to | Takes |
|---|---|---|
| See it work, on a throwaway machine | [Try it](#try-it-in-two-minutes) | About 2 minutes |
| Let your AI agent do it | [Run it with an AI agent](#run-it-with-an-ai-agent) | Set up once, then ask |
| Do it yourself | [Run it by hand](#run-it-by-hand) | Set up once, then it runs by itself |

**What you need**

- A server with **virtax 0.1.23 or newer**, on **x86-64 Linux**. No server yet? [virtax's guide](https://docs.virtax.dev/setup/install/one-server.md) sets one up
- **root** on it: only root can read virtax's storage pool
- For real backups, **a place that is not this server**: an S3 bucket, or a folder on another machine's disk

**Set up `vx` on the server.** virtax's guide puts its command on your own computer. Lifeboat runs on the server, so it is needed there too. As root on the server:

```bash
curl -fsSL https://storage.googleapis.com/virtax-releases/install-vx.sh | VIRTAX_INSTALL_DIR=/usr/local/bin sh
export VIRTAX_API=203.0.113.10
export VIRTAX_API_KEY=...
vx machine list
```

`VIRTAX_API` is your server's address. The key is in the file `.virtax-state/api-key`, in the folder where you ran `virtax-install`. When the last line lists your machines, or an empty table, all is ready.

**Install Lifeboat.** This downloads the newest release, checks its SHA-256, and puts one program, `lifeboat`, in `/usr/local/bin`:

```bash
curl -fsSL https://github.com/Milliebanned/lifeboat/releases/latest/download/install.sh | sh
```

<details><summary>Or build it yourself, with a C compiler and Rust 1.86 or later</summary>

```bash
git clone https://github.com/Milliebanned/lifeboat
cd lifeboat
cargo build --release
sudo install target/release/lifeboat /usr/local/bin/
```

</details>

### Try it in two minutes

This makes a small machine that counts up once a second, backs it up, **deletes it**, and brings it back. The count goes on from where it was, so you can see that the memory came back too. It touches no other machine. Run it as root on the server, in the same shell as above; it needs `jq`.

```bash
export LIFEBOAT_STORE=/root/try/backups LIFEBOAT_KEY=/root/try/lifeboat.key
mkdir -p /root/try && lifeboat init

# a machine that counts
DISK=$(vx disk from-image docker.io/library/busybox:1.37 --name counter-disk --json | jq -r .id)
vx disk wait $DISK
vx machine create $DISK --name counter --memory 128M --command sh -- -c 'n=0; while :; do n=$((n+1)); echo $n > /count; sleep 1; done'
sleep 8
ID=$(vx machine list --json | jq -r '.machines[]|select(.name=="counter").id')
vx machine exec $ID -- cat /count

# back it up, and test the backup
lifeboat backup counter
lifeboat prove counter

# lose it
vx machine stop --force $ID; sleep 1; vx machine remove $ID

# bring it back, and look at the count again
lifeboat restore counter
ID=$(vx machine list --json | jq -r '.machines[]|select(.name=="counter").id')
vx machine exec $ID -- cat /count
```

What it printed on our server on 29 December 2026, shortened:

```text
6
counter is stored in 1.2 s: 127.9 MB read, 60.7 MB stored in 145 new pieces; 0 of 3 layers were there already
good  counter: it went on
001798550672-000-0b0ff01c is proved: a copy of it ran, and is removed again, in 6.4 s
Removed the machine mch_a4a2b76aa005e9ce025b.
counter runs again after 5.9 s, from the moment of 001798550672-000-0b0ff01c
7
```

**6 before, 7 after.** A machine that had started again would have counted from 1. For this try the backups are on the same server; real ones belong somewhere else. This removes everything the try made:

```bash
vx machine stop --force $ID; sleep 1; vx machine remove $ID
for D in $(vx disk list --json | jq -r '.disks[]|select(.name=="counter-disk").id'); do vx disk remove $D; done
rm -r /root/try
```

### Settings, once for both ways

Lifeboat, its schedule and your agent all read one file, `/etc/lifeboat.env`. For a bucket:

```bash
LIFEBOAT_STORE=s3://my-backups/server-1
LIFEBOAT_KEY=/root/lifeboat.key
AWS_ACCESS_KEY_ID=...
AWS_SECRET_ACCESS_KEY=...
AWS_REGION=auto
AWS_ENDPOINT_URL=https://storage.example.com
VIRTAX_API=...
VIRTAX_API_KEY=...
```

For a folder, set `LIFEBOAT_STORE=/mnt/elsewhere/backups` and leave out the four `AWS_` lines.

| Variable | What it is |
|---|---|
| `LIFEBOAT_STORE` | Where backups go: a folder, for example a mounted disk from another server, or `s3://bucket/folder` (or `--store`) |
| `LIFEBOAT_KEY` | The key file (or `--key`). `lifeboat init` makes it |
| `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_REGION` | Only for a bucket. Any storage that speaks S3 will do |
| `AWS_ENDPOINT_URL` | Only when the storage is not Amazon's |
| `VIRTAX_API`, `VIRTAX_API_KEY` | Your server's address, and the key from `.virtax-state/api-key` ([as above](#how-to-run-it)) |

Then let only root read it, load it, and make the store and the key:

```bash
chmod 600 /etc/lifeboat.env
set -a; . /etc/lifeboat.env; set +a
lifeboat init
```

**Copy the key file off this server now.** Without it nobody can read the backups, you included. Give each server a folder of its own in the bucket. Tested with Cloudflare R2 and with the [Versity S3 Gateway](https://github.com/versity/versitygw).

### Run it with an AI agent

Lifeboat has an [MCP](https://modelcontextprotocol.io) server built in, so any agent that speaks MCP can use it. The agent reaches it over your own SSH connection: nothing new listens on your server. Do the settings above first.

**1. Connect it**, on your own computer. For Claude Code:

```bash
claude mcp add lifeboat -- ssh root@your-server 'set -a; . /etc/lifeboat.env; exec lifeboat mcp'
```

For other agents, the same as a configuration file:

```json
{
  "mcpServers": {
    "lifeboat": {
      "command": "ssh",
      "args": ["root@your-server", "set -a; . /etc/lifeboat.env; exec lifeboat mcp"]
    }
  }
}
```

**2. Ask it, in your own words:**

- "Is my server safely backed up right now?"
- "Back it up before I upgrade the database, and prove the backup."
- "Check that nothing in last night's backup was changed."

**3. When the server is lost,** get a new one with virtax. Install Lifeboat on it, and put your key file and the same `/etc/lifeboat.env` there, with the new server's own `VIRTAX_API` and `VIRTAX_API_KEY`. Connect your agent, and this time allow it to restore:

```bash
claude mcp add lifeboat-new -- ssh root@new-server 'set -a; . /etc/lifeboat.env; exec lifeboat mcp --allow-restore'
```

Then tell it:

> My server died. You are connected to a new, empty one. Bring everything back, then tell me what came back and what I lost.

What it should do: list the backups, take the newest, restore it, and tell you what came back, from which moment, and which DNS records to change. In our tests that took [52 to 62 s](#an-agent-brings-a-server-back).

**What the agent can do**

| Tool | What it does | Changes anything? |
|---|---|---|
| `list` | Shows every backup, how old it is, and whether it was proved | No |
| `backup` | Backs up the whole server, or one `machine` | Adds a backup. Machines pause for a fraction of a second |
| `prove` | Starts a cut-off copy of a `backup` to see that it works, and removes it | Only the copies |
| `verify` | Finds what is missing or was changed | No |
| `restore` | Brings a server or a machine back | Makes machines. **Off** unless started with `--allow-restore` |

**What it cannot do.** No tool deletes a backup or a machine, shows the key, or runs a command of the agent's choice. This limits the tools, not the SSH login: an agent that can use your SSH key in other ways can do whatever that key can. To hold it to Lifeboat, give it a key of its own, and start that key's line in `authorized_keys` with:

```text
restrict,command="set -a; . /etc/lifeboat.env; exec lifeboat mcp" ssh-ed25519 AAAA...
```

What the tools answer (names of machines and backups, sizes, times) goes to whoever runs your agent's model, like anything else you show it. The manual for agents, as plain text: [llms.txt](site/llms.txt).

### Run it by hand

Do the settings above first. On the server, as root:

**1. Make a backup, and prove it:**

```bash
lifeboat backup       # every machine, public ports and host names
lifeboat prove        # start a cut-off copy of it, look at it, remove it
lifeboat list         # every backup, its age, and whether it was proved
```

`good` for every machine means that you have a backup that starts.

**2. Let it run by itself.** This installs a systemd service that backs up and proves every 15 minutes, also after a reboot:

```bash
curl -fsSL https://raw.githubusercontent.com/Milliebanned/lifeboat/main/examples/lifeboat.service -o /etc/systemd/system/lifeboat.service
systemctl enable --now lifeboat
journalctl -u lifeboat -f
```

**15 minutes is only an example.** Change it in the file's `ExecStart` line. These all work:

```bash
lifeboat run --every 6h
lifeboat run --every 15m --on-trouble 'echo "$LIFEBOAT_TROUBLE" | mail -s "backup trouble" you@example.com'
lifeboat run --every 1m --prove-every 1h
```

The second tells you when a backup fails or does not prove good. The third backs up more often than a proof takes. [What it costs](#what-it-costs) says how often is sensible.

**3. When the server is lost,** get a new one with virtax. Install Lifeboat on it, and put your key file and the same `/etc/lifeboat.env` there, with the new server's own `VIRTAX_API` and `VIRTAX_API_KEY`. Then:

```bash
set -a; . /etc/lifeboat.env; set +a
lifeboat list
lifeboat restore      # the whole server, from its newest backup
```

| It says | It means |
|---|---|
| `the whole server runs again` | Everything is back, with its memory |
| `NOT RESTORED` | This machine did not come back, and here is why. The others did. Mend the cause and run it again: it brings only what is missing |
| `STARTED FRESH` | Started from its disks, without its memory, because you allowed it |

**4. Afterwards,** point your DNS records to the new server (Lifeboat prints which), and make a new backup. A machine has the address, disks, networks and settings it had. Public ports keep their numbers, on the new server's own address. Certificates for host names are issued anew.

**If the new server has a different processor,** your data still comes back, but the machines may have to restart, as after a reboot. A machine's memory can only go on where the processor has every feature the machine was shown. The same model is the safe choice; another make, or an older model, is usually refused. Lifeboat then says which features are missing. This starts those machines from their disks: what was written to disk is there, what was only in memory is not.

```bash
lifeboat restore --or-fresh
```

### All commands

`BACKUP` is a name from `lifeboat list`, or a machine's name for its newest one. `lifeboat help COMMAND` says more.

| Command | What it does |
|---|---|
| `lifeboat init` | Makes the store, and a key if there is none |
| `lifeboat backup [MACHINE]` | Backs up all machines, those that run at one moment, or one. `--keep-point` keeps the points in virtax too |
| `lifeboat run --every 15m` | Backs up and proves, again and again. `--prove-every 1h`, `--no-proof`, `--on-trouble COMMAND` |
| `lifeboat prove [BACKUP]` | Starts a backup, cut off, looks, and removes it |
| `lifeboat list` | All backups, and which were proved |
| `lifeboat verify [BACKUP]` | Reads one backup, or all, and finds what is missing or changed |
| `lifeboat restore [BACKUP]` | Brings a server or a machine back. `--name NEW`, `--or-fresh` |
| `lifeboat extract BACKUP --to FOLDER` | Writes memory, disks and state as files, on any Linux machine with the key |
| `lifeboat mcp` | Lets an AI agent list, back up, prove and verify. `--allow-restore` |

**Your own check.** Whether a program came back well, only its owner can say. Give a machine a label with a command for its shell. `prove` runs it in the copy, never in the real machine, and gives it 30 seconds to succeed:

```bash
vx machine update db --label "lifeboat.check=pg_isready -U postgres"
```

**Restoring without the internet.** Restoring needs a small helper machine that writes the disks. Its image is downloaded once for each restore, from the first of three registries that gives it (`--helper` names others). Make its disk beforehand and nothing is downloaded:

```bash
vx disk from-image docker.io/library/busybox:1.37 --name lifeboat-helper
```

### If something goes wrong

| What you see | What to do |
|---|---|
| `vx`, `is not on this server` | [Set up `vx` on the server](#how-to-run-it), one line |
| `lifeboat` cannot reach virtax | Check that `vx machine list` works in the same shell, as root. If not, load `/etc/lifeboat.env` again |
| The storage refuses | Lifeboat prints the storage's own words. Check the bucket's name, the endpoint and the keys |
| `NOT GOOD` from `prove` | The reason follows it. `restore` warns too, and names the newest backup that did prove good |
| Few backups fit in the pool | See [What it costs](#what-it-costs). Back up less often |
| A machine called `NAME-unfinished` | A restore was killed half-way. Lifeboat says how to remove it; then run `restore` again |
| Anything else | [Open an issue](https://github.com/Milliebanned/lifeboat/issues) |

### What it costs

Storage for the backups, and room in virtax's own pool. Every backup leaves each disk that was written to with one more frozen layer of at least 64 MiB, and virtax merges such layers of memory but not of disks. So room in the pool, not Lifeboat's speed, decides how often you can back up:

| A busy disk, backed up every | Takes from virtax's pool |
|---|---|
| 5 s | 45 GiB an hour |
| 1 min | 3.8 GiB an hour |
| 15 min | 6 GiB a day (up to 18, as machines are then captured three times) |

Lifeboat looks before each backup. When fewer than 500 more fit it says how many, and when none fits it refuses **before it pauses anything**, and the machines run on. To get the room back, let the server come back from its backup once: removing the test shop and restoring it took the pool from 46.5 GB to 3.4 GB in use.

## The evidence, in short

Every number links to the raw results, and the tests can be run again by anyone with a GitHub account ([workflow](.github/workflows/rounds.yml), [scripts](proof/rounds)). What failed is told too, under [What went wrong](#what-went-wrong-and-what-was-done).

| Claim | Evidence |
|---|---|
| **An AI agent brings a lost server back from one sentence** | 5 of 5 times in a row with the smallest Claude model, 52 to 62 s after it was told: same memory, no order from the backup missing, 0 connection errors ([log](proof/agent-restores-2026-12-28.log)) |
| **A whole server is lost and comes back, still running** | **1,020 of 1,020 times** on 17 of GitHub's public servers, on six models of processor ([run](https://github.com/Milliebanned/lifeboat/actions/runs/52307514318), [one line for each round](proof/github-same-server-2026-12-28.jsonl)). Same memory, same processes. Median 14.4 s, slowest 26.5 s |
| **A real server was deleted for good, and its machines went on elsewhere** | On 28 December 2026 a server in Frankfurt was destroyed at its provider. 42 s later its three machines ran on another one, from Cloudflare R2: same memory, 305,903 orders with none missing, the app's connection to the database unbroken ([log](proof/real-server-deleted-2026-12-28.log), [script](proof/lose-a-server.sh)) |
| **It works on the newest virtax** | Every test passed on virtax 0.1.27 on 30 December, the day it was released ([run](https://github.com/Milliebanned/lifeboat/actions/runs/52727791276)). Before that, 208 of 208 rounds on 0.1.26, also on its first day ([run](https://github.com/Milliebanned/lifeboat/actions/runs/52589393094), [results](proof/github-virtax-0.1.26-2026-12-29.jsonl)). Each release since 0.1.23 is tested at every change of the code, and the newest one twice a day ([the runs](https://github.com/Milliebanned/lifeboat/actions/workflows/versions.yml)) |
| **A backup survives an update of virtax** | Backups made on 0.1.23 were brought back on new servers with 0.1.26, 37 times: 5 went on with their memory. 32 could not, because the processor lacked something: refused with the reason, and started from their disks when told to ([results](proof/github-from-0.1.23-to-0.1.26-2026-12-29.jsonl)) |
| **Nothing that was in the backup is lost** | In those 1,020 rounds the shop's database held 4,118,889 orders in all when counted after each restore: 0 missing. An unfinished purchase was still open and could be finished, all 1,020 times |
| **Connections between machines survive** | The app's one connection to the database, never opened again by the app, had 0 errors in 1,020 rounds |
| **It works on another server, not only the same one** | 48 restores on newly made servers with their own virtax and keys: 18 went on with their memory. **30 could not, because the processor differed**: each was refused with the reason, and then started from its disks when told to, with every order that was in the backup ([results](proof/github-new-server-2026-12-28.jsonl)) |
| **Large machines too** | 10 GB of memory with 6 GB of random data in it, and 6 GB more on disk: every byte the same, paused for 0.23 s ([results](proof/github-big-machines-2026-12-28.jsonl)) |
| **Customers hardly notice a backup** | All machines stand still together for 0.25 s (median of 1,020; longest 0.93 s) on virtax 0.1.23, and for 0.17 s (median of 208; longest 0.36 s) on 0.1.26 |
| **Seconds are lost, not hours** | A backup every 5 s, with test starts beside it: 14 backups in 70 s, each done in 2.4 to 3.5 s ([log](proof/every-5-seconds-2026-12-28.log)). virtax's pool limits for how long: see [What it costs](#what-it-costs) |
| **A backup is known to work before it is needed** | Lifeboat starts a cut-off copy of it and looks. 42 of 42 proved good in 20 minutes on a schedule ([log](proof/schedule-2026-12-27.log)) |
| **A damaged or changed backup is refused** | 2,736 changes to a store: every one that touched something a backup needs was refused ([test](tests/attacks.rs)) |
| **It runs without an account of ours, or any service** | One program, open source, your own storage: a folder or an S3 bucket |

## Proof that it works

**On public servers.** Measured on 28 December 2026 by GitHub's own servers, each of which set up virtax, started the shop described below, backed it up, wiped it and brought it back, 60 times ([run](https://github.com/Milliebanned/lifeboat/actions/runs/52307514318)).

| What | Result |
|---|---|
| Rounds that were right in everything | 1,020 of 1,020 ([results](proof/github-same-server-2026-12-28.jsonl)) |
| Time to bring the server back | 11.6 s at best, 14.4 s in the middle, 26.5 s at worst |
| Time for a backup | 2.9 to 18.8 s, 7.5 s in the middle |
| Left in virtax after the wipes | Nothing |
| Processors | AMD EPYC 7763, 9V74 and 9V45; Intel Xeon 8370C, 8573C and 6975P-C |
| To another server: same model of processor | 11 of 11 went on, in 12.1 to 18.3 s ([results](proof/github-new-server-2026-12-28.jsonl)) |
| To another server: a newer AMD, or from the 7763 to the 9V74 | 7 of 7 went on |
| To another server: Intel to AMD, AMD to Intel, or an older model | 30 of 30 refused, with the missing features named, in 11.4 to 20.2 s. With `--or-fresh` all 30 started from their disks in 31.9 to 42.2 s |
| A machine of 10 GB, 12 GB of it random | Backup 233.5 s, paused 0.23 s, restore 243.4 s, every byte the same |
| A machine of 4 GB, 4 GB of random data | Backup 43.3 s, paused 0.12 s, restore 57.3 s, every byte the same |

**On virtax 0.1.26.** Measured on 29 December 2026, the day it was released, in the same way ([run](https://github.com/Milliebanned/lifeboat/actions/runs/52589393094), [results](proof/github-virtax-0.1.26-2026-12-29.jsonl)). A fourth machine was switched off this time.

| What | Result |
|---|---|
| Rounds that were right in everything | 208 of 208 |
| Time to bring the server back | 13.0 s at best, 17.8 s in the middle, 22.3 s at worst |
| Time for a backup | 4.7 to 10.5 s, 8.0 s in the middle |
| How long the machines stood still | 0.09 to 0.36 s, 0.17 s in the middle |
| The same, in backups of the same machines seconds apart, 96 of them | 0.11 to 0.59 s, 0.21 s in the middle |
| Orders counted after the restores | 249,599, none missing |
| The switched-off machine | Switched off after each of the 208 restores. At the end it was started on each of the 16 servers, and its files were the same |
| A machine of 10 GB, 12 GB of it random | Backup 135.1 s, paused 0.07 s, restore 199.8 s, every byte the same |
| Backups made on 0.1.23, brought back on new servers with 0.1.26 ([results](proof/github-from-0.1.23-to-0.1.26-2026-12-29.jsonl)) | 5 of 37 went on with their memory, in 22.8 to 23.5 s. 32 were refused, with the missing features named, and started from their disks with `--or-fresh`. In one of these the model had the same name, but that server offered fewer features |

**A real server, deleted.** On 28 December, with two servers at [boxd](https://boxd.sh) and the backups in Cloudflare R2. Lifeboat 0.2.0 was installed with the one line above ([log](proof/real-server-deleted-2026-12-28.log), [script](proof/lose-a-server.sh)).

| When (UTC) | What |
|---|---|
| 21:01:00 | The last backup: 7.2 s, machines paused for 0.12 s. 305,790 orders just before it |
| 21:01:16 | The new server reads all of it back from the bucket: sound |
| 21:02:04 | **The old server is destroyed** at its provider |
| 21:02:07 | `lifeboat restore` on the new server |
| 21:02:46 | All three machines run: same memory, 305,903 orders and more coming, none missing, 0 connection errors, the website answers |

What this does not show: the new server was ready and waiting, with virtax on it and the same model of processor. The orders of the 54 s between the last backup and the deletion are gone, as they would be: what is lost is the time since the last backup. The log's `all good: false` comes from the script expecting this shop's unfinished purchase to be still open. It had been finished in an earlier test, and its row was there before and after.

**In a bucket.** Measured on 28 December in Frankfurt with an S3 storage on the same server.

| What | Result |
|---|---|
| The first backup of the shop, and the next ones | 4.4 s, then 0.6 s |
| Everything read back and checked | 943.5 MB in 0.7 s |
| Wiped and brought back from the bucket | 12.5 s, same memory |
| The storage ended in the middle of a backup | Tried 6 times, then said so. No half backup was left, the machines ran, and the next backup was whole |
| Lifeboat killed in the middle of a backup | The same |
| An object removed from the bucket | `verify` refused and named it |
| The same shop from Frankfurt to Cloudflare R2, a real bucket elsewhere | 21.7 s for the first backup, 4.0 and 4.2 s for the next, machines paused for 0.13 to 0.14 s. All 9 machine backups read back and checked: 1,892 MB in 46.7 s |
| A wrong key for the storage, no such bucket | Refused, with the storage's own words |

**Backing up.** Measured on 27 December 2026 on one small server (2 CPUs, 8 GB, virtax 0.1.23), with one running machine of 256 MiB memory and a 10 GiB disk.

| What | Result |
|---|---|
| First backup | 5.7 s, 169.2 MB read, 86.5 MB stored |
| Second backup, seconds later | 0.7 s, 0.2 MB stored |
| Disk from the backup against virtax's own copy of the same moment, all 10,737,418,240 bytes | Identical. SHA-256 of both: `ba01f8f5ef9db3efcc92f9222e327235b046e506f2d539f6dfbe0a348669beb3` |
| 11 backups in a row, with the same memory pages and disk blocks rewritten before each; backups 3, 7 and 11 written out | Each held its own round in all 111 pages checked, in memory and on disk, and nothing later |
| On that real store: a bit changed, a piece deleted, cut or swapped, the newest backup deleted or replaced by an older one | All refused, by `verify` and by `extract` |
| An older backup deleted | `verify` refused; the newest backup, which does not need it, still came out |

**Losing the whole server.** Measured the same day with a small shop of three machines: a website (nginx), an app and a Postgres database. The app sends one order after another to the database through a single connection that it never opens again, and has begun a purchase that it has not finished. The shop was backed up on one server and brought back on a second, new one with its own virtax cluster and keys. Only the backups and the key went across.

| What | Result |
|---|---|
| The whole shop lost and brought back 20 times on the new server, from five backups taken while it took orders ([results](proof/server-rounds-2026-12-27.jsonl), [script](proof/server-rounds.sh), [the shop](proof/shop.sh)) | Right all 20 times. 19 rounds took 16.3 to 19.1 s. **One took 36 minutes**, see below |
| The same 20 times after that was mended, with the helper's disk made beforehand, on the first server after it was emptied ([results](proof/server-rounds-fixed-2026-12-27.jsonl), [script](proof/server-rounds-fixed.sh)) | Right all 20 times, 16.8 to 19.4 s |
| The orders, in all 40 rounds | More than 228,000 each time, none missing, and new ones kept coming |
| The one connection from app to database, in all 40 rounds | Never broke |
| The purchase that was begun before the backup, in all 40 rounds | Was still open, unseen by others, and was then finished |
| The website, in all 40 rounds | Answered |
| A registry that refuses the helper's image | Given up after 30 s, and the next one is asked. When none gives it, nothing is left behind |
| How long the machines stood still for a backup | 0.22 to 0.43 s for the ten backups of these rounds; the longest seen that day was 1.06 s |
| How long a backup took | 8.5 s for the first into an empty store, 1.0 to 5.0 s for later ones |
| `kill -9` while the machines were paused for a backup, twice; Ctrl-C once | All three machines went on by themselves each time; the next backup removes what was left in virtax |
| `kill -9` while the disks were written on the new server | The next `restore` removed what was left, the unencrypted copy of the memory first, and brought everything back |
| Ctrl-C at the same place | Nothing left behind |
| `kill -9` in the middle of a hand-over | That machine is called `NAME-unfinished`, and Lifeboat says how to remove it; the others came back |
| One machine's address already taken by a stranger | The other two came back, with the reason for the third. After the stranger was gone, `restore` brought only that one |
| One machine lost, the others still there | Only that one was brought back, and the public port led to it again |
| A machine its owner had paused | Came back paused |

**The slow round.** Each restore then downloaded the helper's image once for every machine, and waited for it without a limit. When a registry refuses because too much was downloaded, virtax asks again for ever, with longer and longer pauses. That is most likely what happened: the server was removed before its log was read. Now there is one download for each restore, a limit on every wait, other registries to turn to, and a way to need none.

**Proving backups.** Measured the same day on a server in Frankfurt (8 CPUs, 32 GB), with the same shop running and taking orders beside its copies.

| What | Result |
|---|---|
| As a systemd service for 20 minutes, a backup every 30 s ([log](proof/schedule-2026-12-27.log)) | 43 backups. 42 of 42 proved good; the service was ended during the last proof. The real machines were paused for 0.12 to 1.14 s |
| How long that took | 0.7 to 2.6 s for a backup of three machines, 14.6 to 18.4 s for a proof, and 29.0 s once |
| Then everything was wiped and brought back from the last proved backup | 12.2 s. Same memory, more than 229,000 orders, none missing, the connection never broke, and the shop answered at its public port |
| From inside a copy: the real database, the internet | Both out of reach. The real app reached both with the same commands |
| The real database during a proof, asked 300 times who is connected to it | Only ever its own app |
| The copied app looks for the copied database by its name | Finds it |
| A machine whose own check fails | `NOT GOOD`, with the reason. A `restore` then warns, and names the newest backup that did prove good |
| One bit changed in a backup | `NOT GOOD`: it names the damaged piece |
| A backup made while a proof runs | Has the three real machines in it, and no copies |
| `kill -9` in the middle of a proof | The next proof or restore removes what was left |
| `kill -9` in the middle of a hand-over, 3 times | virtax still reached all real machines at once; the next backup puts everything back |
| Lifeboat ended or killed 16 times while machines were being paused | All three ran again within 0.33 s each time, and stayed so |
| The same with every process of the service killed at once, 5 times | Once they ran on. Four times they **stayed paused until the next backup**, which let them go on. systemd starts it again after 30 s |

These tests found four faults, which are mended. A process of Lifeboat that proved many backups kept some files open each time. After 23 proofs it had no more, and stood on between virtax and its machines: they ran on, and virtax no longer reached two of them. Now it closes them, and never stands at a machine that already runs. The numbers above are from the run after that was mended. In that run Lifeboat's own memory grew to about 640 MB; since then it stays at about 50 MB, seen over some 35 s of back-to-back rounds. A machine without a shell was taken for dead after its restore, and removed. When Lifeboat was ended in the middle of a pause, virtax held the machines still for 30 s, because their unfinished points were removed too early. And when it was killed while a request to pause was on its way, that machine stayed paused.

**Bringing one machine back.** Measured the same day. The machines were backed up on one server and restored on a second one with its own new virtax cluster and its own keys. Only the backups and the key went across.

| What | Result |
|---|---|
| A web server with a counter in memory (1 CPU, 256 MiB) | Went on from the moment of the backup, in the same process, at the same address |
| A machine that writes numbered orders without pause (2 CPUs, 512 MiB, two disks, two networks, rules for what it may send) | Went on. More than 12,500 orders, none missing and none twice |
| Afterwards, on the new server | Pause and resume, a restart of virtax's worker, the internet, the right time, a new backup, stop and start: all worked |
| 20 rounds in a row, each on an emptied cluster, the two machines in turn ([results](proof/restore-rounds-2026-12-27.jsonl), [script](proof/restore-rounds.sh)) | 20 of 20 good. 5.4 to 5.6 s for the web server, 6.6 to 7.1 s for the other |
| Address already taken, memory that cannot be written, Ctrl-C | Refused or stopped, with nothing left behind |
| Lifeboat killed (`kill -9`) in the middle of the hand-over | virtax then starts the machine anew, without its memory. It is called `NAME-unfinished`, and the next restore says what to do. |

The tests go further on a small pool made for them: 2,736 changes to the 48 objects of a store with two backups (bits flipped, cut, emptied, lengthened, removed, and each exchanged for every other). Every change to something a backup needs was refused. The other objects are shortcuts that only save time, and spoiling them does no harm. Damaging the pool itself 240 times never led to a wrong backup. The record of a whole server is tested the same way: with it or one of its backups removed, changed or exchanged, it does not open.

## What went wrong, and what was done

A test that finds nothing has not looked. These are the faults our own tests found, and all of them are mended:

| Fault | Now |
|---|---|
| An agent restored a backup 3 minutes older than the newest, because only the older one was proved | Lifeboat tells agents to take the newest: a restore checks all of it first |
| Backups one right after another: after 107 of them, in under 5 minutes, virtax's pool was full, and the database machine **stayed paused** ([log](proof/non-stop-until-full-2026-12-28.txt), where lines without times are failures) | Lifeboat looks for room first and refuses while everything still runs |
| `restore` met a switched-off machine of the same name, passed it over, and said that the whole server ran | It says `NOT RESTORED`, and why |
| A database that wrote for 50 minutes without a backup could not be backed up any more: virtax had given back an old piece of its log, and Lifeboat took the leftover for damage | Leftovers are told from what is in use. What is missing is still refused ([test](tests/attacks.rs)) |
| On another processor virtax started machines anew, without their memory, and `restore` called that a success | Refused, unless you ask for it with `--or-fresh`, and then marked `STARTED FRESH` |
| One restore took 36 minutes, waiting for a registry | Limits on every wait, and three registries |
| After 23 proofs in one process virtax no longer reached two machines | Lifeboat never stands between virtax and a machine that runs |
| On virtax 0.1.26 the machines stood still for over 2 seconds in some backups: Lifeboat waited until virtax had stored the points | They go on once their moment is fixed, and nearly all is stored before they are paused: 0.36 s at most in 208 rounds |
| On a server that is backed up again and again, the machines stood still for over 6 seconds in some backups: virtax merges a machine's memory after eight captures, and a paused machine waited for that. The rounds above start from fresh machines and never got there | The merge happens before anything is paused, and a pause that drags on is ended and tried anew. 0.14 s at most in 20 backups with 16 merges between them, where the version before took 6.1 s ([log](proof/merges-2026-12-29.txt)). A test makes virtax merge at every change |
| A machine that had been switched off came back running: virtax calls a new machine stopped for an instant before it starts it | It is kept from starting until virtax itself wants it stopped. Each test round looks |
| An agent over ssh, and the systemd service, did not find `vx` where virtax's own installer puts it for root. Our test servers had it elsewhere | Lifeboat finds it there, and otherwise says how to install it. [A test](proof/rounds/readme.sh) now follows this README word for word, by hand, as a service and as an agent |
| `lifeboat verify db` did not take a machine's name, although this README said so | It does |
| Killed at the wrong moment, a machine stayed paused | It goes on by itself, or at the next backup |

## How it uses virtax

- **Points** give memory, disks and processor state of one moment, while the machine runs on.
- **Points of paused machines.** virtax can capture a machine that is paused, so all of them can be captured in one state. Lifeboat captures them twice while they still run: the first stores most of what they wrote, the second what they wrote during the first. When virtax is about to merge the layers of a machine's memory, Lifeboat waits for that first. Then it captures them while they are paused, with next to nothing left to store. It lets them go on when virtax has saved their state and frozen their memory, and virtax stores the points after that. Another small process lets the machines go on. It does so too when Lifeboat is killed.
- **Frozen layers** never change, so a layer that was stored once is never read again. That is what makes later backups small.
- **The order of layers comes from virtax, never from their names.** virtax merges old memory layers and gives the result a newer name, so sorting by name would bring back old memory. All three backups checked above had layers whose names were out of order. If virtax's record does not show exactly our own capture, Lifeboat tries again, and then refuses.
- **The hand-over.** virtax keeps spare monitors ready and hands each new machine to one of them. For the seconds of a restore, Lifeboat stands between the two and passes everything on untouched, except for the one machine it waits for: it writes that machine's memory through virtax's host module and adds the saved state to the request. If that fails, the request never goes on, so a machine is not started anew by mistake. It only stands at monitors that have no machine yet, so whatever becomes of Lifeboat, virtax still reaches the machines that run.
- **Machines that are switched off.** virtax starts every machine it makes. For one that was off, Lifeboat keeps that start from ever reaching a monitor, and stops the machine: nothing in it runs until you start it.
- A backup only reads virtax's pool. A restore writes disks through virtax itself, from a helper machine.

## How it is kept safe

- XChaCha20-Poly1305 for sealing and BLAKE3 for names, from published Rust libraries. No cipher of our own.
- Each object is bound to its store, its kind and its name, so one put in another's place does not open.
- Each backup names the contents of the one before it, and a whole server's record names the contents of its machines' backups, so one in the middle cannot be removed or exchanged unnoticed.
- The server remembers its newest backup beside the key (`.last`), so it is missed when it is gone.
- Only root can read the key and what a restore or `extract` lays out on the disk. Lifeboat warns when others can read the key.
- The libraries it is built from are compared with the [list of known holes](https://rustsec.org) at every change ([runs](https://github.com/Milliebanned/lifeboat/actions/workflows/versions.yml)).

**What it cannot see:** on a new server without that `.last` file, a store whose newest backups were removed looks like an older, sound store. Whoever can write to the store can also delete it: keep it where the server cannot delete, or keep a second copy. Whoever holds the store sees how many objects there are, their sizes and times.

## What is new

| | Database backup, such as [Akuda](https://github.com/linoxbt/Akuda) | virtax's points | **Lifeboat** |
|---|---|---|---|
| What is saved | One Postgres database | A machine | **Every machine of the server, those that run at one moment** |
| Which programs | Postgres | Any | **Any, unchanged** |
| What was in memory, open connections between machines | No | Memory, in the same pool | **Both** |
| Tools for an AI agent | None of its own (28 December 2026) | | **Yes, with tools that delete nothing** |
| When the server is gone | The database is restored | Gone too | **All machines go on elsewhere** |
| At most lost | Seconds: it sends the database's log all the time. **Better than Lifeboat here** | | The time between two backups |

If a Postgres database is all you have, a tool that sends its log is the better choice. Lifeboat is for everything else on the server as well.

**Other backup tools for AI agents exist, for other platforms.** Google Cloud's Backup and DR [lets an agent restore](https://docs.cloud.google.com/backup-disaster-recovery/docs/integrations/remote-mcp) a VM or a disk, and [its tools can delete backups too](https://docs.cloud.google.com/backup-disaster-recovery/docs/reference/mcp). Veeam's [announcement](https://www.veeam.com/blog/veeam-intelligence-mcp-server.html) calls its server read-only for now. Among about 120 public virtax hackathon projects whose READMEs we searched on 28 December, three others name MCP, and none of them for backup. So an agent that restores is not new in itself. New here is what comes back: the whole virtax server, still running.

The closest projects:

| | Difference |
|---|---|
| virtax points and copies | Stay in the same pool |
| [Ferry](https://github.com/iftikar0016/ferry) | The closest project. It turns a running machine into an encrypted link that a browser or another cluster can go on from, or moves it, and also sends only what changed. Ferry is for sharing and moving one machine. Lifeboat is for losing the server: all machines at one moment, with the connections between them, a history of backups under one key, a check that says when any of them is missing or was changed, and a test start of each one |
| A backup of the machines' disks | The machines start again after a restore. Lifeboat brings back the memory and the running programs too, and all machines of one moment ([more](#more-than-a-copy-of-the-disks)) |
| Backup programs inside a machine | Copy files, not running programs |

Ferry showed before us that a machine can go on in another virtax cluster with its memory. The code here is our own; the credit for being first is Ferry's.

## Tests and code

```bash
cargo test                          # 61 tests on Linux, about two minutes
cargo test --release -- --ignored   # exchanges every object for every other one
```

| File | What is in it |
|---|---|
| `src/format.rs` | virtax's storage records |
| `src/pool.rs` | Reads whole layers from the pool and checks them |
| `src/part.rs` | Runs of data, and laying layers over each other |
| `src/store.rs` | The encrypted store, in a folder or a bucket |
| `src/bucket.rs` | Speaks S3: signs, sends, lists, tries again |
| `src/backup.rs` | One machine at one moment: store, check, write out |
| `src/server.rs` | A whole server: which backups belong together, ports, host names, and bringing all of it back |
| `src/restore.rs` | Makes the machine again, and removes everything if that fails |
| `src/handover.rs` | Stands between virtax and its monitors for the one machine |
| `src/prove.rs` | Starts copies of a backup, cut off, looks at them and removes them |
| `src/mcp.rs` | What an AI agent can ask for |
| `src/region.rs` | Writes memory through virtax's host module; the only unsafe code |
| `src/virtax.rs` | What virtax says belongs to a machine, and in which order |
| `tests/attacks.rs` | Damage, loss, exchange and wrong order |

## What a backup covers

- A machine goes on only on a processor with all the features it was shown (see [How to run it](#how-to-run-it)); elsewhere it can only start fresh from its disks. Lifeboat says so while restoring.
- Machines with secrets from virtax's stores, guest services or an EVPN network are not restored, with the reason. A backup warns of it.
- Machines that run, are paused or are switched off are backed up. Hibernated ones are not, nor are disks no machine has, SSH gateways, DNS zones, stores of secrets and registry credentials. A backup lists what it leaves out. A certificate you brought yourself has to be brought again.
- Connections between the machines stay open. Those from outside, for example a visitor's, are not carried over.
- It is made for one server with all of virtax on it.
- A proof runs on the same server, so it needs room there for a copy of every machine. Copies have other addresses than the real machines: connections between them are not kept as in a restore, and a program that knows another machine only by its address does not find it.
- A proof without a check of yours says that the machine went on, and not that its programs are well.
- The largest machine in the tests had 10 GB of memory.
- A bucket has no lock: two servers must not write to one folder of it.
- Removing old backups: with a schedule, the store grows until you make room. In the 20 minutes above it grew by 338 MB.
- Room in virtax's pool is not given back while a machine runs (see [What it costs](#what-it-costs)).
- It is for x86-64 machines started from container images.

## Licence

[Apache-2.0](LICENSE)
