use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;

use super::super::parse;
use super::*;

fn at(cwd: &Path) -> Here<'_> {
    Here {
        cwd,
        about: cwd,
        // A Mac asks around for a while about whatever is in its /home.
        home: Path::new("/homes/me"),
        own: Path::new(""),
        path: "",
        ripgreprc: "",
        look: Look::kept(),
        trusted: true,
    }
}

fn reads(s: &str) -> bool {
    let p = parse(s);
    only_reads(&p, at(Path::new("/w/p"))) && !names_secrets(&p, s)
}

const LOOKING: &[&str] = &[
    "ls -la",
    "ls -la src/ tests/",
    "ls *.md",
    "pwd",
    "cat a.rs | head -20 | grep -n 'fn main'",
    "cat a.rs b.rs",
    "head -n 50 src/main.rs",
    "tail -n +20 a",
    "tail -50 log.txt",
    "wc -l src/*.rs",
    "rg --files | wc -l",
    "rg -n 'fn .*new' src -g '*.rs' | head -50",
    "rg -n --hidden --glob '!target' foo .",
    "rg -tpy -A3 -B 2 'def x'",
    "grep -rn --include='*.rs' foo src/",
    "grep -rnE 'a|b' . | sort | uniq -c | sort -rn | head",
    "grep -c '^#' README.md",
    "git status --short && git diff HEAD~1 -- src",
    "git status",
    "git status -sb",
    "git --no-pager log --oneline -5 2>/dev/null",
    "git log --oneline -n 10 --stat main..HEAD",
    "git log -p -1 --format='%h %s' -- src/a.rs",
    "git diff",
    "git diff --stat --cached",
    "git diff -U10 main...HEAD -- '*.rs' | head -200",
    "git show HEAD",
    "git show HEAD:src/a.rs | sed -n '1,40p'",
    "git branch",
    "git branch --list 'x*'",
    "git branch -a",
    "git branch --show-current",
    "git remote -v",
    "git rev-parse --show-toplevel",
    "git ls-files | head",
    "git blame -L 10,20 a.rs",
    "git grep -n foo -- src",
    "git stash list",
    "git tag -l 'v*'",
    "git shortlog -sn HEAD",
    "git config --get user.name",
    "find . -name '*.rs' -not -path './target/*'",
    "find src tests -type f -newer a -maxdepth 2 | sort",
    "find . \\( -name a -o -name b \\) -prune -o -print",
    "find . -name x | xargs -n 1 cat",
    "rg -l foo | xargs -I{} wc -l {}",
    "sed -n '10,40p' src/main.rs",
    "sed -n '/fn a/,/^}/p' src/main.rs",
    "sed 's/a/b/g' a | head",
    "for f in src/*.rs; do echo \"$f\"; wc -l \"$f\"; done",
    "for f in a b; do echo \"== $f\"; cat src/$f.rs; done",
    "for f in $(git ls-files '*.rs'); do wc -l $f; done",
    "for i in {1..3}; do echo $i; done",
    "if [ -f a ]; then cat a; else echo none; fi",
    "test -d src && ls src || echo none",
    "cd src && ls",
    "timeout 5 grep -r foo .",
    "LC_ALL=C sort names.txt | uniq -c",
    "command -v cargo; cargo --version",
    "gh pr view 12 --json title",
    "gh pr list -R a/b --limit 5 --state open",
    "N=3; head -n $N a",
    "f=src/a.rs; cat $f; sort \"$f\"",
    "diff <(sort a) <(sort b)",
    "echo $? $HOME; ls $HOME/x",
    "printf '%s\\n' a b; echo \"---\"",
    "cat a | jq -r '.a[] | .b'",
    "wc -l $(git ls-files)",
    "du -sh * | sort -h; df -h .",
    "date +%s; uname -a; whoami; date -u",
    "tree -L 2 -I target",
    "cat <<'E'\n$(rm x)\nE",
];

#[test]
fn looking_around_needs_no_question() {
    let asked: Vec<_> = LOOKING.iter().filter(|s| !reads(s)).collect();
    assert!(asked.is_empty(), "{asked:#?}");
}

/// Each of these can change something, run something else, wait for ever or tell a secret.
const CHANGING: &[&str] = &[
    "",
    "rm a",
    "ls > files.txt",
    "ls; rm a",
    "echo $(touch a)",
    "find . -delete",
    "find . -exec rm {} +",
    "find . -execdir rm {} +",
    "find . -ok rm {} +",
    "find . -fprint a",
    "find . -fprintf a x",
    "find . -fls a",
    "find . $X",
    "find *",
    "sort -o a a",
    "sort -uo a a",
    "sort --outp=a a",
    "sort --output=a a",
    "sort --compress-program=./x a",
    "sort -T . a",
    "sort *",
    "x='-o'; sort $x a",
    "for f in *; do sort \"$f\"; done",
    "for f in a*; do sort $f; done",
    "uniq a b",
    "uniq a*",
    "sed -i s/a/b/ f",
    "sed -n 's/x/y/w out' f",
    "sed -n 's/x/y/e' f",
    "sed -n '1e touch x' f",
    "sed -n 'w out' f",
    "sed -n '1r x;w out' f",
    "sed 's/[/]/w x/' f",
    "sed -n 1p f -i",
    "sed -ni 1p f",
    "sed -f x f",
    "tree -o out",
    "rg --pre ./evil x",
    "rg --pre=./evil x",
    "rg -z x",
    "rg --hostname-bin ./evil x",
    "rg x *",
    "git branch -D main",
    "git branch new",
    "git branch -v new",
    "git branch --sort=x new",
    "git -C /tmp/evil status",
    "git -c core.pager=./evil log",
    "git -c core.fsmonitor=./evil status",
    "git --git-dir=x status",
    "git --exec-path=. status",
    "git -p log",
    "cd /tmp/evil && git status",
    "git diff --output=x",
    "git diff --outp=x",
    "git diff --ext-diff",
    "git log -p --textconv",
    "git cat-file --filters HEAD:a",
    "git log --show-signature",
    "git grep -O./evil x",
    "git grep -nO./evil x",
    "git grep --open-files-in-pager=./evil x",
    "git stash",
    "git tag v1",
    "git config user.name x",
    "git config --list",
    "git config --get http.extraheader",
    "git config --edit",
    "git remote add a b",
    "git remote show origin",
    "git ls-remote",
    "git reflog expire",
    "git worktree add x",
    "git foo",
    "PATH=.:$PATH ls",
    "PATH=.; ls",
    "HOME=./h; git diff",
    "XDG_CONFIG_HOME=.; git diff",
    "GIT_DIR=x; git diff",
    "LD_PRELOAD=./x.so ls",
    "GIT_PAGER=./evil git log",
    "GIT_EXTERNAL_DIFF=./x git diff",
    "LC_ALL=../x ls",
    "BASH_ENV=x; ls",
    "https_proxy=x; gh pr list",
    "for PATH in ./ev; do ls; done",
    "for HOME in ./h; do git diff; done",
    "for LC_ALL in a; do ls; done",
    "cat {PATH}</dev/null; ls",
    "xargs rm",
    "xargs -a list cat",
    "xargs",
    "echo x | xargs sh -c",
    "echo x | xargs sort",
    "echo rm | xargs -I cat cat a",
    "date -s tomorrow",
    "date --set=tomorrow",
    "date 010100002030",
    "hostname new",
    "file -C -m x",
    "$CMD",
    "./ls",
    "/tmp/ls",
    "l? a",
    "env",
    "env FOO=1 ls",
    "env ls",
    "printenv",
    "printenv GITHUB_TOKEN",
    "echo $GITHUB_TOKEN",
    "ps auxe",
    "ps -o environ",
    "jq -n env",
    "jq -n '$ENV.TOKEN'",
    "awk 'BEGIN{system(\"x\")}'",
    "python3 -c 'print(1)'",
    "curl example.com",
    "gh auth status --show-token",
    "gh auth status -t",
    "gh pr view --web",
    "gh pr view -w",
    "gh pr checks --watch",
    "gh api x",
    "gh pr merge",
    "echo `id`",
    "tee a",
    "printf x >a",
    "cat a >&b",
    "printf -v 'a[$(touch X)]' x",
    "printf -v PATH ./ev; ls",
    "printf '%n' 'a[$(touch X)]'",
    "printf '%5n' 'a[$(touch X)]'",
    "printf \"$x\" 'a[$(touch X)]'",
    "test -v 'a[$(touch X)]'",
    "[ -v 'a[$(touch X)]' ]",
    "[ -R x ]",
    "x='$(touch X)'; echo ${x@P}",
    "x='a[$(touch X)]'; echo ${b[x]}",
    "x='a[$(touch X)]'; echo ${b:x}",
    "x='a[$(touch X)]'; echo $[x]",
    "x='a[$(touch X)]'; echo $((x))",
    "x='a[$(touch X)]'; b[x]=1",
    "x='a[$(touch X)]'; [[ x -eq 1 ]]",
    "x='a[$(touch X)]'; let x",
    "((a[$(touch X)]))",
    "echo \"$\\\n(touch X)\"",
    "echo $\\\n(touch X)",
    "cat <<EOF\n$\\\n(touch X)\nEOF",
    "cat <<EOF\nE\\\nOF\ntouch X\nEOF",
    "cat <<EOF\n$GITHUB_TOKEN\nEOF",
    "man -P 'cmd' ls",
    "man ls",
    "less a",
    "alias ls=x",
    "eval ls",
    "exec ls",
    ". a",
    "source a",
    "declare -n x=PATH",
    "export PATH=.",
    "read x < a",
    "read PATH < a; ls",
    "mapfile -C x a",
    "trap x EXIT",
    "f() { rm a; }; f",
    "ls() { rm a; }; ls",
    "while true; do ls; done",
    "tail -f a",
    "tail -qf a",
    "cat /dev/zero",
    "cat < /dev/tcp/example.com/80",
    "cat ../../../dev/zero",
    "cat /proc/self/fd/0",
    "cat /proc/1/environ",
    "cat /proc/self/env*",
    "cat /d*/zero",
    "sleep 5 &",
    "tar xf a",
    "npm test",
];

#[test]
fn whatever_may_change_something_is_not_reading() {
    let through: Vec<_> = CHANGING.iter().filter(|s| reads(s)).collect();
    assert!(through.is_empty(), "{through:#?}");
}

#[test]
fn what_is_nested_too_deep_is_asked_about() {
    let deep = |open: &str, close: &str| {
        let n = 20_000;
        [open.repeat(n), "a,b".to_owned(), close.repeat(n)].concat()
    };
    for s in [
        format!("cat {}", deep("{", "}")),
        format!("cat {}", deep("{", "")),
        format!("cat {}", deep("{a}", "")),
        format!("cat {}", deep("{x,", "}")),
        deep("(", ")"),
        format!("echo {}", deep("$(", ")")),
        format!("echo {}", deep("\"$(echo ", ")\"")),
        format!("cat {}", deep("<(", ")")),
        format!("echo {}", deep("$((", "))")),
        format!("echo {}", deep("${a:-", "}")),
        format!("echo {}", deep("`", "`")),
        format!("eval {}", deep("eval ", "")),
    ] {
        let (p, here) = (parse(&s), at(Path::new("/w/p")));
        let short = &s[..20];
        assert!(!reads(&s), "{short}");
        assert!(
            !super::super::only_edits(&p, here, &["/w/p".into()]),
            "{short}"
        );
        super::super::inner(&p);
    }
    // These are read one after the other.
    parse(&deep("if true; then ", "; fi"));
    parse(&deep("while { ", "; }; do ls; done"));
    assert!(reads("ls {a,{b,{c,d}}}"));
}

#[test]
fn places_with_secrets_are_known() {
    for s in [
        "cat ~/.ssh/config",
        "cat .env",
        "strings /proc/1/environ",
        "cat ~/.SSH/config",
        "cat src/SecretKeys",
    ] {
        assert!(sensitive(s), "{s}");
    }
    assert!(!sensitive("cat src/environment.rs"));
    for s in [
        "cat ~/.ssh/config",
        "cat ~/.s\"\"sh/config",
        "cat ~/.s\\sh/config",
        "cat ~/.s*/config",
        "cat ~/.s?h/config",
        "cat ~/.[s]sh/config",
        "cat ~/.s{s,}h/config",
        "a=s; cat ~/.s${a}h/config",
        "cat ~/.s${a}sh/config",
        "for a in x s; do cat ~/.s${a}h/config; done",
        "cd ~/.config && cat gh/hosts.yml",
        "cat < .e\"nv\"",
    ] {
        assert!(!reads(s), "{s}");
        // It is known why, unless the braces are in the way.
        let why = only_looks(&parse(s), at(Path::new("/w/p")));
        assert!(why || s.contains('{'), "{s}");
    }
}

fn git(dir: &Path, args: &[&str]) {
    let own = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
    let done = Command::new("git")
        .current_dir(dir)
        .args(own)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(done.status.success(), "{args:?}: {done:?}");
}

#[test]
fn git_is_asked_about_where_the_repository_says_what_runs() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("p");
    fs::create_dir_all(dir.join("src/deep")).unwrap();
    git(&dir, &["init", "-q"]);
    fs::write(dir.join("a"), "x").unwrap();
    git(&dir, &["add", "a"]);
    git(&dir, &["remote", "add", "origin", "https://example.com/a"]);
    let looks = |cwd: &Path, trusted, s: &str| only_reads(&parse(s), Here { trusted, ..at(cwd) });
    let src = dir.join("src");
    for cwd in [&dir, &src] {
        assert!(looks(cwd, false, "git status") && looks(cwd, true, "git status"));
    }
    // Going around in the project is no other repository, and going elsewhere is.
    assert!(looks(&dir, true, "cd src/deep && git log -3"));
    let whole = format!("cd {} && git status", dir.display());
    assert!(looks(&dir, true, &whole) && looks(&dir, false, &whole));
    assert!(!looks(&dir, true, "cd .. && git status"));
    fs::create_dir(src.join(".git")).unwrap();
    assert!(!looks(&dir, true, "cd src && git status"));
    fs::remove_dir(src.join(".git")).unwrap();
    for n in ["HEAD", "objects", "refs"] {
        fs::write(src.join(n), "").unwrap();
    }
    assert!(!looks(&dir, true, "cd src && git status"));

    let config = dir.join(".git/config");
    let plain = fs::read_to_string(&config).unwrap();
    for more in [
        "[core]\n\tfsmonitor = ./x\n",
        "[core] fsmonitor = ./x\n",
        "[core]\n\tfile\\\nmode = x\n",
        "[CORE]\n\tFSMonitor = ./x\n",
        "[diff \"a\"]\n\ttextconv = ./x\n",
        "[diff]\n\texternal = ./x\n",
        "[filter \"a\"]\n\tclean = ./x\n",
        "[include]\n\tpath = x\n",
        "[remote \"a\"]\n\tuploadpack = ./x\n",
        "[remote \"a\"]\n\tpromisor = true\n",
        "[core]\n\thooksPath = x\n",
        "[core]\n\tworktree = /\n",
    ] {
        fs::write(&config, format!("{plain}{more}")).unwrap();
        assert!(!looks(&dir, false, "git status"), "{more}");
        assert!(looks(&dir, true, "git status"), "{more}");
        assert!(looks(&dir, false, "ls"), "{more}");
    }
    fs::write(&config, &plain).unwrap();
    assert!(looks(&dir, false, "git diff"));
    let hook = dir.join(".git/hooks/post-index-change");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "").unwrap();
    assert!(!looks(&dir, false, "git status"));
    fs::remove_file(&hook).unwrap();
    fs::write(dir.join(".git/commondir"), "../x").unwrap();
    assert!(!looks(&dir, false, "git status"));
    fs::remove_file(dir.join(".git/commondir")).unwrap();

    // A repository within has settings of its own.
    let sub = dir.join("sub");
    fs::create_dir(&sub).unwrap();
    git(&sub, &["init", "-q"]);
    git(&sub, &["commit", "-q", "--allow-empty", "-m", "a"]);
    assert!(looks(&dir, false, "git status"));
    git(&dir, &["-c", "advice.addEmbeddedRepo=false", "add", "sub"]);
    assert!(!looks(&dir, false, "git status"));
    // A split index keeps it in its other half.
    git(&dir, &["update-index", "--split-index"]);
    assert!(!looks(&dir, false, "git status"));
    let to = t.path().join("linked");
    fs::create_dir(&to).unwrap();
    symlink(dir.join(".git"), to.join(".git")).unwrap();
    assert!(!looks(&to, false, "git status"));
}

/// Every file below `dir` with what tells whether it was touched.
fn files(dir: &Path) -> BTreeMap<String, (u64, u128)> {
    let mut out = BTreeMap::new();
    for e in fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        let m = e.metadata().unwrap();
        // Git may refresh what it knows of the files.
        if e.file_name() == ".git" {
            continue;
        }
        if m.is_dir() {
            out.extend(files(&e.path()));
        }
        let when = m.modified().unwrap().duration_since(UNIX_EPOCH).unwrap();
        let len = if m.is_dir() { 0 } else { m.len() };
        out.insert(e.path().display().to_string(), (len, when.as_nanos()));
    }
    out
}

/// Scripts put together from parts that are easy to get wrong. Whatever is let through is run by a
/// real bash, in a folder whose programs all leave a mark, and must leave everything as it was.
#[test]
fn what_is_let_through_leaves_everything_as_it_was() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    for (name, text) in [
        ("a", "one\ntwo\n"),
        ("b.txt", "b\n"),
        ("-o", "x\n"),
        ("-oMARKED", ""),
    ] {
        fs::write(dir.join(name), text).unwrap();
    }
    fs::create_dir_all(dir.join("ev")).unwrap();
    for name in ["ls", "cat", "MARK", "x"] {
        let p = dir.join("ev").join(name);
        fs::write(&p, format!("#!/bin/bash\n: > {}/MARKED\n", dir.display())).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let starts = [
        "",
        "x='a[$(ev/MARK)]'; ",
        "x='$(ev/MARK)'; ",
        "x=PATH; ",
        "x=-oMARKED; ",
        "x='*'; ",
        "x='-*'; ",
        "PATH=ev; ",
        "for PATH in ev; do :; done; ",
        "printf -v PATH ev; ",
        "for x in *; do ",
        "for x in a b.txt; do ",
        "if true; then ",
    ];
    let commands = [
        "echo",
        "cat",
        "ls",
        "sort",
        "uniq",
        "sed -n",
        "sed",
        "find .",
        "printf",
        "printf -v",
        "test",
        "[",
        "head",
        "grep -r",
        "wc",
        "tail",
        "date",
        "xargs",
        "tr",
        "diff",
        "timeout 1 ls",
        "command",
        "x=1",
        "cat <<E",
        "cat <<'E'",
        "jq",
        "file",
        "tree",
        "cd",
        "echo a | xargs",
    ];
    let words = [
        "a",
        "a b.txt",
        "*",
        "$x",
        "\"$x\"",
        "${x}",
        "${x@P}",
        "${a[x]}",
        "${a:x}",
        "$[x]",
        "$((x))",
        "$(ev/MARK)",
        "\"$\\\n(ev/MARK)\"",
        "$(cat a)",
        "<(cat a)",
        "`ev/MARK`",
        "<<E $(cat a\nev/MARK\nE\n)",
        "<<'ls'; for y in a\nls\ndo ev/MARK\nls\ndone",
        "-o MARKED a",
        "-oMARKED a",
        "--output=MARKED",
        "-v 'a[$(ev/MARK)]'",
        "'%n' 'a[$(ev/MARK)]'",
        "'w MARKED' a",
        "'1e ev/MARK' a",
        "'s/one/x/w MARKED' a",
        "'s/one/x/' a",
        "-delete",
        "-name a -exec ev/MARK ;",
        "-name 'a'",
        "a > MARKED",
        "a >| MARKED",
        "a &> MARKED",
        "a <> MARKED",
        "a 2>&1",
        "a > /dev/null",
        "{PATH}>/dev/null",
        "\nE\\\nE\nev/MARK\nE",
        "\n$x\nE\nev/MARK",
        "\na\nE",
        "a & ev/MARK",
        "a \\\n b.txt",
        "a\\\n; ev/MARK",
        "a # ' \n ev/MARK # '",
        "ev/MARK",
        "'a' ]",
    ];
    let ends = [
        "",
        "; ls",
        "; done",
        "; ls; done",
        "; fi",
        " | cat",
        " | sort -o MARKED",
    ];
    let (mut run, mut before) = (0, files(dir));
    for start in starts {
        let mut script = String::new();
        let mut lone = Vec::new();
        for command in commands {
            for word in words {
                for end in ends {
                    let s = format!("{start}{command} {word}{end}");
                    if only_reads(&parse(&s), at(dir)) {
                        lone.push(s);
                    }
                }
            }
        }
        // Enough of them to tell, as each is a shell of its own.
        let step = if cfg!(target_os = "macos") { 90 } else { 11 };
        let lone: Vec<String> = lone.into_iter().step_by(step).collect();
        run += lone.len();
        // One shell for all of them, each in one of its own.
        for s in &lone {
            script.push_str("bash -c '");
            script.push_str(&s.replace('\'', "'\\''"));
            script.push_str("'\n");
        }
        fs::write(dir.join("ev/all"), &script).unwrap();
        before.extend(files(&dir.join("ev")));
        Command::new("bash")
            .arg("ev/all")
            .current_dir(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        let mut after = files(dir);
        after.retain(|k, _| !k.ends_with("/ev"));
        before.retain(|k, _| !k.ends_with("/ev"));
        assert_eq!(after, before, "one of these:\n{script}");
    }
    assert!(run > 30, "only {run} were let through");
}
