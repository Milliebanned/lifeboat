//! Lets an AI agent use lifeboat, over the Model Context Protocol: one JSON message on each line of standard input and
//! output.
//!
//! Each tool runs lifeboat's own command, so an agent can do what a person at the shell can, less what is held back here.
//! No tool deletes anything, none tells the key, and restoring has to be allowed by whoever starts this.

use std::io::{BufRead, Write};
use std::process::{Command, Stdio};

use anyhow::{Result, ensure};
use serde_json::{Value, json};

/// The versions of the protocol whose messages are the same for what is done here.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const TOLD: &str = "Lifeboat backs up every machine of a virtax server, memory and disks, and those that are switched off with their disks, to a store away from it. \
Use `list` first: it says which backups there are, when each was taken, and whether it was proved. What happened after a backup was taken is not in it. `backup` makes a new one and pauses the \
machines for a fraction of a second. `prove` starts a cut-off copy of a backup and removes it again: it is the only way to \
know that a backup works. `verify` reads a backup back and finds what is missing or was changed. When a server was lost, `restore` the newest \
backup of the whole server, also when it was never proved: `restore` checks all of it before it makes anything, and an older \
one loses more. Take an older one only when the newest is refused or `NOT GOOD`, and say what that costs. Report what the \
tools say as it is, and say when the restored backup was taken: all that happened since is lost. `NOT GOOD`, `NOT RESTORED` and `STARTED FRESH` always have to be told to the person. Nothing here deletes \
anything, and nothing here can read the key.";

/// A name of a machine or a backup, and nothing the command could take for an option.
fn name(of: &Value, key: &str) -> Result<Option<String>> {
    match &of[key] {
        Value::Null => Ok(None),
        Value::String(name) => {
            let plain = name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte));
            ensure!(!name.is_empty() && name.len() <= 128 && plain && !name.starts_with('-'), "{key} is no name");
            Ok(Some(name.clone()))
        }
        _ => anyhow::bail!("{key} must be a text"),
    }
}

/// What lifeboat is told for a tool.
fn command(tool: &str, with: &Value, restores: bool) -> Result<Vec<String>> {
    let known: &[&str] = match tool {
        "list" => &[],
        "backup" => &["machine"],
        "prove" | "verify" => &["backup"],
        "restore" if restores => &["backup", "name", "or_fresh"],
        "restore" => {
            anyhow::bail!("restoring is not allowed here: it is when lifeboat mcp is started with --allow-restore")
        }
        _ => anyhow::bail!("there is no tool {tool}"),
    };
    if let Some(strange) = with.as_object().and_then(|with| with.keys().find(|key| !known.contains(&key.as_str()))) {
        anyhow::bail!("{tool} does not know {strange}");
    }
    let mut told = vec![tool.to_owned()];
    if tool == "restore" {
        told.extend(name(with, "name")?.map(|name| format!("--name={name}")));
        match &with["or_fresh"] {
            Value::Null | Value::Bool(false) => {}
            Value::Bool(true) => told.push("--or-fresh".into()),
            _ => anyhow::bail!("or_fresh must be true or false"),
        }
    }
    told.extend(name(with, if tool == "backup" { "machine" } else { "backup" })?);
    Ok(told)
}

fn tools(restores: bool) -> Value {
    let text = |what: &str| json!({"type": "string", "description": what});
    let tool = |name: &str, title: &str, what: &str, with: Value, reads: bool| {
        json!({"name": name, "description": what,
            "inputSchema": {"type": "object", "properties": with, "additionalProperties": false},
            "annotations": {"title": title, "readOnlyHint": reads, "destructiveHint": false, "openWorldHint": false}})
    };
    let mut all = vec![
        tool(
            "list",
            "List backups",
            "All backups in the store, the oldest first, and whether each backup of the whole \
            server was proved to come back.",
            json!({}),
            true,
        ),
        tool(
            "backup",
            "Back up now",
            "Back up every machine of this server, those that run at one moment, or only one. Those that \
            run are paused together for a fraction of a second; one alone is not paused.",
            json!({"machine": text("Only this machine: its name or id. Leave it out for the whole server.")}),
            false,
        ),
        tool(
            "prove",
            "Prove a backup",
            "Start a copy of a backup, cut off from the real machines and the internet, see \
            whether it goes on, and remove it again. Takes some 15 seconds or more, and room on this server for the copies.",
            json!({"backup": text("The backup, or a machine's name for its newest. Leave it out for the newest of the whole server.")}),
            false,
        ),
        tool(
            "verify",
            "Check a backup",
            "Read all of a backup back and say whether anything is missing or was changed. \
            Without a name it reads every backup, which can take long.",
            json!({"backup": text("The backup, or a machine's name for its newest.")}),
            true,
        ),
    ];
    if restores {
        all.push(tool("restore", "Restore", "Make a whole server, or one machine, run again on this server. Machines that \
            are here already are left alone. Ask the person before you use it.", json!({
                "backup": text("The backup, or a machine's name for its newest. Leave it out for the newest of the whole server, which loses the least."),
                "name": text("What to call the machine, if it is one."),
                "or_fresh": {"type": "boolean", "description": "Where a machine's memory cannot go on, as on another make of \
                    processor, start it from its disks: what was only in memory is lost. Ask the person first."},
            }), false));
    }
    json!({"tools": all})
}

/// The answer to one message; none when it wants none.
fn answer(message: &Value, restores: bool, run: &mut dyn FnMut(&[String]) -> Result<(bool, String)>) -> Option<Value> {
    let id = message.get("id")?;
    let good = |result: Value| Some(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    let with = &message["params"];
    match message["method"].as_str() {
        Some("initialize") => {
            let asked = with["protocolVersion"].as_str().filter(|asked| VERSIONS.contains(asked));
            good(json!({"protocolVersion": asked.unwrap_or(VERSIONS[1]), "capabilities": {"tools": {}},
                "serverInfo": {"name": "lifeboat", "version": env!("CARGO_PKG_VERSION")}, "instructions": TOLD}))
        }
        Some("ping") => good(json!({})),
        Some("tools/list") => good(tools(restores)),
        Some("tools/call") => {
            let tool = with["name"].as_str().unwrap_or_default();
            let done = command(tool, &with["arguments"], restores).and_then(|told| run(&told));
            let (well, said) = done.unwrap_or_else(|error| (false, format!("{error:#}")));
            let said = if said.trim().is_empty() { "done; lifeboat had nothing to say".to_owned() } else { said };
            good(json!({"content": [{"type": "text", "text": said}], "isError": !well}))
        }
        _ => Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "there is no such method"}})),
    }
}

/// Runs lifeboat itself, and answers whether it went well and all it said.
fn lifeboat(told: &[String]) -> Result<(bool, String)> {
    let done = Command::new(std::env::current_exe()?).args(told).stdin(Stdio::null()).output()?;
    let said = [done.stdout, done.stderr].concat();
    Ok((done.status.success(), String::from_utf8_lossy(&said).trim().to_owned()))
}

/// Answers an agent until it closes the input.
///
/// # Errors
///
/// When the input or the output breaks.
pub fn serve(input: impl BufRead, mut output: impl Write, restores: bool) -> Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let said = match serde_json::from_str(&line) {
            Ok(message) => answer(&message, restores, &mut lifeboat),
            Err(_) => {
                Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "that is no JSON"}}))
            }
        };
        if let Some(said) = said {
            writeln!(output, "{said}")?;
            output.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(method: &str, with: Value, restores: bool) -> (Value, Vec<Vec<String>>) {
        let mut ran = Vec::new();
        let mut run = |told: &[String]| {
            ran.push(told.to_vec());
            Ok((true, "said".to_owned()))
        };
        let said = answer(&json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": with}), restores, &mut run);
        (said.unwrap(), ran)
    }

    fn call(tool: &str, with: Value, restores: bool) -> (bool, Vec<Vec<String>>) {
        let (said, ran) = ask("tools/call", json!({"name": tool, "arguments": with}), restores);
        (said["result"]["isError"] == false, ran)
    }

    #[test]
    fn an_agent_is_greeted_and_told_the_tools() {
        let (said, _) = ask("initialize", json!({"protocolVersion": "2025-03-26"}), false);
        assert_eq!((&said["id"], &said["result"]["protocolVersion"]), (&json!(7), &json!("2025-03-26")));
        assert_eq!(
            ask("initialize", json!({"protocolVersion": "1999"}), false).0["result"]["protocolVersion"],
            "2025-06-18"
        );
        let names = |restores| {
            let said = ask("tools/list", json!({}), restores).0;
            said["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| tool["name"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(false), ["list", "backup", "prove", "verify"]);
        assert_eq!(names(true), ["list", "backup", "prove", "verify", "restore"]);
        assert_eq!(ask("resources/list", json!({}), false).0["error"]["code"], -32601);
        let quiet = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        assert!(answer(&quiet, false, &mut |_| unreachable!()).is_none());
    }

    #[test]
    fn tools_run_the_commands_they_are_named_after() {
        assert_eq!(call("list", Value::Null, false), (true, vec![vec!["list".into()]]));
        assert_eq!(call("backup", json!({"machine": "db"}), false), (true, vec![vec!["backup".into(), "db".into()]]));
        let told = vec!["restore".into(), "--name=new".into(), "--or-fresh".into(), "db".into()];
        assert_eq!(call("restore", json!({"backup": "db", "name": "new", "or_fresh": true}), true), (true, vec![told]));
    }

    #[test]
    fn nothing_else_can_be_run() {
        for (tool, with) in [
            ("restore", json!({})),
            ("extract", json!({"backup": "db"})),
            ("backup", json!({"machine": "--store=/tmp/x"})),
            ("backup", json!({"machine": "a b"})),
            ("backup", json!({"machine": ""})),
            ("backup", json!({"machine": 7})),
            ("prove", json!({"backup": "db", "work": "/etc"})),
        ] {
            assert_eq!(call(tool, with.clone(), false), (false, vec![]), "{tool} {with}");
        }
    }
}
