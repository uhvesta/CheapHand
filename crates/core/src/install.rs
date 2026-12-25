//! Puts plugins into cheaphand's folder and takes them out again.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use thiserror::Error;

use crate::plugins::{Plugin, plugins_dir, read_plugin};

#[derive(Debug, Error)]
pub enum InstallError {
    #[error("{from} can't be fetched: {why}")]
    Fetch { from: String, why: String },
    #[error("{0} has no plugin.json or SKILL.md. Name the folder that does, as in OWNER/REPO:PATH")]
    NoPlugin(String),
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

/// Copies a plugin into cheaphand's folder: from a folder here, a Git address, or `owner/repo` on
/// GitHub, where `:path` after it names a folder in the repository.
pub fn add_plugin(home: &Path, source: &str) -> Result<AddedPlugin, InstallError> {
    let dir = plugins_dir(home);
    fs::create_dir_all(&dir).map_err(|e| InstallError::Write(dir.clone(), e))?;
    // In the same folder, so that it can be moved into place.
    let work = dir.join(format!(".new-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    let r = fetch(&dir, &work, source);
    let _ = fs::remove_dir_all(&work);
    r
}

fn fetch(dir: &Path, work: &Path, source: &str) -> Result<AddedPlugin, InstallError> {
    let mut within = "";
    let local = fs::canonicalize(source).ok().filter(|p| p.is_dir());
    let got = if let Some(from) = &local {
        read_plugin(from).ok_or_else(|| InstallError::NoPlugin(source.to_owned()))?;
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
    let from = work.join(within.trim_start_matches('/'));
    // A path in it, or a link, must not lead out of it.
    let inside = fs::canonicalize(&from)
        .ok()
        .zip(fs::canonicalize(work).ok());
    let from = inside.filter(|(f, w)| f.starts_with(w)).map(|(f, _)| f);
    let from = from.ok_or_else(|| InstallError::NoPlugin(source.to_owned()))?;
    let plugin = read_plugin(&from).ok_or_else(|| InstallError::NoPlugin(source.to_owned()))?;
    // One without a name has that of the folder it was in.
    let unnamed = from.file_name().is_some_and(|n| *n == *plugin.name);
    let name = if unnamed && within.is_empty() {
        let base = source.trim_end_matches('/').trim_end_matches(".git");
        base.rsplit('/').next().unwrap_or("plugin").to_owned()
    } else {
        plugin.name.replace('/', "-")
    };
    let name = name.trim_start_matches('.').to_owned();
    let at = dir.join(&name);
    if at.exists() {
        return Err(InstallError::There(name));
    }
    fs::rename(&from, &at).map_err(|e| InstallError::Write(at.clone(), e))?;
    let runs = !plugin.hooks.is_empty() || !plugin.mcp.is_empty();
    Ok(AddedPlugin {
        plugin: Plugin { name, ..plugin },
        at,
        runs,
    })
}

pub fn remove_plugin(home: &Path, name: &str) -> Result<(), InstallError> {
    let dir = plugins_dir(home);
    let at = dir.join(name);
    // A name in that folder, and never a way out of it.
    if name.is_empty() || name.contains('/') || name.starts_with('.') || read_plugin(&at).is_none()
    {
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
}
