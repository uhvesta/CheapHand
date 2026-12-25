//! Adds and removes plugins and MCP servers.

use std::fs;

use cheaphand_core::{add_plugin, updatable_plugins, update_plugin};
use serde_json::{Map, Value, json};

use crate::{Here, Stop, say};

pub(crate) fn add(h: &Here, source: &str) -> Result<(), Stop> {
    let a = add_plugin(&h.config.home, source)?;
    let (name, brings) = (&a.plugin.name, a.plugin.brings());
    say(format!(
        "Added {name}: {brings}. It is in {}, and new sessions load it.",
        h.short(&a.at)
    ));
    if a.runs {
        say("Its hooks and MCP servers are programs that run as you, without asking.");
    }
    Ok(())
}

pub(crate) fn update(h: &Here, name: Option<String>) -> Result<(), Stop> {
    let home = &h.config.home;
    let names = name.map_or_else(|| updatable_plugins(home), |n| vec![n]);
    if names.is_empty() {
        say("There are no plugins to update.");
    }
    let mut failed = None;
    for n in names {
        match update_plugin(home, &n) {
            Ok(None) => say(format!("{n} is up to date.")),
            Ok(Some(a)) => say(format!("Updated {n}: {}.", a.plugin.brings())),
            Err(e) => {
                say(format!("{n}: {e}."));
                failed = Some(n);
            }
        }
    }
    match failed {
        Some(n) => Err(Stop::usage(format!("{n} is as it was"))),
        None => Ok(()),
    }
}

/// Where others keep the user's servers.
const OTHERS: [(&str, &str); 2] = [
    (".copilot/mcp-config.json", "Copilot CLI"),
    (".claude.json", "Claude Code"),
];

pub(crate) fn import_servers(h: &Here) -> Result<(), Stop> {
    let mut all = servers(h);
    let before = all.len();
    for (file, whose) in OTHERS {
        let Ok(text) = fs::read_to_string(h.config.user_home.join(file)) else {
            continue;
        };
        let v: Value = serde_json::from_str(&text)
            .map_err(|e| Stop::usage(format!("~/{file} can't be read: {e}")))?;
        for (name, s) in v["mcpServers"].as_object().into_iter().flatten() {
            if all.contains_key(name) {
                say(format!(
                    "{name} of {whose} is left out: there is one already."
                ));
            } else {
                say(format!("Copied {name} from {whose}."));
                all.insert(name.clone(), s.clone());
            }
        }
    }
    if all.len() == before {
        say("There was nothing to copy.");
        return Ok(());
    }
    h.config.save_key("mcp_servers", all.into())?;
    Ok(())
}

fn servers(h: &Here) -> Map<String, Value> {
    h.config.mcp.as_object().cloned().unwrap_or_default()
}

/// `A=b` or `A: b` as a pair.
fn pairs(list: &[String], sign: char) -> Result<Map<String, Value>, Stop> {
    let one = |p: &String| {
        let (name, value) = p.split_once(sign)?;
        Some((name.trim().to_owned(), json!(value.trim()))).filter(|(n, _)| !n.is_empty())
    };
    let bad = |p: &String| Stop::usage(format!("{p:?} has no {sign:?} between a name and a value"));
    list.iter().map(|p| one(p).ok_or_else(|| bad(p))).collect()
}

pub(crate) fn add_server(
    h: &Here,
    name: &str,
    env: &[String],
    header: &[String],
    command: &[String],
) -> Result<(), Stop> {
    let mut all = servers(h);
    if all.contains_key(name) {
        return Err(Stop::usage(format!(
            "There is a server {name} already. Remove it first"
        )));
    }
    let (env, headers) = (pairs(env, '=')?, pairs(header, ':')?);
    let mut s = match command {
        [url] if url.starts_with("http://") || url.starts_with("https://") => {
            json!({"type": "http", "url": url})
        }
        [program, args @ ..] => json!({"command": program, "args": args}),
        [] => return Err(Stop::usage("Give the server's command or address")),
    };
    let web = s.get("url").is_some();
    if (web && !env.is_empty()) || (!web && !headers.is_empty()) {
        return Err(Stop::usage(
            "--env is for a command, and --header for an address",
        ));
    }
    if !env.is_empty() {
        s["env"] = env.into();
    }
    if !headers.is_empty() {
        s["headers"] = headers.into();
    }
    all.insert(name.to_owned(), s);
    h.config.save_key("mcp_servers", all.into())?;
    say(format!("Added {name}. New sessions start it."));
    Ok(())
}

pub(crate) fn remove_server(h: &Here, name: &str) -> Result<(), Stop> {
    let mut all = servers(h);
    if all.shift_remove(name).is_none() {
        let path = h.short(&h.config.path());
        return Err(Stop::usage(format!("There is no server {name} in {path}")));
    }
    let rest = if all.is_empty() {
        Value::Null
    } else {
        all.into()
    };
    h.config.save_key("mcp_servers", rest)?;
    say(format!("Removed {name}."));
    Ok(())
}
