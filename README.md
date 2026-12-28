# Lifeboat

**Lose the whole server. Get every machine back on a new one, still running.**

Lifeboat is off-site backup for [virtax](https://virtax.dev). It is for people who run other people's machines on a small virtax cluster and need a copy of them somewhere else. One command copies every running machine of a server at the same moment: memory, disks and processor state, encrypted before they leave it. One command starts them all again on another server where they left off: same memory, same programs, same addresses, and the connections between them still open. It refuses to restore anything that is missing or was changed. And it does not wait for the disaster to find out: on a schedule, it backs up and then starts a copy of every backup, cut off from everything, to prove that it comes back.

> **Where it stands (27 December 2026).** Working today: backing up a whole server or one machine, the encrypted store, checking it, a schedule, a test start of every backup, and starting everything again on a new server. See [What is not finished](#what-is-not-finished).

## The problem

- virtax can bring a disk in, but has no command to take one out. A small hosting service asked for this: *"no supported way to get the bytes out"* ([boxd-sh/virtax#2391](https://github.com/boxd-sh/virtax/issues/2391)).
- virtax's own guide says to copy its state and its pool at the same quiet moment, ["with every machine stopped or hibernated"](https://docs.virtax.dev/setup/backups.md).
- Backups are a target. Of organisations hit by ransomware, 94% said the attackers went for their backups too, and 57% of those attempts worked ([Sophos](https://www.sophos.com/en-us/blog/the-impact-of-compromised-backups-on-ransomware-outcomes), survey of 2,974 people, early 2024).
- Nearly one in four organisations have never tested a full recovery ([Arcserve](https://www.arcserve.com/blog/7-data-resilience-statistics-for-2027-it-planning)).

## Who it is for

| Who | What they do with it |
|---|---|
| **Someone hosting machines for customers on one virtax cluster** (the main user) | Keeps an encrypted copy of the whole server somewhere else, and brings every machine back on a new one |
| A team running its own services on virtax | Keeps a history of a machine, and reads its disk or memory at an earlier moment |

## Why use it

virtax's points and disk copies are fast, but they stay in the same pool: lose the pool and they are gone. A backup program inside each machine copies files, not running programs, and has to be set up in every machine. Lifeboat works from outside, needs nothing in the machine, and keeps what the programs had in memory. It is free. It costs you storage for the backups, and a key you must keep safe.

## How it works

1. **Capture.** Lifeboat pauses all machines together for about a quarter of a second, asks virtax for a point of each, and lets them go on. So the copy is of one moment: what one machine has sent, the other has received. (One machine alone is not even paused by Lifeboat.)
2. **Read.** It reads the point's frozen layers straight from virtax's storage pool, checking virtax's own checksums on all the data it takes.
3. **Seal.** Data is cut into pieces of up to 1 MiB, compressed, encrypted and stored. Layers and pieces the store already has are not sent again.
4. **Let go.** The points are removed from virtax. One record says which backups belong together, and which public ports and host names led to them.
5. **Bring back.** `restore` checks the whole backup first. Then virtax itself makes the networks, the disks and the machine, and Lifeboat gives that machine its memory and processor state in the moment virtax starts it. From then on it is an ordinary virtax machine. The public ports and host names are made again and lead to the new machines.

6. **Prove.** `prove` does the same beside the real machines, with copies: in networks of their own, at other addresses, with nothing allowed out and no public port. It looks whether each copy went on, in place of starting anew, and runs the check its owner gave it. Then it removes the copies and keeps the result with the backup.

If a machine cannot come back, what was made of it is removed again, the others still come back, and Lifeboat says what is missing and why. Run it again and it brings only what is not there yet. `verify` reads every byte of the backups back at any time.

## How to run it

You need a virtax 0.1.23 server on x86-64 Linux with `vx` set up, and root (the pool is only readable by root). This downloads the newest release, checks its SHA-256 and puts one program, `lifeboat`, in `/usr/local/bin`:

```bash
curl -fsSL https://github.com/Milliebanned/lifeboat/releases/latest/download/install.sh | sh
```

Or build it yourself, with a C compiler and Rust 1.86 or later:

```bash
git clone https://github.com/Milliebanned/lifeboat
cd lifeboat
cargo build --release
sudo install target/release/lifeboat /usr/local/bin/
```

Run it on the server, as root, with `vx` able to reach your cluster:

```bash
export LIFEBOAT_STORE=/mnt/elsewhere/backups LIFEBOAT_KEY=/root/lifeboat.key
lifeboat init                      # makes the store, and a key if there is none
lifeboat backup                    # every running machine, public ports and host names
lifeboat backup shop               # or one machine, by name or id
lifeboat prove                     # start a copy of the newest backup, look at it, remove it
lifeboat list                      # says of each whole backup whether it was proved
lifeboat verify                    # every backup, or name one
lifeboat extract shop --to ./shop  # its newest backup, as files
```

**On a schedule.** This backs up and proves every 15 minutes, until it is ended. `--on-trouble` runs a command when a backup fails or does not prove good, with the reason in `LIFEBOAT_TROUBLE`:

```bash
lifeboat run --every 15m --on-trouble 'echo "$LIFEBOAT_TROUBLE" | mail -s "backup trouble" you@example.com'
```

[examples/lifeboat.service](examples/lifeboat.service) runs it as a systemd service.

**Your own check.** Whether a program came back well, only its owner can say. Give a machine a label with a command for its shell. It is run in the copy, never in the real machine, and has 30 seconds to succeed:

```bash
vx machine update db --label "lifeboat.check=pg_isready -U postgres"
```

On a new server with virtax and `vx` set up, with the backups and the key at hand:

```bash
lifeboat restore                   # the whole server, from its newest backup
lifeboat restore shop              # or one machine
lifeboat restore --or-fresh        # machines that cannot go on here start from their disks
```

**The new server's processor matters.** A machine's memory can only go on where the processor has every feature the machine was shown. The same model is the safe choice; another make, or an older model, is usually refused. Lifeboat then says which features are missing, removes what it made of that machine, and does not pretend. With `--or-fresh` such a machine starts from its disks instead, as after a power cut: what was written to disk is there, what was only in memory is not, and Lifeboat marks it `STARTED FRESH`.

It prints each new machine's id. A machine has the address, disks, networks and settings it had. Public ports keep their numbers, on the new server's own address. For host names it prints where to point the DNS record; their certificates are issued anew. Restoring needs a small helper machine that writes the disks. Its image is downloaded once for each restore, from the first of three registries that gives it (`--helper` names others). To restore without the internet, make its disk beforehand:

```bash
vx disk from-image docker.io/library/busybox:1.37 --name lifeboat-helper
```

| Variable | What it is |
|---|---|
| `LIFEBOAT_STORE` | The folder for backups, for example a mounted disk from another server (or `--store`) |
| `LIFEBOAT_KEY` | The key file (or `--key`) |
| `VIRTAX_API`, `VIRTAX_API_KEY` | Used by `vx` to reach your cluster |

**Keep a copy of the key away from the server.** Without it nobody can read the backups, you included.

## Proof that it works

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

## How it uses virtax

- **Points** give memory, disks and processor state of one moment, while the machine runs on.
- **Points of paused machines.** virtax can capture a machine that is paused, so all of them can be captured in one state. Lifeboat captures them once while they still run, which stores most of what they wrote, and then again while they are paused, when little is left to do. Another small process lets the machines go on. It does so too when Lifeboat is killed.
- **Frozen layers** never change, so a layer that was stored once is never read again. That is what makes later backups small.
- **The order of layers comes from virtax, never from their names.** virtax merges old memory layers and gives the result a newer name, so sorting by name would bring back old memory. All three backups checked above had layers whose names were out of order. If virtax's record does not show exactly our own capture, Lifeboat tries again, and then refuses.
- **The hand-over.** virtax keeps spare monitors ready and hands each new machine to one of them. For the seconds of a restore, Lifeboat stands between the two and passes everything on untouched, except for the one machine it waits for: it writes that machine's memory through virtax's host module and adds the saved state to the request. If that fails, the request never goes on, so a machine is not started anew by mistake. It only stands at monitors that have no machine yet, so whatever becomes of Lifeboat, virtax still reaches the machines that run.
- A backup only reads virtax's pool. A restore writes disks through virtax itself, from a helper machine.

## How it is kept safe

- XChaCha20-Poly1305 for sealing and BLAKE3 for names, from published Rust libraries. No cipher of our own.
- Each object is bound to its store, its kind and its name, so one put in another's place does not open.
- Each backup names the contents of the one before it, and a whole server's record names the contents of its machines' backups, so one in the middle cannot be removed or exchanged unnoticed.
- The server remembers its newest backup beside the key (`.last`), so it is missed when it is gone.

**What it cannot see:** on a new server without that `.last` file, a store whose newest backups were removed looks like an older, sound store. Whoever can write to the store can also delete it: keep it where the server cannot delete, or keep a second copy. Whoever holds the store sees how many objects there are, their sizes and times.

## What is new

| | Difference |
|---|---|
| virtax points and copies | Stay in the same pool |
| [Ferry](https://github.com/iftikar0016/ferry) | The closest project. It turns a running machine into an encrypted link that a browser or another cluster can go on from, or moves it, and also sends only what changed. Ferry is for sharing and moving one machine. Lifeboat is for losing the server: all machines at one moment, with the connections between them, a history of backups under one key, a check that says when any of them is missing or was changed, and a test start of each one |
| Backup programs inside a machine | Copy files, not running programs |

Ferry showed before us that a machine can go on in another virtax cluster with its memory. The code here is our own; the credit for being first is Ferry's.

## Tests and code

```bash
cargo test                          # 42 tests, about a minute
cargo test --release -- --ignored   # exchanges every object for every other one
```

| File | What is in it |
|---|---|
| `src/format.rs` | virtax's storage records |
| `src/pool.rs` | Reads whole layers from the pool and checks them |
| `src/part.rs` | Runs of data, and laying layers over each other |
| `src/store.rs` | The encrypted store |
| `src/backup.rs` | One machine at one moment: store, check, write out |
| `src/server.rs` | A whole server: which backups belong together, ports, host names, and bringing all of it back |
| `src/restore.rs` | Makes the machine again, and removes everything if that fails |
| `src/handover.rs` | Stands between virtax and its monitors for the one machine |
| `src/prove.rs` | Starts copies of a backup, cut off, looks at them and removes them |
| `src/region.rs` | Writes memory through virtax's host module; the only unsafe code |
| `src/virtax.rs` | What virtax says belongs to a machine, and in which order |
| `tests/attacks.rs` | Damage, loss, exchange and wrong order |

## What is not finished

- A machine goes on only on a processor with all the features it was shown (see [How to run it](#how-to-run-it)); elsewhere it can only start fresh from its disks. Lifeboat finds this out while restoring, not before. Other virtax versions are not tested.
- Machines with secrets from virtax's stores, guest services or an EVPN network are not restored, with the reason. A backup warns of it.
- Stopped machines are not backed up, only running and paused ones. Neither are disks no machine has, SSH gateways, DNS zones, stores of secrets and registry credentials. A backup lists what it leaves out. A certificate you brought yourself has to be brought again.
- Connections between the machines stay open. Those from outside, for example a visitor's, are not carried over.
- One server with all of virtax on it. A cluster of several servers is not tested.
- A proof runs on the same server, so it needs room there for a copy of every machine. Copies have other addresses than the real machines: connections between them are not kept as in a restore, and a program that knows another machine only by its address does not find it.
- A proof without a check of yours says that the machine went on, and not that its programs are well.
- The largest machine tested had 512 MiB of memory.
- Stores in S3-compatible buckets. Today a store is a folder.
- Removing old backups: with a schedule, the store grows until you make room. In the 20 minutes above it grew by 338 MB.
- Each backup leaves virtax one more layer under a disk that was written to. The database machine had 252 layers at the end of that run, and nothing was slower for it. More are not tested.
- Only x86-64 machines started from container images have been tested.

## Licence

[Apache-2.0](LICENSE)
