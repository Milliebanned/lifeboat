//! One machine at one moment: how it is stored, checked and laid out again.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::os::unix::fs::{DirBuilderExt as _, FileExt as _};
use std::path::Path;

use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::format::Kind as Segments;
use crate::part::{Run, Settled, Source, WINDOW, in_order, windows};
use crate::pool::Pool;
use crate::store::{Id, Kind, Store};

/// Where one window's data lies in the store.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Piece {
    window: u64,
    id: Id,
    /// Its size as it lies in the store, so that a cut one is seen without reading it.
    stored: u64,
}

/// One frozen piece of a machine in the store.
#[derive(Debug, Serialize, Deserialize)]
struct Part {
    runs: Vec<Run>,
    pieces: Vec<Piece>,
}

impl Part {
    fn read(store: &Store, id: &Id) -> Result<Self> {
        Self::of(&store.get_named(Kind::Part, id)?)
    }

    fn of(contents: &[u8]) -> Result<Self> {
        let part: Self = serde_json::from_slice(contents)?;
        in_order(&part.runs)?;
        let named = part.pieces.iter().map(|piece| piece.window);
        let needed = windows(&part.runs);
        ensure!(named.eq(needed.iter().map(|(window, _)| *window)), "a part does not name the pieces it needs");
        Ok(part)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Layer {
    /// What virtax calls it.
    pub name: String,
    pub part: Id,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Image {
    /// The name of the block in the machine; for assets, what virtax calls them; empty for memory and state.
    pub name: String,
    pub size: u64,
    /// From the bottom up: what a later layer holds hides what is under it.
    pub layers: Vec<Layer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Backup {
    pub name: String,
    /// Seconds since 1970, by the clock of the server.
    pub taken: u64,
    pub machine: String,
    pub machine_name: String,
    /// The machine as virtax's control API described it at that moment: its shape, networks and what it runs.
    pub point: serde_json::Value,
    /// The machine, its disks and its networks in full, to make them anew elsewhere.
    pub described: Described,
    pub memory: Image,
    pub state: Image,
    pub assets: Option<Image>,
    pub disks: Vec<Image>,
    /// The backup before this one in the store, and the name its contents have: a backup in the middle cannot go missing
    /// or be exchanged unnoticed.
    pub before: Option<(String, Id)>,
}

/// What virtax's API says of everything a machine is made of.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Described {
    pub machine: serde_json::Value,
    pub disks: Vec<serde_json::Value>,
    pub networks: Vec<serde_json::Value>,
    /// The version of virtax and the processor it ran on, for people to read when it does not go on elsewhere.
    pub ran_on: String,
}

/// What of a point is to be backed up.
pub struct Wanted {
    pub machine: String,
    pub machine_name: String,
    pub point: serde_json::Value,
    pub described: Described,
    /// None for a machine that is switched off: it has only its disks.
    pub point_id: Option<String>,
    pub memory: (u64, Vec<String>),
    /// The block's name, the size and the layers from the bottom up.
    pub disks: Vec<(String, u64, Vec<String>)>,
}

#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct Sent {
    /// Bytes read from the pool.
    pub read: u64,
    /// Bytes written to the store.
    pub stored: u64,
    pub pieces: u64,
    /// Layers the store had already.
    pub had: u64,
    pub layers: u64,
}

struct Writer<'a> {
    store: &'a Store,
    sent: Sent,
}

impl Writer<'_> {
    fn write(&mut self, source: &dyn Source) -> Result<Id> {
        let runs = source.runs().to_vec();
        let mut pieces = Vec::new();
        for (window, slices) in windows(&runs) {
            crate::go_on()?;
            let mut data = Vec::new();
            for slice in slices {
                source.read(slice.run, slice.at - runs[slice.run].at, slice.size, &mut data)?;
            }
            self.sent.read += data.len() as u64;
            let id = self.store.name(Kind::Piece, &data);
            let stored = match self.store.size(Kind::Piece, id.as_str())? {
                Some(size) if self.store.sound(Kind::Piece, &id) => size,
                _ => {
                    let size = self.store.put(Kind::Piece, id.as_str(), &data)?;
                    self.sent.stored += size;
                    self.sent.pieces += 1;
                    size
                }
            };
            pieces.push(Piece { window, id, stored });
        }
        let part = serde_json::to_vec(&Part { runs, pieces })?;
        let id = self.store.name(Kind::Part, &part);
        self.sent.stored += self.store.put(Kind::Part, id.as_str(), &part)?;
        Ok(id)
    }

    /// Stores a frozen layer, unless the store has all of it.
    fn layer<'p>(
        &mut self,
        name: &str,
        header: &[u8],
        open: impl FnOnce() -> Result<Box<dyn Source + 'p>>,
    ) -> Result<Layer> {
        self.sent.layers += 1;
        // A layer's header carries the checksum of its index: the same name and header are the same frozen layer.
        let known = self.store.name(Kind::Known, &[name.as_bytes(), &[0], header].concat());
        if let Ok(part) = self.store.get(Kind::Known, known.as_str()) {
            let part: Id = serde_json::from_slice(&part)?;
            if self.has(&part)? {
                self.sent.had += 1;
                return Ok(Layer { name: name.to_owned(), part });
            }
        }
        let part = self.write(&*open()?)?;
        self.sent.stored += self.store.put(Kind::Known, known.as_str(), &serde_json::to_vec(&part)?)?;
        Ok(Layer { name: name.to_owned(), part })
    }

    /// Whether every piece of a part is there in full. What is in them is for [`check`].
    fn has(&self, part: &Id) -> Result<bool> {
        let Ok(part) = Part::read(self.store, part) else { return Ok(false) };
        for piece in &part.pieces {
            if self.store.size(Kind::Piece, piece.id.as_str())? != Some(piece.stored) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Stores a frozen point. The backup itself is written last: one that was cut short is not there at all.
///
/// # Errors
///
/// When anything of the point is missing or damaged in the pool, or the store cannot be written.
pub fn take(store: &Store, pool: &Pool, wanted: Wanted, taken: u64) -> Result<(Backup, Sent)> {
    let mut writer = Writer { store, sent: Sent::default() };
    let (size, layers) = &wanted.memory;
    let memory = Image {
        name: String::new(),
        size: *size,
        layers: layers
            .iter()
            .map(|name| {
                let header = pool.header(name, Segments::Memory)?;
                writer.layer(name, &header, || Ok(Box::new(pool.memory(name)?)))
            })
            .collect::<Result<_>>()?,
    };
    let mut disks = Vec::new();
    for (block, size, layers) in &wanted.disks {
        let mut stored = Vec::new();
        for name in layers {
            let header = pool.header(name, Segments::Map)?;
            stored.push(writer.layer(name, &header, || Ok(Box::new(pool.disk(name)?)))?);
        }
        disks.push(Image { name: block.clone(), size: *size, layers: stored });
    }
    let one = |name: &str, part: Id| vec![Layer { name: name.to_owned(), part }];
    let mut state = Image { name: String::new(), size: 0, layers: Vec::new() };
    let mut seen = None;
    if let Some(point) = &wanted.point_id {
        let read = pool.state(point)?;
        state = Image { name: String::new(), size: read.size, layers: one(point, writer.write(&read.bytes)?) };
        seen = read.assets;
    }
    let assets = match &seen {
        None => None,
        Some(assets) => Some(Image {
            name: assets.name.clone(),
            size: assets.size,
            layers: one(&assets.name, writer.write(&assets.contents)?),
        }),
    };
    let (before, name) = (store.newest(Kind::Backup)?, store.next(Kind::Backup, taken)?);
    let backup = Backup {
        name,
        taken,
        machine: wanted.machine,
        machine_name: wanted.machine_name,
        point: wanted.point,
        described: wanted.described,
        memory,
        state,
        assets,
        disks,
        before,
    };
    backup.sound()?;
    writer.sent.stored += store.put(Kind::Backup, &backup.name, &serde_json::to_vec(&backup)?)?;
    Ok((backup, writer.sent))
}

/// How much was read to check something.
#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct Checked {
    pub backups: u64,
    pub parts: u64,
    pub pieces: u64,
    pub bytes: u64,
}

impl Backup {
    /// # Errors
    ///
    /// When it is not there, or not as it was written.
    pub fn open(store: &Store, name: &str) -> Result<Self> {
        let backup: Self = serde_json::from_slice(&store.get(Kind::Backup, name)?)?;
        ensure!(backup.name == name, "backup {name} calls itself {}", backup.name);
        backup.sound()?;
        Ok(backup)
    }

    fn images(&self) -> impl Iterator<Item = &Image> {
        [&self.memory, &self.state].into_iter().chain(&self.assets).chain(&self.disks)
    }

    /// Whether the machine was switched off: it has its disks, and no memory to go on from.
    #[must_use]
    pub fn off(&self) -> bool {
        self.memory.layers.is_empty() && self.state.layers.is_empty() && self.assets.is_none()
    }

    fn sound(&self) -> Result<()> {
        let off = self.off() && self.described.machine["phase"] == "stopped" && !self.disks.is_empty();
        let on = !self.memory.layers.is_empty() && !self.state.layers.is_empty();
        ensure!(on || off, "a backup without memory or state");
        for (index, disk) in self.disks.iter().enumerate() {
            let sound = !disk.name.is_empty() && disk.name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
            ensure!(sound, "{:?} is no name of a disk", disk.name);
            ensure!(self.disks[..index].iter().all(|other| other.name != disk.name), "two disks have one name");
        }
        if let Some(assets) = &self.assets {
            let sound = !assets.name.is_empty() && assets.name.bytes().all(|byte| byte.is_ascii_hexdigit());
            ensure!(sound, "{:?} is no name of assets", assets.name);
        }
        Ok(())
    }

    /// Writes the machine out as plain files in a new folder: `memory`, `state`, `disk-NAME`, `assets-NAME` and
    /// `backup.json`. The folder appears only when all of it is right.
    ///
    /// # Errors
    ///
    /// When anything is missing or was changed, or there is no room.
    pub fn lay_out(&self, store: &Store, folder: &Path) -> Result<u64> {
        ensure!(!folder.exists(), "{} is there already", folder.display());
        let making = folder.with_extension(format!("part-{}", crate::store::word()?));
        // A machine's memory holds its secrets: only the owner may look in.
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&making)?;
        let written = (|| -> Result<u64> {
            let mut bytes = 0;
            if !self.off() {
                bytes += lay(store, &self.memory, &making.join("memory"))?;
                bytes += lay(store, &self.state, &making.join("state"))?;
            }
            if let Some(assets) = &self.assets {
                bytes += lay(store, assets, &making.join(format!("assets-{}", assets.name)))?;
            }
            for disk in &self.disks {
                bytes += lay(store, disk, &making.join(format!("disk-{}", disk.name)))?;
            }
            fs::write(making.join("backup.json"), serde_json::to_vec_pretty(self)?)?;
            fs::rename(&making, folder)?;
            Ok(bytes)
        })();
        if written.is_err() {
            let _ = fs::remove_dir_all(&making);
        }
        written
    }
}

/// What of one piece is to be written: the piece, the slices of its layer it holds, and which stretches of them are wanted.
struct Fresh<'a> {
    layer: &'a str,
    id: Id,
    slices: Vec<(u64, u64)>,
    wanted: Vec<(u64, u64)>,
}

/// The parts of these layers, in this order.
fn parts<'a>(store: &Store, layers: impl Iterator<Item = &'a Layer>) -> Result<Vec<(&'a Layer, Part)>> {
    let layers: Vec<_> = layers.collect();
    let ids: Vec<_> = layers.iter().map(|layer| &layer.part).collect();
    let mut parts = Vec::with_capacity(layers.len());
    store.each(Kind::Part, &ids, |index, contents| {
        let layer = layers[index];
        parts.push((layer, Part::of(&contents).with_context(|| format!("layer {}", layer.name))?));
        Ok(())
    })?;
    Ok(parts)
}

/// Lays an image's layers into a new file, the newest first: nothing hidden is read, and nothing is written twice.
fn lay(store: &Store, image: &Image, path: &Path) -> Result<u64> {
    let file = File::create_new(path)?;
    file.set_len(image.size)?;
    let (mut settled, mut all) = (Settled::default(), Vec::new());
    for (layer, part) in parts(store, image.layers.iter().rev())? {
        let last = part.runs.last().map_or(0, Run::end);
        ensure!(last <= image.size, "layer {} reaches past the end of its image", layer.name);
        // What each run is the first to say, by window. Runs of zeros say it too: the new file reads as zeros there.
        let mut fresh: BTreeMap<u64, Vec<(u64, u64)>> = BTreeMap::new();
        for run in &part.runs {
            for (from, to) in settled.settle(run.at, run.end()) {
                let mut at = from;
                while at < to && !run.zeros {
                    let end = ((at / WINDOW + 1) * WINDOW).min(to);
                    fresh.entry(at / WINDOW).or_default().push((at, end));
                    at = end;
                }
            }
        }
        let slices: HashMap<_, _> = windows(&part.runs).into_iter().collect();
        let ids: HashMap<u64, &Id> = part.pieces.iter().map(|piece| (piece.window, &piece.id)).collect();
        for (window, wanted) in fresh {
            let slices = slices.get(&window).context("no data")?.iter().map(|slice| (slice.at, slice.size)).collect();
            let id = (*ids.get(&window).context("no piece")?).clone();
            all.push(Fresh { layer: &layer.name, id, slices, wanted });
        }
    }
    let ids: Vec<_> = all.iter().map(|one| &one.id).collect();
    let mut bytes = 0;
    store.each(Kind::Piece, &ids, |index, data| {
        let Fresh { layer, slices, wanted, .. } = &all[index];
        let mut held = 0;
        for (at, size) in slices {
            let of = &data
                .get(held..held + usize::try_from(*size)?)
                .with_context(|| format!("a piece of layer {layer} is too short"))?;
            held += of.len();
            for (from, to) in wanted {
                let (from, to) = ((*from).max(*at), (*to).min(at + size));
                if from < to {
                    let begin = usize::try_from(from - at)?;
                    file.write_all_at(&of[begin..begin + usize::try_from(to - from)?], from)?;
                    bytes += to - from;
                }
            }
        }
        ensure!(held == data.len(), "a piece of layer {layer} is too long");
        Ok(())
    })?;
    file.sync_all()?;
    Ok(bytes)
}

/// Reads every byte that the named backups need, and the chain that ties each to the one before it.
///
/// # Errors
///
/// At the first thing that is missing or is not as it was written.
pub fn check(store: &Store, names: &[String]) -> Result<Checked> {
    let (mut checked, mut seen) = (Checked::default(), std::collections::HashSet::new());
    for name in names {
        let backup = Backup::open(store, name)?;
        if let Some((before, id)) = &backup.before {
            let contents =
                store.get(Kind::Backup, before).with_context(|| format!("backup {name} follows {before}"))?;
            ensure!(store.name(Kind::Backup, &contents) == *id, "backup {before} is not the one {name} follows");
        }
        checked.backups += 1;
        for image in backup.images() {
            let new = image.layers.iter().filter(|layer| seen.insert(layer.part.clone())).collect::<Vec<_>>();
            let mut pieces = Vec::new();
            for (layer, part) in parts(store, new.into_iter())? {
                ensure!(part.runs.last().map_or(0, Run::end) <= image.size, "layer {} is too long", layer.name);
                checked.parts += 1;
                for (piece, (_, slices)) in part.pieces.iter().zip(windows(&part.runs)) {
                    if seen.insert(piece.id.clone()) {
                        pieces.push((
                            &layer.name,
                            piece.id.clone(),
                            slices.iter().map(|slice| slice.size).sum::<u64>(),
                        ));
                    }
                }
            }
            let ids: Vec<_> = pieces.iter().map(|(_, id, _)| id).collect();
            store.each(Kind::Piece, &ids, |index, data| {
                let (layer, _, size) = &pieces[index];
                ensure!(data.len() as u64 == *size, "a piece of layer {layer} has the wrong size");
                checked.pieces += 1;
                checked.bytes += size;
                Ok(())
            })?;
        }
    }
    Ok(checked)
}
