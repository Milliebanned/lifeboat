//! Gives a machine that virtax is about to start the memory and state it had.
//!
//! virtax's worker keeps spare monitors ready, each behind a socket, and hands a new machine to one of them with a `Take`
//! request. For the seconds a restore takes, this stands at those sockets and passes everything on untouched, except for
//! the one machine it waits for: before its `Take` goes on, the saved memory is laid into the memory virtax made for it,
//! and the saved state is added to the request. If that fails, the request does not go on at all: the machine must never
//! start anew from a restored disk and look as if it had come back.
//!
//! When virtax wants a monitor to end, it looks who listens at its socket and ends that process. So that this is not ended
//! in the monitor's place, a small process of its own listens for each stand, and ends the monitor when it is told to.
//!
//! It never stands at the socket of a monitor that runs a machine already: whatever becomes of this process, virtax
//! reaches the machines that were there before.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write as _};
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileTypeExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use rustix::process::{Pid, Signal, kill_process, test_kill_process};
use signal_hook::iterator::SignalsInfo;
use signal_hook::iterator::exfiltrator::origin::{Origin, WithOrigin};

/// Where virtax's monitors have their sockets.
pub const MONITORS: &str = "/run/virtax/vmm";
/// What a monitor's own socket is called while this stands in its place.
const ASIDE: &str = "lifeboat";
/// What the process is called that ends monitors.
const WORKER: &str = "virtax-worker";
/// More than this does not fit into one request.
const MOST_STATE: usize = 900 << 10;
const FRAME: usize = 16384;
/// virtax gives a monitor 10 s to end by itself.
const ENDS_WITHIN: Duration = Duration::from_secs(8);

/// What the machine is given.
pub struct Saved {
    pub state: Vec<u8>,
    /// The name of the assets it saw, and the file they are in.
    pub assets: Option<(String, PathBuf)>,
    /// Whether it may be started anew from its disks when it cannot go on.
    pub or_fresh: bool,
    /// Lays its memory into the region of this name.
    pub lay: Box<dyn Fn(&str) -> Result<()> + Send + Sync>,
}

struct Shared {
    /// The id of the machine's boot disk: what its request is known by.
    disk: String,
    saved: Saved,
    done: Mutex<Option<Result<(), String>>>,
    /// The monitor that was given the machine.
    given_to: Mutex<Option<PathBuf>>,
    told: Condvar,
    /// One request at a time is changed.
    changing: Mutex<()>,
    /// The monitors' own sockets are back, and nobody comes here any more.
    over: AtomicBool,
}

impl Shared {
    fn done(&self) -> std::sync::MutexGuard<'_, Option<Result<(), String>>> {
        self.done.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Handover {
    shared: Arc<Shared>,
    folder: PathBuf,
    ended: Arc<AtomicBool>,
    watcher: Option<thread::JoinHandle<()>>,
}

/// Puts back what a restore that was killed left standing aside.
///
/// # Errors
///
/// When the folder cannot be read or changed.
pub fn put_back(folder: &Path) -> Result<usize> {
    let mut count = 0;
    for entry in fs::read_dir(folder).with_context(|| format!("cannot read {}", folder.display()))? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == ASIDE) {
            // Where nobody listens, virtax has ended that monitor meanwhile. Where somebody does, this may be the last
            // name its socket has: virtax removes a socket at which nobody answered, as after this was killed.
            if UnixStream::connect(&path).is_ok() {
                fs::rename(&path, path.with_extension("sock"))?;
                count += 1;
            }
            // Two names of one socket are both still there after that.
            match fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
                _ => {}
            }
        }
    }
    Ok(count)
}

impl Handover {
    /// Stands at every monitor's socket in `folder`, and at new ones, until this is dropped.
    ///
    /// # Errors
    ///
    /// When there is no monitor, or its socket cannot be moved.
    pub fn stand(folder: &Path, disk: &str, saved: Saved) -> Result<Self> {
        ensure!(saved.state.len() < MOST_STATE, "the machine's state is too large to hand over");
        put_back(folder)?;
        let shared = Arc::new(Shared {
            disk: disk.to_owned(),
            saved,
            done: Mutex::new(None),
            given_to: Mutex::new(None),
            told: Condvar::new(),
            changing: Mutex::new(()),
            over: AtomicBool::new(false),
        });
        let mut at = HashSet::new();
        // Whatever goes wrong from here on, dropping this puts the sockets back.
        let mut handover =
            Self { shared: shared.clone(), folder: folder.to_owned(), ended: Arc::default(), watcher: None };
        stand_at_all(folder, &mut at, &shared)?;
        ensure!(!at.is_empty(), "virtax has no monitor ready in {}", folder.display());
        let (ended, folder) = (handover.ended.clone(), folder.to_owned());
        handover.watcher = Some(thread::spawn(move || {
            while !ended.load(Ordering::Relaxed) {
                let _ = stand_at_all(&folder, &mut at, &shared);
                thread::sleep(Duration::from_millis(20));
            }
        }));
        Ok(handover)
    }

    /// Waits until the machine was handed over.
    ///
    /// # Errors
    ///
    /// When that failed, or did not happen in time.
    pub fn wait(&self, most: Duration) -> Result<()> {
        let until = Instant::now() + most;
        let mut done = self.shared.done();
        loop {
            match &*done {
                Some(Ok(())) => return Ok(()),
                Some(Err(why)) => bail!("the machine could not be handed over: {why}"),
                None => {}
            }
            let left = until.saturating_duration_since(Instant::now());
            crate::go_on()?;
            ensure!(!left.is_zero(), "virtax did not start the machine in {} s", most.as_secs());
            done = self
                .shared
                .told
                .wait_timeout(done, left.min(Duration::from_millis(200)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

impl Drop for Handover {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Relaxed);
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
        if let Err(error) = put_back(&self.folder) {
            // Then this goes on standing there for as long as it runs, and the next lifeboat puts them back.
            eprintln!("virtax's sockets could not all be put back: {error:#}");
            return;
        }
        self.shared.over.store(true, Ordering::Relaxed);
    }
}

fn stand_at_all(folder: &Path, at: &mut HashSet<PathBuf>, shared: &Arc<Shared>) -> Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        let is = entry.file_type()?.is_socket() && path.extension().is_some_and(|extension| extension == "sock");
        if is && !at.contains(&path) {
            if !runs_a_machine(&path) {
                stand_at(&path, shared)?;
            }
            at.insert(path);
        }
    }
    Ok(())
}

/// Whether the monitor with this socket has a machine: it then holds a virtual processor.
fn runs_a_machine(socket: &Path) -> bool {
    let Some(socket) = socket.to_str() else { return true };
    let monitor = |process: &Path| {
        fs::read(process.join("cmdline")).is_ok_and(|said| String::from_utf8_lossy(&said).contains(socket))
    };
    let holds = |process: &Path| {
        let mut open = fs::read_dir(process.join("fd")).into_iter().flatten().flatten();
        open.any(|one| fs::read_link(one.path()).is_ok_and(|to| to.to_string_lossy().contains("kvm-vcpu")))
    };
    let mut all = fs::read_dir("/proc").into_iter().flatten().flatten().map(|process| process.path());
    all.any(|process| monitor(&process) && holds(&process))
}

fn stand_at(path: &Path, shared: &Arc<Shared>) -> Result<()> {
    let (real, making) = (path.with_extension(ASIDE), path.with_extension("making"));
    fs::hard_link(path, &real)?;
    let _ = fs::remove_file(&making);
    let listener = UnixListener::bind(&making)?;
    listener.set_nonblocking(true)?;
    // The tests of this file have no program that could listen for them; tests/listener.rs tries it.
    let mut listens = if cfg!(test) {
        None
    } else {
        Some(listen_apart(Path::new("/proc/self/exe"), &listener, who_listens(&real)?, WORKER)?)
    };
    // In one step: whoever connects finds the monitor or this, and never nothing.
    fs::rename(&making, path)?;
    let shared = shared.clone();
    thread::spawn(move || {
        // It ends with the hand-over: a schedule makes many of them in one process.
        while !shared.over.load(Ordering::Relaxed) {
            let Ok((worker, _)) = listener.accept() else {
                if listens.as_mut().is_some_and(|it| !matches!(it.try_wait(), Ok(None))) {
                    // virtax had this monitor ended.
                    return;
                }
                thread::sleep(Duration::from_millis(5));
                continue;
            };
            let Ok(monitor) = UnixStream::connect(&real) else { continue };
            if worker.set_nonblocking(false).is_ok() {
                pass(worker, monitor, &real, &shared);
            }
        }
        if let Some(mut listens) = listens {
            let _ = (listens.kill(), listens.wait());
        }
    });
    Ok(())
}

/// The process that listens at a socket, as virtax looks for it.
#[cfg(target_os = "linux")]
fn who_listens(socket: &Path) -> Result<i32> {
    Ok(rustix::net::sockopt::socket_peercred(&UnixStream::connect(socket)?)?.pid.as_raw_nonzero().get())
}

#[cfg(not(target_os = "linux"))]
fn who_listens(_: &Path) -> Result<i32> {
    bail!("virtax only runs on Linux")
}

/// Has a process of its own be the one that listens at this socket, on behalf of a monitor. Whoever connects is still
/// answered here.
///
/// # Errors
///
/// When it cannot be started.
pub fn listen_apart(program: &Path, listener: &UnixListener, monitor: i32, worker: &str) -> Result<Child> {
    let mut child = Command::new(program)
        .args(["listen", &monitor.to_string(), worker])
        .stdin(OwnedFd::from(listener.try_clone()?))
        .stdout(Stdio::piped())
        .spawn()?;
    let mut ready = [0];
    let told = child.stdout.take().context("no way to hear it")?.read_exact(&mut ready);
    if told.is_err() {
        let _ = (child.kill(), child.wait());
        bail!("the process that listens for a monitor did not start");
    }
    Ok(child)
}

/// What that process does: it listens at the socket it was given as its input, until `worker` tells it to end. Then it ends
/// the monitor, and itself. Anybody else who tells it so, such as a system that ends a whole service, does not mean the
/// monitor, which may run a machine by now.
///
/// # Errors
///
/// When it cannot listen.
pub fn listen_for(monitor: i32, worker: &str) -> Result<()> {
    let monitor = Pid::from_raw(monitor).context("no such process")?;
    let whose = rustix::process::getppid();
    let mut told = SignalsInfo::<WithOrigin>::new([
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGHUP,
    ])?;
    // Linux keeps for each socket who called this last, and tells whoever connects.
    rustix::net::listen(std::io::stdin(), 128)?;
    std::io::stdout().write_all(b"!")?;
    std::io::stdout().flush()?;
    let from_worker = |origin: Origin| {
        let who = origin.process.map(|it| fs::read_to_string(format!("/proc/{}/comm", it.pid)).unwrap_or_default());
        origin.signal == signal_hook::consts::SIGTERM && who.is_some_and(|who| who.trim_end() == worker)
    };
    // When the restore is gone, nobody answers at this socket any more.
    while rustix::process::getppid() == whose {
        if told.pending().any(from_worker) {
            let _ = kill_process(monitor, Signal::TERM);
            let until = Instant::now() + ENDS_WITHIN;
            while test_kill_process(monitor).is_ok() && Instant::now() < until {
                thread::sleep(Duration::from_millis(10));
            }
            let _ = kill_process(monitor, Signal::KILL);
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn pass(worker: UnixStream, monitor: UnixStream, real: &Path, shared: &Arc<Shared>) {
    let (Ok(mut from), Ok(mut to)) = (monitor.try_clone(), worker.try_clone()) else { return };
    thread::spawn(move || {
        let _ = std::io::copy(&mut from, &mut to);
        let _ = (from.shutdown(Shutdown::Both), to.shutdown(Shutdown::Both));
    });
    let (shared, real) = (shared.clone(), real.to_owned());
    thread::spawn(move || {
        let _ = requests(&worker, &monitor, &real, &shared);
        let _ = (worker.shutdown(Shutdown::Both), monitor.shutdown(Shutdown::Both));
    });
}

struct Frame {
    kind: u8,
    flags: u8,
    stream: u32,
    payload: Vec<u8>,
}

const DATA: u8 = 0;
const END: u8 = 1;
const PADDED: u8 = 8;

impl Frame {
    fn read(from: &mut impl Read) -> Result<Self> {
        let mut head = [0; 9];
        from.read_exact(&mut head)?;
        let mut payload = vec![0; usize::from(head[0]) << 16 | usize::from(head[1]) << 8 | usize::from(head[2])];
        from.read_exact(&mut payload)?;
        let stream = u32::from_be_bytes([head[5] & 0x7f, head[6], head[7], head[8]]);
        Ok(Self { kind: head[3], flags: head[4], stream, payload })
    }

    fn bytes(&self) -> Vec<u8> {
        let size = (self.payload.len() as u32).to_be_bytes();
        let head = [&size[1..], &[self.kind, self.flags], &self.stream.to_be_bytes()].concat();
        [head.as_slice(), &self.payload].concat()
    }
}

/// Passes on what the worker asks a monitor, HTTP/2 frame by frame. The first message of each stream is looked at whole.
fn requests(mut worker: &UnixStream, mut monitor: &UnixStream, real: &Path, shared: &Shared) -> Result<()> {
    let mut greeting = [0; 24];
    worker.read_exact(&mut greeting)?;
    monitor.write_all(&greeting)?;
    let (mut looked, mut held) = (HashSet::new(), HashMap::<u32, Vec<u8>>::new());
    loop {
        let frame = Frame::read(&mut worker)?;
        if frame.kind != DATA || frame.flags & PADDED != 0 || looked.contains(&frame.stream) {
            monitor.write_all(&frame.bytes())?;
            continue;
        }
        let last = frame.flags & END != 0;
        let mut bytes = held.remove(&frame.stream).unwrap_or_default();
        bytes.extend(&frame.payload);
        let whole = message(&bytes).map(|end| bytes[5..end].to_vec());
        if whole.is_none() && !last {
            held.insert(frame.stream, bytes);
            continue;
        }
        looked.insert(frame.stream);
        if let Some(changed) = whole.map(|message| change(&message, real, shared)).transpose()?.flatten() {
            let rest = bytes.split_off(5 + changed.0);
            bytes.truncate(1);
            bytes.extend((changed.1.len() as u32).to_be_bytes());
            bytes.extend(changed.1);
            bytes.extend(rest);
        }
        let count = bytes.len().div_ceil(FRAME).max(1);
        for index in 0..count {
            let payload = bytes[index * FRAME..((index + 1) * FRAME).min(bytes.len())].to_vec();
            let flags = if last && index + 1 == count { END } else { 0 };
            monitor.write_all(&Frame { kind: DATA, flags, stream: frame.stream, payload }.bytes())?;
        }
    }
}

/// Where the first gRPC message in `bytes` ends, once all of it is there.
fn message(bytes: &[u8]) -> Option<usize> {
    let size: [u8; 4] = bytes.get(1..5)?.try_into().ok()?;
    let end = 5 + u32::from_be_bytes(size) as usize;
    (bytes.len() >= end).then_some(end)
}

/// The message with what was saved added, if it is the machine's `Take`; and how long it was.
fn change(message: &[u8], real: &Path, shared: &Shared) -> Result<Option<(usize, Vec<u8>)>> {
    let id = shared.disk.as_bytes();
    if !message.windows(id.len()).any(|part| part == id) {
        return Ok(None);
    }
    let _one = shared.changing.lock().unwrap_or_else(PoisonError::into_inner);
    let already = matches!(&*shared.done(), Some(Ok(())));
    let mut given_to = shared.given_to.lock().unwrap_or_else(PoisonError::into_inner);
    if already {
        // Another monitor hears of it: the first could not make it go on, and virtax would now start it anew.
        let anew = given_to.as_deref() != Some(real);
        ensure!(!anew || shared.saved.or_fresh, "the machine could not go on, and must not start anew");
        return Ok(None);
    }
    *given_to = Some(real.to_owned());
    let given = give(message, &shared.saved);
    *shared.done() = Some(given.as_ref().map(|_| ()).map_err(|error| format!("{error:#}")));
    shared.told.notify_all();
    // On an error the connection ends here, and the monitor never hears of the machine.
    given.map(|given| Some((message.len(), given)))
}

fn give(message: &[u8], saved: &Saved) -> Result<Vec<u8>> {
    let fittings = field(message, 2)?.context("virtax hands machines over in a way this lifeboat does not know")?;
    ensure!(field(fittings, 6)?.is_none(), "virtax gives the machine a state of its own");
    let memory = field(fittings, 4)?.context("virtax does not say which memory is the machine's")?;
    (saved.lay)(std::str::from_utf8(memory)?)?;
    let mut added = wrapped(6, &wrapped(1, &saved.state));
    if let Some((name, file)) = &saved.assets {
        let file = file.to_str().ok_or_else(|| anyhow!("a strange path"))?;
        added.extend(wrapped(8, &[wrapped(1, name.as_bytes()), wrapped(2, file.as_bytes())].concat()));
    }
    // A field that comes a second time is merged into the first: this only adds.
    Ok([message, &wrapped(2, &added)].concat())
}

fn number(mut value: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    while value > 127 {
        bytes.push(value as u8 | 128);
        value >>= 7;
    }
    bytes.push(value as u8);
    bytes
}

fn wrapped(field: u64, contents: &[u8]) -> Vec<u8> {
    [number(field << 3 | 2), number(contents.len() as u64), contents.to_vec()].concat()
}

/// The first field of this number that holds bytes in a protobuf message.
fn field(message: &[u8], wanted: u64) -> Result<Option<&[u8]>> {
    fn next(rest: &mut &[u8]) -> Result<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let (byte, after) = rest.split_first().context("a message is cut short")?;
            *rest = after;
            value |= u64::from(byte & 127) << shift;
            if byte & 128 == 0 {
                return Ok(value);
            }
        }
        bail!("a number is too long")
    }
    let mut rest = message;
    while !rest.is_empty() {
        let key = next(&mut rest)?;
        let size = match key & 7 {
            0 => {
                next(&mut rest)?;
                continue;
            }
            1 => 8,
            2 => next(&mut rest)?,
            5 => 4,
            other => bail!("a field of unknown kind {other}"),
        };
        let size = usize::try_from(size)?;
        ensure!(size <= rest.len(), "a message is cut short");
        let (contents, after) = rest.split_at(size);
        rest = after;
        if key >> 3 == wanted && key & 7 == 2 {
            return Ok(Some(contents));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREETING: &[u8; 24] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

    fn take(disk: &str) -> Vec<u8> {
        [wrapped(1, &wrapped(1, disk.as_bytes())), wrapped(2, &wrapped(4, b"virtax-mch_1"))].concat()
    }

    fn grpc(message: &[u8]) -> Vec<u8> {
        [&[0], (message.len() as u32).to_be_bytes().as_slice(), message].concat()
    }

    fn data(stream: u32, flags: u8, payload: &[u8]) -> Frame {
        Frame { kind: DATA, flags, stream, payload: payload.to_vec() }
    }

    struct Scene {
        dir: tempfile::TempDir,
        monitor: UnixListener,
        laid: Arc<Mutex<Vec<String>>>,
    }

    fn scene() -> Scene {
        // Short: the path of a socket may not be long.
        let dir = tempfile::Builder::new().prefix("lb").tempdir_in("/tmp").unwrap();
        let monitor = UnixListener::bind(dir.path().join("vmm.1.sock")).unwrap();
        Scene { dir, monitor, laid: Arc::default() }
    }

    fn saved(scene: &Scene, fails: bool) -> Saved {
        let laid = scene.laid.clone();
        Saved {
            state: vec![7; 40_000],
            or_fresh: false,
            assets: Some(("ab".into(), "/a/file".into())),
            lay: Box::new(move |name| {
                laid.lock().unwrap().push(name.to_owned());
                ensure!(!fails, "no memory");
                Ok(())
            }),
        }
    }

    /// All data of one stream that reaches the monitor, until its end.
    fn received(monitor: &mut UnixStream, stream: u32) -> Result<Vec<u8>> {
        let mut all = Vec::new();
        loop {
            let frame = Frame::read(monitor)?;
            assert!(frame.payload.len() <= FRAME);
            if frame.kind == DATA && frame.stream == stream {
                all.extend(frame.payload);
                if frame.flags & END != 0 {
                    return Ok(all);
                }
            }
        }
    }

    fn connected(scene: &Scene, frames: &[Frame]) -> (UnixStream, UnixStream) {
        let mut worker = UnixStream::connect(scene.dir.path().join("vmm.1.sock")).unwrap();
        worker.write_all(GREETING).unwrap();
        frames.iter().for_each(|frame| worker.write_all(&frame.bytes()).unwrap());
        let (mut monitor, _) = scene.monitor.accept().unwrap();
        let mut greeting = [0; 24];
        monitor.read_exact(&mut greeting).unwrap();
        assert_eq!(&greeting, GREETING);
        // macOS refuses this when the other side has closed already; reading then ends by itself.
        let _ = monitor.set_read_timeout(Some(Duration::from_secs(5)));
        (worker, monitor)
    }

    #[test]
    fn only_the_awaited_machine_is_given_the_state() {
        let scene = scene();
        let handover = Handover::stand(scene.dir.path(), "dsk_ours", saved(&scene, false)).unwrap();
        let (other, ours) = (grpc(&take("dsk_other")), grpc(&take("dsk_ours")));
        // Ours comes in two pieces, with a frame of another stream between them.
        let frames = [data(1, 0, &ours[..9]), data(3, END, &other), data(1, END, &ours[9..])];
        let (_worker, mut monitor) = connected(&scene, &frames);
        assert_eq!(received(&mut monitor, 3).unwrap(), other, "another machine's request goes on as it was");
        let got = received(&mut monitor, 1).unwrap();
        handover.wait(Duration::from_secs(5)).unwrap();
        assert_eq!(message(&got), Some(got.len()));
        let (first, added) = got[5..].split_at(ours.len() - 5);
        assert_eq!(first, &ours[5..]);
        let added = field(added, 2).unwrap().unwrap();
        assert_eq!(field(field(added, 6).unwrap().unwrap(), 1).unwrap().unwrap(), vec![7; 40_000]);
        assert_eq!(field(field(added, 8).unwrap().unwrap(), 2).unwrap().unwrap(), b"/a/file");
        assert_eq!(*scene.laid.lock().unwrap(), ["virtax-mch_1"]);
    }

    #[test]
    fn a_machine_whose_memory_was_not_laid_is_never_started() {
        let scene = scene();
        let handover = Handover::stand(scene.dir.path(), "dsk_ours", saved(&scene, true)).unwrap();
        let (_worker, mut monitor) = connected(&scene, &[data(1, END, &grpc(&take("dsk_ours")))]);
        assert!(received(&mut monitor, 1).is_err(), "the monitor hears nothing of it");
        let error = handover.wait(Duration::from_secs(5)).unwrap_err();
        assert!(error.to_string().contains("no memory"), "{error}");
        // The worker tries again, now with a monitor that came later.
        let later = UnixListener::bind(scene.dir.path().join("vmm.2.sock")).unwrap();
        while !scene.dir.path().join("vmm.2.lifeboat").exists() {
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(50));
        let again = Scene { dir: tempfile::tempdir_in("/tmp").unwrap(), monitor: later, laid: Arc::default() };
        let mut worker = UnixStream::connect(scene.dir.path().join("vmm.2.sock")).unwrap();
        worker.write_all(&[GREETING.as_slice(), &data(1, END, &grpc(&take("dsk_ours"))).bytes()].concat()).unwrap();
        let (mut monitor, _) = again.monitor.accept().unwrap();
        monitor.read_exact(&mut [0; 24]).unwrap();
        let _ = monitor.set_read_timeout(Some(Duration::from_secs(5)));
        assert!(received(&mut monitor, 1).is_err());
    }

    #[test]
    fn a_machine_that_could_not_go_on_starts_anew_only_when_that_was_asked_for() {
        for or_fresh in [false, true] {
            let scene = scene();
            let handover =
                Handover::stand(scene.dir.path(), "dsk_ours", Saved { or_fresh, ..saved(&scene, false) }).unwrap();
            let (_worker, mut monitor) = connected(&scene, &[data(1, END, &grpc(&take("dsk_ours")))]);
            assert!(received(&mut monitor, 1).unwrap().len() > 40_000);
            handover.wait(Duration::from_secs(5)).unwrap();
            // That monitor could not build it, so virtax asks the next one.
            let next = UnixListener::bind(scene.dir.path().join("vmm.2.sock")).unwrap();
            while !fs::symlink_metadata(scene.dir.path().join("vmm.2.lifeboat")).is_ok() {
                thread::sleep(Duration::from_millis(5));
            }
            thread::sleep(Duration::from_millis(50));
            let mut worker = UnixStream::connect(scene.dir.path().join("vmm.2.sock")).unwrap();
            worker.write_all(&[GREETING.as_slice(), &data(1, END, &grpc(&take("dsk_ours"))).bytes()].concat()).unwrap();
            let (mut monitor, _) = next.accept().unwrap();
            monitor.read_exact(&mut [0; 24]).unwrap();
            let _ = monitor.set_read_timeout(Some(Duration::from_secs(5)));
            let heard = received(&mut monitor, 1);
            assert_eq!(heard.is_ok(), or_fresh);
            assert!(
                heard.is_err() || heard.unwrap() == grpc(&take("dsk_ours")),
                "as virtax asked for it, with no old state"
            );
        }
    }

    #[test]
    fn the_sockets_are_put_back_even_after_a_kill() {
        let scene = scene();
        let at = scene.dir.path();
        drop(Handover::stand(at, "dsk_ours", saved(&scene, false)).unwrap());
        let direct = || {
            let mut worker = UnixStream::connect(at.join("vmm.1.sock")).unwrap();
            worker.write_all(b"hello").unwrap();
            // Before it, somebody only asked whether the monitor still listens.
            let mut said = String::new();
            while said.is_empty() {
                let mut one = [0; 5];
                let count = scene.monitor.accept().unwrap().0.read(&mut one).unwrap();
                said.push_str(std::str::from_utf8(&one[..count]).unwrap());
            }
            assert_eq!(said, "hello", "straight to the monitor");
            assert_eq!(fs::read_dir(at).unwrap().count(), 1);
        };
        direct();
        // Killed: nothing was put back, and nobody answers at the socket.
        std::mem::forget(Handover::stand(at, "dsk_ours", saved(&scene, false)).unwrap());
        thread::sleep(Duration::from_millis(50));
        assert_eq!(put_back(at).unwrap(), 1);
    }

    #[test]
    fn a_hand_over_leaves_no_thread_and_no_open_socket() {
        let scene = scene();
        let handover = Handover::stand(scene.dir.path(), "dsk_ours", saved(&scene, false)).unwrap();
        let (worker, monitor) = connected(&scene, &[]);
        let shared = Arc::downgrade(&handover.shared);
        drop(handover);
        drop((worker, monitor));
        let until = Instant::now() + Duration::from_secs(5);
        while shared.strong_count() > 0 {
            assert!(Instant::now() < until, "something of it goes on");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_living_monitor_keeps_its_socket_though_virtax_removed_the_one_in_its_place() {
        let scene = scene();
        let at = scene.dir.path();
        fs::rename(at.join("vmm.1.sock"), at.join("vmm.1.lifeboat")).unwrap();
        let dead = UnixListener::bind(at.join("vmm.2.lifeboat")).unwrap();
        drop(dead);
        assert_eq!(put_back(at).unwrap(), 1);
        assert!(UnixStream::connect(at.join("vmm.1.sock")).is_ok());
        assert_eq!(fs::read_dir(at).unwrap().count(), 1, "nothing else is left");
        // Both names there, of one socket.
        fs::hard_link(at.join("vmm.1.sock"), at.join("vmm.1.lifeboat")).unwrap();
        put_back(at).unwrap();
        assert!(UnixStream::connect(at.join("vmm.1.sock")).is_ok() && !at.join("vmm.1.lifeboat").exists());
    }

    #[test]
    fn a_folder_without_monitors_is_an_error() {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let scene = scene();
        assert!(Handover::stand(dir.path(), "d", saved(&scene, false)).is_err());
    }
}
