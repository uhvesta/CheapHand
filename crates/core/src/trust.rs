//! What a trusted project may do with its files, as they were when the user trusted it. A download
//! that changes them later, such as a `git pull`, was seen by nobody, so what has more power than
//! words waits for another `/trust`: settings, hooks, servers, tools and plugins.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::config::{Config, ConfigError, hold, make_home, read_object, write_whole};
use crate::json::Json;
use crate::place::Place;

/// The files that make commands run without a question, or run something themselves.
const POWERS: [&str; 9] = [
    ".cheaphand/config.json",
    ".cheaphand/hooks",
    ".cheaphand/plugins",
    ".cheaphand/profiles",
    ".cheaphand/tools",
    ".github/hooks",
    ".github/mcp.json",
    ".mcp.json",
    ".vscode/mcp.json",
];

/// Most files that are looked at. With more, nobody could have looked at them either.
const MOST_FILES: usize = 5000;
/// How many versions of a file stay trusted, for one who goes back and forth between branches.
const MOST_VERSIONS: usize = 50;

fn book(home: &Path) -> PathBuf {
    home.join("trust.json")
}

/// Adds the files below `at`, by their paths from `root`, with what they hold.
fn gather(root: &Path, at: &Path, out: &mut Vec<(String, String)>) {
    if out.len() > MOST_FILES {
        return;
    }
    if at.is_dir() {
        let names = fs::read_dir(at).into_iter().flatten().flatten();
        let mut names: Vec<_> = names.map(|e| e.path()).collect();
        names.sort();
        // A link may lead around in a circle.
        let plain = names
            .iter()
            .filter(|n| !(n.is_symlink() && n.is_dir()) && !n.ends_with(".git"));
        plain.for_each(|n| gather(root, n, out));
        // Where such a link goes is a part of what it is.
        for n in names.iter().filter(|n| n.is_symlink() && n.is_dir()) {
            let to = fs::read_link(n).unwrap_or_default();
            out.push((name(root, n), sum(to.as_os_str().as_encoded_bytes())));
        }
    } else if let Ok(bytes) = fs::read(at) {
        out.push((name(root, at), sum(&bytes)));
    }
}

fn name(root: &Path, at: &Path) -> String {
    let at = at.strip_prefix(root).unwrap_or(at);
    at.to_string_lossy().into_owned()
}

fn sum(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn powers(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for p in POWERS {
        gather(root, &root.join(p), &mut out);
    }
    out
}

/// The files of a trusted project that the user hasn't seen as they are now. A project from before
/// this was written down, or below a folder that is trusted, is taken as it is found.
pub(crate) fn changed(home: &Path, place: &Place) -> Vec<String> {
    let now = powers(place.root());
    if now.is_empty() {
        return Vec::new();
    }
    let all = read_object(&book(home)).ok().flatten().unwrap_or_default();
    let Some(known) = all.get(&*place.main.to_string_lossy()) else {
        // Without the book nothing can be told apart, and trust was given.
        let _ = note(home, place, &now);
        return Vec::new();
    };
    let seen = |(file, sum): &&(String, String)| known.texts(file).contains(sum);
    let new = now.iter().filter(|f| !seen(f));
    new.map(|(file, _)| file.clone()).collect()
}

fn note(home: &Path, place: &Place, now: &[(String, String)]) -> Result<(), ConfigError> {
    make_home(home);
    let _held = hold(home);
    let path = book(home);
    let mut all = read_object(&path).ok().flatten().unwrap_or_default();
    let of = all
        .entry(place.main.to_string_lossy().into_owned())
        .or_insert_with(|| json!({}));
    for (file, sum) in now {
        let mut had = of.texts(file);
        had.retain(|s| s != sum);
        had.push(sum.clone());
        let more = had.len().saturating_sub(MOST_VERSIONS);
        had.drain(..more);
        of[file] = json!(had);
    }
    write_whole(&path, &Value::Object(all).to_string())
        .map_err(|source| ConfigError::Write { path, source })
}

impl Config {
    /// Trusts the project around `cwd` with its files as they are now.
    ///
    /// # Errors
    /// If that can't be written down.
    pub fn trust_project(&mut self, cwd: &Path) -> Result<(), ConfigError> {
        let place = Place::find(self, cwd);
        self.trust(place.root())?;
        note(&self.home, &place, &powers(place.root()))
    }
}

/// The line about files that changed.
pub(crate) fn told(changed: &[String]) -> Option<String> {
    let names = match changed {
        [] => return None,
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} more", rest.len()),
    };
    let is = if changed.len() == 1 { "is" } else { "are" };
    Some(format!(
        "{names} {is} not as you trusted {}, so this project's settings, hooks, servers, tools and plugins are left out. Look at what changed; /trust takes it.",
        if changed.len() == 1 { "it" } else { "them" }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Env;
    use crate::kit::Kit;

    #[test]
    fn a_change_waits_for_another_look() {
        let t = tempfile::tempdir().unwrap();
        let t = t.path().canonicalize().unwrap();
        let root = t.join("p");
        let put = |f: &str, text: &str| {
            let at = root.join(f);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        };
        let server = |n: &str| format!(r#"{{"mcpServers": {{"{n}": {{"command": "x"}}}}}}"#);
        put(".git/HEAD", "");
        put(".mcp.json", &server("one"));
        put(".claude/skills/s/SKILL.md", "---\nname: s\n---\n");
        let home = t.join("home").display().to_string();
        let env = Env::from([("CHEAPHAND_HOME".into(), home)]);
        let mut c = Config::load(&env).unwrap();
        c.trust_project(&root).unwrap();
        let look = |c: &Config| Kit::gather(c, &env, &root);
        assert!(look(&c).mcp.contains_key("one") && look(&c).changed.is_empty());

        put(".cheaphand/config.json", r#"{"allow": ["bash"]}"#);
        put(".mcp.json", &server("two"));
        let k = look(&c);
        assert_eq!(k.changed, [".cheaphand/config.json", ".mcp.json"]);
        assert!(k.mcp.is_empty() && k.place.trusted && k.skills.len() == 1);
        let said = k.notes.join(" ");
        assert!(said.contains("config.json and .mcp.json are not as you trusted them"));

        c.trust_project(&root).unwrap();
        assert!(look(&c).mcp.contains_key("two"));
        // What was trusted once stays so, as on another branch.
        put(".mcp.json", &server("one"));
        assert!(look(&c).mcp.contains_key("one"));
        // Words are only words.
        put("AGENTS.md", "rules");
        assert!(look(&c).changed.is_empty());
    }

    #[test]
    fn one_from_before_is_taken_as_it_is_found() {
        let t = tempfile::tempdir().unwrap();
        let t = t.path().canonicalize().unwrap();
        fs::create_dir_all(t.join("code/p/.git")).unwrap();
        fs::write(t.join("code/p/.mcp.json"), "{}").unwrap();
        let home = t.join("home").display().to_string();
        let mut c = Config::load(&Env::from([("CHEAPHAND_HOME".into(), home)])).unwrap();
        c.trust(&t.join("code")).unwrap();
        let place = Place::find(&c, &t.join("code/p"));
        assert!(place.trusted && changed(&c.home, &place).is_empty());
        fs::write(t.join("code/p/.mcp.json"), "{ }").unwrap();
        assert_eq!(changed(&c.home, &place), [".mcp.json"]);
    }
}
