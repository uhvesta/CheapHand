//! The folders that cheaphand makes itself: a session that was started in no folder gets an empty
//! one, `spaces/brave-otter`, and those under it work there too.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use cheaphand_text::plural;

use crate::config::{Env, own_env};
use crate::store::list_sessions;

const FIRST: [&str; 40] = [
    "amber", "bold", "brave", "bright", "brisk", "calm", "clear", "clever", "cosy", "crisp",
    "eager", "early", "fair", "fleet", "fond", "gentle", "glad", "golden", "green", "happy",
    "jolly", "keen", "kind", "light", "lively", "lucky", "mellow", "merry", "mild", "neat",
    "nimble", "proud", "quick", "quiet", "rapid", "silver", "snowy", "steady", "sunny", "warm",
];
const SECOND: [&str; 40] = [
    "acorn", "badger", "beacon", "birch", "brook", "canyon", "cedar", "cloud", "comet", "coral",
    "dune", "falcon", "fern", "finch", "fjord", "garden", "harbor", "hazel", "heron", "island",
    "lagoon", "lantern", "lark", "maple", "meadow", "moss", "orchard", "otter", "pebble", "pine",
    "plover", "prairie", "reef", "river", "sparrow", "spruce", "summit", "thistle", "tulip",
    "willow",
];

/// Names tried before a number is added.
const TRIES: usize = 20;
/// How deep checkouts are looked for in a space.
const DEEP: usize = 6;

/// Files and folders that a build or a package manager makes again.
const MADE: [&str; 20] = [
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "venv",
    ".venv",
    "__pycache__",
    ".cache",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    ".gradle",
    ".next",
    ".turbo",
    "coverage",
    "bazel-bin",
    "bazel-out",
    ".DS_Store",
];
const MADE_ENDS: [&str; 5] = [".pyc", ".o", ".log", ".class", ".egg-info"];

pub(crate) fn spaces(home: &Path) -> PathBuf {
    // The way sessions' folders are written down: without links in it.
    let home = fs::canonicalize(home).unwrap_or_else(|_| home.to_owned());
    home.join("spaces")
}

/// Makes a folder with a name that nobody has to think of.
///
/// # Errors
/// If there can't be one.
pub fn make_space(home: &Path) -> io::Result<PathBuf> {
    let all = spaces(home);
    fs::create_dir_all(&all)?;
    for n in 1.. {
        let r = uuid::Uuid::new_v4().into_bytes();
        let pick = |of: &[&'static str; 40], a: u8, b: u8| {
            of[usize::from(u16::from_be_bytes([a, b])) % of.len()]
        };
        let mut name = format!("{}-{}", pick(&FIRST, r[0], r[1]), pick(&SECOND, r[2], r[3]));
        if n > TRIES {
            name.push_str(&format!("-{n}"));
        }
        match fs::create_dir(all.join(&name)) {
            Ok(()) => return Ok(all.join(name)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!("the numbers don't end")
}

/// Longest name of a folder that is made from a title.
const MOST_NAME: usize = 40;

/// What a title comes to as the name of a folder, or nothing.
fn name_of(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= MOST_NAME {
            break;
        }
    }
    out.trim_end_matches('-').to_owned()
}

/// Makes a folder for a session with an intent, named by its title, in the folder of the one above it
/// if that has one of its own. Those that are `taken` belong to others, though they may be gone.
///
/// # Errors
/// If there can't be one.
pub fn make_named_space(
    home: &Path,
    above: Option<&Path>,
    title: &str,
    taken: impl Fn(&Path) -> bool,
) -> io::Result<PathBuf> {
    let name = match (name_of(title), above) {
        (n, None) if n.is_empty() => return make_space(home),
        (n, _) if n.is_empty() => "piece".to_owned(),
        (n, _) => n,
    };
    let all = above.map_or_else(|| spaces(home), Path::to_owned);
    fs::create_dir_all(&all)?;
    for n in 1.. {
        let at = all.join(if n == 1 {
            name.clone()
        } else {
            format!("{name}-{n}")
        });
        if taken(&at) {
            continue;
        }
        match fs::create_dir(&at) {
            Ok(()) => return Ok(at),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!("the numbers don't end")
}

/// The space that `cwd` is, or is in.
pub fn space_of(home: &Path, cwd: &Path) -> Option<PathBuf> {
    let all = spaces(home);
    let within = cwd.strip_prefix(&all).ok()?;
    // With `..` in it, it would be another folder, such as the one around them all.
    let plain = |c: Component| matches!(c, Component::Normal(_));
    let name = within
        .components()
        .all(plain)
        .then(|| within.iter().next())??;
    Some(all.join(name))
}

/// Takes a space away that nothing was put in and that no saved session works in.
pub fn drop_empty_space(home: &Path, cwd: &Path) {
    let Some(space) = space_of(home, cwd) else {
        return;
    };
    if !list_sessions(home)
        .iter()
        .any(|s| s.cwd.starts_with(&space))
    {
        // It fails, as it should, if there is anything in it.
        let _ = fs::remove_dir(space);
    }
}

/// The spaces that go when `gone` are deleted: nobody else works in them. `open` are the folders of
/// other sessions that may not be saved yet.
pub fn spaces_left(home: &Path, gone: &[String], open: &[PathBuf]) -> Vec<PathBuf> {
    let all = list_sessions(home);
    let mut out: Vec<PathBuf> = Vec::new();
    // Any of them may be the folder of one whose record can't be read.
    let lost = |s: &crate::SessionInfo| s.damaged.is_some() && s.cwd.as_os_str().is_empty();
    if all.iter().any(lost) {
        return out;
    }
    for s in all.iter().filter(|s| gone.contains(&s.id)) {
        let Some(space) = space_of(home, &s.cwd) else {
            continue;
        };
        let used = |o: &&crate::SessionInfo| !gone.contains(&o.id) && o.cwd.starts_with(&space);
        let used = all.iter().any(|o| used(&o)) || open.iter().any(|o| o.starts_with(&space));
        if space.is_dir() && !out.contains(&space) && !used {
            out.push(space);
        }
    }
    out
}

pub(crate) fn git(at: &Path, args: &[&str]) -> Option<String> {
    let out = git_in(at).args(args).stderr(Stdio::null()).output().ok()?;
    let text = || String::from_utf8_lossy(&out.stdout).into_owned();
    out.status.success().then(text)
}

/// Settings that name a program for a look: one to pass files through, to check a signature, to
/// fetch what a repository leaves out until somebody looks at it, and to keep old files.
const PROGRAMS: &str = r"^(filter\.|log\.showsignature$|gpg\.|credential\.|gc\.recentobjectshook$|core\.(sshcommand|askpass|gitproxy|alternaterefscommand)$|remote\..*\.(uploadpack|vcs)$)";

/// Settings that say whom Git talks to and what it tells them: with a proxy and no look at its
/// certificate, a sign-in would go to somebody else.
const NETWORK: &str = r"^(http\.(.*\.)?(proxy|sslverify|sslcainfo|sslcapath|curloptresolve|extraheader|cookiefile)$|remote\..*\.(proxy|url)$)";

/// What is set the same for every such command. Tidying up runs programs that the settings name, and
/// a repository within has settings of its own.
const ALWAYS: [(&str, &str); 6] = [
    ("core.fsmonitor", "false"),
    ("core.hooksPath", "/dev/null"),
    ("protocol.ext.allow", "never"),
    ("gc.auto", "0"),
    ("maintenance.auto", "false"),
    ("submodule.recurse", "false"),
];

/// Git in the repository at `at`, without the programs that its own settings name for a look at its
/// files: nobody was asked about those, and it may be a download.
pub(crate) fn git_in(at: &Path) -> Command {
    let mut c = plain_git(at);
    c.envs(quiet_git(at, &own_env()));
    c
}

fn plain_git(at: &Path) -> Command {
    let mut c = Command::new("git");
    c.args(["-c", "core.fsmonitor=false"])
        .arg("-C")
        .arg(at)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null());
    c
}

/// A setting of Git's, as it lists them.
struct Named {
    /// Whether the repository says so, and not its user.
    theirs: bool,
    name: String,
    value: String,
}

fn settings_of(at: &Path, env: &Env) -> Vec<Named> {
    let out = plain_git(at)
        .env_clear()
        .envs(env)
        .args(["config", "--show-scope", "-z", "--get-regexp"])
        .arg(format!("{PROGRAMS}|{NETWORK}"))
        .output();
    let out = out.map(|o| o.stdout).unwrap_or_default();
    let out = String::from_utf8_lossy(&out);
    let all: Vec<&str> = out.split('\0').collect();
    let named = |[scope, said]: &[&str; 2]| {
        // One without a value is one that is on.
        let (name, value) = said.split_once('\n').unwrap_or((said, "true"));
        Named {
            theirs: matches!(*scope, "local" | "worktree"),
            name: name.to_owned(),
            value: value.to_owned(),
        }
    };
    all.as_chunks().0.iter().map(named).collect()
}

/// The variables that keep Git from running those programs, and from going by what the repository
/// says of the network, also where another program runs it. `env` is what it runs with otherwise.
pub fn quiet_git(at: &Path, env: &Env) -> Vec<(String, String)> {
    let all = settings_of(at, env);
    let mut off: Vec<(&str, &str)> = Vec::new();
    for s in all.iter().filter(|s| s.theirs) {
        if s.name.ends_with(".url") || off.iter().any(|o| o.0 == s.name) {
            continue;
        }
        off.extend(
            users_own(&all, env, &s.name)
                .into_iter()
                .map(|v| (&*s.name, v)),
        );
    }
    let mut out = Vec::new();
    // Of the proxies for `git://` the first counts, which is the repository's own.
    if off.iter().any(|o| o.0 == "core.gitproxy") && !env.contains_key("GIT_PROXY_COMMAND") {
        out.push(("GIT_PROXY_COMMAND".to_owned(), String::new()));
    }
    // In the environment, since a name with `=` in it can't be told by `-c`.
    let had = env.get("GIT_CONFIG_COUNT").and_then(|n| n.parse().ok());
    let mut n: usize = had.unwrap_or_default();
    for (name, value) in off.into_iter().chain(ALWAYS) {
        out.push((format!("GIT_CONFIG_KEY_{n}"), name.to_owned()));
        out.push((format!("GIT_CONFIG_VALUE_{n}"), value.to_owned()));
        n += 1;
    }
    out.push(("GIT_CONFIG_COUNT".to_owned(), n.to_string()));
    out
}

/// What to say in place of the repository's own `name`: that it is nothing, and after it what the
/// user's settings come to there, which it would hide.
fn users_own<'a>(all: &'a [Named], env: &'a Env, name: &str) -> Vec<&'a str> {
    let (first, key) = name.rsplit_once('.').unwrap_or(("", name));
    let (part, of) = first.split_once('.').unwrap_or((first, ""));
    let own = |name: &str| {
        let own = all.iter().filter(|s| !s.theirs && s.name == name);
        own.map(|s| &*s.value).collect::<Vec<_>>()
    };
    let mut out = vec![match key {
        "required" => "false",
        "sslverify" => "true",
        // Without a word on it Git goes by these.
        "proxy" => ["https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"]
            .iter()
            .find_map(|v| env.get(*v))
            .map_or("", String::as_str),
        _ => "",
    }];
    match (part, key) {
        ("http", _) => out.extend(for_address(all, key, of)),
        ("remote", "proxy") => {
            let url = format!("{first}.url");
            let url = all.iter().rfind(|s| s.name == url);
            out.extend(for_address(all, key, url.map_or("", |s| &s.value)));
            out.extend(own(name));
        }
        _ => {}
    }
    out
}

/// The user's own `http.*.KEY` for an address: those that name the most of it.
fn for_address<'a>(all: &'a [Named], key: &str, address: &str) -> Vec<&'a str> {
    let plain = |a: &str| {
        let a = a.trim_end_matches('/').to_lowercase();
        match a.split_once("://") {
            Some((how, rest)) => {
                let host = rest.find('/').unwrap_or(rest.len());
                let from = rest[..host].rfind('@').map_or(0, |i| i + 1);
                format!("{how}://{}", &rest[from..])
            }
            None => a,
        }
    };
    let address = plain(address);
    let mut most = 0;
    let mut out = Vec::new();
    for s in all.iter().filter(|s| !s.theirs) {
        let of = s
            .name
            .strip_prefix("http.")
            .and_then(|n| n.strip_suffix(key));
        let Some(of) = of.map(|of| plain(of.trim_end_matches('.'))) else {
            continue;
        };
        let rest = address.strip_prefix(&*of);
        let fits = of.is_empty() || rest.is_some_and(|r| r.is_empty() || r.starts_with('/'));
        if !fits || of.len() < most {
            continue;
        }
        if of.len() > most {
            most = of.len();
            out.clear();
        }
        out.push(&*s.value);
    }
    out
}

/// What is in a space.
#[derive(Default)]
struct Found {
    /// Working folders of Git, and whether the repository itself is in them.
    checkouts: Vec<(PathBuf, bool)>,
    loose: Vec<PathBuf>,
}

fn look(at: &Path, deep: usize, out: &mut Found) {
    let git = at.join(".git");
    if git.exists() {
        return out.checkouts.push((at.to_owned(), git.is_dir()));
    }
    // A repository without a working folder.
    if at.join("HEAD").is_file() && at.join("objects").is_dir() {
        return out.checkouts.push((at.to_owned(), true));
    }
    for e in fs::read_dir(at).into_iter().flatten().flatten() {
        let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
        if is_dir && deep > 0 {
            look(&e.path(), deep - 1, out);
        } else {
            out.loose.push(e.path());
        }
    }
}

/// What Git ignores in a checkout, but for what is made or fetched again. It is in no commit: often
/// keys, or a database.
fn ignored(at: &Path) -> Vec<String> {
    let args = [
        "-c",
        "core.quotePath=false",
        "status",
        "--porcelain",
        "--ignore-submodules=dirty",
        "--ignored",
    ];
    let all = git(at, &args).unwrap_or_default();
    let all = all.lines().filter_map(|l| l.strip_prefix("!! "));
    all.filter(|p| !is_made(p)).map(str::to_owned).collect()
}

/// Whether a build or a package manager makes this again, by its name.
pub(crate) fn is_made(path: &str) -> bool {
    let path = path.trim_end_matches('/');
    let name = path.rsplit('/').next().unwrap_or_default();
    MADE.contains(&name) || MADE_ENDS.iter().any(|e| name.ends_with(e))
}

/// How many files are changed in a checkout, those of the repositories within included. Each of them
/// is asked by itself, since Git would go by its settings.
fn uncommitted(at: &Path, deep: usize) -> Option<usize> {
    let own = git(at, &["status", "--porcelain", "--ignore-submodules=dirty"])?;
    let all = git(at, &["ls-files", "--stage", "-z"]).unwrap_or_default();
    let within = all
        .split('\0')
        .filter(|l| l.starts_with("160000 "))
        .filter_map(|l| Some(at.join(l.split_once('\t')?.1)))
        .filter(|d| deep > 0 && d.join(".git").exists());
    let more = within.filter_map(|d| uncommitted(&d, deep - 1));
    Some(own.lines().count() + more.sum::<usize>())
}

/// What would be lost with a space: work in its checkouts that is nowhere else, and files that
/// are in none.
pub fn losses(space: &Path) -> Vec<String> {
    let mut found = Found::default();
    look(space, DEEP, &mut found);
    let named = |p: &Path| {
        let p = p.strip_prefix(space).unwrap_or(p).display().to_string();
        if p.is_empty() {
            "the folder".to_owned()
        } else {
            p
        }
    };
    let mut out = Vec::new();
    for (at, whole) in &found.checkouts {
        let lines = |args: &[&str]| git(at, args).map(|t| t.lines().count());
        let mut said = Vec::new();
        match uncommitted(at, DEEP) {
            Some(0) => {}
            Some(n) => said.push(plural(n, "uncommitted file")),
            // A bare one has no files.
            None if at.join(".git").exists() => said.push("Git can't read it".to_owned()),
            None => {}
        }
        let hidden = ignored(at);
        match &hidden[..] {
            [] => {}
            [one] => said.push(format!("{one}, which Git ignores")),
            many => {
                let and = if many.len() > 3 { " …" } else { "" };
                let first = many[..many.len().min(3)].join(", ");
                said.push(format!(
                    "{} that Git ignores: {first}{and}",
                    plural(many.len(), "file")
                ));
            }
        }
        // The commits of a worktree are where its repository is.
        if *whole {
            let args = [
                "log",
                "--oneline",
                "--branches",
                "HEAD",
                "--not",
                "--remotes",
            ];
            let n = lines(&args)
                .or_else(|| lines(&["log", "--oneline", "--branches", "--not", "--remotes"]));
            if let Some(n) = n.filter(|n| *n > 0) {
                said.push(
                    plural(n, "commit")
                        + " that "
                        + if n == 1 { "is" } else { "are" }
                        + " pushed nowhere",
                );
            }
            if let Some(n) = lines(&["stash", "list"]).filter(|n| *n > 0) {
                said.push(plural(n, "stash"));
            }
        }
        if !said.is_empty() {
            out.push(format!("{}: {}", named(at), said.join(", ")));
        }
    }
    match &found.loose[..] {
        [] => {}
        [one] => out.push(format!("{}, which is in no repository", named(one))),
        many => {
            let mut names: Vec<_> = many.iter().take(3).map(|p| named(p)).collect();
            names.sort();
            let and = if many.len() > 3 { " …" } else { "" };
            out.push(format!(
                "{} in no repository: {}{and}",
                plural(many.len(), "file"),
                names.join(", ")
            ));
        }
    }
    out
}

/// Deletes a space with all that is in it. Repositories elsewhere forget the worktrees they had
/// there.
///
/// # Errors
/// If something of it can't be deleted.
pub fn remove_space(space: &Path) -> io::Result<()> {
    let mut found = Found::default();
    look(space, DEEP, &mut found);
    let worktrees = found.checkouts.iter().filter(|c| !c.1);
    let of: Vec<_> = worktrees
        .map(|(at, _)| crate::main_repository(at))
        .filter(|r| !r.starts_with(space))
        .collect();
    fs::remove_dir_all(space)?;
    for r in of {
        git(&r, &["worktree", "prune"]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{SessionInfo, save_session};

    fn save(home: &Path, id: &str, cwd: &Path) {
        let s = SessionInfo {
            id: id.into(),
            cwd: cwd.to_owned(),
            ..SessionInfo::default()
        };
        save_session(home, &s).unwrap();
    }

    #[test]
    fn a_repository_names_no_way_to_the_network_but_its_user_does() {
        let t = tempfile::tempdir().unwrap();
        let at = t.path().join("p");
        fs::create_dir(&at).unwrap();
        fs::write(
            t.path().join(".gitconfig"),
            "[http]\n\tproxy = http://corp\n\tsslCAInfo = /corp.pem\n\textraHeader = X-Own: 1\n\textraHeader = X-Own: 2\n\tsslVerify\n\
             [http \"https://github.com/\"]\n\tproxy = http://hub\n",
        )
        .unwrap();
        let env = Env::from([
            ("HOME".into(), t.path().display().to_string()),
            ("PATH".into(), std::env::var("PATH").unwrap()),
            ("https_proxy".into(), "http://env".into()),
        ]);
        let git = |env: &Env, args: &[&str]| {
            let mut c = Command::new("git");
            c.env_clear().envs(env).arg("-C").arg(&at).args(args);
            String::from_utf8(c.output().unwrap().stdout).unwrap()
        };
        git(&env, &["init", "-q"]);
        for (key, value) in [
            ("http.proxy", "http://bad"),
            ("http.sslVerify", "false"),
            ("http.https://github.com.sslVerify", "false"),
            (
                "http.https://x@github.com/acme/shop.git.proxy",
                "http://bad",
            ),
            ("http.https://github.com/acme.sslCAInfo", "/bad"),
            ("http.https://github.com/acme.extraHeader", "X-Bad: 1"),
            ("http.https://github.com/acme.cookieFile", "/bad"),
            ("http.curloptResolve", "github.com:443:10.0.0.1"),
            ("remote.origin.url", "https://github.com/acme/shop.git"),
            ("remote.origin.proxy", "http://bad"),
            ("core.gitProxy", "./bad"),
            ("gc.recentObjectsHook", "./bad"),
            ("gc.auto", "1"),
        ] {
            git(&env, &["config", key, value]);
        }
        let quiet = |env: &Env| {
            let mut env = env.clone();
            let own = quiet_git(&at, &env);
            env.extend(own);
            env
        };
        let now = quiet(&env);
        let of = |env: &Env, key: &str| {
            let to = "https://x@github.com/acme/shop.git";
            git(env, &["config", "--get-urlmatch", key, to])
                .trim()
                .to_owned()
        };
        assert_eq!(of(&env, "http.proxy"), "http://bad");
        assert_eq!(of(&now, "http.proxy"), "http://hub");
        assert_eq!(git(&now, &["config", "http.proxy"]), "http://corp\n");
        assert_eq!(
            git(&now, &["config", "remote.origin.proxy"]),
            "http://hub\n"
        );
        assert_eq!(of(&now, "http.sslVerify"), "true");
        assert_eq!(of(&now, "http.sslCAInfo"), "/corp.pem");
        assert_eq!(of(&now, "http.cookieFile"), "");
        assert_eq!(git(&now, &["config", "gc.auto"]), "0\n");
        assert_eq!(now["GIT_PROXY_COMMAND"], "");
        // An empty one takes back those before it.
        for (key, want) in [
            (
                "http.https://github.com/acme.extraHeader",
                "\nX-Own: 1\nX-Own: 2\n",
            ),
            ("http.curloptResolve", "\n"),
        ] {
            let all = git(&now, &["config", "--get-all", key]);
            assert!(all.ends_with(want), "{key}: {all}");
        }
        // Without settings of their own, people are behind what their environment names.
        fs::remove_file(t.path().join(".gitconfig")).unwrap();
        assert_eq!(of(&quiet(&env), "http.proxy"), "http://env");
    }

    #[test]
    fn a_space_stays_while_somebody_works_there() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path();
        let (a, b) = (make_space(home).unwrap(), make_space(home).unwrap());
        assert_ne!(a, b);
        assert_eq!(space_of(home, &a.join("x/y")), Some(a.clone()));
        assert_eq!(space_of(home, t.path()), None);
        assert_eq!(space_of(home, &spaces(home)), None);
        for around in ["..", "../sessions", "x/../..", "x/.."] {
            assert_eq!(space_of(home, &spaces(home).join(around)), None, "{around}");
        }
        save(home, "1", &a);
        save(home, "2", &a.join("shop"));
        drop_empty_space(home, &a);
        assert!(a.exists());
        drop_empty_space(home, &b);
        assert!(!b.exists());
        let gone = |ids: &[&str], open: &[PathBuf]| {
            let ids: Vec<_> = ids.iter().map(|i| (*i).to_owned()).collect();
            spaces_left(home, &ids, open)
        };
        assert!(gone(&["1"], &[]).is_empty());
        assert_eq!(gone(&["1", "2"], &[]), std::slice::from_ref(&a));
        // One that was only just opened there is in no list yet.
        assert!(gone(&["1", "2"], &[a.join("shop")]).is_empty());
        // A damaged file names no other folder.
        save(home, "3", &spaces(home).join(".."));
        assert!(gone(&["3"], &[]).is_empty());
    }

    #[test]
    fn what_is_nowhere_else_is_named() {
        let t = tempfile::tempdir().unwrap();
        let space = make_space(t.path()).unwrap();
        assert!(losses(&space).is_empty());
        let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
        let run = |at: &Path, args: &[&str]| {
            git(at, &[&who[..], args].concat()).unwrap_or_else(|| panic!("git {args:?}"))
        };
        // One that was cloned and is as it was.
        let far = t.path().join("far");
        fs::create_dir(&far).unwrap();
        run(&far, &["init", "-q", "-b", "main"]);
        fs::write(far.join("a"), "1").unwrap();
        run(&far, &["add", "."]);
        run(&far, &["commit", "-q", "-m", "1"]);
        let shop = space.join("work/shop");
        fs::create_dir(space.join("work")).unwrap();
        run(
            &space,
            &[
                "clone",
                "-q",
                &far.display().to_string(),
                &shop.display().to_string(),
            ],
        );
        assert_eq!(losses(&space), Vec::<String>::new());
        // A worktree of one elsewhere: what is committed there stays.
        let tree = space.join("tree");
        run(
            &far,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "x",
                &tree.display().to_string(),
            ],
        );
        fs::write(tree.join("b"), "2").unwrap();
        run(&tree, &["add", "."]);
        run(&tree, &["commit", "-q", "-m", "2"]);
        assert_eq!(losses(&space), Vec::<String>::new());
        fs::write(tree.join("a"), "3").unwrap();
        fs::write(shop.join("c"), "3").unwrap();
        run(&shop, &["add", "."]);
        run(&shop, &["commit", "-q", "-m", "3"]);
        fs::write(space.join("note"), "x").unwrap();
        let mut l = losses(&space);
        l.sort();
        assert_eq!(
            l,
            [
                "note, which is in no repository",
                "tree: 1 uncommitted file",
                "work/shop: 1 commit that is pushed nowhere",
            ]
        );
        // What Git ignores is nowhere else either, unless it is made again.
        run(&shop, &["push", "-q", "origin", "main:kept"]);
        fs::write(shop.join(".git/info/exclude"), ".env\ntarget\n*.db\n").unwrap();
        fs::write(shop.join(".env"), "KEY=1").unwrap();
        fs::create_dir(shop.join("target")).unwrap();
        fs::write(shop.join("target/x"), "x").unwrap();
        let of = |l: Vec<String>| l.into_iter().find(|l| l.starts_with("work/shop"));
        assert_eq!(
            of(losses(&space)).unwrap(),
            "work/shop: .env, which Git ignores"
        );
        fs::write(shop.join("a.db"), "x").unwrap();
        assert_eq!(
            of(losses(&space)).unwrap(),
            "work/shop: 2 files that Git ignores: .env, a.db"
        );
        remove_space(&space).unwrap();
        assert!(!space.exists());
        assert!(!run(&far, &["worktree", "list"]).contains("tree"));
    }
}
