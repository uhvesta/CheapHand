//! Everything a session in one folder is equipped with, from the user's own setup, the plugins
//! and, once trusted, the project.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::alike::Alike;
use crate::config::{Config, Env, write_whole};
use crate::json::Json;
use crate::mcp::{ServersOff, mcp_servers};
use crate::place::Place;
use crate::plugins::{
    AgentKind, DATA_VARS, Plugin, Prompt, ROOT_VARS, collect_agents, collect_prompts, find_plugins,
};
use crate::profile::Profiles;
use crate::skills::{Skill, SkillFrom, find_skills, names_in, own_skills};
use crate::theirs::Theirs;

#[derive(Debug, Clone)]
pub struct Kit {
    pub place: Place,
    /// Where the chat works, if that isn't in the project that it is about.
    pub(crate) away: Option<PathBuf>,
    pub plugins: Vec<Plugin>,
    pub skills: Arc<Vec<Skill>>,
    /// Plugins that are there and switched off, and skills.
    pub plugins_off: Vec<Plugin>,
    pub skills_off: Vec<Skill>,
    pub agents: Vec<AgentKind>,
    pub prompts: Vec<Prompt>,
    pub profiles: Arc<Profiles>,
    /// MCP servers by name as the runtime takes them, with those that are off.
    pub mcp: Map<String, Value>,
    pub servers_off: ServersOff,
    /// The project's own settings on top of the user's, if it is trusted as it is.
    pub(crate) settings: Option<Config>,
    /// The project's hook files by name, folder by folder, as they were when trust was looked at.
    own_hooks: Vec<Vec<(String, String)>>,
    /// The files of a trusted project that aren't as they were trusted.
    pub changed: Vec<String>,
    /// What the user should know, such as a server that was left out.
    pub notes: Vec<String>,
}

/// The skills, in the memory of another session that has the same.
pub(crate) fn shared(skills: Vec<Skill>) -> Arc<Vec<Skill>> {
    static ALL: Alike<Vec<Skill>> = Alike::new();
    ALL.one(skills.into())
}

impl Kit {
    pub fn gather(c: &Config, env: &Env, cwd: &Path) -> Self {
        let place = Place::find(c, cwd);
        let changed = |place: &Place| match place.trusted {
            true => crate::trust::changed(&c.home, place),
            false => Vec::new(),
        };
        let kit = Self::read(c, env, cwd, place.clone(), changed(&place));
        // Somebody may have changed them while they were read.
        match changed(&place) {
            now if kit.changed.is_empty() && !now.is_empty() => Self::read(c, env, cwd, place, now),
            _ => kit,
        }
    }

    fn read(c: &Config, env: &Env, cwd: &Path, place: Place, changed: Vec<String>) -> Self {
        let base = place.root();
        // Words are read once it is trusted. What has more power has to be as it was then, too.
        let powers = place.trusted && changed.is_empty();
        let mut notes = c.notes.clone();
        notes.extend(crate::trust::told(&changed));
        notes.extend(crate::instructions::unread(c, &place));
        let off = |list: &[String], name: &String| list.contains(name);
        let (plugins, plugins_off): (Vec<_>, Vec<_>) = find_plugins(c, base, powers, &mut notes)
            .into_iter()
            .partition(|p| !off(&c.plugins_off, &p.name));
        let theirs = Theirs::of(env, &c.user_home);
        let mut skills = find_skills(c, &theirs, cwd, base, place.trusted);
        let (mut agents, mut prompts) = (Vec::new(), Vec::new());
        let mut own = vec![c.home.clone()];
        let mut own_hooks = Vec::new();
        collect_agents(&c.home.join("agents"), &mut agents);
        collect_prompts(&c.home.join("commands"), &mut prompts);
        for d in [&theirs.copilot, &theirs.claude] {
            collect_agents(&d.join("agents"), &mut agents);
        }
        collect_prompts(&theirs.claude.join("commands"), &mut prompts);
        if powers {
            own.push(base.join(".cheaphand"));
            own_hooks
                .extend([".cheaphand/hooks", ".github/hooks"].map(|d| texts_in(&base.join(d))));
        }
        if place.trusted {
            let (mut of_agents, mut of_prompts) = (Vec::new(), Vec::new());
            for d in [".cheaphand/agents", ".github/agents", ".claude/agents"] {
                collect_agents(&base.join(d), &mut of_agents);
            }
            for d in [".cheaphand/commands", ".github/prompts", ".claude/commands"] {
                collect_prompts(&base.join(d), &mut of_prompts);
            }
            of_agents.retain(|a| !place.leaks(c, &a.path));
            of_prompts.retain(|p| !place.leaks(c, &p.path));
            add_new(&mut agents, &of_agents, |a| &a.name);
            add_new(&mut prompts, &of_prompts, |p| &p.name);
            let project = |s: &Skill| s.from == SkillFrom::Project;
            skills.retain(|s| !(project(s) && place.leaks(c, &s.path)));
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
        // One that is here too, on or off, is the user's word on it.
        let known = |p: &Plugin| {
            let mut all = plugins.iter().chain(&plugins_off);
            all.any(|x| x.name == p.name)
        };
        for (whose, p) in theirs.plugins(&c.home) {
            if known(&p) || off(&c.plugins_off, &p.name) {
                continue;
            }
            let from = |s: Skill| Skill {
                from: SkillFrom::Theirs(whose),
                ..s
            };
            let own: Vec<_> = p.skills.into_iter().map(from).collect();
            add_new(&mut skills, &own, |s| &s.name);
            add_new(&mut agents, &p.agents, |a| &a.name);
            add_new(&mut prompts, &p.prompts, |q| &q.name);
        }
        add_new(&mut skills, &own_skills(&c.home), |s| &s.name);
        let (skills, skills_off): (Vec<_>, _) = skills
            .into_iter()
            .partition(|s| !off(&c.skills_off, &s.name));
        let mcp = mcp_servers(c, env, base, powers, &plugins, &mut notes);
        let ways = plugins.iter().map(|p| &p.ways);
        // A project may say which profile it wants.
        let theirs = powers.then(|| c.in_project(base));
        let said = theirs.as_ref().unwrap_or(c);
        let profiles = Profiles::gather(&own, ways, &said.profile, said.profile_rules.clone());
        own_hooks.retain(|d| !d.is_empty());
        static PROFILES: Alike<Profiles> = Alike::new();
        let profiles = PROFILES.one(profiles.into());
        Self {
            plugins,
            plugins_off,
            skills: shared(skills),
            skills_off,
            agents,
            prompts,
            profiles,
            mcp,
            servers_off: c.servers_off.clone(),
            settings: theirs,
            own_hooks,
            changed,
            notes,
            place,
            away: None,
        }
    }

    /// The hook folders for the runtime, the user's own in `home` first. It reads folders of files,
    /// again for each session and sub-agent, so a project's are written out as they were trusted. And
    /// it tells a hook nothing of its plugin, so each plugin's are, with the plugin's folder named.
    pub(crate) fn hooks(&self, home: &Path) -> io::Result<Vec<PathBuf>> {
        let mut out = vec![home.join("hooks")];
        out.retain(|d| d.exists());
        let dir = home.join("cache/hooks");
        let project = self.place.root().to_string_lossy();
        for files in &self.own_hooks {
            out.push(written(&dir, "project", files)?);
        }
        for p in &self.plugins {
            if let Some(d) = &p.data {
                fs::create_dir_all(d)?;
            }
            for h in &p.hooks {
                let text = hook_file(h, p, &project).to_string();
                let file = ("hooks.json".to_owned(), text);
                out.push(written(&dir, &p.name.replace('/', "-"), &[file])?);
            }
        }
        Ok(out)
    }

    /// The folders that skills are in.
    pub(crate) fn skill_dirs(&self) -> Vec<PathBuf> {
        let dirs = self.skills.iter().filter_map(|s| s.path.parent());
        dirs.map(Path::to_owned).collect()
    }

    /// The folders with the programs of plugins, for the `PATH` of commands.
    pub(crate) fn bins(&self) -> impl Iterator<Item = PathBuf> {
        let with = self.plugins.iter().filter(|p| p.bin);
        with.map(|p| p.root.join("bin"))
    }
}

/// The JSON files in a folder by name, with their texts.
fn texts_in(dir: &Path) -> Vec<(String, String)> {
    let names = names_in(dir).into_iter().filter(|n| n.ends_with(".json"));
    let read = |n: String| Some((n.clone(), fs::read_to_string(dir.join(n)).ok()?));
    names.filter_map(read).collect()
}

/// Writes `files` into a folder of their own in `dir`. Others with the same get the same, and what is
/// in there never changes.
fn written(dir: &Path, name: &str, files: &[(String, String)]) -> io::Result<PathBuf> {
    let sum = Sha256::digest(json!(files).to_string());
    let sum: String = sum[..8].iter().map(|b| format!("{b:02x}")).collect();
    let at = dir.join(format!("{name}-{sum}"));
    fs::create_dir_all(&at)?;
    for (file, text) in files {
        write_whole(&at.join(file), text)?;
    }
    Ok(at)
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
    use crate::profile::Profile;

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
        assert!(
            k.skills.iter().all(|s| s.from == SkillFrom::Own) && k.mcp.is_empty(),
            "only its own"
        );
        let facts = crate::prompt::Facts { system: "Linux" };
        let prompt_of = |c: &Config, k: &Kit| {
            let p = k.profiles.get("lean").unwrap().clone();
            let tools = crate::toolset::Toolset::of(&p, &k.profiles.tools, true, true, &[]);
            // Those of a profile of the user's are listed where it says so.
            let p = Profile {
                prompt: p.prompt + "{tools}",
                ..p
            };
            crate::prompt::Prompts::gather(c, k, &facts).text(&p, &tools, &Default::default(), "")
        };
        assert!(!prompt_of(&c, &k).contains("root rules") && k.profiles.tools.is_empty());

        c.trust(&root).unwrap();
        let k = Kit::gather(&c, &env, &root.join("sub"));
        assert_eq!((k.skills.len(), k.mcp.len()), (5, 1));
        let prompt = prompt_of(&c, &k);
        let at = |s: &str| {
            prompt
                .find(s)
                .unwrap_or_else(|| panic!("{s} isn't in {prompt}"))
        };
        assert!(at("- ship: Ships.") < at("System: "));
        assert!(at("System: ") < at("- s: ") && at("root rules") < at("sub rules"));
    }

    #[test]
    fn sessions_that_have_a_thing_alike_share_it() {
        let home = tempfile::tempdir().unwrap();
        let env = Env::from([("CHEAPHAND_HOME".into(), home.path().display().to_string())]);
        let c = Config::load(&env).unwrap();
        let facts = crate::prompt::Facts::now();
        let kit = || Kit::gather(&c, &env, Path::new("/none"));
        let prompts = |k| crate::prompt::Prompts::gather(&c, k, &facts).shared();
        let (a, b) = (kit(), kit());
        assert!(Arc::ptr_eq(&a.skills, &b.skills) && Arc::ptr_eq(&a.profiles, &b.profiles));
        let (of_a, of_b) = (prompts(&a), prompts(&b));
        assert!(Arc::ptr_eq(&of_a, &of_b));
        // What changes is another from then on, and the old one stays as it was.
        let at = home.path().join("skills/new/SKILL.md");
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, "---\nname: new\ndescription: d\n---\nDo it.").unwrap();
        let now = kit();
        assert_eq!(now.skills.len(), a.skills.len() + 1);
        assert!(!Arc::ptr_eq(&prompts(&now), &of_a));
    }

    /// Whoever has many plugins has many folders of skills. Asking of each skill whether it is in each
    /// of them took minutes with these.
    #[test]
    fn hundreds_of_folders_of_skills_are_told_at_once() {
        // The skills that come along are written there.
        let home = tempfile::tempdir().unwrap();
        let home = home.path().display().to_string();
        let env = Env::from([("CHEAPHAND_HOME".into(), home)]);
        let c = Config::load(&env).unwrap();
        let mut k = Kit::gather(&c, &env, Path::new("/none"));
        let of = |i| Skill {
            path: format!("/p{}/skills/s{i}/SKILL.md", i % 500).into(),
            knows: Vec::new(),
            ..k.skills[0].clone()
        };
        k.skills = Arc::new((0..5000).map(of).collect());
        let facts = crate::prompt::Facts::now();
        let from = std::time::Instant::now();
        crate::prompt::Prompts::gather(&c, &k, &facts);
        assert!(from.elapsed().as_secs() < 5, "{:?}", from.elapsed());
    }
}
