//! What a bash command would do, as far as it can be told from its text.
//!
//! This decides what runs without a question, so it never guesses: what [`parse`] doesn't
//! understand makes the whole script [`Script::opaque`], and an opaque script is asked about.

mod danger;
mod edits;
mod find;
mod ignored;
mod index;
mod keys;
mod pages;
mod parse;
mod places;
mod reads;
mod search;
mod specs;

pub(crate) use danger::danger;
pub(crate) use edits::{changes_inside, only_edits, resolve, sed_is_tame};
pub(crate) use index::tracked;
pub(crate) use keys::Look;
pub(crate) use pages::{is_of_skill, is_page, without_pages};
pub(crate) use parse::{Script, Simple, Word, parse};
pub(crate) use places::{brings_keys, is_kept, opens_secret};
pub(crate) use reads::{
    Here, Reader, keys_shown, looks_elsewhere, names_secrets, only_looks, only_reads,
    reaches_others,
};

/// Programs whose first word says little, because the second names what they do.
const WITH_SUBCOMMANDS: [&str; 55] = [
    "apt",
    "apt-get",
    "aws",
    "az",
    "bazel",
    "blood",
    "brew",
    "bun",
    "bundle",
    "cargo",
    "composer",
    "conda",
    "deno",
    "docker",
    "docker-compose",
    "doppler",
    "dotnet",
    "fnm",
    "gcloud",
    "gh",
    "git",
    "go",
    "gradle",
    "hatch",
    "helm",
    "heroku",
    "jj",
    "kubectl",
    "lerna",
    "make",
    "mamba",
    "mix",
    "mvn",
    "nix",
    "npm",
    "npx",
    "nx",
    "op",
    "pdm",
    "pip",
    "pip3",
    "pipenv",
    "pixi",
    "pnpm",
    "podman",
    "poetry",
    "pyenv",
    "rbenv",
    "rustup",
    "rye",
    "swift",
    "turbo",
    "uv",
    "volta",
    "yarn",
];
/// Programs that run whatever they are given, or change what they like, so that a rule on their name
/// would allow anything. Versions behind the name are left out, as in `python3.12`.
const RUNS_ANYTHING: [&str; 138] = [
    ".",
    "arch",
    "ash",
    "at",
    "awk",
    "aws-vault",
    "bash",
    "batch",
    "bunx",
    "busybox",
    "bwrap",
    "caffeinate",
    "ccache",
    "chamber",
    "chpst",
    "chroot",
    "chrt",
    "cmd",
    "command",
    "concurrently",
    "cross-env",
    "csh",
    "dash",
    "dbus-run-session",
    "doas",
    "dotenv",
    "dotenvx",
    "eatmydata",
    "ed",
    "elixir",
    "elvish",
    "emacs",
    "entr",
    "env",
    "erl",
    "esno",
    "eval",
    "ex",
    "exec",
    "expect",
    "faketime",
    "find",
    "firejail",
    "fish",
    "flock",
    "gawk",
    "gdb",
    "genv",
    "gfind",
    "ghci",
    "gnice",
    "gnohup",
    "gsed",
    "gstdbuf",
    "gtar",
    "gtimeout",
    "gxargs",
    "iex",
    "ionice",
    "ipython",
    "irb",
    "jiti",
    "jshell",
    "julia",
    "ksh",
    "lldb",
    "ltrace",
    "lua",
    "luajit",
    "mawk",
    "nawk",
    "nice",
    "node",
    "nodejs",
    "nodemon",
    "nohup",
    "nsenter",
    "nu",
    "nvim",
    "onchange",
    "osascript",
    "parallel",
    "perl",
    "php",
    "pipx",
    "pkexec",
    "powershell",
    "prlimit",
    "pwsh",
    "pypy",
    "python",
    "rlwrap",
    "rm",
    "rscript",
    "rsync",
    "ruby",
    "runcon",
    "runuser",
    "screen",
    "script",
    "sed",
    "sem",
    "setsid",
    "sg",
    "sh",
    "source",
    "ssh",
    "sshpass",
    "stdbuf",
    "strace",
    "su",
    "sudo",
    "systemd-inhibit",
    "systemd-run",
    "tar",
    "taskset",
    "tclsh",
    "tcsh",
    "time",
    "timeout",
    "tmux",
    "toybox",
    "ts-node",
    "tsx",
    "unbuffer",
    "unshare",
    "uvx",
    "vi",
    "vim",
    "vite-node",
    "watch",
    "watchexec",
    "wish",
    "xargs",
    "xvfb-run",
    "zip",
    "zsh",
    "zx",
];
/// Programs that do what they are for by themselves, and run anything if they are told to. A rule on
/// one of them would allow that as well.
const RUNS_IF_TOLD: [&str; 54] = [
    "alacritty",
    "ansible",
    "ansible-playbook",
    "asdf",
    "bpython",
    "cheaphand",
    "claude",
    "codex",
    "copilot",
    "corepack",
    "crontab",
    "dc",
    "direnv",
    "emacsclient",
    "fakeroot",
    "fd",
    "fdfind",
    "fly",
    "flyctl",
    "gnome-terminal",
    "groovy",
    "hyperfine",
    "java",
    "jbang",
    "kitty",
    "konsole",
    "kotlin",
    "less",
    "m4",
    "man",
    "mise",
    "mysql",
    "nc",
    "ncat",
    "netcat",
    "nix-shell",
    "perf",
    "proot",
    "psql",
    "rg",
    "scala",
    "scp",
    "setpriv",
    "sftp",
    "socat",
    "sort",
    "sqlite3",
    "ssh-keygen",
    "tcpdump",
    "valgrind",
    "vimdiff",
    "wezterm",
    "xterm",
    "zellij",
];
/// Words by which a command that a rule names would run, or write to, whatever comes with them.
const HANDS_ON: [(&str, &[&str], &[&str]); 14] = [
    ("git", &["push"], &["--receive-pack", "--exec", "ext::"]),
    ("git", &["fetch", "pull"], &["--upload-pack", "ext::"]),
    (
        "git",
        &["clone"],
        &[
            "--upload-pack",
            "-u",
            "--template",
            "--config",
            "-c",
            "ext::",
        ],
    ),
    ("git", &["init"], &["--template"]),
    (
        "git",
        &["remote", "ls-remote"],
        &["--upload-pack", "--exec", "ext::"],
    ),
    ("git", &["rebase"], &["--exec", "-x"]),
    (
        "git",
        &["diff", "grep", "log", "show"],
        &["--output", "--open-files-in-pager", "-O"],
    ),
    ("git", &["archive"], &["--exec", "--output", "-o"]),
    (
        "go",
        &["build", "generate", "install", "list", "run", "test", "vet"],
        &[
            "-exec",
            "-toolexec",
            "-vettool",
            "--exec",
            "--toolexec",
            "--vettool",
        ],
    ),
    (
        "make",
        &[],
        &[
            "--eval",
            "--file",
            "--makefile",
            "-E",
            "-f",
            "SHELL=",
            "MAKEFLAGS=",
            "$(",
            "${",
        ],
    ),
    (
        "npm",
        &[],
        &[
            "--globalconfig",
            "--node-options",
            "--script-shell",
            "--userconfig",
        ],
    ),
    ("pnpm", &[], &["--script-shell"]),
    ("kubectl", &[], &["--kubeconfig"]),
    ("helm", &[], &["--kubeconfig", "--post-renderer"]),
];
/// Second words whose third is a program or a script: `uv run pytest`.
const RUNNERS: [&str; 4] = ["run", "exec", "x", "dlx"];
/// Those of [`WITH_SUBCOMMANDS`] whose `create NAME` and `init NAME` run a package.
const MAKERS: [&str; 4] = ["bun", "npm", "pnpm", "yarn"];
/// Commands that take another one along, or a setting that names one, wherever it stands.
const TAKES_COMMANDS: [(&str, &[&str]); 15] = [
    ("deno", &["eval", "run"]),
    ("docker", &["compose", "container", "exec", "run"]),
    (
        "git",
        &[
            "bisect",
            "config",
            "credential",
            "difftool",
            "filter-branch",
            "hook",
            "mergetool",
            "submodule",
        ],
    ),
    ("kubectl", &["debug", "exec", "run"]),
    ("podman", &["compose", "container", "exec", "run"]),
    ("rustup", &["run"]),
    ("uv", &["tool"]),
    ("docker-compose", &["exec", "run"]),
    ("gcloud", &["compute"]),
    ("gh", &["alias", "extension"]),
    ("heroku", &["run"]),
    ("nix", &["develop", "shell"]),
    ("npm", &["config", "explore", "set"]),
    ("pnpm", &["config", "set"]),
    ("yarn", &["config"]),
];

/// The name of a program without its folder.
fn short(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Whether `name` is a program that runs whatever it is given.
pub(crate) fn runs_anything(name: &str) -> bool {
    let low = short(name).to_lowercase();
    let low = low.strip_suffix(".exe").unwrap_or(&low);
    let bare = low.trim_end_matches(|c: char| c.is_ascii_digit() || ".-".contains(c));
    [low, bare]
        .iter()
        .any(|n| (!n.is_empty() || low == ".") && RUNS_ANYTHING.contains(n))
}

/// Whether `command` runs the program `name`, or may do so where that can't be seen. One that only names
/// a folder like it doesn't.
pub(crate) fn may_run(command: &str, name: &str) -> bool {
    let apart = |c: char| c.is_whitespace() || "\"'\\;|&()$`=,".contains(c);
    let bare = command.replace(['"', '\'', '\\'], "");
    let is = |w: &str| short(w) == name;
    if !(command.split(apart).any(is) || bare.split(apart).any(is)) {
        return false;
    }
    let s = parse(command);
    let runs = |c: &Simple| {
        let words = bared(c);
        words
            .first()
            .is_some_and(|w| !w.plain() || is(&w.text) || runs_anything(&w.text))
    };
    s.opaque || s.commands.iter().any(runs)
}

/// Whether the command, one of `s`, is told to run or to write to something that a rule on its first
/// two words says nothing of: `git push --receive-pack='…'`.
pub(crate) fn hands_on(s: &Script, c: &Simple) -> bool {
    let w = unwrapped(&c.words);
    let Some((first, rest)) = w.split_first() else {
        return false;
    };
    let name = short(&first.text);
    // What comes after `--` is for the script.
    let end = rest.iter().position(|w| name == "npm" && w.text == "--");
    let rest = &rest[..end.unwrap_or(rest.len())];
    let sub = rest.first().map_or("", |w| w.text.as_str());
    let hands = |t: &str, by: &str| {
        let option = t.split('=').next().unwrap_or(t);
        if ["git", "npm"].contains(&name) && by.starts_with("--") {
            // These take the beginning of an option for the whole.
            option.len() > 3 && by.starts_with(option)
        } else if by.len() == 2 && by.starts_with('-') {
            t.starts_with('-') && !t.starts_with("--") && t.contains(&by[1..])
        } else if by.starts_with('-') {
            option == by
        } else {
            t.starts_with(by) || (by.starts_with('$') && t.contains(by))
        }
    };
    let known = HANDS_ON
        .iter()
        .find(|(n, subs, _)| *n == name && (subs.is_empty() || subs.contains(&sub)));
    let Some((_, _, by)) = known else {
        return false;
    };
    // Its variables may hold such words, and so may what another command says.
    let set = s.commands.iter().flat_map(|c| &c.assigns).map(|(_, w)| w);
    let looped = s.loops.iter().flat_map(|(_, l)| l);
    // `go test $(go list ./...)`: names, as the program itself says them.
    let own = |w: &Word| {
        let mut all = w.from.iter().flat_map(|f| &s.commands[f.clone()]);
        all.all(|c| {
            let by = c.words.first().map(|w| w.text.as_str());
            by == Some(name)
                || by.is_some_and(|b| ["git", "grep", "head", "sort", "tail"].contains(&b))
        })
    };
    rest.iter().any(|w| w.text.starts_with("$(…)") && !own(w))
        || rest
            .iter()
            .chain(set)
            .chain(looped)
            .any(|w| by.iter().any(|b| hands(&w.text.replace("$(…)", ""), b)))
}

/// Most scripts within scripts that are looked at.
const MOST_INNER: usize = 50;

/// The scripts that are handed to a shell in a word of this one, and those in them.
pub(crate) fn inner(s: &Script) -> Vec<Script> {
    let mut out: Vec<Script> = Vec::new();
    let mut at = 0;
    loop {
        let from = if at == 0 { s } else { &out[at - 1] };
        let found: Vec<_> = from.commands.iter().filter_map(handed).collect();
        out.extend(found);
        at += 1;
        if at > out.len() || out.len() > MOST_INNER {
            return out;
        }
    }
}

fn handed(c: &Simple) -> Option<Script> {
    let w = bared(c);
    let (first, rest) = w.split_first()?;
    let text = match short(&first.text) {
        "eval" => {
            let words: Vec<_> = rest.iter().map(|w| w.text.as_str()).collect();
            words.join(" ")
        }
        "ash" | "bash" | "dash" | "fish" | "ksh" | "sh" | "zsh" => {
            // `-lc` as well.
            let is = |w: &Word| w.text.starts_with('-') && !w.text.starts_with("--");
            let at = rest.iter().position(|w| is(w) && w.text.contains('c'))?;
            rest.get(at + 1)?.text.clone()
        }
        _ => return None,
    };
    Some(parse(&text))
}

/// The words of a command as a rule names them: without what wraps it, without the folder of its
/// program and without the options in front of its second word.
pub(crate) fn bared(c: &Simple) -> Vec<Word> {
    let mut w = unwrapped(&c.words);
    // Wrappers with words of their own.
    while let Some((first, rest)) = w.split_first() {
        let valued: &[&str] = match short(&first.text) {
            "env" => &["-u", "-C", "-S", "--unset", "--chdir"],
            "sudo" | "doas" => &["-u", "-g", "-h", "-p", "-C", "-D", "-R", "-T", "-U"],
            "nice" | "ionice" | "nohup" | "setsid" | "stdbuf" | "time" | "timeout" | "command"
            | "exec" | "builtin" | "busybox" => &["-n", "-c", "-a", "-s", "-k", "-i", "-o", "-e"],
            _ => break,
        };
        let mut rest = without_options(rest, valued);
        if short(&first.text) == "timeout" {
            rest = rest.get(1..).unwrap_or_default();
        }
        while rest.first().is_some_and(|a| a.text.contains('=')) {
            rest = &rest[1..];
        }
        w = unwrapped(rest);
    }
    let Some((first, rest)) = w.split_first() else {
        return Vec::new();
    };
    let name = short(&first.text);
    let rest = if WITH_SUBCOMMANDS.contains(&name) {
        without_options(
            rest,
            &[
                "-C",
                "-c",
                "--git-dir",
                "--work-tree",
                "--namespace",
                "-n",
                "--context",
                "-H",
                "--host",
                "--prefix",
                "-w",
                "--filter",
                "-F",
                "--cwd",
                "--dir",
                "--project",
                "--directory",
                "--config",
                "--manifest-path",
                "-R",
                "--repo",
                "--exec-path",
            ],
        )
    } else {
        rest
    };
    let mut program = first.clone();
    program.text = name.to_owned();
    let mut out = vec![program];
    out.extend(rest.iter().cloned());
    out
}

fn without_options<'a>(mut w: &'a [Word], valued: &[&str]) -> &'a [Word] {
    while let Some(o) = w.first().filter(|o| o.text.starts_with('-')) {
        let skip = 1 + usize::from(valued.contains(&o.text.as_str()));
        w = w.get(skip..).unwrap_or_default();
    }
    w
}

/// The words of a command without what only wraps it, such as `timeout 5` or `nohup`.
pub(crate) fn unwrapped(words: &[Word]) -> &[Word] {
    let mut w = words;
    loop {
        let Some(first) = w.first().filter(|f| !f.dynamic) else {
            return w;
        };
        let mut rest = &w[1..];
        let mut skip = |valued: &[&str]| {
            while let Some(o) = rest
                .first()
                .filter(|o| o.text.starts_with('-') && o.text.len() > 1)
            {
                rest = &rest[1..];
                if valued.contains(&o.text.as_str()) {
                    rest = rest.get(1..).unwrap_or_default();
                }
            }
        };
        match first.text.as_str() {
            "timeout" => {
                skip(&["-s", "--signal", "-k", "--kill-after"]);
                rest = rest.get(1..).unwrap_or_default();
            }
            "nice" => skip(&["-n", "--adjustment"]),
            "stdbuf" => skip(&["-i", "-o", "-e"]),
            "nohup" | "time" | "builtin" => {}
            // `command -v NAME` asks where a program is.
            "command" if !rest.first().is_some_and(|o| o.text.starts_with('-')) => {}
            _ => return w,
        }
        if rest.is_empty() {
            return w;
        }
        w = rest;
    }
}

/// What takes a script to another folder.
const MOVERS: [&str; 3] = ["cd", "popd", "pushd"];

/// Where a command takes the script that it is in, or `None` for one that takes it nowhere. The
/// place itself is `None` where nobody can tell it: `cd -`, `popd` or `cd "$X"`.
pub(crate) fn moves(c: &Simple) -> Option<Option<String>> {
    let words = bared(c);
    let (first, rest) = words.split_first()?;
    let name = first.text.as_str();
    if !MOVERS.contains(&name) {
        return None;
    }
    let is_option = |w: &&Word| w.text.starts_with('-') && w.text != "--";
    let options = rest.iter().take_while(is_option).count();
    let known = rest[..options]
        .iter()
        .all(|o| ["-L", "-P", "-e"].contains(&o.text.as_str()));
    let rest = &rest[options..];
    let rest = match rest.first() {
        Some(w) if w.text == "--" => &rest[1..],
        _ => rest,
    };
    let to = match rest {
        // `pushd +1` turns the folders it has.
        [to] if known && name != "popd" && to.plain() && !to.text.starts_with(['-', '+']) => to,
        _ => return Some(None),
    };
    Some(Some(to.text.clone()))
}

/// The start of a command that a rule can name, such as `git commit`: enough to say what it does.
/// `None` where only the whole command would say so.
pub(crate) fn stem(c: &Simple) -> Option<String> {
    let w = unwrapped(&c.words);
    let name = w.first().filter(|f| f.plain())?.text.as_str();
    if runs_anything(name) || !c.assigns.is_empty() {
        return None;
    }
    let short = short(name);
    // What a rule let through is somewhere else after these.
    if RUNS_IF_TOLD.contains(&short) || MOVERS.contains(&short) {
        return None;
    }
    if !WITH_SUBCOMMANDS.contains(&short) {
        return Some(name.to_owned());
    }
    let named = |i: usize| {
        w.get(i)
            .filter(|s| s.plain() && !s.text.starts_with(['-', '+']))
            .map(|s| s.text.as_str())
    };
    let sub = named(1)?;
    if TAKES_COMMANDS
        .iter()
        .any(|(n, subs)| *n == short && subs.contains(&sub))
    {
        return None;
    }
    // `npm run build` and `cargo run` are only as narrow as what they run.
    let makes = MAKERS.contains(&short) && ["create", "init"].contains(&sub);
    if RUNNERS.contains(&sub) || makes {
        let what = named(2).filter(|w| !runs_anything(w))?;
        return Some(format!("{name} {sub} {what}"));
    }
    (!runs_anything(sub)).then(|| format!("{name} {sub}"))
}
