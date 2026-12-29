//! What must never happen: a restore that is wrong and says nothing.

mod common;

use std::fs;
use std::path::Path;
use std::time::Duration;

use common::{Dice, Machine, Place, SEGMENT};
use lifeboat::backup::check;
use lifeboat::prove::{Proof, Shown};
use lifeboat::server::{Outside, Server};
use lifeboat::store::{Kind, Store, make_key};

fn kind(object: &Path, place: &Place) -> String {
    object.strip_prefix(place.folder()).unwrap().iter().next().unwrap().to_str().unwrap().to_owned()
}

#[test]
fn a_machine_comes_back_to_the_byte() {
    for seed in 0..12 {
        let (place, machine) = (Place::new(), Machine::new(seed));
        let (backup, _) = place.back_up(&machine, 1).unwrap();
        assert!(machine.is_in(&place.restored(&backup.name).unwrap()), "seed {seed}");
        check(&place.store(), &[backup.name]).unwrap();
    }
}

#[test]
fn a_machine_that_was_switched_off_has_its_disks_and_no_other_may_lack_its_memory() {
    let (place, machine) = (Place::new(), Machine::new(4));
    let off = |phase: &str, memory: bool| {
        let mut wanted = machine.wanted();
        wanted.described.machine = serde_json::json!({"phase": phase});
        wanted.point_id = None;
        if !memory {
            wanted.memory = (0, Vec::new());
        }
        lifeboat::backup::take(&place.store(), &place.pool(&machine), wanted, 1)
    };
    let (backup, _) = off("stopped", false).unwrap();
    assert!(backup.off());
    let folder = place.restored(&backup.name).unwrap();
    assert!(fs::read(folder.join("disk-boot")).unwrap() == machine.disk);
    assert!(!folder.join("memory").exists() && !folder.join("state").exists());
    check(&place.store(), &[backup.name]).unwrap();
    assert!(off("running", false).is_err(), "it ran, and its memory is missing");
    assert!(off("stopped", true).is_err(), "half of what a running machine has");
}

#[test]
fn a_later_backup_sends_only_what_is_new_and_both_come_back() {
    let (place, mut machine) = (Place::new(), Machine::new(1));
    let (first, sent) = place.back_up(&machine, 1).unwrap();
    assert_eq!((sent.had, sent.layers), (0, 6));
    let old = place.restored(&first.name).unwrap();
    assert!(machine.is_in(&old));
    machine.layers();
    machine.capture();
    let (second, sent) = place.back_up(&machine, 2).unwrap();
    assert_eq!((sent.had, sent.layers), (6, 8), "only the two new layers are read");
    assert!(machine.is_in(&place.restored(&second.name).unwrap()));
    assert!(!machine.is_in(&place.restored(&first.name).unwrap()), "the first is still the first");
    assert_eq!(second.before.unwrap().0, first.name);
}

#[test]
fn layers_in_another_order_are_another_machine() {
    // Shows that the test above would see a wrong order.
    let (place, mut machine) = (Place::new(), Machine::new(3));
    machine.memory_layers.reverse();
    machine.disk_layers.reverse();
    let (backup, _) = place.back_up(&machine, 1).unwrap();
    assert!(!machine.is_in(&place.restored(&backup.name).unwrap()));
}

/// Each object is exchanged for six others here, and for every other one in the slow test below.
#[test]
fn nothing_in_the_store_can_be_changed_unnoticed() {
    change_everything(6);
}

#[test]
#[ignore = "takes minutes: cargo test --release -- --ignored"]
fn nothing_in_the_store_can_be_exchanged_unnoticed_for_anything_else() {
    change_everything(usize::MAX);
}

/// Changes one object of the store at a time, in every way listed, and looks at what is said.
fn change_everything(exchanges: usize) {
    let (place, mut machine) = (Place::new(), Machine::new(5));
    let (first, _) = place.back_up(&machine, 1).unwrap();
    let before = {
        let copy = place.restored(&first.name).unwrap();
        assert!(machine.is_in(&copy));
        machine.memory.clone()
    };
    machine.layers();
    machine.capture();
    let (second, _) = place.back_up(&machine, 2).unwrap();
    assert_ne!(before, machine.memory);
    let names = [first.name.clone(), second.name.clone()];
    check(&place.store(), &names).unwrap();
    let (objects, mut dice, mut tried) = (place.objects(), Dice(9), 0);
    for object in &objects {
        let sound = fs::read(object).unwrap();
        let mut changes: Vec<(String, Option<Vec<u8>>)> = vec![
            ("removed".into(), None),
            ("emptied".into(), Some(Vec::new())),
            ("cut in half".into(), Some(sound[..sound.len() / 2].to_vec())),
            ("cut by one".into(), Some(sound[..sound.len() - 1].to_vec())),
            ("one longer".into(), Some([sound.as_slice(), &[0]].concat())),
        ];
        for at in [0, 4, 28, sound.len() - 1, dice.roll(sound.len() as u64) as usize] {
            let mut flipped = sound.clone();
            flipped[at] ^= 1 << dice.roll(8);
            changes.push((format!("a bit flipped at {at}"), Some(flipped)));
        }
        let mut others: Vec<_> = objects.iter().filter(|other| *other != object).collect();
        while others.len() > exchanges {
            others.swap_remove(dice.roll(others.len() as u64) as usize);
        }
        for other in others {
            changes.push((format!("exchanged for {}", other.display()), Some(fs::read(other).unwrap())));
        }
        for (how, changed) in changes {
            match changed {
                None => fs::remove_file(object).unwrap(),
                Some(bytes) => fs::write(object, bytes).unwrap(),
            }
            tried += 1;
            let said = check(&place.store(), &names);
            if kind(object, &place) == "known" {
                // Only a shortcut for the next backup: no backup needs it.
                assert!(said.is_ok(), "{} {how}: {said:?}", object.display());
            } else {
                assert!(said.is_err(), "{} {how}: nobody noticed", object.display());
            }
        }
        fs::write(object, sound).unwrap();
    }
    check(&place.store(), &names).unwrap();
    println!("{tried} changes to {} objects", objects.len());
}

#[test]
fn a_restore_from_a_changed_store_is_right_or_refused_and_leaves_nothing_half_done() {
    let (place, machine) = (Place::new(), Machine::new(6));
    let (backup, _) = place.back_up(&machine, 1).unwrap();
    let (mut refused, mut dice) = (0, Dice(2));
    for object in place.objects() {
        let sound = fs::read(&object).unwrap();
        let mut flipped = sound.clone();
        flipped[dice.roll(sound.len() as u64) as usize] ^= 1;
        fs::write(&object, flipped).unwrap();
        match place.restored(&backup.name) {
            // A shortcut, or a piece that later layers hide wholly.
            Ok(folder) => assert!(machine.is_in(&folder), "{}", object.display()),
            Err(_) => refused += 1,
        }
        fs::write(&object, sound).unwrap();
    }
    assert!(refused > 5);
    let left =
        fs::read_dir(place.dir.path()).unwrap().filter_map(|entry| entry.unwrap().file_name().into_string().ok());
    assert_eq!(left.filter(|name| name.contains(".part-")).count(), 0);
}

#[test]
fn a_spoilt_shortcut_only_costs_time() {
    let (place, machine) = (Place::new(), Machine::new(7));
    place.back_up(&machine, 1).unwrap();
    for object in place.objects().into_iter().filter(|object| kind(object, &place) == "known") {
        fs::write(object, b"nonsense").unwrap();
    }
    let (second, sent) = place.back_up(&machine, 2).unwrap();
    assert_eq!(sent.had, 0);
    assert!(machine.is_in(&place.restored(&second.name).unwrap()));
}

#[test]
fn a_piece_that_went_missing_is_sent_again() {
    let (place, machine) = (Place::new(), Machine::new(8));
    place.back_up(&machine, 1).unwrap();
    for object in place.objects().into_iter().filter(|object| kind(object, &place) == "pieces").step_by(2) {
        fs::remove_file(object).unwrap();
    }
    let (second, _) = place.back_up(&machine, 2).unwrap();
    assert!(machine.is_in(&place.restored(&second.name).unwrap()));
}

/// Damages the pool all over. A backup must then fail, or be right: virtax's own checksums decide.
#[test]
fn damage_in_the_pool_is_never_backed_up() {
    let quarters: Vec<_> = (0..4).map(|quarter| std::thread::spawn(move || damage(quarter))).collect();
    let (refused, harmless) = quarters
        .into_iter()
        .map(|quarter| quarter.join().unwrap())
        .fold((0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1));
    println!("{refused} refused, {harmless} did not touch the machine");
    assert!(refused > 120 && harmless > 0);
}

fn damage(quarter: u64) -> (u32, u32) {
    let mut machine = Machine::new(11);
    let sound = machine.pool.0.clone();
    let (mut refused, mut harmless, mut dice) = (0, 0, Dice(4 + quarter));
    for round in 0..60u64 {
        let size = sound.len() as u64;
        let (segments, one) = (size / SEGMENT, dice.roll(size / SEGMENT));
        let two = (one + 1 + dice.roll(segments - 1)) % segments;
        let of = |index: u64| (index * SEGMENT) as usize..((index + 1) * SEGMENT) as usize;
        machine.pool.0.clone_from(&sound);
        match round % 6 {
            0..=2 => {
                // Mostly where something lies: near the beginning of a segment.
                let at = of(one).start + dice.roll(if round % 2 == 0 { 9000 } else { SEGMENT }) as usize;
                machine.pool.0[at] ^= 1 << dice.roll(8);
            }
            3 => machine.pool.0[of(one)].fill(0),
            4 => machine.pool.0.copy_within(of(two), of(one).start),
            _ => {
                let (a, b) = (sound[of(one)].to_vec(), sound[of(two)].to_vec());
                machine.pool.0[of(one)].copy_from_slice(&b);
                machine.pool.0[of(two)].copy_from_slice(&a);
            }
        }
        // A new store each time: one that has the sound layers already would not read the damaged ones again.
        let place = Place::new();
        match place.back_up(&machine, 1) {
            Err(_) => refused += 1,
            Ok((backup, _)) => {
                harmless += 1;
                assert!(machine.is_in(&place.restored(&backup.name).unwrap()), "round {round} was backed up wrong");
            }
        }
    }
    (refused, harmless)
}

#[test]
fn pieces_of_a_log_that_were_given_back_change_nothing() {
    let (place, mut machine) = (Place::new(), Machine::new(9));
    let layers: Vec<_> = machine.wanted().disks.into_iter().flat_map(|(_, _, layers)| layers).collect();
    assert!(!layers.is_empty());
    for (index, layer) in layers.iter().enumerate() {
        // An old piece of the log, as virtax leaves it, and old checkpoints, of which there may be two alike.
        machine.pool.segment(layer, 1, 1000 + index as u32, &[0xA5; 9000]);
        machine.pool.segment(layer, 5, 0, &[0x5A; 9000]);
        machine.pool.segment(layer, 5, 0, &[0x3C; 9000]);
    }
    let (backup, _) = place.back_up(&machine, 1).unwrap();
    assert!(machine.is_in(&place.restored(&backup.name).unwrap()));
}

#[test]
fn a_segment_that_is_there_twice_is_refused() {
    let mut machine = Machine::new(12);
    let at = machine.pool.0.len() as u64;
    let mut again = machine.pool.0[..SEGMENT as usize].to_vec();
    // A copy that says it belongs where it lies.
    again[24..32].copy_from_slice(&at.to_le_bytes());
    let sum = crc32c::crc32c(&again[..4092]);
    again[4092..4096].copy_from_slice(&sum.to_le_bytes());
    machine.pool.0.extend(again);
    let error = Place::new().back_up(&machine, 1).unwrap_err();
    assert!(format!("{error:#}").contains("2 times"), "{error:#}");
}

#[test]
fn another_key_opens_nothing_and_no_key_is_written_over() {
    let place = Place::new();
    let other = place.dir.path().join("other");
    make_key(&other).unwrap();
    assert!(Store::open(&place.folder(), &other).is_err());
    assert!(make_key(&other).is_err());
    assert!(Store::make(&place.folder(), &place.key()).is_err(), "a store that is in use is not made anew");
}

#[test]
fn what_is_laid_out_is_for_its_owner_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let (place, machine) = (Place::new(), Machine::new(13));
    let (backup, _) = place.back_up(&machine, 1).unwrap();
    let mode = fs::metadata(place.restored(&backup.name).unwrap()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn only_one_writes_at_a_time() {
    let place = Place::new();
    let first = Store::open_alone(&place.folder(), &place.key()).unwrap();
    assert!(Store::open_alone(&place.folder(), &place.key()).is_err());
    drop(first);
    assert!(Store::open_alone(&place.folder(), &place.key()).is_ok());
}

#[test]
fn the_store_says_nothing_of_what_is_in_it() {
    let place = Place::new();
    let secret = b"order 4711 paid by a customer who trusts us";
    let id = place.store().name(Kind::Piece, secret);
    place.store().put(Kind::Piece, id.as_str(), secret).unwrap();
    let object = &place.objects()[0];
    let sealed = fs::read(object).unwrap();
    assert!(!sealed.windows(8).any(|part| secret.windows(8).any(|known| known == part)));
    assert_ne!(id.as_str(), blake3::hash(secret).to_hex().as_str(), "the name would tell who knows the contents");
    place.store().put(Kind::Piece, id.as_str(), secret).unwrap();
    assert_ne!(fs::read(object).unwrap(), sealed, "each sealing has its own nonce");
}

/// Two backups of a whole server with two machines each, and the names of the servers' backups.
fn two_servers(place: &Place) -> [Server; 2] {
    let one = |seed: u64, taken: u64| {
        let backups: Vec<_> =
            (0..2).map(|other| place.back_up(&Machine::new(seed + other), taken).unwrap().0.name).collect();
        let outside = Outside { ports: vec![serde_json::json!({"port": 30080})], ..Outside::default() };
        Server::put(&place.store(), taken, &backups, outside, vec![("x".into(), "y".into())]).unwrap()
    };
    [one(20, 1), one(30, 2)]
}

#[test]
fn a_whole_server_is_made_of_the_very_backups_taken_with_it() {
    let place = Place::new();
    let [first, second] = two_servers(&place);
    assert_eq!(second.before.as_ref().unwrap().0, first.name);
    for server in [&first, &second] {
        let read = Server::open(&place.store(), &server.name).unwrap();
        let names: Vec<_> = read.backups(&place.store()).unwrap().into_iter().map(|backup| backup.name).collect();
        assert_eq!(names, server.machines.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>());
        assert_eq!(read.outside.ports, server.outside.ports);
        assert_eq!(read.left_out, server.left_out);
    }
    // Four backups in two seconds, and each comes after the one before it.
    let all = place.store().backups().unwrap();
    assert_eq!(all.len(), 4);
    check(&place.store(), &all).unwrap();
}

#[test]
fn a_whole_server_cannot_be_changed_unnoticed() {
    let place = Place::new();
    let [_, server] = two_servers(&place);
    let read = || Server::open(&place.store(), &server.name).and_then(|it| it.backups(&place.store())).map(|_| ());
    let objects = place.objects();
    let objects: Vec<_> =
        objects.iter().filter(|it| ["servers", "backups"].contains(&kind(it, &place).as_str())).collect();
    assert_eq!(objects.len(), 6);
    read().unwrap();
    // The other server's backups are not this one's: only the record that this one follows is.
    let needed = |object: &Path| {
        let name = object.file_name().unwrap().to_str().unwrap();
        kind(object, &place) == "servers" || server.machines.iter().any(|(backup, _)| backup == name)
    };
    for object in objects.iter().filter(|object| needed(object)) {
        let sound = fs::read(object).unwrap();
        let mut changes = vec![None, Some(Vec::new()), Some(sound[..sound.len() - 1].to_vec())];
        for at in [0, 4, 28, sound.len() / 2, sound.len() - 1] {
            let mut flipped = sound.clone();
            flipped[at] ^= 1;
            changes.push(Some(flipped));
        }
        changes.extend(objects.iter().filter(|other| other != &object).map(|other| Some(fs::read(other).unwrap())));
        for changed in changes {
            match changed {
                None => fs::remove_file(object).unwrap(),
                Some(bytes) => fs::write(object, bytes).unwrap(),
            }
            assert!(read().is_err(), "{}: nobody noticed", object.display());
        }
        fs::write(object, sound).unwrap();
    }
    read().unwrap();
}

#[test]
fn a_proof_is_only_believed_of_the_backup_it_was_made_of() {
    let place = Place::new();
    let servers = two_servers(&place);
    let shown = |trouble: Option<&str>| {
        vec![Shown { machine: "db".into(), checked: true, off: false, trouble: trouble.map(str::to_owned) }]
    };
    let store = place.store();
    let put = |server: &Server, trouble| {
        Proof::put(&store, Kind::Server, &server.name, shown(trouble), Duration::from_secs(1), "x".into()).unwrap()
    };
    let read = |server: &Server| Proof::read(&store, Kind::Server, &server.name);
    assert!(read(&servers[0]).unwrap().is_none(), "nobody started it yet");
    put(&servers[0], None);
    assert!(read(&servers[0]).unwrap().unwrap().good());
    put(&servers[1], Some("it did not answer"));
    let bad = read(&servers[1]).unwrap().unwrap();
    assert!(!bad.good() && bad.troubles().contains("it did not answer"));

    let objects: Vec<_> = place.objects().into_iter().filter(|it| kind(it, &place) == "proofs").collect();
    let of = |server: &Server| objects.iter().find(|it| it.ends_with(&server.name)).unwrap();
    let (good, bad) = (of(&servers[0]), of(&servers[1]));
    let sound = fs::read(bad).unwrap();
    // The good proof of another backup does not make this one good.
    fs::copy(good, bad).unwrap();
    assert!(read(&servers[1]).is_err());
    for at in [0, 4, 28, sound.len() / 2, sound.len() - 1] {
        let mut flipped = sound.clone();
        flipped[at] ^= 1;
        fs::write(bad, flipped).unwrap();
        assert!(read(&servers[1]).is_err(), "nobody noticed byte {at}");
    }
    fs::remove_file(bad).unwrap();
    assert!(read(&servers[1]).unwrap().is_none(), "without its proof a backup counts as never started");
}
