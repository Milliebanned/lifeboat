//! Starts a backup beside the machines it was made of, to see whether it would come back, and removes it again.
//!
//! The copies are made exactly as a restore makes machines, but in networks of their own, at other addresses, with
//! nothing allowed out, and no public port leads to them. What became of them is kept in the store with the backup.

use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::backup::Backup;
use crate::restore::{
    Made, PROOF, Restored, Wanted, alone, clear, helper_disk, hindered, inside, networks, phase, prepare,
};
use crate::server::{contents, side_by_side};
use crate::store::{Id, Kind, Store};
use crate::virtax::run;

/// The label in which a machine's owner says what must succeed in a copy of it.
pub const CHECK: &str = "lifeboat.check";
/// How long a copy may take until its owner's check succeeds: its programs may first have to find each other again.
const PATIENCE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Proof {
    /// The backup, of a machine or of the whole server, and the name its contents have.
    pub of: String,
    contents: Id,
    /// Seconds since 1970.
    pub when: u64,
    pub seconds: f64,
    /// The version of virtax the copies ran on.
    pub on: String,
    pub machines: Vec<Shown>,
}

/// What one machine's copy did.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shown {
    pub machine: String,
    /// Whether its owner's own check was run in it.
    pub checked: bool,
    /// Whether it was switched off: its copy was made with all its disks, and not started.
    #[serde(default)]
    pub off: bool,
    pub trouble: Option<String>,
}

impl Proof {
    #[must_use]
    pub fn good(&self) -> bool {
        !self.machines.is_empty() && self.machines.iter().all(|one| one.trouble.is_none())
    }

    /// Everything that went wrong, in one line.
    #[must_use]
    pub fn troubles(&self) -> String {
        let all = self.machines.iter().filter_map(|one| Some(format!("{}: {}", one.machine, one.trouble.as_ref()?)));
        all.collect::<Vec<_>>().join("; ").split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Keeps what was seen of a backup, in place of what was kept of it before.
    ///
    /// # Errors
    ///
    /// When the backup is not in the store, or it cannot be written.
    pub fn put(store: &Store, kind: Kind, of: &str, machines: Vec<Shown>, took: Duration, on: String) -> Result<Self> {
        let when = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_secs();
        let contents = contents(store, kind, of)?;
        let proof = Self { of: of.to_owned(), contents, when, seconds: took.as_secs_f64(), on, machines };
        store.put(Kind::Proof, of, &serde_json::to_vec(&proof)?)?;
        Ok(proof)
    }

    /// What was seen of a backup; none when it was never started.
    ///
    /// # Errors
    ///
    /// When it is damaged, or was seen of another backup.
    pub fn read(store: &Store, kind: Kind, of: &str) -> Result<Option<Self>> {
        if store.size(Kind::Proof, of)?.is_none() {
            return Ok(None);
        }
        let proof: Self = serde_json::from_slice(&store.get(Kind::Proof, of)?)?;
        ensure!(
            proof.of == of && proof.contents == contents(store, kind, of)?,
            "the proof of {of} is of another backup"
        );
        Ok(Some(proof))
    }
}

/// Whether a thing of this name is a copy made for a proof, or a restore's helper: not the owner's, and never backed up.
#[must_use]
pub fn passing(name: &str) -> bool {
    [PROOF, crate::restore::HELPER].iter().any(|beginning| {
        name.strip_prefix(beginning).is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_digit()))
    })
}

/// The same machine with nothing by which it could be taken for the real one, or reach what the real one reaches.
fn disguised(backup: &Backup) -> Backup {
    let called = format!("{PROOF}{}", std::process::id());
    let mut copy = backup.clone();
    let described = &mut copy.described;
    let plain = |it: &mut Value| {
        it["labels"] = json!({});
        it["tags"] = json!([]);
    };
    plain(&mut described.machine);
    // Whoever paused the real one did not mean its copy, which is to show that it runs.
    if described.machine["phase"] == "paused" {
        described.machine["phase"] = json!("running");
    }
    for device in described.machine["shape"]["devices"].as_array_mut().into_iter().flatten() {
        if device["kind"] == "net" {
            device["egress"] = json!(false);
            device["address"] = Value::Null;
        }
    }
    for disk in &mut described.disks {
        plain(disk);
        disk["name"] = json!(called);
    }
    for network in &mut described.networks {
        plain(network);
        network["name"] = json!(format!("{called}-{}", network["id"].as_str().unwrap_or_default()));
        network["range"] = Value::Null;
    }
    copy
}

/// Starts copies of all these machines together, looks at them, and removes them.
///
/// # Errors
///
/// When it could not be tried. What went wrong with a copy is in the answer.
pub fn prove(
    store: &Store,
    kind: Kind,
    of: &str,
    backups: &[Backup],
    work: &Path,
    helpers: &[String],
) -> Result<Proof> {
    let since = Instant::now();
    let _alone = alone()?;
    clear(work)?;
    let copies: Vec<_> = backups.iter().map(disguised).collect();
    // Dropped in the opposite order: the networks last.
    let mut made = Made::default();
    let looked = copies.iter().map(|copy| {
        if let Some(why) = hindered(copy) {
            bail!("{why}");
        }
        let mut machine = copy.described.machine.clone();
        networks(&mut machine, &copy.described.networks, &mut made)?;
        Ok(machine)
    });
    let looked: Vec<Result<Value>> = looked.collect();
    let mut helper = Made::default();
    let source = helper_disk(helpers, &mut helper)?;
    let prepared = side_by_side(copies.iter().zip(looked).collect(), |(copy, machine)| {
        let name = Some(format!("{PROOF}{}-{}", std::process::id(), copy.machine_name));
        prepare(
            store,
            copy,
            machine?,
            &Wanted { name, work: work.to_owned(), helpers: Vec::new(), or_fresh: false },
            &source,
        )
    });
    drop(helper);
    let running: Vec<Result<(Restored, Made)>> = prepared.into_iter().map(|one| one?.start()).collect();
    crate::go_on()?;
    let look = |(backup, copy): (&Backup, &Result<(Restored, Made)>)| {
        let check = backup.described.machine["labels"][CHECK].as_str();
        let seen = match copy {
            Ok((copy, _)) => goes_on(copy, check),
            Err(error) => Err(anyhow!("{error:#}")),
        };
        let trouble = seen.err().map(|error| format!("{error:#}"));
        Shown {
            machine: backup.machine_name.clone(),
            checked: check.is_some() && copy.is_ok() && !backup.off(),
            off: backup.off(),
            trouble,
        }
    };
    let shown = side_by_side(backups.iter().zip(&running).collect(), look);
    drop(running);
    drop(made);
    // Whoever ends lifeboat now has not shown that the backup is bad.
    crate::go_on()?;
    Proof::put(store, kind, of, shown, since.elapsed(), run("vx", &["version"])?.trim().to_owned())
}

fn goes_on(copy: &Restored, check: Option<&str>) -> Result<()> {
    if copy.off {
        // Its disks were written and read back. Its owner switched it off, so nothing in it is run.
        return Ok(());
    }
    ensure!(!copy.anew, "it started anew, without the memory it had");
    let until = Instant::now() + PATIENCE;
    while let Some(check) = check {
        crate::go_on()?;
        // Its own limit, so that a check that hangs does not hold everything up.
        match inside(&copy.id, 10, check, |_| Ok(())) {
            Ok(_) => break,
            Err(error) if Instant::now() > until => {
                return Err(error)
                    .with_context(|| format!("its owner's check did not succeed within {} s", PATIENCE.as_secs()));
            }
            Err(_) => sleep(Duration::from_millis(500)),
        }
    }
    let phase = phase(&copy.id)?;
    ensure!(phase == "running", "it ran, and then virtax called it {phase}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lifeboats_own_machines_are_passing() {
        assert!(passing("lifeboat-proof-12-db") && passing("lifeboat-helper-12"));
        for name in
            ["db", "lifeboat", "lifeboat-proof", "lifeboat-proof-", "lifeboat-proof-reading", "my-lifeboat-proof-12"]
        {
            assert!(!passing(name), "{name} is somebody's own, and must be backed up");
        }
    }
}
