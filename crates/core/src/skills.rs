//! Skills: folders with a `SKILL.md` that opens with a name and a description. The model is told
//! one line for each and reads the file itself when a task calls for it.

use std::fs;
use std::path::{Path, PathBuf};

use serde_yaml_ng::Value as Yaml;

use crate::config::{Config, write_whole};
use crate::core::aside;
use crate::plugins::{DATA_VARS, ROOT_VARS};
use crate::text::{cut, one_line};
use crate::theirs::{Lent, Theirs};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// The path of its `SKILL.md`, or nothing for one that is in the program.
    pub path: PathBuf,
    /// The model is told of it. One that isn't waits for its user, who runs it as `/name`.
    pub told: bool,
    /// The user can run it by its name. One that can't is for the model alone.
    pub named: bool,
    /// Names in its text and what they stand for, since the model reads the file as it is.
    pub knows: Vec<(&'static str, PathBuf)>,
    pub from: SkillFrom,
}

/// Who brings a skill.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SkillFrom {
    #[default]
    User,
    Project,
    /// Cheaphand itself.
    Own,
    /// The plugin of this name.
    Plugin(String),
    /// A plugin that the user has in another program, by the name of that.
    Theirs(&'static str),
}

/// How other tools name a skill's own folder in its text.
const DIR_VAR: &str = "CLAUDE_SKILL_DIR";

/// What the agent hears of a skill of cheaphand's, first of all.
pub(crate) fn started(name: &str) -> String {
    format!("The user started the skill {name}.")
}

impl Skill {
    /// What it says to the agent, without its front matter.
    pub(crate) fn body(&self) -> String {
        let come = || COME.iter().find(|c| c.0 == self.name).map(|c| c.1);
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(_) => come().unwrap_or_default().to_owned(),
        };
        let body = split_front(&text).map_or(text, |(_, body)| body);
        body.trim().to_owned()
    }

    /// The message that starts one of cheaphand's own, with the words of the user's, and the whole
    /// of it: the model knows nothing of it before. Any other is read from its file, as
    /// [`also_named`] says.
    pub fn handed(&self, words: &str) -> Option<String> {
        let own = self.from == SkillFrom::Own;
        own.then(|| {
            let said = format!("/{} {words}", self.name);
            let told = format!("{}\n\n{}", started(&self.name), self.body());
            format!("{}\n\n{}", said.trim_end(), aside(&told))
        })
    }

    /// Remembers what `names` stand for, if its text has them.
    pub(crate) fn know(&mut self, names: &[&'static str], to: &Path) {
        for (n, at) in &mut self.knows {
            if at.as_os_str().is_empty() && names.contains(n) {
                to.clone_into(at);
            }
        }
    }
}

/// The skills that the user names in a message as `/NAME`, wherever that stands in it.
pub(crate) fn named_in<'a>(text: &str, all: &'a [Skill]) -> Vec<&'a Skill> {
    let mut out: Vec<&Skill> = Vec::new();
    for word in text.split_whitespace() {
        let Some(name) = word.strip_prefix('/') else {
            continue;
        };
        let name = name.trim_end_matches(['.', ',', ';', ':', '!', '?', ')']);
        // Elsewhere what a plugin brings goes by /PLUGIN:NAME.
        let own = name.split_once(':').map_or(name, |n| n.1);
        let find = |n: &str| all.iter().find(|s| s.named && s.name == n);
        if let Some(s) = find(name).or_else(|| find(own))
            && s.name != INTENT
            && !out.iter().any(|o| o.name == s.name)
        {
            out.push(s);
        }
    }
    out
}

/// What the agent hears of those, as part of the message.
pub(crate) fn also_named(all: &[&Skill]) -> Option<String> {
    let (own, files): (Vec<&Skill>, Vec<_>) =
        { all.iter().copied() }.partition(|s| s.from == SkillFrom::Own);
    let mut parts = Vec::new();
    if let [s] = files[..] {
        let (name, path) = (&s.name, s.path.display());
        parts.push(format!(
            "The user names the skill {name} in the message. Read {path} before you begin, and go by it."
        ));
    } else if !files.is_empty() {
        let files = files
            .iter()
            .map(|s| format!("\n- {}: {}", s.name, s.path.display()));
        let files: String = files.collect();
        parts.push(format!(
            "The user names these skills in the message. Read the file of each before you begin, and go by all of them.{files}"
        ));
    }
    let own = own
        .iter()
        .map(|s| format!("{}\n\n{}", started(&s.name), s.body()));
    parts.extend(own);
    (!parts.is_empty()).then(|| aside(&parts.join("\n\n")))
}

/// Cheaphand's own, in its folder: what it brings along, and the program by its name.
pub(crate) const OWN: &str = "own";
/// The skill that makes a spec of an intent chat. Only its user starts it.
pub(crate) const INTENT: &str = "intent";
pub(crate) const INTENT_TEXT: &str = include_str!("../skills/intent/SKILL.md");
/// The one that the model is told of, in a line.
const SEARCH: &str = "search-sessions";
/// The skills that come with the program.
const COME: [(&str, &str); 4] = [
    (
        "send-review",
        include_str!("../skills/send-review/SKILL.md"),
    ),
    ("lay-out", include_str!("../skills/lay-out/SKILL.md")),
    (SEARCH, include_str!("../skills/search-sessions/SKILL.md")),
    (INTENT, INTENT_TEXT),
];
/// Beside such a skill, what it said when it was written there.
const CAME: &str = ".came";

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
pub(crate) fn find_skills(
    c: &Config,
    theirs: &Theirs,
    lent: &[Lent],
    cwd: &Path,
    root: &Path,
    trusted: bool,
) -> Vec<Skill> {
    let mut dirs = vec![c.home.join("skills")];
    dirs.extend(c.skill_dirs.iter().cloned());
    dirs.push(c.user_home.join(".agents/skills"));
    dirs.extend([&theirs.copilot, &theirs.claude].map(|d| d.join("skills")));
    dirs.extend(lent.iter().flat_map(|l| l.skill_dirs.iter().cloned()));
    let mut out = Vec::new();
    for d in dirs {
        collect_skills(&d, 0, &mut out);
    }
    if trusted {
        let own = out.len();
        // From the folder up to the repository's root, as others look for them.
        for up in cwd.ancestors().take_while(|d| d.starts_with(root)) {
            for d in PROJECT_DIRS {
                collect_skills(&up.join(d), 0, &mut out);
            }
        }
        for s in &mut out[own..] {
            s.from = SkillFrom::Project;
        }
    }
    out
}

/// The skills that come with the program. The model isn't told of them, and they stand in no file that
/// it could come across: the user starts one, and its text goes along. The exception is [`SEARCH`],
/// which the model may turn to by itself. A skill of the user's own with the same name takes the place
/// of one. Earlier versions wrote all of them into files, and what the user changed there still holds.
pub(crate) fn own_skills(home: &Path) -> Vec<Skill> {
    let all = home.join(OWN).join("skills");
    let own = |(name, text): (&str, &str)| {
        let dir = all.join(name);
        let (at, came) = (dir.join("SKILL.md"), dir.join(CAME));
        let read = |p: &Path| fs::read_to_string(p).ok();
        let now = read(&at);
        let changed = |t: &String| t != text && read(&came).is_some_and(|c| c != *t);
        let theirs = now.as_ref().filter(|t| changed(t));
        let found = name == SEARCH;
        if theirs.is_none() && found {
            let put = |p: &Path| match read(p) {
                Some(t) if t == text => Ok(()),
                _ => write_whole(p, text),
            };
            // Without it the model isn't told of something that it couldn't read.
            fs::create_dir_all(&dir).ok()?;
            put(&at).and_then(|()| put(&came)).ok()?;
        } else if theirs.is_none() && now.is_some() {
            // Each of them, and the folder only once nothing else is in it.
            let _ = fs::remove_file(&at);
            let _ = fs::remove_file(&came);
            let _ = fs::remove_dir(&dir);
            let _ = fs::remove_dir(&all);
        }
        let stands = found || theirs.is_some();
        let path = if stands { at } else { PathBuf::new() };
        let skill = read_skill(theirs.map_or(text, String::as_str), name, &path)?;
        Some(Skill {
            name: name.to_owned(),
            told: found && skill.told,
            from: SkillFrom::Own,
            ..skill
        })
    };
    COME.into_iter().filter_map(own).collect()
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
    let own = dir.join("SKILL.md");
    if depth == 0
        && let Ok(text) = fs::read_to_string(&own)
    {
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
        let skill = read_skill(&text, &name.unwrap_or_default(), &own);
        out.extend(skill.filter(|s| !out.iter().any(|x| x.name == s.name)));
        return;
    }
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

/// The skill in `text`, or `None` when nothing is in it. `dir` names it if nothing else does, and its
/// first line says what it is for.
pub(crate) fn read_skill(text: &str, dir: &str, path: &Path) -> Option<Skill> {
    let text = text.trim_start_matches('\u{feff}');
    let (head, body) = split_front(text).unwrap_or_else(|| (Front::default(), text.to_owned()));
    if head.text.trim().is_empty() && body.trim().is_empty() {
        return None;
    }
    let name = head.get("name");
    let folder = path.parent().unwrap_or(path);
    let mut knows = Vec::new();
    if text.contains(DIR_VAR) {
        knows.push((DIR_VAR, folder.to_owned()));
    }
    let known = ROOT_VARS.iter().chain(&DATA_VARS);
    // `PLUGIN_ROOT` is in the others too, so each is looked for as it is written.
    let used = |n: &&&str| {
        [format!("${{{n}}}"), format!("${n}")]
            .iter()
            .any(|w| text.contains(w))
    };
    knows.extend(known.filter(used).map(|n| (*n, PathBuf::new())));
    Some(Skill {
        told: head.get("disable-model-invocation") != "true",
        named: head.get("user-invocable") != "false",
        knows,
        from: SkillFrom::User,
        name: if name.is_empty() {
            dir.to_owned()
        } else {
            name
        },
        // One line is what the model gets, so a folded description is unfolded.
        description: match one_line(&format!(
            "{} {}",
            head.get("description"),
            head.get("when_to_use")
        )) {
            d if d.is_empty() => {
                let mut first = body
                    .lines()
                    .map(|l| l.trim_start_matches(['#', ' ']).trim());
                cut(first.find(|l| !l.is_empty()).unwrap_or(""), 200)
            }
            d => d,
        },
        path: path.to_owned(),
    })
}

/// The front matter of a Markdown file.
#[derive(Default)]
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
    fn cheaphands_own_stand_in_no_file_but_where_the_user_changed_one() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path();
        let at = |n: &str| home.join("own/skills").join(n).join("SKILL.md");
        let write = |p: &Path, text: &str| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        let find = |n: &str| own_skills(home).into_iter().find(|s| s.name == n).unwrap();
        // Those of earlier versions go: one from before it was known how it came, and one that is as
        // it came.
        write(&at("send-review"), "old");
        write(&at(INTENT), "old");
        write(&at(INTENT).with_file_name(CAME), "old");
        let all = own_skills(home);
        let (told, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|s| s.told);
        assert!(rest.len() == 3 && rest.iter().all(|s| s.named && s.path == Path::new("")));
        // The one that it is told of can be read where the line says.
        assert!(told.len() == 1 && told[0].path == at(SEARCH));
        assert_eq!(names_in(&home.join("own/skills")), [SEARCH]);
        assert!(fs::read_to_string(at(SEARCH)).unwrap().ends_with(COME[2].1));
        let said = find("send-review").handed("the cart").unwrap();
        assert!(said.starts_with("/send-review the cart\n\n<harness>The user started the skill"));
        assert!(said.contains("cheaphand review --title") && !said.contains("description:"));
        // What the user wrote stays, with the next version too, and what else is there.
        let mine = "---\nname: other\ndescription: Mine\n---\nAs I like it.";
        write(&at(INTENT), mine);
        write(&at(INTENT).with_file_name(CAME), "older");
        write(&at("lay-out"), "old");
        write(&at("lay-out").with_file_name("notes"), "x");
        let intent = find(INTENT);
        assert_eq!((intent.description.as_str(), intent.told), ("Mine", false));
        assert_eq!(intent.body(), "As I like it.");
        assert_eq!(fs::read_to_string(at(INTENT)).unwrap(), mine);
        assert!(!at("lay-out").exists() && at("lay-out").with_file_name("notes").exists());
        // Taken away, it is as it comes again.
        fs::remove_file(at(INTENT)).unwrap();
        assert!(find(INTENT).body().starts_with("The user thinks that"));
        assert_eq!(
            read_skill("---\nname: x\n---\ny", "x", &at("x"))
                .unwrap()
                .handed(""),
            None
        );
    }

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
        // Without front matter its folder names it, and its first line says what it is for.
        for t in ["# Ships it\n\nmore", "\u{feff}---\n---\nShips it\nmore"] {
            assert_eq!(read(t), Some(("dir".into(), "Ships it".into())), "{t:?}");
        }
        assert_eq!(read("\n"), None);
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
