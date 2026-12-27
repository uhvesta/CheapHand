//! Everything a session in one folder is equipped with, from the user's own setup, the plugins
//! and, once trusted, the project.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use cheaphand_protocol::{Keep, Rule};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::alike::Alike;
use crate::config::{Config, Env, write_whole};
use crate::json::Json;
use crate::mcp::{ServersOff, is_of, mcp_servers};
use crate::place::Place;
use crate::plugins::{
    AgentKind, DATA_VARS, Plugin, Prompt, ROOT_VARS, collect_agents, collect_prompts, find_plugins,
};
use crate::profile::Profiles;
use crate::skills::{Skill, SkillFrom, find_skills, names_in, own_skills};
use crate::theirs::{Lent, Missing, Theirs, Tool, borrow, covered};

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
    /// Those of other programs that are in use, each in a file of its own.
    their_hooks: Vec<(Tool, Value)>,
    /// The rules of those, with whose they are.
    pub(crate) their_rules: Vec<Rule>,
    /// The programs whose setup is in use, and the titles of those that aren't any more.
    pub(crate) used: Vec<Tool>,
    pub(crate) gone: Vec<&'static str>,
    /// What holds something back there and can't here.
    pub(crate) missing: Vec<(String, Missing)>,
    /// Their settings, the first of which has the last word.
    pub(crate) lent: Vec<Lent>,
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
            true => crate::trust::changed(c, place),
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
        let mut of_plugins = Vec::new();
        let mut found = find_plugins(c, base, powers, &mut of_plugins);
        let mut used = borrow(c, &place, powers, &found);
        notes.extend(used.iter().filter_map(|u| u.told()));
        notes.append(&mut of_plugins);
        for u in &mut used {
            for p in std::mem::take(&mut u.user.plugins) {
                // One that is here too is the user's word on it, though not if it isn't theirs.
                let same = found.iter().find(|x| x.name == p.name);
                if off(&c.plugins_off, &p.name)
                    || same.is_some_and(|x| x.project || x.hooks.is_empty())
                {
                    u.lacks(&p);
                }
                if same.is_none() {
                    found.push(p);
                }
            }
        }
        let (plugins, plugins_off): (Vec<_>, Vec<_>) = found
            .into_iter()
            .partition(|p| !off(&c.plugins_off, &p.name));
        let theirs = Theirs::of(env, &c.user_home);
        let lent: Vec<Lent> = used.iter().map(|u| u.user.lent.clone()).collect();
        let mut skills = find_skills(c, &theirs, &lent, cwd, base, place.trusted);
        let (mut agents, mut prompts) = (Vec::new(), Vec::new());
        let mut own = vec![c.home.clone()];
        let mut own_hooks = Vec::new();
        collect_agents(&c.home.join("agents"), &mut agents);
        collect_prompts(&c.home.join("commands"), &mut prompts);
        for d in [&theirs.copilot, &theirs.claude] {
            collect_agents(&d.join("agents"), &mut agents);
        }
        collect_prompts(&theirs.claude.join("commands"), &mut prompts);
        let agy = c.uses.contains(&Tool::Agy);
        if agy {
            collect_agents(&theirs.gemini.join("config/agents"), &mut agents);
        }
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
            if agy {
                collect_agents(&base.join(".agents/agents"), &mut of_agents);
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
        let (skills, skills_off): (Vec<_>, _) = skills.into_iter().partition(|s| {
            let there = |l: &Lent| l.skills_off.contains(&s.name);
            !off(&c.skills_off, &s.name) && !lent.iter().any(there)
        });
        let mcp = mcp_servers(c, env, base, powers, &plugins, &used, &mut notes);
        let mut their_rules = Vec::new();
        let mut missing = Vec::new();
        for u in &used {
            missing.push((u.tool.title().to_owned(), u.missing()));
            let all = u.rules(|s| is_of(&mcp, s, u.tool)).into_iter();
            their_rules.extend(all.map(|r| Rule {
                verdict: r.verdict,
                rule: r.rule.clone(),
                keep: Keep::User,
                from: u.tool.title().to_owned(),
            }));
        }
        let their_hooks = { used.iter() }
            .flat_map(|u| u.hooks().map(|h| (u.tool, h.file())))
            .collect();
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
            their_hooks,
            their_rules,
            used: c.uses.clone(),
            gone: Vec::new(),
            missing,
            lent,
            changed,
            notes,
            place,
            away: None,
        }
    }

    /// Takes out what these programs brought, but for words. Says whether none is left in use.
    pub(crate) fn stop_using(&mut self, tools: &[Tool]) -> bool {
        self.used.retain(|t| !tools.contains(t));
        self.gone.extend(tools.iter().map(|t| t.title()));
        self.their_hooks.retain(|(t, _)| !tools.contains(t));
        self.plugins.retain(|p| !self.gone.contains(&p.theirs));
        self.used.is_empty()
    }

    /// The hook folders for the runtime, the user's own in `home` first. It reads folders of files,
    /// again for each session and sub-agent, so a project's are written out as they were trusted. And
    /// it tells a hook nothing of its plugin, so each plugin's are, with the plugin's folder named.
    ///
    /// What those of other programs run may have keys in it. That isn't written down: `env` gets it,
    /// which is what the runtime itself starts with.
    pub(crate) fn hooks(&self, home: &Path, env: &mut Env) -> io::Result<Vec<PathBuf>> {
        sweep(&home.join("cache/hooks"));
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
                let mut own = hook_file(h, Some(p), &project);
                with_matchers(&mut own, p.theirs == Tool::Claude.title());
                if p.theirs == Tool::Claude.title() {
                    as_claude_tells(&mut own, &self.place.cwd);
                }
                if !p.theirs.is_empty() {
                    hand_over(&mut own, &project, env);
                }
                let text = own.to_string();
                let file = ("hooks.json".to_owned(), text);
                out.push(written(&dir, &p.name.replace('/', "-"), &[file])?);
            }
        }
        for (tool, h) in &self.their_hooks {
            let mut own = hook_file(h, None, &project);
            with_matchers(&mut own, *tool == Tool::Claude);
            if *tool == Tool::Claude {
                as_claude_tells(&mut own, &self.place.cwd);
            }
            hand_over(&mut own, &project, env);
            let text = own.to_string();
            out.push(written(&dir, THEIRS, &[("hooks.json".to_owned(), text)])?);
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

/// How the folders begin with the hooks that sessions have from other programs.
pub(crate) const THEIRS: &str = "theirs-program";

/// Writes `files` into a folder of their own in `dir`. Others with the same get the same, and what is
/// in there never changes.
fn written(dir: &Path, name: &str, files: &[(String, String)]) -> io::Result<PathBuf> {
    let sum = sum_of(&json!(files).to_string());
    let at = dir.join(format!("{name}-{sum}"));
    fs::create_dir_all(&at)?;
    for (file, text) in files {
        write_whole(&at.join(file), text)?;
    }
    Ok(at)
}

/// Deletes what no session has had for long. Each that begins writes its own anew.
fn sweep(dir: &Path) {
    let old = |p: &PathBuf| {
        let at = p.metadata().and_then(|m| m.modified()).ok();
        at.and_then(|t| t.elapsed().ok()).is_some_and(|t| t > OLD)
    };
    for n in names_in(dir).iter().filter(|n| n.starts_with(THEIRS)) {
        let at = Some(dir.join(n)).filter(old);
        // Another session may be faster.
        if let Some(p) = at {
            let _ = fs::remove_dir_all(p);
        }
    }
}

const OLD: Duration = Duration::from_secs(30 * 24 * 3600);

/// The names of the variables that hold what hooks run.
pub(crate) const HANDED: &str = "CHEAPHAND_HOOK_";
/// More than that no program can be started with.
const MOST_HANDED: usize = 100_000;

/// Takes what the hooks in a file run out of it and puts it into `env`, by a name that the file has
/// instead. What stays is which files of the `project` they name, so that nobody changes one unasked.
fn hand_over(file: &mut Value, project: &str, env: &mut Env) {
    let mut names: Vec<String> = Vec::new();
    // The folder that the project is in may look like a key, with a long number in it.
    let own = |w: String| match w.strip_prefix(project).and_then(|r| r.strip_prefix('/')) {
        Some(rest) => format!("./{rest}"),
        None => w,
    };
    let events = file["hooks"].as_object_mut().into_iter().flatten();
    let groups = events.flat_map(|(_, l)| l.as_array_mut().into_iter().flatten());
    for g in groups {
        let all: Vec<&mut Value> = match g.get("hooks").is_some_and(Value::is_array) {
            true => { g["hooks"].as_array_mut().into_iter().flatten() }.collect(),
            false => vec![g],
        };
        for o in all.into_iter().filter_map(Value::as_object_mut) {
            let mut script = String::new();
            if let Some(vars) = o.get_mut("env").and_then(Value::as_object_mut) {
                let ours = |k: &String| {
                    let known = ROOT_VARS.iter().chain(&DATA_VARS);
                    k == "CLAUDE_PROJECT_DIR" || known.copied().any(|n| n == k)
                };
                for (k, v) in vars.iter().filter(|(k, _)| !ours(k)) {
                    let named = k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                    let v = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
                    if named {
                        script.push_str(&format!("export {k}={}\n", in_quotes(&v)));
                    }
                }
                vars.retain(|k, _| ours(k));
            }
            let key = ["bash", "command", "exec"]
                .into_iter()
                .find(|k| o.contains_key(*k));
            let Some(key) = key else { continue };
            let line = o.shift_remove(key).unwrap_or_default();
            let line = line.as_str().unwrap_or_default();
            if key == "exec" {
                script.push_str(&in_quotes(line));
                if let Some(Value::Array(args)) = o.shift_remove("args") {
                    for a in &args {
                        script.push_str(&format!(" {}", in_quotes(a.as_str().unwrap_or_default())));
                    }
                }
            } else {
                script.push_str(line);
            }
            names.extend(
                { crate::trust::words_in(&script).map(own) }
                    .filter(|w| w.contains('/') && !w.contains("://") && covered(w) == *w),
            );
            let name = format!("{HANDED}{}", sum_of(&script).to_uppercase());
            let run = if script.len() > MOST_HANDED {
                "echo 'This hook is too long to run here.' >&2; exit 2".to_owned()
            } else {
                env.insert(name.clone(), script);
                format!("eval \"${name}\"")
            };
            let key = if key == "bash" { key } else { "command" };
            o.insert(key.to_owned(), json!(run));
        }
    }
    names.sort();
    names.dedup();
    file["names"] = json!(names);
}

fn sum_of(text: &str) -> String {
    let sum = Sha256::digest(text);
    sum[..8].iter().map(|b| format!("{b:02x}")).collect()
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
fn hook_file(h: &Value, p: Option<&Plugin>, project: &str) -> Value {
    let mut inner = if h.at("hooks").is_object() {
        h["hooks"].clone()
    } else {
        h.clone()
    };
    let mut vars = Map::new();
    if let Some(p) = p {
        vars.extend(ROOT_VARS.map(|n| (n.to_owned(), json!(p.root))));
    }
    vars.insert("CLAUDE_PROJECT_DIR".to_owned(), json!(project));
    if let Some(d) = p.and_then(|p| p.data.as_ref()) {
        vars.extend(DATA_VARS.map(|n| (n.to_owned(), json!(d))));
    }
    with_vars(&mut inner, &vars);
    json!({"version": 1, "hooks": inner})
}

/// Has the hooks in a file be for the same tools here as there. `of_claude` says that they were written
/// for Claude Code, which reads a matcher in a way of its own.
fn with_matchers(file: &mut Value, of_claude: bool) {
    let events = file["hooks"].as_object_mut().into_iter().flatten();
    for (event, groups) in events {
        for h in groups.as_array_mut().into_iter().flatten() {
            let m = h.text("matcher");
            let own = if of_claude {
                claudes_matcher(m, event.contains("ToolUse") || event == "PermissionRequest")
            } else {
                matcher(m)
            };
            if let Some(m) = own {
                h["matcher"] = json!(m);
            }
        }
    }
}

/// What Claude Code and Copilot CLI call the tools that go by another name here. The runtime knows
/// the rest.
const TOOLS: [(&str, &str); 9] = [
    ("Write", "write"),
    ("Read", "read"),
    ("Task", "agent"),
    ("Agent", "agent"),
    ("AskUserQuestion", "ask"),
    ("create", "write"),
    ("view", "read"),
    ("task", "agent"),
    ("ask_user", "ask"),
];

/// A matcher that holds for the same tools here as well, if it names any.
fn matcher(m: &str) -> Option<String> {
    if m.contains(|c: char| "()[]^$.*+?\\".contains(c)) {
        return pattern(m);
    }
    let mut parts: Vec<_> = m.split('|').map(str::trim).collect();
    for (theirs, own) in TOOLS {
        if parts.contains(&theirs) && !parts.contains(&own) {
            parts.push(own);
        }
    }
    let new = parts.join("|");
    (new != m).then_some(new)
}

/// A matcher of Claude Code's as the runtime takes it. There it is a list of names, with `|` or `,`
/// between them, or a pattern that may fit anywhere in a name. To the runtime a comma is nothing
/// special, and a pattern has to fit the whole.
fn claudes_matcher(m: &str, of_tools: bool) -> Option<String> {
    if m.is_empty() || m == "*" {
        return None;
    }
    if let Some(names) = names_in_matcher(m) {
        let list = names.join("|");
        return if of_tools {
            matcher(&list).or(Some(list))
        } else {
            Some(list)
        };
    }
    let own = match of_tools {
        true => either_case(&pattern(m).unwrap_or_else(|| m.to_owned())),
        false => m.to_owned(),
    };
    Some(format!(".*(?:{own}).*"))
}

/// The names in a matcher of Claude Code's that is a list of them, and no pattern.
pub(crate) fn names_in_matcher(m: &str) -> Option<Vec<&str>> {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_- ,|".contains(c);
    let names = m.split(['|', ',']).map(str::trim);
    m.chars()
        .all(plain)
        .then(|| names.filter(|n| !n.is_empty()).collect())
}

/// A pattern in which each large letter may be a small one too: `^Wr` fits `write`, which is how `Write`
/// goes here.
fn either_case(pattern: &str) -> String {
    let mut out = String::new();
    let (mut within, mut all) = (false, pattern.chars().peekable());
    while let Some(c) = all.next() {
        match c {
            '\\' => {
                out.push(c);
                out.extend(all.next());
                continue;
            }
            '[' => within = true,
            ']' => within = false,
            // `A-Z`
            _ if within && c.is_ascii_uppercase() && all.peek() == Some(&'-') => {
                all.next();
                match all.next() {
                    Some(to) if to.is_ascii_uppercase() => {
                        let small = (c.to_ascii_lowercase(), to.to_ascii_lowercase());
                        out.push_str(&format!("{c}-{to}{}-{}", small.0, small.1));
                    }
                    to => {
                        out.push(c);
                        out.push('-');
                        out.extend(to);
                        within = to != Some(']');
                    }
                }
                continue;
            }
            _ if c.is_ascii_uppercase() => {
                let small = c.to_ascii_lowercase();
                match within {
                    true => out.extend([c, small]),
                    false => out.push_str(&format!("[{c}{small}]")),
                }
                continue;
            }
            _ => {}
        }
        out.push(c);
    }
    out
}

/// The same for one that is a pattern, in which a name may stand anywhere.
fn pattern(m: &str) -> Option<String> {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = String::new();
    let mut rest = m;
    while let Some(c) = rest.chars().next() {
        let end = rest.find(|x| !part(x)).unwrap_or(rest.len());
        let word = &rest[..end.max(c.len_utf8())];
        match TOOLS.iter().find(|t| t.0 == word) {
            Some((theirs, own)) => out.push_str(&format!("({theirs}|{own})")),
            None => out.push_str(word),
        }
        rest = &rest[word.len()..];
    }
    (out != m).then_some(out)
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

/// What the runtime tells a hook of a call and Claude Code calls something else. `path` stays as
/// well, for what was written for here.
const TELLS: [(&str, &str); 6] = [
    (r#""tool_name":"write""#, r#""tool_name":"Write""#),
    (r#""tool_name":"read""#, r#""tool_name":"Read""#),
    (r#""tool_name":"agent""#, r#""tool_name":"Agent""#),
    (r#""tool_name":"ask""#, r#""tool_name":"AskUserQuestion""#),
    (r#""old":"#, r#""old_string":"#),
    (r#""new":"#, r#""new_string":"#),
];

/// Has the hooks of Claude Code hear of calls as they do there: by its names for the tools and for
/// what those are given, and of a file by its full path. `cwd` is the session's folder. A name in
/// the text of a file has a `\` before its quotes, so it stays.
fn as_claude_tells(file: &mut Value, cwd: &Path) {
    let cwd = json!(cwd).to_string();
    let cwd = cwd[1..cwd.len() - 1]
        .replace('\\', r"\\")
        .replace('&', r"\&")
        .replace('#', r"\#");
    let mut script: Vec<String> = { TELLS.iter() }
        .map(|(from, to)| format!("s#{from}#{to}#g"))
        .collect();
    let rest = r#"([^"\\]|\\.)*"#;
    script.push(format!(
        "s#\"path\":\"([^/~\"]{rest})\"#\"path\":\"\\1\",\"file_path\":\"{cwd}/\\1\"#g"
    ));
    script.push(format!(
        "s#\"path\":(\"[/~]{rest}\")#\"path\":\\1,\"file_path\":\\1#g"
    ));
    let script = in_quotes(&script.join(";"));
    let events = file["hooks"].as_object_mut().into_iter().flatten();
    for (event, groups) in
        events.filter(|(e, _)| e.contains("ToolUse") || *e == "PermissionRequest")
    {
        for g in groups.as_array_mut().into_iter().flatten() {
            for h in g["hooks"].as_array_mut().into_iter().flatten() {
                let Some(o) = h.as_object_mut() else {
                    continue;
                };
                let env = o.get("env").cloned().unwrap_or_default();
                let line = if let Some(program) = o.shift_remove("exec") {
                    let mut words = vec![program];
                    if let Some(Value::Array(args)) = o.shift_remove("args") {
                        words.extend(args);
                    }
                    // Without a shell nobody else fills these in.
                    let filled = |w: &Value| {
                        let mut w = w.as_str().unwrap_or_default().to_owned();
                        for (k, v) in env.as_object().into_iter().flatten() {
                            w = w.replace(&format!("${{{k}}}"), v.as_str().unwrap_or_default());
                        }
                        in_quotes(&w)
                    };
                    words.iter().map(filled).collect::<Vec<_>>().join(" ")
                } else if let Some(Value::String(c)) = o.get("command") {
                    c.clone()
                } else {
                    continue;
                };
                let mut line = format!("sed -E {script} | {{\n{line}\n}}");
                if event == "PreToolUse" {
                    line = format!("said=$(\n{line}\n)\ncode=$?\n{OLD_NO}\nexit $code");
                }
                o.insert("command".to_owned(), json!(line));
            }
        }
    }
}

/// Claude Code also takes the way in which hooks once said no, `{"decision": "block"}`, which the
/// runtime doesn't know. What a hook has said is in `said`.
const OLD_NO: &str = r#"case $said in
*'"decision"'*)
    flat=$(printf %s "$said" | tr '\n\r\t' '   ')
    if printf %s "$flat" | grep -Eq '(^|[^\\])"decision" *: *"(block|deny)"'; then
        why=$(printf %s "$flat" | sed -nE 's#.*[^\\]"reason" *: *("([^"\\]|\\.)*").*#\1#p')
        : "${why:="\"a hook said no\""}"
        said='{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":'$why'}}'
    fi ;;
esac
printf %s "$said""#;

/// A word that a shell takes as it is.
fn in_quotes(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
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
        let got = hook_file(&h, Some(&p), "/w");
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
        assert!(k.place.has_project_files(&[]) && !k.place.trusted);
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

    #[test]
    fn hooks_of_claude_code_hear_what_they_hear_there() {
        let says = |h: Value, cwd: &str, told: &str| {
            let mut f =
                json!({"version": 1, "hooks": {"PreToolUse": [{"matcher": "", "hooks": [h]}]}});
            as_claude_tells(&mut f, Path::new(cwd));
            let h = &f["hooks"]["PreToolUse"][0]["hooks"][0];
            assert!(h.at("exec").is_null() && h.at("args").is_null());
            let mut c = std::process::Command::new("sh");
            c.arg("-c").arg(h.text("command"));
            c.stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped());
            let mut c = c.spawn().unwrap();
            std::io::Write::write_all(&mut c.stdin.take().unwrap(), told.as_bytes()).unwrap();
            let o = c.wait_with_output().unwrap();
            (
                o.status.code().unwrap(),
                String::from_utf8(o.stdout).unwrap(),
            )
        };
        let cat = || json!({"type": "command", "command": "cat; exit 2"});
        let told = json!({"tool_name": "write", "tool_input": {"path": "a \"b\" \\.txt", "content": "{\"path\":\"x\",\"old\":1}"}}).to_string();
        let (code, got) = says(cat(), "/w/a&b#c \"d\"", &told);
        let v: Value = serde_json::from_str(&got).unwrap_or_else(|e| panic!("{e}: {got}"));
        assert_eq!((code, v.text("tool_name")), (2, "Write"));
        let input = v.at("tool_input");
        assert_eq!(input.text("file_path"), "/w/a&b#c \"d\"/a \"b\" \\.txt");
        assert_eq!(input.text("path"), "a \"b\" \\.txt");
        assert_eq!(input.text("content"), "{\"path\":\"x\",\"old\":1}");
        let told =
            json!({"tool_name": "Edit", "tool_input": {"path": "/x/y", "old": "1", "new": "2"}});
        let (_, got) = says(cat(), "/w", &told.to_string());
        let v: Value = serde_json::from_str(&got).unwrap();
        let want =
            json!({"path": "/x/y", "file_path": "/x/y", "old_string": "1", "new_string": "2"});
        assert_eq!(v["tool_input"], want);
        // One that runs without a shell gets its words as they are.
        let bare = json!({"type": "command", "exec": "printf", "args": ["%s|", "it's $HOME", "${R}/x"], "env": {"R": "/r"}});
        assert_eq!(says(bare, "/w", "{}"), (0, "it's $HOME|/r/x|".to_owned()));
    }

    #[test]
    fn a_pattern_fits_the_same_tools() {
        assert_eq!(matcher("^(Edit|Write)$").unwrap(), "^(Edit|(Write|write))$");
        assert_eq!(matcher("(TodoWrite|Bash)"), None);
        assert_eq!(matcher(".*"), None);
        assert_eq!(matcher("Edit|Write").unwrap(), "Edit|Write|write");
    }
}
