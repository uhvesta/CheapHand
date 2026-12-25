//! What a repository and the user tell every session: `AGENTS.md` and its kin, the files those
//! name, and instructions for some of the files only.

use std::fs;
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::place::Place;
use crate::skills::split_front;

/// Most bytes of one instructions file that go in the prompt.
const MOST: usize = 32_768;
/// How deep a file may name others.
const DEEPEST: usize = 5;
/// Folders of instructions, the end of their files' names, and what their files say they are for.
const FOLDERS: [(&str, &str, &str); 3] = [
    (".github/instructions", ".instructions.md", "applyTo"),
    (".claude/rules", ".md", "paths"),
    (".cheaphand/rules", ".md", "paths"),
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Instructions {
    /// Files with what they say, for every task.
    pub always: Vec<(PathBuf, String)>,
    /// Files for work on what fits their patterns.
    pub scoped: Vec<(PathBuf, String)>,
}

/// Everything that applies in a place, the user's own first.
pub fn find_instructions(c: &Config, p: &Place) -> Instructions {
    let mut out = Instructions::default();
    let mut add = |file: PathBuf, within: &Path| {
        if let Some(text) = read(&file, within) {
            out.always.push((file, text));
        }
    };
    add(c.home.join("AGENTS.md"), &c.home);
    if !p.trusted {
        return out;
    }
    for f in p.instruction_files() {
        add(f, p.root());
    }
    for (dir, end, key) in FOLDERS {
        let mut files = Vec::new();
        collect(&p.root().join(dir), end, 0, &mut files);
        files.sort();
        for f in files {
            let Ok(text) = fs::read_to_string(&f) else {
                continue;
            };
            let (scope, body) = match split_front(&text) {
                Some((front, body)) => (front.words(key).join(", "), body),
                None => (String::new(), text),
            };
            if !scope.is_empty() && !["**", "**/*", "*"].contains(&scope.as_str()) {
                out.scoped.push((f, scope));
            } else if !body.trim().is_empty() {
                out.always.push((f, cut(body.trim())));
            }
        }
    }
    out
}

fn collect(dir: &Path, end: &str, depth: usize, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_dir() {
            if depth < DEEPEST {
                collect(&path, end, depth + 1, out);
            }
        } else if e.file_name().to_string_lossy().ends_with(end) {
            out.push(path);
        }
    }
}

fn cut(text: &str) -> String {
    if text.len() <= MOST {
        return text.to_owned();
    }
    let text = text[..text.floor_char_boundary(MOST)].trim_end();
    format!("{text}\n[cut here; the file is longer]")
}

/// A file's text with that of the files it names, or nothing for an empty one.
fn read(file: &Path, within: &Path) -> Option<String> {
    let mut open = Vec::new();
    let text = with_named(file, within, &mut open)?;
    Some(cut(text.trim())).filter(|t| !t.is_empty())
}

/// A line that is only `@PATH` stands for the text of that file, which has to be inside `within`.
fn with_named(file: &Path, within: &Path, open: &mut Vec<PathBuf>) -> Option<String> {
    let real = fs::canonicalize(file).ok()?;
    if open.len() > DEEPEST || open.contains(&real) {
        return None;
    }
    let text = fs::read_to_string(&real).ok()?;
    if !text.lines().any(|l| l.trim_start().starts_with('@')) {
        return Some(text);
    }
    let within = fs::canonicalize(within).ok()?;
    let dir = real.parent()?.to_owned();
    open.push(real);
    let mut fenced = false;
    let lines: Vec<_> = text
        .lines()
        .map(|l| {
            fenced ^= l.trim_start().starts_with("```");
            let named = l
                .trim()
                .strip_prefix('@')
                .filter(|n| !fenced && !n.is_empty());
            named
                .map(|n| dir.join(n))
                .filter(|f| fs::canonicalize(f).is_ok_and(|f| f.starts_with(&within)))
                .and_then(|f| with_named(&f, &within, open))
                .map_or_else(|| l.to_owned(), |t| t.trim_end().to_owned())
        })
        .collect();
    open.pop();
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Env;

    #[test]
    fn files_name_others_and_some_are_for_some_files_only() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("p");
        for (f, text) in [
            (".git/HEAD", ""),
            (
                "CLAUDE.md",
                "First\n@AGENTS.md\n@docs/style.md\n@../secret\n```\n@docs/style.md\n```\n@someone",
            ),
            ("docs/style.md", "Tabs.\n@../CLAUDE.md\n"),
            ("../secret", "no"),
            (
                ".github/instructions/rs.instructions.md",
                "---\napplyTo: \"**/*.rs,**/*.toml\"\n---\nNo unwrap.",
            ),
            (
                ".github/instructions/all.instructions.md",
                "---\napplyTo: '**'\n---\nBe brief.",
            ),
            (".github/instructions/notes.txt", "x"),
            (
                ".claude/rules/web/css.md",
                "---\npaths:\n  - web/**\n  - '*.css'\n---\nUse rem.",
            ),
            (".claude/rules/plain.md", "Plain."),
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
        assert_eq!(
            find_instructions(&c, &Place::find(&c, &root)),
            Instructions::default()
        );
        c.trust(&root).unwrap();
        let i = find_instructions(&c, &Place::find(&c, &root));
        let name = |p: &PathBuf| p.strip_prefix(&root).unwrap().display().to_string();
        let always: Vec<_> = i
            .always
            .iter()
            .map(|(f, t)| (name(f), t.as_str()))
            .collect();
        assert_eq!(
            always,
            [
                (
                    "CLAUDE.md".into(),
                    "First\n@AGENTS.md\nTabs.\n@../CLAUDE.md\n@../secret\n```\n@docs/style.md\n```\n@someone"
                ),
                (
                    ".github/instructions/all.instructions.md".into(),
                    "Be brief."
                ),
                (".claude/rules/plain.md".into(), "Plain."),
            ]
        );
        let scoped: Vec<_> = i
            .scoped
            .iter()
            .map(|(f, t)| (name(f), t.as_str()))
            .collect();
        assert_eq!(
            scoped,
            [
                (
                    ".github/instructions/rs.instructions.md".into(),
                    "**/*.rs,**/*.toml"
                ),
                (".claude/rules/web/css.md".into(), "web/**, *.css"),
            ]
        );
    }
}
