//! Commands that change files inside the project and nothing else.

use std::fs;
use std::path::{Component, Path, PathBuf};

use super::places::{is_kept, loosen};
use super::reads::{Here, Reader};
use super::{Script, Simple, Word, unwrapped};
use crate::glob::fits;
use crate::trust::is_run;

/// Files that something else runs or goes by, so that a change to one is asked about.
const GUARDED: [&str; 27] = [
    ".bash_aliases",
    ".bash_login",
    ".bash_logout",
    ".bash_profile",
    ".bashrc",
    ".cheaphand",
    ".claude",
    ".devcontainer",
    ".envrc",
    ".git",
    ".gitattributes",
    ".gitconfig",
    ".gitmodules",
    ".husky",
    ".idea",
    ".mcp.json",
    ".profile",
    ".tool-versions",
    ".vscode",
    ".zlogin",
    ".zlogout",
    ".zprofile",
    ".zshenv",
    ".zshrc",
    // With this one a folder may be a repository, and its `config` name programs for Git.
    "HEAD",
    "rust-toolchain",
    "rust-toolchain.toml",
];

/// Where changes need no question.
#[derive(Clone, Copy)]
struct Roots<'a> {
    all: &'a [PathBuf],
    /// The user's folder. Where that is in one of them, what is hidden in it is no project's.
    home: &'a Path,
    /// Cheaphand's folder, where hooks of the user's are.
    own: &'a Path,
}

/// Whether the script only reads and changes files inside `roots`. Paths count from `cwd`.
pub(crate) fn only_edits(s: &Script, here: Here<'_>, roots: &[PathBuf]) -> bool {
    let cwd = here.cwd;
    let roots = Roots {
        all: roots,
        home: here.home,
        own: here.own,
    };
    let reader = Reader::of(s, here);
    if !reader.finds_its_way() || s.commands.is_empty() {
        return false;
    }
    // Wherever it may be: `cd` may fail, not be reached, or go no further than its brackets.
    let mut at = vec![cwd.to_owned()];
    let once = s.commands.iter().filter(|c| is_cd(c)).count() == 1;
    // Places that now hold something from elsewhere, where a link may lead anywhere.
    let mut moved: Vec<PathBuf> = Vec::new();
    let mut changed = false;
    // Something with a name like an option may have been put somewhere.
    let mut dashed = false;
    // Where some of it runs again, or at the same time, the last comes before the first too.
    let again = !s.loops.is_empty() || s.loose || s.commands.iter().any(|c| c.input.is_some());
    for c in s
        .commands
        .iter()
        .cycle()
        .take(s.commands.len() << usize::from(again))
    {
        if is_cd(c) {
            // What it is told before it goes is about where it was.
            let [_, to] = &c.words[..] else { return false };
            if !c.assigns.is_empty() || !c.redirects.is_empty() || at.len() > MOST_PLACES {
                return false;
            }
            let there =
                |from: &PathBuf| inside(to, from, roots).filter(|to| !leads_through(to, &moved));
            let Some(next) = at.iter().map(there).collect::<Option<Vec<_>>>() else {
                return false;
            };
            if s.goes_first && once && next.iter().all(|n| n.is_dir()) {
                at.clear();
            }
            for n in next {
                if !at.contains(&n) {
                    at.push(n);
                }
            }
            continue;
        }
        // Git runs what a repository's settings name, and there may be one there.
        let git = at != [cwd] && unwrapped(&c.words).first().is_some_and(|w| w.text == "git");
        if git {
            return false;
        }
        // What is there now was looked at, and not what the script puts there first.
        let after = !changed || reader.holds_after(c, !moved.is_empty());
        if after && reader.command(c) {
            continue;
        }
        if !after && !changes(c) {
            return false;
        }
        let before = moved.clone();
        for at in &at {
            let mut now = before.clone();
            if picks_options(c, at, dashed) || !edits(&reader, c, at, roots, &mut now) {
                return false;
            }
            moved.extend(now.drain(before.len()..));
        }
        let targets = c.redirects.iter().map(|r| &r.target);
        dashed |= c
            .words
            .iter()
            .chain(targets.clone())
            .any(|w| w.glob || w.text.contains("/-"))
            || targets.into_iter().any(|w| w.text.starts_with('-'));
        changed = true;
    }
    true
}

/// Most folders that a script may be in before nobody follows any more.
const MOST_PLACES: usize = 16;

fn is_cd(c: &Simple) -> bool {
    c.words.first().is_some_and(|w| w.text == "cd")
}

/// Whether a pattern in the command may find a file whose name is an option to a program, as `*` finds
/// `-fSCRIPT`. `dashed` says that there may be one that isn't there yet.
fn picks_options(c: &Simple, at: &Path, dashed: bool) -> bool {
    let first = |w: &Word| w.glob && w.text.starts_with(['*', '?', '[']);
    let there = || {
        fs::read_dir(at).map_or(true, |all| {
            let mut names = all.flatten().map(|e| e.file_name());
            names.any(|n| n.as_encoded_bytes().starts_with(b"-"))
        })
    };
    c.words.iter().any(first) && (dashed || there())
}

/// Whether `path` is inside `roots` and may be changed without a question.
pub(crate) fn changes_inside(path: &str, here: Here<'_>, all: &[PathBuf]) -> bool {
    let (home, own) = (here.home, here.own);
    inside(&Word::literal(path), here.cwd, Roots { all, home, own }).is_some()
}

/// Programs that this looks at itself, and that say nothing of what is in a file.
fn changes(c: &Simple) -> bool {
    let own = ["cp", "mkdir", "mv", "rm", "rmdir", "sed", "tee", "touch"];
    let name = unwrapped(&c.words).first().map(|w| w.text.as_str());
    c.redirects.iter().all(|r| r.writes) && name.is_none_or(|n| own.contains(&n))
}

fn edits(
    reader: &Reader<'_>,
    c: &Simple,
    cwd: &Path,
    roots: Roots<'_>,
    moved: &mut Vec<PathBuf>,
) -> bool {
    let before = moved.clone();
    let within = |w: &Word| {
        inside(w, cwd, roots).is_some_and(|to| {
            !leads_through(&to, &before)
                && !reader.is_own(&to)
                // A pattern finds what was just put beside it.
                && !(w.glob && before.iter().any(|m| m.parent() == to.parent()))
        })
    };
    let null = |w: &Word| w.plain() && w.text == "/dev/null";
    if !c
        .redirects
        .iter()
        .all(|r| !r.writes || null(&r.target) || within(&r.target))
        || !reader.takes(c)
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
        return reader.words(c);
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
                && !names.iter().any(|n| reader.gives_away(n, deep))
                && names.iter().all(|n| {
                    resolve(&cwd.join(&n.text)).is_none_or(|n| !leads_through(&n, &before))
                })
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
        _ => reader.words(c),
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
    roots: Roots<'_>,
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
        let good = end.symlink_metadata().is_err()
            && all_fine(&source, &end, &mut MOST_COPIED.clone(), roots);
        moved.push(end);
        good
    })
}

/// Whether a link is in `dir`; `None` where that can't be seen.
fn links_in(dir: &Path) -> Option<bool> {
    let mut entries = fs::read_dir(dir).ok()?;
    Some(entries.any(|e| e.and_then(|e| e.file_type()).is_ok_and(|t| t.is_symlink())))
}

/// Whether nothing below `at` has a guarded name, no link there would lead from `to`, where all of it
/// goes, to a place that is asked about, and there isn't too much to look. Another call that is judged
/// at the same time knows nothing of such a link.
fn all_fine(at: &Path, to: &Path, left: &mut usize, roots: Roots<'_>) -> bool {
    if let Ok(leads) = fs::read_link(at) {
        return to.parent().is_some_and(|d| stays(&d.join(leads), roots));
    }
    if !at.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return true;
    }
    let Ok(entries) = fs::read_dir(at) else {
        return false;
    };
    entries.flatten().all(|e| {
        *left = left.saturating_sub(1);
        let name = e.file_name();
        *left > 0
            && !guarded(&name.to_string_lossy())
            && all_fine(&e.path(), &to.join(name), left, roots)
    })
}

/// Whether a link to `at` leads to an ordinary place of the project.
fn stays(at: &Path, roots: Roots<'_>) -> bool {
    let Some(at) = resolve(at) else { return false };
    let mut all = roots.all.iter().filter_map(|r| resolve(r));
    all.any(|r| {
        at.strip_prefix(r).is_ok_and(|own| {
            let own = own.to_string_lossy();
            !own.split('/').any(guarded) && !is_kept(&own, &at)
        })
    })
}

fn guarded(name: &str) -> bool {
    GUARDED.iter().any(|g| name.eq_ignore_ascii_case(g))
}

/// Where a word points, if that is inside one of `roots`, links followed, and nothing guarded.
fn inside(w: &Word, cwd: &Path, roots: Roots<'_>) -> Option<PathBuf> {
    if w.dynamic || w.text.is_empty() || w.text.starts_with('~') || w.text.contains('\0') {
        return None;
    }
    let at = resolve(&cwd.join(&w.text))?;
    let of = |r: &PathBuf| {
        let r = resolve(r)?;
        Some((at.strip_prefix(&r).ok()?.to_owned(), r))
    };
    let (rest, root) = roots.all.iter().find_map(of)?;
    let own = rest
        .components()
        .any(|c| guarded(&c.as_os_str().to_string_lossy()));
    let home = resolve(roots.home).filter(|h| h.starts_with(&root));
    let personal = home
        .and_then(|h| at.strip_prefix(h).ok()?.components().next())
        .is_some_and(|c| {
            let name = c.as_os_str().to_string_lossy();
            name.starts_with('.') || ["bin", "library"].contains(&&*name.to_lowercase())
        });
    // A pattern could fit a guarded name, or a link that leads out.
    let open = w.glob && {
        let (dir, _) = w.text.rsplit_once('/').unwrap_or_default();
        w.text.starts_with('.')
            || w.text.contains("/.")
            || dir.contains(['*', '?', '['])
            || at.parent().is_some_and(|d| {
                let name = loosen(w.text.rsplit('/').next().unwrap_or_default());
                let fit = |g: &&&str| !g.starts_with('.') && fits(&name, g) && d.join(g).exists();
                links_in(d) == Some(true) || GUARDED.iter().any(|g| fit(&g))
            })
    };
    // What a hook runs it runs without a question, and what holds it could be put in its place.
    let runs = || at != root && is_run(roots.own, &root, &at, w.glob);
    (!own && !personal && !open && !runs()).then_some(at)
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

/// Whether `sed` with these words behind it only changes text: a script of its own can run programs
/// and write files.
pub(crate) fn sed_is_tame(args: &[Word]) -> bool {
    let mut args = args.iter().map(|a| a.text.as_str());
    let (mut scripts, mut first) = (Vec::new(), None);
    while let Some(a) = args.next() {
        if let Some(s) = a.strip_prefix("--expression=") {
            scripts.push(s);
        } else if ["-e", "--expression"].contains(&a) {
            let Some(s) = args.next() else { return false };
            scripts.push(s);
        } else if [
            "-n",
            "-E",
            "-r",
            "-s",
            "-u",
            "-z",
            "-i",
            "--in-place",
            "-l",
            "--posix",
            "--debug",
        ]
        .contains(&a)
        {
        } else if a.starts_with('-') && a.len() > 1 {
            return false;
        } else {
            // macOS wants an empty text behind `-i`.
            first = first.or(Some(a).filter(|a| !a.is_empty()));
        }
    }
    if scripts.is_empty() {
        scripts.extend(first);
    }
    scripts.iter().all(|s| sed_script(s))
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

/// How long the brackets are that `s` begins with: `[]a]` and `[[:alpha:]]` are one each.
fn bracket(s: &[char]) -> Option<usize> {
    let mut i = 1 + usize::from(s.get(1) == Some(&'^'));
    i += usize::from(s.get(i) == Some(&']'));
    loop {
        match s.get(i)? {
            ']' => return Some(i + 1),
            '[' if matches!(s.get(i + 1), Some(':' | '.' | '=')) => {
                let kind = s[i + 1];
                let end = s[i + 2..].windows(2).position(|w| w == [kind, ']'])?;
                i += end + 4;
            }
            _ => i += 1,
        }
    }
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
                c if *c == end => return Some(i + 1),
                // Some versions of sed don't end the pattern within brackets.
                '[' => {
                    let to = i + bracket(&s[i..])?;
                    // Nor do they agree on `[\]`.
                    if s[i..to].contains(&end) || s[i..to].ends_with(&['\\', ']']) {
                        return None;
                    }
                    i = to;
                }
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

    use super::super::keys::Look;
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
        fs::write(t.path().join("id_rsa"), "").unwrap();
        symlink(t.path().join("id_rsa"), root.join("key")).unwrap();
        for d in ["d", "d2", "t/deep/.vscode", "src/in"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        symlink(t.path().join("other"), root.join("d/link")).unwrap();
        symlink(t.path().join("other/x"), root.join("d2/a.txt")).unwrap();
        for (d, to) in [
            ("m", "../src/in"),
            ("m2", "../t"),
            ("m3", "../src/.git/hooks"),
            ("m4", "../../id_rsa"),
            ("m5", "../.env"),
            ("m6/deep", "../../../other"),
        ] {
            fs::create_dir_all(root.join(d)).unwrap();
            symlink(to, root.join(d).join("l")).unwrap();
        }
        for f in ["a.txt", "t/.envrc", "d/f"] {
            fs::write(root.join(f), "").unwrap();
        }
        let here = Here {
            cwd: &root,
            about: &root,
            home: t.path(),
            own: Path::new(""),
            path: "",
            ripgreprc: "",
            look: Look::kept(),
            trusted: true,
        };
        // With a `PATH` like `./bin:…` a file may be a program that a later command finds.
        let loose = Here {
            path: "./bin:/usr/bin",
            ..here
        };
        let roots = std::slice::from_ref(&root);
        assert!(only_edits(&parse("cp a.txt bin/ls"), loose, roots));
        assert!(!only_edits(&parse("cp a.txt bin/ls; ls"), loose, roots));
        let ok = |s: &str| only_edits(&parse(s), here, roots);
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
            "mkdir -p a/b && cd a/b && touch c",
            "(cd src && touch y); touch z",
            "printf '%s' \"$X\" | tee src/v",
            "ls",
            "for i in a b; do echo $i; done > list",
            "cp a.txt b.txt && echo x >> b.txt",
            "mv a.txt b.txt && sed -i 's/a/b/' b.txt",
            "cp -r src/in in2",
            "cp -r src/in in2 && touch a.txt",
            "cp -r m e",
            "mv m e",
            "mv m2 m/e",
            "touch src/*.rs",
            "rm -f src/*.o",
            "cp src/*.rs src/in",
            "echo x > a.txt && git diff --stat && cat a.txt",
            "mv a.txt b.txt; cat b.txt | tee c.txt",
            "sed -i 's/[a-z]*\\.x/[&]/; s/[[:space:]]*$//' src/x.rs",
            "for f in a.txt; do echo x >> log; cat log; done",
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
            // Another call at the same time could write or read through what it puts there.
            "mv d e",
            "cp -R d e",
            "cp -r m3 e",
            "mv m3 e",
            "mv m4 e",
            "cp -r m5 e",
            "cp -r m6 e",
            // What comes later in the text may come first.
            "for i in a b; do echo x > l/x; cp -P d/link l; done",
            "(sleep 1; echo x > l/x) & cp -P d/link l",
            "for i in a b; do cat l; cp -P d/link l; done",
            "cp -P d/link l; cat l",
            "cp -P d/link l; cp l x",
            "cp -P d/link l; tee x < l",
            "cp -P d/link l; cat l > x",
            // A repository without `.git`, and what else says which program runs.
            "mkdir objects refs; echo 'ref: refs/heads/x' > HEAD",
            "echo 'nodejs path:./x' > .tool-versions",
            "echo 'path = \"/x\"' > rust-toolchain.toml",
            "touch .zlogin",
            "echo x > .idea/workspace.xml",
            // What the shell does for `cd` it does in the folder before.
            "cd src > ~/.bashrc",
            "cd src 2>> ../other/x",
            "cd . > key",
            "PATH=. cd src",
            // It may stay where it is.
            "cd no/where; touch ../../x",
            "cd no/where && touch y; touch ../../x",
            "(cd src/in); touch ../../x",
            "cd src/in | true; touch ../../x",
            "false && cd src/in; touch ../../x",
            "cd src; touch ../z",
            "for i in a b; do touch ../x; cd src/in; done",
            // The pattern finds a file whose name is an option.
            "echo '1e touch X' > ./-fx; sed -i -e p *",
            "echo '1e touch X' > -fx; sed -i -e p *",
            "echo '1e touch X' > '-fx'; sed -i -e p [-]*",
            "touch ./--target-directory=..; cp ?* t",
            "cp src/* t; cd t; sed -i -e p *",
            // The shell opens these before the command runs.
            "touch a < /dev/tcp/example.com/80",
            "tee a < /dev/tcp/example.com/80",
            "tee a < key",
            "cp key a",
            "cp -r .. x",
            "cat key > a",
            // A bracket hides a delimiter from some versions of sed.
            "sed -i 's/[]/]/p;s/w x/y/' f",
            "sed -i 's/[[:alpha:]/]/p;s/w x/y/' f",
        ] {
            assert!(!ok(s), "{s}");
        }
    }

    #[test]
    fn a_pattern_may_find_an_option() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap().join("p");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("a"), "").unwrap();
        let here = Here {
            cwd: &root,
            about: &root,
            home: t.path(),
            own: Path::new(""),
            path: "",
            ripgreprc: "",
            look: Look::kept(),
            trusted: true,
        };
        let ok = |s: &str| only_edits(&parse(s), here, std::slice::from_ref(&root));
        let all = [
            "sed -i -e p *",
            "cp * src",
            "rm -f *",
            "sed -i s/a/b/ [a-z]*",
        ];
        for s in all {
            assert!(ok(s), "{s}");
        }
        assert!(ok("mkdir out && cp * src"));
        fs::write(root.join("-fx"), "1e touch X").unwrap();
        for s in all {
            assert!(!ok(s), "{s}");
        }
        assert!(ok("sed -i -e p a*") && ok("rm -f src/*"));
        fs::remove_file(root.join("-fx")).unwrap();
        // It would say which compiler runs.
        fs::write(root.join("rust-toolchain.toml"), "").unwrap();
        assert!(!ok("sed -i s/a/b/ *") && !ok("echo x > rust*") && ok("rm -f a*"));
    }

    #[test]
    fn the_folder_of_the_user_is_no_project() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().canonicalize().unwrap();
        fs::create_dir(home.join(".config")).unwrap();
        let here = Here {
            cwd: &home,
            about: &home,
            home: &home,
            own: Path::new("/no"),
            path: "",
            ripgreprc: "",
            look: Look::kept(),
            trusted: true,
        };
        let inside = |p: &str| changes_inside(p, here, std::slice::from_ref(&home));
        for p in [
            ".config/fish/config.fish",
            ".local/bin/ls",
            "bin/ls",
            "Library/x",
        ] {
            assert!(!inside(p), "{p}");
        }
        assert!(inside("notes.txt") && inside("work/p/.config/x") && inside("work/bin/x"));
    }

    #[test]
    fn what_a_hook_runs_is_asked_about() {
        let t = tempfile::tempdir().unwrap();
        let top = t.path().canonicalize().unwrap();
        let (root, own) = (top.join("p"), top.join("own"));
        for (at, text) in [
            (
                root.join(".cheaphand/hooks/a.json"),
                r#"{"hooks": {"postToolUse": [{"bash": "./scripts/fmt.sh --all"}]}}"#,
            ),
            (own.join("hooks/b.json"), r#"{"bash": "sh tools/later.sh"}"#),
            (root.join("scripts/fmt.sh"), ""),
            (root.join("src/a.rs"), ""),
        ] {
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        }
        let here = Here {
            cwd: &root,
            about: &root,
            home: &top,
            own: &own,
            path: "",
            ripgreprc: "",
            look: Look::kept(),
            trusted: true,
        };
        let ok = |s: &str| only_edits(&parse(s), here, std::slice::from_ref(&root));
        for s in [
            "echo 'touch X' > scripts/fmt.sh",
            "cp src/a.rs scripts/fmt.sh",
            "mv scripts old",
            "sed -i s/a/b/ scripts/*.sh",
            "cd scripts && touch fmt.sh",
            "mkdir tools && echo x > tools/later.sh",
        ] {
            assert!(!ok(s), "{s}");
        }
        for s in [
            "touch scripts/other.sh",
            "sed -i s/a/b/ src/*.rs",
            "touch b",
        ] {
            assert!(ok(s), "{s}");
        }
        assert!(!changes_inside(
            "scripts/fmt.sh",
            here,
            std::slice::from_ref(&root)
        ));
    }
}
