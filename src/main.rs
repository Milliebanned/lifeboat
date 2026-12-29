//! `lifeboat`: off-site backup for virtax.

use std::ffi::{OsStr, OsString};
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context as _, Result, ensure};
use clap::{Args, Parser, Subcommand};
use lifeboat::backup::{Backup, check, take};
use lifeboat::pool::Pool;
use lifeboat::prove::{Proof, prove};
use lifeboat::restore::{Restored, Wanted, hindered, restore};
use lifeboat::server::{self, Came, Outside, Server};
use lifeboat::store::{Kind, Store, make_key, write_whole};
use lifeboat::virtax::Virtax;

/// Off-site backup for virtax: lose the whole server, get every machine back on a new one, still running
#[derive(Parser)]
#[command(version)]
struct Lifeboat {
    #[command(subcommand)]
    does: Does,
}

#[derive(Args)]
struct At {
    /// Where backups are kept: a folder, or s3://bucket/folder
    #[arg(long, env = "LIFEBOAT_STORE")]
    store: PathBuf,
    /// The key file. Without it nobody can read the backups, you included: keep a copy away from this server
    #[arg(long, env = "LIFEBOAT_KEY")]
    key: PathBuf,
}

#[derive(Args)]
struct From {
    /// virtax's storage pool
    #[arg(long, default_value = "/var/lib/virtax/pool.img")]
    pool: PathBuf,
    /// The worker's record of the machines it runs
    #[arg(long, default_value = "/var/lib/virtax/worker/held.json")]
    held: PathBuf,
    /// The control node's configuration
    #[arg(long, default_value = "/etc/virtax/control.toml")]
    control: PathBuf,
}

#[derive(Args)]
struct By {
    /// Where the backup is laid out while it is restored
    #[arg(long, default_value = "/var/lib/lifeboat")]
    work: PathBuf,
    /// An image for the helper machine that writes the disks; give it once for each to try. None is downloaded when
    /// there is a disk called lifeboat-helper
    #[arg(long = "helper", default_values = [
        "docker.io/library/busybox:1.37",
        "public.ecr.aws/docker/library/busybox:1.37",
        "mirror.gcr.io/library/busybox:1.37",
    ])]
    helpers: Vec<String>,
}

/// A length of time as people write it: 90s, 15m, 6h or 1d.
fn length(said: &str) -> Result<Duration, String> {
    let wrong = || format!("{said} is no length of time such as 90s, 15m, 6h or 1d");
    let unit = said.chars().last().ok_or_else(wrong)?;
    let seconds = match unit {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86400,
        _ => return Err(wrong()),
    };
    let count: u64 = said[..said.len() - 1].parse().map_err(|_| wrong())?;
    let all = count.checked_mul(seconds).filter(|all| *all > 0).ok_or_else(wrong)?;
    Ok(Duration::from_secs(all))
}

#[derive(Subcommand)]
enum Does {
    /// Make an empty store, and a key if there is none
    Init(At),
    /// Back up every machine of this server, those that run at one moment, with their public ports and host names; or only one
    Backup {
        /// Only this machine: its name or id. It is not even paused
        machine: Option<String>,
        #[command(flatten)]
        at: At,
        #[command(flatten)]
        from: From,
        /// Keep the points in virtax too, in place of removing them once they are stored
        #[arg(long)]
        keep_point: bool,
    },
    /// Back up the whole server again and again, and start each backup to prove it, until this is ended
    Run {
        /// How often: 90s, 15m, 6h or 1d
        #[arg(long, value_parser = length)]
        every: Duration,
        /// How often a backup is started to prove it: the newest one, while the next backups go on. After every backup when
        /// left out
        #[arg(long, value_parser = length, conflicts_with = "no_proof")]
        prove_every: Option<Duration>,
        /// Only back up, and start nothing
        #[arg(long)]
        no_proof: bool,
        /// A command for the shell when a backup fails or does not prove good. LIFEBOAT_TROUBLE says what happened
        #[arg(long)]
        on_trouble: Option<String>,
        #[command(flatten)]
        at: At,
        #[command(flatten)]
        from: From,
        #[command(flatten)]
        by: By,
    },
    /// Start a backup beside the real machines, cut off from them and from everything else, see whether it goes on, and
    /// remove it again
    Prove {
        /// The backup, or a machine's name for its newest; the newest of the whole server when left out
        backup: Option<String>,
        #[command(flatten)]
        at: At,
        #[command(flatten)]
        by: By,
    },
    /// List the backups
    List(At),
    /// Read all of a backup, or of every backup, and say whether anything is missing or was changed
    Verify {
        /// The backup, or a machine's name for its newest; every one when left out
        backup: Option<String>,
        #[command(flatten)]
        at: At,
    },
    /// Make a whole server, or one machine, run again in the cluster vx speaks to. Run it on the server they are to run on
    Restore {
        /// The backup, or a machine's name for its newest; the newest of the whole server when left out
        backup: Option<String>,
        /// What to call the machine, if it is one; what it was called when left out
        #[arg(long)]
        name: Option<String>,
        /// Where a machine's memory cannot go on, as on a processor of another make, start it from its disks, as after a
        /// power cut. Without this it is not restored
        #[arg(long)]
        or_fresh: bool,
        #[command(flatten)]
        by: By,
        #[command(flatten)]
        at: At,
    },
    /// Let an AI agent list, back up, prove and verify, over the Model Context Protocol on standard input and output
    Mcp {
        /// Let the agent restore as well
        #[arg(long)]
        allow_restore: bool,
    },
    /// Listens at a socket for one of virtax's monitors while a restore stands there
    #[command(hide = true)]
    Listen { monitor: i32, worker: String },
    /// Write a backup's memory, disks and state out as files
    Extract {
        /// The backup, or a machine's name for its newest
        backup: String,
        /// A folder that is not there yet
        #[arg(long)]
        to: PathBuf,
        #[command(flatten)]
        at: At,
    },
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

/// Where this server remembers the newest backup it made, so that it is missed when it is gone.
fn remembered(key: &Path) -> PathBuf {
    let mut name = key.as_os_str().to_owned();
    name.push(".last");
    name.into()
}

/// The names of the backups in the store, of single machines and of the whole server. The ones this server made last must
/// be among them.
fn stored(store: &Store, key: &Path) -> Result<(Vec<String>, Vec<String>)> {
    let (backups, servers) = (store.backups()?, store.servers()?);
    let (backup, server) = last(store, key);
    for (last, all) in [(backup, &backups), (server, &servers)] {
        if let Some(name) = last {
            ensure!(all.contains(&name), "the newest backup made here, {name}, is missing from the store");
        }
    }
    Ok((backups, servers))
}

/// The newest backup of a machine, and of the whole server, that this server remembers.
fn last(store: &Store, key: &Path) -> (Option<String>, Option<String>) {
    let said = std::fs::read_to_string(remembered(key)).unwrap_or_default();
    let mut words = said.split_whitespace().map(str::to_owned);
    if words.next().as_deref() != Some(store.id()) {
        return (None, None);
    }
    (words.next(), words.next())
}

fn remember(store: &Store, key: &Path, backup: &str, server: Option<String>) -> Result<()> {
    write_whole(&remembered(key), format!("{} {backup} {}\n", store.id(), server.unwrap_or_default()).as_bytes())
}

/// The backup of this name, or the newest of the machine of this name.
fn named(store: &Store, key: &Path, asked: &str) -> Result<Backup> {
    for name in stored(store, key)?.0.into_iter().rev() {
        let one = Backup::open(store, &name)?;
        if name == asked || one.machine_name == asked {
            return Ok(one);
        }
    }
    anyhow::bail!("there is no backup {asked}")
}

/// Stores one captured machine, and answers the name of its backup.
fn put(store: &Store, pool: &Pool, wanted: lifeboat::backup::Wanted, taken: u64, key: &Path) -> Result<String> {
    let since = Instant::now();
    let (backup, sent) = take(store, pool, wanted, taken)?;
    remember(store, key, &backup.name, last(store, key).1)?;
    if let Some(why) = hindered(&backup) {
        eprintln!("warning: {} can be written out, and not be restored: {why}", backup.machine_name);
    }
    eprintln!(
        "{} is stored in {:.1} s: {} read, {} stored in {} new pieces; {} of {} layers were there already",
        backup.machine_name,
        since.elapsed().as_secs_f64(),
        megabytes(sent.read),
        megabytes(sent.stored),
        sent.pieces,
        sent.had,
        sent.layers,
    );
    Ok(backup.name)
}

/// So soon after a backup, the same machines have written little that is not stored yet.
const LATELY: Duration = Duration::from_secs(60);
/// It is said when no more backups than this fit.
const FEW: u64 = 500;

fn back_up_all(store: &Store, virtax: &Virtax, pool: &Path, keep: bool, key: &Path) -> Result<()> {
    let since = Instant::now();
    // Only saves time and room, so whatever cannot be read here is no trouble.
    let before = last(store, key).1.and_then(|name| Server::open(store, &name).ok());
    let lately = before.filter(|it| {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH + Duration::from_secs(it.taken))
            .is_ok_and(|ago| ago < LATELY)
    });
    let lately = lately.and_then(|it| it.backups(store).ok()).unwrap_or_default();
    let lately: Vec<_> = lately.into_iter().map(|it| it.machine).collect();
    let moment = virtax.capture_all(pool, &lately)?;
    let taken = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_secs();
    let (outside, others) = Outside::read()?;
    let (mut names, mut off) = (Vec::new(), 0);
    for (point, wanted) in moment.machines {
        server::sound(&wanted.machine_name)?;
        names.push(put(store, &moment.pool, wanted, taken, key)?);
        if keep {
            eprintln!("kept the point {}", point.keep());
        }
    }
    for (_copies, wanted) in moment.off {
        server::sound(&wanted.machine_name)?;
        names.push(put(store, &moment.pool, wanted, taken, key)?);
        off += 1;
    }
    let left_out = [moment.left_out, others].concat();
    let whole = Server::put(store, taken, &names, outside, left_out)?;
    remember(store, key, &names[names.len() - 1], Some(whole.name.clone()))?;
    println!("{}", whole.name);
    eprintln!(
        "the server is backed up in {:.1} s: {} machines, {} public ports, {} host names; the machines were paused for {:.2} s",
        since.elapsed().as_secs_f64(),
        whole.machines.len(),
        whole.outside.ports.len(),
        whole.outside.hosts.len(),
        moment.held_still.as_secs_f64(),
    );
    if off > 0 {
        eprintln!("{off} of the machines {} switched off, and will come back so", if off == 1 { "is" } else { "are" });
    }
    if moment.more < FEW {
        eprintln!("virtax's pool has room for about {} more such backups", moment.more);
    }
    for (what, why) in &whole.left_out {
        eprintln!("not in this backup: {what} ({why})");
    }
    Ok(())
}

/// Opens the store, and stores the whole server in it.
fn back_up_now(at: &At, from: &From, keep: bool) -> Result<()> {
    let store = Store::open_alone(&at.store, &at.key)?;
    stored(&store, &at.key)?;
    let virtax = Virtax { held: from.held.clone(), control: from.control.clone() };
    virtax.clear()?;
    back_up_all(&store, &virtax, &from.pool, keep, &at.key)
}

/// Starts a backup, or the newest of the whole server, and says what became of it. An error when it is not good.
fn prove_now(at: &At, by: &By, asked: Option<&str>) -> Result<()> {
    let store = Store::open(&at.store, &at.key)?;
    let (_, servers) = stored(&store, &at.key)?;
    let whole = match asked {
        None => Some(servers.last().context("there is no backup of the whole server; name a machine")?),
        Some(asked) => servers.iter().find(|name| *name == asked),
    };
    let (kind, name, backups) = match whole {
        Some(name) => (Kind::Server, name.clone(), Server::open(&store, name)?.backups(&store)?),
        None => {
            let one = named(&store, &at.key, asked.unwrap_or_default())?;
            (Kind::Backup, one.name.clone(), vec![one])
        }
    };
    let proof = prove(&store, kind, &name, &backups, &by.work, &by.helpers)
        .with_context(|| format!("{name} was not proved"))?;
    for one in &proof.machines {
        match &one.trouble {
            Some(why) => println!("NOT GOOD  {}: {why}", one.machine),
            None if one.off => println!("good  {}: it was switched off, and its disks came back whole", one.machine),
            None if one.checked => println!("good  {}: it went on, and its own check succeeded", one.machine),
            None => println!("good  {}: it went on", one.machine),
        }
    }
    ensure!(proof.good(), "{name} did not prove good: {}", proof.troubles());
    println!("{name} is proved: a copy of it ran, and is removed again, in {:.1} s", proof.seconds);
    Ok(())
}

/// When a backup was taken, and how long ago: all that happened since is not in it.
fn when(taken: u64) -> String {
    let stamp = lifeboat::bucket::stamp(taken);
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |now| now.as_secs());
    let ago = match now.saturating_sub(taken) {
        s @ 0..120 => format!("{s} s"),
        s @ 120..7200 => format!("{} min", s / 60),
        s @ 7200..172_800 => format!("{} h", s / 3600),
        s => format!("{} days", s / 86400),
    };
    let (day, time) = stamp.split_at(8);
    format!("{}-{}-{} {}:{}:{} UTC, {ago} ago", &day[..4], &day[4..6], &day[6..], &time[1..3], &time[3..5], &time[5..7])
}

/// What is known of a backup from its proof, for a list.
fn standing(store: &Store, kind: Kind, name: &str) -> String {
    match Proof::read(store, kind, name) {
        Ok(None) => "never started".to_owned(),
        Ok(Some(proof)) if proof.good() => "proved".to_owned(),
        Ok(Some(proof)) => format!("NOT GOOD: {}", proof.troubles()),
        Err(error) => format!("its proof cannot be believed: {error:#}"),
    }
}

/// Starts this program again, as the same process, with one variable set.
fn again(name: &str, value: impl AsRef<OsStr>) -> Result<()> {
    let itself = std::env::current_exe()?;
    let error = Command::new(itself).args(std::env::args_os().skip(1)).env(name, value).exec();
    Err(error).context("cannot start itself again")
}

/// Each round works in new threads, and the C library would keep freed memory for each: hundreds of megabytes after some
/// rounds. It only reads how many heaps it may have when a program starts.
fn few_heaps() -> Result<()> {
    const HEAPS: &str = "MALLOC_ARENA_MAX";
    if std::env::var_os(HEAPS).is_some() { Ok(()) } else { again(HEAPS, "2") }
}

/// Where else virtax's command may be: its installer puts it in the user's own folder, and neither a service nor a login that
/// only runs one command looks there. Only a program of root's, or of whoever runs this, is taken from such a place.
fn beside(path: &OsStr, others: &[PathBuf]) -> Result<Option<OsString>> {
    let there = |folder: &PathBuf| std::fs::metadata(folder.join("vx")).ok().filter(std::fs::Metadata::is_file);
    let folders: Vec<_> = std::env::split_paths(path).collect();
    if folders.iter().any(|folder| there(folder).is_some()) {
        return Ok(None);
    }
    let me = rustix::process::geteuid().as_raw();
    let found = others.iter().find(|folder| there(folder).is_some_and(|it| it.uid() == 0 || it.uid() == me));
    let found = found.context(
        "virtax's command, vx, is not on this server. This installs it: \
         curl -fsSL https://storage.googleapis.com/virtax-releases/install-vx.sh | sudo VIRTAX_INSTALL_DIR=/usr/local/bin sh",
    )?;
    Ok(Some(std::env::join_paths(folders.iter().chain([found]))?))
}

/// Sees to it that `vx` is found, by this and by all it starts.
fn find_vx() -> Result<()> {
    let own = std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/bin"));
    let others: Vec<_> = own.into_iter().chain(["/usr/local/bin".into(), "/root/.local/bin".into()]).collect();
    match beside(&std::env::var_os("PATH").unwrap_or_default(), &others)? {
        Some(path) => again("PATH", path),
        None => Ok(()),
    }
}

fn keep_going(every: Duration, on_trouble: Option<&str>, mut round: impl FnMut() -> Result<()>) {
    let mut next = Instant::now();
    while !lifeboat::stopped() {
        if let Err(error) = round() {
            if lifeboat::stopped() {
                break;
            }
            eprintln!("TROUBLE: {error:#}");
            if let Some(command) = on_trouble {
                let told =
                    Command::new("sh").args(["-c", command]).env("LIFEBOAT_TROUBLE", format!("{error:#}")).status();
                if !told.as_ref().is_ok_and(std::process::ExitStatus::success) {
                    eprintln!("the command for trouble did not succeed either: {told:?}");
                }
            }
        }
        // Rounds that would have begun while this one ran are passed over.
        while next <= Instant::now() {
            next += every;
        }
        while !lifeboat::stopped() && Instant::now() < next {
            std::thread::sleep(Duration::from_millis(200).min(next - Instant::now().min(next)));
        }
    }
}

fn say(restored: &Restored) {
    let addresses: String = restored.addresses.iter().map(|address| format!(", at {address}")).collect();
    let steps = restored.took.iter().map(|(what, took)| format!("{what} {:.1} s", took.as_secs_f64()));
    let fresh = match (restored.anew, restored.off) {
        (true, _) => "  STARTED FRESH from its disks, without its memory",
        (_, true) => "  switched off, as it was",
        _ => "",
    };
    println!("{}  {}{addresses}{fresh}", restored.id, restored.name);
    if let Some(because) = &restored.because {
        eprintln!("    it could not go on: {because}");
    }
    eprintln!("    {}", steps.collect::<Vec<_>>().join(", "));
}

fn restore_all(store: &Store, server: &Server, wanted: &Wanted) -> Result<()> {
    let since = Instant::now();
    let whole = server::restore(store, server, wanted)?;
    let (mut missing, mut fresh) = (0, 0);
    for (name, came) in &whole.machines {
        match came {
            Came::Back(restored) => {
                fresh += usize::from(restored.anew);
                say(restored);
            }
            Came::Here(id) => println!("{id}  {name}, was here already and is left alone"),
            Came::Not(why) => {
                missing += 1;
                println!("NOT RESTORED  {name}: {why:#}");
            }
        }
    }
    for (what, made) in &whole.outside {
        match made {
            Ok(how) => println!("{what}: {how}"),
            Err(why) => {
                missing += 1;
                println!("NOT RESTORED  {what}: {why:#}");
            }
        }
    }
    for (what, why) in &server.left_out {
        eprintln!("was not in the backup: {what} ({why})");
    }
    ensure!(
        missing == 0,
        "{missing} things did not come back; the rest runs. Run this again once the reasons are gone"
    );
    let took = since.elapsed().as_secs_f64();
    match fresh {
        0 => eprintln!("the whole server runs again after {took:.1} s, from the moment of {}", server.name),
        _ => eprintln!(
            "the whole server is back after {took:.1} s, with its disks as they were at the moment of {}; {fresh} of {} machines started fresh",
            server.name,
            whole.machines.len()
        ),
    }
    Ok(())
}

fn main() -> Result<()> {
    let since = Instant::now();
    let does = Lifeboat::parse().does;
    if let Does::Listen { monitor, worker } = does {
        return lifeboat::handover::listen_for(monitor, &worker);
    }
    if let Does::Mcp { allow_restore } = does {
        return lifeboat::mcp::serve(std::io::stdin().lock(), std::io::stdout().lock(), allow_restore);
    }
    if matches!(does, Does::Backup { .. } | Does::Run { .. } | Does::Prove { .. } | Does::Restore { .. }) {
        find_vx()?;
    }
    lifeboat::end_in_order()?;
    match does {
        Does::Listen { .. } | Does::Mcp { .. } => {}
        Does::Init(At { store, key }) => {
            if !key.exists() {
                make_key(&key)?;
                println!("made the key {}: keep a copy away from this server", key.display());
            }
            Store::make(&store, &key)?;
            println!("made the store {}", store.display());
        }
        Does::Backup { machine, at, from, keep_point } => {
            let Some(machine) = machine else { return back_up_now(&at, &from, keep_point) };
            let store = Store::open_alone(&at.store, &at.key)?;
            stored(&store, &at.key)?;
            let virtax = Virtax { held: from.held, control: from.control };
            virtax.clear()?;
            let taken = || Ok::<_, anyhow::Error>(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_secs());
            if let Some((_copies, wanted, pool)) = virtax.off(&machine, &from.pool)? {
                println!("{}", put(&store, &pool, wanted, taken()?, &at.key)?);
                eprintln!("{machine} is switched off, and will come back so");
                return Ok(());
            }
            let (point, wanted, pool) = virtax.capture(&machine, &from.pool)?;
            let taken = taken()?;
            println!("{}", put(&store, &pool, wanted, taken, &at.key)?);
            if keep_point {
                eprintln!("kept the point {}", point.keep());
            }
        }
        Does::Run { every, prove_every, no_proof, on_trouble, at, from, by } => {
            few_heaps()?;
            // What cannot work at all is said at once, and not every so often.
            stored(&Store::open(&at.store, &at.key)?, &at.key)?;
            let trouble = on_trouble.as_deref();
            let backed_up = AtomicBool::new(false);
            let backed_up = &backed_up;
            std::thread::scope(|scope| {
                if let Some(prove_every) = prove_every {
                    let (at, by) = (&at, &by);
                    scope.spawn(move || {
                        while !backed_up.load(Ordering::Relaxed) && !lifeboat::stopped() {
                            std::thread::sleep(Duration::from_millis(200));
                        }
                        keep_going(prove_every, trouble, || prove_now(at, by, None));
                    });
                }
                keep_going(every, trouble, || {
                    back_up_now(&at, &from, false)?;
                    backed_up.store(true, Ordering::Relaxed);
                    if no_proof || prove_every.is_some() { Ok(()) } else { prove_now(&at, &by, None) }
                });
            });
        }
        Does::Prove { backup, at, by } => prove_now(&at, &by, backup.as_deref())?,
        Does::List(at) => {
            let store = Store::open(&at.store, &at.key)?;
            let (backups, servers) = stored(&store, &at.key)?;
            for name in servers {
                let server = Server::open(&store, &name)?;
                let names: Vec<_> = server.backups(&store)?.into_iter().map(|it| it.machine_name).collect();
                println!(
                    "{name}  the whole server: {}  {}  taken {}",
                    names.join(", "),
                    standing(&store, Kind::Server, &name),
                    when(server.taken)
                );
            }
            for name in backups {
                let backup = Backup::open(&store, &name)?;
                let disks: u64 = backup.disks.iter().map(|disk| disk.size).sum();
                let proved = match Proof::read(&store, Kind::Backup, &name) {
                    Ok(None) => String::new(),
                    _ => format!("  {}", standing(&store, Kind::Backup, &name)),
                };
                println!(
                    "{name}  {}  {}  disks {}{proved}  taken {}",
                    backup.machine_name,
                    if backup.off() {
                        "switched off".to_owned()
                    } else {
                        format!("memory {}", megabytes(backup.memory.size))
                    },
                    megabytes(disks),
                    when(backup.taken)
                );
            }
        }
        Does::Verify { backup, at } => {
            let store = Store::open(&at.store, &at.key)?;
            let (backups, mut servers) = stored(&store, &at.key)?;
            // A whole server's name means all its machines.
            let whole = backup.as_ref().is_none_or(|one| servers.contains(one));
            servers.retain(|one| whole && backup.as_ref().is_none_or(|asked| asked == one));
            let mut names = Vec::new();
            for server in &servers {
                names.extend(Server::open(&store, server)?.backups(&store)?.into_iter().map(|it| it.name));
            }
            match backup {
                None => names = backups,
                Some(one) if !whole => names = vec![named(&store, &at.key, &one)?.name],
                Some(_) => {}
            }
            let checked = check(&store, &names)?;
            println!(
                "sound: {} backups, {} parts, {} pieces, {} in {:.1} s",
                checked.backups,
                checked.parts,
                checked.pieces,
                megabytes(checked.bytes),
                since.elapsed().as_secs_f64()
            );
        }
        Does::Restore { backup, name, or_fresh, by: By { work, helpers }, at } => {
            let store = Store::open(&at.store, &at.key)?;
            let (_, servers) = stored(&store, &at.key)?;
            let whole = match &backup {
                None => Some(servers.last().context("there is no backup of the whole server; name a machine")?),
                Some(asked) => servers.iter().find(|name| *name == asked),
            };
            let wanted = Wanted { name, work, helpers, or_fresh };
            if let Some(whole) = whole {
                let good = |name: &&String| {
                    Proof::read(&store, Kind::Server, name).is_ok_and(|it| it.is_some_and(|it| it.good()))
                };
                let proof = Proof::read(&store, Kind::Server, whole).ok().flatten();
                if let Some(proof) = proof.filter(|proof| !proof.good()) {
                    eprintln!("warning: this backup did not prove good: {}", proof.troubles());
                    if let Some(better) = servers.iter().rev().find(good) {
                        eprintln!("the newest one that did is {better}; to take it instead: lifeboat restore {better}");
                    }
                }
                return restore_all(&store, &Server::open(&store, whole)?, &wanted);
            }
            let found = named(&store, &at.key, &backup.unwrap_or_default())?;
            let restored = restore(&store, &found, &wanted).with_context(|| {
                format!("{} was not restored (it ran {})", found.machine_name, found.described.ran_on)
            })?;
            say(&restored);
            eprintln!(
                "{} {} after {:.1} s, from the moment of {}",
                restored.name,
                match (restored.anew, restored.off) {
                    (true, _) => "started fresh from its disks",
                    (_, true) => "is back, and switched off as it was",
                    _ => "runs again",
                },
                since.elapsed().as_secs_f64(),
                found.name
            );
        }
        Does::Extract { backup, to, at } => {
            let store = Store::open(&at.store, &at.key)?;
            let found = named(&store, &at.key, &backup)?;
            let bytes = found.lay_out(&store, &to)?;
            println!("{} written to {} in {:.1} s", megabytes(bytes), to.display(), since.elapsed().as_secs_f64());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_said_when_a_backup_was_taken() {
        assert!(when(1_798_497_430).starts_with("2026-12-28 22:37:10 UTC, "));
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
        assert!(when(now - 600).ends_with(" UTC, 10 min ago"));
    }

    #[test]
    fn virtax_s_command_is_found_where_its_installer_puts_it() {
        let dir = tempfile::tempdir().unwrap();
        let (own, other) = (dir.path().join("own"), dir.path().join("other"));
        for folder in [&own, &other] {
            std::fs::create_dir(folder).unwrap();
        }
        let path = std::env::join_paths([&other]).unwrap();
        let error = beside(&path, std::slice::from_ref(&own)).unwrap_err();
        assert!(error.to_string().contains("is not on this server"), "{error}");
        std::fs::write(own.join("vx"), "").unwrap();
        let both = std::env::join_paths([&other, &own]).unwrap();
        assert_eq!(beside(&path, std::slice::from_ref(&own)).unwrap(), Some(both.clone()), "it is added at the end");
        assert_eq!(beside(&both, &[]).unwrap(), None, "and not a second time");
    }

    #[test]
    fn a_length_of_time_is_read_as_people_write_it() {
        assert_eq!(length("90s").unwrap().as_secs(), 90);
        assert_eq!(length("15m").unwrap().as_secs(), 900);
        assert_eq!(length("6h").unwrap().as_secs(), 21600);
        assert_eq!(length("1d").unwrap().as_secs(), 86400);
        for wrong in ["", "5", "m", "0m", "-5m", "1.5h", "5 m", "5é", "99999999999999999999d", "999999999999999999d"] {
            assert!(length(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_round_that_fails_is_told_and_does_not_end_the_schedule() {
        let dir = tempfile::tempdir().unwrap();
        let said = dir.path().join("said");
        let command = format!("echo \"$LIFEBOAT_TROUBLE\" >> {}", said.display());
        let mut rounds = 0;
        lifeboat::end_in_order().unwrap();
        keep_going(Duration::from_millis(20), Some(&command), || {
            rounds += 1;
            if rounds == 5 {
                signal_hook::low_level::raise(signal_hook::consts::SIGTERM)?;
            }
            ensure!(rounds % 2 == 0, "round {rounds}");
            Ok(())
        });
        assert_eq!(rounds, 5, "it goes on after trouble, and ends when it is asked to");
        // The last one was being ended, which is no trouble.
        assert_eq!(std::fs::read_to_string(said).unwrap(), "round 1\nround 3\n");
    }
}
