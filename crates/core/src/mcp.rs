//! MCP servers. The Copilot runtime starts them and connects to them; this file only gathers what is
//! configured and puts it in the runtime's shape.

use std::fs;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::config::{Config, ConfigError, Env};
use crate::install::switch;
use crate::json::Json;
use crate::plugins::Plugin;
use crate::served::key_of;
use crate::theirs::{Source, Tool, Used, with_env};

/// The servers that the user turned off. Only the user's own settings say so, by name, so it holds
/// for one of that name wherever it comes from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServersOff {
    /// All of them, also those that are added later.
    pub all: bool,
    /// Those that are off by themselves, whatever holds for all.
    pub names: Vec<String>,
}

impl ServersOff {
    /// What the settings in `v` say. One that is set up there with `disabled` is off as well.
    pub(crate) fn read(v: &Value) -> Self {
        let mut names = v.texts("mcp_off");
        for (name, s) in v.members("mcp_servers") {
            if s.flag("disabled") && !names.contains(name) {
                names.push(name.clone());
            }
        }
        Self {
            all: v.at("mcp") == &Value::Bool(false),
            names,
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.all || self.by_itself(name)
    }

    /// What holds once `name` is turned on or off, or with an empty name all.
    pub(crate) fn switch(&mut self, name: &str, on: bool) {
        if name.is_empty() {
            self.all = !on;
            return;
        }
        self.names.retain(|n| n != name);
        if !on {
            self.names.push(name.to_owned());
        }
    }

    pub fn by_itself(&self, name: &str) -> bool {
        self.names.iter().any(|n| n == name)
    }
}

/// Turns the server `name` on or off for good, or with an empty name all of them. Those that are off
/// by themselves stay so when all are turned on again.
///
/// # Errors
/// If the settings can't be read or written.
pub fn switch_server(c: &Config, name: &str, on: bool) -> Result<(), ConfigError> {
    if name.is_empty() {
        let off = if on { Value::Null } else { Value::Bool(false) };
        return c.save_key("mcp", off);
    }
    switch(c, "mcp_off", name, on)?;
    let here = c.read_again()?;
    if on && here.mcp.at(name).flag("disabled") {
        c.change_key("mcp_servers", |now| {
            let mut all = now.clone();
            if let Some(s) = all.get_mut(name).and_then(Value::as_object_mut) {
                s.shift_remove("disabled");
            }
            all
        })?;
    }
    Ok(())
}

/// When a server runs, and for whom.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Runs {
    /// From the first call of one of its tools on, for the session that made it.
    #[default]
    OnUse,
    /// The same, but one does for all sessions that would start it in the same way.
    Shared,
    /// From the beginning of each session.
    Session,
}

impl Runs {
    pub(crate) const NAMES: [&str; 3] = ["on_use", "shared", "session"];

    pub(crate) fn of(name: &str) -> Option<Self> {
        let all = [Self::OnUse, Self::Shared, Self::Session];
        Self::NAMES
            .iter()
            .position(|n| *n == name)
            .map(|at| all[at])
    }
}

/// Where the server as the runtime takes it also has what is only for cheaphand.
pub(crate) const OWN_PART: &str = "cheaphand";

/// The files a repository keeps servers in, and the key each holds them under.
pub(crate) const PROJECT_FILES: [(&str, &str); 3] = [
    (".mcp.json", "mcpServers"),
    (".github/mcp.json", "mcpServers"),
    (".vscode/mcp.json", "servers"),
];

/// Every configured server by name as the runtime takes it. A setting in `config.json` wins over a
/// repository's of the same name, then come those of plugins, and last those of other programs that
/// are in use. Those that the user turned off are among them, to be turned on again. `notes` gets a
/// line for each other server that is left out.
pub(crate) fn mcp_servers(
    c: &Config,
    env: &Env,
    root: &Path,
    trusted: bool,
    plugins: &[Plugin],
    used: &[Used],
    notes: &mut Vec<String>,
) -> Map<String, Value> {
    // By name, with where it is from, and the plugin that brings it.
    let mut found: Vec<(String, Value, &str, &str)> = { c.mcp.as_object().into_iter().flatten() }
        .map(|(n, v)| (n.clone(), v.clone(), "", ""))
        .collect();
    let own = found.len();
    if trusted {
        for (file, key) in PROJECT_FILES {
            let Ok(text) = fs::read_to_string(root.join(file)) else {
                continue;
            };
            match serde_json::from_str::<Value>(&text) {
                Ok(v) => {
                    let all = v
                        .members(key)
                        .map(|(n, v)| (n.clone(), v.clone(), file, ""));
                    found.extend(all);
                }
                Err(e) => notes.push(format!(
                    "{file} isn't valid JSON ({e}), so its MCP servers are left out."
                )),
            }
        }
    }
    for u in used {
        let all = u.project.servers.iter();
        found.extend(all.map(|s| (s.name.clone(), s.def.clone(), u.tool.title(), "")));
    }
    let of = |theirs: &'static str| {
        let some = plugins.iter().filter(move |p| p.theirs == theirs);
        some.flat_map(move |p| {
            let own = p.mcp.clone().into_iter();
            own.map(move |(n, v)| (n, v, theirs, p.name.as_str()))
        })
    };
    found.extend(of(""));
    for u in used {
        let all = u.user.servers.iter();
        found.extend(all.map(|s| (s.name.clone(), s.def.clone(), u.tool.title(), "")));
        found.extend(of(u.tool.title()));
    }
    // The names by which the servers of plugins know the project.
    let mut env = env.clone();
    env.entry("CLAUDE_PROJECT_DIR".to_owned())
        .or_insert_with(|| root.display().to_string());
    let mut out = Map::new();
    for (i, (name, v, from, plugin)) in found.into_iter().enumerate() {
        // In the user's own settings that is their word on the name.
        if out.contains_key(&name) || (i >= own && v.flag("disabled")) {
            continue;
        }
        let runs = [v.text("runs"), &c.mcp_runs];
        let runs = runs.into_iter().find(|r| !r.is_empty()).unwrap_or_default();
        if Runs::of(runs).is_none() {
            notes.push(format!(
                "The MCP server {name} runs {runs:?}, which is none of {}, so it starts when it is used.",
                Runs::NAMES.join(", ")
            ));
        }
        let theirs = used.iter().find(|u| u.tool.title() == from);
        let filled = theirs.map(|u| with_env(&env, &u.user.env));
        match server(&v, filled.as_ref().unwrap_or(&env)) {
            Ok(mut s) => {
                let key = key_of(&name, &v);
                s[OWN_PART] = json!({"runs": runs, "about": v.text("description"), "key": key, "tools": s.at("tools"), "from": from, "plugin": plugin});
                out.insert(name, s);
            }
            Err(_) if c.servers_off.has(&name) => {}
            Err(why) => notes.push(format!("The MCP server {name} {why}, so it is left out.")),
        }
    }
    out
}

/// Whether the server that `of` names is, among `all`, which are as [`mcp_servers`] gives them, the
/// one that this program has too, in its own setup or in a file of the project that it reads.
pub(crate) fn is_of(all: &Map<String, Value>, of: &Source, tool: Tool) -> bool {
    let Some(own) = all.get(&of.server).map(|s| s.at(OWN_PART)) else {
        return false;
    };
    let plugin = { of.plugin.as_ref() }.is_none_or(|p| p == own.text("plugin"));
    plugin
        && match own.text("from") {
            ".mcp.json" => tool != Tool::Agy,
            ".github/mcp.json" => tool == Tool::Copilot,
            from => from == tool.title(),
        }
}

fn server(v: &Value, env: &Env) -> Result<Value, String> {
    let mut missing = Vec::new();
    let mut tools = v.texts("tools");
    if tools.is_empty() {
        tools.push("*".to_owned());
    }
    let s = match (v.text("url"), v.text("command")) {
        ("", "") => return Err("has neither a command nor a url".to_owned()),
        ("", command) => {
            let command = expand_env(command, env, &mut missing);
            let args: Vec<_> = v
                .texts("args")
                .iter()
                .map(|a| expand_env(a, env, &mut missing))
                .collect();
            let vars = expand_all(v, "env", env, &mut missing);
            let mut s = json!({"type": "local", "command": command, "args": args, "env": vars, "tools": tools});
            if !v.text("cwd").is_empty() {
                s["cwd"] = json!(v.text("cwd"));
            }
            s
        }
        (url, _) => {
            let kind = if v.text("type") == "sse" {
                "sse"
            } else {
                "http"
            };
            let url = expand_env(url, env, &mut missing);
            json!({"type": kind, "url": url, "headers": expand_all(v, "headers", env, &mut missing), "tools": tools})
        }
    };
    if missing.is_empty() {
        Ok(s)
    } else {
        Err(format!("needs {} in the environment", missing.join(", ")))
    }
}

fn expand_all(v: &Value, key: &str, env: &Env, missing: &mut Vec<String>) -> Map<String, Value> {
    v.members(key)
        .map(|(k, x)| {
            (
                k.clone(),
                json!(expand_env(x.as_str().unwrap_or_default(), env, missing)),
            )
        })
        .collect()
}

/// `s` with each `${NAME}` read from the environment, so that a token need not stand in a file.
/// `${NAME:-text}` has a default.
fn expand_env(s: &str, env: &Env, missing: &mut Vec<String>) -> String {
    fill(s, |name, fallback, _| {
        match env.get(name).map(String::as_str).or(fallback) {
            Some(x) => x.to_owned(),
            None => {
                missing.push(name.to_owned());
                String::new()
            }
        }
    })
}

/// `s` with what `by` says for each `${NAME}` in it. That is told the name, the default, and all of
/// it as it is written.
pub(crate) fn fill(s: &str, mut by: impl FnMut(&str, Option<&str>, &str) -> String) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((before, (inner, after))) = rest
        .split_once("${")
        .and_then(|(b, r)| Some((b, r.split_once('}')?)))
    {
        out.push_str(before);
        let (name, fallback) = inner
            .split_once(":-")
            .map_or((inner, None), |(n, f)| (n, Some(f)));
        let name = name.strip_prefix("env:").unwrap_or(name);
        out.push_str(&by(name, fallback, &format!("${{{inner}}}")));
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_are_filled_in() {
        let env = Env::from([("A".into(), "1".into())]);
        let mut missing = Vec::new();
        assert_eq!(
            expand_env("x${A}y${env:A}${B:-two} $A ${", &env, &mut missing),
            "x1y1two $A ${"
        );
        assert!(missing.is_empty());
        assert_eq!(expand_env("${NOPE}", &env, &mut missing), "");
        assert_eq!(missing, ["NOPE"]);
    }

    #[test]
    fn a_server_gets_the_runtimes_shape_or_a_reason() {
        let env = Env::from([("T".into(), "tok".into())]);
        let http = json!({"url": "https://x", "headers": {"Authorization": "Bearer ${T}"}});
        assert_eq!(
            server(&http, &env),
            Ok(
                json!({"type": "http", "url": "https://x", "headers": {"Authorization": "Bearer tok"}, "tools": ["*"]})
            )
        );
        let local = json!({"command": "s", "args": ["a"], "cwd": "/d", "tools": ["one"]});
        assert_eq!(
            server(&local, &env),
            Ok(
                json!({"type": "local", "command": "s", "args": ["a"], "env": {}, "tools": ["one"], "cwd": "/d"})
            )
        );
        assert_eq!(
            server(&json!({}), &env),
            Err("has neither a command nor a url".into())
        );
        assert_eq!(
            server(&json!({"url": "${U}"}), &env),
            Err("needs U in the environment".into())
        );
    }
}
