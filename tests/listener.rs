//! virtax ends the process that listens at a monitor's socket. While a restore stands there, that must end the monitor, and
//! never the restore.
#![cfg(target_os = "linux")]

use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use lifeboat::handover::listen_apart;
use rustix::net::sockopt::socket_peercred;
use rustix::process::{Pid, Signal, kill_process};

/// A process in place of a monitor, the socket this answers at for it, and the process that listens there.
fn scene(folder: &Path, worker: &str) -> (Child, UnixListener, Child, Pid) {
    let monitor = Command::new("sleep").arg("60").spawn().unwrap();
    let front = UnixListener::bind(folder.join("front")).unwrap();
    let stand = listen_apart(Path::new(env!("CARGO_BIN_EXE_lifeboat")), &front, monitor.id() as i32, worker).unwrap();
    let named = socket_peercred(&UnixStream::connect(folder.join("front")).unwrap()).unwrap().pid;
    assert_eq!(named.as_raw_nonzero().get() as u32, stand.id(), "the socket names the process apart, and not this one");
    (monitor, front, stand, named)
}

fn ends(child: &mut Child, within: Duration) -> bool {
    let until = Instant::now() + within;
    while Instant::now() < until {
        if child.try_wait().unwrap().is_some() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

#[test]
fn virtax_ends_the_monitor_and_not_the_restore() {
    let folder = tempfile::tempdir().unwrap();
    let me = std::fs::read_to_string("/proc/self/comm").unwrap();
    let (mut monitor, front, mut stand, named) = scene(folder.path(), me.trim_end());
    // The one who answers there is still this process.
    front.accept().unwrap();
    kill_process(named, Signal::TERM).unwrap();
    assert!(ends(&mut monitor, Duration::from_secs(3)), "the monitor was ended");
    assert!(ends(&mut stand, Duration::from_secs(3)), "and the process that listened for it");
}

#[test]
fn anybody_else_who_ends_it_leaves_the_monitor_alone() {
    let folder = tempfile::tempdir().unwrap();
    let (mut monitor, _front, mut stand, named) = scene(folder.path(), "virtax-worker");
    kill_process(named, Signal::TERM).unwrap();
    assert!(!ends(&mut monitor, Duration::from_millis(300)), "a monitor may run a machine by now");
    let _ = (stand.kill(), stand.wait(), monitor.kill(), monitor.wait());
}
