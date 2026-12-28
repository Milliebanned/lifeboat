//! A part: one frozen piece of a machine, as runs of bytes at their addresses.

use std::collections::BTreeMap;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

/// Data is cut at addresses that are multiples of this, so that equal contents at equal addresses are equal pieces.
pub const WINDOW: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub at: u64,
    pub size: u64,
    /// Nothing but zeros: said, and not stored.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub zeros: bool,
}

impl Run {
    #[must_use]
    pub fn end(&self) -> u64 {
        self.at + self.size
    }
}

/// Something that can be read as a part.
pub trait Source {
    /// In order of address, none over another.
    fn runs(&self) -> &[Run];
    /// Appends `size` checked bytes of run number `run`, from `from` bytes into it.
    ///
    /// # Errors
    ///
    /// When they cannot be read, or are not what they were written as.
    fn read(&self, run: usize, from: u64, size: u64, into: &mut Vec<u8>) -> Result<()>;
}

/// # Errors
///
/// When the runs are not in order, lie over each other or reach past the end of what can be addressed.
pub fn in_order(runs: &[Run]) -> Result<()> {
    let mut end = 0;
    for run in runs {
        ensure!(run.size > 0 && run.at >= end && run.at.checked_add(run.size).is_some(), "runs are out of order");
        end = run.end();
    }
    Ok(())
}

/// A stretch of one run's data within one window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slice {
    pub run: usize,
    pub at: u64,
    pub size: u64,
}

/// The data of `runs` by window, each window's slices in order. A window without data is not among them.
#[must_use]
pub fn windows(runs: &[Run]) -> Vec<(u64, Vec<Slice>)> {
    let mut found: Vec<(u64, Vec<Slice>)> = Vec::new();
    for (index, run) in runs.iter().enumerate().filter(|(_, run)| !run.zeros) {
        let mut at = run.at;
        while at < run.end() {
            let window = at / WINDOW;
            let size = ((window + 1) * WINDOW).min(run.end()) - at;
            let slice = Slice { run: index, at, size };
            match found.last_mut() {
                Some((last, slices)) if *last == window => slices.push(slice),
                _ => found.push((window, vec![slice])),
            }
            at += size;
        }
    }
    found
}

/// Which addresses have been settled, for laying layers from the newest down.
#[derive(Debug, Default)]
pub struct Settled(BTreeMap<u64, u64>);

impl Settled {
    /// Settles `at..end`, and answers what of it was not settled before.
    pub fn settle(&mut self, at: u64, end: u64) -> Vec<(u64, u64)> {
        let mut fresh = Vec::new();
        let (mut from, mut start, mut stop) = (at, at, end);
        let before = self.0.range(..at).next_back().map(|(start, end)| (*start, *end)).filter(|(_, end)| *end >= at);
        let over: Vec<_> =
            before.into_iter().chain(self.0.range(at..=end).map(|(start, end)| (*start, *end))).collect();
        for (old, old_end) in over {
            if old > from {
                fresh.push((from, old.min(end)));
            }
            from = from.max(old_end);
            start = start.min(old);
            stop = stop.max(old_end);
            self.0.remove(&old);
        }
        if from < end {
            fresh.push((from, end));
        }
        if start < stop {
            self.0.insert(start, stop);
        }
        fresh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_settled_is_never_answered_again() {
        // Against a plain table of cells, over many overlapping spans.
        let (mut settled, mut cells, mut seed) = (Settled::default(), [false; 200], 7u64);
        for _ in 0..4000 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let (at, size) = ((seed >> 33) % 190, (seed >> 50) % 10);
            let mut fresh = [false; 200];
            for (from, to) in settled.settle(at, at + size) {
                assert!(from < to);
                (from..to).for_each(|cell| fresh[cell as usize] = true);
            }
            for cell in 0..200u64 {
                let asked = cell >= at && cell < at + size;
                assert_eq!(fresh[cell as usize], asked && !cells[cell as usize], "cell {cell} of {at}+{size}");
                cells[cell as usize] |= asked;
            }
            if cells.iter().filter(|cell| **cell).count() > 180 {
                (settled, cells) = (Settled::default(), [false; 200]);
            }
        }
    }

    #[test]
    fn a_run_over_a_border_is_cut_there() {
        let run = |at, size, zeros| Run { at, size, zeros };
        let runs = [run(WINDOW - 512, 1024, false), run(2 * WINDOW, 4096, true), run(3 * WINDOW, 512, false)];
        let found = windows(&runs);
        assert_eq!(found.iter().map(|(window, _)| *window).collect::<Vec<_>>(), [0, 1, 3]);
        assert!(found[..2].iter().all(|(_, slices)| slices[0].size == 512));
        assert!(in_order(&runs).is_ok());
        assert!(in_order(&[runs[1], runs[0]]).is_err());
        assert!(in_order(&[run(0, 1024, false), run(512, 512, false)]).is_err());
    }
}
