//! MCP servers. The Copilot runtime starts them, connects to them and offers their tools to the
//! model; this file only gathers what is configured and puts it in the runtime's shape.

use std::fs;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::config::{Config, Env};
use crate::json::Json;
use crate::plugins::Plugin;

/// The files a repository keeps servers in, and the key each holds them under.
const PROJECT_FILES: [(&str, &str); 3] = [
    (".mcp.json", "mcpServers"),
    (".github/mcp.json", "mcpServers"),
    (".vscode/mcp.json", "servers"),
];

/// Every configured server by name as the runtime takes it. A setting in `config.json` wins over a
/// repository's of the same name, and those of plugins come last. `notes` gets a line for each
/// server that is left out.
pub(crate) fn mcp_servers(
    c: &Config,
    env: &Env,
    root: &Path,
    trusted: bool,
    plugins: &[Plugin],
    notes: &mut Vec<String>,
) -> Map<String, Value> {
    let mut found: Vec<(String, Value)> = c
        .mcp
        .as_object()
        .into_iter()
        .flatten()
        .map(|(n, v)| (n.clone(), v.clone()))
        .collect();
    if trusted {
        for (file, key) in PROJECT_FILES {
            let Ok(text) = fs::read_to_string(root.join(file)) else {
                continue;
            };
            match serde_json::from_str::<Value>(&text) {
                Ok(v) => found.extend(v.members(key).map(|(n, v)| (n.clone(), v.clone()))),
                Err(e) => notes.push(format!(
                    "{file} isn't valid JSON ({e}), so its MCP servers are left out."
                )),
            }
        }
    }
    found.extend(plugins.iter().flat_map(|p| p.mcp.clone()));
    // The names by which the servers of plugins know the project.
    let mut env = env.clone();
    env.entry("CLAUDE_PROJECT_DIR".to_owned())
        .or_insert_with(|| root.display().to_string());
    let mut out = Map::new();
    for (name, v) in found {
        if out.contains_key(&name) || v.flag("disabled") {
            continue;
        }
        match server(&v, &env) {
            Ok(s) => {
                out.insert(name, s);
            }
            Err(why) => notes.push(format!("The MCP server {name} {why}, so it is left out.")),
        }
    }
    out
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
        match env.get(name).map(String::as_str).or(fallback) {
            Some(x) => out.push_str(x),
            None => missing.push(name.to_owned()),
        }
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
