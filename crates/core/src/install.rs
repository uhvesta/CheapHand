//! Puts plugins into cheaphand's folder and takes them out again.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;
use thiserror::Error;

use crate::json::Json;
use crate::plugins::{Plugin, plugins_dir, read_plugin};

#[derive(Debug, Error)]
pub enum InstallError {
    #[error("{from} can't be fetched: {why}")]
    Fetch { from: String, why: String },
    #[error("{0} has no plugin.json or SKILL.md. Name the folder that does, as in OWNER/REPO:PATH")]
    NoPlugin(String),
    #[error("{0} is a marketplace. Pick one of its plugins, as in NAME@{0}: {1}")]
    Market(String, String),
    #[error("There is no plugin {0} in the marketplace {1}")]
    NotOffered(String, String),
    #[error(
        "Nothing says where the plugin {0} came from, so it can't be updated. Remove it and add it again"
    )]
    NoSource(String),
    #[error("There is a plugin {0} already. Remove it first")]
    There(String),
    #[error("There is no plugin {0} in {1}")]
    Unknown(String, PathBuf),
    #[error("{0} can't be written: {1}")]
    Write(PathBuf, std::io::Error),
}

#[derive(Debug, Clone)]
pub struct AddedPlugin {
    pub plugin: Plugin,
    pub at: PathBuf,
    /// It holds programs that run as the user without asking: hooks or MCP servers.
    pub runs: bool,
}

/// Runs a program and gives what it says where it fails.
fn quietly(program: &str, args: &[&std::ffi::OsStr]) -> Result<(), String> {
    let mut c = Command::new(program);
    // It must not stop to ask for a name and a password.
    c.args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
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

/// Copies a plugin into cheaphand's folder: from a folder here, a Git address, or `owner/repo` on
/// GitHub, where `:path` after it names a folder in the repository. `name@` before any of them picks
/// one from the list of a marketplace.
pub fn add_plugin(home: &Path, source: &str) -> Result<AddedPlugin, InstallError> {
    in_work(home, |dir, work| {
        let got = fetch(work, source)?;
        let at = dir.join(&got.plugin.name);
        if at.exists() {
            return Err(InstallError::There(got.plugin.name));
        }
        place(got, at)
    })
}

/// Fetches a plugin again from where it came from. `None` if there is nothing new.
pub fn update_plugin(home: &Path, name: &str) -> Result<Option<AddedPlugin>, InstallError> {
    in_work(home, |dir, work| {
        let at = dir.join(name);
        if !is_own_name(name) || read_plugin(&at).is_none() {
            return Err(InstallError::Unknown(name.to_owned(), dir.to_owned()));
        }
        let source = fs::read_to_string(at.join(SOURCE)).unwrap_or_default();
        if at.is_symlink() || source.trim().is_empty() {
            return Err(InstallError::NoSource(name.to_owned()));
        }
        let got = fetch(work, source.trim())?;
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

/// The plugins in cheaphand's folder that know where they came from.
pub fn updatable_plugins(home: &Path) -> Vec<String> {
    let entries = fs::read_dir(plugins_dir(home))
        .into_iter()
        .flatten()
        .flatten();
    let mut out: Vec<_> = entries
        .filter(|e| e.path().join(SOURCE).is_file() && !e.path().is_symlink())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| is_own_name(n))
        .collect();
    out.sort();
    out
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
    let work = dir.join(format!(".new-{}", std::process::id()));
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
    let runs = !got.plugin.hooks.is_empty() || !got.plugin.mcp.is_empty();
    Ok(AddedPlugin {
        plugin: got.plugin,
        at,
        runs,
    })
}

/// Copies what is at `source` to `work`, and gives the folder in it that `source` names.
fn copy(work: &Path, source: &str) -> Result<PathBuf, InstallError> {
    let mut within = "";
    let local = fs::canonicalize(source).ok().filter(|p| p.is_dir());
    let got = if let Some(from) = &local {
        // Nothing else is worth copying, and it could be a big folder.
        if read_plugin(from).is_none() && offers(from).is_empty() {
            return Err(InstallError::NoPlugin(source.to_owned()));
        }
        quietly("cp", &["-R".as_ref(), from.as_ref(), work.as_ref()])
    } else {
        let address = if source.contains("://") || source.starts_with("git@") {
            source.to_owned()
        } else {
            let (repository, path) = source.split_once(':').unwrap_or((source, ""));
            within = path;
            format!("https://github.com/{repository}")
        };
        let clone = ["clone", "--quiet", "--depth", "1", "--", &address].map(AsRef::as_ref);
        quietly("git", &[&clone[..], &[work.as_ref()]].concat())
    };
    got.map_err(|why| InstallError::Fetch {
        from: source.to_owned(),
        why,
    })?;
    inside(work, within).ok_or_else(|| InstallError::NoPlugin(source.to_owned()))
}

/// The folder `path` of `work`. A path in it, or a link, must not lead out of it.
fn inside(work: &Path, path: &str) -> Option<PathBuf> {
    let work = fs::canonicalize(work).ok()?;
    let at = fs::canonicalize(work.join(path.trim_start_matches('/'))).ok()?;
    (at.is_dir() && at.starts_with(&work)).then_some(at)
}

fn fetch(work: &Path, source: &str) -> Result<Fetched, InstallError> {
    let local =
        |s: &str| fs::canonicalize(s).map_or_else(|_| s.to_owned(), |p| p.display().to_string());
    let picked = source
        .split_once('@')
        .filter(|(n, _)| is_own_name(n) && !n.contains(':') && *n != "git");
    let none = || InstallError::NoPlugin(source.to_owned());
    let (from, kept) = match picked {
        Some((name, market)) => {
            let from = copy(work, market)?;
            (
                from_market(work, &from, name, market)?,
                format!("{name}@{}", local(market)),
            )
        }
        None => (copy(work, source)?, local(source)),
    };
    let Some(plugin) = read_plugin(&from) else {
        let offers = offers(&from);
        let names: Vec<_> = offers.iter().map(|o| o.text("name")).collect();
        return Err(if names.is_empty() {
            none()
        } else {
            InstallError::Market(source.to_owned(), names.join(", "))
        });
    };
    // One without a name has that of the folder it was in, or of what it was fetched from.
    let unnamed = from.file_name().is_some_and(|n| *n == *plugin.name);
    let name = if unnamed && from == fs::canonicalize(work).unwrap_or_default() {
        let base = kept.trim_end_matches('/').trim_end_matches(".git");
        base.rsplit('/').next().unwrap_or("plugin").to_owned()
    } else {
        plugin.name.replace('/', "-")
    };
    let name = name.trim_start_matches('.').to_owned();
    Ok(Fetched {
        plugin: Plugin { name, ..plugin },
        from,
        source: kept,
    })
}

/// What the marketplace at `root` offers.
fn offers(root: &Path) -> Vec<Value> {
    let read = |f: &&str| fs::read_to_string(root.join(f)).ok();
    let text = MARKETS.iter().find_map(read).unwrap_or_default();
    let list: Value = serde_json::from_str(&text).unwrap_or_default();
    list.list("plugins").to_vec()
}

/// The folder of the plugin `name` that the marketplace at `root` lists. It may be in there, or in
/// a repository of its own, which is fetched then.
fn from_market(
    work: &Path,
    root: &Path,
    name: &str,
    market: &str,
) -> Result<PathBuf, InstallError> {
    let all = offers(root);
    let none = || InstallError::NotOffered(name.to_owned(), market.to_owned());
    let offer = all
        .iter()
        .find(|o| o.text("name") == name)
        .ok_or_else(none)?;
    let source = offer.at("source");
    if let Some(path) = source.as_str() {
        return inside(root, path).ok_or_else(none);
    }
    let address = match (source.text("repo"), source.text("url")) {
        ("", "") => return Err(none()),
        ("", url) => url.to_owned(),
        (repository, _) => format!("https://github.com/{repository}"),
    };
    let path = source.text("path").to_owned();
    fs::remove_dir_all(work).map_err(|e| InstallError::Write(work.to_owned(), e))?;
    copy(work, &address)?;
    inside(work, &path).ok_or_else(none)
}

pub fn remove_plugin(home: &Path, name: &str) -> Result<(), InstallError> {
    let dir = plugins_dir(home);
    let at = dir.join(name);
    if !is_own_name(name) || read_plugin(&at).is_none() {
        return Err(InstallError::Unknown(name.to_owned(), dir));
    }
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
        assert_eq!((added.plugin.name.as_str(), added.runs), ("kit", false));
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
        assert!(read_plugin(&plugins_dir(&home).join("a")).is_some());
        assert!(matches!(
            update_plugin(&home, "../home"),
            Err(InstallError::Unknown(..))
        ));
    }
}
