//! Off-site backup for virtax.
//!
//! [`pool`] reads frozen pieces straight from virtax's storage pool and checks every byte it takes. [`store`] keeps them
//! encrypted somewhere else, in a folder or a [`bucket`]. [`backup`] ties a machine's memory, disks and processor state together as one backup, and
//! lays them out again. [`virtax`] asks virtax what belongs to a machine, and in which order.
//! [`restore`] makes a backup a running machine again, in this or another cluster: [`handover`] gives it the memory and
//! state it had, through [`region`]. [`prove`] does so with a copy that is cut off from everything, and removes it again.

pub mod backup;
pub mod bucket;
pub mod format;
pub mod handover;
pub mod mcp;
pub mod part;
pub mod pool;
pub mod prove;
pub mod region;
pub mod restore;
pub mod server;
pub mod store;
pub mod virtax;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

fn stop() -> &'static Arc<AtomicBool> {
    static STOP: OnceLock<Arc<AtomicBool>> = OnceLock::new();
    STOP.get_or_init(Arc::default)
}

/// From now on Ctrl-C and a request to end stop the work in an orderly way: what was made is removed first.
///
/// # Errors
///
/// When the system does not allow it.
pub fn end_in_order() -> anyhow::Result<()> {
    for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM, signal_hook::consts::SIGHUP] {
        signal_hook::flag::register(signal, stop().clone())?;
    }
    Ok(())
}

/// Whether somebody asked this to end.
#[must_use]
pub fn stopped() -> bool {
    stop().load(Ordering::Relaxed)
}

/// An error once somebody asked this to end.
pub(crate) fn go_on() -> anyhow::Result<()> {
    anyhow::ensure!(!stopped(), "stopped before the end; what was made is removed");
    Ok(())
}
