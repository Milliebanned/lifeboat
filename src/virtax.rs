//! What virtax says about a machine: through `vx`, through `virtax-control layers`, and in the worker's own record.

use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail, ensure};
use serde_json::Value;

use crate::backup::{Described, Wanted};
use crate::pool::Pool;

/// How often a backup is begun anew when somebody else captured the machine at the same moment.
const TRIES: usize = 3;
/// How long virtax may take to store a point.
const PATIENCE: Duration = Duration::from_secs(300);
/// How long a point that is no longer wanted may take to be stored before it is left for the next backup to remove.
const FINISHES: Duration = Duration::from_secs(10);
/// The same while the machines are paused for it: rather no backup than a server that stands still.
const STILL: Duration = Duration::from_secs(20);
/// How long machines are kept paused when virtax is busy with something else, before they go on and it is tried anew.
const SHORT: Duration = Duration::from_secs(1);
/// Virtax merges the layers of a machine's memory once there are this many. That writes all of it again, and a capture
/// asked for meanwhile waits for it.
const MERGES: usize = 8;
/// How long virtax may take to begin that.
const BEGINS: Duration = Duration::from_secs(5);

pub struct Virtax {
    /// The worker's record of the machines it runs and the layers under their memory.
    pub held: PathBuf,
    /// The control node's configuration, which `virtax-control layers` asks for.
    pub control: PathBuf,
}

/// A point that is removed again when this ends, however that comes.
pub struct Point(String);

impl Point {
    #[must_use]
    pub fn id(&self) -> &str {
        &self.0
    }

    /// Leaves the point in virtax, and answers its id.
    #[must_use]
    pub fn keep(mut self) -> String {
        if let Err(error) = run("vx", &["point", "update", &self.0, "--name=lifeboat"]) {
            eprintln!("{error:#}");
        }
        std::mem::take(&mut self.0)
    }
}

impl Drop for Point {
    fn drop(&mut self) {
        if self.0.is_empty() {
            return;
        }
        // Without its point, virtax's worker goes on trying to store what it captured for half a minute, and the machine
        // stands still as long, if it was paused. So the point is only removed once it is stored, or failed.
        let most = FINISHES.as_secs().to_string();
        let waited = Command::new("timeout").args([&most, "vx", "point", "wait", &self.0]).output();
        if waited.is_ok_and(|done| done.status.code() == Some(124)) {
            eprintln!("virtax has not stored the point {} yet: the next backup removes it", self.0);
            return;
        }
        if let Err(error) = run("vx", &["point", "remove", &self.0]) {
            eprintln!("the point {} stays behind; remove it with: vx point remove {0}\n  {error:#}", self.0);
        }
    }
}

pub(crate) fn run(program: &str, arguments: &[&str]) -> Result<String> {
    let done = Command::new(program).args(arguments).output().with_context(|| format!("cannot run {program}"))?;
    if !done.status.success() {
        let said = [done.stderr, done.stdout].concat();
        bail!(
            "{program} {} failed: {}",
            arguments[..2.min(arguments.len())].join(" "),
            String::from_utf8_lossy(&said).trim()
        );
    }
    Ok(String::from_utf8(done.stdout)?)
}

/// The same for what waits: virtax itself may wait for ever.
pub(crate) fn within(most: Duration, arguments: &[&str]) -> Result<String> {
    let seconds = most.as_secs().to_string();
    run("timeout", &[&[&seconds, "vx"], arguments].concat()).with_context(|| {
        format!("vx {} did not end well within {seconds} s", arguments[..2.min(arguments.len())].join(" "))
    })
}

pub(crate) fn vx(arguments: &[&str]) -> Result<Value> {
    serde_json::from_str(&run("vx", arguments)?).context("vx answered something that is no JSON")
}

pub(crate) fn text(value: &Value, key: &str) -> Result<String> {
    Ok(value[key].as_str().with_context(|| format!("virtax does not say the {key}"))?.to_owned())
}

/// The machines or other things in a list `vx` gives, whatever it wraps them in.
pub(crate) fn listed(value: &Value) -> Vec<&Value> {
    match value {
        Value::Array(all) => all.iter().collect(),
        Value::Object(fields) => fields.values().filter_map(Value::as_array).flatten().collect(),
        _ => Vec::new(),
    }
}

/// A machine's memory as its worker holds it.
#[derive(Debug, PartialEq, Eq)]
struct Chain {
    size: u64,
    under: Vec<String>,
    own: String,
}

fn chain(record: &Value, machine: &str) -> Result<Chain> {
    let regions = record[machine]["regions"].as_array().context("this worker does not run the machine")?;
    let [region] = regions.as_slice() else {
        bail!("the machine's memory lies in {} regions; lifeboat backs up machines with one", regions.len());
    };
    ensure!(region["at"].as_u64() == Some(0), "the machine's memory does not begin at 0");
    ensure!(
        region["unsure"].as_bool() != Some(true),
        "virtax itself is not sure of the layers of this machine's memory"
    );
    let names = region["under"].as_array().context("the record names no layers")?;
    let under =
        names.iter().map(|name| Ok(name.as_str().context("a strange layer")?.to_owned())).collect::<Result<_>>()?;
    Ok(Chain { size: region["size"].as_u64().context("the record says no size")?, under, own: text(region, "own")? })
}

/// The layers of a point's memory: exactly those from before, and the one that was live until the capture. Virtax may
/// merge layers under a newer name, so their order is only ever taken from its record, never from their names.
fn captured(before: &Chain, after: &Chain) -> Option<Vec<String>> {
    let (last, rest) = after.under.split_last()?;
    (*last == before.own && rest == before.under && after.size == before.size).then(|| after.under.clone())
}

/// Whether the memory was frozen since. A merge of layers under the live one is no freeze.
fn is_cut(before: &Chain, now: &Chain) -> bool {
    now.own != before.own
}

/// A copy of a disk that is removed again when this ends. Virtax makes one by freezing what the disk holds: nothing is
/// copied, and a disk that nobody wrote to since has no new layer after it.
pub struct Copied(String);

impl Drop for Copied {
    fn drop(&mut self) {
        if let Err(error) = run("vx", &["disk", "remove", &self.0]) {
            eprintln!("a copy of a disk, {}, stays behind until the next backup: {error:#}", self.0);
        }
    }
}

/// The pieces virtax hands out its pool in.
const SEGMENT: u64 = 64 << 20;
/// What is left alone over what virtax keeps for itself.
const SPARE: u64 = 2 << 30;

/// How many more backups of this many disks fit in virtax's pool before it holds back the writes of disks it has.
///
/// Every freeze leaves each disk that was written to with one more layer, of a segment at least, and virtax merges those
/// of memory but not those of disks. At the end of the pool a machine paused for a backup could not go on.
fn room(pool: &Value, disks: usize, freezes: u64) -> Result<u64> {
    let bytes =
        |of: &Value, key: &str| of[key].as_u64().with_context(|| format!("virtax does not say the {key} of its pool"));
    let mut free = 0;
    for volume in pool["volumes"].as_array().context("virtax names no volumes of its pool")? {
        free += bytes(volume, "size")?.saturating_sub(bytes(volume, "used")?);
    }
    // What the machines themselves write meanwhile needs room as well.
    let left = free.saturating_sub(bytes(pool, "reserve")?).saturating_sub(SPARE);
    Ok(left / (SEGMENT * freezes * u64::try_from(disks.max(1))?))
}

/// The frozen layers of a disk from the bottom up, and how many segments of the pool each has. A new copy of a disk may have
/// a live layer as well, to which nobody has written.
fn layers(said: &str, copy: bool) -> Result<Vec<(String, usize)>> {
    let rows =
        said.lines().skip_while(|line| !line.starts_with("LAYER")).skip(1).filter(|line| !line.trim().is_empty());
    let mut found = Vec::new();
    let mut live = false;
    for row in rows {
        let fields: Vec<_> = row.split_whitespace().collect();
        let [name, is, whole, segments] = fields[..] else { bail!("virtax-control says something new: {row}") };
        ensure!(!live, "layer {name} lies over a live one");
        if copy && is == "live" && segments == "0" {
            live = true;
            continue;
        }
        ensure!(is == "frozen" && whole == "yes", "layer {name} of a disk is {is}, whole: {whole}");
        found.push((name.to_owned(), segments.parse()?));
    }
    ensure!(!found.is_empty(), "virtax-control names no layers of the disk");
    Ok(found)
}

/// A machine that is switched off, by its name, and copies of the disks in its blocks.
type Off<'a> = (String, &'a Value, Vec<(String, Copied)>);

/// Copies the disks of a machine that is switched off. It stays off, and its own disks stay as they are.
fn copy(machine: &Value) -> Result<Vec<(String, Copied)>> {
    let called = format!("--name={PASSING}{}", std::process::id());
    let devices = machine["shape"]["devices"].as_array().context("virtax names no devices")?;
    let mut copies = Vec::new();
    for device in devices.iter().filter(|device| device["kind"] == "block") {
        let made = vx(&["disk", "copy", &text(device, "disk")?, &called, "--json"])?;
        copies.push((text(device, "name")?, Copied(text(&made, "id")?)));
    }
    ensure!(!copies.is_empty(), "it has no disk");
    for (_, copy) in &copies {
        within(STILL, &["disk", "wait", &copy.0])?;
    }
    // Of a machine that ran meanwhile, the disks may be of different moments.
    let now = text(&vx(&["machine", "get", &text(machine, "id")?, "--json"])?, "phase")?;
    ensure!(now == "stopped", "it is {now} now; the next backup has it");
    Ok(copies)
}

/// Everything the machine is made of, as long as it is still what the point froze.
fn describe(id: &str, point: &Value) -> Result<Described> {
    let machine = vx(&["machine", "get", id, "--json"])?;
    ensure!(machine["shape"] == point["shape"], "the machine was changed while it was captured; try again");
    let devices = machine["shape"]["devices"].as_array().context("virtax names no devices")?;
    let (mut disks, mut networks) = (Vec::new(), Vec::<Value>::new());
    for device in devices {
        if device["kind"] == "block" {
            disks.push(vx(&["disk", "get", &text(device, "disk")?, "--json"])?);
        } else if networks.iter().all(|network| network["id"] != device["network"]) {
            networks.push(vx(&["network", "get", &text(device, "network")?, "--json"])?);
        }
    }
    let processors = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let model =
        processors.lines().find_map(|line| line.strip_prefix("model name")?.split_once(": ")).unwrap_or_default();
    let ran_on = format!("{} on {}", run("vx", &["version"])?.trim(), model.1);
    Ok(Described { machine, disks, networks, ran_on })
}

impl Virtax {
    fn chain(&self, machine: &str) -> Result<Chain> {
        let record = std::fs::read(&self.held).with_context(|| format!("cannot read {}", self.held.display()))?;
        chain(&serde_json::from_slice(&record)?, machine)
    }

    /// Captures a running machine, and says what its point is made of. The machine runs on.
    ///
    /// # Errors
    ///
    /// When it cannot be captured, or virtax does not say for sure what belongs to it.
    pub fn capture(&self, asked: &str, pool: &Path) -> Result<(Point, Wanted, Pool)> {
        let all = vx(&["machine", "list", "--json"])?;
        let found: Vec<_> = listed(&all).into_iter().filter(|it| it["id"] == asked || it["name"] == asked).collect();
        let [machine] = found[..] else { bail!("{} machines are called {asked}", found.len()) };
        for _ in 0..TRIES {
            let begun = self.begin(machine)?;
            begun.wait(PATIENCE)?;
            if let Some(memory) = self.taken(&begun)? {
                // Opened after the capture, so that it sees the layers this froze.
                let pool = Pool::open(pool)?;
                let wanted = self.wanted(&begun, memory, &pool)?;
                return Ok((begun.point, wanted, pool));
            }
        }
        bail!("somebody else kept capturing the machine at the same time; try again")
    }

    /// What a machine that is switched off is made of, with the copies its disks are read from; none when it is not.
    ///
    /// # Errors
    ///
    /// When its disks cannot be copied, or virtax does not say what belongs to them.
    pub fn off(&self, asked: &str, pool: &Path) -> Result<Option<(Vec<Copied>, Wanted, Pool)>> {
        let all = vx(&["machine", "list", "--json"])?;
        let found: Vec<_> = listed(&all).into_iter().filter(|it| it["id"] == asked || it["name"] == asked).collect();
        let [machine] = found[..] else { return Ok(None) };
        if machine["phase"] != "stopped" {
            return Ok(None);
        }
        let copies = copy(machine)?;
        let pool = Pool::open(pool)?;
        let wanted = self.wanted_off(&text(machine, "name").unwrap_or_default(), machine, &copies, &pool)?;
        Ok(Some((copies.into_iter().map(|(_, copy)| copy).collect(), wanted, pool)))
    }

    /// Captures all machines of this server at one moment: they are paused together, captured, and go on together. So
    /// what one machine has sent to another is in the memory of both, and their connections are whole. `lately` names the
    /// machines that were backed up a moment ago.
    ///
    /// # Errors
    ///
    /// When there is no machine to capture, or one of them cannot be captured.
    pub fn capture_all(&self, pool: &Path, lately: &[String]) -> Result<Moment> {
        let all = vx(&["machine", "list", "--json"])?;
        let (mut machines, mut off, mut left_out) = (Vec::new(), Vec::new(), Vec::new());
        for machine in listed(&all) {
            let (name, phase) = (text(machine, "name").unwrap_or_default(), text(machine, "phase")?);
            if crate::prove::passing(&name) {
                continue;
            }
            if phase == "stopped" {
                off.push((name, machine));
                continue;
            }
            let why = match self.chain(&text(machine, "id")?) {
                _ if phase != "running" && phase != "paused" => {
                    format!("it is {phase}; machines that run, are paused or are switched off are backed up")
                }
                Err(error) => format!("{error:#}"),
                Ok(_) => {
                    machines.push(machine);
                    continue;
                }
            };
            left_out.push((format!("the machine {name}"), why));
        }
        // They do not change, so they need not be of the same moment as the others.
        let mut still_off = Vec::new();
        for (name, machine) in off {
            match copy(machine) {
                Ok(copies) => still_off.push((name, machine, copies)),
                Err(error) => {
                    left_out.push((format!("the machine {name}, which is switched off"), format!("{error:#}")))
                }
            }
        }
        ensure!(!machines.is_empty() || !still_off.is_empty(), "there is no machine here to back up");
        if machines.is_empty() {
            let pool = Pool::open(pool)?;
            let off = self.switched_off(still_off, &pool, &mut left_out);
            ensure!(!off.is_empty(), "no machine here could be backed up: {left_out:?}");
            return Ok(Moment {
                machines: Vec::new(),
                off,
                left_out,
                pool,
                held_still: Duration::ZERO,
                more: u64::MAX,
            });
        }
        // Virtax stores a capture faster the less was written since the one before, and a machine that is paused waits for
        // part of that. The first of these stores most of it, the second what was written during the first. Right after
        // another backup of the same machines there is little anyway, and each capture takes room in the pool. A machine that
        // was restored since is another one: all of its memory was just written.
        let known = |machine: &&Value| machine["id"].as_str().is_some_and(|id| lately.iter().any(|it| it == id));
        let before = if machines.iter().all(known) { 0 } else { 2 };
        let disks = machines.iter().flat_map(|machine| machine["shape"]["devices"].as_array().into_iter().flatten());
        let disks = disks.filter(|device| device["disk"].is_string()).count();
        let more = room(&vx(&["cluster", "pool", "--json"])?, disks, u64::try_from(before)? + 2)?;
        ensure!(
            more > 0,
            "virtax's pool is nearly full, so nothing was paused and nothing is backed up: each backup keeps at least \
            64 MiB of it for every disk that was written to. Free some of it (README, \"What it costs\")"
        );
        self.settle(&machines, before)?;
        let running: Vec<_> = machines.iter().filter(|machine| machine["phase"] == "running").copied().collect();
        let mut held_still = Duration::ZERO;
        for tried in 1..=TRIES {
            let since = Instant::now();
            let still = Still::begin(&running)?;
            let begun = together(&machines, |machine| self.begin(machine))?;
            let until = since + if tried < TRIES { SHORT } else { STILL };
            let cut = begun.iter().try_for_each(|one| self.cut(one, until));
            still.end()?;
            held_still += since.elapsed();
            if let Err(error) = cut {
                crate::go_on()?;
                if tried == TRIES {
                    return Err(error);
                }
                // Virtax was busy. What it was asked for is done while the machines run, and then there is less to do.
                for one in &begun {
                    one.wait(PATIENCE)?;
                }
                continue;
            }
            // Virtax stores the points while the machines run again.
            for one in &begun {
                one.wait(PATIENCE)?;
            }
            let memories: Option<Vec<_>> = begun.iter().map(|one| self.taken(one)).collect::<Result<_>>()?;
            let Some(memories) = memories else { continue };
            let pool = Pool::open(pool)?;
            let wanted = begun.iter().zip(memories).map(|(one, memory)| self.wanted(one, memory, &pool));
            let wanted = wanted.collect::<Result<Vec<_>>>()?;
            let machines = begun.into_iter().map(|one| one.point).zip(wanted).collect();
            let off = self.switched_off(still_off, &pool, &mut left_out);
            return Ok(Moment { machines, off, left_out, pool, held_still, more: more - 1 });
        }
        bail!("somebody else kept capturing the machines at the same time; try again")
    }

    /// Lets machines go on that a killed lifeboat left paused, and removes its points.
    ///
    /// # Errors
    ///
    /// When virtax does not list its points.
    pub fn clear(&self) -> Result<()> {
        let_go_on(Path::new(NOTES))?;
        // A restore that was killed may stand between virtax and its monitors; one that is at work belongs there.
        if let Ok(_alone) = crate::restore::alone() {
            crate::handover::put_back(Path::new(crate::handover::MONITORS))?;
        }
        let alive = |process: u32| Path::new(&format!("/proc/{process}")).exists();
        for disk in listed(&vx(&["disk", "list", "--json"])?) {
            if left_behind(&text(disk, "name").unwrap_or_default(), alive) {
                drop(Copied(text(disk, "id")?));
            }
        }
        for point in listed(&vx(&["point", "list", "--json"])?) {
            let (name, of) = (text(point, "name").unwrap_or_default(), text(point, "of").unwrap_or_default());
            if left_behind(&name, alive) && self.chain(&of).is_ok() {
                drop(Point(text(point, "id")?));
            }
        }
        Ok(())
    }

    fn begin(&self, machine: &Value) -> Result<Begun> {
        let (id, name) = (text(machine, "id")?, text(machine, "name").unwrap_or_default());
        let before = self.chain(&id)?;
        let name_now = format!("{PASSING}{}", std::process::id());
        let point = Point(text(&vx(&["machine", "capture", &id, "--name", &name_now, "--json"])?, "id")?);
        Ok(Begun { id, name, before, point })
    }

    /// Has virtax store what the machines have written, while they run: with that many captures, and with more when it
    /// merges the layers of a machine's memory. A point is only ready once the merged layer is stored too.
    fn settle(&self, machines: &[&Value], captures: usize) -> Result<()> {
        let ids = machines.iter().map(|machine| text(machine, "id")).collect::<Result<Vec<_>>>()?;
        let full = || ids.iter().any(|id| self.chain(id).is_ok_and(|chain| chain.under.len() >= MERGES));
        let mut merged = false;
        for done in 0..captures + TRIES {
            let merges = full();
            let until = Instant::now() + BEGINS;
            while full() && Instant::now() < until {
                crate::go_on()?;
                std::thread::sleep(Duration::from_millis(20));
            }
            if done >= captures && !merges && !merged {
                break;
            }
            merged = false;
            for begun in together(machines, |machine| self.begin(machine))? {
                begun.wait(PATIENCE)?;
                merged |= self.taken(&begun)?.is_none();
            }
        }
        Ok(())
    }

    /// Waits until the moment of a paused machine's point is fixed: virtax has saved its state and frozen its memory, which
    /// is when its record names a new layer for what the machine writes from then on. Its disks cannot change before it goes
    /// on, and virtax lets it do so only once they are frozen as well.
    fn cut(&self, begun: &Begun, until: Instant) -> Result<()> {
        // The record may be missing or unsure for a moment while virtax writes it.
        while !self.chain(&begun.id).is_ok_and(|now| is_cut(&begun.before, &now)) {
            crate::go_on()?;
            ensure!(Instant::now() < until, "virtax did not capture {} in time", begun.name);
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }

    /// The layers of the machine's memory at the capture; none when somebody else captured it meanwhile.
    fn taken(&self, begun: &Begun) -> Result<Option<Vec<String>>> {
        Ok(captured(&begun.before, &self.chain(&begun.id)?))
    }

    /// What the machines that are switched off are made of, once their disks are copied. One of which that cannot be said
    /// does not keep the others from being backed up.
    fn switched_off(
        &self,
        all: Vec<Off>,
        pool: &Pool,
        left_out: &mut Vec<(String, String)>,
    ) -> Vec<(Vec<Copied>, Wanted)> {
        let mut found = Vec::new();
        for (name, machine, copies) in all {
            match self.wanted_off(&name, machine, &copies, pool) {
                Ok(wanted) => found.push((copies.into_iter().map(|(_, copy)| copy).collect(), wanted)),
                Err(error) => {
                    left_out.push((format!("the machine {name}, which is switched off"), format!("{error:#}")))
                }
            }
        }
        found
    }

    fn wanted_off(&self, name: &str, machine: &Value, copies: &[(String, Copied)], pool: &Pool) -> Result<Wanted> {
        let id = text(machine, "id")?;
        let disks = copies
            .iter()
            .map(|(block, copy)| self.frozen(block.clone(), &copy.0, pool, true))
            .collect::<Result<_>>()?;
        let mut described = describe(&id, machine)?;
        // It may have been switched on since; its disks were copied while it was off.
        described.machine["phase"] = machine["phase"].clone();
        Ok(Wanted {
            described,
            machine: id,
            machine_name: name.to_owned(),
            point_id: None,
            point: Value::Null,
            memory: (0, Vec::new()),
            disks,
        })
    }

    /// The block's name, and the size and layers of the disk in it.
    fn frozen(&self, block: String, volume: &str, pool: &Pool, copy: bool) -> Result<(String, u64, Vec<String>)> {
        let size = vx(&["disk", "get", volume, "--json"])?["size"].as_u64().context("no size of a disk is said")?;
        let control = self.control.to_str().context("a strange path")?;
        let layers = layers(&run("virtax-control", &["--config", control, "layers", volume])?, copy)?;
        for (layer, granted) in &layers {
            let here = pool.segments(layer);
            // More is no harm: virtax gives back pieces of a log that nothing reads any more, and their headers stay
            // until the place is used again. What the layer's own map names is what is read, and is checked.
            ensure!(here >= *granted, "virtax gave layer {layer} {granted} segments, and the pool has {here}");
        }
        Ok((block, size, layers.into_iter().map(|(layer, _)| layer).collect()))
    }

    fn wanted(&self, begun: &Begun, memory: Vec<String>, pool: &Pool) -> Result<Wanted> {
        let said = vx(&["point", "get", begun.point.id(), "--json"])?;
        ensure!(said["ready"].as_bool() == Some(true), "the point is not ready");
        let mut disks = Vec::new();
        for disk in said["disks"].as_array().context("the point names no disks")? {
            let (volume, block) = (text(disk, "disk")?, text(disk, "name")?);
            disks.push(self.frozen(block, &volume, pool, false)?);
        }
        Ok(Wanted {
            described: describe(&begun.id, &said)?,
            machine: begun.id.clone(),
            machine_name: begun.name.clone(),
            point_id: Some(begun.point.id().to_owned()),
            point: said,
            memory: (begun.before.size, memory),
            disks,
        })
    }
}

/// All machines of a server, captured at one moment.
pub struct Moment {
    pub machines: Vec<(Point, Wanted)>,
    /// The machines that are switched off, with the copies their disks are read from.
    pub off: Vec<(Vec<Copied>, Wanted)>,
    /// What is not in it, and why.
    pub left_out: Vec<(String, String)>,
    pub pool: Pool,
    /// How long the machines were paused.
    pub held_still: Duration,
    /// How many more backups like this fit in virtax's pool.
    pub more: u64,
}

/// What the name of a point begins with that lifeboat removes again, before the number of its process.
pub(crate) const PASSING: &str = "lifeboat-passing-";

fn left_behind(name: &str, alive: impl Fn(u32) -> bool) -> bool {
    name.strip_prefix(PASSING).and_then(|process| process.parse().ok()).is_some_and(|process| !alive(process))
}

/// A capture that was asked for.
struct Begun {
    id: String,
    name: String,
    before: Chain,
    point: Point,
}

impl Begun {
    fn wait(&self, most: Duration) -> Result<()> {
        // virtax itself tries for ever when it cannot store a point.
        within(most, &["point", "wait", self.point.id()])
            .with_context(|| format!("virtax did not finish the point {} of {}", self.point.id(), self.name))?;
        crate::go_on()
    }
}

/// Does the same with each of them at the same time.
fn together<T: Send>(all: &[&Value], does: impl Fn(&Value) -> Result<T> + Sync) -> Result<Vec<T>> {
    std::thread::scope(|scope| {
        let begun: Vec<_> = all.iter().map(|one| scope.spawn(|| does(one))).collect();
        let done: Vec<Result<T>> =
            begun.into_iter().map(|one| one.join().unwrap_or_else(|_| bail!("a thread broke"))).collect();
        done.into_iter().collect()
    })
}

/// Machines that are paused until this ends.
///
/// Another process lets them go on: it waits until this one closes the pipe between them, which the system does too when
/// this one is killed. It does not heed a request to end: a service manager sends that to all processes of a service. So no machine stays paused, whatever becomes of lifeboat.
struct Still(Child);

const LET_GO: &str = r#"trap "" HUP INT TERM; note=$1; shift; cat > /dev/null; end=$(($(date +%s) + 60)); for id; do (
    seen=0
    while [ $(date +%s) -lt $end ]; do
        timeout -s KILL 10 vx machine resume --wait "$id" > /dev/null 2>&1 && exit 0
        # It runs already. But when lifeboat was killed, its request to pause may still be on the way.
        if vx machine get "$id" --json 2> /dev/null | grep -q '"phase": "running"'; then seen=$((seen + 1)); else seen=0; fi
        [ $seen -ge 8 ] && exit 0
        sleep 0.25
    done
    echo "$id may still be paused; let it go on with: vx machine resume $id" >&2
    exit 1
) & all="$all $!"; done; bad=0; for one in $all; do wait "$one" || bad=1; done
[ $bad = 0 ] && rm -f "$note"; exit $bad"#;

/// Where it is noted which machines are paused for a backup, in a file with the number of lifeboat's process.
pub(crate) const NOTES: &str = "/run/lifeboat";
const NOTE: &str = "paused-";

/// Lets the machines go on that a dead lifeboat had paused, if the process that was to do so died with it.
fn let_go_on(notes: &Path) -> Result<()> {
    for entry in std::fs::read_dir(notes).into_iter().flatten() {
        let path = entry?.path();
        let process = path.file_name().and_then(|name| name.to_str()?.strip_prefix(NOTE)?.parse::<u32>().ok());
        if process.is_none_or(|process| Path::new(&format!("/proc/{process}")).exists()) {
            continue;
        }
        for id in std::fs::read_to_string(&path)?.split_whitespace() {
            // One that is gone, or runs, needs nothing.
            let paused = vx(&["machine", "get", id, "--json"]).is_ok_and(|machine| machine["phase"] == "paused");
            if paused {
                eprintln!("{id} was still paused for a backup that was killed, and goes on now");
                within(STILL, &["machine", "resume", "--wait", id])?;
            }
        }
        std::fs::remove_file(&path)?;
    }
    Ok(())
}

impl Still {
    fn begin(machines: &[&Value]) -> Result<Self> {
        let ids = machines.iter().map(|machine| text(machine, "id")).collect::<Result<Vec<_>>>()?;
        std::fs::create_dir_all(NOTES)?;
        let note = format!("{NOTES}/{NOTE}{}", std::process::id());
        crate::store::write_whole(Path::new(&note), ids.join("\n").as_bytes())?;
        let still = Self(
            Command::new("sh")
                .args(["-c", LET_GO, "sh", &note])
                .args(ids)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                // Ctrl-C ends the processes of this one's group.
                .process_group(0)
                .spawn()
                .context("cannot run sh")?,
        );
        together(machines, |machine| within(STILL, &["machine", "pause", "--wait", &text(machine, "id")?]))?;
        Ok(still)
    }

    fn end(mut self) -> Result<()> {
        ensure!(self.let_go()?, "a machine that was paused for the backup may still be paused");
        Ok(())
    }

    fn let_go(&mut self) -> Result<bool> {
        drop(self.0.stdin.take());
        Ok(self.0.wait()?.success())
    }
}

impl Drop for Still {
    fn drop(&mut self) {
        // It says itself which machine it could not let go on.
        let _ = self.let_go();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_room_in_the_pool_is_counted_in_backups() {
        let gib = 1u64 << 30;
        let pool =
            |used: u64| serde_json::json!({"reserve": 15 * gib, "volumes": [{"size": 60 * gib, "used": used * gib}]});
        assert_eq!(room(&pool(20), 4, 1).unwrap(), (25 * gib - SPARE) / (4 * SEGMENT));
        assert_eq!(room(&pool(20), 4, 2).unwrap(), (25 * gib - SPARE) / (8 * SEGMENT));
        assert_eq!(room(&pool(45), 4, 1).unwrap(), 0);
        assert_eq!(room(&pool(60), 0, 1).unwrap(), 0);
        assert!(room(&serde_json::json!({"volumes": []}), 1, 1).is_err());
    }

    fn held(under: &[&str], own: &str) -> Value {
        serde_json::json!({"m": {"regions": [{"name": "r", "at": 0, "size": 4096, "under": under, "own": own}]}})
    }

    #[test]
    fn only_points_of_a_dead_lifeboat_are_removed() {
        let alive = |process| process == 7;
        assert!(left_behind("lifeboat-passing-8", alive));
        assert!(!left_behind("lifeboat-passing-7", alive), "it is at work");
        for name in
            ["", "lifeboat", "lifeboat-passing-", "lifeboat-passing-x", "before-upgrade", "my lifeboat-passing-8"]
        {
            assert!(!left_behind(name, alive), "{name} is somebody's own");
        }
    }

    #[test]
    fn only_our_own_capture_is_taken() {
        let of = |under: &[&str], own: &str| chain(&held(under, own), "m").unwrap();
        let before = of(&["a", "b"], "c");
        assert_eq!(captured(&before, &of(&["a", "b", "c"], "d")).unwrap(), ["a", "b", "c"]);
        assert!(captured(&before, &before).is_none(), "nothing was captured");
        assert!(captured(&before, &of(&["a", "b", "c", "d"], "e")).is_none(), "somebody else captured it too");
        assert!(captured(&before, &of(&["ab", "c"], "d")).is_none(), "layers were merged meanwhile");
    }

    #[test]
    fn machines_go_on_only_after_a_freeze() {
        let of = |under: &[&str], own: &str| chain(&held(under, own), "m").unwrap();
        let before = of(&["a", "b"], "c");
        assert!(!is_cut(&before, &before));
        assert!(!is_cut(&before, &of(&["ab"], "c")), "layers were merged, and nothing is frozen");
        assert!(is_cut(&before, &of(&["a", "b", "c"], "d")));
    }

    #[test]
    fn an_order_virtax_gives_is_kept_though_the_names_say_otherwise() {
        // A merged layer has the newest name and lies at the bottom.
        let of = |under: &[&str], own: &str| chain(&held(under, own), "m").unwrap();
        assert_eq!(captured(&of(&["m.9"], "m.5"), &of(&["m.9", "m.5"], "m.a")).unwrap(), ["m.9", "m.5"]);
    }

    #[test]
    fn a_record_that_is_not_sure_is_refused() {
        let mut record = held(&["a"], "b");
        record["m"]["regions"][0]["unsure"] = true.into();
        assert!(chain(&record, "m").is_err());
        assert!(chain(&held(&["a"], "b"), "another").is_err());
    }

    #[test]
    fn a_disk_with_a_layer_that_is_not_whole_is_refused() {
        let of = |rows: &str, copy: bool| {
            layers(&format!("DISK\td\nOPEN\t-\nHELD\t-\nLAYER\tIS\tWHOLE\tSEGMENTS\n{rows}"), copy)
        };
        let said = |rows: &str| of(rows, false);
        assert_eq!(said("a\tfrozen\tyes\t2\nb\tfrozen\tyes\t1\n").unwrap(), [("a".into(), 2), ("b".into(), 1)]);
        assert!(said("a\tfrozen\tno\t2\n").is_err());
        assert!(said("a\tlive\t-\t1\n").is_err());
        assert!(said("").is_err());
        assert!(said("a\tfrozen\tyes\t2\nb\tlive\t-\t0\n").is_err());
        assert_eq!(
            of("a\tfrozen\tyes\t2\nb\tlive\t-\t0\n", true).unwrap(),
            [("a".into(), 2)],
            "a copy nobody wrote to"
        );
        assert!(of("a\tfrozen\tyes\t2\nb\tlive\t-\t1\n", true).is_err(), "somebody wrote to the copy");
        assert!(of("a\tfrozen\tno\t2\nb\tlive\t-\t0\n", true).is_err());
    }
}
