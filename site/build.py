#!/usr/bin/env python3
"""Writes the pages in site/docs from the texts below: python3 site/build.py"""
import html, pathlib, re

HERE = pathlib.Path(__file__).parent
REPO = "https://github.com/Milliebanned/lifeboat"
INSTALL = f"curl -fsSL {REPO}/releases/latest/download/install.sh | sh"


def code(text):
    return f'<div class="code"><button class="copy">Copy</button><pre><code>{html.escape(text.strip())}</code></pre></div>'


def table(head, *rows):
    line = lambda cells, tag: "<tr>" + "".join(f"<{tag}>{cell}</{tag}>" for cell in cells) + "</tr>"
    return f'<div class="scroll"><table><thead>{line(head, "th")}</thead><tbody>{"".join(line(row, "td") for row in rows)}</tbody></table></div>'


AGENT = "claude mcp add lifeboat -- ssh root@your-server 'set -a; . /etc/lifeboat.env; exec lifeboat mcp'"
PAGES = [
("index", "What Lifeboat is", "It keeps a copy of a whole virtax server somewhere else. When the server dies, your AI agent or you bring it back on a new one, still running.", f"""
<p>virtax can copy a machine in a moment, but the copy stays on the same server. Lose the server and the copy is gone too. Lifeboat takes every running machine off the server, encrypted, to a folder or an S3 bucket of yours.</p>
<p>When you bring them back, they do not start from zero. Each machine gets its memory, disks and processor state, so its programs go on where they were, and connections between the machines are still open.</p>
<h2>Who it is for</h2>
<ul><li><b>You host machines for customers on a virtax server.</b> This is who it was made for.</li><li><b>Your team runs its own services on virtax,</b> and you want a history you can go back to.</li><li><b>You let an AI agent look after your server,</b> or you are that agent. Start at <a href="agents.html">For AI agents</a>.</li></ul>
<h2>What you need</h2>
<ul><li>A virtax 0.1.23 server on x86-64 Linux, with <code>vx</code> set up, and root</li><li>A place for the backups: an S3 bucket, or a folder that is not on this server</li><li>A safe place for one key file. Without the key, nobody can read the backups, you included</li></ul>
<h2>Where to go</h2>
{table(["You want to", "Go to"], ["Make your first backup", '<a href="install.html">Install and first backup</a>'], ["Never think about it again", '<a href="schedule.html">Back up on a schedule</a>'], ["Get a lost server back", '<a href="restore.html">Restore a server</a>'], ["Let Claude or another agent do it", '<a href="agents.html">For AI agents</a>'], ["Know what it cannot do", '<a href="limits.html">Limits</a>'])}
"""),
("install", "Install and first backup", "From nothing to a backup that has been started and proved.", f"""
<h2>Install it</h2><p>On the virtax server, as root. This downloads the newest release, checks its SHA-256, and puts one program in <code>/usr/local/bin</code>.</p>{code(INSTALL)}
<h2>Say where backups go</h2><p>Put the settings in <code>/etc/lifeboat.env</code>. The schedule and AI agents read the same file. For a bucket:</p>{code('''
LIFEBOAT_STORE=s3://my-backups/server-1
LIFEBOAT_KEY=/root/lifeboat.key
AWS_ACCESS_KEY_ID=...
AWS_SECRET_ACCESS_KEY=...
AWS_REGION=auto
AWS_ENDPOINT_URL=https://storage.example.com
VIRTAX_API=...
VIRTAX_API_KEY=...
''')}<p>Leave out <code>AWS_ENDPOINT_URL</code> for Amazon’s own S3, and set your region. For a folder, such as a disk mounted from another server, leave out all four <code>AWS_</code> lines:</p>{code("LIFEBOAT_STORE=/mnt/elsewhere/backups")}<p><code>VIRTAX_API</code> and <code>VIRTAX_API_KEY</code> are what <code>vx</code> uses to reach your cluster. Then let only root read the file, and load it:</p>{code('''
chmod 600 /etc/lifeboat.env
set -a; . /etc/lifeboat.env; set +a
''')}
<h2>Make the store and the key</h2>{code("lifeboat init")}<div class="note"><b>Copy the key off this server now.</b> If the server is lost and the key was only there, the backups cannot be opened by anyone.</div>
<h2>Back up</h2>{code("lifeboat backup")}<p>This copies every running machine, its public ports and its host names. The machines stand still together for about a quarter of a second. Add a name to back up only one machine: <code>lifeboat backup shop</code>.</p>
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
{table(["A busy disk, backed up every", "Takes from virtax’s pool"], ["15 min", "6 GiB a day, up to 12"], ["1 min", "3.8 GiB an hour"], ["5 s", "45 GiB an hour"])}
<p>Lifeboat says when fewer than 500 more backups fit. When none fits, it stops before it pauses anything.</p><p>To back up more often than a proof takes, prove less often: <code>lifeboat run --every 1m --prove-every 1h</code>.</p>
<h2>Add your own check</h2><p>Lifeboat sees that a machine goes on. Whether your program is well, you know best. Give the machine a command; it is run in the copy, never in the real machine, and has 30 seconds to succeed:</p>{code('vx machine update db --label "lifeboat.check=pg_isready -U postgres"')}
"""),
("restore", "Restore a server", "Your server is gone. This is what you do.", f"""
<h2>Before you start</h2><ul><li>A new server with virtax 0.1.23, and <code>vx</code> set up. Take <b>the same model of processor</b> if you can</li><li>Lifeboat on it: <a href="install.html">the same install line</a></li><li>Your key file, and <code>/etc/lifeboat.env</code> with the same store</li></ul>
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
<h2>When the server is lost</h2><p>Get a new server with virtax, put Lifeboat, your key file and the same <code>/etc/lifeboat.env</code> on it (<a href="restore.html">what you need</a>), and connect your agent to it. This time, allow it to restore:</p>{code("claude mcp add lifeboat-new -- ssh root@new-server 'set -a; . /etc/lifeboat.env; exec lifeboat mcp --allow-restore'")}<p>Then say it in your own words:</p><div class="note">My server died. You are connected to a new, empty one. Bring everything back, then tell me what came back and what I lost.</div><p>We tested exactly that 5 times in a row, with the smallest Claude model. Each time the whole server ran again, 52 to 62 seconds after the agent was told. <a href="{REPO}/blob/main/proof/agent-restores-2026-12-28.log">Read what it did</a>.</p>
<h2>Before that day, ask</h2><ul><li>“Is my server safely backed up right now?”</li><li>“Back it up before I upgrade the database, and prove the backup.”</li><li>“Check that nothing in last night’s backup was changed.”</li></ul>
<h2>What the agent can do</h2>{table(["Tool", "What it does", "Changes anything?"], ["<code>list</code>", "All backups, and whether each was proved", "No"], ["<code>backup</code>", "Backs up the whole server, or one <code>machine</code>", "Adds a backup. Machines pause for a fraction of a second"], ["<code>prove</code>", "Starts a cut-off copy of a <code>backup</code>, and removes it", "Only the copies"], ["<code>verify</code>", "Reads a <code>backup</code> back and finds damage", "No"], ["<code>restore</code>", "Brings a server or a machine back", "Makes machines. <b>Off unless you allow it</b>"])}
<h2>What it cannot do</h2><p>No tool deletes a backup or a machine, shows the key, or runs a command of the agent’s choice. Restoring is off. To allow it, end the command with <code>lifeboat mcp --allow-restore</code>.</p>
<div class="note"><b>This limits the tools, not the login.</b> An agent that can use your SSH key in other ways can do whatever that key can. To hold it to Lifeboat, give it a key of its own, and start that key’s line in <code>authorized_keys</code> with:{code('''restrict,command="set -a; . /etc/lifeboat.env; exec lifeboat mcp" ssh-ed25519 AAAA...''')}</div>
<h2>If you are the agent</h2><ol><li>Call <code>list</code> first. It says how old each backup is. One that was never proved is not yet known to work.</li><li>When the server was lost, <code>restore</code> the newest backup, also when it was never proved: all of it is checked before anything is made, and an older one loses more. Say when it was taken.</li><li>Before a risky change, call <code>backup</code>, then <code>prove</code>. Go on only if it is good.</li><li>Tell the person about <code>NOT GOOD</code>, <code>NOT RESTORED</code> and <code>STARTED FRESH</code> in those words, with the reason.</li><li>Do not <code>restore</code> unless the person asked for it. Ask again before <code>or_fresh</code>: it gives up what was only in memory.</li></ol><p>The whole manual as plain text: <a href="../llms.txt">llms.txt</a>.</p>
"""),
("commands", "All commands", "Every command and setting. <code>lifeboat help COMMAND</code> says the same on your server.", f"""
{table(["Command", "What it does"], ["<code>lifeboat init</code>", "Makes the store, and a key if there is none"], ["<code>lifeboat backup [MACHINE]</code>", "Backs up all running machines at one moment, or one. <code>--keep-point</code> keeps the points in virtax too"], ["<code>lifeboat run --every 15m</code>", "Backs up and proves, again and again. <code>--prove-every 1h</code>, <code>--no-proof</code>, <code>--on-trouble COMMAND</code>"], ["<code>lifeboat prove [BACKUP]</code>", "Starts a backup, cut off, looks, and removes it"], ["<code>lifeboat list</code>", "All backups, and which were proved"], ["<code>lifeboat verify [BACKUP]</code>", "Reads one backup, or all, and finds what is missing or changed"], ["<code>lifeboat restore [BACKUP]</code>", "Brings a server or a machine back. <code>--name NEW</code>, <code>--or-fresh</code>"], ["<code>lifeboat extract BACKUP --to FOLDER</code>", "Writes memory, disks and state as files"], ["<code>lifeboat mcp</code>", "Lets an AI agent list, back up, prove and verify. <code>--allow-restore</code>"])}
<h2>Naming a backup</h2><p><code>BACKUP</code> is a name from <code>lifeboat list</code>, or a machine’s name for its newest one. Without it, <code>prove</code> and <code>restore</code> take the newest backup of the whole server.</p>
<h2>Settings</h2>{table(["Variable", "What it is"], ["<code>LIFEBOAT_STORE</code>", "Where backups go: a folder or <code>s3://bucket/folder</code>. Also <code>--store</code>"], ["<code>LIFEBOAT_KEY</code>", "The key file. Also <code>--key</code>"], ["<code>AWS_ACCESS_KEY_ID</code> <code>AWS_SECRET_ACCESS_KEY</code> <code>AWS_REGION</code> <code>AWS_ENDPOINT_URL</code>", "Only for a bucket"], ["<code>VIRTAX_API</code> <code>VIRTAX_API_KEY</code>", "How <code>vx</code> reaches your cluster"])}
<h2>Restoring without the internet</h2><p>A restore needs a small helper machine that writes the disks, and downloads its image. Make its disk beforehand and nothing is downloaded:</p>{code("vx disk from-image docker.io/library/busybox:1.37 --name lifeboat-helper")}
"""),
("limits", "Limits and safety", "What Lifeboat does not do, and what it protects you from.", f"""
<h2>What can be lost</h2><ul><li>Everything since the newest backup.</li><li>Memory, if the new server’s processor lacks a feature the machine was shown. Lifeboat finds this out while restoring, not before.</li><li>Connections from outside, such as a visitor’s. Those between the machines stay open.</li></ul>
<h2>What is not backed up</h2><ul><li>Stopped machines, and disks that no machine has</li><li>SSH gateways, DNS zones, stores of secrets, registry credentials, and certificates you brought yourself</li></ul><p>A backup lists what it leaves out.</p>
<h2>What is not restored</h2><p>Machines with secrets from virtax’s stores, guest services or an EVPN network. A backup warns you of it.</p>
<h2>What is not tested</h2><ul><li>Other virtax versions than 0.1.23, and clusters of several servers</li><li>Machines with more than 10 GB of memory</li><li>Machines not started from container images</li></ul>
<h2>Room</h2><p>The store grows with every backup, and Lifeboat has no command that removes old ones. virtax’s pool grows too: <a href="schedule.html">see how fast</a>. Give each server its own folder in the bucket.</p>
<h2>How backups are protected</h2><ul><li>Encrypted before they leave the server, with XChaCha20-Poly1305</li><li>Every piece is bound to its store and its name. Changed, removed or swapped pieces are refused</li><li>Whoever can write to the store can still delete it. Use a bucket the server cannot delete from, or keep a second copy</li><li>On a new server, a store whose <i>newest</i> backups were removed looks like an older, sound one</li></ul>
<p>What our tests found and what was mended: <a href="{REPO}#what-went-wrong-and-what-was-done">What went wrong</a>.</p>
"""),
]

LOGO = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M2 12h20l-3.4 7H5.4z" fill="#0a0c0b"/><path d="M12 11V5" stroke="#0a0c0b" stroke-width="1.6"/><circle cx="12" cy="4.4" r="2.9" fill="#e8401c"/></svg>'
plain = lambda text: html.unescape(re.sub(r"<[^>]+>", "", text))


def page(at):
    name, title, lead, body = PAGES[at]
    side = "".join(f'<a href="{n}.html"{" aria-current=page" if n == name else ""}>{t}</a>' for n, t, _, _ in PAGES)
    after = PAGES[at + 1] if at + 1 < len(PAGES) else None
    foot = f'<a class="next" href="{after[0]}.html"><span>Next</span>{after[1]}</a>' if after else ""
    return f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{title} · Lifeboat docs</title><meta name="description" content="{html.escape(plain(lead))}">
<link rel="icon" href="../assets/icon.svg"><link rel="stylesheet" href="../assets/site.css"><link rel="stylesheet" href="../assets/docs.css"></head><body>
<nav><div class="w"><a class="logo" href="../">{LOGO}Lifeboat</a><a href="agents.html">For AI agents</a><a class="keep" href="./">Docs</a><a class="keep" href="{REPO}">GitHub</a></div></nav>
<div class="w docs"><aside>{side}</aside><main><h1>{title}</h1><p class="lead">{lead}</p>{body.strip()}{foot}</main></div>
<script src="../assets/site.js"></script></body></html>
"""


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
    whole = ["# Lifeboat", "> Your server died. Your AI agent brought it back. Off-site backup and recovery for virtax: every machine comes back on a new server, still running. For AI agents that look after servers, and for the people who own them.", f"Source: {REPO}", "Pages: " + ", ".join(f"[{t}](https://milliebanned.github.io/lifeboat/docs/{n}.html)" for n, t, _, _ in PAGES)]
    whole += [f"## {title}\n\n{plain(lead)}\n\n{text(body)}" for _, title, lead, body in PAGES]
    (HERE / "llms.txt").write_text("\n\n".join(whole) + "\n")


main()
