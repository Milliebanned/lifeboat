//! virtax's records in the pool (its storage format, version 1), read only.

use anyhow::{Context as _, Result, bail, ensure};

pub const BLOCK: u64 = 4096;
/// Memory layers carry one checksum for each piece of this size.
pub const PIECE: u64 = 1 << 20;
const CRC_AT: usize = 4092;
const NO_PLACE: u64 = u64::MAX;
/// More than this in an index is damage, not data.
const MOST_INDEX: u64 = 1 << 30;

fn u16_at(bytes: &[u8], at: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(array(bytes, at)?))
}
fn u32_at(bytes: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(array(bytes, at)?))
}
fn u64_at(bytes: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(array(bytes, at)?))
}
fn array<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N]> {
    Ok(bytes.get(at..at + N).context("a record is too short")?.try_into()?)
}

/// The number virtax marks a layer's records with.
#[must_use]
pub fn tag(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}

fn opened(block: &[u8], magic: &[u8; 4]) -> Result<()> {
    ensure!(block.len() as u64 >= BLOCK, "a record is too short");
    ensure!(crc32c::crc32c(&block[..CRC_AT]) == u32_at(block, CRC_AT)?, "a record does not match its checksum");
    ensure!(&block[..4] == magic, "not the expected kind of record");
    let version = u16_at(block, 4)?;
    ensure!(version == 1, "storage format version {version} is not known to this lifeboat");
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Log,
    Map,
    Memory,
    State,
    Checkpoint,
}

/// The first block of a segment of the pool: whose it is, and where in the layer it belongs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub kind: Kind,
    pub ordinal: u32,
    pub size: u64,
    pub at: u64,
    pub layer: String,
}

impl Segment {
    /// # Errors
    ///
    /// When the block is no sound segment header.
    pub fn read(block: &[u8]) -> Result<Self> {
        opened(block, b"VXSG")?;
        let len = usize::from(u16_at(block, 40)?);
        ensure!(len <= 1024, "a layer's name is too long");
        let layer = std::str::from_utf8(&block[48..48 + len])?.to_owned();
        ensure!(tag(&layer) == u64_at(block, 32)?, "a segment's mark does not match its layer's name");
        let kind = match block[6] {
            1 => Kind::Log,
            2 => Kind::Map,
            3 => Kind::Memory,
            4 => Kind::State,
            5 => Kind::Checkpoint,
            other => bail!("unknown kind of segment {other}"),
        };
        Ok(Self { kind, ordinal: u32_at(block, 8)?, size: u64_at(block, 16)?, at: u64_at(block, 24)?, layer })
    }
}

/// One write to a disk in its layer's log: what the payload after it holds.
#[derive(Debug)]
pub struct Batch {
    pub tag: u64,
    pub sequence: u64,
    pub payload: u64,
    /// The size of each run of data and its checksum, in the order they lie in the payload.
    pub data: Vec<(u64, u32)>,
}

impl Batch {
    /// # Errors
    ///
    /// When the block begins no batch, as after a segment's last one.
    pub fn read(block: &[u8]) -> Result<Self> {
        opened(block, b"VXLB")?;
        let count = usize::from(u16_at(block, 6)?);
        ensure!(32 + count * 24 <= CRC_AT, "too many entries in a batch");
        let mut data = Vec::new();
        for entry in 0..count {
            let at = 32 + entry * 24;
            match block[at + 12] {
                1 => data.push((u64::from(u32_at(block, at + 8)?) * 512, u32_at(block, at + 16)?)),
                2 => {}
                other => bail!("unknown kind of entry {other}"),
            }
        }
        let payload = u64::from(u32_at(block, 24)?) * BLOCK;
        let held: u64 = data.iter().map(|(size, _)| size).sum();
        ensure!(held.next_multiple_of(BLOCK) == payload, "a batch's payload does not match its entries");
        Ok(Self { tag: u64_at(block, 8)?, sequence: u64_at(block, 16)?, payload, data })
    }
}

/// Where a disk layer keeps a run of the disk; no place means zeros.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extent {
    pub at: u64,
    pub size: u64,
    pub place: Option<u64>,
}

#[derive(Debug)]
pub struct MapHead {
    pub tag: u64,
    extents: u64,
    crc: u32,
}

impl MapHead {
    /// # Errors
    ///
    /// When the block is no sound map header.
    pub fn read(block: &[u8]) -> Result<Self> {
        opened(block, b"VXMP")?;
        let head = Self { tag: u64_at(block, 8)?, extents: u64_at(block, 32)?, crc: u32_at(block, 40)? };
        ensure!(head.extents <= MOST_INDEX / 24, "a disk's map is too large");
        Ok(head)
    }

    #[must_use]
    pub fn body(&self) -> u64 {
        self.extents * 24
    }

    /// # Errors
    ///
    /// When the body does not match its checksum.
    pub fn extents(&self, body: &[u8]) -> Result<Vec<Extent>> {
        ensure!(crc32c::crc32c(body) == self.crc, "a disk's map does not match its checksum");
        let one = |entry: &[u8]| -> Result<Extent> {
            let (sector, sectors, place) = (u64_at(entry, 0)?, u64_at(entry, 8)?, u64_at(entry, 16)?);
            Ok(Extent {
                at: sector.checked_mul(512).context("a sector out of range")?,
                size: sectors.checked_mul(512).context("a run out of range")?,
                place: (place != NO_PLACE).then_some(place),
            })
        };
        body.chunks_exact(24).map(one).collect()
    }
}

#[derive(Debug)]
pub struct MemoryHead {
    pub tag: u64,
    runs: u64,
    pub data: u64,
    pub data_at: u64,
    crc: u32,
}

impl MemoryHead {
    /// # Errors
    ///
    /// When the block is no sound memory header.
    pub fn read(block: &[u8]) -> Result<Self> {
        opened(block, b"VXMM")?;
        let head = Self {
            tag: u64_at(block, 8)?,
            runs: u64_at(block, 16)?,
            data: u64_at(block, 24)?,
            data_at: u64_at(block, 40)?,
            crc: u32_at(block, 48)?,
        };
        ensure!(u64_at(block, 32)? == PIECE, "a memory layer has pieces of an unknown size");
        ensure!(head.runs <= MOST_INDEX / 16 && head.data / PIECE <= MOST_INDEX / 4, "a memory index is too large");
        Ok(head)
    }

    #[must_use]
    pub fn body(&self) -> u64 {
        self.runs * 16 + self.data.div_ceil(PIECE) * 4
    }

    /// Where the pages lie in the machine's memory, and the checksum of each piece of data.
    ///
    /// # Errors
    ///
    /// When the body does not match its checksum.
    pub fn index(&self, body: &[u8]) -> Result<(Vec<(u64, u64)>, Vec<u32>)> {
        ensure!(crc32c::crc32c(body) == self.crc, "a memory index does not match its checksum");
        let (runs, sums) = body.split_at(usize::try_from(self.runs)? * 16);
        let runs: Vec<_> =
            runs.chunks_exact(16).map(|run| Ok((u64_at(run, 0)?, u64_at(run, 8)?))).collect::<Result<_>>()?;
        ensure!(runs.iter().map(|(_, size)| size).sum::<u64>() == self.data, "a memory index does not match its data");
        Ok((runs, sums.chunks_exact(4).map(|sum| u32_at(sum, 0)).collect::<Result<_>>()?))
    }
}

#[derive(Debug)]
pub struct StateHead {
    pub tag: u64,
    pub size: u64,
    pub crc: u32,
    /// The name, size and checksum of the assets the machine saw.
    pub assets: Option<(String, u64, u32)>,
}

impl StateHead {
    /// # Errors
    ///
    /// When the block is no sound state header.
    pub fn read(block: &[u8]) -> Result<Self> {
        opened(block, b"VXSV")?;
        let (size, assets) = (u64_at(block, 16)?, u64_at(block, 32)?);
        ensure!(size <= MOST_INDEX && assets <= 4 * MOST_INDEX, "a state is too large");
        let assets = match assets {
            0 => None,
            size => {
                let name = std::str::from_utf8(&block[48..112])?;
                ensure!(name.bytes().all(|byte| byte.is_ascii_hexdigit()), "the assets have a strange name");
                Some((name.to_owned(), size, u32_at(block, 40)?))
            }
        };
        Ok(Self { tag: u64_at(block, 8)?, size, crc: u32_at(block, 24)?, assets })
    }
}

/// The size of a packed file, and where each run of its data lies in the file and in `packed`.
///
/// # Errors
///
/// When it is no sound packed file.
pub fn unpacked(packed: &[u8]) -> Result<(u64, Vec<(u64, std::ops::Range<usize>)>)> {
    ensure!(packed.get(..4) == Some(b"VXAS"), "the assets are not packed as expected");
    let (size, count) = (u64_at(packed, 4)?, usize::try_from(u64_at(packed, 12)?)?);
    ensure!(count <= packed.len() / 16, "the assets' index is damaged");
    let mut from = (20 + count * 16).next_multiple_of(4096);
    let mut runs = Vec::with_capacity(count);
    for run in 0..count {
        let (at, len) = (u64_at(packed, 20 + run * 16)?, usize::try_from(u64_at(packed, 28 + run * 16)?)?);
        let end = from.checked_add(len).filter(|end| *end <= packed.len()).context("the assets are cut short")?;
        ensure!(at.checked_add(len as u64).is_some_and(|end| end <= size), "the assets reach past their end");
        runs.push((at, from..end));
        from = end;
    }
    Ok((size, runs))
}
