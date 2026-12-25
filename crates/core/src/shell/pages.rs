//! What a session wrote down for its model to look things up in: what was said in the session that a
//! chat is beside, what a compacted conversation held, and long texts that the user pasted. It lies
//! in cheaphand's own folder, where everything else is asked about.

use std::path::Path;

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
        && (rest == "said.md" || pill.or(paste).is_some_and(named))
        && dir
            .canonicalize()
            .is_ok_and(|d| path.canonicalize().is_ok_and(|p| p == d.join(&*rest)))
}

/// The script and its text with every such file as one that anybody may read, if there is any.
pub(crate) fn without_pages(s: &Script, text: &str, dir: &Path) -> Option<(Script, String)> {
    let (mut s, mut text, mut any) = (s.clone(), text.to_owned(), false);
    let mut change = |w: &mut Word| {
        if !w.dynamic && !w.glob && !w.braces && is_page(&w.text, dir) {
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
        let (_, text) = without_pages(&parse(&line), &line, &dir).unwrap();
        assert!(
            text.starts_with("grep -n 'x' \"/usr/share/page.md\"") && text.contains("/2/said.md")
        );
        assert!(without_pages(&parse("cat x"), "cat x", &dir).is_none());
    }
}
