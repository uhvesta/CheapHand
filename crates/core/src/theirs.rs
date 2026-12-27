//! What the user has set up in Copilot CLI, Claude Code and Antigravity. The words of the first two,
//! which are skills, commands and named agents, also those of their plugins, are used in any case.
//! The rest, such as servers, hooks and rules, is used once the user says so with `/use-config`, and
//! what starts a program or runs without a question only as it was when they did.

mod cover;
mod rules;
mod seen;
mod setup;
#[cfg(test)]
mod tests;
mod uses;
mod words;

use std::fs;
use std::io::{self, ErrorKind, Read as _};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use rustix::fs::OFlags;
use serde_json::Value;

pub(crate) use self::cover::covered;
pub(crate) use self::rules::{Missing, Source, told};
pub(crate) use self::setup::{Lent, with_env};
pub use self::uses::{UseError, drop_use, look_at_uses, take_use};
pub(crate) use self::uses::{Used, borrow};
pub(crate) use self::words::{Kind, Scope, words_of_project};
use crate::config::Env;
use crate::install::{inside, market, placed_at};
use crate::json::Json;
use crate::plugins::{Plugin, read_entry, read_plugin};

pub(crate) const CLAUDE: &str = "Claude Code";
pub(crate) const COPILOT: &str = "Copilot CLI";

/// Another program whose setup can be used here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Copilot,
    Claude,
    Agy,
}

impl Tool {
    pub const ALL: [Self; 3] = [Self::Copilot, Self::Claude, Self::Agy];

    /// Its name in the settings, which is that of its command.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Copilot => "copilot",
            Self::Claude => "claude",
            Self::Agy => "agy",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Copilot => COPILOT,
            Self::Claude => CLAUDE,
            Self::Agy => "Antigravity",
        }
    }

    /// What a project may hold for it alone, besides words that are read there in any case.
    pub(crate) const fn of_projects(self) -> &'static [&'static str] {
        match self {
            Self::Copilot => &[
                ".github/copilot/settings.json",
                ".github/copilot/settings.local.json",
            ],
            Self::Claude => &[".claude/settings.json", ".claude/settings.local.json"],
            Self::Agy => &[
                ".agents/mcp_config.json",
                ".agents/agents",
                ".agents/rules",
                ".agents/AGENTS.md",
                ".agents/GEMINI.md",
                "GEMINI.md",
            ],
        }
    }

    /// The one that somebody means by this.
    pub fn of(name: &str) -> Option<Self> {
        match name.trim().to_lowercase().as_str() {
            "copilot" | "copilot-cli" | "github-copilot" => Some(Self::Copilot),
            "claude" | "claude-code" => Some(Self::Claude),
            "agy" | "antigravity" => Some(Self::Agy),
            _ => None,
        }
    }
}

/// Where they keep what is the user's own.
#[derive(Debug, Clone, Default)]
pub(crate) struct Theirs {
    pub user_home: PathBuf,
    pub claude: PathBuf,
    /// Where Claude Code has its servers.
    pub claude_json: PathBuf,
    /// Where an organization has its settings for Claude Code, and the files of which only macOS
    /// knows all that is in them.
    pub claude_managed: Vec<PathBuf>,
    pub claude_policies: Vec<PathBuf>,
    pub copilot: PathBuf,
    /// The folder that Antigravity shares with Gemini CLI.
    pub gemini: PathBuf,
}

impl Theirs {
    pub fn of(env: &Env, user_home: &Path) -> Self {
        let named = |key: &str, usual: &str| match env.get(key).filter(|d| !d.is_empty()) {
            Some(d) => PathBuf::from(d),
            None => user_home.join(usual),
        };
        let claude = named("CLAUDE_CONFIG_DIR", ".claude");
        let moved = env.get("CLAUDE_CONFIG_DIR").is_some_and(|d| !d.is_empty());
        let beside = if moved { &claude } else { user_home };
        let policies = Path::new("/Library/Managed Preferences");
        let user = user_home.file_name().unwrap_or_default();
        let policy = "com.anthropic.claudecode.plist";
        Self {
            user_home: user_home.to_owned(),
            claude_json: beside.join(".claude.json"),
            claude,
            claude_managed: vec![
                "/etc/claude-code".into(),
                "/Library/Application Support/ClaudeCode".into(),
            ],
            claude_policies: vec![policies.join(policy), policies.join(user).join(policy)],
            copilot: named("COPILOT_HOME", ".copilot"),
            gemini: user_home.join(".gemini"),
        }
    }

    /// Whatever may be the name of a server that is set up in Copilot CLI, also by its plugins. The
    /// runtime starts all of them with each session, whoever opens it, and takes files that aren't
    /// strictly JSON. So every name in those files counts, for one that is no server's does nothing.
    /// `home` is cheaphand's folder.
    pub fn servers_of_copilot(&self, home: &Path) -> Vec<String> {
        let mut out = names_in_file(&self.copilot.join("mcp-config.json"));
        let mut plugins: Vec<PathBuf> = Vec::new();
        for p in self.of_copilot(home) {
            out.extend(p.mcp.keys().cloned());
            plugins.push(p.root);
        }
        // Whether one is on may be written in a way that isn't understood here.
        let there = self.copilot.join("installed-plugins");
        plugins.extend(folders(&there).iter().flat_map(|m| folders(m)));
        plugins.sort();
        plugins.dedup();
        for p in plugins {
            let own = [".plugin", ".github", ".github/plugin", ".claude-plugin"];
            for d in own.map(|d| p.join(d)).iter().chain([&p]) {
                let files = entries(d).into_iter().filter(|f| f.is_file());
                let json = files.filter(|f| f.extension().is_some_and(|e| e == "json"));
                out.extend(json.flat_map(|f| names_in_file(&f)));
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// The files and folders of which one is there where the program was set up.
    fn marks(&self, tool: Tool) -> Vec<PathBuf> {
        let in_it = |d: &Path, names: &[&str]| names.iter().map(|n| d.join(n)).collect::<Vec<_>>();
        match tool {
            // The runtime makes the folder, too.
            Tool::Copilot => in_it(
                &self.copilot,
                &[
                    "settings.json",
                    "mcp-config.json",
                    "config.json",
                    "permissions-config.json",
                    "copilot-instructions.md",
                    "hooks",
                    "skills",
                    "agents",
                ],
            ),
            Tool::Claude => vec![self.claude_json.clone(), self.claude.clone()],
            Tool::Agy => in_it(&self.gemini, &["antigravity-cli", "config"]),
        }
    }

    /// Its folder, where the program was set up here.
    pub fn found(&self, tool: Tool) -> Option<PathBuf> {
        let there = self.marks(tool).iter().any(|m| m.exists());
        there.then(|| match tool {
            Tool::Copilot => self.copilot.clone(),
            Tool::Claude => self.claude.clone(),
            Tool::Agy => self.gemini.clone(),
        })
    }

    /// The plugins that are on in one of the two, each with whose it is. `home` is cheaphand's own
    /// folder.
    pub fn plugins(&self, home: &Path) -> Vec<(&'static str, Plugin)> {
        let claude = self.of_claude(home, &[]).into_iter().map(|p| (CLAUDE, p));
        let copilot = self.of_copilot(home).into_iter().map(|p| (COPILOT, p));
        let mut out: Vec<(&'static str, Plugin)> = Vec::new();
        for (whose, p) in claude.chain(copilot) {
            if !out.iter().any(|(_, x)| x.name == p.name) {
                out.push((whose, p));
            }
        }
        out
    }

    /// Those of Claude Code but for `torn`, which only some projects have on.
    pub(crate) fn of_claude(&self, home: &Path, torn: &[String]) -> Vec<Plugin> {
        let there = read(&self.claude.join("plugins/installed_plugins.json"));
        let settings = read(&self.claude.join("settings.json"));
        let mut out = Vec::new();
        for (id, installs) in there.members("plugins") {
            if is_off(&settings, id) || torn.contains(id) {
                continue;
            }
            // One for a single project is a matter of that project.
            let all = installs.as_array().map_or(&[][..], Vec::as_slice);
            let Some(i) = all.iter().find(|i| i.text("scope") == "user") else {
                continue;
            };
            let at = Path::new(i.text("installPath"));
            let (name, _) = id.split_once('@').unwrap_or((id, ""));
            out.extend(words(home, at, name, i.at("entryDeclarations")));
        }
        out
    }

    /// Those of Claude Code that are only for some project around `at`. They aren't used here.
    fn elsewhere_of_claude(&self, home: &Path, at: &[&Path], torn: &[String]) -> Vec<Plugin> {
        let there = read(&self.claude.join("plugins/installed_plugins.json"));
        let settings = read(&self.claude.join("settings.json"));
        let mut out = Vec::new();
        for (id, installs) in there.members("plugins") {
            let all = installs.as_array().map_or(&[][..], Vec::as_slice);
            let all_have = all.iter().any(|i| i.text("scope") == "user");
            let torn = torn.contains(id);
            if all_have && !torn && !is_off(&settings, id) {
                continue;
            }
            let (name, _) = id.split_once('@').unwrap_or((id, ""));
            for i in all.iter().filter(|i| torn || i.text("scope") != "user") {
                let of = Path::new(i.text("projectPath"));
                if torn || of.as_os_str().is_empty() || at.contains(&of) {
                    let root = Path::new(i.text("installPath"));
                    out.extend(words(home, root, name, i.at("entryDeclarations")));
                }
            }
        }
        out
    }

    pub(crate) fn of_copilot(&self, home: &Path) -> Vec<Plugin> {
        let there = read(&self.copilot.join("config.json"));
        let settings = read(&self.copilot.join("settings.json"));
        let mut out = Vec::new();
        for i in there.list("installedPlugins") {
            let (name, market) = (i.text("name"), i.text("marketplace"));
            let off = i.at("enabled") == &Value::Bool(false);
            if off || is_off(&settings, &format!("{name}@{market}")) {
                continue;
            }
            out.extend(words(home, Path::new(i.text("cache_path")), name, i));
        }
        // Those of a marketplace that is a folder here are read where they are, and stand in the
        // settings alone.
        for (id, on) in settings.members("enabledPlugins") {
            let Some((name, from)) = id.split_once('@').filter(|_| on == &Value::Bool(true)) else {
                continue;
            };
            let known = settings.at("extraKnownMarketplaces");
            let source = known.at(from).at("source");
            let root = Path::new(source.text("path"));
            if source.text("source") != "directory" || !root.is_absolute() {
                continue;
            }
            let list = market(root);
            let offer = list.list("plugins").iter().find(|o| o.text("name") == name);
            let at = offer.and_then(|o| inside(root, &placed_at(&list, o)?));
            if let (Some(offer), Some(at)) = (offer, at) {
                out.extend(words(home, &at, name, offer));
            }
        }
        out
    }
}

/// Whether the user turned the plugin off.
fn is_off(settings: &Value, id: &str) -> bool {
    settings.at("enabledPlugins").at(id) == &Value::Bool(false)
}

/// The words of the plugin at `root`. `entry` is what its marketplace says of it, which names its
/// skills where the plugin has no manifest.
fn words(home: &Path, root: &Path, name: &str, entry: &Value) -> Option<Plugin> {
    if !root.is_absolute() || !root.is_dir() {
        return None;
    }
    let mut p = read_plugin(home, root).unwrap_or_default();
    if p.root.as_os_str().is_empty() {
        p = read_entry(home, root, name, entry);
    }
    name.clone_into(&mut p.name);
    Some(p)
}

/// The JSON object in a file, which may have comments, or nothing.
fn read(path: &Path) -> Value {
    json_in(path).unwrap_or_default()
}

/// The same, with what is wrong with a file that is there. An empty one has nothing in it.
fn json_in(path: &Path) -> Result<Value, String> {
    object(text_in(path, MOST_OF_USERS)?)
}

/// The same for a file of a project. In one that isn't trusted anything may lie, such as a link to a
/// file elsewhere, which is none of its own.
fn json_of(root: &Path, file: &str, trusted: bool) -> Result<Value, String> {
    let at = root.join(file);
    let real = |p: &Path| fs::canonicalize(p).ok();
    if !trusted
        && let (Some(at), Some(root)) = (real(&at), real(root))
        && !at.starts_with(root)
    {
        return Err("it is a link that leads out of the project".to_owned());
    }
    object(text_in(&at, MOST_OF_PROJECTS)?)
}

fn object(text: Option<String>) -> Result<Value, String> {
    let text = strict(&text.unwrap_or_default());
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| setup::bad(&e))?;
    if v.is_object() {
        Ok(v)
    } else {
        Err("it isn't a JSON object".to_owned())
    }
}

/// Most bytes that are read of a file. Claude Code keeps a lot in one of the user's.
const MOST_OF_USERS: u64 = 64 << 20;
const MOST_OF_PROJECTS: u64 = 4 << 20;

/// What is in a file, or none where there is no such file. Something that never ends, or that
/// somebody would have to write to first, isn't read.
fn text_in(path: &Path, most: u64) -> Result<Option<String>, String> {
    let cant = |e: &io::Error| format!("it can't be read ({})", crate::store::in_words(e));
    let mut how = fs::OpenOptions::new();
    how.read(true)
        .custom_flags(OFlags::NONBLOCK.bits().cast_signed());
    let file = match how.open(path) {
        Ok(f) => f,
        Err(e) if [ErrorKind::NotFound, ErrorKind::NotADirectory].contains(&e.kind()) => {
            // A link to nowhere is no file, but somebody put it there.
            return if path.is_symlink() {
                Err("it is a link that leads nowhere".to_owned())
            } else {
                Ok(None)
            };
        }
        Err(e) => return Err(cant(&e)),
    };
    if !file.metadata().map_err(|e| cant(&e))?.is_file() {
        return Err("it isn't a file".to_owned());
    }
    let mut out = Vec::new();
    { file.take(most + 1) }
        .read_to_end(&mut out)
        .map_err(|e| cant(&e))?;
    if out.len() as u64 > most {
        return Err("it is too large".to_owned());
    }
    String::from_utf8(out)
        .map(Some)
        .map_err(|_| "it isn't text".to_owned())
}

/// The texts in a list, with none where nothing is said. `None` stands for something else, which
/// nobody can go by.
fn texts_of(v: &Value) -> Option<Vec<String>> {
    match v {
        Value::Null => Some(Vec::new()),
        Value::Array(l) => l.iter().map(|x| x.as_str().map(str::to_owned)).collect(),
        _ => None,
    }
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let all = fs::read_dir(dir).into_iter().flatten().flatten();
    all.map(|e| e.path()).collect()
}

fn folders(dir: &Path) -> Vec<PathBuf> {
    let mut all = entries(dir);
    all.retain(|p| p.is_dir());
    all
}

/// All that stands before a colon in a file of JSON, however loosely it is written.
fn names_in_file(path: &Path) -> Vec<String> {
    let text = Some(path)
        .filter(|p| p.is_file())
        .and_then(|p| fs::read(p).ok());
    let text = text.unwrap_or_default();
    names_in_json(&strict(&String::from_utf8_lossy(&text)))
}

fn names_in_json(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let quote = c == '"' || c == '\'';
        let end = if quote {
            past_text(rest)
        } else if c.is_whitespace() {
            // All of it at once: what follows is looked at from here.
            rest.len() - rest.trim_start().len()
        } else if "{}[],:".contains(c) {
            c.len_utf8()
        } else {
            let ends = |c: char| c.is_whitespace() || "{}[],:".contains(c);
            rest.find(ends).unwrap_or(rest.len())
        };
        let (word, after) = rest.split_at(end);
        rest = after;
        if c.is_whitespace() || "{}[],:".contains(c) || !after.trim_start().starts_with(':') {
            continue;
        }
        // One quote at each end, for the name may have some of its own there.
        let bare = word.strip_prefix(c).filter(|_| quote).unwrap_or(word);
        let bare = bare.strip_suffix(c).filter(|_| quote).unwrap_or(bare);
        out.push(serde_json::from_str(&format!("\"{bare}\"")).unwrap_or_else(|_| bare.to_owned()));
    }
    out
}

/// Where the text in quotes ends that `s` begins with.
fn past_text(s: &str) -> usize {
    let quote = s.chars().next().unwrap_or('"');
    let mut escaped = false;
    for (i, c) in s.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            _ if c == quote => return i + c.len_utf8(),
            _ => {}
        }
    }
    s.len()
}

/// JSON as programs take it for their settings, made strict: without comments, and without a comma
/// after the last of a list. Each line stays where it is.
pub(crate) fn strict(text: &str) -> String {
    let mut out = String::new();
    // Where a comma stands in `out` after which nothing came yet.
    let mut comma = None;
    let mut rest = text.trim_start_matches('\u{feff}');
    while let Some(c) = rest.chars().next() {
        let end = if c == '"' {
            past_text(rest)
        } else if rest.starts_with("//") {
            rest.find(['\n', '\r']).unwrap_or(rest.len())
        } else if let Some(said) = rest.strip_prefix("/*") {
            said.find("*/").map_or(rest.len(), |at| at + 4)
        } else {
            c.len_utf8()
        };
        let (part, after) = rest.split_at(end);
        rest = after;
        if c == '/' && end > 1 {
            out.push(' ');
            out.extend(part.matches('\n'));
            continue;
        }
        if (c == '}' || c == ']')
            && let Some(at) = comma
        {
            out.replace_range(at..=at, " ");
        }
        if c == ',' {
            comma = Some(out.len());
        } else if !c.is_whitespace() {
            comma = None;
        }
        out.push_str(part);
    }
    out
}

#[cfg(test)]
mod plugin_tests {
    use serde_json::json;

    use super::*;

    struct Home(tempfile::TempDir);

    impl Home {
        fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }

        fn at(&self, f: &str) -> String {
            self.0.path().join(f).display().to_string()
        }

        fn put(&self, f: &str, text: &str) {
            let at = self.0.path().join(f);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        }

        fn skill(&self, dir: &str, name: &str) {
            let text = format!("---\nname: {name}\ndescription: d\n---\nDo.\n");
            self.put(&format!("{dir}/skills/{name}/SKILL.md"), &text);
        }

        /// The skills of each plugin that is found, with whose it is.
        fn found(&self) -> Vec<(&'static str, String, Vec<String>)> {
            let theirs = Theirs::of(&Env::default(), self.0.path());
            let names = |p: &Plugin| p.skills.iter().map(|s| s.name.clone()).collect();
            let all = theirs.plugins(&self.0.path().join(".cheaphand"));
            all.iter()
                .map(|(w, p)| (*w, p.name.clone(), names(p)))
                .collect()
        }
    }

    /// The files are as `claude plugin install` (2.1.358) leaves them.
    #[test]
    fn plugins_of_claude_code() {
        let h = Home::new();
        assert!(h.found().is_empty());
        let cache = ".claude/plugins/cache";
        h.skill(&format!("{cache}/notes/notes/0.3.5"), "jot");
        h.put(
            &format!("{cache}/notes/notes/0.3.5/.claude-plugin/plugin.json"),
            r#"{"name": "notes", "skills": ["./skills/jot"]}"#,
        );
        // Its marketplace says which skills are its own, for it has no manifest.
        for s in ["x", "y", "other"] {
            h.skill(&format!("{cache}/sk/docs/unknown"), s);
        }
        h.skill(&format!("{cache}/two/off/1"), "off");
        h.skill(&format!("{cache}/two/one/1"), "one");
        let at = |scope: &str, p: &str, more: Value| {
            let at = h.at(&format!("{cache}/{p}"));
            json!([{"scope": scope, "installPath": at, "entryDeclarations": more}])
        };
        let there = json!({"version": 2, "plugins": {
            "docs@sk": at("user", "sk/docs/unknown", json!({"strict": false, "skills": ["./skills/x", "./skills/y"]})),
            "gone@two": at("user", "two/gone/1", json!({})),
            "notes@notes": at("user", "notes/notes/0.3.5", json!({"strict": true})),
            "off@two": at("user", "two/off/1", json!({})),
            "one@two": at("project", "two/one/1", json!({})),
        }});
        h.put(".claude/plugins/installed_plugins.json", &there.to_string());
        let on =
            json!({"enabledPlugins": {"notes@notes": true, "docs@sk": true, "off@two": false}});
        h.put(".claude/settings.json", &on.to_string());
        let names = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            h.found(),
            [
                (CLAUDE, "docs".to_owned(), names(&["x", "y"])),
                (CLAUDE, "notes".to_owned(), names(&["jot"])),
            ]
        );
    }

    /// The same for Copilot CLI: one that was copied, and one that is read from a folder here.
    #[test]
    fn plugins_of_copilot_cli() {
        let h = Home::new();
        h.skill(".copilot/installed-plugins/_direct/a-1", "aa");
        h.skill(".copilot/installed-plugins/m/b", "bb");
        let copied = |p: &str| h.at(&format!(".copilot/installed-plugins/{p}"));
        let there = json!({"installedPlugins": [
            {"name": "a", "marketplace": "", "cache_path": copied("_direct/a-1"), "enabled": true},
            {"name": "b", "marketplace": "m", "cache_path": copied("m/b"), "enabled": false},
        ]});
        h.put(
            ".copilot/config.json",
            &format!("// This file is managed automatically.\n{there}"),
        );
        let local = ".copilot/local-plugins/notes";
        h.skill(local, "jot");
        h.put(&format!("{local}/plugin.json"), r#"{"name": "notes"}"#);
        h.put(
            &format!("{local}/.github/plugin/marketplace.json"),
            r#"{"name": "notes", "plugins": [{"name": "notes", "source": "./"}, {"name": "out", "source": "../../.."}]}"#,
        );
        let settings = json!({
            "extraKnownMarketplaces": {
                "notes": {"source": {"source": "directory", "path": h.at(local)}},
                "far": {"source": {"source": "github", "repo": "a/b"}},
            },
            "enabledPlugins": {"notes@notes": true, "out@notes": true, "x@far": true},
        });
        h.put(".copilot/settings.json", &settings.to_string());
        assert_eq!(
            h.found(),
            [
                (COPILOT, "a".to_owned(), vec!["aa".to_owned()]),
                (COPILOT, "notes".to_owned(), vec!["jot".to_owned()]),
            ]
        );
    }

    #[test]
    fn json_with_comments_is_read_as_programs_do() {
        let loose = "\u{feff}/* mine */ {\n  // one\n  \"a\": \"// no /* , ] \\\" \", // two\n  \"b\": [1, 2, /* x\n */ ],\n} // end";
        let v: Value = serde_json::from_str(&strict(loose)).unwrap();
        assert_eq!(v, json!({"a": "// no /* , ] \" ", "b": [1, 2]}));
        assert_eq!(strict(loose).matches('\n').count(), 5);
        // What nobody can read may name a server all the same.
        let bad = "{\"mcpServers\": {\"a b\" /* c */ : {\"command\": 'x:y'}, 'd': {}, e_1: {}, \"\\u0066\": oops";
        let want = ["mcpServers", "a b", "command", "d", "e_1", "f"];
        assert_eq!(names_in_json(&strict(bad)), want);
        assert_eq!(names_in_json(r#"{"\"ab\"": 1}"#), ["\"ab\""]);
        let v: Value =
            serde_json::from_str(&strict("{\"a\": 1 // x\r, \"b\": 2 /*/ , */}")).unwrap();
        assert_eq!(v, json!({"a": 1, "b": 2}));
    }

    #[test]
    fn a_large_file_is_read_at_once() {
        let blanks = " ".repeat(2_000_000);
        let from = std::time::Instant::now();
        assert_eq!(
            names_in_json(&format!("{{{blanks}\"a\"{blanks}: 1}}")),
            ["a"]
        );
        assert!(from.elapsed().as_secs() < 5, "{:?}", from.elapsed());
    }
}
