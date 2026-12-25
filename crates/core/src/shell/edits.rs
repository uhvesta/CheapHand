//! Commands that change files inside the project and nothing else.

use std::path::{Component, Path, PathBuf};

use super::reads::{harmless_vars, reads};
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
pub(crate) fn only_edits(s: &Script, cwd: &Path, roots: &[PathBuf]) -> bool {
    if s.opaque || s.commands.is_empty() {
        return false;
    }
    let mut at = cwd.to_owned();
    for c in &s.commands {
        if c.words.first().is_some_and(|w| w.text == "cd") {
            // From here on paths count from there.
            let to = c
                .words
                .get(1)
                .filter(|_| c.words.len() == 2)
                .and_then(|w| inside(w, &at, roots));
            let Some(to) = to else { return false };
            at = to;
            continue;
        }
        // Git runs what a repository's settings name, and there may be one there.
        let git = at != cwd && unwrapped(&c.words).first().is_some_and(|w| w.text == "git");
        if git || !(edits(c, &at, roots) || reads(c)) {
            return false;
        }
    }
    true
}

/// Whether `path` is inside `roots` and may be changed without a question.
pub(crate) fn changes_inside(path: &str, cwd: &Path, roots: &[PathBuf]) -> bool {
    inside(&Word::literal(path), cwd, roots).is_some()
}

fn edits(c: &Simple, cwd: &Path, roots: &[PathBuf]) -> bool {
    let within = |w: &Word| inside(w, cwd, roots).is_some();
    let null = |w: &Word| w.plain() && w.text == "/dev/null";
    if !c
        .redirects
        .iter()
        .all(|r| !r.writes || null(&r.target) || within(&r.target))
        || !harmless_vars(c)
    {
        return false;
    }
    let words = unwrapped(&c.words);
    let Some((first, args)) = words.split_first() else {
        return true;
    };
    if !first.plain() || args.iter().any(|a| a.dynamic) {
        // What only reads may still print what it likes into a file of the project.
        return reads(&Simple {
            redirects: Vec::new(),
            ..c.clone()
        });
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
            options("rRapvfn") && files().count() >= 2 && files().next_back().is_some_and(within)
        }
        "mv" => options("vfn") && files().count() >= 2 && files().all(within),
        "tee" => options("a") && files().all(within),
        "sed" => sed_in_place(args, within),
        _ => reads(&Simple {
            redirects: Vec::new(),
            ..c.clone()
        }),
    }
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
    let guarded = root.components().any(|c| {
        let name = c.as_os_str().to_string_lossy();
        GUARDED.iter().any(|g| name.eq_ignore_ascii_case(g))
    });
    // A pattern could fit a guarded name, or a link that leads out.
    let open = w.glob && (w.text.starts_with('.') || w.text.contains("/."));
    (!guarded && !open).then_some(at)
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

/// Whether a sed script holds only `s`, `d` and `p` commands, whose flags can't run or write anything.
fn sed_script(script: &str) -> bool {
    let s: Vec<char> = script.chars().collect();
    let mut i = 0;
    // Reads up to an unescaped `end`.
    let upto = |mut i: usize, end: char| -> Option<usize> {
        while let Some(c) = s.get(i) {
            match c {
                '\\' => i += 2,
                '\n' => return None,
                c if *c == end => return Some(i + 1),
                _ => i += 1,
            }
        }
        None
    };
    while i < s.len() {
        match s[i] {
            ' ' | ';' | '\n' | ',' | '$' | '!' | '0'..='9' => i += 1,
            '/' => match upto(i + 1, '/') {
                Some(n) => i = n,
                None => return false,
            },
            'd' | 'p' => {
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
    use std::fs;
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
        let ok = |s: &str| only_edits(&parse(s), &root, std::slice::from_ref(&root));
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
        ] {
            assert!(!ok(s), "{s}");
        }
    }
}
