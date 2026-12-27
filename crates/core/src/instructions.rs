//! What a repository and the user tell every session: `AGENTS.md` and its kin, the files those
//! name, and instructions for some of the files only.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::place::Place;
use crate::skills::split_front;
use crate::store::in_words;
use crate::theirs::{Kind, Scope, words_of_project};

/// Most bytes of one instructions file that go in the prompt whole.
const MOST: usize = 16_384;
/// How much of a longer one does; the model is told what the rest is about and where it begins.
const HEAD: usize = 8_192;
/// How many headings of the rest are told.
const TOPICS: usize = 20;
/// How deep a file may name others.
const DEEPEST: usize = 5;
/// Folders of instructions, the end of their files' names, and how those say what they are for.
const FOLDERS: [(&str, &str, Kind); 3] = [
    (
        ".github/instructions",
        ".instructions.md",
        Kind::Paths("applyTo"),
    ),
    (".claude/rules", ".md", Kind::Paths("paths")),
    (".cheaphand/rules", ".md", Kind::Paths("paths")),
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Instructions {
    /// Files with what they say, for every task.
    pub always: Vec<(PathBuf, String)>,
    /// Files for work on what fits their patterns.
    pub scoped: Vec<(PathBuf, String)>,
}

/// What there is to say of files that apply in a place and can't be read, so that nobody thinks
/// they are followed.
pub(crate) fn unread(c: &Config, p: &Place) -> Option<String> {
    let mut files = vec![c.home.join("AGENTS.md")];
    files.extend(c.uses.iter().flat_map(|t| c.theirs.words(*t).files));
    let users = files.len();
    if p.trusted {
        files.extend(p.instruction_files());
        for (dir, end, _) in FOLDERS {
            collect(&p.root().join(dir), end, 0, &mut files);
        }
    }
    let bad = |(i, f): (usize, &PathBuf)| {
        if i >= users && p.leaks(c, f) {
            return Some(format!("{} (it leads to where keys are kept)", f.display()));
        }
        let e = fs::read_to_string(f).err()?;
        (e.kind() != ErrorKind::NotFound).then(|| format!("{} ({})", f.display(), in_words(&e)))
    };
    let bad: Vec<_> = files.iter().enumerate().filter_map(bad).collect();
    (!bad.is_empty()).then(|| {
        let bad = bad.join(", ");
        format!("Instructions that can't be read are left out: {bad}.")
    })
}

/// Everything that applies in a place, the user's own first, also in the programs whose setup is
/// used.
pub fn find_instructions(c: &Config, p: &Place) -> Instructions {
    let mut out = Instructions::default();
    out.file(c.home.join("AGENTS.md"), &c.home, &|_| true);
    for t in &c.uses {
        let words = c.theirs.words(*t);
        for f in words.files {
            let within = f.parent().unwrap_or(&f).to_owned();
            out.file(f, &within, &|_| true);
        }
        for d in words.folders {
            out.folder(&d.at, d.end, d.kind, &|_| true);
        }
    }
    out.once(1);
    if !p.trusted {
        return out;
    }
    let fine = |f: &Path| !p.leaks(c, f);
    for f in p.instruction_files() {
        out.file(f, p.root(), &fine);
    }
    for (dir, end, kind) in FOLDERS {
        out.folder(&p.root().join(dir), end, kind, &fine);
    }
    let own = out.always.len();
    for t in &c.uses {
        let words = words_of_project(*t, p);
        for f in words.files {
            out.file(f, p.root(), &fine);
        }
        for d in words.folders {
            out.folder(&d.at, d.end, d.kind, &fine);
        }
    }
    out.once(own);
    out
}

impl Instructions {
    fn file(&mut self, file: PathBuf, within: &Path, fine: &dyn Fn(&Path) -> bool) {
        if fine(&file)
            && let Some(text) = read(&file, within, fine)
        {
            self.always.push((file, text));
        }
    }

    fn folder(&mut self, dir: &Path, end: &str, kind: Kind, fine: &dyn Fn(&Path) -> bool) {
        let mut files = Vec::new();
        collect(dir, end, 0, &mut files);
        files.sort();
        for f in files.into_iter().filter(|f| fine(f)) {
            let Ok(text) = fs::read_to_string(&f) else {
                continue;
            };
            let (scope, body) = match split_front(&text) {
                Some((front, body)) => (kind.scope(&front), body),
                None => (Scope::All, text),
            };
            match scope {
                Scope::Some(s) => self.scoped.push((f, s)),
                Scope::All if !body.trim().is_empty() => {
                    self.always.push((f, cut(body.trim(), None)));
                }
                _ => {}
            }
        }
    }

    /// Some have one file for all of their programs, by a link or as a copy. What says the same as
    /// one before it goes, for all after the first `own`.
    fn once(&mut self, own: usize) {
        let mut at = 0;
        let mut told: Vec<String> = Vec::new();
        self.always.retain(|(_, text)| {
            at += 1;
            let new = at <= own || !told.contains(text);
            told.push(text.clone());
            new
        });
    }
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

/// A text that is too long to give whole ends where a section in its first part does, with a word
/// on what the rest is about. `first` is the line of the file that the text begins on, when it
/// stands there as it is.
fn cut(text: &str, first: Option<usize>) -> String {
    if text.len() <= MOST {
        return text.to_owned();
    }
    let mut fenced = false;
    // Where each line begins, and the heading that it is.
    let mut lines = Vec::new();
    let mut at = 0;
    for l in text.split_inclusive('\n') {
        fenced ^= l.trim_start().starts_with("```");
        let title = l.trim_start_matches('#').trim();
        let heading = !fenced && l.starts_with('#') && !title.is_empty();
        lines.push((at, heading.then_some(title)));
        at += l.len();
    }
    let within = |l: &(usize, Option<&str>)| (HEAD / 2..=HEAD).contains(&l.0);
    let section = lines.iter().rposition(|l| within(l) && l.1.is_some());
    let Some(end) = section.or_else(|| lines.iter().rposition(within)) else {
        // Lines as long as that are no text to go on in by the line.
        let head = text[..text.floor_char_boundary(HEAD)].trim_end();
        return format!(
            "{head}\n\n[This is only the start of the file. Read the rest of it when it may bear on your task.]"
        );
    };
    let rest = &lines[end..];
    let topics: Vec<_> = rest.iter().filter_map(|l| l.1).collect();
    let told = topics.iter().take(TOPICS);
    let mut about = told
        .map(|t| crate::text::cut(t, 60))
        .collect::<Vec<_>>()
        .join("; ");
    if topics.len() > TOPICS {
        about.push_str(&format!("; and {} more", topics.len() - TOPICS));
    }
    if !about.is_empty() {
        about.insert_str(0, ", on: ");
    }
    let from = first.map_or_else(String::new, |f| format!(" from line {}", f + end));
    format!(
        "{}\n\n[This is only the start of the file. {} more lines follow{about}. Read them in the file{from} when they may bear on your task.]",
        text[..lines[end].0].trim_end(),
        rest.len(),
    )
}

/// A file's text with that of the files it names, or nothing for an empty one.
fn read(file: &Path, within: &Path, fine: &dyn Fn(&Path) -> bool) -> Option<String> {
    let mut open = Vec::new();
    let text = with_named(file, within, fine, &mut open)?;
    let whole = fs::read_to_string(file).is_ok_and(|t| t == text);
    let blank = text.len() - text.trim_start().len();
    let first = whole.then(|| 1 + text[..blank].matches('\n').count());
    Some(cut(text.trim(), first)).filter(|t| !t.is_empty())
}

/// A line that is only `@PATH` stands for the text of that file, which has to be inside `within` and
/// `fine` to be told.
fn with_named(
    file: &Path,
    within: &Path,
    fine: &dyn Fn(&Path) -> bool,
    open: &mut Vec<PathBuf>,
) -> Option<String> {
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
                .filter(|f| fs::canonicalize(f).is_ok_and(|f| f.starts_with(&within) && fine(&f)))
                .and_then(|f| with_named(&f, &within, fine, open))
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
    fn what_cannot_be_read_is_told() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        fs::create_dir(&home).unwrap();
        let home = home.display().to_string();
        let c = Config::load(&Env::from([("CHEAPHAND_HOME".into(), home)])).unwrap();
        let p = Place::find(&c, t.path());
        assert_eq!(unread(&c, &p), None);
        fs::write(c.home.join("AGENTS.md"), b"caf\xe9").unwrap();
        let told = unread(&c, &p).unwrap();
        assert!(
            told.contains("AGENTS.md (it isn't text in UTF-8)"),
            "{told}"
        );
    }

    #[test]
    fn of_a_long_file_the_start_is_told_and_what_the_rest_is_about() {
        let part = |t: &str, n: usize| format!("## {t}\n\n{}", "- One of the rules.\n".repeat(n));
        let text = format!(
            "\n# All\n\n{}{}```sh\n# no heading\n```\n{}{}",
            part("Tests", 250),
            part("Style", 200),
            part("Releases", 500),
            part("Names", 10)
        );
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("AGENTS.md");
        fs::write(&file, &text).unwrap();
        let told = read(&file, t.path(), &|_| true).unwrap();
        let (head, word) = told.rsplit_once("\n\n").unwrap();
        assert!(head.starts_with("# All\n\n## Tests"), "{head}");
        assert!(head.ends_with("- One of the rules."), "{head}");
        assert!(told.len() < HEAD + 200, "{}", told.len());
        let from = 1 + text.lines().position(|l| l == "## Style").unwrap();
        let more = text.lines().count() + 1 - from;
        assert_eq!(
            word,
            format!(
                "[This is only the start of the file. {more} more lines follow, on: Style; Releases; Names. Read them in the file from line {from} when they may bear on your task.]"
            )
        );
        // With another file's text in it the numbers of its lines are others.
        fs::write(t.path().join("more.md"), "More.").unwrap();
        fs::write(&file, format!("@more.md\n{text}")).unwrap();
        let told = read(&file, t.path(), &|_| true).unwrap();
        assert!(told.contains("Read them in the file when"), "{told}");
        // Lines without an end, with letters of more than a byte, and text without headings.
        assert!(cut(&"é".repeat(MOST), Some(1)).ends_with("bear on your task.]"));
        let told = cut(&"word\n".repeat(MOST / 4), Some(1));
        assert!(
            told.contains("more lines follow. Read them in the file from line"),
            "{}",
            &told[HEAD - 200..]
        );
        let short = "word\n".repeat(100);
        assert_eq!(cut(&short, Some(1)), short);
    }

    #[test]
    fn no_link_of_a_project_brings_keys() {
        let t = tempfile::tempdir().unwrap();
        let t = t.path().canonicalize().unwrap();
        let root = t.join("p");
        let put = |f: &str, text: &str| {
            let at = t.join(f);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        };
        put("me/.aws/credentials", "KEY");
        put("me/.ssh/id_rsa", "KEY");
        put("home/token", "KEY");
        put("me/rules.md", "Be brief.");
        put("p/.git/HEAD", "");
        for (at, to) in [
            ("AGENTS.md", "me/.aws/credentials"),
            (".github/copilot-instructions.md", "me/rules.md"),
            (".claude/rules/a.md", "me/.ssh/id_rsa"),
            (".claude/skills/a/SKILL.md", "me/.ssh/id_rsa"),
            (".claude/skills/b/SKILL.md", "me/rules.md"),
            (".claude/commands/a.md", "home/token"),
            (".claude/commands/b.md", "me/rules.md"),
            (".github/agents/a.md", "me/.aws/credentials"),
        ] {
            let at = root.join(at);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(t.join(to), at).unwrap();
        }
        let env = Env::from([
            (
                "CHEAPHAND_HOME".into(),
                t.join("home").display().to_string(),
            ),
            ("HOME".into(), t.join("nobody").display().to_string()),
        ]);
        let mut c = Config::load(&env).unwrap();
        c.trust(&root).unwrap();
        let k = crate::kit::Kit::gather(&c, &env, &root);
        let always = find_instructions(&c, &k.place).always;
        let always: Vec<_> = always.iter().map(|a| a.1.as_str()).collect();
        assert_eq!(always, ["Be brief."]);
        let skills = k.skills.iter().filter(|s| s.path.starts_with(&root));
        assert_eq!(skills.map(|s| &*s.name).collect::<Vec<_>>(), ["b"]);
        assert_eq!(
            k.prompts.iter().map(|p| &*p.name).collect::<Vec<_>>(),
            ["b"]
        );
        assert!(k.agents.is_empty(), "{:?}", k.agents);
        assert!(
            k.notes
                .join(" ")
                .contains("AGENTS.md (it leads to where keys are kept)")
        );
    }

    #[test]
    fn no_file_within_a_project_brings_its_keys() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("p");
        for (f, text) in [
            (".git/config", "KEY"),
            (".env", "KEY"),
            ("certs/Server.KEY", "KEY"),
            (
                "AGENTS.md",
                "First\n@.env\n@docs/env.md\n@./docs/../.git/config\n@certs/Server.KEY\n@docs/style.md",
            ),
            ("docs/style.md", "Tabs."),
            (".cheaphand/rules/own.md", "Own."),
            ("sub/a", ""),
        ] {
            let at = root.join(f);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        }
        for (at, to) in [
            ("docs/env.md", "../.env"),
            (".claude/rules/git.md", "../../.git/config"),
            (".claude/skills/a/SKILL.md", "../../../.env"),
            (".claude/commands/a.md", "../../.git/config"),
            (".claude/rules/style.md", "../../docs/style.md"),
            ("sub/CLAUDE.md", "../AGENTS.md"),
        ] {
            let at = root.join(at);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(to, at).unwrap();
        }
        let env = Env::from([
            (
                "CHEAPHAND_HOME".into(),
                t.path().join("home").display().to_string(),
            ),
            ("HOME".into(), t.path().join("nobody").display().to_string()),
        ]);
        let mut c = Config::load(&env).unwrap();
        c.trust(&root).unwrap();
        let k = crate::kit::Kit::gather(&c, &env, &root.join("sub"));
        let always = find_instructions(&c, &k.place).always;
        let always: Vec<_> = always.iter().map(|a| a.1.as_str()).collect();
        let first = "First\n@.env\n@docs/env.md\n@./docs/../.git/config\n@certs/Server.KEY\nTabs.";
        assert_eq!(always, [first, first, "Tabs.", "Own."]);
        assert!(!k.skills.iter().any(|s| s.path.starts_with(&root)));
        assert!(k.prompts.is_empty(), "{:?}", k.prompts);
        let told = k.notes.join(" ");
        assert!(
            told.contains("git.md (it leads to where keys are kept)"),
            "{told}"
        );
    }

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
