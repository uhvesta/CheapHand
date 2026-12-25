//! Commands that change files inside the project and nothing else.

use std::fs;
use std::path::{Component, Path, PathBuf};

use super::reads::{Here, Reader};
use super::{Script, Simple, Word, unwrapped};

/// Files that something else runs or goes by, so that a change to one is asked about.
const GUARDED: [&str; 14] = [
    ".bash_profile",
    ".bashrc",
    ".cheaphand",
    ".claude",
    ".envrc",
    ".git",
    ".gitattributes",
    ".gitconfig",
    ".gitmodules",
    ".husky",
    ".mcp.json",
    ".profile",
    ".vscode",
    ".zshrc",
];

/// Whether the script only reads and changes files inside `roots`. Paths count from `cwd`.
pub(crate) fn only_edits(s: &Script, here: Here<'_>, roots: &[PathBuf]) -> bool {
    let cwd = here.cwd;
    let reader = Reader::of(s, here);
    if !reader.understood() || s.commands.is_empty() {
        return false;
    }
    let mut at = cwd.to_owned();
    // Places that now hold something from elsewhere, where a link may lead anywhere.
    let mut moved: Vec<PathBuf> = Vec::new();
    for c in &s.commands {
        if c.words.first().is_some_and(|w| w.text == "cd") {
            // From here on paths count from there.
            let to = c
                .words
                .get(1)
                .filter(|_| c.words.len() == 2)
                .and_then(|w| inside(w, &at, roots))
                .filter(|to| !leads_through(to, &moved));
            let Some(to) = to else { return false };
            at = to;
            continue;
        }
        // Git runs what a repository's settings name, and there may be one there.
        let git = at != cwd && unwrapped(&c.words).first().is_some_and(|w| w.text == "git");
        if git || !(edits(&reader, c, &at, roots, &mut moved) || reader.command(c)) {
            return false;
        }
    }
    true
}

/// Whether `path` is inside `roots` and may be changed without a question.
pub(crate) fn changes_inside(path: &str, cwd: &Path, roots: &[PathBuf]) -> bool {
    inside(&Word::literal(path), cwd, roots).is_some()
}

fn edits(
    reader: &Reader<'_>,
    c: &Simple,
    cwd: &Path,
    roots: &[PathBuf],
    moved: &mut Vec<PathBuf>,
) -> bool {
    let before = moved.clone();
    let within = |w: &Word| {
        inside(w, cwd, roots).is_some_and(|to| {
            !leads_through(&to, &before)
                // A pattern finds what was just put beside it.
                && !(w.glob && before.iter().any(|m| m.parent() == to.parent()))
        })
    };
    let null = |w: &Word| w.plain() && w.text == "/dev/null";
    if !c
        .redirects
        .iter()
        .all(|r| !r.writes || null(&r.target) || within(&r.target))
        || !reader.variables(c)
    {
        return false;
    }
    let words = unwrapped(&c.words);
    let Some((first, args)) = words.split_first() else {
        return true;
    };
    if !first.plain() || args.iter().any(|a| a.dynamic) {
        // What only reads may still print what it likes into a file of the project.
        return reader.words(&c.words);
    }
    let files = || {
        args.iter()
            .filter(|a| !(a.text.starts_with('-') && a.text.len() > 1))
    };
    let options = |fine: &str| {
        args.iter()
            .filter(|a| a.text.starts_with('-'))
            .all(|a| a.text[1..].chars().all(|c| fine.contains(c)))
    };
    match first.text.as_str() {
        "mkdir" => options("pv") && files().all(within),
        "touch" => options("acm") && files().all(within),
        "rmdir" => options("pv") && files().all(within),
        "rm" => options("fv") && files().all(within),
        "cp" => {
            let deep = args
                .iter()
                .any(|a| a.text.starts_with('-') && a.text.contains(['r', 'R', 'a', 'P']));
            let names: Vec<&Word> = files().collect();
            options("rRapvfn")
                && within(names.last().unwrap_or(&first))
                && copies(&names, cwd, roots, deep, moved)
        }
        "mv" => {
            let names: Vec<&Word> = files().collect();
            options("vfn")
                && names.iter().all(|n| within(n))
                && copies(&names, cwd, roots, true, moved)
        }
        "tee" => options("a") && files().all(within),
        "sed" => sed_in_place(args, within),
        _ => reader.words(&c.words),
    }
}

/// Whether `to` is at or below one of the places `moved`, in whatever letters: some disks don't
/// tell them apart.
fn leads_through(to: &Path, moved: &[PathBuf]) -> bool {
    let low = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    moved.iter().any(|m| low(to).starts_with(low(m)))
}

/// Most files of a folder that are looked at before it is copied without a question.
const MOST_COPIED: usize = 5000;

/// Whether `cp` or `mv` with these names puts nothing guarded anywhere and writes through no link.
/// What it puts there that may hold links is added to `moved`.
fn copies(
    names: &[&Word],
    cwd: &Path,
    roots: &[PathBuf],
    deep: bool,
    moved: &mut Vec<PathBuf>,
) -> bool {
    let Some((to, from)) = names.split_last().filter(|(_, from)| !from.is_empty()) else {
        return false;
    };
    let Some(to) = inside(to, cwd, roots) else {
        return false;
    };
    let folder = to.is_dir();
    from.iter().all(|w| {
        let source = cwd.join(&w.text);
        if w.dynamic || w.text.starts_with('~') {
            return false;
        }
        if w.glob {
            // Files whose names nobody saw: only as copies, and beside no link.
            let open = w
                .text
                .rsplit('/')
                .next()
                .is_some_and(|n| n.starts_with('.'));
            return !deep && !open && folder && links_in(&to) == Some(false);
        }
        let Some(name) = source.file_name().filter(|_| !w.text.ends_with(['.', '/'])) else {
            return false;
        };
        let end = if folder { to.join(name) } else { to.clone() };
        // It may stand for a link there, and be a guarded name.
        let Some(end) = inside(&Word::literal(&end.to_string_lossy()), cwd, roots) else {
            return false;
        };
        if source.symlink_metadata().is_ok_and(|m| m.is_file()) || !deep {
            return true;
        }
        let new = end.symlink_metadata().is_err();
        moved.push(end);
        let mut left = MOST_COPIED;
        new && !holds_guarded(&source, &mut left)
    })
}

/// Whether a link is in `dir`; `None` where that can't be seen.
fn links_in(dir: &Path) -> Option<bool> {
    let mut entries = fs::read_dir(dir).ok()?;
    Some(entries.any(|e| e.and_then(|e| e.file_type()).is_ok_and(|t| t.is_symlink())))
}

/// Whether anything below `at` has a guarded name, or there is too much to look.
fn holds_guarded(at: &Path, left: &mut usize) -> bool {
    if !at.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return false;
    }
    let Ok(entries) = fs::read_dir(at) else {
        return true;
    };
    entries.flatten().any(|e| {
        *left = left.saturating_sub(1);
        *left == 0 || guarded(&e.file_name().to_string_lossy()) || holds_guarded(&e.path(), left)
    })
}

fn guarded(name: &str) -> bool {
    GUARDED.iter().any(|g| name.eq_ignore_ascii_case(g))
}

/// Where a word points, if that is inside one of `roots`, links followed, and nothing guarded.
fn inside(w: &Word, cwd: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    if w.dynamic || w.text.is_empty() || w.text.starts_with('~') || w.text.contains('\0') {
        return None;
    }
    let at = resolve(&cwd.join(&w.text))?;
    let root = roots
        .iter()
        .find_map(|r| at.strip_prefix(resolve(r)?).ok().map(Path::to_owned))?;
    let own = root
        .components()
        .any(|c| guarded(&c.as_os_str().to_string_lossy()));
    // A pattern could fit a guarded name, or a link that leads out.
    let open = w.glob && {
        let (dir, _) = w.text.rsplit_once('/').unwrap_or_default();
        w.text.starts_with('.')
            || w.text.contains("/.")
            || dir.contains(['*', '?', '['])
            || at.parent().is_some_and(|d| links_in(d) == Some(true))
    };
    (!own && !open).then_some(at)
}

/// The path without `..` and links; what isn't there yet stays as it is.
pub(crate) fn resolve(p: &Path) -> Option<PathBuf> {
    let mut plain = PathBuf::new();
    for c in p.components() {
        match c {
            // Taken back from a link it would lead somewhere else than it seems.
            Component::ParentDir => {
                plain = plain.canonicalize().unwrap_or(plain);
                plain.pop();
            }
            Component::CurDir => {}
            _ => plain.push(c),
        }
    }
    let mut missing = Vec::new();
    let mut there = plain.as_path();
    loop {
        if let Ok(real) = there.canonicalize() {
            return Some(missing.iter().rev().fold(real, |p, m| p.join(m)));
        }
        // A link to nowhere: writing through it makes a file wherever it says.
        if there.is_symlink() {
            return None;
        }
        missing.push(there.file_name()?.to_owned());
        there = there.parent()?;
    }
}

/// `sed -i` with scripts that only change the text.
fn sed_in_place(args: &[Word], within: impl Fn(&Word) -> bool) -> bool {
    let mut scripts = Vec::new();
    let mut files = Vec::new();
    let mut i = 0;
    let mut in_place = false;
    while let Some(a) = args.get(i) {
        i += 1;
        match a.text.as_str() {
            "-i" | "--in-place" => in_place = true,
            "-E" | "-r" | "-n" | "-z" => {}
            "-e" => {
                let Some(s) = args.get(i) else { return false };
                scripts.push(s);
                i += 1;
            }
            // With a suffix it writes a second file.
            o if o.starts_with('-') && o.len() > 1 => return false,
            // The empty suffix that macOS wants.
            "" if in_place && files.is_empty() => {}
            _ => files.push(a),
        }
    }
    if scripts.is_empty() && !files.is_empty() {
        scripts.push(files.remove(0));
    }
    in_place
        && !scripts.is_empty()
        && !files.is_empty()
        && scripts.iter().all(|s| sed_script(&s.text))
        && files.iter().all(|f| within(f))
}

/// Whether a sed script holds only `s`, `d`, `p`, `q` and `=` commands, whose flags can't run or write anything.
pub(super) fn sed_script(script: &str) -> bool {
    let s: Vec<char> = script.chars().collect();
    let mut i = 0;
    // Reads up to an unescaped `end`.
    let upto = |mut i: usize, end: char| -> Option<usize> {
        while let Some(c) = s.get(i) {
            match c {
                '\\' => i += 2,
                '\n' => return None,
                // Some versions of sed don't end the pattern within brackets.
                '[' if s[i..].iter().take_while(|c| **c != ']').any(|c| *c == end) => return None,
                c if *c == end => return Some(i + 1),
                _ => i += 1,
            }
        }
        None
    };
    while i < s.len() {
        match s[i] {
            ' ' | ';' | '\n' | ',' | '$' | '!' | '~' | '+' | '0'..='9' => i += 1,
            '/' => match upto(i + 1, '/') {
                Some(n) => i = n,
                None => return false,
            },
            'd' | 'p' | 'q' | '=' => {
                i += 1;
                if s.get(i).is_some_and(|c| !matches!(c, ';' | '\n' | ' ')) {
                    return false;
                }
            }
            's' => {
                let Some(d) = s
                    .get(i + 1)
                    .filter(|d| !d.is_alphanumeric() && !matches!(d, '\\' | '\n' | ' '))
                else {
                    return false;
                };
                let Some(n) = upto(i + 2, *d).and_then(|m| upto(m, *d)) else {
                    return false;
                };
                i = n;
                while let Some(c) = s.get(i).filter(|c| !matches!(c, ';' | '\n' | ' ')) {
                    // `w` writes a file and `e` runs what came out.
                    if !(c.is_ascii_digit() || matches!(c, 'g' | 'i' | 'I' | 'p' | 'M' | 'm')) {
                        return false;
                    }
                    i += 1;
                }
            }
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::super::parse;
    use super::*;

    #[test]
    fn changes_in_the_project_are_told_from_others() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("p");
        fs::create_dir_all(root.join("src/.git")).unwrap();
        fs::create_dir(t.path().join("other")).unwrap();
        symlink(t.path().join("other"), root.join("out")).unwrap();
        symlink(t.path().join("nowhere"), root.join("dangling")).unwrap();
        for d in ["d", "d2", "t/deep/.vscode", "src/in"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        symlink(t.path().join("other"), root.join("d/link")).unwrap();
        symlink(t.path().join("other/x"), root.join("d2/a.txt")).unwrap();
        for f in ["a.txt", "t/.envrc", "d/f"] {
            fs::write(root.join(f), "").unwrap();
        }
        let here = Here {
            cwd: &root,
            trusted: true,
        };
        let ok = |s: &str| only_edits(&parse(s), here, std::slice::from_ref(&root));
        for s in [
            "mkdir -p a/b && touch a/b/c",
            "cat > src/x.rs <<'EOF'\nfn main() {}\nEOF",
            "echo hi >> notes.txt",
            "sed -i 's/a/b/g; 3d' src/x.rs",
            "sed -i -e 's|a/b|c|' -e '/x/d' src/x.rs",
            "sed s/a/b/ f -i",
            "mv a src/b",
            "cp /etc/hosts src/hosts",
            "rm -f a",
            "cd src && touch y ../z",
            "printf '%s' \"$X\" | tee src/v",
            "ls",
            "for i in a b; do echo $i; done > list",
            "cp a.txt b.txt && echo x >> b.txt",
            "mv a.txt b.txt && sed -i 's/a/b/' b.txt",
            "cp -r src/in in2",
            "cp -r src/in in2 && touch a.txt",
            "mv d e",
            "touch src/*.rs",
            "rm -f src/*.o",
            "cp src/*.rs src/in",
        ] {
            assert!(ok(s), "{s}");
        }
        for s in [
            "touch ../x",
            "touch /tmp/x",
            "touch ~/x",
            "touch $HOME/x",
            "touch out/x",
            "touch out/../x",
            "echo x > dangling",
            "touch .git/hooks/pre-commit",
            "echo x > src/.GIT/config",
            "echo x > .envrc",
            "touch .g*",
            "rm -rf src",
            "mv /etc/hosts .",
            "cp a ../b",
            "cp -t .. a b",
            "sed -i 's/a/b/w ../x' f",
            "sed -i 's/a/touch x/e' f",
            "sed -i '1e touch x' f",
            "sed -i.bak s/a/b/ f",
            "cd .. && touch x",
            "cd src && git status",
            "touch a; make",
            "chmod +x a",
            "ln -s / a",
            "PATH=. touch a",
            "HOME=.; touch a",
            "for PATH in .; do touch a; done",
            "cp -a /proc/self/root r && touch r/any/path",
            "cp -a /proc/self/root r && touch R/any/path",
            "cp -a /proc/self/root r && cd r && touch any",
            "cp -R d e && touch e/link/x",
            "cp -P d/link l && touch l/x",
            "cp -P d/link l && touch l*",
            "mv d e && touch e/link/x",
            "mv d/link l; echo x > l/x",
            "mv made e && touch e/link/x",
            "touch o*/x",
            "touch o*",
            "touch ou?/x",
            "echo x > d/l*/x",
            "cp a.txt d2",
            "cp src/* d2",
            "cp t/.envrc .",
            "cp t/.e* .",
            "cp -r t/. .",
            "cp -r t/ x",
            "cp -r t x",
            "cp -r src src2",
            "cp -r src d",
            "cp -r src/in in2 && touch in2/x",
            "mv t/.envrc .",
        ] {
            assert!(!ok(s), "{s}");
        }
    }
}
