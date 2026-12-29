//! A machine's memory as virtax's host module keeps it, written through the module's own calls.
#![allow(unsafe_code)]

use std::fs::File;
use std::os::fd::AsRawFd as _;

use anyhow::{Context as _, Result, bail, ensure};

const DEVICE: &str = "/dev/virtax-control";
/// The most regions one server is asked about.
const MOST: usize = 4096;

type Name = [u8; 64];

#[repr(C)]
#[derive(Clone, Copy)]
struct Listed {
    region: Name,
    own: Name,
    memory: Name,
    size: u64,
    held: u64,
    away: u64,
    taken: u32,
    mapped: u32,
}

#[repr(C)]
struct Regions {
    entries: u64,
    capacity: u64,
    from: u64,
    count: u64,
    total: u64,
}

#[repr(C)]
struct Write {
    region: Name,
    from: u64,
    size: u64,
    buffer: u64,
    written: u64,
    failure: u32,
    reserved: u32,
}

pub struct Region {
    device: File,
    name: Name,
    size: u64,
}

fn call<T>(device: &File, number: u8, argument: &mut T) -> Result<()> {
    // Linux's _IOWR for virtax's kind of call, `x`.
    let request = (3 << 30) | ((size_of::<T>() as u64) << 16) | (u64::from(b'x') << 8) | u64::from(number);
    // SAFETY: `argument` is one of the module's own structures, laid out as in its `abi.rs`; its size is part of the
    // request, and every buffer it points to is alive and as long as it says until this returns.
    let answer = unsafe { libc::ioctl(device.as_raw_fd(), request as _, std::ptr::from_mut(argument)) };
    ensure!(answer == 0, "virtax's host module refused: {}", std::io::Error::last_os_error());
    Ok(())
}

impl Region {
    /// The region that is the memory called `memory`.
    ///
    /// # Errors
    ///
    /// When there is not exactly one.
    pub fn of(memory: &str) -> Result<Self> {
        let device =
            File::options().read(true).write(true).open(DEVICE).with_context(|| format!("cannot open {DEVICE}"))?;
        let nothing =
            Listed { region: [0; 64], own: [0; 64], memory: [0; 64], size: 0, held: 0, away: 0, taken: 0, mapped: 0 };
        let mut entries = vec![nothing; MOST];
        let mut asked =
            Regions { entries: entries.as_mut_ptr() as u64, capacity: MOST as u64, from: 0, count: 0, total: 0 };
        call(&device, 16, &mut asked)?;
        ensure!(asked.total <= MOST as u64, "this server has too many regions of memory");
        let count = usize::try_from(asked.count)?.min(MOST);
        let is = |name: &Name| name.split(|byte| *byte == 0).next() == Some(memory.as_bytes());
        let found: Vec<_> = entries[..count].iter().filter(|entry| is(&entry.memory)).collect();
        let [one] = found[..] else { bail!("virtax's host module has {} regions called {memory}", found.len()) };
        Ok(Self { device, name: one.region, size: one.size })
    }

    #[must_use]
    pub fn size(&self) -> u64 {
        self.size
    }

    /// # Errors
    ///
    /// When not all of it was written.
    pub fn write(&self, from: u64, bytes: &[u8]) -> Result<()> {
        let size = bytes.len() as u64;
        let mut asked =
            Write { region: self.name, from, size, buffer: bytes.as_ptr() as u64, written: 0, failure: 0, reserved: 0 };
        call(&self.device, 15, &mut asked)?;
        ensure!(
            asked.failure == 0 && asked.written == size,
            "virtax's host module took {} of {size} bytes",
            asked.written
        );
        Ok(())
    }
}
