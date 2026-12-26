//! The kinds of chats for a page of settings: what each goes by, and changes to it. They are files
//! in the user's own `profiles` folder, each with only what is different, so that the rest gets
//! better with the next version.

use std::fs;
use std::path::{Path, PathBuf};

use cheaphand_protocol::{KindView, KindsView, OwnPrompt, ToolView};
use serde_yaml_ng::{Mapping, Value};

use crate::config::{Config, Env, write_whole};
use crate::kit::Kit;
use crate::profile::{Broken, FIRST, Offered, Profile, Told};
use crate::prompt::{Facts, Prompts};
use crate::settings;
use crate::skills::split_front;
use crate::toolset::Toolset;

/// cheaphand's own tools, for the list to pick from.
const TOOLS: [(&str, &str); 8] = [
    ("read", "Read a file or a picture"),
    ("bash", "Run commands"),
    ("edit", "Change a part of a file"),
    ("write", "Make a file"),
    ("agent", "Hand a task to a sub-agent"),
    ("ask", "Ask you a question"),
    ("custom", "All tools of your own"),
    ("mcp", "All tools of your MCP servers"),
];

/// The text of a profile, as a key.
const PROMPT: &str = "prompt";

const SIDE: &str = "side";
const SIDE_MODEL: &str = "side_model";

fn dir(home: &Path) -> PathBuf {
    home.join("profiles")
}

fn file(home: &Path, name: &str) -> PathBuf {
    dir(home).join(format!("{name}.md"))
}

/// What the user's file of this name says: its keys and its text.
fn read(home: &Path, name: &str) -> Result<Option<(Mapping, String)>, String> {
    let at = file(home, name);
    let text = match fs::read_to_string(&at) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{} can't be read: {e}.", at.display())),
    };
    let wrong = |why: String| format!("{} has to be put right by hand first: {why}.", at.display());
    let (front, body) = split_front(&text).ok_or_else(|| wrong("it has no front matter".into()))?;
    let front = front.text();
    let head = if front.trim().is_empty() {
        Mapping::new()
    } else {
        serde_yaml_ng::from_str(front).map_err(|e| wrong(e.to_string()))?
    };
    Ok(Some((head, body)))
}

fn text_of(head: &Mapping, body: &str) -> Result<String, String> {
    let front = match head.is_empty() {
        true => String::new(),
        false => serde_yaml_ng::to_string(head).map_err(|e| e.to_string())?,
    };
    let end = if body.is_empty() { "" } else { "\n" };
    Ok(format!("---\n{front}---\n{}{end}", body.trim_end()))
}

fn words<T: Copy>(all: &[T], name: impl Fn(T) -> &'static str) -> Vec<String> {
    all.iter().map(|w| name(*w).to_owned()).collect()
}

fn told(t: Told) -> &'static str {
    match t {
        Told::Skills => "skills",
        Told::Instructions => "instructions",
    }
}

fn offered(o: Offered) -> &'static str {
    match o {
        Offered::Chat => "chat",
        Offered::Review => "review",
        Offered::Both => "both",
    }
}

/// The model of side chats and how hard it thinks, where the setting for it names one: that came
/// first, and holds before what the kind says.
fn of_side(c: &Config) -> Option<(String, String)> {
    let all = settings::describe(c).settings;
    let set = all.into_iter().find(|s| s.key == SIDE_MODEL)?.value;
    let mut words = set.split_whitespace().map(str::to_owned);
    Some((words.next()?, words.next().unwrap_or_default()))
}

/// All kinds of chats that there are in this folder, those for sessions first.
pub fn describe_kinds(c: &Config, k: &Kit) -> KindsView {
    let all = &k.profiles;
    let prompts = Prompts::gather(c, k, &Facts::now());
    let given = &all.given;
    let own = |name: &str| match read(&c.home, name) {
        Ok(Some((head, body))) => {
            let keys = head.keys().filter_map(|k| k.as_str().map(str::to_owned));
            let mut keys: Vec<_> = keys.filter(|k| k != "of").collect();
            if !body.trim().is_empty() {
                keys.push(PROMPT.to_owned());
            }
            keys
        }
        _ => Vec::new(),
    };
    let view = |p: &Profile| {
        let mut tools = Toolset::of(p, &all.tools, c.agents, c.questions, &c.tools);
        // As a session has them, so that it says the same of itself.
        (tools.agents, tools.sessions) = (prompts.has_agents(), p.is_main());
        KindView {
            name: p.name.clone(),
            description: p.description.clone(),
            kind: p.kind.clone(),
            models: p.models.clone(),
            offered: if p.is_main() {
                String::new()
            } else {
                offered(p.offered).to_owned()
            },
            model: p.model.clone(),
            effort: p.effort.clone(),
            tools: p.tools.clone(),
            prompt: p.prompt.clone(),
            without: words(&p.without, told),
            sent: prompts.text(p, &tools, &OwnPrompt::default(), ""),
            sizes: {
                prompts
                    .sizes(p, &tools, &OwnPrompt::default(), "", c.bash_timeout)
                    .into_iter()
            }
            .filter(|s| s.1 > 0)
            .collect(),
            given: given.contains(&p.name),
            path: { p.path.as_ref() }.map_or_else(String::new, |p| p.display().to_string()),
            own: own(&p.name),
            wrong: String::new(),
        }
    };
    let mut kinds: Vec<_> = all.list.iter().map(view).collect();
    if let Some((model, effort)) = of_side(c)
        && let Some(k) = kinds.iter_mut().find(|k| k.name == SIDE)
    {
        (k.model, k.effort) = (model, effort);
        k.own.push("model".to_owned());
    }
    let bad = { all.broken.iter() }.filter(|b| b.path.extension().is_some_and(|e| e == "md"));
    kinds.extend(bad.map(|b| KindView {
        name: b.name.clone(),
        kind: b.name.clone(),
        given: given.contains(&b.name),
        path: b.path.display().to_string(),
        wrong: b.why.clone(),
        ..KindView::default()
    }));
    let order = ["full", "side", "intent", "ask"];
    let place = |k: &KindView| {
        let kind = order.iter().position(|o| *o == k.kind);
        let kind = kind.unwrap_or(order.len());
        (kind, k.kind.clone(), !k.leads(), k.name.clone())
    };
    kinds.sort_by_key(place);
    let own_tools = all.tools.iter().map(|t| ToolView {
        name: t.name.clone(),
        about: t.description.lines().next().unwrap_or_default().to_owned(),
    });
    let of_servers = k.mcp.keys().map(|s| ToolView {
        name: format!("{s}/*"),
        about: format!("All tools of the MCP server {s}"),
    });
    let tools = TOOLS.map(|(name, about)| ToolView {
        name: name.to_owned(),
        about: about.to_owned(),
    });
    KindsView {
        dir: dir(&c.home).display().to_string(),
        kinds,
        tools: tools
            .into_iter()
            .chain(own_tools)
            .chain(of_servers)
            .collect(),
    }
}

/// How a key of a kind is written in its file.
fn value_of(key: &str, value: &str) -> Result<Value, String> {
    let list = || {
        let all = value.split([',', '\n']).map(str::trim);
        let all = all
            .filter(|w| !w.is_empty())
            .map(|w| Value::from(w.to_owned()));
        Value::Sequence(all.collect())
    };
    match key {
        "tools" | "models" | "without" => Ok(list()),
        "description" | "model" | "effort" | "offered" | "context" => {
            Ok(Value::from(value.trim().to_owned()))
        }
        "meter" | "mcp_listed" => match value.trim() {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(format!("{key} is true or false.")),
        },
        _ => Err(format!("A kind of chat has no {key:?}.")),
    }
}

/// Puts what the user's file of this name says in place, unless the kind can't be used then.
fn put(
    c: &Config,
    env: &Env,
    cwd: &Path,
    name: &str,
    file_says: Option<(Mapping, String)>,
) -> Result<(), String> {
    let at = file(&c.home, name);
    let was = fs::read_to_string(&at).ok();
    let before = Kit::gather(c, env, cwd).profiles.broken.clone();
    let done = match &file_says {
        Some((head, body)) => {
            let _ = fs::create_dir_all(dir(&c.home));
            write_whole(&at, &text_of(head, body)?)
        }
        None if was.is_some() => fs::remove_file(&at),
        None => Ok(()),
    };
    done.map_err(|e| format!("{} can't be written: {e}.", at.display()))?;
    let k = Kit::gather(c, env, cwd);
    let now = &k.profiles.broken;
    let new = |b: &&Broken| !before.iter().any(|o| o.name == b.name);
    let lacks = |p: &Profile| {
        let tools = Toolset::of(p, &k.profiles.tools, true, true, &[]);
        let why = tools.servers(&k.mcp, &k.servers_off).err()?;
        let (name, path) = (p.name.clone(), at.clone());
        Some(Broken { name, path, why })
    };
    let own = file_says.is_some().then(|| k.profiles.get(name).ok());
    let bad = { now.iter() }.find(new).cloned();
    let Some(why) = bad.or_else(|| lacks(own.flatten()?)) else {
        return Ok(());
    };
    let back = match was {
        Some(text) => write_whole(&at, &text),
        None => fs::remove_file(&at),
    };
    let more = back.map_or_else(
        |e| format!(" And the file can't be put back: {e}."),
        |()| String::new(),
    );
    let who = if why.name == name {
        String::new()
    } else {
        format!("{}: ", why.name)
    };
    Err(format!("That wouldn't work. {who}{}.{more}", why.why))
}

/// Changes one thing about a kind of chat, or without a value takes the user's word on it back. A
/// file that says nothing any more goes.
///
/// # Errors
/// If the kind couldn't be used then, and if the file can't be written.
pub fn set_kind(
    c: &Config,
    env: &Env,
    cwd: &Path,
    name: &str,
    key: &str,
    value: Option<&str>,
) -> Result<(), String> {
    let k = Kit::gather(c, env, cwd);
    let p = k.profiles.get(name)?;
    let (mut head, mut body) = read(&c.home, &p.name)?.unwrap_or_default();
    let was = of_side(c).filter(|_| p.name == SIDE && matches!(key, "model" | "effort"));
    if let Some((model, effort)) = &was {
        head.insert("model".into(), model.clone().into());
        if !effort.is_empty() {
            head.insert("effort".into(), effort.clone().into());
        }
    }
    if key == PROMPT {
        value.unwrap_or_default().trim().clone_into(&mut body);
    } else if let Some(v) = value {
        head.insert(key.into(), value_of(key, v)?);
    } else {
        head.remove(key);
        // How hard it thinks was said of that model.
        if key == "model" {
            head.remove("effort");
        }
    }
    let only_named = head.keys().all(|k| k.as_str() == Some("of"));
    let given = k.profiles.given.contains(&p.name);
    let says = !(given && only_named && body.is_empty());
    put(c, env, cwd, &p.name, says.then_some((head, body)))?;
    if was.is_some() {
        settings::set(c, SIDE_MODEL, "").map_err(|e| format!("{e}."))?;
    }
    Ok(())
}

/// Makes another kind that starts from `of`, or with `models` what that goes by with those.
///
/// # Errors
/// If the name is taken or none, and if the file can't be written.
pub fn add_kind(
    c: &Config,
    env: &Env,
    cwd: &Path,
    name: &str,
    of: &str,
    models: &str,
) -> Result<(), String> {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
    if name.is_empty() || name.len() > 64 || !name.chars().all(plain) {
        return Err("A name has small letters, digits, - and _, such as security.".to_owned());
    }
    let k = Kit::gather(c, env, cwd);
    let taken = |b: &Broken| b.name == name;
    let ours = ["main", "add", "remove"].contains(&name);
    if ours || k.profiles.get(name).is_ok() || k.profiles.broken.iter().any(taken) {
        return Err(format!("There is one called {name} already."));
    }
    let of = if of.is_empty() { "side" } else { of };
    let from = k.profiles.get(of)?;
    let mut head = Mapping::new();
    head.insert("of".into(), of.into());
    if models.trim().is_empty() {
        if from.is_main() {
            head.insert("offered".into(), "chat".into());
        }
    } else {
        head.insert("models".into(), value_of("models", models)?);
    }
    put(c, env, cwd, name, Some((head, String::new())))
}

/// Takes the user's own file of a kind away: one that comes from elsewhere is as it was there.
///
/// # Errors
/// If something else starts from it, or if the file can't be deleted.
pub fn remove_kind(c: &Config, env: &Env, cwd: &Path, name: &str) -> Result<(), String> {
    let k = Kit::gather(c, env, cwd);
    let name = if name == "main" { FIRST } else { name };
    if !k.profiles.given.iter().any(|g| g == name) {
        let on = k
            .profiles
            .list
            .iter()
            .find(|p| p.of == name && p.name != name);
        if let Some(p) = on {
            return Err(format!("{} starts from {name}. Delete that first.", p.name));
        }
    }
    put(c, env, cwd, name, None)?;
    if name == SIDE && of_side(c).is_some() {
        settings::set(c, SIDE_MODEL, "").map_err(|e| format!("{e}."))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Place {
        t: tempfile::TempDir,
        env: Env,
    }

    impl Place {
        fn new() -> Self {
            let t = tempfile::tempdir().unwrap();
            let home = t.path().join("home").display().to_string();
            let env = Env::from([("CHEAPHAND_HOME".into(), home)]);
            Self { t, env }
        }

        fn c(&self) -> Config {
            Config::load(&self.env).unwrap()
        }

        fn all(&self) -> KindsView {
            let c = self.c();
            describe_kinds(&c, &Kit::gather(&c, &self.env, self.t.path()))
        }

        fn kind(&self, name: &str) -> KindView {
            let all = self.all().kinds;
            all.into_iter().find(|k| k.name == name).unwrap()
        }

        fn set(&self, name: &str, key: &str, value: Option<&str>) -> Result<(), String> {
            set_kind(&self.c(), &self.env, self.t.path(), name, key, value)
        }

        fn file(&self, name: &str) -> Option<String> {
            fs::read_to_string(self.t.path().join(format!("home/profiles/{name}.md"))).ok()
        }
    }

    #[test]
    fn a_change_is_a_file_with_only_that_and_goes_with_it() {
        let p = Place::new();
        let names: Vec<_> = p.all().kinds.into_iter().map(|k| k.name).collect();
        assert_eq!(names, ["full", "lean", "side", "intent", "ask"]);
        let was = p.kind("ask");
        assert!(was.leads() && was.given && was.own.is_empty() && was.tokens() > 300);
        assert!(was.sent.contains("Working directory: ") && !was.sent.contains("send-review"));

        p.set("ask", "model", Some("quick")).unwrap();
        assert_eq!(p.file("ask").unwrap(), "---\nmodel: quick\n---\n");
        p.set("ask", "tools", Some("read, bash")).unwrap();
        p.set("ask", "prompt", Some("Say why.\n\n{tools}\n"))
            .unwrap();
        let now = p.kind("ask");
        assert_eq!((now.model.as_str(), now.tools.len()), ("quick", 2));
        assert_eq!(now.own, ["model", "tools", "prompt"]);
        assert!(now.sent.starts_with("Say why.") && now.tokens() < was.tokens());

        // What can't be used isn't kept, and what was there is.
        let e = p.set("ask", "prompt", Some("Keep {context}")).unwrap_err();
        assert!(e.contains("wouldn't work"), "{e}");
        assert!(p.set("ask", "offered", Some("nowhere")).is_err());
        assert!(p.set("ask", "color", Some("red")).is_err());
        let e = p.set("ask", "tools", Some("nosuch/x")).unwrap_err();
        assert!(e.contains("nosuch"), "{e}");
        assert_eq!(p.kind("ask"), now);

        for key in ["model", "tools", "prompt"] {
            p.set("ask", key, None).unwrap();
        }
        assert_eq!((p.kind("ask"), p.file("ask")), (was, None));
    }

    #[test]
    fn the_size_of_a_kind_is_what_its_sessions_send() {
        let p = Place::new();
        let agent = |name: &str| {
            let sizes = p.kind(name).sizes;
            sizes.iter().find(|s| s.0 == "the tool agent").unwrap().1
        };
        // Only sessions can hand something to another one.
        assert_eq!(agent("full"), agent("lean"));
        assert!(agent("full") > agent("side"));
    }

    #[test]
    fn kinds_of_ones_own_come_and_go() {
        let p = Place::new();
        let add = |name: &str, of: &str, models: &str| {
            add_kind(&p.c(), &p.env, p.t.path(), name, of, models)
        };
        let remove = |name: &str| remove_kind(&p.c(), &p.env, p.t.path(), name);
        add("safe", "ask", "").unwrap();
        add("safe-gpt", "safe", "gpt-*").unwrap();
        for (name, of) in [
            ("safe", "ask"),
            ("side", "ask"),
            ("A b", "ask"),
            ("x", "nope"),
        ] {
            assert!(add(name, of, "").is_err(), "{name}");
        }
        let k = p.kind("safe-gpt");
        assert_eq!(
            (k.kind.as_str(), k.models.len(), k.given),
            ("safe", 1, false)
        );
        // One that another starts from stays, and so does what that is.
        assert!(remove("safe").unwrap_err().contains("safe-gpt starts from"));
        remove("safe-gpt").unwrap();
        remove("safe").unwrap();
        assert_eq!(p.all().kinds.len(), 5);
    }

    #[test]
    fn the_older_setting_for_side_chats_shows_and_moves_here() {
        let p = Place::new();
        settings::set(&p.c(), SIDE_MODEL, "quick high").unwrap();
        let k = p.kind("side");
        assert_eq!((k.model.as_str(), k.effort.as_str()), ("quick", "high"));
        p.set("side", "effort", Some("low")).unwrap();
        assert_eq!(
            p.file("side").unwrap(),
            "---\nmodel: quick\neffort: low\n---\n"
        );
        assert_eq!(of_side(&p.c()), None);
    }
}
