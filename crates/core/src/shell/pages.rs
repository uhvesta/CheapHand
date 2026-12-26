//! What a session wrote down for its model to look things up in: what was said in the session that a
//! chat is beside, what a compacted conversation held, and long texts that the user pasted. It lies
//! in cheaphand's own folder, where everything else is asked about. The files of a skill may lie in
//! such a place too, and are there to be read.

use std::fs;
use std::path::{Path, PathBuf};

use super::places::{Around, Kept};
use super::{Script, Word};

/// Stands for such a file while a command is judged: one that anybody may read, and not write.
const STANDS: &str = "/usr/share/page.md";

/// Whether `text` is the plain path of such a file of the session that keeps its things in `dir`.
pub(crate) fn is_page(text: &str, dir: &Path) -> bool {
    let path = Path::new(text);
    let Ok(rest) = path.strip_prefix(dir) else {
        return false;
    };
    let rest = rest.to_string_lossy();
    let pill = rest
        .strip_prefix("pills/")
        .and_then(|n| n.strip_suffix(".md"));
    let paste = rest
        .strip_prefix("pastes/")
        .and_then(|n| n.strip_suffix(".txt"));
    let named = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    // Written out in full, and no link to anything else.
    dir.is_absolute()
        && path == dir.join(&*rest).as_path()
        && text.len() == dir.as_os_str().len() + 1 + rest.len()
        && (matches!(&*rest, "said.md" | "above.md") || pill.or(paste).is_some_and(named))
        && dir
            .canonicalize()
            .is_ok_and(|d| path.canonicalize().is_ok_and(|p| p == d.join(&*rest)))
}

/// Most entries of a skill's folder that are looked at.
const MOST_SEEN: usize = 2000;

/// Whether `text` is the full path of a file in one of the folders of `skills`, or of a folder there,
/// that has nothing to do with keys and leads nowhere else.
pub(crate) fn is_of_skill(text: &str, skills: &[PathBuf]) -> bool {
    let path = Path::new(text);
    // As it is written: `a/../b` and `a//b` aren't looked at.
    let plain = path.is_absolute() && path.components().as_path().as_os_str().len() == text.len();
    if !plain || text.split('/').any(|p| p == ".." || p == ".") {
        return false;
    }
    skills.iter().any(|dir| {
        let Ok(rest) = path.strip_prefix(dir) else {
            return false;
        };
        let (Ok(dir), Ok(to)) = (dir.canonicalize(), path.canonicalize()) else {
            return false;
        };
        let rest = rest.to_string_lossy();
        if to.is_dir() {
            let mut left = MOST_SEEN;
            return to.starts_with(&dir) && is_clean(&to, &Around::of(&rest), &dir, &mut left);
        }
        let (dirs, name) = rest.rsplit_once('/').unwrap_or(("", &rest));
        to.starts_with(&dir) && Around::of(dirs).keeps(name, &to) == Kept::No
    })
}

/// Whether nothing below `at` is a place with keys or leads out of `top`.
fn is_clean(at: &Path, around: &Around, top: &Path, left: &mut usize) -> bool {
    if around.is_all() {
        return false;
    }
    fs::read_dir(at).into_iter().flatten().flatten().all(|e| {
        *left = left.saturating_sub(1);
        let (path, name) = (e.path(), e.file_name());
        let name = name.to_string_lossy();
        let Ok(kind) = e.file_type() else {
            return false;
        };
        *left > 0
            && if kind.is_dir() {
                is_clean(&path, &around.below(&name), top, left)
            } else {
                path.canonicalize().is_ok_and(|p| p.starts_with(top))
                    && !path.is_dir()
                    && around.keeps(&name, &path) == Kept::No
            }
    })
}

/// The script and its text with every file that `is_page` says is such a one as one that anybody may
/// read, if there is any.
pub(crate) fn without_pages(
    s: &Script,
    text: &str,
    is_page: impl Fn(&str) -> bool,
) -> Option<(Script, String)> {
    let (mut s, mut text, mut any) = (s.clone(), text.to_owned(), false);
    let mut change = |w: &mut Word| {
        if !w.dynamic && !w.glob && !w.braces && is_page(&w.text) {
            text = text.replace(&w.text, STANDS);
            STANDS.clone_into(&mut w.text);
            any = true;
        }
    };
    for c in &mut s.commands {
        c.words.iter_mut().for_each(&mut change);
        c.redirects.iter_mut().for_each(|r| change(&mut r.target));
    }
    any.then_some((s, text))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;

    use super::super::parse;
    use super::*;

    #[test]
    fn only_these_files_and_only_as_they_are() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join(".cheaphand/sessions/1");
        fs::create_dir_all(dir.join("pills")).unwrap();
        fs::create_dir_all(dir.join("pastes")).unwrap();
        for f in ["said.md", "pills/a1.md", "pastes/a1.txt", "session.json"] {
            fs::write(dir.join(f), "").unwrap();
        }
        symlink("/etc/shadow", dir.join("pills/b2.md")).unwrap();
        let at = |p: &str| format!("{}/{p}", dir.display());
        assert!(is_page(&at("said.md"), &dir) && is_page(&at("pills/a1.md"), &dir));
        assert!(is_page(&at("pastes/a1.txt"), &dir) && !is_page(&at("pastes/a1.md"), &dir));
        for p in [
            "session.json",
            "pills/b2.md",
            "pills/c3.md",
            "pills/../said.md",
            "./said.md",
            "/said.md",
            "pills",
        ] {
            assert!(!is_page(&at(p), &dir), "{p}");
        }
        let two = |p: &str| p.replace("/1/", "/2/");
        assert!(!is_page(&two(&at("said.md")), &dir) && !is_page("said.md", &dir));

        let line = format!(
            "grep -n 'x' \"{0}\" | head; cat a{0} {1}",
            at("said.md"),
            two(&at("said.md"))
        );
        let (_, text) = without_pages(&parse(&line), &line, |t| is_page(t, &dir)).unwrap();
        assert!(
            text.starts_with("grep -n 'x' \"/usr/share/page.md\"") && text.contains("/2/said.md")
        );
        assert!(without_pages(&parse("cat x"), "cat x", |t| is_page(t, &dir)).is_none());
    }
    #[test]
    fn a_skill_is_there_to_be_read() {
        let t = tempfile::tempdir().unwrap();
        let top = t.path().join(".copilot/plugins/p/skills");
        for (f, text) in [
            ("a/SKILL.md", ""),
            ("a/scripts/run.py", ""),
            ("a/token-secrets.json", ""),
            ("b/SKILL.md", ""),
            ("b/ref/more.md", ""),
            ("c/SKILL.md", ""),
        ] {
            let at = top.join(f);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        }
        symlink("/etc/shadow", top.join("c/more.md")).unwrap();
        let far = t.path().join("far");
        symlink(top.join("b"), &far).unwrap();
        let skills = [top.join("a"), top.join("b"), top.join("c"), far.clone()];
        let is = |p: &Path| is_of_skill(&p.to_string_lossy(), &skills);
        for p in [
            "a/SKILL.md",
            "a/scripts/run.py",
            "a/scripts",
            "b",
            "b/ref/more.md",
        ] {
            assert!(is(&top.join(p)), "{p}");
        }
        assert!(is(&far.join("ref/more.md")), "a link to a skill's folder");
        // One with a key isn't listed whole, nor what leads elsewhere.
        for p in [
            "a",
            "a/token-secrets.json",
            "c",
            "c/more.md",
            "",
            "d/SKILL.md",
            "a/../a/SKILL.md",
        ] {
            assert!(!is(&top.join(p)), "{p}");
        }
        assert!(!is_of_skill("SKILL.md", &skills));
    }
}
