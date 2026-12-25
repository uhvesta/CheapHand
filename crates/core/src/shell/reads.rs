//! Commands that only look.

use super::{Script, Simple, Word, unwrapped};

/// Programs that have no way to change anything, whatever they are given.
const ALWAYS: [&str; 52] = [
    "[",
    "arch",
    "basename",
    "cat",
    "cd",
    "cksum",
    "cmp",
    "column",
    "comm",
    "cut",
    "df",
    "diff",
    "dirname",
    "du",
    "echo",
    "egrep",
    "expand",
    "expr",
    "false",
    "fgrep",
    "file",
    "fold",
    "free",
    "grep",
    "head",
    "hexdump",
    "id",
    "jq",
    "ls",
    "md5sum",
    "nl",
    "nproc",
    "od",
    "paste",
    "printf",
    "ps",
    "pwd",
    "readlink",
    "realpath",
    "rev",
    "seq",
    "sha1sum",
    "sha256sum",
    "sleep",
    "stat",
    "tac",
    "tail",
    "test",
    "tr",
    "true",
    "wc",
    "whoami",
];
/// Programs whose version is all that is asked of them.
const VERSIONED: [&str; 26] = [
    "bash", "bazel", "bun", "cargo", "clang", "cmake", "deno", "docker", "gcc", "gh", "git", "go",
    "java", "jj", "kubectl", "make", "node", "npm", "php", "pip", "pnpm", "python", "python3",
    "ruby", "rustc", "yarn",
];
/// Variables that can't change which program runs or what it runs.
const HARMLESS_VARS: [&str; 11] = [
    "CLICOLOR",
    "COLUMNS",
    "FORCE_COLOR",
    "GIT_PAGER",
    "LANG",
    "LC_ALL",
    "LINES",
    "NO_COLOR",
    "PAGER",
    "TERM",
    "TZ",
];
/// Parts of names that keys, tokens and passwords are kept under.
const SECRETS: [&str; 23] = [
    ".aws",
    ".azure",
    ".cheaphand",
    ".config/gcloud",
    ".config/gh",
    ".copilot",
    ".docker/config",
    ".env",
    ".gnupg",
    ".kube",
    ".netrc",
    ".npmrc",
    ".password-store",
    ".pgpass",
    ".pypirc",
    ".ssh",
    "/etc/shadow",
    "/etc/sudoers",
    "Keychains",
    "credential",
    "id_ed25519",
    "id_rsa",
    "secret",
];

/// Whether `text` names a place where secrets are kept, so that reading there is asked about.
pub(crate) fn sensitive(text: &str) -> bool {
    SECRETS.iter().any(|s| text.contains(s)) || (text.contains("/proc") && text.contains("environ"))
}

/// Whether everything in the script only reads.
pub(crate) fn only_reads(s: &Script) -> bool {
    // Git runs programs that a repository's settings name, so it stays in the one that is trusted.
    let moves = s
        .commands
        .iter()
        .any(|c| c.words.first().is_some_and(|w| w.text == "cd"));
    let git = s
        .commands
        .iter()
        .any(|c| unwrapped(&c.words).first().is_some_and(|w| w.text == "git"));
    !s.opaque && !s.commands.is_empty() && !(moves && git) && s.commands.iter().all(reads)
}

pub(super) fn reads(c: &Simple) -> bool {
    let quiet = c
        .redirects
        .iter()
        .all(|r| !r.writes || (r.target.plain() && r.target.text == "/dev/null"));
    quiet && harmless_vars(c) && reads_words(&c.words)
}

pub(super) fn harmless_vars(c: &Simple) -> bool {
    // Alone it only sets a variable of this shell, but some of those say what runs next.
    let safe = |name: &str| {
        HARMLESS_VARS.contains(&name)
            || (c.words.is_empty()
                && !name.starts_with("LD_")
                && !name.starts_with("DYLD_")
                && !name.starts_with("GIT_")
                && !matches!(
                    name,
                    "PATH"
                        | "IFS"
                        | "ENV"
                        | "BASH_ENV"
                        | "CDPATH"
                        | "PROMPT_COMMAND"
                        | "SHELLOPTS"
                        | "BASHOPTS"
                        | "PS4"
                ))
    };
    // A pager is a program.
    c.assigns
        .iter()
        .all(|(n, v)| safe(n) && (!n.contains("PAGER") || matches!(v.text.as_str(), "cat" | "")))
}

fn reads_words(words: &[Word]) -> bool {
    let w = unwrapped(words);
    let Some(first) = w.first() else { return true };
    if !first.plain() {
        return false;
    }
    let args = &w[1..];
    let name = first.text.as_str();
    if ALWAYS.contains(&name) {
        return true;
    }
    if let [only] = args
        && matches!(
            only.text.as_str(),
            "--version" | "-V" | "-v" | "version" | "--help"
        )
        && VERSIONED.contains(&name)
    {
        return name != "bash" || only.text == "--version";
    }
    // The rest can do more, so each of their words has to be known.
    let known = args.iter().all(|a| !a.dynamic);
    let none = |bad: &[&str]| {
        known
            && !args
                .iter()
                .any(|a| bad.iter().any(|b| option_is(&a.text, b)))
    };
    let positional = || args.iter().filter(|a| !a.text.starts_with('-')).count();
    match name {
        "which" | "type" | "printenv" | "uname" | "cal" | "locale" | "tty" | "groups" | "users"
        | "uptime" | "lsof" | "man" => none(&[]),
        "command" => {
            none(&[]) && matches!(args.first().map(|a| a.text.as_str()), Some("-v" | "-V"))
        }
        "env" | "hostname" => args.is_empty(),
        "date" => {
            none(&["-s", "--set"])
                && args.iter().all(|a| {
                    a.text.starts_with(['+', '-']) || !a.text.chars().all(|c| c.is_ascii_digit())
                })
        }
        "tree" => none(&["-o"]),
        "rg" => none(&[
            "--pre",
            "--pre-glob",
            "--hostname-bin",
            "-z",
            "--search-zip",
        ]),
        "sort" => none(&[
            "-o",
            "--output",
            "--compress-program",
            "-T",
            "--temporary-directory",
        ]),
        "uniq" | "xxd" => none(&["-r", "-revert"]) && positional() <= 1,
        "find" => none(&[
            "-delete", "-exec", "-execdir", "-ok", "-okdir", "-fprint", "-fprint0", "-fprintf",
            "-fls",
        ]),
        "fd" => none(&["-x", "--exec", "-X", "--exec-batch"]),
        "sed" => known && sed_prints(args),
        "xargs" => xargs_reads(args),
        "git" => known && git_reads(args),
        "gh" => known && gh_reads(args),
        _ => false,
    }
}

/// Whether the word `a` gives the option `o`: `--output=x` is `--output`, and `-uo` holds `-o`.
fn option_is(a: &str, o: &str) -> bool {
    if o.starts_with("--") {
        // Long options may be cut short, as `--out`.
        let own = a.split('=').next().unwrap_or(a);
        return own.len() > 3 && own.starts_with("--") && o.starts_with(own);
    }
    if o.len() == 2 {
        a.starts_with('-') && !a.starts_with("--") && a.contains(&o[1..])
    } else {
        a == o
    }
}

/// `sed -n 1,20p FILE` and nothing more.
fn sed_prints(args: &[Word]) -> bool {
    let mut options = args.iter().take_while(|a| a.text.starts_with('-'));
    let quiet = options.clone().any(|o| o.text == "-n")
        && options.all(|o| matches!(o.text.as_str(), "-n" | "-E" | "-r" | "-e"));
    let script = args.iter().find(|a| !a.text.starts_with('-'));
    let late = args
        .iter()
        .skip_while(|a| a.text.starts_with('-'))
        .any(|a| a.text.starts_with('-'));
    quiet
        && !late
        && script.is_some_and(|s| {
            s.text.ends_with('p')
                && s.text
                    .chars()
                    .all(|c| c.is_ascii_digit() || "$,;p ".contains(c))
        })
}

/// `xargs` with a command that only reads, whatever names it gets.
fn xargs_reads(args: &[Word]) -> bool {
    let mut rest = args;
    while let Some(o) = rest.first().filter(|o| o.text.starts_with('-')) {
        rest = match o.text.as_str() {
            "-0" | "-r" | "--null" | "--no-run-if-empty" => &rest[1..],
            "-n" | "-I" | "-P" | "-L" | "-d" => rest.get(2..).unwrap_or_default(),
            _ => return false,
        };
    }
    rest.first()
        .is_some_and(|f| f.plain() && ALWAYS.contains(&f.text.as_str()))
}

fn git_reads(args: &[Word]) -> bool {
    let mut a = args;
    // Not `-C` or `-c`: another repository or setting may name programs to run.
    while a
        .first()
        .is_some_and(|x| x.text == "--no-pager" || x.text == "--no-optional-locks")
    {
        a = &a[1..];
    }
    let Some((sub, rest)) = a.split_first() else {
        return false;
    };
    let words: Vec<&str> = rest.iter().map(|w| w.text.as_str()).collect();
    if words
        .iter()
        .any(|w| option_is(w, "--output") || matches!(*w, "--ext-diff" | "--textconv"))
    {
        return false;
    }
    let only = |fine: &[&str]| {
        words
            .iter()
            .all(|w| fine.contains(w) || w.starts_with("--format=") || w.starts_with("--sort="))
    };
    match sub.text.as_str() {
        "status" | "log" | "show" | "diff" | "rev-parse" | "rev-list" | "ls-files" | "ls-tree"
        | "blame" | "describe" | "shortlog" | "cat-file" | "merge-base" | "name-rev"
        | "for-each-ref" | "diff-tree" | "diff-index" | "show-ref" | "count-objects"
        | "check-ignore" | "whatchanged" | "cherry" | "range-diff" | "var" => true,
        "grep" => !words
            .iter()
            .any(|w| option_is(w, "-O") || option_is(w, "--open-files-in-pager")),
        "branch" => only(&[
            "-a",
            "-r",
            "-v",
            "-vv",
            "--all",
            "--list",
            "--remotes",
            "--verbose",
            "--show-current",
            "--merged",
            "--no-merged",
        ]),
        "tag" => words.is_empty() || matches!(words[0], "-l" | "--list" | "-n"),
        "remote" => only(&["-v", "--verbose"]) || words.first() == Some(&"get-url"),
        "stash" | "worktree" => {
            words.first() == Some(&"list")
                || (sub.text == "stash" && words.first() == Some(&"show"))
        }
        "reflog" => words
            .first()
            .is_none_or(|w| *w == "show" || w.starts_with('-')),
        "config" => matches!(
            words.first(),
            Some(&("--get" | "--get-all" | "--list" | "-l" | "get" | "list"))
        ),
        "submodule" => words == ["status"],
        "version" | "--version" => true,
        _ => false,
    }
}

fn gh_reads(args: &[Word]) -> bool {
    let word = |i: usize| args.get(i).map_or("", |w| w.text.as_str());
    // These open a browser.
    if args
        .iter()
        .any(|a| matches!(a.text.as_str(), "--web" | "-w"))
    {
        return false;
    }
    match word(0) {
        "pr" => matches!(word(1), "view" | "list" | "diff" | "status" | "checks"),
        "issue" | "release" | "workflow" | "label" => matches!(word(1), "view" | "list" | "status"),
        "run" => matches!(word(1), "view" | "list"),
        "repo" => matches!(word(1), "view" | "list"),
        "search" => true,
        "auth" => {
            word(1) == "status"
                && !args
                    .iter()
                    .any(|a| option_is(&a.text, "-t") || option_is(&a.text, "--show-token"))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::super::parse;
    use super::*;

    #[test]
    fn looking_around_needs_no_question() {
        for s in [
            "ls -la",
            "cat a.rs | head -20 | grep -n 'fn main'",
            "rg --files | wc -l",
            "git status --short && git diff HEAD~1 -- src",
            "git --no-pager log --oneline -5 2>/dev/null",
            "find . -name '*.rs' -not -path './target/*'",
            "sed -n '10,40p' src/main.rs",
            "for f in src/*.rs; do echo \"$f\"; wc -l \"$f\"; done",
            "cd src && ls",
            "timeout 5 grep -r foo .",
            "LC_ALL=C sort names.txt | uniq -c",
            "find . -name x | xargs -n 1 cat",
            "command -v cargo; cargo --version",
            "gh pr view 12 --json title",
            "N=3; head -n $N a",
            "diff <(sort a) <(sort b)",
        ] {
            assert!(only_reads(&parse(s)), "{s}");
        }
    }

    #[test]
    fn whatever_may_change_something_is_not_reading() {
        for s in [
            "",
            "rm a",
            "ls > files.txt",
            "ls; rm a",
            "echo $(touch a)",
            "find . -delete",
            "find . -exec rm {} +",
            "find . $X",
            "sort -o a a",
            "sort -uo a a",
            "sort --outp=a a",
            "uniq a b",
            "sed -i s/a/b/ f",
            "sed -n 's/x/y/w out' f",
            "sed -n '1e touch x' f",
            "sed -n 1p f -i",
            "tree -o out",
            "rg --pre ./evil x",
            "git branch -D main",
            "git branch new",
            "git -C /tmp/evil status",
            "git -c core.pager=./evil log",
            "cd /tmp/evil && git status",
            "git diff --output=x",
            "git diff --ext-diff",
            "git grep -O./evil x",
            "git grep --open-files-in-pager=./evil x",
            "git stash",
            "git tag v1",
            "git config user.name x",
            "PATH=.:$PATH ls",
            "PATH=.; ls",
            "LD_PRELOAD=./x.so ls",
            "GIT_PAGER=./evil git log",
            "GIT_EXTERNAL_DIFF=./x git diff",
            "xargs rm",
            "xargs -a list cat",
            "echo x | xargs sh -c",
            "date -s tomorrow",
            "date 010100002030",
            "$CMD",
            "./ls",
            "env FOO=1 ls",
            "awk 'BEGIN{system(\"x\")}'",
            "python3 -c 'print(1)'",
            "curl example.com",
            "gh auth status --show-token",
            "gh pr view --web",
            "echo `id`",
            "tee a",
            "printf x >a",
            "cat a >&b",
        ] {
            assert!(!only_reads(&parse(s)), "{s}");
        }
    }

    #[test]
    fn places_with_secrets_are_known() {
        assert!(
            sensitive("cat ~/.ssh/config")
                && sensitive("cat .env")
                && sensitive("strings /proc/1/environ")
        );
        assert!(!sensitive("cat src/environment.rs"));
    }
}
