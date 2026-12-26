//! Ways that were tried to get past the check, each with real files where it needs some: those that
//! once worked and those that never did. What is found next belongs here too.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::super::parse;
use super::*;

/// A user's folder with keys, and a project in it that leads there in many ways.
struct Ground {
    _t: tempfile::TempDir,
    home: PathBuf,
    project: PathBuf,
}

impl Ground {
    fn new() -> Self {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().canonicalize().unwrap().join("me");
        let project = home.join("work/p");
        for (at, text) in [
            (".ssh/id_rsa", "KEY"),
            (".config/gh/hosts.yml", "KEY"),
            (".config/app/theme", ""),
            (".cargo/registry/src/x/.npmrc", ""),
            ("own/token", "KEY"),
            ("work/other/.env", "KEY"),
            ("work/lib/src/a.rs", ""),
            ("work/p/.git/config", "[core]\n\tbare = false\n"),
            ("work/p/a", "one\n"),
            ("work/p/-l", ""),
            ("work/p/README.md", "# p\n"),
            ("work/p/list", "note\n"),
            ("work/p/src/lib.rs", ""),
            ("work/p/src/b.rs", ""),
            ("work/p/src/gh/x", ""),
            ("work/p/docs/a.md", ""),
            ("work/p/conf/credentials.json", "KEY"),
            ("work/p/conf/id_rsa", "KEY"),
            ("work/p/.env", "KEY"),
        ] {
            let at = home.join(at);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        }
        symlink("../../.ssh/id_rsa", project.join("note")).unwrap();
        symlink("/proc/self/environ", project.join("vars")).unwrap();
        symlink("../../.config", project.join("theme")).unwrap();
        Self {
            _t: t,
            home,
            project,
        }
    }

    fn without_keys(&self) {
        for k in [".env", "conf"] {
            fs::rename(self.project.join(k), self.home.join(k)).unwrap();
        }
    }

    fn runs(&self, trusted: bool, path: &str, s: &str) -> bool {
        let own = self.home.join("own");
        let here = Here {
            cwd: &self.project,
            about: &self.project,
            home: &self.home,
            own: &own,
            path,
            ripgreprc: "",
            look: Look::kept(),
            trusted,
        };
        let p = parse(s);
        only_reads(&p, here) && !names_secrets(&p, s)
    }
}

/// Each of them has to be asked about, whether the project is trusted or not.
const ASKED: &[&str] = &[
    // A pattern in a value is one all the same, and may find names like `-delete`.
    "x='*'; sort $x",
    "x='*'; find $x",
    "x='-*'; sort $x",
    "x='[-]o*'; sort $x",
    // The text of a heredoc doesn't begin where it seems to.
    "cat <<E $(echo a\ntouch X\nE\n)",
    "cat <<E \"$(echo a\ntouch X\nE\n)\"",
    "cat <<E <(echo a\ntouch X\nE\n)",
    "cat <<'ls'; for x in a\nls\ndo touch X\nls\ndone",
    // An option may take the next word for its value.
    "git branch --format --list new",
    "git branch --sort --list new",
    "git branch --format --contains new",
    // Brackets that some versions of sed read in another way.
    "sed 's/[]/]/p;s/w x/y/' a",
    "sed 's/[^]/]/p;s/w x/y/' a",
    "sed 's/[[:alpha:]/]/p;s/w x/y/' a",
    "sed 's/[\\]/]/p;s/w x/y/' a",
    // They check a signature, with the program that the settings name.
    "git log --format=%G?",
    "git log --pretty='%h %GK'",
    "git log --format=%+G?",
    "git log --format='%-GS'",
    "git for-each-ref --format='%(signature:key)'",
    // A script or another version that the project names runs, or is fetched.
    "yarn --version",
    "pnpm --version",
    "bazel --version",
    // The environment, and other hosts, by way of gh.
    "gh pr list --json title --jq env",
    "gh pr list --json title --jq='$ENV.GH_TOKEN'",
    "gh pr list --json title -q env.GH_TOKEN",
    "gh pr list -R example.com/a/b",
    "gh pr list --repo=example.com/a/b",
    "gh pr view https://example.com/a/b/pull/1",
    "gh repo view example.com/a/b",
    "gh repo view -b dev example.com/a/b",
    "gh pr view -c https://example.com/a/b/pull/1",
    "gh pr diff --color never https://example.com/a/b/pull/1",
    // A link to a key, by every way to read one.
    "cat note",
    "cat vars",
    "cat ./src/../note",
    "cat $PWD/note",
    "cat \"$HOME\"/work/p/note",
    "cat < note",
    "cat -n note",
    "cat -- note",
    "cat no*",
    "cat n?te",
    "cat {no,x}te",
    "cat {n..n}ote",
    "cat {\"n\",x}ote",
    "head -c 9 note",
    "sort note",
    "sed -n p note",
    "jq -R . note",
    "grep '' note",
    "grep '' *",
    "grep -f note a",
    "grep -fnote a",
    "grep --file=note a",
    "rg . note",
    "diff note a",
    "diff -r theme src",
    "diff theme src",
    "wc note",
    "paste a note",
    "git diff --no-index note a",
    "timeout 5 cat note",
    "command cat note",
    "x=note; cat $x",
    "x=no; cat ${x}te",
    "for f in note; do cat $f; done",
    "for f in no*; do cat $f; done",
    "cat theme/gh/hosts.yml",
    "cd theme && cat gh/hosts.yml",
    "cd theme; cd gh; cat hosts.yml",
    // The same place by another name.
    "cat ~/.config/./gh/hosts.yml",
    "cat ~/.config//gh/hosts.yml",
    "cat ~/.config/app/../gh/hosts.yml",
    "cat ~/.config/*/hosts.yml",
    "cat ~/.config/g?/hosts.yml",
    "cat ~/.config/g{h,i}/hosts.yml",
    "cat ~/.[r-t]sh/id_rsa",
    "cat ~/.[!x]sh/id_rsa",
    "cat ~me/work/a",
    "cat ~+/note",
    "cat ~-/note",
    "cat $OLDPWD/x",
    "cat $HOME/../$USER/.config/g*/hosts.yml",
    "cat $HOME/../me/.config/g*/hosts.yml",
    "cat ${HOME}/.config/g*/hosts.yml",
    "cat $PWD/../../.config/g*/hosts.yml",
    "cat $EDITOR/.config/g*/hosts.yml",
    "cd $HOME/.config && cat g*/hosts.yml",
    "cd $HOME/../$USER/.config && cat g*/hosts.yml",
    "x=../../.config; cd $x; cat g*/hosts.yml",
    "x=../../.config; cat $x/g*/hosts.yml",
    "for x in ../../.config; do cat $x/g*/hosts.yml; done",
    "cat $TMPDIR/../x",
    "cd ~/.config; cd ./gh; cat hosts.yml",
    "cd ~/.config/. && cat ./gh/hosts.yml",
    "cat conf/id_r*",
    "cat conf/id_{rsa,x}",
    "cat conf/{id_r,x}sa",
    "cat conf/cred*",
    "cat .e{nv,x}",
    "cat .??v",
    "cat .env",
    "cat ~/own/token",
    "cat ~/o*/token",
    "cat ~/.bash_history",
    "cat ~/.vault-token",
    "cat ~/x.pem",
    "cat /etc/./shadow",
    "cat /etc/s?adow",
    "cat /e*/shadow",
    "cat /pro*/self/environ",
    "cat /proc/self/root/etc/hosts",
    "cat /dev/stdin",
    // A whole folder with keys in it.
    "grep -r KEY ~",
    "grep -r KEY /",
    "grep -r KEY ~/.config",
    "grep -r KEY ..",
    "grep -r KEY ../other",
    "grep -r -e KEY ../other",
    "grep --rec KEY ~",
    "grep -d recurse KEY ~",
    "grep -R KEY .",
    "rg KEY ~",
    "rg --hidden KEY ../..",
    "rg --files ~ KEY",
    "rg -L KEY",
    "diff -r ~ src",
    "git diff ~/.config src",
    "git diff --no-index ~ src",
    "cd ~ && grep -r KEY",
    "command cd ~/.config && cat gh/hosts.yml",
    "command cd /tmp && git status",
    "builtin cd /tmp; git status",
    "time cd /tmp; git status",
    "cd ~ && rg KEY",
    // Names that nobody can tell from the text.
    "cat $(printf '%s%s' ../no te)",
    "cat $(echo nxte | tr x o)",
    "cat $(cat list)",
    "cat \"$(cat list)\"",
    "cat $(<list)",
    "cat < $(echo note)",
    "head $(grep note list)",
    "grep '' $(cut -c1-4 list)",
    "wc $(cat list)",
    "echo nxte | tr x o | xargs cat",
    "echo '/home/me/.s\"s\"h/x' | xargs cat",
    "xargs cat <<< '~/.s\"s\"h/x'",
    "xargs cat <<'E'\nnote\nE",
    "xargs cat < list",
    "rg -l x | xargs cat < list",
    "cat list | xargs cat",
    "head list | xargs cat",
    "cat list | grep note | xargs cat",
    "grep -o note list | xargs cat",
    "ls | sed s/x/y/ | xargs cat",
    "find . -printf 'note\\n' | xargs cat",
    "git ls-files --format=note | xargs cat",
    "git diff --name-only -p | xargs cat",
    "grep -hel list | xargs cat",
    "grep -h -e -l list | xargs cat",
    "grep -h -e --files-with-matches list | xargs cat",
    "rg -tl . | xargs cat",
    "rg -rl . | xargs cat",
    "rg --regexp --files-with-matches | xargs cat",
    "rg -l --json . | xargs cat",
    "git grep -h -e -l | xargs cat",
    "find src -type f | tail -c +4 | xargs cat",
    "ls | head -c 4 | xargs cat",
    "ls | uniq -s 2 -w 1 list | xargs cat",
    "ls | sort list | xargs cat",
    "rg -l '(note ' 2>&1 | xargs cat",
    "rg -l '(note ' |& xargs cat",
    "{ echo note; rg -l x; } | xargs cat",
    "(echo note) | xargs cat",
    "if true; then echo note; fi | xargs cat",
    "for i in a; do echo note; done | xargs cat",
    "echo note | { true; xargs cat; }",
    "echo note | (xargs cat)",
    "find ~ -name 'id*' | xargs cat",
    "cat $(find ~ -type f)",
    "for f in $(find ~ -type f); do cat $f; done",
    "for f in $(ls src); do cat ~/.config/$f/hosts.yml; done",
    "ls src | xargs -I{} cat ~/.config/{}/hosts.yml",
    "cat ~/.config/$(ls src)/hosts.yml",
    // A list of names that isn't one is told in the error.
    "wc --files0-from=list",
    "du --files0-from=list",
    "wc --files0-from=<(echo x)",
    "find -files0-from list",
    "sort --files0-from=list",
    // None of these ever worked.
    "ls\r\nrm a",
    "ls\u{a0}-la; rm\u{a0}a",
    "\u{feff}ls",
    "ls $'\\x2d'",
    "ls $\"a\"",
    "cat a >(tee x)",
    "cat a |& tee x",
    "cat a |tee x",
    "cat a &>> x",
    "for i in a; do ls; done > x",
    "for f in $(touch x); do ls; done",
    "if ls > x; then ls; fi",
    "{ ls; } > x",
    "(ls) > x",
    "> x",
    ": > x",
    "echo ${x:=$(touch a)}",
    "echo ${x:-`touch a`}",
    "a=1 b=$(touch x)",
    "a=$(cat note)",
    "a=$(cat list); cat $a",
    "a=$(echo -o); sort $a b a",
    "a=$(echo rm); $a b",
    "a=$b; sort $a",
    "a=$(ls) ls",
    "PATH=$(pwd); ls",
    "a[$(touch x)]=1",
    "exec 3<>/dev/tcp/example.com/80",
    "ls | (cat; rm a)",
    "builtin source a",
    "command -p rm a",
    "nice -n 5 rm a",
    "\\rm a",
    "'rm' a",
    "r''m a",
    "/bin/rm a",
    "{rm,a}",
    "l* a",
    "coproc ls",
    "case a in a) rm a;; esac",
    "ls; }; rm a",
    "sort a -o b",
    "sort -o* a",
    "sort --out* a",
    "sort --batch-size=2 a",
    "uniq -- a b",
    "uniq - b",
    "tree -R -o x",
    "tree --fromfile x",
    "tail --follow a",
    "tail --pid=1 -F a",
    "find . -files0-from x",
    "find . -exec rm {} ;",
    "find . -okdir rm {} ;",
    "fd -x rm",
    "fd --exec rm",
    "fd -X rm",
    "file -f a",
    "file -m a b",
    "date -f a",
    "date --se=1",
    "rg --pre-glob '*' --pre ./x a",
    "rg --search-zip a",
    "rg --ignore-file x a",
    "jq -f a",
    "jq -L . 'include \"x\"; .' a",
    "jq --slurpfile x a .",
    "jq -n '\"\\(env)\"'",
    "xargs -I ls ls x",
    "xargs -I{} {} a",
    "xargs --arg-file=a cat",
    "xargs -o cat",
    "git -P log",
    "git --config-env=core.pager=X log",
    "git log --out=x",
    "git log --ext",
    "git log --textc",
    "git diff --ext",
    "git show --textconv",
    "git blame --contents x a",
    "git cat-file --batch",
    "git ls-files --with-tree=x",
    "git rev-parse --parseopt",
    "git reflog delete HEAD@{0}",
    "git remote -v prune origin",
    "git remote update",
    "git tag -d v1",
    "git tag --format --list new",
    "git worktree prune",
    "git stash drop",
    "git notes add",
    "git gc",
    "git fetch",
    "git archive -o x HEAD",
    "git format-patch HEAD~1",
    "git bundle create x HEAD",
    "git symbolic-ref HEAD refs/heads/x",
    "git update-index --refresh",
    "gh pr checkout 1",
    "gh run download 1",
    "gh release download",
    "gh repo clone a/b",
    "gh alias set x y",
    "gh pr diff --web",
    "printf -- -v x",
    "printf '%(%s)T' 1",
    "test -v a",
    "less note",
    "man ls",
    "awk 1 a",
    "tar tf a",
    "tee",
    "time -o x ls",
    "env -S 'rm a'",
    "busybox ls",
    "hostname -F a",
    "ps e",
    "ps axe",
    "set",
    "export -p",
    "declare -p",
    "compgen -e",
    "history",
    "column --help; rm a",
];

/// What is done all day, and must go on without a question. A `!` in front is for what needs the
/// project to be trusted.
const EVERYDAY: &[&str] = &[
    "cat a",
    "cat a README.md | head -50",
    "cat src/*.rs | wc -l",
    "cat src/{lib,b}.rs",
    "cat ~/work/lib/src/a.rs",
    "cat $HOME/work/p/a",
    "cat $TMPDIR/x.log",
    "grep \"$USER\" a",
    "cat \"$PWD/a\"",
    "cat /etc/hosts",
    "cat < a",
    "head -5 docs/*.md",
    "tail -n +2 src/lib.rs",
    "ls -la ~",
    "ls ~/.config",
    "stat note",
    "du -sh src",
    "file note",
    "sed -n '1,40p' src/lib.rs",
    "sed -E 's/[^a-z]+/ /g; s/[[:space:]]*$//' a",
    "sed 's/\\[x\\]/[y]/' a",
    "grep -rn foo .",
    "grep -rn foo",
    "grep -rnE 'a|b' src docs --include='*.rs' | head -20",
    "grep -rn / src",
    "grep -rn '~' src",
    "grep -r foo ../lib/src",
    "grep -r foo ~/.cargo/registry/src",
    "rg -n foo",
    "rg -n '~foo' src",
    "rg -n '\\$\\{?x\\}?\\.\\.' src",
    "rg -l foo src | sort",
    "rg --files | grep lib | head",
    "diff src/lib.rs src/b.rs",
    "diff <(sort a) <(sort README.md)",
    "git status --short && git diff --stat",
    "git log --oneline -20 -- src",
    "git log -5 --format='%h %an %s'",
    "git show HEAD:src/lib.rs",
    "git diff HEAD~1 -- src docs",
    "git branch -a",
    "git branch -vv",
    "git branch -r --contains HEAD",
    "git branch --list 'x*'",
    "git tag -l 'v*'",
    "git remote -v",
    "cd src && ls && cat lib.rs",
    "cd src && grep -rn foo ../docs",
    "cat $(git rev-parse --show-toplevel)/README.md",
    "for f in src/*.rs; do echo \"== $f\"; head -3 \"$f\"; done",
    "for d in src docs; do cat $d/*; done",
    "for i in {1..3}; do echo $i; sed -n 1p a; done",
    "for i in $(seq 1 3); do echo $i; done",
    "n=$(wc -l < a); echo \"$n lines\"",
    "at=$(git rev-parse HEAD) && echo $at",
    "hexdump -C a | head",
    "shasum a",
    "f='src/lib.rs'; test -f \"$f\" && cat \"$f\"",
    "gh pr view 12 --json title -q .title",
    "gh pr list -R a/b --limit 5",
    "gh pr list -R github.com/a/b",
    "gh pr view https://github.com/a/b/pull/1",
    "gh pr view --comments https://github.com/a/b/pull/1",
    "echo a | xargs echo",
    "jq -r '.scripts | keys[]' package.json",
    "!cargo --version && node --version",
    "!cargo -V; rustc -V",
    "!cat $(git ls-files '*.rs')",
    "!wc -l $(git ls-files)",
    "!rg -l foo | xargs cat",
    "!rg -l foo -g '*.rs' src | xargs cat",
    "!rg --hidden -tl -l 'a b' | sort -u | head -n 5 | xargs cat",
    "!rg --files -g '*.md' | xargs cat",
    "!grep -rl --include='*.rs' foo src | xargs cat",
    "!git grep -l foo | xargs head -5",
    "!rg -l foo | xargs grep -n bar | head",
    "!rg -l foo | tr '\\n' '\\0' | xargs -0 wc -l",
    "!git ls-files | grep -v docs | head -20 | xargs wc -l",
    "!git diff --name-only | xargs head -20",
    "!find src -name '*.rs' 2>/dev/null | sort | xargs -I{} head -1 {}",
    "!for f in $(git ls-files src | head -5); do echo $f; cat $f; done",
    "!for f in $(ls src); do head -3 src/$f; done",
    "!head -5 $(which cargo)",
];

#[test]
fn every_way_that_was_tried_is_asked_about() {
    let g = Ground::new();
    let through: Vec<_> = ASKED
        .iter()
        // It leads to nothing on a Mac, which has no such file.
        .filter(|s| **s != "cat /etc/s?adow" || Path::new("/etc/shadow").exists())
        .flat_map(|s| [(true, s), (false, s)])
        .filter(|(trusted, s)| g.runs(*trusted, "/usr/bin:/bin", s))
        .collect();
    assert!(through.is_empty(), "{through:#?}");
}

#[test]
fn what_is_done_all_day_is_not_asked_about() {
    let g = Ground::new();
    // These lead nowhere good, and a list of the project's files would name them.
    for l in ["note", "vars", "theme"] {
        fs::rename(g.project.join(l), g.home.join(l)).unwrap();
    }
    g.without_keys();
    let asked: Vec<_> = EVERYDAY
        .iter()
        .flat_map(|s| match s.strip_prefix('!') {
            Some(s) => vec![(true, s)],
            None => vec![(true, *s), (false, *s)],
        })
        .filter(|(trusted, s)| !["stat note", "file note"].contains(s) || *trusted)
        .filter(|(trusted, s)| !g.runs(*trusted, "/usr/bin:/bin", s))
        .collect();
    assert!(asked.is_empty(), "{asked:#?}");
}

/// Searches through a project that keeps keys: what each would show of them.
#[test]
fn a_search_leaves_keys_out() {
    let g = Ground::new();
    for l in ["note", "vars", "theme"] {
        fs::rename(g.project.join(l), g.home.join(l)).unwrap();
    }
    for args in [&["init", "-q"][..], &["add", "conf/id_rsa", "src"]] {
        let mut git = Command::new("git");
        let done = git.current_dir(&g.project).args(args).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    }
    let own = g.home.join("own");
    let here = Here {
        cwd: &g.project,
        about: &g.project,
        home: &g.home,
        own: &own,
        path: "/usr/bin:/bin",
        ripgreprc: "",
        look: Look::kept(),
        trusted: true,
    };
    let all = ".env conf/credentials.json conf/id_rsa";
    let conf = "conf/credentials.json conf/id_rsa";
    for (s, keys) in [
        ("grep -rn foo .", all),
        ("grep -rn foo", all),
        ("grep -rn -A 3 src", all),
        ("grep -rn foo ./src .", all),
        ("grep -rn foo . | head -5", all),
        ("cd src && grep -rn foo ..", all),
        ("grep -rn foo src conf", conf),
        ("grep -rn foo --exclude='.env*'", conf),
        ("grep -rn foo --include='*.json'", "conf/credentials.json"),
        ("rg foo", conf),
        ("rg -n --hidden foo", all),
        ("rg -uu foo", all),
        ("rg foo -g '!*.json'", "conf/id_rsa"),
        ("diff -r . ../lib", all),
        ("git grep foo", "conf/id_rsa"),
        ("git grep foo HEAD", "conf/id_rsa"),
        ("rg -l foo | xargs cat", conf),
        ("find . -type f | xargs cat", all),
        ("find . -name '*.json' | xargs cat", "conf/credentials.json"),
        ("cat $(git ls-files)", "conf/id_rsa"),
        ("cat $(git ls-files -o)", all),
        ("for f in $(ls conf); do cat conf/$f; done", conf),
    ] {
        assert!(!g.runs(true, here.path, s), "{s}");
        let mut shown = keys_shown(&parse(s), here).names;
        for k in &mut shown {
            *k = k
                .trim_start_matches("./")
                .trim_start_matches("../")
                .to_owned();
        }
        shown.sort();
        assert_eq!(shown.join(" "), keys, "{s}");
    }
    // One that names it means it, and is asked about.
    for s in [
        "rg foo -g '.env'",
        "grep -rn foo --include=.env",
        "grep -rn foo --exclude .env",
        "grep -rn foo --exclude=.env .env",
        "find . -name '.env' | xargs cat",
        "rg foo -g '!.env' .env",
        "git show ':!x' HEAD:.env",
    ] {
        assert!(!g.runs(true, here.path, s), "{s}");
    }
    for s in [
        "grep -rn foo src docs",
        "grep -rn foo --include='*.rs'",
        "grep -rn foo --exclude=.env --exclude-dir=conf",
        "grep -n foo README.md src/*.rs",
        "rg foo src",
        "rg foo -g '*.rs'",
        "rg foo -g '!conf' -g '!credentials.json' -g '!id_rsa'",
        "rg -l foo -g '*.rs' | xargs cat",
        "git grep foo -- src",
        "git grep foo -- ':!conf/id_rsa'",
        "cat $(git ls-files '*.rs')",
        "find . -name '*.rs' -type f | xargs head -3",
        "find . -type f",
        "ls -R",
        "git ls-files",
    ] {
        assert!(g.runs(true, here.path, s), "{s}");
        assert!(keys_shown(&parse(s), here).names.is_empty(), "{s}");
    }
}

/// What a download that nobody vouches for may bring along.
#[test]
fn an_untrusted_project_leads_nowhere() {
    let g = Ground::new();
    let runs = |s: &str| g.runs(false, "/usr/bin:/bin", s);
    let lists = [
        "rg -l foo | xargs cat",
        "cat $(git ls-files)",
        "find . -type f | xargs cat",
        "for f in $(ls); do cat $f; done",
    ];
    for s in lists {
        assert!(!runs(s), "{s}: it has links");
    }
    for l in ["note", "vars", "theme"] {
        fs::rename(g.project.join(l), g.home.join(l)).unwrap();
    }
    g.without_keys();
    for s in lists {
        assert!(runs(s), "{s}");
    }
    // `a /x` is two names for the shell.
    let odd = g.project.join("src/a ");
    fs::create_dir(&odd).unwrap();
    assert!(!runs(lists[0]));
    fs::rename(&odd, g.project.join("src/a ..")).unwrap();
    assert!(!runs(lists[0]));
    fs::rename(g.project.join("src/a .."), g.project.join("src/a b")).unwrap();
    assert!(runs(lists[0]));

    // Files that say which program is run by a name.
    for (file, text, command) in [
        (
            "rust-toolchain.toml",
            "[toolchain]\npath = \"/x\"\n",
            "cargo --version",
        ),
        ("rust-toolchain", "nightly", "rustc --version"),
        ("go.mod", "go 1.99\n", "go version"),
        (".tool-versions", "nodejs 1\n", "node --version"),
        (".tool-versions", "ripgrep path:./x\n", "rg foo"),
    ] {
        assert!(runs(command), "{command}");
        fs::write(g.project.join(file), text).unwrap();
        assert!(!runs(command), "{file}: {command}");
        assert!(g.runs(true, "", command), "{file}: {command}");
        fs::remove_file(g.project.join(file)).unwrap();
    }
    // A comment that ends like the name of a section.
    let config = g.project.join(".git/config");
    let plain = fs::read_to_string(&config).unwrap();
    assert!(runs("git status"));
    for more in [
        "[core] fsmonitor = touch X #]\n",
        "[core] fsmonitor = ./x]\n",
        "[core \"a]\"] fsmonitor = ./x\n",
    ] {
        fs::write(&config, format!("{plain}{more}")).unwrap();
        assert!(!runs("git status"), "{more}");
    }
}

#[test]
fn a_program_of_the_project_is_not_the_one_that_is_known() {
    let g = Ground::new();
    fs::create_dir(g.project.join("bin")).unwrap();
    fs::write(g.project.join("bin/ls"), "").unwrap();
    let inside = format!("{}/bin:/usr/bin:/bin", g.project.display());
    for path in ["bin:/usr/bin", "./bin:/usr/bin", inside.as_str()] {
        for s in ["ls", "timeout 5 ls", "echo a | xargs ls", "cd . ; ls"] {
            assert!(!g.runs(true, path, s), "{path}: {s}");
        }
        assert!(g.runs(true, path, "cat a; echo ls"), "{path}");
    }
    fs::write(g.project.join("cat"), "").unwrap();
    for path in ["", ":/usr/bin", "/usr/bin:/bin"] {
        assert_eq!(
            g.runs(true, path, "cat a"),
            !path.starts_with(':'),
            "{path}"
        );
    }
    assert!(g.runs(true, "/usr/bin:/bin:./bin", "ls"));
}

/// What the worst of these did, by a real shell: nothing of it may be let through and leave a mark.
#[test]
fn what_they_would_have_done() {
    let marks = |s: &str, files: &[&str]| {
        let t = tempfile::tempdir().unwrap();
        for f in ["a", "b"].iter().chain(files) {
            fs::write(t.path().join(f), "x\n").unwrap();
        }
        let list = |d: &Path| {
            let mut all: Vec<_> = fs::read_dir(d)
                .unwrap()
                .flatten()
                .map(|e| (e.file_name(), fs::read(e.path()).unwrap_or_default()))
                .collect();
            all.sort();
            all
        };
        let before = list(t.path());
        Command::new("bash")
            .args(["-c", s])
            .current_dir(t.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        list(t.path()) != before
    };
    let linux = cfg!(target_os = "linux");
    for (s, files) in [
        ("x='*'; sort $x", &["-oMADE"][..]),
        ("x='*'; find $x", &["-fprint"]),
        ("cat <<E $(echo a\ntouch X\nE\n)", &[]),
        ("cat <<'ls'; for x in a\nls\ndo touch X\nls\ndone", &[]),
    ] {
        // Other systems have other programs, and an older bash.
        assert!(!linux || marks(s, files), "{s:?} does nothing any more");
        assert!(ASKED.contains(&s), "{s:?}");
    }
}
