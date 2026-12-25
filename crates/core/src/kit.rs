//! Everything a session in one folder is equipped with, from the user's own setup, the plugins
//! and, once trusted, the project.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::config::{Config, Env};
use crate::json::Json;
use crate::mcp::mcp_servers;
use crate::place::Place;
use crate::plugins::{
    AgentKind, Plugin, Prompt, ROOT_VARS, collect_agents, collect_prompts, find_plugins,
};
use crate::profile::Profiles;
use crate::skills::{Skill, find_skills};

#[derive(Debug, Clone)]
pub struct Kit {
    pub place: Place,
    pub plugins: Vec<Plugin>,
    pub skills: Vec<Skill>,
    pub agents: Vec<AgentKind>,
    pub prompts: Vec<Prompt>,
    pub profiles: Profiles,
    /// MCP servers by name as the runtime takes them.
    pub mcp: Map<String, Value>,
    /// Folders with the user's and the project's hook files. A plugin's come from [`Kit::hooks`].
    hook_dirs: Vec<PathBuf>,
    /// What the user should know, such as a server that was left out.
    pub notes: Vec<String>,
}

impl Kit {
    pub fn gather(c: &Config, env: &Env, cwd: &Path) -> Self {
        let place = Place::find(c, cwd);
        let base = place.root();
        let mut notes = c.notes.clone();
        let plugins = find_plugins(c, base, place.trusted, &mut notes);
        let mut skills = find_skills(c, cwd, base, place.trusted);
        let (mut agents, mut prompts) = (Vec::new(), Vec::new());
        let mut own = vec![c.home.clone()];
        let mut hook_dirs = vec![c.home.join("hooks")];
        collect_agents(&c.home.join("agents"), &mut agents);
        collect_prompts(&c.home.join("commands"), &mut prompts);
        collect_agents(&c.user_home.join(".copilot/agents"), &mut agents);
        if place.trusted {
            own.push(base.join(".cheaphand"));
            for d in [".cheaphand/agents", ".github/agents", ".claude/agents"] {
                collect_agents(&base.join(d), &mut agents);
            }
            for d in [".cheaphand/commands", ".github/prompts", ".claude/commands"] {
                collect_prompts(&base.join(d), &mut prompts);
            }
            hook_dirs.extend([".cheaphand/hooks", ".github/hooks"].map(|d| base.join(d)));
        }
        for p in &plugins {
            add_new(&mut skills, &p.skills, |s| &s.name);
            add_new(&mut agents, &p.agents, |a| &a.name);
            add_new(&mut prompts, &p.prompts, |q| &q.name);
            if !p.unused.is_empty() {
                notes.push(format!(
                    "The plugin {} also brings {}, which cheaphand doesn't use.",
                    p.name,
                    p.unused.join(" and ")
                ));
            }
        }
        let mcp = mcp_servers(c, env, base, place.trusted, &plugins, &mut notes);
        hook_dirs.retain(|d| d.exists());
        Self {
            plugins,
            skills,
            agents,
            prompts,
            profiles: Profiles::gather(&own, &c.profile, c.profile_rules.clone()),
            mcp,
            hook_dirs,
            notes,
            place,
        }
    }

    /// The hook folders for the runtime. It reads folders of files and tells a hook nothing of its
    /// plugin, so each plugin's hooks are written out under `dir` with the plugin's folder named.
    pub(crate) fn hooks(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        let mut out = self.hook_dirs.clone();
        for p in &self.plugins {
            for (n, h) in p.hooks.iter().enumerate() {
                let at = dir.join(format!("{}-{n}", p.name.replace('/', "-")));
                fs::create_dir_all(&at)?;
                fs::write(at.join("hooks.json"), hook_file(h, &p.root).to_string())?;
                out.push(at);
            }
        }
        Ok(out)
    }
}

/// Adds those whose name isn't taken.
fn add_new<T: Clone>(to: &mut Vec<T>, from: &[T], name: impl Fn(&T) -> &String) {
    for x in from {
        if !to.iter().any(|t| name(t) == name(x)) {
            to.push(x.clone());
        }
    }
}

/// Some plugins leave out the version, or the outer `hooks`.
fn hook_file(h: &Value, root: &Path) -> Value {
    let mut inner = if h.at("hooks").is_object() {
        h["hooks"].clone()
    } else {
        h.clone()
    };
    with_root(&mut inner, &root.to_string_lossy());
    json!({"version": 1, "hooks": inner})
}

/// Gives every command the plugin's folder in its environment.
fn with_root(v: &mut Value, root: &str) {
    match v {
        Value::Array(list) => list.iter_mut().for_each(|x| with_root(x, root)),
        Value::Object(o) => {
            if ["command", "bash", "exec"]
                .iter()
                .any(|k| o.contains_key(*k))
            {
                let mut env: Map<_, _> = ROOT_VARS
                    .iter()
                    .map(|n| ((*n).to_owned(), json!(root)))
                    .collect();
                env.extend(
                    o.get("env")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default(),
                );
                o.insert("env".to_owned(), Value::Object(env));
            } else {
                o.values_mut().for_each(|x| with_root(x, root));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugins_hooks_know_its_folder() {
        let h = json!({"PreToolUse": [{"matcher": "x", "hooks": [{"type": "command", "command": "a", "env": {"K": "v"}}]}]});
        let got = hook_file(&h, Path::new("/p"));
        assert_eq!(got["version"], 1);
        let env = &got["hooks"]["PreToolUse"][0]["hooks"][0]["env"];
        assert_eq!((env.text("CLAUDE_PLUGIN_ROOT"), env.text("K")), ("/p", "v"));
    }

    #[test]
    fn a_project_is_only_read_once_it_is_trusted() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("p");
        for (f, text) in [
            (".git/HEAD", ""),
            ("AGENTS.md", "root rules"),
            ("sub/CLAUDE.md", "sub rules"),
            (".claude/skills/s/SKILL.md", "---\nname: s\n---\n"),
            (".mcp.json", r#"{"mcpServers": {"m": {"command": "x"}}}"#),
            (
                ".cheaphand/tools/ship.json",
                r#"{"description": "Ships.", "command": "x"}"#,
            ),
        ] {
            let at = root.join(f);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        }
        let env = Env::from([(
            "CHEAPHAND_HOME".into(),
            t.path().join("home").display().to_string(),
        )]);
        let mut c = Config::load(&env).unwrap();
        let k = Kit::gather(&c, &env, &root.join("sub"));
        assert!(k.place.has_project_files() && !k.place.trusted);
        assert!(k.skills.is_empty() && k.mcp.is_empty());
        let facts = crate::prompt::Facts {
            today: "2026-01-02".into(),
            system: "Linux",
        };
        let prompt_of = |c: &Config, k: &Kit| {
            let p = k.profiles.get("lean").unwrap().clone();
            let tools = crate::toolset::Toolset::of(&p, &k.profiles.tools, true, true, &[]);
            crate::prompt::Prompts::gather(c, k, &facts).text(&p, &tools)
        };
        assert!(!prompt_of(&c, &k).contains("root rules") && k.profiles.tools.is_empty());

        c.trust(&root).unwrap();
        let k = Kit::gather(&c, &env, &root.join("sub"));
        assert_eq!((k.skills.len(), k.mcp.len()), (1, 1));
        let prompt = prompt_of(&c, &k);
        let at = |s: &str| {
            prompt
                .find(s)
                .unwrap_or_else(|| panic!("{s} isn't in {prompt}"))
        };
        assert!(at("- ship: Ships.") < at("Date: 2026-01-02"));
        assert!(at("Date: 2026-01-02") < at("- s: ") && at("root rules") < at("sub rules"));
    }
}
