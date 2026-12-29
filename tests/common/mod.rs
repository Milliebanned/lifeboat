//! A small pool in virtax's format, made from nothing, and a machine whose true contents are known.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use lifeboat::backup::{Backup, Sent, Wanted, take};
use lifeboat::format::tag;
use lifeboat::pool::Pool;
use lifeboat::store::{Store, make_key};

pub const SEGMENT: u64 = 64 << 10;
const BLOCK: usize = 4096;

/// Numbers that are the same in every run.
pub struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self, below: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % below
    }
    pub fn bytes(&mut self, size: usize) -> Vec<u8> {
        (0..size).map(|_| self.roll(256) as u8).collect()
    }
}

fn put(block: &mut [u8], at: usize, bytes: &[u8]) {
    block[at..at + bytes.len()].copy_from_slice(bytes);
}

fn block(magic: &[u8; 4], fields: &[(usize, &[u8])]) -> Vec<u8> {
    let mut block = vec![0; BLOCK];
    put(&mut block, 0, magic);
    put(&mut block, 4, &1u16.to_le_bytes());
    for (at, bytes) in fields {
        put(&mut block, *at, bytes);
    }
    let sum = crc32c::crc32c(&block[..BLOCK - 4]);
    put(&mut block, BLOCK - 4, &sum.to_le_bytes());
    block
}

#[derive(Default)]
pub struct Fake(pub Vec<u8>);

impl Fake {
    pub fn segment(&mut self, layer: &str, kind: u8, ordinal: u32, contents: &[u8]) {
        let at = self.0.len() as u64;
        let header = block(
            b"VXSG",
            &[
                (6, &[kind]),
                (8, &ordinal.to_le_bytes()),
                (16, &SEGMENT.to_le_bytes()),
                (24, &at.to_le_bytes()),
                (32, &tag(layer).to_le_bytes()),
                (40, &(layer.len() as u16).to_le_bytes()),
                (48, layer.as_bytes()),
            ],
        );
        self.0.extend(header);
        self.0.extend(contents);
        self.0.resize((at + SEGMENT) as usize, 0);
    }

    fn stream(&mut self, layer: &str, kind: u8, bytes: &[u8]) {
        for (ordinal, part) in bytes.chunks(SEGMENT as usize - BLOCK).enumerate() {
            self.segment(layer, kind, ordinal as u32, part);
        }
    }

    /// Runs in 512-byte sectors; none for zeros.
    pub fn disk(&mut self, layer: &str, writes: &[(u64, Result<Vec<u8>, u64>)]) {
        let (mut log, mut map) = (vec![Vec::new()], Vec::new());
        for (sequence, (at, data)) in writes.iter().enumerate() {
            let (kind, size, bytes) = match data {
                Ok(bytes) => (1u8, bytes.len() as u64, bytes.as_slice()),
                Err(size) => (2, *size, [].as_slice()),
            };
            let payload = bytes.len().next_multiple_of(BLOCK);
            if log.last().unwrap().len() + 2 * BLOCK + payload > SEGMENT as usize {
                log.push(Vec::new());
            }
            let place = (log.len() as u64 - 1) * SEGMENT + (2 * BLOCK + log.last().unwrap().len()) as u64;
            let last = log.last_mut().unwrap();
            last.extend(block(
                b"VXLB",
                &[
                    (6, &1u16.to_le_bytes()),
                    (8, &tag(layer).to_le_bytes()),
                    (16, &(sequence as u64).to_le_bytes()),
                    (24, &((payload / BLOCK) as u32).to_le_bytes()),
                    (32, &(at / 512).to_le_bytes()),
                    (40, &((size / 512) as u32).to_le_bytes()),
                    (44, &[kind]),
                    (48, &crc32c::crc32c(bytes).to_le_bytes()),
                ],
            ));
            last.extend(bytes);
            last.resize(last.len().next_multiple_of(BLOCK), 0);
            for number in [at / 512, size / 512, if kind == 1 { place } else { u64::MAX }] {
                map.extend(number.to_le_bytes());
            }
        }
        for (ordinal, part) in log.iter().enumerate() {
            self.segment(layer, 1, ordinal as u32, part);
        }
        let mut stream = block(
            b"VXMP",
            &[
                (8, &tag(layer).to_le_bytes()),
                (32, &(writes.len() as u64).to_le_bytes()),
                (40, &crc32c::crc32c(&map).to_le_bytes()),
            ],
        );
        stream.extend(map);
        self.stream(layer, 2, &stream);
    }

    pub fn memory(&mut self, layer: &str, pages: &[(u64, Vec<u8>)]) {
        let data: Vec<u8> = pages.iter().flat_map(|(_, bytes)| bytes.clone()).collect();
        let mut index: Vec<u8> =
            pages.iter().flat_map(|(at, bytes)| [*at, bytes.len() as u64]).flat_map(u64::to_le_bytes).collect();
        index.extend(data.chunks(1 << 20).flat_map(|piece| crc32c::crc32c(piece).to_le_bytes()));
        let data_at = (BLOCK + index.len()).next_multiple_of(BLOCK);
        let mut stream = block(
            b"VXMM",
            &[
                (8, &tag(layer).to_le_bytes()),
                (16, &(pages.len() as u64).to_le_bytes()),
                (24, &(data.len() as u64).to_le_bytes()),
                (32, &(1u64 << 20).to_le_bytes()),
                (40, &(data_at as u64).to_le_bytes()),
                (48, &crc32c::crc32c(&index).to_le_bytes()),
            ],
        );
        stream.extend(index);
        stream.resize(data_at, 0);
        stream.extend(data);
        self.stream(layer, 3, &stream);
    }

    pub fn state(&mut self, point: &str, state: &[u8], assets: &[(u64, Vec<u8>)], size: u64) {
        let mut packed = b"VXAS".to_vec();
        packed.extend(size.to_le_bytes());
        packed.extend((assets.len() as u64).to_le_bytes());
        packed.extend(assets.iter().flat_map(|(at, bytes)| [*at, bytes.len() as u64]).flat_map(u64::to_le_bytes));
        packed.resize(packed.len().next_multiple_of(BLOCK), 0);
        packed.extend(assets.iter().flat_map(|(_, bytes)| bytes.clone()));
        let mut stream = block(
            b"VXSV",
            &[
                (8, &tag(point).to_le_bytes()),
                (16, &(state.len() as u64).to_le_bytes()),
                (24, &crc32c::crc32c(state).to_le_bytes()),
                (32, &(packed.len() as u64).to_le_bytes()),
                (40, &crc32c::crc32c(&packed).to_le_bytes()),
                (48, "ab".repeat(32).as_bytes()),
            ],
        );
        stream.extend(state);
        stream.resize(stream.len().next_multiple_of(BLOCK), 0);
        stream.extend(packed);
        self.stream(point, 4, &stream);
    }
}

pub const MEMORY: u64 = 3 << 20;
pub const DISK: u64 = 4 << 20;
pub const ASSETS: u64 = 40960;

/// A machine whose layers were written at random, and what a restore must give.
pub struct Machine {
    pub pool: Fake,
    pub memory: Vec<u8>,
    pub disk: Vec<u8>,
    pub state: Vec<u8>,
    pub assets: Vec<u8>,
    pub memory_layers: Vec<String>,
    pub disk_layers: Vec<String>,
    pub point: String,
    dice: Dice,
}

/// Up to eight runs that do not touch each other's place, in no order.
fn places(dice: &mut Dice, size: u64, unit: u64, longest: u64) -> Vec<(u64, u64)> {
    let mut found: Vec<(u64, u64)> = Vec::new();
    for _ in 0..8 {
        let run = (dice.roll(longest) + 1) * unit;
        let at = dice.roll((size - run) / unit) * unit;
        if found.iter().all(|(other, len)| at + run <= *other || at >= other + len) {
            found.push((at, run));
        }
    }
    found
}

impl Machine {
    pub fn new(seed: u64) -> Self {
        let mut machine = Self {
            pool: Fake::default(),
            memory: vec![0; MEMORY as usize],
            disk: vec![0; DISK as usize],
            state: Vec::new(),
            assets: vec![0; ASSETS as usize],
            memory_layers: Vec::new(),
            disk_layers: Vec::new(),
            point: String::new(),
            dice: Dice(seed),
        };
        (0..3).for_each(|_| machine.layers());
        machine.capture();
        machine
    }

    /// The machine writes, and what it wrote is frozen.
    pub fn layers(&mut self) {
        let number = self.memory_layers.len();
        // Names that sort the other way around: their order must never matter.
        let (memory, disk) = (format!("mch_a.{:04}", 9999 - number), format!("dsk_a.{:04}", 9999 - number));
        let mut pages = Vec::new();
        for (at, size) in places(&mut self.dice, MEMORY, 4096, 20) {
            let bytes = self.dice.bytes(size as usize);
            put(&mut self.memory, at as usize, &bytes);
            pages.push((at, bytes));
        }
        self.pool.memory(&memory, &pages);
        let mut writes = Vec::new();
        for (at, size) in places(&mut self.dice, DISK, 512, 90) {
            if self.dice.roll(3) == 0 {
                put(&mut self.disk, at as usize, &vec![0; size as usize]);
                writes.push((at, Err(size)));
            } else {
                let bytes = self.dice.bytes(size as usize);
                put(&mut self.disk, at as usize, &bytes);
                writes.push((at, Ok(bytes)));
            }
        }
        self.pool.disk(&disk, &writes);
        self.memory_layers.push(memory);
        self.disk_layers.push(disk);
    }

    pub fn capture(&mut self) {
        self.point = format!("pnt_{}", self.memory_layers.len());
        self.state = self.dice.bytes(5000);
        let run = self.dice.bytes(8192);
        self.assets = vec![0; ASSETS as usize];
        put(&mut self.assets, 16384, &run);
        self.pool.state(&self.point, &self.state, &[(16384, run)], ASSETS);
    }

    pub fn wanted(&self) -> Wanted {
        Wanted {
            machine: "mch_a".into(),
            machine_name: "shop".into(),
            point: serde_json::json!({"id": self.point}),
            described: lifeboat::backup::Described::default(),
            point_id: Some(self.point.clone()),
            memory: (MEMORY, self.memory_layers.clone()),
            disks: vec![("boot".into(), DISK, self.disk_layers.clone())],
        }
    }

    /// Whether what was laid out in `folder` is this machine, to the byte.
    pub fn is_in(&self, folder: &Path) -> bool {
        let same = |name: &str, truth: &[u8]| fs::read(folder.join(name)).unwrap() == truth;
        same("memory", &self.memory)
            && same("disk-boot", &self.disk)
            && same("state", &self.state)
            && same(&format!("assets-{}", "ab".repeat(32)), &self.assets)
    }
}

/// A folder with a key, a store and a pool file.
pub struct Place {
    pub dir: tempfile::TempDir,
}

impl Place {
    pub fn new() -> Self {
        let place = Self { dir: tempfile::tempdir().unwrap() };
        make_key(&place.key()).unwrap();
        Store::make(&place.folder(), &place.key()).unwrap();
        place
    }
    pub fn key(&self) -> PathBuf {
        self.dir.path().join("key")
    }
    pub fn folder(&self) -> PathBuf {
        self.dir.path().join("store")
    }
    pub fn store(&self) -> Store {
        Store::open(&self.folder(), &self.key()).unwrap()
    }
    pub fn pool(&self, machine: &Machine) -> Pool {
        let path = self.dir.path().join("pool");
        fs::write(&path, &machine.pool.0).unwrap();
        Pool::with_segments(&path, SEGMENT).unwrap()
    }
    pub fn back_up(&self, machine: &Machine, when: u64) -> anyhow::Result<(Backup, Sent)> {
        take(&self.store(), &self.pool(machine), machine.wanted(), when)
    }
    /// Lays a backup out in a new folder.
    pub fn restored(&self, backup: &str) -> anyhow::Result<PathBuf> {
        let out = self.dir.path().join(format!("out-{}", lifeboat::store::word()?));
        Backup::open(&self.store(), backup)?.lay_out(&self.store(), &out)?;
        Ok(out)
    }
    /// Every file of the store but its label and lock.
    pub fn objects(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut folders = vec![self.folder()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.parent() != Some(&self.folder()) {
                    found.push(path);
                }
            }
        }
        found.sort();
        found
    }
}
