//! Puts plugins into cheaphand's folder and takes them out again.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use thiserror::Error;

use crate::config::{Config, ConfigError};
use crate::files::project_files;
use crate::json::Json;
use crate::plugins::{MANIFESTS, ONLY_NAMED, Plugin, plugins_dir, read_plugin};
use crate::skills::{collect_skills, names_in};
use crate::text::one_line;

#[derive(Debug, Error)]
pub enum InstallError {
    #[error("{from} can't be fetched: {why}")]
    Fetch { from: String, why: String },
    #[error(
        "{0} has no plugin.json and no skills. Name the folder that does, as in OWNER/REPO:PATH"
    )]
    NoPlugin(String),
    #[error("{from} is a marketplace. Pick one of its plugins, as in NAME@{from}: {}", names(.offers))]
    Market { from: String, offers: Vec<Offer> },
    #[error(
        "The marketplace {1} has {0} as {2}, which cheaphand can't fetch. Get it yourself and add its folder"
    )]
    Unfetched(String, String, String),
    #[error("There is no plugin {0} in the marketplace {1}")]
    NotOffered(String, String),
    #[error(
        "Nothing says where the plugin {0} came from, so it can't be updated. Remove it and add it again"
    )]
    NoSource(String),
    #[error("There is no folder {0}")]
    NoFolder(String),
    #[error("There is a plugin {0} already. Remove it first")]
    There(String),
    #[error("There is no plugin {0} in {1}")]
    Unknown(String, PathBuf),
    #[error("{0} can't be written: {1}")]
    Write(PathBuf, std::io::Error),
    #[error(transparent)]
    Config(#[from] ConfigError),
}

/// What a marketplace has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub name: String,
    pub description: String,
}

fn names(offers: &[Offer]) -> String {
    let names: Vec<_> = offers.iter().map(|o| o.name.as_str()).collect();
    names.join(", ")
}

#[derive(Debug, Clone)]
pub struct AddedPlugin {
    pub plugin: Plugin,
    pub at: PathBuf,
}

impl AddedPlugin {
    /// What its user should know before a session loads it.
    pub fn notes(&self) -> Vec<String> {
        let p = &self.plugin;
        let mut out = Vec::new();
        if p.runs() {
            out.push(
                "Its hooks and MCP servers are programs that run as you, without asking."
                    .to_owned(),
            );
        }
        if !p.needs.is_empty() {
            out.push(format!("It needs {} as well.", p.needs.join(", ")));
        }
        if !p.unused.is_empty() {
            out.push(format!(
                "It also brings {}, which cheaphand doesn't use.",
                p.unused.join(" and ")
            ));
        }
        out
    }
}

/// Runs a program and gives what it says where it fails.
fn quietly(program: &str, args: &[&std::ffi::OsStr]) -> Result<(), String> {
    let mut c = Command::new(program);
    // It must not stop to ask for a name and a password.
    c.args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes")
        .stdin(Stdio::null());
    match c.output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_owned()),
        Err(e) => Err(format!("{program} can't be started: {e}")),
    }
}

/// Where a plugin came from, kept in its folder for an update.
const SOURCE: &str = ".cheaphand-source";
/// Where a repository may list the plugins it offers.
const MARKETS: [&str; 3] = [
    ".claude-plugin/marketplace.json",
    ".github/plugin/marketplace.json",
    "marketplace.json",
];

/// Marketplaces that go by a name of their own in Copilot CLI and Claude Code. The first has its
/// plugins put together on a branch, and only their sources on the main one.
const KNOWN: [(&str, &str); 3] = [
    ("awesome-copilot", "github/awesome-copilot#marketplace"),
    (
        "github/awesome-copilot",
        "github/awesome-copilot#marketplace",
    ),
    (
        "claude-plugins-official",
        "anthropics/claude-plugins-official",
    ),
];
/// Where a repository may keep skills that no manifest names.
const LOOSE: [&str; 5] = [
    "skills",
    ".claude/skills",
    ".github/skills",
    ".agents/skills",
    ".",
];

/// Copies a plugin into cheaphand's folder: from a folder here, a Git address, or `owner/repo` on
/// GitHub, where `:path` after it names a folder in the repository and `#branch` a branch or tag.
/// `name@` before any of them picks one from the list of a marketplace. A folder with nothing but
/// skills will do as well.
pub fn add_plugin(home: &Path, source: &str) -> Result<AddedPlugin, InstallError> {
    in_work(home, |dir, work| {
        let got = fetch(home, work, source)?;
        let at = dir.join(&got.plugin.name);
        if at.exists() || own_plugin(home, &got.plugin.name).is_ok() {
            return Err(InstallError::There(got.plugin.name));
        }
        place(got, at)
    })
}

/// Fetches a plugin again from where it came from. `None` if there is nothing new.
pub fn update_plugin(home: &Path, name: &str) -> Result<Option<AddedPlugin>, InstallError> {
    in_work(home, |_, work| {
        let at = own_plugin(home, name)?;
        let source = fs::read_to_string(at.join(SOURCE)).unwrap_or_default();
        if at.is_symlink() || source.trim().is_empty() {
            return Err(InstallError::NoSource(name.to_owned()));
        }
        let got = fetch(home, work, source.trim())?;
        let same = ["-rq", "--exclude", SOURCE, "--exclude", ".git", "--"].map(AsRef::as_ref);
        if quietly(
            "diff",
            &[&same[..], &[at.as_ref(), got.from.as_ref()]].concat(),
        )
        .is_ok()
        {
            return Ok(None);
        }
        let old = work.with_extension("old");
        let _ = fs::remove_dir_all(&old);
        let write = |e| InstallError::Write(at.clone(), e);
        fs::rename(&at, &old).map_err(write)?;
        let placed = place(got, at.clone());
        if placed.is_err() {
            let _ = fs::rename(&old, &at);
        }
        let _ = fs::remove_dir_all(&old);
        placed.map(Some)
    })
}

/// Where the plugin at `root` came from, or nothing for one that was put there by hand.
pub fn plugin_source(root: &Path) -> String {
    let text = fs::read_to_string(root.join(SOURCE)).unwrap_or_default();
    text.trim().to_owned()
}

/// Whether the plugin at `root` is in cheaphand's own folder, from which it can be removed.
pub fn is_own_plugin(home: &Path, root: &Path) -> bool {
    root.parent() == Some(plugins_dir(home).as_path())
}

/// Switches a plugin on or off for new sessions.
pub fn switch_plugin(c: &Config, name: &str, on: bool) -> Result<(), ConfigError> {
    switch(c, "plugins_off", name, on)
}

/// Switches a skill on or off for new sessions.
pub fn switch_skill(c: &Config, name: &str, on: bool) -> Result<(), ConfigError> {
    switch(c, "skills_off", name, on)
}

/// Takes `name` out of the list `key` of what is off, or puts it there.
pub(crate) fn switch(c: &Config, key: &str, name: &str, on: bool) -> Result<(), ConfigError> {
    c.change_key(key, |now| {
        let mut off = now.as_array().cloned().unwrap_or_default();
        off.retain(|n| n != name);
        if !on {
            off.push(name.into());
        }
        if off.is_empty() {
            Value::Null
        } else {
            off.into()
        }
    })
}

/// The plugins in cheaphand's folder that know where they came from.
pub fn updatable_plugins(home: &Path) -> Vec<String> {
    let known = |(_, at): &(String, PathBuf)| !at.is_symlink() && !plugin_source(at).is_empty();
    own_plugins(home).filter(known).map(|p| p.0).collect()
}

/// The plugins in cheaphand's folder by name.
fn own_plugins(home: &Path) -> impl Iterator<Item = (String, PathBuf)> {
    let dir = plugins_dir(home);
    names_in(&dir).into_iter().filter_map(move |n| {
        let at = dir.join(n);
        Some((read_plugin(home, &at)?.name, at))
    })
}

fn own_plugin(home: &Path, name: &str) -> Result<PathBuf, InstallError> {
    own_plugins(home)
        .find(|p| p.0 == name)
        .map(|p| p.1)
        .ok_or_else(|| InstallError::Unknown(name.to_owned(), plugins_dir(home)))
}

/// A name in cheaphand's folder, and never a way out of it.
fn is_own_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && !name.starts_with('.')
}

/// Lets `act` fetch into a folder beside the plugins, from which one can be moved into place.
fn in_work<T>(
    home: &Path,
    act: impl FnOnce(&Path, &Path) -> Result<T, InstallError>,
) -> Result<T, InstallError> {
    let dir = plugins_dir(home);
    fs::create_dir_all(&dir).map_err(|e| InstallError::Write(dir.clone(), e))?;
    // The server may do this for more than one at a time.
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let work = dir.join(format!(".new-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    let r = act(&dir, &work);
    let _ = fs::remove_dir_all(&work);
    r
}

/// A plugin that is fetched and not yet in its place.
struct Fetched {
    plugin: Plugin,
    from: PathBuf,
    source: String,
}

fn place(got: Fetched, at: PathBuf) -> Result<AddedPlugin, InstallError> {
    let write = |e| InstallError::Write(at.clone(), e);
    fs::write(got.from.join(SOURCE), &got.source).map_err(write)?;
    fs::rename(&got.from, &at).map_err(write)?;
    Ok(AddedPlugin {
        plugin: got.plugin,
        at,
    })
}

/// Copies what is at `source` to `work`, and gives the folder in it that `source` names.
fn copy(home: &Path, work: &Path, source: &str) -> Result<PathBuf, InstallError> {
    let mut within = "";
    let local = fs::canonicalize(source).ok().filter(|p| p.is_dir());
    let got = if let Some(from) = &local {
        // Nothing else is worth copying, and it could be a big folder.
        if read_plugin(home, from).is_none() && offers(from).is_empty() && loose(from).is_empty() {
            return Err(InstallError::NoPlugin(source.to_owned()));
        }
        copy_folder(from, work)
    } else if source.starts_with(['/', '.', '~']) {
        return Err(InstallError::NoFolder(source.to_owned()));
    } else {
        let source = KNOWN
            .iter()
            .find(|(n, _)| *n == source)
            .map_or(source, |k| k.1);
        let (rest, branch) = source.split_once('#').unwrap_or((source, ""));
        let address = if rest.contains("://") || rest.starts_with("git@") {
            rest.to_owned()
        } else {
            let (repository, path) = rest.split_once(':').unwrap_or((rest, ""));
            within = path;
            format!("https://github.com/{repository}")
        };
        clone(work, &address, branch, "")
    };
    got.map_err(|why| InstallError::Fetch {
        from: source.to_owned(),
        why,
    })?;
    inside(work, within).ok_or_else(|| InstallError::NoPlugin(source.to_owned()))
}

/// Clones what is now at `address`, on a branch or tag if one is named, or as of a commit.
fn clone(work: &Path, address: &str, branch: &str, commit: &str) -> Result<(), String> {
    // A name that begins like an option is none.
    if [branch, commit].iter().any(|n| n.starts_with('-')) {
        return Err("there is no such branch or commit".to_owned());
    }
    let at = work.to_string_lossy();
    let git = |args: &[&str]| {
        // A connection that has died is given up.
        let slow = ["-c", "http.lowSpeedLimit=1", "-c", "http.lowSpeedTime=30"];
        let all: Vec<&std::ffi::OsStr> = slow.iter().chain(args).map(AsRef::as_ref).collect();
        quietly("git", &all)
    };
    if commit.is_empty() {
        let mut args = vec!["clone", "--quiet", "--depth", "1"];
        if !branch.is_empty() {
            args.extend(["--branch", branch]);
        }
        args.extend(["--", address, &at]);
        return git(&args);
    }
    git(&["init", "--quiet", "--", &at])?;
    git(&[
        "-C", &at, "fetch", "--quiet", "--depth", "1", "--", address, commit,
    ])?;
    git(&["-C", &at, "checkout", "--quiet", "FETCH_HEAD"])
}

/// Copies a folder. Of one that Git keeps, only what Git doesn't ignore, since the rest is what
/// was built there.
fn copy_folder(from: &Path, to: &Path) -> Result<(), String> {
    if !from.join(".git").exists() {
        return quietly("cp", &["-R".as_ref(), from.as_ref(), to.as_ref()]);
    }
    for f in project_files(from) {
        let (a, b) = (from.join(&f), to.join(&f));
        let put = || {
            fs::create_dir_all(b.parent().unwrap_or(to))?;
            match fs::read_link(&a) {
                Ok(link) => std::os::unix::fs::symlink(link, &b),
                Err(_) => fs::copy(&a, &b).map(drop),
            }
        };
        // One that is deleted and not yet committed is still listed.
        if a.symlink_metadata().is_ok() {
            put().map_err(|e| format!("{f}: {e}"))?;
        }
    }
    Ok(())
}

/// The folder `path` of `work`. A path in it, or a link, must not lead out of it.
pub(crate) fn inside(work: &Path, path: &str) -> Option<PathBuf> {
    let work = fs::canonicalize(work).ok()?;
    let at = fs::canonicalize(work.join(path.trim_start_matches('/'))).ok()?;
    (at.is_dir() && at.starts_with(&work)).then_some(at)
}

fn fetch(home: &Path, work: &Path, source: &str) -> Result<Fetched, InstallError> {
    let local =
        |s: &str| fs::canonicalize(s).map_or_else(|_| s.to_owned(), |p| p.display().to_string());
    let picked = source
        .split_once('@')
        .filter(|(n, _)| is_own_name(n) && !n.contains(':') && *n != "git");
    let none = || InstallError::NoPlugin(source.to_owned());
    let (from, kept) = match picked {
        Some((name, market)) => {
            let from = copy(home, work, market)?;
            (
                from_market(home, work, &from, name, market)?,
                format!("{name}@{}", local(market)),
            )
        }
        None => (copy(home, work, source)?, local(source)),
    };
    if read_plugin(home, &from).is_none() {
        let offers = offers(&from);
        if !offers.is_empty() {
            let offer = |o: &Value| Offer {
                name: o.text("name").to_owned(),
                description: one_line(o.text("description")),
            };
            return Err(InstallError::Market {
                from: source.to_owned(),
                offers: offers.iter().map(offer).collect(),
            });
        }
        // Skills alone, as many repositories have them, are a plugin once something says so.
        let dirs = loose(&from);
        if dirs.is_empty() {
            return Err(none());
        }
        write_manifest(&from, &json!({"skills": dirs, ONLY_NAMED: true}))?;
    }
    let plugin = read_plugin(home, &from).ok_or_else(none)?;
    // One without a name has that of the folder it was in, or of what it was fetched from.
    let unnamed = from.file_name().is_some_and(|n| *n == *plugin.name);
    let name = if unnamed && from == fs::canonicalize(work).unwrap_or_default() {
        let base = kept.split('#').next().unwrap_or(&kept);
        let base = base.trim_end_matches('/').trim_end_matches(".git");
        base.rsplit('/').next().unwrap_or("plugin").to_owned()
    } else {
        plugin.name.clone()
    };
    let name = name.trim_start_matches('.').to_owned();
    Ok(Fetched {
        plugin: Plugin { name, ..plugin },
        from,
        source: kept,
    })
}

/// The folders of `root` that hold skills, where nothing says that it is a plugin.
fn loose(root: &Path) -> Vec<&'static str> {
    let has = |d: &str| {
        let mut found = Vec::new();
        collect_skills(&root.join(d), 0, &mut found);
        !found.is_empty()
    };
    let named: Vec<_> = LOOSE[..4].iter().copied().filter(|d| has(d)).collect();
    if named.is_empty() && has(LOOSE[4]) {
        return vec![LOOSE[4]];
    }
    named
}

/// Writes a manifest that goes before any other.
fn write_manifest(root: &Path, m: &Value) -> Result<(), InstallError> {
    let at = root.join(MANIFESTS[0]);
    let write = || {
        fs::create_dir_all(at.parent().unwrap_or(root))?;
        fs::write(&at, m.to_string())
    };
    write().map_err(|e| InstallError::Write(at.clone(), e))
}

/// Where in the marketplace `list` the plugin of an entry is, unless it is somewhere else.
pub(crate) fn placed_at(list: &Value, offer: &Value) -> Option<String> {
    let path = offer.at("source").as_str()?;
    let base = list.at("metadata").text("pluginRoot");
    Some(if base.is_empty() || path.contains('/') || path == "." {
        path.to_owned()
    } else {
        format!("{base}/{path}")
    })
}

/// The list of the marketplace at `root`.
pub(crate) fn market(root: &Path) -> Value {
    let read = |f: &&str| fs::read_to_string(root.join(f)).ok();
    let text = MARKETS.iter().find_map(read).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

/// What the marketplace at `root` offers.
fn offers(root: &Path) -> Vec<Value> {
    market(root).list("plugins").to_vec()
}

/// The parts that an entry of a marketplace may name itself.
const PARTS: [&str; 5] = ["skills", "agents", "commands", "hooks", "mcpServers"];

/// The folder of the plugin `name` that the marketplace at `root` lists. It may be in there, or in
/// a repository of its own, which is fetched then.
fn from_market(
    home: &Path,
    work: &Path,
    root: &Path,
    name: &str,
    from: &str,
) -> Result<PathBuf, InstallError> {
    let list = market(root);
    let none = || InstallError::NotOffered(name.to_owned(), from.to_owned());
    let offer = list
        .list("plugins")
        .iter()
        .find(|o| o.text("name") == name)
        .ok_or_else(none)?;
    let source = offer.at("source");
    let (at, whole) = if let Some(path) = placed_at(&list, offer) {
        let at = inside(root, &path).ok_or_else(none)?;
        let whole = fs::canonicalize(root).is_ok_and(|r| r == at);
        (at, whole)
    } else {
        let address = match (source.text("repo"), source.text("url")) {
            _ if ["npm", "archive", "command", "pip"].contains(&source.text("source")) => {
                return Err(InstallError::Unfetched(
                    name.to_owned(),
                    from.to_owned(),
                    format!("\"{}\"", source.text("source")),
                ));
            }
            ("", "") => return Err(none()),
            ("", url) if url.contains("://") || url.starts_with("git@") => url.to_owned(),
            ("", repository) | (repository, _) => format!("https://github.com/{repository}"),
        };
        fs::remove_dir_all(work).map_err(|e| InstallError::Write(work.to_owned(), e))?;
        clone(work, &address, source.text("ref"), source.text("sha"))
            .map_err(|why| InstallError::Fetch { from: address, why })?;
        (inside(work, source.text("path")).ok_or_else(none)?, false)
    };
    // The entry is the manifest of a plugin that has none, and may add parts to one that has.
    let own = MANIFESTS
        .iter()
        .find_map(|f| fs::read_to_string(at.join(f)).ok())
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let adds = PARTS.iter().any(|k| !offer.at(k).is_null());
    if own.is_none() || adds {
        let mut m = offer.clone();
        // One that is all of the marketplace has only what the entry names.
        if whole && own.is_none() && !offer.at("skills").is_null() {
            m[ONLY_NAMED] = json!(true);
        }
        for (k, v) in own.iter().flat_map(|o| o.as_object()).flatten() {
            m[k] = both(v, offer.at(k));
        }
        write_manifest(&at, &m)?;
    }
    read_plugin(home, &at).map(|_| at).ok_or_else(none)
}

/// A part as a plugin's manifest has it, and what the entry of a marketplace adds. Where the two
/// can't stand side by side, the plugin's own holds.
fn both(own: &Value, more: &Value) -> Value {
    let list = |v: &Value| match v {
        Value::Array(l) => l.clone(),
        v => vec![v.clone()],
    };
    match (own, more) {
        (Value::Array(_), Value::Array(_) | Value::String(_))
        | (Value::String(_), Value::Array(_)) => [list(own), list(more)].concat().into(),
        _ => own.clone(),
    }
}

pub fn remove_plugin(home: &Path, name: &str) -> Result<(), InstallError> {
    let at = own_plugin(home, name)?;
    // It may be a link to where someone works on it.
    let gone = if at.is_symlink() {
        fs::remove_file(&at)
    } else {
        fs::remove_dir_all(&at)
    };
    gone.map_err(|e| InstallError::Write(at, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_comes_and_goes() {
        let t = tempfile::tempdir().unwrap();
        let (home, from) = (t.path().join("home"), t.path().join("mine"));
        fs::create_dir_all(from.join("skills/a")).unwrap();
        fs::write(from.join("plugin.json"), r#"{"name": "kit"}"#).unwrap();
        fs::write(
            from.join("skills/a/SKILL.md"),
            "---\nname: a\ndescription: b\n---\n",
        )
        .unwrap();
        let source = from.display().to_string();
        let added = add_plugin(&home, &source).unwrap();
        assert_eq!(
            (added.plugin.name.as_str(), added.plugin.runs()),
            ("kit", false)
        );
        assert!(added.at.join("skills/a/SKILL.md").exists());
        assert!(matches!(add_plugin(&home, &source), Err(InstallError::There(n)) if n == "kit"));
        for name in ["../home", "", ".", "nope"] {
            assert!(remove_plugin(&home, name).is_err(), "{name}");
        }
        remove_plugin(&home, "kit").unwrap();
        assert_eq!(fs::read_dir(plugins_dir(&home)).unwrap().count(), 0);
        let e = add_plugin(&home, t.path().join("home").to_str().unwrap()).unwrap_err();
        assert!(matches!(e, InstallError::NoPlugin(_)), "{e}");
    }

    #[test]
    fn a_plugin_from_a_repository() {
        let t = tempfile::tempdir().unwrap();
        let from = t.path().join("tools.git");
        fs::create_dir_all(&from).unwrap();
        fs::write(from.join("SKILL.md"), "---\nname: s\ndescription: d\n---\n").unwrap();
        let git = |args: &str| {
            let all = format!("-c user.name=t -c user.email=t@t {args}");
            let ok = Command::new("git")
                .args(all.split(' '))
                .current_dir(&from)
                .output()
                .unwrap();
            assert!(ok.status.success(), "{ok:?}");
        };
        git("init -q");
        git("add .");
        git("commit -q -m x");
        let added = add_plugin(t.path(), &format!("file://{}", from.display())).unwrap();
        assert_eq!(added.plugin.name, "tools");
        let e = add_plugin(t.path(), "file:///nowhere/at/all").unwrap_err();
        assert!(matches!(e, InstallError::Fetch { .. }), "{e}");
    }

    #[test]
    fn a_marketplace_offers_plugins_and_they_are_updated() {
        let t = tempfile::tempdir().unwrap();
        let (home, market) = (t.path().join("home"), t.path().join("market"));
        let write = |f: &str, text: &str| {
            let at = market.join(f);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        };
        write(
            ".claude-plugin/marketplace.json",
            r#"{"plugins": [{"name": "a", "source": "./plugins/a"}, {"name": "out", "source": "../home"}, {"name": "b", "source": {"source": "url", "url": "file:///nowhere"}}]}"#,
        );
        write("plugins/a/plugin.json", r#"{"name": "a", "version": "1"}"#);
        let source = market.display().to_string();
        let e = add_plugin(&home, &source).unwrap_err().to_string();
        assert!(e.ends_with("a, out, b"), "{e}");
        let of = |name: &str| add_plugin(&home, &format!("{name}@{source}"));
        assert!(matches!(of("nope"), Err(InstallError::NotOffered(..))));
        assert!(matches!(of("out"), Err(InstallError::NotOffered(..))));
        assert!(matches!(of("b"), Err(InstallError::Fetch { .. })));
        assert_eq!(of("a").unwrap().plugin.version, "1");
        assert_eq!(updatable_plugins(&home), ["a"]);
        assert!(update_plugin(&home, "a").unwrap().is_none());
        write("plugins/a/plugin.json", r#"{"name": "a", "version": "2"}"#);
        let new = update_plugin(&home, "a").unwrap().unwrap();
        assert_eq!(new.plugin.version, "2");
        assert!(update_plugin(&home, "a").unwrap().is_none());
        // What can't be fetched leaves the plugin as it is.
        fs::remove_dir_all(&market).unwrap();
        assert!(update_plugin(&home, "a").is_err());
        assert!(read_plugin(&home, &plugins_dir(&home).join("a")).is_some());
        assert!(matches!(
            update_plugin(&home, "../home"),
            Err(InstallError::Unknown(..))
        ));
    }

    /// Repositories of skills, marketplaces whose entries are all there is of a plugin, branches
    /// and commits, as they are found in the open.
    #[test]
    fn what_has_no_manifest_is_a_plugin_too() {
        let t = tempfile::tempdir().unwrap();
        let (home, from) = (t.path().join("home"), t.path().join("many"));
        let write = |f: &str, text: &str| {
            let at = from.join(f);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        };
        for n in ["a", "b", "c"] {
            write(
                &format!("skills/{n}/SKILL.md"),
                "---\ndescription: d\n---\n",
            );
        }
        write(".gitignore", "built\n");
        write("built/big", "x");
        let git = |args: &str| {
            let all = format!("-c user.name=t -c user.email=t@t {args}");
            let o = Command::new("git")
                .args(all.split(' '))
                .current_dir(&from)
                .output()
                .unwrap();
            assert!(o.status.success(), "{o:?}");
            String::from_utf8_lossy(&o.stdout).trim().to_owned()
        };
        git("init -q -b main");
        git("add .");
        git("commit -q -m x");
        let first = git("rev-parse HEAD");
        let source = from.display().to_string();
        let a = add_plugin(&home, &source).unwrap();
        assert_eq!((a.plugin.name.as_str(), a.plugin.skills.len()), ("many", 3));
        assert!(!a.at.join("built").exists() && !a.at.join(".git").exists());
        assert!(update_plugin(&home, "many").unwrap().is_none());

        let market = json!({"plugins": [
            {"name": "some", "source": "./", "strict": false, "skills": ["./skills/a", "./skills/b"]},
            {"name": "old", "source": {"source": "git-subdir", "url": format!("file://{source}"), "path": "skills/c", "sha": first}},
            {"name": "far", "source": {"source": "npm", "package": "x"}},
        ]});
        write(".claude-plugin/marketplace.json", &market.to_string());
        git("checkout -q -b next");
        git("add .");
        git("commit -q -m y");
        let of = |n: &str, m: &str| add_plugin(&home, &format!("{n}@{m}"));
        let some = of("some", &format!("file://{source}#next")).unwrap();
        assert_eq!(
            (some.plugin.name.as_str(), some.plugin.skills.len()),
            ("some", 2)
        );
        assert!(update_plugin(&home, "some").unwrap().is_none());
        git("config uploadpack.allowAnySHA1InWant true");
        assert_eq!(of("old", &source).unwrap().plugin.brings(), "1 skill");
        let e = of("far", &source).unwrap_err().to_string();
        assert!(e.contains("npm"), "{e}");
        let e = of("some", &format!("file://{source}#--upload-pack=x")).unwrap_err();
        assert!(matches!(e, InstallError::Fetch { .. }), "{e}");
    }

    #[test]
    fn what_is_switched_off_is_remembered_by_name() {
        let t = tempfile::tempdir().unwrap();
        let env = [("CHEAPHAND_HOME".to_owned(), t.path().display().to_string())].into();
        let load = || Config::load(&env).unwrap();
        switch_plugin(&load(), "a", false).unwrap();
        switch_plugin(&load(), "a", false).unwrap();
        switch_plugin(&load(), "b", false).unwrap();
        switch_skill(&load(), "s", false).unwrap();
        assert_eq!(
            (load().plugins_off, load().skills_off),
            (vec!["a".into(), "b".into()], vec!["s".to_owned()])
        );
        switch_plugin(&load(), "a", true).unwrap();
        switch_skill(&load(), "s", true).unwrap();
        assert_eq!(
            (load().plugins_off, load().skills_off),
            (vec!["b".to_owned()], Vec::new())
        );
    }
}
