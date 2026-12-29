//! A whole server at one moment: all its machines, and the public ports and host names that lead to them.

use std::collections::BTreeMap;
use std::sync::Mutex;

use anyhow::{Context as _, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::backup::Backup;
use crate::restore::{
    Made, Prepared, READY, Restored, UNFINISHED, Wanted, alone, clear, helper_disk, marks, networks, only, prepare,
    refuse,
};
use crate::store::{Id, Kind, Store};
use crate::virtax::{listed, text, vx};

/// How many machines are prepared at the same time.
const AT_ONCE: usize = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Server {
    pub name: String,
    /// Seconds since 1970.
    pub taken: u64,
    /// The backups that belong together, and the names their contents have.
    pub machines: Vec<(String, Id)>,
    pub outside: Outside,
    /// What was on the server and is not in the backup, and why.
    pub left_out: Vec<(String, String)>,
    /// The backup of the whole server before this one.
    pub before: Option<(String, Id)>,
}

/// What leads to the machines from outside, as virtax's API describes it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Outside {
    pub ports: Vec<Value>,
    pub hosts: Vec<Value>,
    pub certificates: Vec<Value>,
}

impl Outside {
    /// Reads what leads to machines here, and says what else is here that lifeboat does not back up.
    ///
    /// # Errors
    ///
    /// When virtax does not answer.
    pub fn read() -> Result<(Self, Vec<(String, String)>)> {
        let all = |words: &[&str]| -> Result<Vec<Value>> {
            Ok(listed(&vx(&[words, &["list", "--json"]].concat())?).into_iter().cloned().collect())
        };
        let outside = Self { ports: all(&["port"])?, hosts: all(&["host"])?, certificates: all(&["certificate"])? };
        let mut left_out = Vec::new();
        for (words, what) in [
            (&["gateway"][..], "SSH gateways"),
            (&["zone"], "DNS zones"),
            (&["secret", "store"], "stores of secrets"),
            (&["registry-credential"], "registry credentials"),
        ] {
            let found = all(words)?.len();
            if found > 0 {
                left_out.push((format!("{found} {what}"), "lifeboat does not back them up".to_owned()));
            }
        }
        let machines = all(&["machine"])?;
        let used = |disk: &Value| {
            let mut devices = machines.iter().flat_map(|it| it["shape"]["devices"].as_array().into_iter().flatten());
            devices.any(|device| device["disk"] == disk["id"])
        };
        let lifeboats = |disk: &Value| {
            disk["name"].as_str().is_some_and(|name| {
                name == READY || crate::prove::passing(name) || name.starts_with(crate::virtax::PASSING)
            })
        };
        // The disks of points are frozen; they are no machine's loss. Nor are lifeboat's own.
        for disk in all(&["disk"])?.iter().filter(|disk| disk["frozen"] != true && !lifeboats(disk) && !used(disk)) {
            let name = text(disk, "name").or_else(|_| text(disk, "id"))?;
            left_out.push((format!("the disk {name}"), "no machine has it".to_owned()));
        }
        Ok((outside, left_out))
    }
}

impl Server {
    /// Stores which backups belong together. Written last: until then there are only backups of single machines.
    ///
    /// # Errors
    ///
    /// When a backup is not in the store, or it cannot be written.
    pub fn put(
        store: &Store,
        taken: u64,
        backups: &[String],
        outside: Outside,
        left_out: Vec<(String, String)>,
    ) -> Result<Self> {
        let machines = backups.iter().map(|name| Ok((name.clone(), contents(store, Kind::Backup, name)?)));
        let machines = machines.collect::<Result<_>>()?;
        let (before, name) = (store.newest(Kind::Server)?, store.next(Kind::Server, taken)?);
        let server = Self { name, taken, machines, outside, left_out, before };
        store.put(Kind::Server, &server.name, &serde_json::to_vec(&server)?)?;
        Ok(server)
    }

    /// # Errors
    ///
    /// When it is not there, or not as it was written.
    pub fn open(store: &Store, name: &str) -> Result<Self> {
        let server: Self = serde_json::from_slice(&store.get(Kind::Server, name)?)?;
        ensure!(server.name == name, "the server's backup {name} calls itself {}", server.name);
        if let Some((before, id)) = &server.before {
            let same =
                contents(store, Kind::Server, before).with_context(|| format!("{name} follows {before}"))? == *id;
            ensure!(same, "{before} is not the backup of the server that {name} follows");
        }
        Ok(server)
    }

    /// The backups of its machines, each of which must be the very one that was made with it.
    ///
    /// # Errors
    ///
    /// When one is missing or is another.
    pub fn backups(&self, store: &Store) -> Result<Vec<Backup>> {
        let one = |(name, id): &(String, Id)| {
            ensure!(
                contents(store, Kind::Backup, name)? == *id,
                "backup {name} is not the one that belongs to {}",
                self.name
            );
            Backup::open(store, name)
        };
        self.machines.iter().map(one).collect()
    }
}

pub(crate) fn contents(store: &Store, kind: Kind, name: &str) -> Result<Id> {
    Ok(store.name(kind, &store.get(kind, name)?))
}

/// What became of one machine.
pub enum Came {
    Back(Restored),
    /// It was here already, under this id.
    Here(String),
    Not(anyhow::Error),
}

/// What became of the whole server: each machine, and each port and host name.
pub struct Whole {
    pub machines: Vec<(String, Came)>,
    pub outside: Vec<(String, Result<String>)>,
}

/// A machine here that is this one: it has its name and all its addresses. One that does not run is no reason to say that
/// all is well.
fn twin(ours: &Value, here: &Value) -> Option<Came> {
    let addresses = |machine: &Value| {
        let devices = machine["shape"]["devices"].as_array().into_iter().flatten();
        devices.filter_map(|device| device["address"].as_str().map(str::to_owned)).collect::<Vec<_>>()
    };
    let same = |it: &&Value| it["name"] == ours["name"] && addresses(it) == addresses(ours);
    let found = listed(here).into_iter().find(same)?;
    let (id, phase) = (text(found, "id").ok()?, text(found, "phase").ok()?);
    Some(match phase.as_str() {
        "running" | "paused" => Came::Here(id),
        "stopped" if ours["phase"] == "stopped" => Came::Here(id),
        _ => Came::Not(anyhow::anyhow!(
            "a machine of that name is here already and is {phase}: start it with `vx machine start {id}`, or remove it and run this again"
        )),
    })
}

/// Brings a whole server back. A machine that cannot come back does not keep the others from it, and one that is here
/// already is left alone: so this can be run again until all is well.
///
/// # Errors
///
/// When nothing could be begun. What became of each machine is in the answer.
pub fn restore(store: &Store, server: &Server, wanted: &Wanted) -> Result<Whole> {
    ensure!(wanted.name.is_none(), "a whole server comes back under the names it had");
    let backups = server.backups(store)?;
    let _alone = alone()?;
    clear(&wanted.work)?;
    let here = vx(&["machine", "list", "--json"])?;
    let mut made = Made::default();
    // The networks are made one after another: two machines in one network find the same.
    let looked: Vec<_> = backups
        .iter()
        .map(|backup| {
            let mut machine = backup.described.machine.clone();
            if let Some(twin) = twin(&machine, &here) {
                return Err(twin);
            }
            let ready =
                refuse(backup, &here).and_then(|()| networks(&mut machine, &backup.described.networks, &mut made));
            ready.map(|()| machine).map_err(Came::Not)
        })
        .collect();
    let mut helper = Made::default();
    let source = match looked.iter().any(Result::is_ok) {
        true => helper_disk(&wanted.helpers, &mut helper)?,
        false => String::new(),
    };
    let prepared = side_by_side(backups.iter().zip(looked).collect(), |(backup, looked)| {
        looked.and_then(|machine| prepare(store, backup, machine, wanted, &source).map_err(Came::Not))
    });
    drop(helper);
    // They were captured together, so they start one right after another.
    let start = |ready: Prepared| match ready.start() {
        Err(error) => Came::Not(error),
        Ok((restored, mut made)) => {
            made.keep();
            Came::Back(restored)
        }
    };
    let came = prepared.into_iter().map(|one| one.map_or_else(|came| came, start));
    let machines: Vec<_> = backups.iter().map(|backup| backup.machine_name.clone()).zip(came).collect();
    if machines.iter().any(|(_, came)| matches!(came, Came::Back(_))) {
        made.keep();
    }
    let ids = backups.iter().zip(&machines).filter_map(|(backup, (_, came))| match came {
        Came::Back(Restored { id, .. }) | Came::Here(id) => Some((backup.machine.clone(), id.clone())),
        Came::Not(_) => None,
    });
    let ids = ids.collect();
    let names: BTreeMap<_, _> = backups.iter().map(|it| (it.machine.clone(), it.machine_name.clone())).collect();
    Ok(Whole { machines, outside: lead(&server.outside, &ids, &names) })
}

/// Does the same with all of them, a few at a time, and answers in their order.
pub(crate) fn side_by_side<T: Send, U: Send>(all: Vec<T>, does: impl Fn(T) -> U + Sync) -> Vec<U> {
    let (count, queue) = (all.len(), Mutex::new(all.into_iter().enumerate()));
    let done = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(count) {
            scope.spawn(|| {
                loop {
                    let next = queue.lock().expect("no thread breaks with it").next();
                    let Some((index, one)) = next else { return };
                    let one = does(one);
                    done.lock().expect("no thread breaks with it").push((index, one));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("no thread breaks with it");
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, one)| one).collect()
}

const PORT: [&str; 10] = ["address", "from", "id", "labels", "made", "name", "port", "protocol", "range", "tags"];
const HOST: [&str; 13] = [
    "certificate",
    "dns",
    "from",
    "hostname",
    "id",
    "labels",
    "made",
    "mode",
    "name",
    "proxyProtocol",
    "ready",
    "resolves",
    "tags",
];

/// The machine and port a public port or host leads to, as `vx` takes it, with the machine's id here.
fn to(of: &Value, ids: &BTreeMap<String, String>) -> Result<Option<String>> {
    let to = &of["to"];
    if to.is_null() {
        return Ok(None);
    }
    only(to, &["machine", "net", "port"], "where it leads")?;
    let id = ids.get(&text(to, "machine")?).context("the machine it leads to is not here")?;
    let net = to["net"].as_str().map_or_else(String::new, |net| format!(":{net}"));
    Ok(Some(format!("{id}{net}:{}", to["port"])))
}

fn common(of: &Value, ids: &BTreeMap<String, String>) -> Result<Vec<String>> {
    let mut told = Vec::new();
    told.extend(of["name"].as_str().filter(|name| !name.is_empty()).map(|name| format!("--name={name}")));
    told.extend(to(of, ids)?.map(|to| format!("--to={to}")));
    told.extend(marks(of)?);
    Ok(told)
}

fn callers(of: &Value) -> impl Iterator<Item = String> {
    of["from"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|from| format!("--from={from}"))
}

/// What `vx port allocate` is told. The outside address is the new server's own.
fn port(of: &Value, ids: &BTreeMap<String, String>) -> Result<Vec<String>> {
    only(of, &[&PORT[..], &["to"]].concat(), "a public port")?;
    let mut told =
        vec!["port".to_owned(), "allocate".into(), text(of, "range")?, text(of, "protocol")?, "--json".into()];
    told.push(format!("--port={}", of["port"]));
    told.extend(common(of, ids)?);
    told.extend(callers(of));
    Ok(told)
}

/// What `vx host create` is told. Its certificate is issued anew: virtax gives nobody the key of the old one.
fn host(of: &Value, certificates: &[Value], ids: &BTreeMap<String, String>) -> Result<Vec<String>> {
    only(of, &[&HOST[..], &["to", "wakes"]].concat(), "a host")?;
    let mut told = vec!["host".to_owned(), "create".into(), text(of, "hostname")?, "--json".into()];
    told.push(format!("--mode={}", text(of, "mode")?));
    if !of["certificate"].is_null() {
        let source = certificates.iter().find(|it| it["id"] == of["certificate"]).map(|it| &it["source"]);
        let source = source.context("its certificate is not described")?;
        ensure!(source["kind"] == "issuer", "its certificate was brought by you: bring it again, then make the host");
        told.push(format!("--issuer={}", text(source, "issuer")?));
    }
    told.extend(common(of, ids)?);
    Ok(told)
}

fn tell(told: &[String]) -> Result<Value> {
    vx(&told.iter().map(String::as_str).collect::<Vec<_>>())
}

/// Makes the public ports and host names again that led to the machines.
fn lead(
    outside: &Outside,
    ids: &BTreeMap<String, String>,
    names: &BTreeMap<String, String>,
) -> Vec<(String, Result<String>)> {
    let here = |kind: &str| vx(&[kind, "list", "--json"]).unwrap_or_default();
    // Whether it is here already, and leads to the same. One that lost its machine is led to it again.
    let known = |kind: &str, all: &Value, of: &Value, keys: &[&str]| -> Result<bool> {
        let Some(found) = listed(all).into_iter().find(|it| keys.iter().all(|key| it[key] == of[key])) else {
            return Ok(false);
        };
        if let (true, Some(to)) = (found["to"].is_null(), to(of, ids)?) {
            ensure!(found["from"] == of["from"], "it is here already, leads nowhere, and lets in other callers");
            tell(&[kind.to_owned(), "route".into(), text(found, "id")?, format!("--to={to}"), "--json".into()])?;
            return Ok(true);
        }
        let mut same = ids.clone();
        same.extend(ids.values().map(|id| (id.clone(), id.clone())));
        ensure!(to(found, &same).ok() == to(of, ids).ok(), "it is here already and leads elsewhere");
        Ok(true)
    };
    let leads = |of: &Value| {
        let name = of["to"]["machine"].as_str().and_then(|id| names.get(id));
        name.map_or_else(|| "nowhere".to_owned(), |name| format!("{name}:{}", of["to"]["port"]))
    };
    let mut done = Vec::new();
    let (ports, hosts) = (here("port"), here("host"));
    for of in &outside.ports {
        let what = format!("{} port {} to {}", of["protocol"].as_str().unwrap_or_default(), of["port"], leads(of));
        let made = known("port", &ports, of, &["protocol", "port"]).and_then(|here| {
            if here {
                return Ok("here already".to_owned());
            }
            let made = tell(&port(of, ids)?)?;
            Ok(format!("{}:{}", text(&made, "address")?, made["port"]))
        });
        done.push((what, made));
    }
    for of in &outside.hosts {
        let what = format!("{} to {}", of["hostname"].as_str().unwrap_or_default(), leads(of));
        let made = known("host", &hosts, of, &["hostname"]).and_then(|here| {
            if here {
                return Ok("here already".to_owned());
            }
            let made = tell(&host(of, &outside.certificates, ids)?)?;
            let id = text(&made, "id")?;
            if let Err(error) = finish(&id, of) {
                // Open to everyone is worse than not there.
                let _ = crate::virtax::run("vx", &["host", "remove", &id]);
                return Err(error);
            }
            let addresses = made["dns"]["addresses"].as_array().into_iter().flatten().filter_map(Value::as_str);
            let addresses = addresses.collect::<Vec<_>>().join(", ");
            Ok(if addresses.is_empty() { "made".to_owned() } else { format!("point its DNS record to {addresses}") })
        });
        done.push((what, made));
    }
    done
}

/// What a host can only be told once it is there.
fn finish(id: &str, of: &Value) -> Result<()> {
    let from: Vec<_> = callers(of).collect();
    if !from.is_empty() {
        tell(&[vec!["host".to_owned(), "allow".into(), id.to_owned(), "--json".into()], from].concat())?;
    }
    if of["proxyProtocol"] == json!(true) {
        crate::virtax::run("vx", &["host", "proxy-protocol", id, "on"])?;
    }
    Ok(())
}

/// Refuses a machine that a killed restore left: backed up, it would look as if it had come back whole.
///
/// # Errors
///
/// When the machine's name says that it is one.
pub fn sound(name: &str) -> Result<()> {
    if name.ends_with(UNFINISHED) {
        bail!("{name} is left of a restore that was killed, and has not its memory: remove it before you back up");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> BTreeMap<String, String> {
        [("mch_old".to_owned(), "mch_new".to_owned())].into()
    }

    #[test]
    fn a_port_is_told_again_as_it_was_told_with_the_new_machine() {
        let of = json!({"address": "192.0.2.1", "from": ["10.0.0.0/8", "192.0.2.0/24"], "id": "prt_1", "labels": {"a": "b"},
            "made": "x", "name": "front", "port": 30080, "protocol": "tcp", "range": "ports", "tags": ["t"],
            "to": {"machine": "mch_old", "net": "eth0", "port": 80}});
        let expected = [
            "port",
            "allocate",
            "ports",
            "tcp",
            "--json",
            "--port=30080",
            "--name=front",
            "--to=mch_new:eth0:80",
            "--label=a=b",
            "--tag=t",
            "--from=10.0.0.0/8",
            "--from=192.0.2.0/24",
        ];
        assert_eq!(port(&of, &ids()).unwrap(), expected);
        assert!(port(&of, &BTreeMap::new()).is_err(), "it must not lead to nowhere, or to an old id");
        let mut newer = of;
        newer["something"] = json!("new");
        assert!(port(&newer, &ids()).is_err(), "what is not understood is not left out quietly");
    }

    #[test]
    fn a_host_has_a_new_certificate_from_the_same_issuer_or_is_refused() {
        let of = json!({"certificate": "crt_1", "dns": {}, "from": [], "hostname": "a.example.com", "id": "hst_1",
            "labels": {}, "made": "x", "mode": "http", "name": "a", "ready": true, "resolves": true, "tags": [],
            "to": {"machine": "mch_old", "port": 80}, "wakes": false});
        let from = |source: Value| host(&of, &[json!({"id": "crt_1", "source": source})], &ids());
        let told = from(json!({"kind": "issuer", "issuer": "le"})).unwrap();
        assert_eq!(told[2..], ["a.example.com", "--json", "--mode=http", "--issuer=le", "--name=a", "--to=mch_new:80"]);
        assert!(from(json!({"kind": "given"})).is_err());
        assert!(host(&of, &[], &ids()).is_err());
    }

    #[test]
    fn a_machine_is_known_again_by_its_name_and_addresses() {
        let machine = |id: &str, name: &str, address: &str| json!({"id": id, "name": name, "phase": "running", "shape": {"devices": [{"kind": "block"}, {"kind": "net", "address": address}]}});
        let mut here = json!({"machines": [machine("m1", "db", "10.0.0.1"), machine("m2", "app", "10.0.0.2")]});
        let found = |here: &Value| twin(&machine("old", "app", "10.0.0.2"), here).unwrap();
        assert!(matches!(found(&here), Came::Here(id) if id == "m2"));
        for machine in here["machines"].as_array_mut().unwrap() {
            machine["phase"] = "stopped".into();
        }
        assert!(matches!(found(&here), Came::Not(why) if why.to_string().contains("is stopped")));
        assert!(twin(&machine("old", "app", "10.0.0.1"), &here).is_none());
        assert!(twin(&machine("old", "web", "10.0.0.2"), &here).is_none());
    }

    #[test]
    fn many_are_done_a_few_at_a_time_and_answered_in_order() {
        let most = Mutex::new((0, 0));
        let done = side_by_side((0..20).collect(), |one: u64| {
            {
                let mut now = most.lock().unwrap();
                now.0 += 1;
                now.1 = now.1.max(now.0);
            }
            std::thread::sleep(std::time::Duration::from_millis(one % 3));
            most.lock().unwrap().0 -= 1;
            one * 2
        });
        assert_eq!(done, (0..20).map(|one| one * 2).collect::<Vec<_>>());
        assert!(most.lock().unwrap().1 <= AT_ONCE);
        assert!(side_by_side(Vec::<u64>::new(), |one| one).is_empty());
    }
}
