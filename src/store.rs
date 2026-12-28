//! Encrypted objects in a folder.
//!
//! Whoever holds the folder and not the key can read nothing and change nothing unnoticed. Each object is sealed with
//! XChaCha20-Poly1305 under a fresh random nonce, bound to this store, its kind and its own name, so an object moved to
//! another's place does not open. Pieces, parts and backups that name each other do so by a keyed hash of their contents.

use std::fs::{self, File};
use std::io::{ErrorKind, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail, ensure};
use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

const MAGIC: &[u8; 4] = b"LBO1";
const NONCE: usize = 24;
/// What sealing adds to compressed contents.
const AROUND: usize = MAGIC.len() + NONCE + 16;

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

pub struct Store {
    folder: PathBuf,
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

impl Store {
    /// Makes an empty store in a folder that is empty or not there yet.
    ///
    /// # Errors
    ///
    /// When there is something in the folder, or it cannot be written.
    pub fn make(folder: &Path, key: &Path) -> Result<()> {
        fs::create_dir_all(folder)?;
        ensure!(fs::read_dir(folder)?.next().is_none(), "{} is not empty", folder.display());
        let id = hex(&random::<16>()?);
        for kind in Kind::ALL {
            fs::create_dir(folder.join(kind.folder()))?;
        }
        let check = Self::check(&*key_in(key)?, &id);
        let label = serde_json::to_vec_pretty(&Label { lifeboat: 1, store: id, check })?;
        write_whole(&folder.join("lifeboat.json"), &label)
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
    pub fn open(folder: &Path, key: &Path) -> Result<Self> {
        let label = fs::read(folder.join("lifeboat.json"))
            .with_context(|| format!("there is no lifeboat store at {}", folder.display()))?;
        let label: Label = serde_json::from_slice(&label).context("the store's label is damaged")?;
        ensure!(label.lifeboat == 1, "this store is of a later lifeboat");
        let key = key_in(key)?;
        ensure!(Self::check(&key, &label.store) == label.check, "this key does not open this store");
        let seals = Zeroizing::new(blake3::derive_key("lifeboat 2026-12 sealing", &*key));
        Ok(Self {
            folder: folder.to_owned(),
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
    pub fn open_alone(folder: &Path, key: &Path) -> Result<Self> {
        let mut store = Self::open(folder, key)?;
        let lock = File::create(folder.join("lock"))?;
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

    fn path(&self, kind: Kind, name: &str) -> Result<PathBuf> {
        plain(name)?;
        let folder = self.folder.join(kind.folder());
        Ok(match kind {
            Kind::Backup | Kind::Server | Kind::Proof => folder.join(name),
            _ => folder.join(name.get(..2).context("too short a name")?).join(name),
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
        let path = self.path(kind, name)?;
        if let Some(folder) = path.parent().filter(|folder| !folder.exists()) {
            fs::create_dir_all(folder)?;
            sync(folder.parent().context("no folder")?)?;
        }
        write_whole(&path, &[MAGIC.as_slice(), &nonce, &sealed].concat())?;
        Ok((AROUND + packed.len()) as u64)
    }

    /// The contents of the object `name`.
    ///
    /// # Errors
    ///
    /// When it is not there, or anything about it was changed.
    pub fn get(&self, kind: Kind, name: &str) -> Result<Vec<u8>> {
        let what = || format!("{}/{name}", kind.folder());
        let sealed = match fs::read(self.path(kind, name)?) {
            Err(error) if error.kind() == ErrorKind::NotFound => bail!("{} is missing", what()),
            read => read.with_context(|| format!("{} cannot be read", what()))?,
        };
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

    /// The size of an object as it lies in the store; none when it is not there.
    ///
    /// # Errors
    ///
    /// When `name` is no name.
    pub fn size(&self, kind: Kind, name: &str) -> Result<Option<u64>> {
        Ok(fs::metadata(self.path(kind, name)?).ok().map(|found| found.len()))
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
        for entry in fs::read_dir(self.folder.join(kind.folder()))? {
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
