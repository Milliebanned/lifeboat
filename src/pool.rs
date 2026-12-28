//! Reads whole frozen layers out of a virtax pool, and never writes to it.
//!
//! Every byte that is handed on was checked against virtax's own checksums first. Anything missing, doubled or damaged is
//! an error that names the layer; nothing is guessed or left out.

use std::collections::BTreeMap;
use std::fs::File;
use std::os::unix::fs::FileExt as _;
use std::path::Path;

use anyhow::{Context as _, Result, bail, ensure};

use crate::format::{BLOCK, Batch, Extent, Kind, MapHead, MemoryHead, PIECE, Segment, StateHead, tag, unpacked};
use crate::part::{Run, Source, in_order};

/// The size of virtax's segments.
pub const SEGMENT: u64 = 64 << 20;

type Pieces = BTreeMap<(Kind, u32), Vec<u64>>;

pub struct Pool {
    file: File,
    segment: u64,
    layers: BTreeMap<String, Pieces>,
}

impl Pool {
    /// Opens the pool and reads the first block of each of its segments.
    ///
    /// # Errors
    ///
    /// When the pool cannot be read.
    pub fn open(path: &Path) -> Result<Self> {
        Self::with_segments(path, SEGMENT)
    }

    /// As [`Pool::open`], for a pool whose segments have another size.
    ///
    /// # Errors
    ///
    /// When the pool cannot be read.
    pub fn with_segments(path: &Path, segment: u64) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("cannot open the pool {}", path.display()))?;
        let size = file.metadata()?.len();
        let mut layers: BTreeMap<String, Pieces> = BTreeMap::new();
        let mut block = vec![0; BLOCK as usize];
        for at in (0..size / segment).map(|index| index * segment) {
            file.read_exact_at(&mut block, at)?;
            // A segment nobody has, or whose header is damaged. If it was one of a layer's, that layer lacks it below.
            let Ok(found) = Segment::read(&block) else { continue };
            if found.at == at && found.size == segment {
                layers.entry(found.layer).or_default().entry((found.kind, found.ordinal)).or_default().push(at);
            }
        }
        Ok(Self { file, segment, layers })
    }

    /// How many segments the pool has of a layer.
    #[must_use]
    pub fn segments(&self, layer: &str) -> usize {
        self.layers.get(layer).map_or(0, |pieces| pieces.values().map(Vec::len).sum())
    }

    fn place(&self, layer: &str, kind: Kind, ordinal: u32) -> Result<u64> {
        match self.layers.get(layer).and_then(|pieces| pieces.get(&(kind, ordinal))).map(Vec::as_slice) {
            Some([at]) => Ok(*at),
            None => bail!("the pool lacks piece {ordinal} ({kind:?}) of {layer}"),
            Some(more) => bail!("the pool has piece {ordinal} ({kind:?}) of {layer} {} times", more.len()),
        }
    }

    /// Appends `size` bytes from `from` of what a layer's segments of one kind hold behind their headers.
    fn stream(&self, layer: &str, kind: Kind, from: u64, size: u64, into: &mut Vec<u8>) -> Result<()> {
        let room = self.segment - BLOCK;
        let (mut at, end) = (from, from.checked_add(size).context("a stream reaches too far")?);
        while at < end {
            let step = (room - at % room).min(end - at);
            let place = self.place(layer, kind, u32::try_from(at / room)?)?;
            self.raw(place + BLOCK + at % room, step, into)?;
            at += step;
        }
        Ok(())
    }

    fn raw(&self, at: u64, size: u64, into: &mut Vec<u8>) -> Result<()> {
        let old = into.len();
        into.resize(old + usize::try_from(size)?, 0);
        self.file.read_exact_at(&mut into[old..], at).context("the pool cannot be read")
    }

    fn head(&self, layer: &str, kind: Kind) -> Result<Vec<u8>> {
        let mut head = Vec::new();
        self.stream(layer, kind, 0, BLOCK, &mut head)?;
        Ok(head)
    }

    /// The header of a frozen layer. It names the layer and carries the checksum of its index, so two layers with equal
    /// headers are the same layer.
    ///
    /// # Errors
    ///
    /// When the pool lacks it.
    pub fn header(&self, layer: &str, kind: Kind) -> Result<Vec<u8>> {
        self.head(layer, kind)
    }

    /// A frozen layer of a disk.
    ///
    /// # Errors
    ///
    /// When any of it is missing or damaged.
    pub fn disk(&self, layer: &str) -> Result<DiskLayer<'_>> {
        self.open_disk(layer).with_context(|| format!("disk layer {layer}"))
    }

    fn open_disk(&self, layer: &str) -> Result<DiskLayer<'_>> {
        let head = MapHead::read(&self.head(layer, Kind::Map)?)?;
        ensure!(head.tag == tag(layer), "its map is another layer's");
        let mut body = Vec::new();
        self.stream(layer, Kind::Map, BLOCK, head.body(), &mut body)?;
        let mut extents = head.extents(&body)?;
        extents.sort_by_key(|extent| extent.at);
        let runs: Vec<_> =
            extents.iter().map(|it| Run { at: it.at, size: it.size, zeros: it.place.is_none() }).collect();
        in_order(&runs)?;
        let sound = self.sound(layer)?;
        for extent in &extents {
            if let Some(place) = extent.place {
                let covered = covers(&sound, place, place + extent.size);
                ensure!(covered, "the data at {:#x} of the disk is missing or damaged", extent.at);
            }
        }
        Ok(DiskLayer { pool: self, layer: layer.to_owned(), extents, runs })
    }

    /// The stretches of a disk layer's log whose data matches its checksums.
    fn sound(&self, layer: &str) -> Result<BTreeMap<u64, u64>> {
        let mut sound: BTreeMap<u64, u64> = BTreeMap::new();
        let mut add = |from: u64, to: u64| match sound.last_entry() {
            Some(mut last) if *last.get() == from => *last.get_mut() = to,
            _ => {
                sound.insert(from, to);
            }
        };
        let logs = self.layers.get(layer).into_iter().flatten().filter(|((kind, _), _)| *kind == Kind::Log);
        for ((_, ordinal), _) in logs {
            let (place, base) = (self.place(layer, Kind::Log, *ordinal)?, u64::from(*ordinal) * self.segment);
            let (mut at, mut sequence, mut bytes) = (BLOCK, None, Vec::new());
            while at + BLOCK <= self.segment {
                bytes.clear();
                self.raw(place + at, BLOCK, &mut bytes)?;
                // After its last batch a segment holds whatever was there before.
                let Ok(batch) = Batch::read(&bytes) else { break };
                let follows = sequence.is_none_or(|before: u64| batch.sequence == before + 1);
                if batch.tag != tag(layer) || !follows || at + BLOCK + batch.payload > self.segment {
                    break;
                }
                sequence = Some(batch.sequence);
                bytes.clear();
                self.raw(place + at + BLOCK, batch.payload, &mut bytes)?;
                let mut from = 0;
                for (size, sum) in batch.data {
                    let data = &bytes[from..from + usize::try_from(size)?];
                    if crc32c::crc32c(data) == sum {
                        let begin = base + at + BLOCK + from as u64;
                        add(begin, begin + size);
                    }
                    from += data.len();
                }
                at += BLOCK + batch.payload;
            }
        }
        Ok(sound)
    }

    /// A frozen layer of a machine's memory.
    ///
    /// # Errors
    ///
    /// When any of it is missing or its index is damaged. Its data is checked as it is read.
    pub fn memory(&self, layer: &str) -> Result<MemoryLayer<'_>> {
        self.open_memory(layer).with_context(|| format!("memory layer {layer}"))
    }

    fn open_memory(&self, layer: &str) -> Result<MemoryLayer<'_>> {
        let head = MemoryHead::read(&self.head(layer, Kind::Memory)?)?;
        ensure!(head.tag == tag(layer), "its index is another layer's");
        let mut body = Vec::new();
        self.stream(layer, Kind::Memory, BLOCK, head.body(), &mut body)?;
        let (pages, sums) = head.index(&body)?;
        let mut from = 0;
        let mut placed: Vec<_> = pages
            .into_iter()
            .map(|(at, size)| {
                from += size;
                (Run { at, size, zeros: false }, from - size)
            })
            .collect();
        placed.sort_by_key(|(run, _)| run.at);
        let (runs, starts): (Vec<_>, Vec<_>) = placed.into_iter().unzip();
        in_order(&runs)?;
        Ok(MemoryLayer { pool: self, layer: layer.to_owned(), head, runs, starts, sums, last: Default::default() })
    }

    /// The state of a point's processors and devices, and the assets its machine saw: their name, size and contents.
    ///
    /// # Errors
    ///
    /// When any of it is missing or damaged.
    pub fn state(&self, point: &str) -> Result<State> {
        self.open_state(point).with_context(|| format!("the state of {point}"))
    }

    fn open_state(&self, point: &str) -> Result<State> {
        let head = StateHead::read(&self.head(point, Kind::State)?)?;
        ensure!(head.tag == tag(point), "it is another point's");
        let mut bytes = Vec::new();
        self.stream(point, Kind::State, BLOCK, head.size, &mut bytes)?;
        ensure!(crc32c::crc32c(&bytes) == head.crc, "it does not match its checksum");
        let assets = match head.assets {
            None => None,
            Some((name, size, crc)) => {
                let mut packed = Vec::new();
                self.stream(point, Kind::State, BLOCK + head.size.next_multiple_of(BLOCK), size, &mut packed)?;
                ensure!(crc32c::crc32c(&packed) == crc, "its assets do not match their checksum");
                let (size, runs) = unpacked(&packed)?;
                Some(Assets { name, size, contents: Bytes::new(packed, runs)? })
            }
        };
        let whole = 0..bytes.len();
        Ok(State { size: head.size, bytes: Bytes::new(bytes, vec![(0, whole)])?, assets })
    }
}

fn covers(sound: &BTreeMap<u64, u64>, from: u64, to: u64) -> bool {
    let mut at = from;
    while at < to {
        // A block's descriptor may lie between two stretches, so one extent never spans both.
        match sound.range(..=at).next_back() {
            Some((_, end)) if *end > at => at = *end,
            _ => return false,
        }
    }
    true
}

pub struct State {
    pub size: u64,
    pub bytes: Bytes,
    pub assets: Option<Assets>,
}

pub struct Assets {
    pub name: String,
    pub size: u64,
    pub contents: Bytes,
}

/// Bytes that were read and checked already.
pub struct Bytes {
    bytes: Vec<u8>,
    runs: Vec<Run>,
    from: Vec<usize>,
}

impl Bytes {
    fn new(bytes: Vec<u8>, placed: Vec<(u64, std::ops::Range<usize>)>) -> Result<Self> {
        let placed: Vec<_> = placed.into_iter().filter(|(_, range)| !range.is_empty()).collect();
        let runs: Vec<_> = placed.iter().map(|(at, of)| Run { at: *at, size: of.len() as u64, zeros: false }).collect();
        in_order(&runs)?;
        Ok(Self { bytes, runs, from: placed.into_iter().map(|(_, range)| range.start).collect() })
    }
}

impl Source for Bytes {
    fn runs(&self) -> &[Run] {
        &self.runs
    }

    fn read(&self, run: usize, from: u64, size: u64, into: &mut Vec<u8>) -> Result<()> {
        let from = self.from[run] + usize::try_from(from)?;
        into.extend_from_slice(self.bytes.get(from..from + usize::try_from(size)?).context("read past the end")?);
        Ok(())
    }
}

pub struct DiskLayer<'a> {
    pool: &'a Pool,
    layer: String,
    extents: Vec<Extent>,
    runs: Vec<Run>,
}

impl Source for DiskLayer<'_> {
    fn runs(&self) -> &[Run] {
        &self.runs
    }

    fn read(&self, run: usize, from: u64, size: u64, into: &mut Vec<u8>) -> Result<()> {
        let place = self.extents[run].place.context("a run of zeros has no data")? + from;
        let (ordinal, within) = (u32::try_from(place / self.pool.segment)?, place % self.pool.segment);
        ensure!(within + size <= self.pool.segment, "a run lies over the end of a segment");
        self.pool.raw(self.pool.place(&self.layer, Kind::Log, ordinal)? + within, size, into)
    }
}

pub struct MemoryLayer<'a> {
    pool: &'a Pool,
    layer: String,
    head: MemoryHead,
    runs: Vec<Run>,
    /// Where each run's data begins in the layer's data.
    starts: Vec<u64>,
    sums: Vec<u32>,
    /// The piece that was read and checked last.
    last: std::cell::RefCell<Option<(u64, Vec<u8>)>>,
}

impl Source for MemoryLayer<'_> {
    fn runs(&self) -> &[Run] {
        &self.runs
    }

    fn read(&self, run: usize, from: u64, size: u64, into: &mut Vec<u8>) -> Result<()> {
        let (mut at, end) = (self.starts[run] + from, self.starts[run] + from + size);
        while at < end {
            let piece = at / PIECE;
            let mut last = self.last.borrow_mut();
            if last.as_ref().is_none_or(|(held, _)| *held != piece) {
                let mut data = Vec::new();
                let whole = PIECE.min(self.head.data - piece * PIECE);
                self.pool.stream(&self.layer, Kind::Memory, self.head.data_at + piece * PIECE, whole, &mut data)?;
                let sum = self.sums.get(usize::try_from(piece)?).context("read past the end")?;
                ensure!(crc32c::crc32c(&data) == *sum, "memory layer {}: piece {piece} is damaged", self.layer);
                *last = Some((piece, data));
            }
            let (_, data) = last.as_ref().context("nothing was read")?;
            let begin = usize::try_from(at % PIECE)?;
            let step = (data.len() - begin).min(usize::try_from(end - at)?);
            into.extend_from_slice(&data[begin..begin + step]);
            at += step as u64;
        }
        Ok(())
    }
}
