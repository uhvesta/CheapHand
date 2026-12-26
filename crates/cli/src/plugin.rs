//! Adds and removes plugins and MCP servers.

use std::fs;

use cheaphand_core::{
    Kit, SENDS, Skill, SkillFrom, add_plugin, remove_plugin, switch_plugin, switch_server,
    switch_skill, updatable_plugins, update_plugin,
};
use serde_json::{Map, Value, json};

use crate::args::PluginChange;
use crate::{Here, Stop, say, show};

/// What is asked for of the plugins, or with `skill` of the skills. Those are added as plugins
/// too, which a folder with nothing but skills is.
pub(crate) fn change(h: &Here, c: Option<PluginChange>, skill: bool) -> Result<(), Stop> {
    match c {
        None | Some(PluginChange::List) if skill => show::skills(h),
        None | Some(PluginChange::List) => show::plugins(h),
        Some(PluginChange::Add { source }) => add(h, &source)?,
        Some(PluginChange::Update { name: Some(n) }) if skill => {
            let k = h.kit();
            let SkillFrom::Plugin(of) = &find_skill(&k, &n)?.from else {
                return Err(Stop::usage(format!("{n} wasn't added with cheaphand")));
            };
            update(h, Some(of.clone()))?;
        }
        Some(PluginChange::Update { name }) => update(h, name)?,
        Some(PluginChange::Remove { name }) => remove(h, &name, skill)?,
        Some(PluginChange::On { name }) => switch(h, &name, skill, true)?,
        Some(PluginChange::Off { name }) => switch(h, &name, skill, false)?,
    }
    Ok(())
}

fn add(h: &Here, source: &str) -> Result<(), Stop> {
    let a = add_plugin(&h.config.home, source)?;
    let (name, brings) = (&a.plugin.name, a.plugin.brings());
    say(format!(
        "Added {name}: {brings}. It is in {}, and new sessions load it.",
        h.short(&a.at)
    ));
    a.notes().iter().for_each(say);
    Ok(())
}

/// Takes a plugin out, or a skill that is one.
fn remove(h: &Here, name: &str, skill: bool) -> Result<(), Stop> {
    let name = if skill {
        let k = h.kit();
        let s = find_skill(&k, name)?;
        let of = match &s.from {
            SkillFrom::Plugin(p) => p.clone(),
            SkillFrom::Own => {
                return Err(Stop::usage(format!(
                    "{name} comes with cheaphand. Switch it off with cheaphand skills off {name}"
                )));
            }
            _ => {
                let at = h.short(&s.path);
                return Err(Stop::usage(format!(
                    "{name} is a file of yours or the project's: {at}. Delete it there, or keep it and switch it off with cheaphand skills off {name}"
                )));
            }
        };
        let mut all = k.plugins.iter().chain(&k.plugins_off);
        if all.any(|p| p.name == of && p.brings() != "1 skill") {
            return Err(Stop::usage(format!(
                "{name} is part of the plugin {of}. Switch it off with cheaphand skills off {name}, or remove the plugin"
            )));
        }
        of
    } else {
        name.to_owned()
    };
    remove_plugin(&h.config.home, &name)?;
    if h.config.plugins_off.contains(&name) {
        switch_plugin(&h.config, &name, true)?;
    }
    say(format!("Removed {name}."));
    Ok(())
}

fn find_skill<'a>(k: &'a Kit, name: &str) -> Result<&'a Skill, Stop> {
    let mut all = k.skills.iter().chain(&k.skills_off);
    all.find(|s| s.name == name)
        .ok_or_else(|| Stop::usage(format!("There is no skill {name} here")))
}

fn switch(h: &Here, name: &str, skill: bool, on: bool) -> Result<(), Stop> {
    let k = h.kit();
    if skill {
        find_skill(&k, name)?;
        switch_skill(&h.config, name, on)?;
    } else {
        let mut all = k.plugins.iter().chain(&k.plugins_off);
        if !all.any(|p| p.name == name) {
            return Err(Stop::usage(format!("There is no plugin {name} here")));
        }
        switch_plugin(&h.config, name, on)?;
    }
    say(if on {
        format!("{name} is on. New sessions load it.")
    } else {
        format!("{name} is off. New sessions go without it.")
    });
    Ok(())
}

fn update(h: &Here, name: Option<String>) -> Result<(), Stop> {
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
    let off = &h.config.servers_off;
    say(match (off.by_itself(name), off.all) {
        (true, _) => format!(
            "Added {name}, which you turned off. It starts once you turn it on: cheaphand mcp on {name}."
        ),
        (_, true) => format!(
            "Added {name}. MCP servers are off, so it starts once you turn them on: cheaphand mcp on all."
        ),
        _ => format!("Added {name}. New sessions start it."),
    });
    Ok(())
}

/// Refuses what only the user may turn on where the agent of a session asks for it.
pub(crate) fn by_the_user(h: &Here) -> Result<(), Stop> {
    if h.env.contains_key(SENDS) {
        return Err(Stop::usage(
            "Which MCP servers are off is up to the user, who turns them on with /mcp",
        ));
    }
    Ok(())
}

/// Turns a server on or off for good, or with `all` every one.
pub(crate) fn turn_server(h: &Here, name: &str, on: bool) -> Result<(), Stop> {
    if on {
        by_the_user(h)?;
    }
    let k = h.kit();
    let there = k.mcp.contains_key(name);
    if name == "all" && !there {
        switch_server(&h.config, "", on)?;
        say(match on {
            true if h.config.servers_off.names.is_empty() => "MCP servers are on.".to_owned(),
            true => format!(
                "MCP servers are on, but for those you turned off one by one: {}.",
                h.config.servers_off.names.join(", ")
            ),
            false => "All MCP servers are off, also those that are added later.".to_owned(),
        });
        return Ok(());
    }
    switch_server(&h.config, name, on)?;
    let here = if there {
        ""
    } else {
        " No server of that name is set up here."
    };
    say(match (on, h.config.servers_off.all) {
        (true, true) => {
            format!("{name} comes back when you turn MCP servers on: cheaphand mcp on all.{here}")
        }
        (true, false) => format!("{name} is on.{here}"),
        (false, _) => format!("{name} is off, wherever it comes from, until you turn it on.{here}"),
    });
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
