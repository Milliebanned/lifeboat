//! Makes a backup a running machine again, in the cluster `vx` speaks to, on the server this runs on.
//!
//! virtax itself makes everything: the networks, the disks and the machine. A small helper machine writes the disks, and
//! the hand-over gives the new machine its memory and state. Until the machine runs, whatever was made is noted, and
//! removed again if anything fails.

use std::fs::{self, File};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::{FileExt as _, MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::backup::Backup;
use crate::handover::{Handover, MONITORS, Saved};
use crate::region::Region;
use crate::store::Store;
use crate::virtax::{listed, run, text, vx, within};

/// Where virtax's monitors keep the assets their machines see: the first since virtax 0.1.24, the second before.
const ASSETS: [&str; 2] = ["/var/lib/virtax/vmm-assets", "/run/virtax/assets"];
const MIB: u64 = 1 << 20;
/// The most that is written to a disk in one go, in MiB.
const STRETCH: u64 = 32;
/// What a machine's name ends in until all it had was given back to it.
pub(crate) const UNFINISHED: &str = "-unfinished";
const PATIENCE: Duration = Duration::from_secs(60);
/// How long one image of the helper machine may take to come.
const DOWNLOAD: Duration = Duration::from_secs(30);

pub struct Wanted {
    /// The name of the new machine; the old one's when left out.
    pub name: Option<String>,
    /// Where the backup is laid out meanwhile.
    pub work: PathBuf,
    /// The images the helper machine that writes the disks may be made of; the first that can be had is taken. It needs a
    /// shell, `dd` and `sha256sum`.
    pub helpers: Vec<String>,
    /// Start it anew from its disks, as after a power cut, when its memory cannot go on here.
    pub or_fresh: bool,
}

#[derive(Debug)]
pub struct Restored {
    pub id: String,
    pub name: String,
    pub addresses: Vec<String>,
    /// Whether it seems to have been started anew, and not to have gone on.
    pub anew: bool,
    /// Whether it was switched off, and is so again.
    pub off: bool,
    /// Why virtax could not let it go on from its memory, where it said so.
    pub because: Option<String>,
    /// How long each part took.
    pub took: Vec<(&'static str, Duration)>,
}

/// What was made so far, removed again in the opposite order unless all went well.
#[derive(Default)]
pub(crate) struct Made(Vec<(&'static str, String)>);

impl Made {
    pub(crate) fn keep(&mut self) {
        self.0.clear();
    }

    fn note(&mut self, kind: &'static str, made: &Value) -> Result<String> {
        let id = text(made, "id")?;
        self.0.push((kind, id.clone()));
        Ok(id)
    }

    fn remove(&mut self, id: &str) -> Result<()> {
        let index = self.0.iter().position(|(_, other)| other == id).context("not made here")?;
        remove(self.0[index].0, id)?;
        self.0.remove(index);
        Ok(())
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        for (kind, id) in self.0.iter().rev() {
            if let Err(error) = remove(kind, id) {
                eprintln!("the {kind} {id} stays behind; remove it with: vx {kind} remove {id}\n  {error:#}");
            }
        }
    }
}

/// Removes a thing, waiting for virtax to let go of it.
fn remove(kind: &str, id: &str) -> Result<()> {
    let until = Instant::now() + PATIENCE;
    if kind == "machine" {
        let _ = run("vx", &["machine", "stop", "--force", id]);
    }
    loop {
        match run("vx", &[kind, "remove", id]) {
            Ok(_) => return Ok(()),
            // Somebody else removed it.
            Err(error) if format!("{error:#}").contains(&format!("no such {kind}")) => return Ok(()),
            Err(error) if Instant::now() > until => return Err(error),
            Err(_) => sleep(Duration::from_millis(500)),
        }
    }
}

pub(crate) fn phase(machine: &str) -> Result<String> {
    text(&vx(&["machine", "get", machine, "--json"])?, "phase")
}

/// The words a list in virtax's answer holds.
fn words(value: &Value) -> Result<Vec<String>> {
    let all = value.as_array().map(Vec::as_slice).unwrap_or_default();
    all.iter()
        .map(|word| Ok(word.as_str().context("a strange word in the machine's description")?.to_owned()))
        .collect()
}

pub(crate) fn only(value: &Value, known: &[&str], what: &str) -> Result<()> {
    for (key, held) in value.as_object().with_context(|| format!("{what} is not described"))? {
        let nothing = held.is_null() || held.as_array().is_some_and(Vec::is_empty);
        ensure!(nothing || known.contains(&key.as_str()), "lifeboat cannot yet restore {what} with {key}");
    }
    Ok(())
}

/// One rule of what a net may send out, as `vx` takes it.
fn rule(rule: &Value) -> Result<String> {
    only(rule, &["action", "to", "protocol", "ports"], "a rule of a net")?;
    let mut word = format!("{} {}", text(rule, "action")?, text(rule, "to")?);
    if !rule["protocol"].is_null() {
        word += &format!(" {}", text(rule, "protocol")?);
    }
    let ports = rule["ports"].as_array().map(Vec::as_slice).unwrap_or_default();
    let port = |port: &Value| match port {
        Value::Number(one) => one.to_string(),
        span => format!("{}-{}", span["from"], span["to"]),
    };
    if !ports.is_empty() {
        word += &format!(" {}", ports.iter().map(port).collect::<Vec<_>>().join(","));
    }
    Ok(word)
}

/// What `vx machine create` is told to make the machine as it was described, and the name of its boot disk's block.
///
/// A machine that says nothing of what it runs has that from its image. The new disk comes from no image, so what the old
/// one said is written into the machine: otherwise it could not be started again after its first stop.
fn arguments(machine: &Value, boot: &Value) -> Result<(Vec<String>, String)> {
    let known = [
        "id", "inside", "labels", "made", "name", "needs", "on", "phase", "shape", "tags", "wanted", "ended", "says",
        "waiting", "why",
    ];
    only(machine, &known, "a machine")?;
    let (shape, inside) = (&machine["shape"], &machine["inside"]);
    only(shape, &["cpus", "devices", "kind", "memory", "most"], "a machine")?;
    let known = ["args", "command", "env", "stopSignal", "user", "whenItEnds", "workdir"];
    only(inside, &known, "a machine")?;
    ensure!(shape["kind"] == "oci", "lifeboat restores machines made from container images only");
    ensure!(machine["needs"]["architecture"] == "x86-64", "lifeboat restores x86-64 machines only");
    let mut told: Vec<String> = Vec::new();
    let mut tell = |option: &str, value: String| told.extend([format!("--{option}={value}")]);
    let count = |value: &Value| value.as_u64().map(|it| it.to_string()).context("the machine's size is not described");
    tell("cpus", count(&shape["cpus"])?);
    tell("memory", count(&shape["memory"])?);
    if !shape["most"].is_null() {
        tell("most-cpus", count(&shape["most"]["cpus"])?);
        tell("most-memory", count(&shape["most"]["memory"])?);
    }
    let mut first = None;
    for device in shape["devices"].as_array().context("the machine's devices are not described")? {
        let name = text(device, "name")?;
        if device["kind"] == "block" {
            only(device, &["disk", "kind", "mountAt", "name"], "a disk")?;
            if first.is_none() {
                first = Some(name);
                continue;
            }
            let path = device["mountAt"].as_str().map_or_else(String::new, |path| format!(":{path}"));
            tell("block", format!("{name}={}{path}", text(device, "disk")?));
            continue;
        }
        only(device, &["address", "egress", "kind", "name", "names", "network"], "a net")?;
        let address = device["address"].as_str().map_or_else(String::new, |address| format!(":{address}"));
        tell("net", format!("{name}={}{address}", text(device, "network")?));
        for known in words(&device["names"])? {
            tell("known-as", format!("{name}={known}"));
        }
        match &device["egress"] {
            Value::Bool(all) => tell("egress", format!("{name}={}", if *all { "all" } else { "none" })),
            rules => {
                for one in rules.as_array().context("what a net may send is not described")? {
                    tell("egress", format!("{name}={}", rule(one)?));
                }
            }
        }
    }
    let says = &boot["says"];
    let image = |key: &str| if inside[key].is_null() { &says[key] } else { &inside[key] };
    for (key, option) in
        [("workdir", "workdir"), ("user", "user"), ("stopSignal", "stop-signal"), ("whenItEnds", "when-it-ends")]
    {
        if let Some(value) = image(key).as_str() {
            tell(option, value.to_owned());
        }
    }
    let (mut command, mut args) = (words(&inside["command"])?, words(&inside["args"])?);
    if command.is_empty() {
        command = words(&says["command"])?;
        if args.is_empty() {
            args = words(&says["args"])?;
        }
    }
    for word in command {
        tell("command", word);
    }
    for (name, value) in inside["env"].as_object().into_iter().flatten() {
        let value = value.as_str().context("lifeboat cannot yet restore a machine with secrets in its variables")?;
        tell("env", format!("{name}={value}"));
    }
    for (name, value) in machine["labels"].as_object().into_iter().flatten() {
        tell("label", format!("{name}={}", value.as_str().unwrap_or_default()));
    }
    for tag in words(&machine["tags"])? {
        tell("tag", tag);
    }
    told.push("--".to_owned());
    told.extend(args);
    Ok((told, first.context("the machine has no disk")?))
}

/// Why this backup could not be made a machine again; none when it can, as far as can be told from the backup alone.
#[must_use]
pub fn hindered(backup: &Backup) -> Option<String> {
    let boot = backup.described.disks.first().unwrap_or(&Value::Null);
    let networks = || backup.described.networks.iter().try_for_each(|it| only(it, &NETWORK, "a network"));
    arguments(&backup.described.machine, boot).and_then(|_| networks()).err().map(|error| format!("{error:#}"))
}

const NETWORK: [&str; 6] = ["id", "labels", "made", "name", "range", "tags"];

/// What must be the same of a machine before and after, whatever the ids of its disks and networks, and whatever address
/// virtax gave a net for which none was `asked`.
fn likeness(machine: &Value, asked: &Value) -> Value {
    let mut shape = machine["shape"].clone();
    for device in shape["devices"].as_array_mut().into_iter().flatten() {
        for id in ["disk", "network"] {
            if let Some(id) = device.get_mut(id) {
                *id = json!("");
            }
        }
        let asked = asked["shape"]["devices"].as_array().into_iter().flatten().find(|it| it["name"] == device["name"]);
        if asked.is_some_and(|asked| asked["kind"] == "net" && asked["address"].is_null()) {
            device["address"] = Value::Null;
        }
    }
    json!({"shape": shape, "env": machine["inside"]["env"], "labels": machine["labels"], "tags": machine["tags"],
        "ends": machine["inside"]["whenItEnds"], "needs": machine["needs"]})
}

/// # Errors
///
/// When the machine does not run again with all it had. Nothing of it is then left in virtax, or it is said what is.
pub fn restore(store: &Store, backup: &Backup, wanted: &Wanted) -> Result<Restored> {
    // Everything that can be refused is refused before anything is made.
    let _alone = alone()?;
    clear(&wanted.work)?;
    refuse(backup, &vx(&["machine", "list", "--json"])?)?;
    let mut machine = backup.described.machine.clone();
    let mut made = Made::default();
    networks(&mut machine, &backup.described.networks, &mut made)?;
    let mut helper = Made::default();
    let source = helper_disk(&wanted.helpers, &mut helper)?;
    let ready = prepare(store, backup, machine, wanted, &source)?;
    drop(helper);
    let (restored, mut its) = ready.start()?;
    its.keep();
    made.keep();
    Ok(restored)
}

/// What the names of the helper machines and of the laid out backups begin with, before the number of lifeboat's process.
pub(crate) const HELPER: &str = "lifeboat-helper-";
pub(crate) const PROOF: &str = "lifeboat-proof-";
const LAID_OUT: &str = "restore-";

/// Only one lifeboat at a time makes machines here: two would stand in each other's way between virtax and its monitors.
///
/// # Errors
///
/// When another one does.
pub(crate) fn alone() -> Result<File> {
    fs::create_dir_all(crate::virtax::NOTES)?;
    let lock = File::create(Path::new(crate::virtax::NOTES).join("lock"))?;
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive)
        .context("another lifeboat is restoring or proving a backup here")?;
    Ok(lock)
}

/// Whether a dead lifeboat made it to remove it again.
fn ours_and_dead(thing: &Value) -> bool {
    let name = text(thing, "name").unwrap_or_default();
    [HELPER, PROOF].iter().any(|beginning| left_behind(&name, beginning))
}

/// Removes what a restore left that was killed: its place between virtax and the monitors, the machine's memory in plain
/// files, and helper machines with the disks they were writing.
///
/// # Errors
///
/// When something of it cannot be removed.
pub(crate) fn clear(work: &Path) -> Result<()> {
    crate::handover::put_back(Path::new(MONITORS))?;
    for entry in fs::read_dir(work).into_iter().flatten() {
        let entry = entry?;
        if entry.file_name().to_str().is_some_and(|name| left_behind(name, LAID_OUT)) {
            fs::remove_dir_all(entry.path())?;
        }
    }
    for helper in listed(&vx(&["machine", "list", "--json"])?) {
        if !ours_and_dead(helper) {
            continue;
        }
        remove("machine", &text(helper, "id")?)?;
        for device in helper["shape"]["devices"].as_array().into_iter().flatten() {
            if let Some(disk) = device["disk"].as_str() {
                remove("disk", disk)?;
            }
        }
    }
    for disk in listed(&vx(&["disk", "list", "--json"])?) {
        if ours_and_dead(disk) {
            remove("disk", &text(disk, "id")?)?;
        }
    }
    for network in listed(&vx(&["network", "list", "--json"])?) {
        if ours_and_dead(network) {
            remove("network", &text(network, "id")?)?;
        }
    }
    Ok(())
}

/// The name of a disk that whoever wants to restore without the internet makes beforehand.
pub(crate) const READY: &str = "lifeboat-helper";

/// The disk that the boot disks of the helper machines are copied from: one that was made ready, or a new one from the
/// first image that can be had. Registries limit how much is downloaded, and virtax asks one that refuses again for ever.
pub(crate) fn helper_disk(images: &[String], made: &mut Made) -> Result<String> {
    let all = vx(&["disk", "list", "--json"])?;
    if let Some(ready) = listed(&all).into_iter().find(|disk| disk["name"] == READY && disk["ready"] == true) {
        return text(ready, "id");
    }
    let called = format!("--name={HELPER}{}", std::process::id());
    for image in images {
        crate::go_on()?;
        let disk = made.note("disk", &vx(&["disk", "from-image", image, &called, "--json"])?)?;
        match within(DOWNLOAD, &["disk", "wait", &disk]) {
            Ok(_) => return Ok(disk),
            Err(_) => eprintln!("{image} could not be had within {} s", DOWNLOAD.as_secs()),
        }
        made.remove(&disk)?;
    }
    bail!(
        "no image for the helper machine that writes the disks could be had. Is there internet, and does the registry \
         refuse? Name another image with --helper, or make the disk yourself: vx disk from-image IMAGE --name {READY}"
    )
}

/// Whether a name with this beginning is that of a lifeboat's process which is no more.
fn left_behind(name: &str, beginning: &str) -> bool {
    let process = name.strip_prefix(beginning).and_then(|rest| rest.split('-').next()?.parse::<u32>().ok());
    process.is_some_and(|process| !Path::new(&format!("/proc/{process}")).exists())
}

/// # Errors
///
/// When the machine cannot come back here.
pub(crate) fn refuse(backup: &Backup, here: &Value) -> Result<()> {
    if let Some(why) = hindered(backup) {
        bail!("{why}");
    }
    free(&backup.described.machine, here)
}

/// A machine whose disks are written, and which only has to be started.
pub(crate) struct Prepared<'a> {
    backup: &'a Backup,
    machine: Value,
    name: String,
    disks: Vec<(String, String)>,
    took: Vec<(&'static str, Duration)>,
    made: Made,
    folder: Folder,
    or_fresh: bool,
}

/// Checks the whole backup and makes the machine's disks. `machine` is its description with the networks it has here.
pub(crate) fn prepare<'a>(
    store: &Store,
    backup: &'a Backup,
    mut machine: Value,
    wanted: &Wanted,
    helper: &str,
) -> Result<Prepared<'a>> {
    let name = wanted.name.clone().unwrap_or_else(|| backup.machine_name.clone());
    let mut took = Vec::new();
    let mut since = Instant::now();
    let mut lap = |what: &'static str| {
        took.push((what, since.elapsed()));
        since = Instant::now();
    };
    fs::create_dir_all(&wanted.work)?;
    let folder = Folder(wanted.work.join(format!("{LAID_OUT}{}-{}", std::process::id(), crate::store::word()?)));
    backup.lay_out(store, &folder.0)?;
    lap("read and check the backup");

    crate::go_on()?;
    let mut made = Made::default();
    let disks = disks(&mut machine, backup, &folder.0, helper, &mut made)?;
    for (block, _) in &disks {
        // They are in virtax now, and the room may be needed.
        fs::remove_file(folder.0.join(format!("disk-{block}")))?;
    }
    lap("write the disks");
    Ok(Prepared { backup, machine, name, disks, took, made, folder, or_fresh: wanted.or_fresh })
}

impl Prepared<'_> {
    /// Answers the machine, and what was made of it, which is removed unless it is kept.
    pub(crate) fn start(self) -> Result<(Restored, Made)> {
        let Self { backup, machine, name, disks, mut took, mut made, folder, or_fresh } = self;
        let since = Instant::now();
        let boot = backup.described.disks.first().context("the backup describes no disk")?;
        let (mut told, first) = arguments(&machine, boot)?;
        crate::go_on()?;
        let boot = &disks.iter().find(|(block, _)| *block == first).context("the boot disk is not in the backup")?.1;
        // If this is killed here, virtax starts the machine anew from its disk. It must not look as if it had come back.
        told.splice(
            0..0,
            ["machine", "create", boot, "--json", &format!("--name={name}{UNFINISHED}")].map(str::to_owned),
        );
        let told: Vec<_> = told.iter().map(String::as_str).collect();
        if backup.off() {
            let id = leave_off(boot, &told, &mut made)?;
            took.push(("make it, and leave it off", since.elapsed()));
            let restored = finished(&id, &machine, &name)?;
            return Ok((Restored { id, name, addresses: restored, anew: false, off: true, because: None, took }, made));
        }
        let (memory, size) = (folder.0.join("memory"), backup.memory.size);
        let assets = match &backup.assets {
            None => None,
            Some(it) => {
                let file = assets_kept(Path::new("/proc"), &ASSETS)?.join("seen").join(format!("{}.assets", it.name));
                keep(&folder.0.join(format!("assets-{}", it.name)), &file)?;
                Some((it.name.clone(), file))
            }
        };
        let saved = Saved {
            state: fs::read(folder.0.join("state"))?,
            or_fresh,
            assets,
            lay: Box::new(move |region| lay(&memory, size, region)),
        };
        let handover = Handover::stand(Path::new(MONITORS), boot, saved)?;
        let id = made.note("machine", &vx(&told)?)?;
        handover.wait(PATIENCE)?;
        let until = Instant::now() + PATIENCE;
        let mut because = None;
        loop {
            crate::go_on()?;
            let now = vx(&["machine", "get", &id, "--json"])?;
            if now["phase"] == "running" {
                break;
            }
            let waiting = now["waiting"].as_str().unwrap_or_default();
            if let Some(why) = could_not_start(waiting) {
                ensure!(
                    or_fresh,
                    "its memory cannot go on here: {why}. Restore it with --or-fresh to start it from its disks, as after a power cut"
                );
                because.get_or_insert(why);
            }
            ensure!(
                Instant::now() < until,
                "the machine was handed over and does not run: virtax calls it {}. {waiting}",
                text(&now, "phase")?
            );
            sleep(Duration::from_millis(100));
        }
        // Only now may virtax find its monitors at their own sockets again.
        drop(handover);
        let up = answers(&id)?;
        // A machine that was started anew has not been up for as long as this took.
        let anew = up <= since.elapsed().as_secs_f64();
        ensure!(
            !anew || or_fresh,
            "it started anew, without the memory it had. Restore it with --or-fresh if its disks are enough"
        );
        took.push(("lay the memory and start", since.elapsed()));

        let addresses = finished(&id, &machine, &name)?;
        if machine["phase"] == "paused" {
            within(PATIENCE, &["machine", "pause", "--wait", &id])?;
        }
        Ok((Restored { id, name, addresses, anew, off: false, because, took }, made))
    }
}

/// Makes a machine that was switched off, and leaves it so. Virtax starts every machine it makes, so this one's request to
/// start is kept from all monitors until it is stopped: nothing in it ever runs.
fn leave_off(boot: &str, told: &[&str], made: &mut Made) -> Result<String> {
    let never = Box::new(|_: &str| bail!("it was switched off, and stays so"));
    let handover = Handover::stand(
        Path::new(MONITORS),
        boot,
        Saved { state: Vec::new(), or_fresh: false, assets: None, lay: never },
    )?;
    let id = made.note("machine", &vx(told)?)?;
    let until = Instant::now() + PATIENCE;
    loop {
        crate::go_on()?;
        let told = within(Duration::from_secs(15), &["machine", "stop", "--force", "--wait", &id]);
        // A new machine is called stopped until it starts, so what virtax wants it to be counts as well.
        if is_off(&vx(&["machine", "get", &id, "--json"])?) {
            break;
        }
        ensure!(Instant::now() < until, "virtax does not leave the machine switched off: {told:?}");
        sleep(Duration::from_millis(100));
    }
    drop(handover);
    Ok(id)
}

fn is_off(machine: &Value) -> bool {
    machine["phase"] == "stopped" && machine["wanted"] == "stopped"
}

/// Gives a machine that is whole its own name, and answers its addresses.
fn finished(id: &str, asked: &Value, name: &str) -> Result<Vec<String>> {
    let now = vx(&["machine", "get", id, "--json"])?;
    ensure!(likeness(&now, asked) == likeness(asked, asked), "virtax made the machine otherwise than it was:\n{now}");
    run("vx", &["machine", "update", id, &format!("--name={name}")])?;
    let devices = now["shape"]["devices"].as_array().into_iter().flatten();
    Ok(devices.filter_map(|device| device["address"].as_str().map(str::to_owned)).collect())
}

/// Why virtax could not start a machine, out of what it says the machine waits for; none while it only takes its time.
fn could_not_start(waiting: &str) -> Option<String> {
    let (_, why) = waiting.split_once("could not start it, ")?;
    // "once since 21:02 UTC: the reason; it is started again at 21:03 UTC"
    let why = why.split_once("UTC: ").map_or(why, |(_, why)| why);
    Some(why.rsplit_once("; it is started again").map_or(why, |(why, _)| why).to_owned())
}

/// The laid out backup, removed when this ends: it holds the machine's memory.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Whether the addresses the machine had are free.
fn free(machine: &Value, all: &Value) -> Result<()> {
    for ours in machine["shape"]["devices"].as_array().into_iter().flatten().filter(|it| it["kind"] == "net") {
        for other in listed(all) {
            let mut theirs = other["shape"]["devices"].as_array().into_iter().flatten();
            if theirs.any(|device| device["address"] == ours["address"]) {
                let (id, name) = (text(other, "id")?, text(other, "name").unwrap_or_default());
                let address = text(ours, "address")?;
                ensure!(
                    !name.ends_with(UNFINISHED),
                    "{name} is left of a restore that was killed, and holds the address {address}. It started anew \
                     without its memory: remove it and its disks with vx machine remove {id}"
                );
                bail!("the machine {name} ({id}) has the address {address} here already");
            }
        }
    }
    Ok(())
}

/// Finds or makes the networks the machine was in, and names them in its description.
pub(crate) fn networks(machine: &mut Value, networks: &[Value], made: &mut Made) -> Result<()> {
    let here = vx(&["network", "list", "--json"])?;
    for network in networks {
        let same = |it: &&Value| it["name"] == network["name"] && it["range"] == network["range"];
        let id = match listed(&here).into_iter().find(same) {
            Some(found) => text(found, "id")?,
            None => {
                let mut told = vec!["network".to_owned(), "create".into(), "--json".into()];
                for (key, option) in [("name", "name"), ("range", "range")] {
                    told.extend(network[key].as_str().map(|value| format!("--{option}={value}")));
                }
                told.extend(marks(network)?);
                made.note("network", &vx(&told.iter().map(String::as_str).collect::<Vec<_>>())?)?
            }
        };
        for device in machine["shape"]["devices"].as_array_mut().into_iter().flatten() {
            if device["network"] == network["id"] {
                device["network"] = json!(id);
            }
        }
    }
    Ok(())
}

/// The labels and tags of a thing, as `vx` takes them.
pub(crate) fn marks(of: &Value) -> Result<Vec<String>> {
    let labels = of["labels"].as_object().into_iter().flatten();
    let labels = labels.map(|(key, value)| format!("--label={key}={}", value.as_str().unwrap_or_default()));
    Ok(labels.chain(words(&of["tags"])?.into_iter().map(|tag| format!("--tag={tag}"))).collect())
}

/// Makes the machine's disks, writes what they held, reads it back, and names them in its description.
fn disks(
    machine: &mut Value,
    backup: &Backup,
    folder: &Path,
    source: &str,
    made: &mut Made,
) -> Result<Vec<(String, String)>> {
    let mut disks = Vec::new();
    let devices = machine["shape"]["devices"].as_array_mut().context("the machine's devices are not described")?;
    for device in devices.iter_mut().filter(|device| device["kind"] == "block") {
        let block = text(device, "name")?;
        let image = backup.disks.iter().find(|image| image.name == block);
        let image = image.with_context(|| format!("the disk {block} is not in the backup"))?;
        ensure!(image.size % MIB == 0, "the disk {block} has a strange size");
        let old = backup.described.disks.iter().find(|disk| disk["id"] == device["disk"]);
        let old = old.with_context(|| format!("the disk {block} is not described"))?;
        let name = format!("--name={}", old["name"].as_str().unwrap_or(&block));
        let (size, marks) = (image.size.to_string(), marks(old)?);
        let mut told = vec!["disk", "create", &size, "--json", &name];
        told.extend(marks.iter().map(String::as_str));
        let id = made.note("disk", &vx(&told)?)?;
        device["disk"] = json!(id);
        disks.push((block, id));
    }
    let called = format!("--name={HELPER}{}", std::process::id());
    let boot = made.note("disk", &vx(&["disk", "copy", source, &called, "--json"])?)?;
    for id in disks.iter().map(|(_, id)| id).chain([&boot]) {
        within(PATIENCE, &["disk", "wait", id])?;
    }
    let blocks: Vec<_> = disks.iter().enumerate().map(|(index, (_, id))| format!("--block=land{index}={id}")).collect();
    let mut told = vec!["machine", "create", &boot, &called, "--memory=256M", "--json"];
    told.extend(blocks.iter().map(String::as_str));
    told.extend(["--command=sleep", "--", "86400"]);
    let helper = made.note("machine", &vx(&told)?)?;
    answers(&helper)?;
    for (index, (block, _)) in disks.iter().enumerate() {
        write(&helper, &format!("land{index}"), &folder.join(format!("disk-{block}")))
            .with_context(|| format!("the disk {block} could not be written"))?;
    }
    made.remove(&helper)?;
    made.remove(&boot)?;
    Ok(disks)
}

/// Waits until a machine answers, and says for how many seconds it has been up. Nothing is run in it: a machine may have no
/// shell, nor any other program than its own.
fn answers(machine: &str) -> Result<f64> {
    let until = Instant::now() + PATIENCE;
    loop {
        crate::go_on()?;
        let read = within(Duration::from_secs(10), &["machine", "fs", "read", machine, "/proc/uptime"]);
        let up = read.and_then(|said| {
            Ok(said.split_whitespace().next().context("it does not say how long it is up")?.parse()?)
        });
        match up {
            Ok(up) => return Ok(up),
            Err(error) if Instant::now() > until => return Err(error.context("the machine does not answer")),
            Err(_) => sleep(Duration::from_millis(200)),
        }
    }
}

/// Runs a script in a machine with what `feed` writes as its input, and answers what it says.
pub(crate) fn inside(
    machine: &str,
    most: u32,
    script: &str,
    feed: impl FnOnce(&mut dyn std::io::Write) -> Result<()>,
) -> Result<String> {
    let mut child = Command::new("timeout")
        .args([&most.to_string(), "vx", "machine", "exec", "--input", machine, "--", "sh", "-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot run vx")?;
    let fed = {
        let mut input = child.stdin.take().context("no input")?;
        feed(&mut input)
    };
    let done = child.wait_with_output()?;
    if !done.status.success() {
        let said = String::from_utf8_lossy(&done.stderr).trim().to_owned();
        bail!(
            "a command in {machine} ended with {}: {}",
            done.status,
            if said.is_empty() { "it said nothing" } else { &said }
        );
    }
    fed?;
    Ok(String::from_utf8(done.stdout)?)
}

/// The stretches of a file that hold data, in whole MiB: where each begins and how long it is.
fn stretches(file: &File) -> Result<Vec<(u64, u64)>> {
    let size = file.metadata()?.len();
    let mut found: Vec<(u64, u64)> = Vec::new();
    let mut chunk = vec![0; MIB as usize];
    let mut at = 0;
    while at < size {
        // Holes are passed over where the file system tells of them; what it does not tell is read, and is zeros.
        at = match rustix::fs::seek(file, rustix::fs::SeekFrom::Data(at)) {
            Ok(next) => next / MIB * MIB,
            Err(rustix::io::Errno::NXIO) => break,
            Err(_) => at,
        };
        let part = &mut chunk[..usize::try_from(MIB.min(size - at))?];
        file.read_exact_at(part, at)?;
        if part.iter().any(|byte| *byte != 0) {
            match found.last_mut() {
                Some((from, count)) if *from + *count == at / MIB && *count < STRETCH => *count += 1,
                _ => found.push((at / MIB, 1)),
            }
        }
        at += MIB;
    }
    Ok(found)
}

/// Finds the disk by the name of its block, which virtax gives as its serial number.
const FIND: &str = r#"set -e; for it in /sys/block/vd*; do [ "$(cat $it/serial)" = "$NAME" ] && dev=/dev/${it##*/}; done; [ -b "$dev" ]"#;

fn write(helper: &str, block: &str, from: &Path) -> Result<()> {
    let mut file = File::open(from)?;
    let stretches = stretches(&file)?;
    let find = format!("NAME={block}; {FIND}");
    let script = format!(
        "{find}; if grep -q \"^$dev \" /proc/mounts; then umount $dev; fi; blkdiscard $dev
        while read at count; do dd of=$dev bs=1M iflag=fullblock conv=notrunc seek=$at count=$count 2>/dev/null; done
        sync; blockdev --flushbufs $dev; echo 3 > /proc/sys/vm/drop_caches"
    );
    let mut sent = Sha256::new();
    inside(helper, 600, &script, |input| {
        let mut data = Vec::new();
        for (at, count) in &stretches {
            crate::go_on()?;
            data.clear();
            file.seek(SeekFrom::Start(at * MIB))?;
            (&mut file).take(count * MIB).read_to_end(&mut data)?;
            sent.update(&data);
            input.write_all(format!("{at} {count}\n").as_bytes())?;
            input.write_all(&data)?;
        }
        Ok(())
    })?;
    let script =
        format!("{find}; while read at count; do dd if=$dev bs=1M skip=$at count=$count 2>/dev/null; done | sha256sum");
    let read = inside(helper, 600, &script, |input| {
        let lines: String = stretches.iter().map(|(at, count)| format!("{at} {count}\n")).collect();
        Ok(input.write_all(lines.as_bytes())?)
    })?;
    let sent: String = sent.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    ensure!(read.split_whitespace().next() == Some(sent.as_str()), "it does not hold what was written to it");
    Ok(())
}

/// Lays a machine's memory into the region virtax made for it, which is all zeros.
fn lay(memory: &Path, size: u64, region: &str) -> Result<()> {
    let region = Region::of(region)?;
    ensure!(region.size() == size, "virtax made {} bytes of memory for a machine that had {size}", region.size());
    let file = File::open(memory)?;
    for (at, count) in stretches(&file)? {
        let mut data = vec![0; usize::try_from((count * MIB).min(size - at * MIB))?];
        file.read_exact_at(&mut data, at * MIB)?;
        region.write(at * MIB, &data)?;
    }
    Ok(())
}

/// The folder in which this server's monitors keep assets. Each later capture of a machine reads its assets there, so they
/// stay when the restore is done, and virtax removes what no machine needs. virtax names them by what they hold.
fn assets_kept(processes: &Path, usual: &[&str]) -> Result<PathBuf> {
    let me = rustix::process::geteuid().as_raw();
    for entry in fs::read_dir(processes)?.flatten() {
        // Anybody can call a process virtax-worker: only one of root's, or of whoever runs this, is believed.
        if !entry.metadata().is_ok_and(|it| it.uid() == 0 || it.uid() == me) {
            continue;
        }
        // Most entries are no processes, and one may end meanwhile.
        let Ok(line) = fs::read(entry.path().join("cmdline")) else { continue };
        let mut words = line.split(|byte| *byte == 0).filter_map(|word| std::str::from_utf8(word).ok());
        if words.next().and_then(|program| Path::new(program).file_name()) != Some("virtax-worker".as_ref()) {
            continue;
        }
        while let Some(word) = words.next() {
            let told = if word == "--vmm-assets" { words.next() } else { word.strip_prefix("--vmm-assets=") };
            if let Some(told) = told.filter(|told| !told.is_empty()) {
                return Ok(told.into());
            }
        }
    }
    let found = usual.iter().map(Path::new).find(|folder| folder.is_dir());
    Ok(found.or(usual.last().map(Path::new)).context("no folder")?.to_owned())
}

/// Puts a file where it stays, whole or not at all, unless it is there. Its holes stay holes.
fn keep(from: &Path, to: &Path) -> Result<()> {
    if to.exists() {
        return Ok(());
    }
    let making = to.with_extension(crate::store::word()?);
    fs::create_dir_all(to.parent().context("no folder")?)?;
    let kept = (|| -> Result<()> {
        let (from, file) = (File::open(from)?, File::create_new(&making)?);
        let size = from.metadata()?.len();
        file.set_len(size)?;
        for (at, count) in stretches(&from)? {
            let mut data = vec![0; usize::try_from((count * MIB).min(size - at * MIB))?];
            from.read_exact_at(&mut data, at * MIB)?;
            file.write_all_at(&data, at * MIB)?;
        }
        file.set_permissions(fs::Permissions::from_mode(0o444))?;
        Ok(fs::rename(&making, to)?)
    })();
    if kept.is_err() {
        let _ = fs::remove_file(&making);
    }
    kept.with_context(|| format!("cannot keep the assets in {}", to.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rich() -> (Value, Value) {
        let machine = json!({"id":"mch_1","inside":{"args":["86400"],"command":["sleep"],"env":{"A":"b c=d"},"envFrom":[],
            "files":[],"services":[],"stopSignal":"INT","user":"root","whenItEnds":"restart","workdir":"/tmp"},
            "labels":{"x":""},"made":"2026-12-27T08:32:58Z","name":"rich","needs":{"architecture":"x86-64"},
            "on":"worker-0","phase":"running","shape":{"cpus":1,"devices":[{"disk":"dsk_1","kind":"block","name":"boot"},
            {"disk":"dsk_2","kind":"block","mountAt":"/data","name":"data"},{"address":"10.150.4.0","egress":[
            {"action":"deny","ports":[25,{"from":80,"to":90}],"protocol":"tcp","to":"10.0.0.0/8"},{"action":"allow",
            "ports":[],"to":"0.0.0.0/0"}],"kind":"net","name":"eth0","names":["db","db2"],"network":"net_1"},
            {"address":"10.150.4.1","egress":false,"kind":"net","name":"eth1","names":[],"network":"net_1"}],
            "kind":"oci","memory":209715200,"most":{"cpus":2,"memory":478150656}},"tags":["t1"],"wanted":"running"});
        let boot =
            json!({"id": "dsk_1", "says": {"command": ["/entry"], "args": ["serve"], "workdir": "/srv", "env": {}}});
        (machine, boot)
    }

    #[test]
    fn virtax_says_why_a_machine_could_not_start() {
        let said = "the vmm refused to take the machine: transport error; its worker could not start it, once since 13:16 UTC: \
                    processor 0: this host's processor lacks features: leaf 0x7.0 Ebx 0x2810 (bits 4, 11); it is started again at 13:16 UTC";
        assert_eq!(
            could_not_start(said).unwrap(),
            "processor 0: this host's processor lacks features: leaf 0x7.0 Ebx 0x2810 (bits 4, 11)"
        );
        assert_eq!(could_not_start("its disk dsk_1 is being copied"), None);
        assert_eq!(could_not_start(""), None);
    }

    #[test]
    fn a_machine_is_told_again_as_it_was_told() {
        let (machine, boot) = rich();
        let (told, first) = arguments(&machine, &boot).unwrap();
        assert_eq!(first, "boot");
        let expected = [
            "--cpus=1",
            "--memory=209715200",
            "--most-cpus=2",
            "--most-memory=478150656",
            "--block=data=dsk_2:/data",
            "--net=eth0=net_1:10.150.4.0",
            "--known-as=eth0=db",
            "--known-as=eth0=db2",
            "--egress=eth0=deny 10.0.0.0/8 tcp 25,80-90",
            "--egress=eth0=allow 0.0.0.0/0",
            "--net=eth1=net_1:10.150.4.1",
            "--egress=eth1=none",
            "--workdir=/tmp",
            "--user=root",
            "--stop-signal=INT",
            "--when-it-ends=restart",
            "--command=sleep",
            "--env=A=b c=d",
            "--label=x=",
            "--tag=t1",
            "--",
            "86400",
        ];
        assert_eq!(told, expected);
    }

    #[test]
    fn what_only_the_image_said_is_said_by_the_machine() {
        let (mut machine, boot) = rich();
        machine["inside"] = json!({"args": [], "command": [], "env": {}});
        let (told, _) = arguments(&machine, &boot).unwrap();
        assert!(told.contains(&"--command=/entry".into()) && told.contains(&"--workdir=/srv".into()));
        assert_eq!(told[told.len() - 2..], ["--", "serve"]);
        machine["inside"]["args"] = json!(["other"]);
        assert_eq!(
            arguments(&machine, &boot).unwrap().0.last().unwrap(),
            "other",
            "its own words come before the image's"
        );
        machine["inside"]["command"] = json!(["own"]);
        machine["inside"]["args"] = json!([]);
        assert_eq!(
            arguments(&machine, &boot).unwrap().0.last().unwrap(),
            "--",
            "the image's words are for its command"
        );
    }

    #[test]
    fn what_cannot_be_restored_is_refused_and_not_left_out() {
        let (machine, boot) = rich();
        let refused = |change: &dyn Fn(&mut Value)| {
            let mut machine = machine.clone();
            change(&mut machine);
            arguments(&machine, &boot).is_err()
        };
        assert!(!refused(&|_| ()));
        assert!(refused(&|it| it["inside"]["files"] = json!([{"path": "/key"}])));
        assert!(refused(&|it| it["inside"]["envFrom"] = json!(["sto_1"])));
        assert!(refused(&|it| it["inside"]["env"]["PASSWORD"] = json!({"store": "sto_1", "name": "DB"})));
        assert!(refused(&|it| it["shape"]["kind"] = json!("efi")));
        assert!(refused(&|it| it["shape"]["something"] = json!("new")));
        assert!(refused(&|it| it["shape"]["devices"][2]["something"] = json!("new")));
    }

    #[test]
    fn only_what_a_dead_lifeboat_left_is_removed() {
        // No process has so high a number.
        assert!(left_behind("restore-4294967295-ab12", LAID_OUT));
        assert!(left_behind("restore-4294967295-ab12.part-cd34", LAID_OUT));
        assert!(left_behind("lifeboat-helper-4294967295", HELPER));
        for name in ["restore-", "restore-notes", "my-restore-4294967295", "lifeboat-helper", "shop"] {
            assert!(!left_behind(name, LAID_OUT) && !left_behind(name, HELPER), "{name} is somebody's own");
        }
        #[cfg(target_os = "linux")]
        assert!(!left_behind(&format!("restore-{}-ab12", std::process::id()), LAID_OUT), "it is at work");
    }

    #[test]
    fn a_file_is_cut_where_it_holds_data() {
        let file = tempfile::tempfile().unwrap();
        file.set_len(200 * MIB).unwrap();
        for at in [3, 4, 50] {
            file.write_all_at(b"x", at * MIB + 77).unwrap();
        }
        file.write_all_at(&vec![1; (40 * MIB) as usize], 100 * MIB).unwrap();
        file.write_all_at(&vec![0; MIB as usize], 60 * MIB).unwrap();
        assert_eq!(stretches(&file).unwrap(), [(3, 2), (50, 1), (100, 32), (132, 8)]);
    }

    #[test]
    fn a_new_machine_that_has_not_started_yet_is_not_switched_off() {
        assert!(!is_off(&json!({"phase": "stopped", "wanted": "running"})));
        assert!(!is_off(&json!({"phase": "running", "wanted": "stopped"})));
        assert!(is_off(&json!({"phase": "stopped", "wanted": "stopped"})));
    }

    #[test]
    fn assets_go_where_this_virtax_keeps_them() {
        let dir = tempfile::tempdir().unwrap();
        let (new, old, processes) = (dir.path().join("new"), dir.path().join("old"), dir.path().join("proc"));
        fs::create_dir_all(processes.join("7")).unwrap();
        fs::create_dir_all(processes.join("8")).unwrap();
        fs::write(processes.join("8/cmdline"), "vim\0--vmm-assets\0/not/this\0").unwrap();
        let usual = [new.to_str().unwrap(), old.to_str().unwrap()];
        assert_eq!(assets_kept(&processes, &usual).unwrap(), old);
        fs::create_dir(&old).unwrap();
        assert_eq!(assets_kept(&processes, &usual).unwrap(), old);
        fs::create_dir(&new).unwrap();
        assert_eq!(assets_kept(&processes, &usual).unwrap(), new);
        for said in ["--vmm-assets\0/mnt/nvme\0", "--held\0/x\0--vmm-assets=/mnt/nvme\0"] {
            fs::write(processes.join("7/cmdline"), format!("/usr/bin/virtax-worker\0{said}")).unwrap();
            assert_eq!(assets_kept(&processes, &usual).unwrap(), Path::new("/mnt/nvme"));
        }
    }

    #[test]
    fn assets_are_kept_whole_and_never_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a"), dir.path().join("seen/b.assets"));
        let bytes = [vec![0; 3 << 20], b"end".to_vec()].concat();
        fs::write(&from, &bytes).unwrap();
        keep(&from, &to).unwrap();
        assert_eq!(fs::read(&to).unwrap(), bytes);
        fs::write(&from, b"other").unwrap();
        keep(&from, &to).unwrap();
        assert_eq!(fs::read(&to).unwrap(), bytes);
        assert_eq!(fs::read_dir(dir.path().join("seen")).unwrap().count(), 1);
    }
}
