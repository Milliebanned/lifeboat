#!/usr/bin/env python3
"""Writes every page but the front one from the texts below and the logs in proof/: python3 site/build.py"""
import html, json, pathlib, re

HERE = pathlib.Path(__file__).parent
REPO = "https://github.com/Milliebanned/lifeboat"
INSTALL = f"curl -fsSL {REPO}/releases/latest/download/install.sh | sh"


def code(text):
    return f'<div class="code"><button class="copy">Copy</button><pre><code>{html.escape(text.strip())}</code></pre></div>'


def table(head, *rows):
    line = lambda cells, tag: "<tr>" + "".join(f"<{tag}>{cell}</{tag}>" for cell in cells) + "</tr>"
    return f'<div class="scroll"><table><thead>{line(head, "th")}</thead><tbody>{"".join(line(row, "td") for row in rows)}</tbody></table></div>'


VX = "curl -fsSL https://storage.googleapis.com/virtax-releases/install-vx.sh | VIRTAX_INSTALL_DIR=/usr/local/bin sh"
AGENT = "claude mcp add lifeboat -- ssh root@your-server 'set -a; . /etc/lifeboat.env; exec lifeboat mcp'"
PAGES = [
("index", "What Lifeboat is", "Lifeboat allows your AI agent and you to back up a whole virtax server somewhere else, test that the backup works, and, when the server dies, bring every machine back on a new one, still running.", f"""
<p>virtax can copy a machine in a moment, but the copy stays on the same server. Lose the server and the copy is gone too. Lifeboat carries every machine off the server, encrypted, to a folder or an S3 bucket of yours.</p>
<p>When you bring them back, they do not start from zero. Each machine gets its memory, disks and processor state, so its programs go on where they were, and connections between the machines are still open.</p>
<h2>More than a copy of the disks</h2>
{table(["", "With a copy of the disks", "With Lifeboat"], ["<b>After a restore</b>", "Machines boot again. What was only in memory is gone", "Programs go on in the middle of their work"], ["<b>Connections between machines</b>", "Cut", "Still open"], ["<b>The whole server</b>", "Machines copied one after another, of different moments", "All running machines at one moment"], ["<b>Bringing it back</b>", "Machine by machine, then networks and ports by hand", "One command: machines, networks, addresses, public ports and host names"], ["<b>Your AI agent</b>", "Often works through a shell, which can also delete the backups", "Has tools of its own, which delete nothing"], ["<b>Knowing that it works</b>", "Checksums of the bytes", "A cut-off copy is started and looked at"], ["<b>Every day</b>", "A schedule and an alarm to build yourself", "Both are built in"])}
<h2>Who it is for</h2>
<ul><li><b>You host machines for customers on a virtax server.</b> This is who it was made for.</li><li><b>Your team runs its own services on virtax,</b> and you want a history you can go back to.</li><li><b>You let an AI agent look after your server,</b> or you are that agent. Start at <a href="agents.html">For AI agents</a>.</li></ul>
<h2>What you need</h2>
<ul><li>A server with virtax 0.1.23 or newer on x86-64 Linux, and root on it</li><li>A place for the backups: an S3 bucket, or a folder that is not on this server</li><li>A safe place for one key file. Without the key, nobody can read the backups, you included</li></ul>
<h2>Where to go</h2>
{table(["You want to", "Go to"], ["Make your first backup", '<a href="install.html">Install and first backup</a>'], ["Never think about it again", '<a href="schedule.html">Back up on a schedule</a>'], ["Get a lost server back", '<a href="restore.html">Restore a server</a>'], ["Let Claude or another agent do it", '<a href="agents.html">For AI agents</a>'], ["Know what it cannot do", '<a href="limits.html">Limits</a>'])}
"""),
("install", "Install and first backup", "From nothing to a backup that has been started and proved.", f"""
<h2>Set up vx on the server</h2><p>virtax’s guide puts its command, <code>vx</code>, on your own computer. Lifeboat runs on the server, so it is needed there too. As root on the server:</p>{code("""
curl -fsSL https://storage.googleapis.com/virtax-releases/install-vx.sh | VIRTAX_INSTALL_DIR=/usr/local/bin sh
export VIRTAX_API=203.0.113.10
export VIRTAX_API_KEY=...
vx machine list
""")}<p><code>VIRTAX_API</code> is your server’s address. The key is in the file <code>.virtax-state/api-key</code>, in the folder where you ran <code>virtax-install</code>. When the last line lists your machines, or an empty table, all is ready.</p>
<h2>Install Lifeboat</h2><p>Still as root. This downloads the newest release, checks its SHA-256, and puts one program in <code>/usr/local/bin</code>.</p>{code(INSTALL)}
<h2>Say where backups go</h2><p>Put the settings in <code>/etc/lifeboat.env</code>. The schedule and AI agents read the same file. For a bucket:</p>{code('''
LIFEBOAT_STORE=s3://my-backups/server-1
LIFEBOAT_KEY=/root/lifeboat.key
AWS_ACCESS_KEY_ID=...
AWS_SECRET_ACCESS_KEY=...
AWS_REGION=auto
AWS_ENDPOINT_URL=https://storage.example.com
VIRTAX_API=...
VIRTAX_API_KEY=...
''')}<p>Leave out <code>AWS_ENDPOINT_URL</code> for Amazon’s own S3, and set your region. For a folder, such as a disk mounted from another server, leave out all four <code>AWS_</code> lines:</p>{code("LIFEBOAT_STORE=/mnt/elsewhere/backups")}<p><code>VIRTAX_API</code> and <code>VIRTAX_API_KEY</code> are the two from the first step. Then let only root read the file, and load it:</p>{code('''
chmod 600 /etc/lifeboat.env
set -a; . /etc/lifeboat.env; set +a
''')}
<h2>Make the store and the key</h2>{code("lifeboat init")}<div class="note"><b>Copy the key off this server now.</b> If the server is lost and the key was only there, the backups cannot be opened by anyone.</div>
<h2>Back up</h2>{code("lifeboat backup")}<p>This copies every machine, its public ports and its host names. Machines that run stand still together for about a quarter of a second. Those that are switched off stay off, and come back switched off. Add a name to back up only one machine: <code>lifeboat backup shop</code>.</p>
<h2>Prove it</h2>{code("lifeboat prove")}<p>Lifeboat starts copies from the backup, cut off from your real machines and from the internet, looks whether they go on, and removes them. If this says it is good, you have a backup.</p>
<p>Next: <a href="schedule.html">do this on a schedule</a>.</p>
"""),
("schedule", "Back up on a schedule", "Lifeboat backs up, starts each backup to prove it, and tells you when something is wrong.", f"""
<h2>Try it by hand</h2><p>This runs until you end it. You choose how often: <code>90s</code>, <code>15m</code>, <code>6h</code> or <code>1d</code>.</p>{code("lifeboat run --every 6h")}
<h2>Be told about trouble</h2><p>Give it any command. It runs when a backup fails or does not prove good, with the reason in <code>LIFEBOAT_TROUBLE</code>:</p>{code('''lifeboat run --every 15m --on-trouble 'echo "$LIFEBOAT_TROUBLE" | mail -s "backup trouble" you@example.com' ''')}
<h2>Keep it running</h2><p>As a systemd service, with the settings from <code>/etc/lifeboat.env</code>:</p>{code(f'''
curl -fsSL https://raw.githubusercontent.com/Milliebanned/lifeboat/main/examples/lifeboat.service -o /etc/systemd/system/lifeboat.service
systemctl enable --now lifeboat
''')}<p>It backs up every 15 minutes. Change that in the file’s <code>ExecStart</code> line.</p>
<h2>How often is sensible</h2><p>What happened since the newest backup is what you can lose. But each backup also takes room in virtax’s own pool, and gets it back only when the server is restored:</p>
{table(["A busy disk, backed up every", "Takes from virtax’s pool"], ["15 min", "6 GiB a day, up to 18"], ["1 min", "3.8 GiB an hour"], ["5 s", "45 GiB an hour"])}
<p>Lifeboat says when fewer than 500 more backups fit. When none fits, it stops before it pauses anything.</p><p>To back up more often than a proof takes, prove less often: <code>lifeboat run --every 1m --prove-every 1h</code>.</p>
<h2>Add your own check</h2><p>Lifeboat sees that a machine goes on. Whether your program is well, you know best. Give the machine a command; it is run in the copy, never in the real machine, and has 30 seconds to succeed:</p>{code('vx machine update db --label "lifeboat.check=pg_isready -U postgres"')}
"""),
("restore", "Restore a server", "Your server is gone. This is what you do.", f"""
<h2>Before you start</h2><ul><li>A new server with virtax 0.1.23 or newer, and <a href="install.html"><code>vx</code> on it</a>. Take <b>the same model of processor</b> if you can</li><li>Lifeboat on it: <a href="install.html">the same install line</a></li><li>Your key file, and the same <code>/etc/lifeboat.env</code>. Only <code>VIRTAX_API</code> and <code>VIRTAX_API_KEY</code> are the new server’s own</li></ul>
<p><b>Would you rather let an AI agent do it?</b> <a href="agents.html">Connect it to the new server</a> and tell it that the old one died.</p><h2>Bring everything back</h2>{code('''
set -a; . /etc/lifeboat.env; set +a
lifeboat list
lifeboat restore
''')}<p>Without a name it takes the newest backup of the whole server. Give a backup’s name for an older one, or a machine’s name for only that machine: <code>lifeboat restore shop</code>.</p>
<h2>Read what it says</h2>{table(["It says", "It means"], ["the whole server runs again", "Everything is back, with its memory"], ["<code>NOT RESTORED</code>", "This one did not come back, and here is why. The others did. Mend the cause and run it again: it brings only what is missing"], ["<code>STARTED FRESH</code>", "Started from its disks, without its memory, because you allowed it"], ["was here already", "A machine of that name runs here. It was left alone"])}
<h2>The processor is a different one</h2><p>Memory can only go on where the processor has every feature the machine was shown. If not, Lifeboat refuses and names what is missing. You can start those machines from their disks instead, as after a power cut. What was only in memory is lost:</p>{code("lifeboat restore --or-fresh")}
<h2>Afterwards</h2><ul><li>Point your DNS records to the new server. Lifeboat prints which</li><li>Public ports keep their numbers</li><li>Make a new backup right away</li></ul>
<h2>Only some files</h2><p>Write a machine’s memory and disks out as files, on any Linux machine with the key:</p>{code("lifeboat extract shop --to ./shop")}
"""),
("agents", "For AI agents", "Your server dies. You tell your agent. It brings everything back. Here is how to set that up for Claude, or any agent that speaks MCP.", f"""
<p>Lifeboat has an MCP server built in. The agent talks to it over your own SSH connection, so nothing new listens on your server. What the tools answer (names of machines and backups, sizes, times) goes to whoever runs your agent’s model, like anything else you show it.</p>
<h2>Connect it</h2><p>First <a href="install.html">install Lifeboat</a> with its settings in <code>/etc/lifeboat.env</code>. Then, on your own computer, for Claude Code:</p>{code(AGENT)}<p>For other agents, the same as a configuration file:</p>{code('''
{
  "mcpServers": {
    "lifeboat": {
      "command": "ssh",
      "args": ["root@your-server", "set -a; . /etc/lifeboat.env; exec lifeboat mcp"]
    }
  }
}
''')}
<h2>When the server is lost</h2><p>Get a new server with virtax, put Lifeboat, your key file and the same <code>/etc/lifeboat.env</code> on it (<a href="restore.html">what you need</a>), and connect your agent to it. Only <code>VIRTAX_API</code> and <code>VIRTAX_API_KEY</code> are the new server’s own. This time, allow it to restore:</p>{code("claude mcp add lifeboat-new -- ssh root@new-server 'set -a; . /etc/lifeboat.env; exec lifeboat mcp --allow-restore'")}<p>Then say it in your own words:</p><div class="note">My server died. You are connected to a new, empty one. Bring everything back, then tell me what came back and what I lost.</div><p>We tested exactly that 5 times in a row, with the smallest Claude model. Each time the whole server ran again, 52 to 62 seconds after the agent was told. <a href="../proof/agent.html">Read what it did</a>.</p>
<h2>Before that day, ask</h2><ul><li>“Is my server safely backed up right now?”</li><li>“Back it up before I upgrade the database, and prove the backup.”</li><li>“Check that nothing in last night’s backup was changed.”</li></ul>
<h2>What the agent can do</h2>{table(["Tool", "What it does", "Changes anything?"], ["<code>list</code>", "All backups, and whether each was proved", "No"], ["<code>backup</code>", "Backs up the whole server, or one <code>machine</code>", "Adds a backup. Machines pause for a fraction of a second"], ["<code>prove</code>", "Starts a cut-off copy of a <code>backup</code>, and removes it", "Only the copies"], ["<code>verify</code>", "Reads a <code>backup</code> back and finds damage", "No"], ["<code>restore</code>", "Brings a server or a machine back", "Makes machines. <b>Off unless you allow it</b>"])}
<h2>What it cannot do</h2><p>No tool deletes a backup or a machine, shows the key, or runs a command of the agent’s choice. Restoring is off. To allow it, end the command with <code>lifeboat mcp --allow-restore</code>.</p>
<div class="note"><b>This limits the tools, not the login.</b> An agent that can use your SSH key in other ways can do whatever that key can. To hold it to Lifeboat, give it a key of its own, and start that key’s line in <code>authorized_keys</code> with:{code('''restrict,command="set -a; . /etc/lifeboat.env; exec lifeboat mcp" ssh-ed25519 AAAA...''')}</div>
<h2>If you are the agent</h2><ol><li>Call <code>list</code> first. It says how old each backup is. One that was never proved is not yet known to work.</li><li>When the server was lost, <code>restore</code> the newest backup, also when it was never proved: all of it is checked before anything is made, and an older one loses more. Say when it was taken.</li><li>Before a risky change, call <code>backup</code>, then <code>prove</code>. Go on only if it is good.</li><li>Tell the person about <code>NOT GOOD</code>, <code>NOT RESTORED</code> and <code>STARTED FRESH</code> in those words, with the reason.</li><li>Do not <code>restore</code> unless the person asked for it. Ask again before <code>or_fresh</code>: it gives up what was only in memory.</li></ol><p>The whole manual as plain text: <a href="../llms.txt">llms.txt</a>.</p>
"""),
("commands", "All commands", "Every command and setting. <code>lifeboat help COMMAND</code> says the same on your server.", f"""
{table(["Command", "What it does"], ["<code>lifeboat init</code>", "Makes the store, and a key if there is none"], ["<code>lifeboat backup [MACHINE]</code>", "Backs up all machines, those that run at one moment, or one. <code>--keep-point</code> keeps the points in virtax too"], ["<code>lifeboat run --every 15m</code>", "Backs up and proves, again and again. <code>--prove-every 1h</code>, <code>--no-proof</code>, <code>--on-trouble COMMAND</code>"], ["<code>lifeboat prove [BACKUP]</code>", "Starts a backup, cut off, looks, and removes it"], ["<code>lifeboat list</code>", "All backups, and which were proved"], ["<code>lifeboat verify [BACKUP]</code>", "Reads one backup, or all, and finds what is missing or changed"], ["<code>lifeboat restore [BACKUP]</code>", "Brings a server or a machine back. <code>--name NEW</code>, <code>--or-fresh</code>"], ["<code>lifeboat extract BACKUP --to FOLDER</code>", "Writes memory, disks and state as files"], ["<code>lifeboat mcp</code>", "Lets an AI agent list, back up, prove and verify. <code>--allow-restore</code>"])}
<h2>Naming a backup</h2><p><code>BACKUP</code> is a name from <code>lifeboat list</code>, or a machine’s name for its newest one. Without it, <code>prove</code> and <code>restore</code> take the newest backup of the whole server.</p>
<h2>Settings</h2>{table(["Variable", "What it is"], ["<code>LIFEBOAT_STORE</code>", "Where backups go: a folder or <code>s3://bucket/folder</code>. Also <code>--store</code>"], ["<code>LIFEBOAT_KEY</code>", "The key file. Also <code>--key</code>"], ["<code>AWS_ACCESS_KEY_ID</code> <code>AWS_SECRET_ACCESS_KEY</code> <code>AWS_REGION</code> <code>AWS_ENDPOINT_URL</code>", "Only for a bucket"], ["<code>VIRTAX_API</code> <code>VIRTAX_API_KEY</code>", "Your server’s address, and the key from <code>.virtax-state/api-key</code>"])}
<h2>Restoring without the internet</h2><p>A restore needs a small helper machine that writes the disks, and downloads its image. Make its disk beforehand and nothing is downloaded:</p>{code("vx disk from-image docker.io/library/busybox:1.37 --name lifeboat-helper")}
"""),
("limits", "Limits and safety", "What Lifeboat does not do, and what it protects you from.", f"""
<h2>What can be lost</h2><ul><li>Everything since the newest backup.</li><li>Memory, if the new server’s processor lacks a feature the machine was shown. Lifeboat finds this out while restoring, not before.</li><li>Connections from outside, such as a visitor’s. Those between the machines stay open.</li></ul>
<h2>What is not backed up</h2><ul><li>Hibernated machines, and disks that no machine has</li><li>SSH gateways, DNS zones, stores of secrets, registry credentials, and certificates you brought yourself</li></ul><p>A backup lists what it leaves out.</p>
<h2>What is not restored</h2><p>Machines with secrets from virtax’s stores, guest services or an EVPN network. A backup warns you of it.</p>
<h2>What it is made for</h2><ul><li>virtax 0.1.23 and newer, on one server. The tests run on each release, and twice a day on the newest one</li><li>x86-64 machines started from container images. The largest in the tests had 10 GB of memory</li></ul>
<h2>Room</h2><p>The store grows with every backup, and Lifeboat has no command that removes old ones. virtax’s pool grows too: <a href="schedule.html">see how fast</a>. Give each server its own folder in the bucket.</p>
<h2>How backups are protected</h2><ul><li>Encrypted before they leave the server, with XChaCha20-Poly1305</li><li>Every piece is bound to its store and its name. Changed, removed or swapped pieces are refused</li><li>Whoever can write to the store can still delete it. Use a bucket the server cannot delete from, or keep a second copy</li><li>On a new server, a store whose <i>newest</i> backups were removed looks like an older, sound one</li></ul>
<p>What our tests found and what was mended: <a href="{REPO}#what-went-wrong-and-what-was-done">What went wrong</a>.</p>
"""),
]

# One page for each thing somebody comes to do.
steps = lambda *all_: '<ol class="steps">' + "".join(f"<li><h2>{title}</h2>{body}</li>" for title, body in all_) + "</ol>"
SAID = "My server died. You are connected to a new, empty one. Bring everything back, then tell me what came back and what I lost."
TASKS = [
("connect", "Connect your agent", "Three steps, and your AI agent can back up your server. A fourth for the day the server dies.", "ai", steps(
    ("Put Lifeboat on your server", f'<p>On the virtax server, as root:</p>{code(INSTALL)}<p>Then tell it where the backups go and make a key. <a href="save.html">Save your server</a> shows how, step by step. Your agent uses the same settings.</p>'),
    ("Connect the agent", f'<p>On your own computer. This is for Claude Code; <a href="docs/agents.html">other agents</a> take the same command in their settings.</p>{code(AGENT)}<p>It goes over your own SSH connection. Nothing new listens on your server.</p>'),
    ("Ask it something", '<p>For example:</p><div class="note">Is my server safely backed up right now?</div><div class="note">Back it up before I upgrade the database, and prove the backup.</div>'),
    ("When the server dies", f"""<p>Get a new server with virtax. Put Lifeboat, your key file and the same settings on it. Only <code>VIRTAX_API</code> and <code>VIRTAX_API_KEY</code> are the new server’s own. Connect the agent to that one, and this time allow it to restore:</p>{code("claude mcp add lifeboat-new -- ssh root@new-server 'set -a; . /etc/lifeboat.env; exec lifeboat mcp --allow-restore'")}<p>Then tell it:</p><div class="note">{SAID}</div><p>In our test it did this 5 times out of 5, in 52 to 62 seconds. <a href="proof/agent.html">Read what it did</a>.</p>""")),
    [("docs/agents.html", "Read the agent manual"), ("proof/agent.html", "See it happen")]),
("save", "Save your server", "Five steps, from nothing to backups that make themselves. And one command for the day the server dies.", "human", steps(
    ("Install Lifeboat", f"<p>On your virtax server, as root. It is one program, and needs no account.</p>{code(INSTALL)}<p>It uses virtax’s own command, <code>vx</code>. If that is only on your computer, put it on the server too:</p>{code(VX)}"),
    ("Say where backups go", f"""<p>Put this in <code>/etc/lifeboat.env</code>. The folder can be a disk mounted from another server, but not one of this server.</p>{code("""
LIFEBOAT_STORE=/mnt/elsewhere/backups
LIFEBOAT_KEY=/root/lifeboat.key
VIRTAX_API=203.0.113.10
VIRTAX_API_KEY=...
""")}<p>The last two are your server’s address and virtax’s key, from <code>.virtax-state/api-key</code>, where you ran <code>virtax-install</code>. For a bucket, <a href="docs/install.html">four more lines</a>.</p>"""),
    ("Make your key", f"""{code("""
chmod 600 /etc/lifeboat.env
set -a; . /etc/lifeboat.env; set +a
lifeboat init
""")}<div class="note"><b>Copy the key file off this server now.</b> Without it nobody can open the backups, you included.</div>"""),
    ("Back up, and prove it", f"""{code("""
lifeboat backup
lifeboat prove
""")}<p>The second line starts a copy of the backup, cut off from everything, looks whether it lives, and removes it.</p>"""),
    ("Let it run by itself", f"""<p>You choose how often: <code>90s</code>, <code>15m</code>, <code>6h</code>, <code>1d</code>.</p>{code("lifeboat run --every 6h")}<p><a href="docs/schedule.html">Keep it running, and be told about trouble</a>.</p>"""),
    ("When the server dies", f"""<p>On a new server with virtax, with Lifeboat, your key and the same settings. Only <code>VIRTAX_API</code> and <code>VIRTAX_API_KEY</code> are the new server’s own.</p>{code('set -a; . /etc/lifeboat.env; set +a'+chr(10)+'lifeboat restore')}<p>We deleted a real server for good. 42 seconds later its machines ran on another one. <a href="proof/deleted.html">Read the log</a>, or <a href="docs/restore.html">what to do, in full</a>.</p>""")),
    [("docs/", "Read the docs"), ("connect.html", "Let an agent do it")]),
]

rounds = [json.loads(line) for line in (HERE.parent / "proof/github-same-server-2026-12-28.jsonl").read_text().splitlines()]
# The logs, as they are in proof/. Name, file, title, what to know before reading.
LOGS = [
("agent", "agent-restores-2026-12-28.log", "An agent brings a server back, 5 times", "Everything the agent was told, did and said, with the time of each step. The old server went on running where the agent could not reach it, so that the two could be compared."),
("agent-first", "agent-restores-first-tries-2026-12-28.log", "The two tries before that", "Here the agent showed us two faults in Lifeboat. It could not see how old a backup was, and it passed over the newest one. Both are mended."),
("deleted", "real-server-deleted-2026-12-28.log", "A real server, deleted for good", "The log’s “all good: false” comes from our script, which expected an unfinished purchase to be still open. It had been finished in an earlier test, and its row was there before and after."),
("schedule", "schedule-2026-12-27.log", "20 minutes on a schedule", "A backup every 30 seconds, each started to prove it. 42 of 42 proved good."),
("seconds", "every-5-seconds-2026-12-28.log", "A backup every 5 seconds", "14 backups in 70 seconds, with test starts beside them."),
("full", "non-stop-until-full-2026-12-28.txt", "Until it broke", "Backups one right after another, until virtax’s storage was full and a machine stayed paused. Lifeboat now looks for room first, and refuses while everything still runs."),
]
link = lambda name, words="Read it": f'<a href="proof/{name}.html">{words}</a>'
PROOF = table(["What we did", "What happened", "The log"],
    ["<b>Told an AI agent that the server died</b>", "5 of 5 brought back, 52 to 62 s after the sentence. Same memory, no order from the backup missing", link("agent")],
    ["<b>Deleted a real server at its provider</b>", "Its three machines ran on another server 42 s later. 305,903 orders, none from before the backup missing", link("deleted")],
    ["<b>Wiped a server and brought it back, 1,020 times</b>", "1,020 of 1,020 right in everything. 14.4 s in the middle, 26.5 s at most", link("rounds", "All 1,020")],
    ["<b>The same on virtax 0.1.26, with a switched-off machine</b>", "208 of 208 right in everything. 17.8 s in the middle, 22.3 s at most. Machines stood still for 0.17 s in the middle", f'<a href="{REPO}/blob/main/proof/github-virtax-0.1.26-2026-12-29.jsonl">Raw results</a>'],
    ["<b>Brought backups of virtax 0.1.23 back on 0.1.26, 37 times</b>", "5 went on with their memory. 32 could not, because of the processor: refused with the reason, then started from their disks when told to", f'<a href="{REPO}/blob/main/proof/github-from-0.1.23-to-0.1.26-2026-12-29.jsonl">Raw results</a>'],
    ["<b>Brought it back on another new server, 48 times</b>", "18 went on with their memory. 30 could not, because the processor was a different one: refused with the reason, then started from their disks when told to", f'<a href="{REPO}/blob/main/proof/github-new-server-2026-12-28.jsonl">Raw results</a>'],
    ["<b>Backed up a machine with 10 GB of memory</b>", "Every byte the same. It stood still for 0.23 s", f'<a href="{REPO}/blob/main/proof/github-big-machines-2026-12-28.jsonl">Raw results</a>'],
    ["<b>Let it prove its own backups for 20 minutes</b>", "42 of 42 proved good", link("schedule")],
    ["<b>Backed up again and again while virtax rewrote the machines’ memory</b>", "20 of 20 backups, machines paused for 0.14 s at most. The version before paused them for up to 6.1 s. Mended since", f'<a href="{REPO}/blob/main/proof/merges-2026-12-29.txt">The log</a>'],
    ["<b>Backed up every 5 seconds</b>", "14 backups in 70 s, each done in 2.4 to 3.5 s", link("seconds")],
    ["<b>Changed or damaged a stored backup, 2,736 ways</b>", "Each that touched something a backup needs was refused", f'<a href="{REPO}/blob/main/tests/attacks.rs">The test</a>'],
    ["<b>Backed up without a rest until something broke</b>", "It broke. After 107 backups the storage was full. Mended since", link("full")],
    ["<b>Watched an agent make mistakes</b>", "Two faults found in Lifeboat, both mended", link("agent-first")])

LOGO = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M2 12h20l-3.4 7H5.4z" fill="#0a0c0b"/><path d="M12 11V5" stroke="#0a0c0b" stroke-width="1.6"/><circle cx="12" cy="4.4" r="2.9" fill="#e8401c"/></svg>'
plain = lambda text: html.unescape(re.sub(r"<[^>]+>", "", text))


def frame(up, title, lead, inside):
    """What every page has around it. `up` leads to the front page."""
    return f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{title} · Lifeboat</title><meta name="description" content="{html.escape(plain(lead))}">
<link rel="icon" href="{up}assets/icon.svg"><link rel="stylesheet" href="{up}assets/site.css"><link rel="stylesheet" href="{up}assets/docs.css"></head><body>
<nav><div class="w"><a class="logo" href="{up or './'}">{LOGO}Lifeboat</a><a href="{up}connect.html">Connect an agent</a><a class="keep" href="{up}proof.html">Proof</a><a class="keep" href="{up}docs/">Docs</a><a class="keep" href="{REPO}">GitHub</a></div></nav>
{inside}
<script src="{up}assets/site.js"></script></body></html>
"""


def page(at):
    name, title, lead, body = PAGES[at]
    side = "".join(f'<a href="{n}.html"{" aria-current=page" if n == name else ""}>{t}</a>' for n, t, _, _ in PAGES)
    after = PAGES[at + 1] if at + 1 < len(PAGES) else None
    foot = f'<a class="next" href="{after[0]}.html"><span>Next</span>{after[1]}</a>' if after else ""
    return frame("../", title, lead, f'<div class="w docs"><aside>{side}</aside><main><h1>{title}</h1><p class="lead">{lead}</p>{body.strip()}{foot}</main></div>')


def task(title, lead, who, body, then):
    picture = {"ai": "A small white robot sits on a server overgrown with moss and flowers", "human": "A laptop and a mug stand on a server overgrown with moss and flowers"}[who]
    buttons = "".join(f'<a class="b{" k" if not i else ""}" href="{to}">{words}</a>' for i, (to, words) in enumerate(then))
    return frame("", title, lead, f'<div class="w task"><main><h1>{title}</h1><p class="lead">{lead}</p>{body}<div class="then">{buttons}</div></main><aside class="pic"><img src="assets/hero-{who}.webp" width="1600" height="1082" alt="{picture}"></aside></div>')


def log(file, title, lead):
    mark = re.compile(r"^.*(?:the agent is told|AGENT SAYS|runs again after|destroyed |===== ).*$", re.M)
    lines = mark.sub(lambda m: f"<b>{m[0]}</b>", html.escape((HERE.parent / "proof" / file).read_text().strip(), quote=False))
    return frame("../", title, lead, f'<div class="w wide"><main><a class="back" href="../proof.html">All the proof</a><h1>{title}</h1><p class="lead">{lead}</p><pre class="log">{lines}</pre><p><a href="{REPO}/blob/main/proof/{file}">The same file on GitHub</a></p></main></div>')


def all_rounds():
    rows = [[f'{r["runner"]}.{r["round"]}', f'{r["seconds"]} s', f'{r["paused_seconds"]} s', f'{r["orders_counted"]:,}', str(r["gaps"]), "Yes" if r["good"] else "No", html.escape(r["processor"])] for r in rounds]
    title, lead = "All 1,020 restores", f'{sum(r["good"] for r in rounds):,} of {len(rounds):,} were right in everything. Each line is one round on one of GitHub’s public servers: set up, back up, wipe, bring back, count the orders.'
    return frame("../", title, lead, f'<div class="w wide"><main><a class="back" href="../proof.html">All the proof</a><h1>{title}</h1><p class="lead">{lead}</p>{table(["Server and round", "Back after", "Paused for the backup", "Orders counted", "Missing", "All right", "Processor"], *rows)}<p><a href="{REPO}/blob/main/proof/github-same-server-2026-12-28.jsonl">The raw results on GitHub</a></p></main></div>')


def text(body):
    """The same words for a reader without a browser."""
    body = re.sub(r'<div class="code">.*?<code>(.*?)</code></pre></div>', lambda m: f"\n\n```\n{m[1]}\n```\n\n", body, flags=re.S)
    body = re.sub(r"<thead><tr>(.*?)</tr></thead>", lambda m: "\n" + m[0] + "\n|" + "---|" * m[1].count("<th>"), body)
    body = re.sub(r"<tr>", "\n| ", body); body = re.sub(r"</t[hd]>(?=<t)", " | ", body); body = re.sub(r"</t[hd]></tr>", " |", body)
    for tag, mark in [("h2", "\n\n### "), ("li", "\n- "), ("p", "\n\n"), ("div class=\"note\"", "\n\n")]:
        body = body.replace(f"<{tag}>", mark)
    body = re.sub(r"</?code>", "`", body)
    return re.sub(r"\n{3,}", "\n\n", plain(body)).strip()


def main():
    for at, (name, *_) in enumerate(PAGES):
        (HERE / "docs" / f"{name}.html").write_text(page(at))
    for name, title, lead, who, body, then in TASKS:
        (HERE / f"{name}.html").write_text(task(title, lead, who, body, then))
    lead = "What we did to it, what happened, and the log of each. The bad days are here too."
    more = f'<p>What these tests do not show, and all the numbers: <a href="{REPO}#proof-that-it-works">Proof that it works</a>. What failed on the way: <a href="{REPO}#what-went-wrong-and-what-was-done">What went wrong</a>. Anyone with a GitHub account can <a href="{REPO}/tree/main/proof/rounds">run the 1,020 rounds again</a>.</p>'
    (HERE / "proof.html").write_text(frame("", "The proof", lead, f'<div class="w wide"><main><h1>The proof</h1><p class="lead">{lead}</p><div class="told">{PROOF}</div>{more}</main></div>'))
    (HERE / "proof").mkdir(exist_ok=True)
    for name, file, title, lead in LOGS:
        (HERE / "proof" / f"{name}.html").write_text(log(file, title, lead))
    (HERE / "proof" / "rounds.html").write_text(all_rounds())
    whole = ["# Lifeboat", "> Lifeboat allows AI agents, and the people they work for, to back up a whole virtax server somewhere else, prove that the backup works, and bring every machine back on a new server, still running.", f"Source: {REPO}", "Pages: " + ", ".join(f"[{t}](https://lifeboat.milliebanned.xyz/docs/{n}.html)" for n, t, _, _ in PAGES)]
    whole += [f"## {title}\n\n{plain(lead)}\n\n{text(body)}" for _, title, lead, body in PAGES]
    (HERE / "llms.txt").write_text("\n\n".join(whole) + "\n")


main()
