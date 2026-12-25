//! Skills: folders with a `SKILL.md` that opens with a name and a description. The model is told
//! one line for each and reads the file itself when a task calls for it.

use std::fs;
use std::path::{Path, PathBuf};

use serde_yaml_ng::Value as Yaml;

use crate::config::Config;
use crate::text::one_line;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// The path of its `SKILL.md`.
    pub path: PathBuf,
}

/// Where a repository keeps skills, relative to its root and to the working directory.
const PROJECT_DIRS: [&str; 4] = [
    ".agents/skills",
    ".github/skills",
    ".claude/skills",
    ".cheaphand/skills",
];
/// Folders in folders are searched this deep.
const MOST_DEPTH: usize = 3;

/// The skills a session in `cwd` is told about; the first of a name wins. The user's own come
/// first, so a repository can't replace one.
pub(crate) fn find_skills(c: &Config, cwd: &Path, root: &Path, trusted: bool) -> Vec<Skill> {
    let mut dirs = vec![c.home.join("skills")];
    dirs.extend(c.skill_dirs.iter().cloned());
    dirs.extend([".agents/skills", ".copilot/skills"].map(|d| c.user_home.join(d)));
    if trusted {
        dirs.extend(PROJECT_DIRS.map(|d| cwd.join(d)));
        if root != cwd {
            dirs.extend(PROJECT_DIRS.map(|d| root.join(d)));
        }
    }
    let mut out = Vec::new();
    for d in dirs {
        collect_skills(&d, 0, &mut out);
    }
    out
}

/// The names in a folder, in order, but the hidden ones.
pub(crate) fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort_unstable();
    names
}

/// Adds the skills under `dir`: a folder that holds a `SKILL.md` is one, any other is searched.
pub(crate) fn collect_skills(dir: &Path, depth: usize, out: &mut Vec<Skill>) {
    for name in names_in(dir) {
        let at = dir.join(&name);
        let file = at.join("SKILL.md");
        match fs::read_to_string(&file) {
            Ok(text) => {
                if let Some(s) = read_skill(&text, &name, &file)
                    && !out.iter().any(|x| x.name == s.name)
                {
                    out.push(s);
                }
            }
            Err(_) if depth < MOST_DEPTH => collect_skills(&at, depth + 1, out),
            Err(_) => {}
        }
    }
}

/// The skill in `text`, or `None` when it has no front matter. `dir` names it if nothing else does.
pub(crate) fn read_skill(text: &str, dir: &str, path: &Path) -> Option<Skill> {
    let (head, _) = split_front(text)?;
    let name = head.get("name");
    Some(Skill {
        name: if name.is_empty() {
            dir.to_owned()
        } else {
            name
        },
        // One line is what the model gets, so a folded description is unfolded.
        description: one_line(&head.get("description")),
        path: path.to_owned(),
    })
}

/// The front matter of a Markdown file.
pub(crate) struct Front {
    text: String,
    yaml: Option<Yaml>,
}

impl Front {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The texts under `key`, one or a list.
    pub fn words(&self, key: &str) -> Vec<String> {
        match self.yaml.as_ref().and_then(|y| y.get(key)) {
            Some(Yaml::Sequence(l)) => l
                .iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect(),
            _ => Some(self.get(key))
                .filter(|t| !t.is_empty())
                .into_iter()
                .collect(),
        }
    }

    /// The text under `key`, or nothing. What isn't valid YAML, such as a description with a bare
    /// colon, is read line by line instead.
    pub fn get(&self, key: &str) -> String {
        match self.yaml.as_ref().and_then(|y| y.get(key)) {
            Some(Yaml::String(s)) => s.clone(),
            Some(Yaml::Number(n)) => n.to_string(),
            Some(Yaml::Bool(b)) => b.to_string(),
            Some(_) => String::new(),
            None if self.yaml.is_some() => String::new(),
            None => {
                let line = |l: &str| {
                    l.strip_prefix(key)?
                        .strip_prefix(':')
                        .map(|v| v.trim().to_owned())
                };
                self.text.lines().find_map(line).unwrap_or_default()
            }
        }
    }
}

/// The front matter and what comes after it; `None` without front matter.
pub(crate) fn split_front(text: &str) -> Option<(Front, String)> {
    let body = text.replace("\r\n", "\n");
    let rest = body.strip_prefix("---\n")?;
    let (head, after) = if let Some(after) = rest.strip_prefix("---") {
        ("", after)
    } else {
        rest.split_once("\n---")?
    };
    let after = after.split_once('\n').map_or("", |(_, a)| a);
    let yaml = serde_yaml_ng::from_str(head).ok().filter(Yaml::is_mapping);
    Some((
        Front {
            text: head.to_owned(),
            yaml,
        },
        after.trim().to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_matter_is_read_even_when_it_isnt_yaml() {
        let read = |t: &str| read_skill(t, "dir", Path::new("p")).map(|s| (s.name, s.description));
        assert_eq!(
            read("---\nname: a\ndescription: >\n  two\n  lines\n---\nbody"),
            Some(("a".into(), "two lines".into()))
        );
        assert_eq!(
            read("---\r\nname: a\r\ndescription: use when: x\r\n---\r\n"),
            Some(("a".into(), "use when: x".into()))
        );
        assert_eq!(
            read("---\ndescription: d\n---"),
            Some(("dir".into(), "d".into()))
        );
        assert_eq!(read("# no front matter"), None);
        assert_eq!(
            split_front("---\na: 1\n---\n\nthe body\n").map(|p| p.1),
            Some("the body".into())
        );
    }

    #[test]
    fn skills_are_found_in_nested_folders_and_the_first_wins() {
        let t = tempfile::tempdir().unwrap();
        for (p, d) in [
            ("one", "first"),
            ("group/two", "second"),
            ("zz/one", "late"),
        ] {
            let at = t.path().join(p);
            fs::create_dir_all(&at).unwrap();
            fs::write(at.join("SKILL.md"), format!("---\ndescription: {d}\n---\n")).unwrap();
        }
        let mut out = Vec::new();
        collect_skills(t.path(), 0, &mut out);
        let got: Vec<_> = out
            .iter()
            .map(|s| (s.name.as_str(), s.description.as_str()))
            .collect();
        assert_eq!(got, [("two", "second"), ("one", "first")]);
    }
}
