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
    AgentKind, DATA_VARS, Plugin, Prompt, ROOT_VARS, collect_agents, collect_prompts, find_plugins,
};
use crate::profile::Profiles;
use crate::skills::{Skill, SkillFrom, find_skills};

#[derive(Debug, Clone)]
pub struct Kit {
    pub place: Place,
    pub plugins: Vec<Plugin>,
    pub skills: Vec<Skill>,
    /// Plugins that are there and switched off, and skills.
    pub plugins_off: Vec<Plugin>,
    pub skills_off: Vec<Skill>,
    pub agents: Vec<AgentKind>,
    pub prompts: Vec<Prompt>,
    pub profiles: Profiles,
    /// MCP servers by name as the runtime takes them.
    pub mcp: Map<String, Value>,
    /// Folders with the user's and the project's hook files. A plugin's come from [`Kit::hooks`].
    hook_dirs: Vec<PathBuf>,
    /// The files of a trusted project that aren't as they were trusted.
    pub changed: Vec<String>,
    /// What the user should know, such as a server that was left out.
    pub notes: Vec<String>,
}

impl Kit {
    pub fn gather(c: &Config, env: &Env, cwd: &Path) -> Self {
        let place = Place::find(c, cwd);
        let base = place.root();
        let changed = if place.trusted {
            crate::trust::changed(&c.home, &place)
        } else {
            Vec::new()
        };
        // Words are read once it is trusted. What has more power has to be as it was then, too.
        let powers = place.trusted && changed.is_empty();
        let mut notes = c.notes.clone();
        notes.extend(crate::trust::told(&changed));
        notes.extend(crate::instructions::unread(c, &place));
        let off = |list: &[String], name: &String| list.contains(name);
        let (plugins, plugins_off): (Vec<_>, Vec<_>) = find_plugins(c, base, powers, &mut notes)
            .into_iter()
            .partition(|p| !off(&c.plugins_off, &p.name));
        let mut skills = find_skills(c, cwd, base, place.trusted);
        let (mut agents, mut prompts) = (Vec::new(), Vec::new());
        let mut own = vec![c.home.clone()];
        let mut hook_dirs = vec![c.home.join("hooks")];
        collect_agents(&c.home.join("agents"), &mut agents);
        collect_prompts(&c.home.join("commands"), &mut prompts);
        for d in [".copilot/agents", ".claude/agents"] {
            collect_agents(&c.user_home.join(d), &mut agents);
        }
        collect_prompts(&c.user_home.join(".claude/commands"), &mut prompts);
        if powers {
            own.push(base.join(".cheaphand"));
            hook_dirs.extend([".cheaphand/hooks", ".github/hooks"].map(|d| base.join(d)));
        }
        if place.trusted {
            for d in [".cheaphand/agents", ".github/agents", ".claude/agents"] {
                collect_agents(&base.join(d), &mut agents);
            }
            for d in [".cheaphand/commands", ".github/prompts", ".claude/commands"] {
                collect_prompts(&base.join(d), &mut prompts);
            }
        }
        for p in &plugins {
            let theirs = p.skills.iter().cloned();
            let theirs = theirs.map(|s| Skill {
                from: SkillFrom::Plugin(p.name.clone()),
                ..s
            });
            add_new(&mut skills, &theirs.collect::<Vec<_>>(), |s| &s.name);
            add_new(&mut agents, &p.agents, |a| &a.name);
            add_new(&mut prompts, &p.prompts, |q| &q.name);
        }
        let (skills, skills_off) = skills
            .into_iter()
            .partition(|s| !off(&c.skills_off, &s.name));
        let mcp = mcp_servers(c, env, base, powers, &plugins, &mut notes);
        let ways = plugins.iter().map(|p| &p.ways);
        // A project may say which profile it wants.
        let theirs = powers.then(|| c.in_project(base));
        let said = theirs.as_ref().unwrap_or(c);
        let profiles = Profiles::gather(&own, ways, &said.profile, said.profile_rules.clone());
        hook_dirs.retain(|d| d.exists());
        Self {
            plugins,
            plugins_off,
            skills,
            skills_off,
            agents,
            prompts,
            profiles,
            mcp,
            hook_dirs,
            changed,
            notes,
            place,
        }
    }

    /// The hook folders for the runtime. It reads folders of files and tells a hook nothing of its
    /// plugin, so each plugin's hooks are written out under `dir` with the plugin's folder named.
    pub(crate) fn hooks(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        let mut out = self.hook_dirs.clone();
        let project = self.place.root().to_string_lossy();
        for p in &self.plugins {
            if let Some(d) = &p.data {
                fs::create_dir_all(d)?;
            }
            for (n, h) in p.hooks.iter().enumerate() {
                let at = dir.join(format!("{}-{n}", p.name.replace('/', "-")));
                fs::create_dir_all(&at)?;
                fs::write(at.join("hooks.json"), hook_file(h, p, &project).to_string())?;
                out.push(at);
            }
        }
        Ok(out)
    }

    /// The folders with the programs of plugins, for the `PATH` of commands.
    pub(crate) fn bins(&self) -> impl Iterator<Item = PathBuf> {
        let with = self.plugins.iter().filter(|p| p.bin);
        with.map(|p| p.root.join("bin"))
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
fn hook_file(h: &Value, p: &Plugin, project: &str) -> Value {
    let mut inner = if h.at("hooks").is_object() {
        h["hooks"].clone()
    } else {
        h.clone()
    };
    let mut vars: Map<_, _> = ROOT_VARS
        .iter()
        .map(|n| ((*n).to_owned(), json!(p.root)))
        .collect();
    vars.insert("CLAUDE_PROJECT_DIR".to_owned(), json!(project));
    if let Some(d) = &p.data {
        vars.extend(DATA_VARS.map(|n| (n.to_owned(), json!(d))));
    }
    with_vars(&mut inner, &vars);
    for event in inner.as_object_mut().into_iter().flat_map(Map::values_mut) {
        for h in event.as_array_mut().into_iter().flatten() {
            if let Some(m) = matcher(h.text("matcher")) {
                h["matcher"] = json!(m);
            }
        }
    }
    json!({"version": 1, "hooks": inner})
}

/// What Claude Code calls the tools that go by another name here. The runtime knows the rest.
const TOOLS: [(&str, &str); 5] = [
    ("Write", "write"),
    ("Read", "read"),
    ("Task", "agent"),
    ("Agent", "agent"),
    ("AskUserQuestion", "ask"),
];

/// A matcher that holds for the same tools here as well, if it names any.
fn matcher(m: &str) -> Option<String> {
    let mut parts: Vec<_> = m.split('|').map(str::trim).collect();
    for (theirs, own) in TOOLS {
        if parts.contains(&theirs) && !parts.contains(&own) {
            parts.push(own);
        }
    }
    let new = parts.join("|");
    (new != m).then_some(new)
}

/// Gives every command `vars` in its environment.
fn with_vars(v: &mut Value, vars: &Map<String, Value>) {
    match v {
        Value::Array(list) => list.iter_mut().for_each(|x| with_vars(x, vars)),
        Value::Object(o) => {
            if ["command", "bash", "exec"]
                .iter()
                .any(|k| o.contains_key(*k))
            {
                let mut env = vars.clone();
                env.extend(
                    o.get("env")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default(),
                );
                o.insert("env".to_owned(), Value::Object(env));
            } else {
                o.values_mut().for_each(|x| with_vars(x, vars));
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
        let p = Plugin {
            root: "/p".into(),
            ..Plugin::default()
        };
        let got = hook_file(&h, &p, "/w");
        assert_eq!(got["version"], 1);
        let env = &got["hooks"]["PreToolUse"][0]["hooks"][0]["env"];
        assert_eq!((env.text("CLAUDE_PLUGIN_ROOT"), env.text("K")), ("/p", "v"));
        assert_eq!(env.text("CLAUDE_PROJECT_DIR"), "/w");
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
            let tools = crate::toolset::Toolset::of(&p, &k.profiles.ways.tools, true, true, &[]);
            crate::prompt::Prompts::gather(c, k, &facts).text(&p, &tools)
        };
        assert!(!prompt_of(&c, &k).contains("root rules") && k.profiles.ways.tools.is_empty());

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
