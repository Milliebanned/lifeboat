//! Encrypted objects in a folder, or in a bucket.
//!
//! Whoever holds the store and not the key can read nothing and change nothing unnoticed. Each object is sealed with
//! XChaCha20-Poly1305 under a fresh random nonce, bound to this store, its kind and its own name, so an object moved to
//! another's place does not open. Pieces, parts and backups that name each other do so by a keyed hash of their contents.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Write as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use anyhow::{Context as _, Result, bail, ensure};
use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::bucket::{Bucket, address};

const MAGIC: &[u8; 4] = b"LBO1";
const NONCE: usize = 24;
/// What sealing adds to compressed contents.
const AROUND: usize = MAGIC.len() + NONCE + 16;

/// How many objects travel to or from a bucket at once.
const AT_ONCE: usize = 32;
/// Where the small objects that a backup looks up are kept as well when the store is in a bucket.
const NEAR: &str = "/var/cache/lifeboat";
const LABEL: &str = "lifeboat.json";

/// What an object is. It is part of what the seal covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A stretch of memory or disk.
    Piece,
    /// The list of the pieces of one layer.
    Part,
    /// Which part a layer of virtax's was stored as.
    Known,
    /// One machine at one moment.
    Backup,
    /// A whole server at one moment: which backups belong together, and what leads to them from outside.
    Server,
    /// What was seen when a backup was started to try it.
    Proof,
}

impl Kind {
    pub const ALL: [Self; 6] = [Self::Piece, Self::Part, Self::Known, Self::Backup, Self::Server, Self::Proof];

    #[must_use]
    pub fn folder(self) -> &'static str {
        match self {
            Self::Piece => "pieces",
            Self::Part => "parts",
            Self::Known => "known",
            Self::Backup => "backups",
            Self::Server => "servers",
            Self::Proof => "proofs",
        }
    }

    /// The most an object of this kind may hold.
    fn most(self) -> usize {
        match self {
            Self::Piece => 1 << 20,
            _ => 1 << 30,
        }
    }
}

/// The name of an object that is named by its contents.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Id(String);

impl Id {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a store says of itself, readable without the key.
#[derive(Serialize, Deserialize)]
struct Label {
    lifeboat: u32,
    store: String,
    /// Says whether a key is this store's.
    check: String,
}

enum Place {
    Folder(PathBuf),
    Bucket(Remote),
}

pub struct Store {
    place: Place,
    id: String,
    seals: XChaCha20Poly1305,
    names: Zeroizing<[u8; 32]>,
    _alone: Option<File>,
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("the system gives no random numbers: {error}"))?;
    Ok(bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A short random word for names that must not repeat.
///
/// # Errors
///
/// When the system gives no random numbers.
pub fn word() -> Result<String> {
    Ok(hex(&random::<4>()?))
}

/// Makes a new key in a file only its owner can read. An existing file is never written over.
///
/// # Errors
///
/// When the file exists or cannot be written.
pub fn make_key(path: &Path) -> Result<()> {
    let key = Zeroizing::new(random::<32>()?);
    let text = Zeroizing::new(format!("lifeboat-key-1 {}\n", hex(&*key)));
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("cannot make the key file {}", path.display()))?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

fn key_in(path: &Path) -> Result<Zeroizing<[u8; 32]>> {
    let text = Zeroizing::new(
        fs::read_to_string(path).with_context(|| format!("cannot read the key file {}", path.display()))?,
    );
    if fs::metadata(path).is_ok_and(|it| it.permissions().mode() & 0o077 != 0) {
        eprintln!("warning: others on this server can read the key. Mend it with: chmod 600 {}", path.display());
    }
    let digits = text.trim().strip_prefix("lifeboat-key-1 ").context("this is no lifeboat key file")?;
    ensure!(digits.len() == 64 && digits.is_ascii(), "the key file is damaged");
    let mut key = Zeroizing::new([0; 32]);
    for (index, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&digits[index * 2..index * 2 + 2], 16).context("the key file is damaged")?;
    }
    Ok(key)
}

/// A name that is safe as a file's.
fn plain(name: &str) -> Result<()> {
    let sound = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    ensure!(!name.is_empty() && name.len() <= 128 && name.bytes().all(sound), "{name:?} is no name of an object");
    Ok(())
}

/// A store in a bucket. What is written goes on its way at once, and is only waited for before a backup is said to be there.
struct Remote {
    bucket: Arc<Bucket>,
    /// The sizes of the objects of a kind, once they were asked for.
    sizes: Mutex<HashMap<&'static str, HashMap<String, u64>>>,
    sending: Option<Sending>,
    /// Copies of parts, sealed as they are, so that a backup need not fetch what it wrote before.
    near: Option<PathBuf>,
}

struct Sending {
    queue: Option<SyncSender<(String, Vec<u8>)>>,
    way: Arc<Way>,
    senders: Vec<JoinHandle<()>>,
}

#[derive(Default)]
struct Way {
    state: Mutex<OnTheWay>,
    changed: Condvar,
}

#[derive(Default)]
struct OnTheWay {
    names: HashSet<String>,
    failed: Option<String>,
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Sending {
    fn new(bucket: &Arc<Bucket>) -> Self {
        let (queue, waiting) = sync_channel(AT_ONCE);
        let (way, waiting) = (Arc::<Way>::default(), Arc::new(Mutex::new(waiting)));
        let sender = |_| {
            let (bucket, way, waiting) = (bucket.clone(), way.clone(), waiting.clone());
            std::thread::spawn(move || send(&bucket, &way, &waiting))
        };
        let senders = (0..AT_ONCE).map(sender).collect();
        Self { queue: Some(queue), way, senders }
    }

    fn send(&self, name: String, bytes: Vec<u8>) -> Result<()> {
        {
            let mut state = held(&self.way.state);
            if let Some(why) = &state.failed {
                bail!("the store cannot be written: {why}");
            }
            // The same is on its way already.
            if !state.names.insert(name.clone()) {
                return Ok(());
            }
        }
        self.queue.as_ref().context("the store is closed")?.send((name, bytes)).ok().context("the store is closed")
    }

    /// Waits until all that was sent has arrived.
    fn arrived(&self) -> Result<()> {
        let mut state = held(&self.way.state);
        while !state.names.is_empty() {
            state = self.way.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        match &state.failed {
            Some(why) => bail!("the store cannot be written: {why}"),
            None => Ok(()),
        }
    }
}

fn send(bucket: &Bucket, way: &Way, waiting: &Mutex<Receiver<(String, Vec<u8>)>>) {
    loop {
        let next = held(waiting).recv();
        let Ok((name, bytes)) = next else { return };
        // After one failure the backup cannot become whole any more.
        let lost = held(&way.state).failed.is_some();
        let sent = if lost { Ok(()) } else { bucket.put(&name, &bytes) };
        let mut state = held(&way.state);
        if let Err(error) = sent {
            state.failed.get_or_insert(format!("{name}: {error:#}"));
        }
        state.names.remove(&name);
        way.changed.notify_all();
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        self.queue = None;
        for sender in self.senders.drain(..) {
            let _ = sender.join();
        }
    }
}

impl Remote {
    fn open(bucket: Bucket) -> Self {
        Self { bucket: Arc::new(bucket), sizes: Mutex::default(), sending: None, near: None }
    }

    fn sizes<T>(&self, kind: Kind, look: impl FnOnce(&mut HashMap<String, u64>) -> T) -> Result<T> {
        let mut sizes = held(&self.sizes);
        if !sizes.contains_key(kind.folder()) {
            let all = self.bucket.list(&format!("{}/", kind.folder()))?;
            sizes.insert(kind.folder(), all.into_iter().collect());
        }
        Ok(look(sizes.get_mut(kind.folder()).context("no list")?))
    }

    fn near(&self, kind: Kind, path: &str) -> Option<PathBuf> {
        matches!(kind, Kind::Part | Kind::Known).then(|| Some(self.near.as_ref()?.join(path)))?
    }

    fn put(&self, kind: Kind, path: String, bytes: Vec<u8>) -> Result<()> {
        let size = bytes.len() as u64;
        match &self.sending {
            Some(sending) if matches!(kind, Kind::Piece | Kind::Part | Kind::Known) => {
                if let Some(near) = self.near(kind, &path) {
                    // It only saves time: without it the bucket is asked.
                    let _ = near.parent().map(fs::create_dir_all).and_then(|_| fs::write(&near, &bytes).ok());
                }
                sending.send(path.clone(), bytes)?;
            }
            sending => {
                // What names other objects is written when they have arrived.
                sending.as_ref().map_or(Ok(()), Sending::arrived)?;
                self.bucket.put(&path, &bytes)?;
            }
        }
        if let Some(sizes) = held(&self.sizes).get_mut(kind.folder()) {
            sizes.insert(path, size);
        }
        Ok(())
    }

    fn get(&self, kind: Kind, path: &str) -> Result<Option<Vec<u8>>> {
        if let Some(near) = self.near(kind, path).and_then(|near| fs::read(near).ok()) {
            // Only if the bucket still has it.
            if self.sizes(kind, |sizes| sizes.get(path) == Some(&(near.len() as u64)))? {
                return Ok(Some(near));
            }
        }
        if let Some(sending) = self.sending.as_ref().filter(|sending| held(&sending.way.state).names.contains(path)) {
            sending.arrived()?;
        }
        self.bucket.get(path)
    }
}

impl Store {
    /// Makes an empty store in a folder or a bucket that has nothing there yet.
    ///
    /// # Errors
    ///
    /// When there is something, or it cannot be written.
    pub fn make(at: &Path, key: &Path) -> Result<()> {
        let id = hex(&random::<16>()?);
        let check = Self::check(&*key_in(key)?, &id);
        let label = serde_json::to_vec_pretty(&Label { lifeboat: 1, store: id, check })?;
        if let Some((bucket, prefix)) = address(&at.to_string_lossy())? {
            let bucket = Bucket::open(&bucket, prefix)?;
            ensure!(bucket.list("")?.is_empty(), "{} is not empty", at.display());
            return bucket.put(LABEL, &label);
        }
        fs::create_dir_all(at)?;
        ensure!(fs::read_dir(at)?.next().is_none(), "{} is not empty", at.display());
        for kind in Kind::ALL {
            fs::create_dir(at.join(kind.folder()))?;
        }
        write_whole(&at.join(LABEL), &label)
    }

    fn check(key: &[u8; 32], id: &str) -> String {
        let key = Zeroizing::new(blake3::derive_key("lifeboat 2026-12 store check", key));
        blake3::keyed_hash(&key, id.as_bytes()).to_hex()[..32].to_owned()
    }

    /// Opens a store to read from it.
    ///
    /// # Errors
    ///
    /// When there is none, or the key is another store's.
    pub fn open(at: &Path, key: &Path) -> Result<Self> {
        let none = || format!("there is no lifeboat store at {}", at.display());
        let (place, label) = match address(&at.to_string_lossy())? {
            None => (Place::Folder(at.to_owned()), fs::read(at.join(LABEL)).with_context(none)?),
            Some((bucket, prefix)) => {
                let bucket = Bucket::open(&bucket, prefix)?;
                let label = bucket.get(LABEL)?.with_context(none)?;
                (Place::Bucket(Remote::open(bucket)), label)
            }
        };
        let label: Label = serde_json::from_slice(&label).context("the store's label is damaged")?;
        ensure!(label.lifeboat == 1, "this store is of a later lifeboat");
        let key = key_in(key)?;
        ensure!(Self::check(&key, &label.store) == label.check, "this key does not open this store");
        let seals = Zeroizing::new(blake3::derive_key("lifeboat 2026-12 sealing", &*key));
        Ok(Self {
            place,
            seals: XChaCha20Poly1305::new((&*seals).into()),
            names: Zeroizing::new(blake3::derive_key("lifeboat 2026-12 naming", &*key)),
            id: label.store,
            _alone: None,
        })
    }

    /// Opens a store to write to it, alone.
    ///
    /// # Errors
    ///
    /// As [`Store::open`], and when another lifeboat writes to it.
    pub fn open_alone(at: &Path, key: &Path) -> Result<Self> {
        let mut store = Self::open(at, key)?;
        let lock = match &mut store.place {
            Place::Folder(folder) => folder.join("lock"),
            // A bucket has no locks: this keeps two on this server apart. Two servers need a folder each in the bucket.
            Place::Bucket(remote) => {
                let near = Path::new(NEAR).join(&store.id);
                fs::create_dir_all(&near).with_context(|| format!("cannot make {}", near.display()))?;
                remote.sending = Some(Sending::new(&remote.bucket));
                remote.near = Some(near.clone());
                near.join("lock")
            }
        };
        let lock = File::create(lock)?;
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive)
            .context("another lifeboat is writing to this store")?;
        store._alone = Some(lock);
        Ok(store)
    }

    /// Which store this is.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The name `contents` have as an object of `kind`. Without the key it says nothing of them.
    #[must_use]
    pub fn name(&self, kind: Kind, contents: &[u8]) -> Id {
        let mut hash = blake3::Hasher::new_keyed(&self.names);
        hash.update(kind.folder().as_bytes()).update(&[0]).update(contents);
        Id(hash.finalize().to_hex().to_string())
    }

    /// Where an object lies in the store.
    fn path(kind: Kind, name: &str) -> Result<String> {
        plain(name)?;
        Ok(match kind {
            Kind::Backup | Kind::Server | Kind::Proof => format!("{}/{name}", kind.folder()),
            _ => format!("{}/{}/{name}", kind.folder(), name.get(..2).context("too short a name")?),
        })
    }

    fn around(&self, kind: Kind, name: &str) -> Vec<u8> {
        format!("lifeboat 1\0{}\0{}\0{name}", self.id, kind.folder()).into_bytes()
    }

    /// Seals `contents` as the object `name`, and answers how many bytes that takes in the store.
    ///
    /// # Errors
    ///
    /// When it cannot be written.
    pub fn put(&self, kind: Kind, name: &str, contents: &[u8]) -> Result<u64> {
        ensure!(contents.len() <= kind.most(), "too large for one object");
        let (nonce, packed) = (random::<NONCE>()?, zstd::bulk::compress(contents, 3)?);
        let sealed = self
            .seals
            .encrypt(XNonce::from_slice(&nonce), Payload { msg: &packed, aad: &self.around(kind, name) })
            .map_err(|_| anyhow::anyhow!("sealing failed"))?;
        let (path, whole) = (Self::path(kind, name)?, [MAGIC.as_slice(), &nonce, &sealed].concat());
        let size = whole.len() as u64;
        let folder = match &self.place {
            Place::Folder(folder) => folder,
            Place::Bucket(remote) => return remote.put(kind, path, whole).map(|()| size),
        };
        let path = folder.join(path);
        if let Some(folder) = path.parent().filter(|folder| !folder.exists()) {
            fs::create_dir_all(folder)?;
            sync(folder.parent().context("no folder")?)?;
        }
        write_whole(&path, &whole)?;
        Ok(size)
    }

    /// The contents of the object `name`.
    ///
    /// # Errors
    ///
    /// When it is not there, or anything about it was changed.
    pub fn get(&self, kind: Kind, name: &str) -> Result<Vec<u8>> {
        let what = || format!("{}/{name}", kind.folder());
        let path = Self::path(kind, name)?;
        let read = match &self.place {
            Place::Bucket(remote) => remote.get(kind, &path),
            Place::Folder(folder) => match fs::read(folder.join(path)) {
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
                read => read.map(Some).map_err(Into::into),
            },
        };
        let sealed = read
            .with_context(|| format!("{} cannot be read", what()))?
            .with_context(|| format!("{} is missing", what()))?;
        ensure!(sealed.len() >= AROUND && sealed.starts_with(MAGIC), "{} is damaged", what());
        let (nonce, sealed) = sealed[MAGIC.len()..].split_at(NONCE);
        let packed = self
            .seals
            .decrypt(XNonce::from_slice(nonce), Payload { msg: sealed, aad: &self.around(kind, name) })
            .map_err(|_| anyhow::anyhow!("{} is damaged, or is not what belongs there", what()))?;
        let size = zstd::zstd_safe::get_frame_content_size(&packed).ok().flatten().context("no size is said")?;
        ensure!(size <= kind.most() as u64, "{} is too large", what());
        Ok(zstd::bulk::decompress(&packed, usize::try_from(size)?)?)
    }

    /// As [`Store::get`], for an object named by its contents.
    ///
    /// # Errors
    ///
    /// Also when the contents are not those the name was made from.
    pub fn get_named(&self, kind: Kind, id: &Id) -> Result<Vec<u8>> {
        let contents = self.get(kind, id.as_str())?;
        ensure!(self.name(kind, &contents) == *id, "{}/{} holds something else", kind.folder(), id.as_str());
        Ok(contents)
    }

    /// Gives the contents of many objects named by their contents to `take`, one after another in this order. From a bucket
    /// several come at once.
    ///
    /// # Errors
    ///
    /// At the first that is missing or is not as it was written, or that `take` does not take.
    pub fn each(&self, kind: Kind, ids: &[&Id], mut take: impl FnMut(usize, Vec<u8>) -> Result<()>) -> Result<()> {
        let at_once = if matches!(self.place, Place::Bucket(_)) { AT_ONCE } else { 1 };
        for (round, some) in ids.chunks(at_once).enumerate() {
            crate::go_on()?;
            let got: Vec<Result<Vec<u8>>> = match some {
                [one] => vec![self.get_named(kind, one)],
                _ => std::thread::scope(|scope| {
                    let all: Vec<_> = some.iter().map(|id| scope.spawn(|| self.get_named(kind, id))).collect();
                    let ended = |one: std::thread::ScopedJoinHandle<'_, _>| {
                        one.join().unwrap_or_else(|_| bail!("reading failed"))
                    };
                    all.into_iter().map(ended).collect()
                }),
            };
            for (index, contents) in got.into_iter().enumerate() {
                take(round * at_once + index, contents?)?;
            }
        }
        Ok(())
    }

    /// Whether an object of this size that is there already may be named again. In a folder it must also open: a damaged
    /// one is written anew. A bucket keeps checksums of its own, and reading it all back would take as long as sending it.
    pub(crate) fn sound(&self, kind: Kind, id: &Id) -> bool {
        matches!(self.place, Place::Bucket(_)) || self.get_named(kind, id).is_ok()
    }

    /// The size of an object as it lies in the store; none when it is not there.
    ///
    /// # Errors
    ///
    /// When `name` is no name.
    pub fn size(&self, kind: Kind, name: &str) -> Result<Option<u64>> {
        let path = Self::path(kind, name)?;
        match &self.place {
            Place::Folder(folder) => Ok(fs::metadata(folder.join(path)).ok().map(|found| found.len())),
            Place::Bucket(remote) => remote.sizes(kind, |sizes| sizes.get(&path).copied()),
        }
    }

    /// The names of all backups, oldest first.
    ///
    /// # Errors
    ///
    /// When the folder cannot be read.
    pub fn backups(&self) -> Result<Vec<String>> {
        self.all(Kind::Backup)
    }

    /// The names of the backups of the whole server, the oldest first.
    ///
    /// # Errors
    ///
    /// When the folder cannot be read.
    pub fn servers(&self) -> Result<Vec<String>> {
        self.all(Kind::Server)
    }

    /// The newest object of a kind, and the name its contents have.
    pub(crate) fn newest(&self, kind: Kind) -> Result<Option<(String, Id)>> {
        let Some(last) = self.all(kind)?.pop() else { return Ok(None) };
        let contents = self.get(kind, &last).context("the last backup in the store is not sound")?;
        let id = self.name(kind, &contents);
        Ok(Some((last, id)))
    }

    /// A name for an object made now that sorts behind all of its kind.
    pub(crate) fn next(&self, kind: Kind, taken: u64) -> Result<String> {
        let last = self.all(kind)?.pop();
        // Several machines are backed up within one second.
        let count = match last.as_deref().and_then(|last| last.strip_prefix(&format!("{taken:012}-"))) {
            None => 0,
            Some(rest) => rest.get(..3).context("a strange name among backups")?.parse::<u16>()? + 1,
        };
        ensure!(count < 1000, "a thousand backups in one second");
        let name = format!("{taken:012}-{count:03}-{}", word()?);
        ensure!(last.is_none_or(|last| last < name), "the clock stands before the last backup's time");
        Ok(name)
    }

    fn all(&self, kind: Kind) -> Result<Vec<String>> {
        let mut names = Vec::new();
        let folder = match &self.place {
            Place::Folder(folder) => folder,
            Place::Bucket(remote) => {
                let begins = format!("{}/", kind.folder());
                let all = remote.bucket.list(&begins)?.into_iter();
                return all
                    .map(|(name, _)| Ok(name.strip_prefix(&begins).context("a strange name in the bucket")?.to_owned()))
                    .collect();
            }
        };
        for entry in fs::read_dir(folder.join(kind.folder()))? {
            let name = entry?.file_name().into_string().map_err(|_| anyhow::anyhow!("a strange file among backups"))?;
            // What a write that was cut short leaves is no backup.
            if !name.starts_with('.') {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }
}

fn sync(folder: &Path) -> Result<()> {
    Ok(File::open(folder)?.sync_all()?)
}

/// Writes a file so that it is there whole or not at all, also after a power cut.
///
/// # Errors
///
/// When it cannot be written.
pub fn write_whole(path: &Path, bytes: &[u8]) -> Result<()> {
    let folder = path.parent().context("no folder")?;
    let making = folder.join(format!(".{}", word()?));
    let written = (|| -> Result<()> {
        let mut file = File::create_new(&making)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&making, path)?;
        sync(folder)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&making);
    }
    written.with_context(|| format!("cannot write {}", path.display()))
}
