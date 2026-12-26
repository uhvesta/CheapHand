//! A checkout as it stands: what of it goes to another machine, and making another one the same.
//! Commits, branches and the index go as Git has them; the files themselves are a matter of
//! [`crate::snapshot`].

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use cheaphand_protocol::Known;
use serde::{Deserialize, Serialize};

use crate::snapshot::{PACK, UNPACK, run_with};
use crate::spaces::git_in;

/// Most commits that are told of a repository that is there, and most files in one that is there.
const MOST_TIPS: usize = 4000;
/// What Git keeps of a merge that isn't committed yet, or the like.
const HALFWAY: [&str; 6] = [
    "MERGE_HEAD",
    "MERGE_MSG",
    "MERGE_MODE",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "SQUASH_MSG",
];
/// And of what goes on in steps, which has more to it than can go along.
const STEPS: [(&str, &str); 5] = [
    ("rebase-merge", "rebase"),
    ("rebase-apply", "rebase"),
    ("sequencer", "cherry-pick or revert"),
    ("BISECT_LOG", "bisect"),
    ("index.lock", "command of Git's"),
];
/// Settings of a repository that say whose commits these are.
const WHOSE: [&str; 2] = ["user.name", "user.email"];

/// How a checkout stood, so that another one can be made like it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Stands {
    pub head: String,
    pub branch: String,
    /// Branches, tags and the like that go along, with what each stands for.
    pub refs: BTreeMap<String, String>,
    pub remotes: BTreeMap<String, String>,
    /// The main branch of each remote.
    pub mains: BTreeMap<String, String>,
    /// Which branch of which remote it follows.
    pub follows: Option<(String, String)>,
    pub whose: BTreeMap<String, String>,
    pub halfway: BTreeMap<String, String>,
    pub shallow: String,
    pub format: String,
}

/// Whether a folder is a checkout, and not one that only looks like it.
pub(super) fn is_one(at: &Path) -> bool {
    let own = at.join(".git");
    own.is_file() || own.join("HEAD").exists()
}

/// Runs Git in the repository at `at`, and gives what it wrote.
pub(super) fn git(at: &Path, args: &[&str]) -> Result<String, String> {
    let out = git_in(at).args(args).stderr(Stdio::piped()).output();
    let out = out.map_err(|e| format!("git can't be started: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_owned());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let last = said.lines().rfind(|l| !l.trim().is_empty());
    let args = args.first().copied().unwrap_or_default();
    Err(format!("git {args}: {}", last.unwrap_or("it failed")))
}

/// The same, with something on its input.
fn git_with(at: &Path, args: &[&str], input: &str) -> Result<(), String> {
    let mut c = git_in(at);
    c.args(args).stdin(Stdio::piped());
    c.stdout(Stdio::null()).stderr(Stdio::piped());
    run_with(c, input.as_bytes()).map_err(|e| format!("git {}: {e}", args[0]))
}

fn ask(at: &Path, args: &[&str]) -> String {
    git(at, args).unwrap_or_default()
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter(|l| !l.is_empty())
}

pub(super) fn git_dir(at: &Path) -> PathBuf {
    PathBuf::from(ask(at, &["rev-parse", "--absolute-git-dir"]))
}

/// Where the repository itself is that this is a checkout of.
pub(super) fn common_dir(at: &Path) -> PathBuf {
    let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    PathBuf::from(ask(at, &args))
}

/// What is going on in the checkout that has to be over first, or nothing.
pub(super) fn is_in(at: &Path) -> Option<&'static str> {
    let dir = git_dir(at);
    let on = STEPS.iter().find(|(f, _)| dir.join(f).exists());
    on.map(|(_, what)| *what)
}

/// An address without what one signs in with.
fn bare_url(url: &str) -> String {
    let Some((kind, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    match host.rsplit_once('@') {
        Some((_, host)) if kind.starts_with("http") => format!("{kind}://{host}{path}"),
        // The name of an account is needed to get in, and says nothing.
        Some((user, host)) => {
            let user = user.split(':').next().unwrap_or_default();
            format!("{kind}://{user}@{host}{path}")
        }
        None => url.to_owned(),
    }
}

pub(super) fn remotes(at: &Path) -> BTreeMap<String, String> {
    let args = ["config", "--local", "--get-regexp", r"^remote\..*\.url$"];
    let all = ask(at, &args);
    let one = |l: &str| {
        let (name, url) = l.split_once(' ')?;
        let name = name.strip_prefix("remote.")?.strip_suffix(".url")?;
        Some((name.to_owned(), bare_url(url)))
    };
    let mut out = BTreeMap::new();
    for (name, url) in lines(&all).filter_map(one) {
        out.entry(name).or_insert(url);
    }
    out
}

/// The same for all ways to write the address of one repository.
fn address(url: &str) -> String {
    let url = url.trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    let rest = match url.split_once("://") {
        Some((_, rest)) => rest.to_owned(),
        // me@host:owner/repo
        None => match url.split_once(':') {
            Some((host, path)) if !host.contains('/') => {
                format!("{host}/{}", path.trim_start_matches('/'))
            }
            _ => return url.to_owned(),
        },
    };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = host.rsplit_once('@').map_or(host, |x| x.1);
    let host = host.split(':').next().unwrap_or(host);
    format!("{host}{path}").to_lowercase()
}

/// The first commits of a repository, which tell it from any other.
pub(super) fn first(at: &Path) -> Vec<String> {
    let all = ask(at, &["rev-list", "--max-parents=0", "HEAD"]);
    lines(&all).map(str::to_owned).collect()
}

/// Whether the repository at `at` is the one with these remotes, or else with these first commits.
pub(super) fn is_same(at: &Path, urls: &BTreeMap<String, String>, firsts: &[String]) -> bool {
    let here = remotes(at);
    if !here.is_empty() && !urls.is_empty() {
        let known: Vec<_> = here.values().map(|u| address(u)).collect();
        return urls.values().any(|u| known.contains(&address(u)));
    }
    // One of them has none to go by.
    !firsts.is_empty() && first(at).iter().any(|f| firsts.contains(f))
}

/// What another machine needn't send of the repository at `at`.
pub(super) fn known(at: &Path) -> Known {
    let count = format!("--count={MOST_TIPS}");
    let args = [
        "for-each-ref",
        "--sort=-creatordate",
        "--format=%(objectname)",
        &count,
        "refs/heads",
        "refs/remotes",
    ];
    let mut tips: Vec<String> = lines(&ask(at, &args)).map(str::to_owned).collect();
    let head = ask(at, &["rev-parse", "-q", "--verify", "HEAD^{commit}"]);
    if !head.is_empty() {
        tips.push(head);
    }
    tips.sort();
    tips.dedup();
    Known {
        path: at.display().to_string(),
        tips,
    }
}

pub(super) fn head(at: &Path) -> String {
    ask(at, &["rev-parse", "-q", "--verify", "HEAD^{commit}"])
}

pub(super) fn branch(at: &Path) -> String {
    ask(at, &["symbolic-ref", "-q", "--short", "HEAD"])
}

/// How many commits no remote has.
pub(super) fn ahead(at: &Path) -> usize {
    let n = ask(at, &["rev-list", "--count", "HEAD", "--not", "--remotes"]);
    n.parse().unwrap_or_default()
}

/// The folders of repositories that belong to this one and are checked out in it.
pub(super) fn modules(at: &Path) -> Vec<String> {
    let all = ask(at, &["ls-files", "--stage", "-z"]);
    let all = all
        .split('\0')
        .filter(|l| l.starts_with("160000 "))
        .filter_map(|l| Some(l.split_once('\t')?.1.to_owned()));
    all.collect()
}

/// What Git ignores there, folders as a whole with a slash at their end.
pub(super) fn ignored(at: &Path) -> Vec<String> {
    let args = [
        "ls-files",
        "-z",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
    ];
    let all = ask(at, &args);
    let all = all.split('\0').filter(|p| !p.is_empty());
    all.map(str::to_owned).collect()
}

/// How the checkout at `at` stands. All branches and tags go along where it is `whole`, and else
/// only what the branch in it needs.
pub(super) fn stands(at: &Path, whole: bool) -> Result<Stands, String> {
    if let Some(what) = is_in(at) {
        return Err(format!(
            "A {what} is under way in {}. Finish it or stop it first.",
            at.display()
        ));
    }
    let mut s = Stands {
        head: head(at),
        branch: branch(at),
        remotes: remotes(at),
        format: ask(at, &["rev-parse", "--show-object-format"]),
        ..Stands::default()
    };
    let one = |l: &str| {
        let (id, name) = l.split_once(' ')?;
        Some((name.to_owned(), id.to_owned()))
    };
    let format = "--format=%(objectname) %(refname)";
    if whole {
        let args = [
            "for-each-ref",
            format,
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ];
        s.refs.extend(lines(&git(at, &args)?).filter_map(one));
    } else if !s.head.is_empty() {
        // The main branch as it was is what one compares with.
        let args = [
            "for-each-ref",
            format,
            "--merged",
            "HEAD",
            "refs/tags",
            "refs/heads/main",
            "refs/heads/master",
        ];
        s.refs.extend(lines(&ask(at, &args)).filter_map(one));
    }
    // The branch that this one follows, and the main ones.
    let of = |k: &str| ask(at, &["config", "--local", "--get", k]);
    if !s.branch.is_empty() {
        let (remote, merge) = (
            of(&format!("branch.{}.remote", s.branch)),
            of(&format!("branch.{}.merge", s.branch)),
        );
        if !remote.is_empty() && !merge.is_empty() {
            s.follows = Some((remote, merge));
        }
        if !s.head.is_empty() {
            let name = format!("refs/heads/{}", s.branch);
            s.refs.insert(name, s.head.clone());
        }
    }
    let up = ask(at, &["rev-parse", "-q", "--symbolic-full-name", "@{u}"]);
    let mut names = vec![up];
    for r in s.remotes.keys() {
        let main = ask(
            at,
            &["symbolic-ref", "-q", &format!("refs/remotes/{r}/HEAD")],
        );
        if !main.is_empty() {
            s.mains.insert(r.clone(), main.clone());
        }
        names.push(main);
        names.extend(["main", "master"].map(|b| format!("refs/remotes/{r}/{b}")));
    }
    for name in names.iter().filter(|n| n.starts_with("refs/remotes/")) {
        let id = ask(at, &["rev-parse", "-q", "--verify", name]);
        if !id.is_empty() {
            s.refs.insert(name.clone(), id);
        }
    }
    // It only names another one.
    s.refs.retain(|n, _| !n.ends_with("/HEAD"));
    for k in WHOSE {
        let v = of(k);
        if !v.is_empty() {
            s.whose.insert(k.to_owned(), v);
        }
    }
    let dir = git_dir(at);
    for f in HALFWAY {
        if let Ok(text) = fs::read_to_string(dir.join(f)) {
            s.halfway.insert(f.to_owned(), text);
        }
    }
    s.shallow = fs::read_to_string(common_dir(at).join("shallow")).unwrap_or_default();
    Ok(s)
}

/// Copies the index, whole and without what only holds for this machine.
pub(super) fn copy_index(at: &Path, to: &Path) -> Result<(), String> {
    let from = git_dir(at).join("index");
    match fs::copy(&from, to) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        r => r.map_err(|e| format!("{} can't be copied: {e}", from.display()))?,
    };
    if ask(at, &["rev-parse", "--shared-index-path"]).is_empty() {
        return Ok(());
    }
    // It is in two parts, of which this is one.
    let mut c = git_in(at);
    c.env("GIT_INDEX_FILE", to);
    c.args(["update-index", "--no-split-index", "--force-write-index"]);
    c.stdout(Stdio::null()).stderr(Stdio::piped());
    run_with(c, b"").map_err(|e| format!("git update-index: {e}"))
}

/// Which of these objects the repository has.
fn there(at: &Path, ids: impl Iterator<Item = String>) -> Result<Vec<String>, String> {
    let input: String = ids.map(|i| i + "\n").collect();
    if input.is_empty() {
        return Ok(Vec::new());
    }
    let mut c = git_in(at);
    c.args(["cat-file", "--batch-check=%(objectname) %(objecttype)"]);
    c.stdin(Stdio::piped()).stdout(Stdio::piped());
    c.stderr(Stdio::null());
    let mut child = c
        .spawn()
        .map_err(|e| format!("git can't be started: {e}"))?;
    let mut stdin = child.stdin.take();
    let out = std::thread::scope(|scope| {
        use std::io::Write;
        scope.spawn(move || stdin.as_mut().map(|i| i.write_all(input.as_bytes())));
        child.wait_with_output()
    });
    let out = out.map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    let has = lines(&text).filter(|l| !l.ends_with(" missing"));
    let id = |l: &str| Some(l.split_once(' ')?.0.to_owned());
    Ok(has.filter_map(id).collect())
}

/// Writes what the checkout at `at` is made of into one file, but for what the commits `known` have.
pub(super) fn pack(at: &Path, s: &Stands, known: &[String], to: &Path) -> Result<(), String> {
    let known = there(at, known.iter().cloned())?;
    // What is staged and in no commit.
    let staged = if s.head.is_empty() {
        ask(at, &["ls-files", "--stage"])
    } else {
        ask(
            at,
            &[
                "diff-index",
                "--cached",
                "--raw",
                "--no-renames",
                "--abbrev=64",
                "HEAD",
            ],
        )
    };
    let mut ids: Vec<String> = Vec::new();
    for l in lines(&staged) {
        let mut words = l.split([' ', '\t']);
        // `MODE ID STAGE`, or `:MODE MODE ID ID KIND`.
        let (mode, id) = if l.starts_with(':') {
            (words.nth(1), words.nth(1))
        } else {
            (words.next(), words.next())
        };
        if let Some(id) = id.filter(|_| mode != Some("160000")) {
            ids.push(id.to_owned());
        }
    }
    let unmerged = ask(at, &["ls-files", "--unmerged"]);
    let of = lines(&unmerged).filter_map(|l| l.split(' ').nth(1));
    ids.extend(of.map(str::to_owned));
    ids.extend(
        ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD"]
            .iter()
            .filter_map(|f| s.halfway.get(*f))
            .flat_map(|t| t.split_whitespace())
            .map(str::to_owned),
    );
    let own = there(at, ids.into_iter())?;
    let mut list: Vec<String> = s.refs.values().cloned().collect();
    if !s.head.is_empty() {
        list.push(s.head.clone());
    }
    list.extend(own);
    list.extend(known.into_iter().map(|k| format!("^{k}")));
    let list = list.join("\n") + "\n";
    let mut args = PACK.to_vec();
    if !s.shallow.is_empty() {
        args.push("--shallow");
    }
    args.push("--stdout");
    let out = File::create(to).map_err(|e| format!("{} can't be written: {e}", to.display()))?;
    let mut c = git_in(at);
    c.args(args).stdin(Stdio::piped()).stdout(out);
    c.stderr(Stdio::piped());
    run_with(c, list.as_bytes()).map_err(|e| {
        format!(
            "Git can't give all of {}: {e}. If parts of it were never fetched, fetch them first",
            at.display()
        )
    })
}

/// A name that Git takes for a branch or the like, and nothing else.
fn is_ref(at: &Path, name: &str) -> bool {
    ["refs/heads/", "refs/remotes/", "refs/tags/"]
        .iter()
        .any(|p| name.starts_with(p))
        && git(at, &["check-ref-format", name]).is_ok()
}

fn is_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Whether what came from the other machine names only what it should.
fn check(at: &Path, s: &Stands) -> Result<(), String> {
    let wrong = |what: &str| Err(format!("What came names {what:?}, which can't be"));
    if !s.head.is_empty() && !is_id(&s.head) {
        return wrong(&s.head);
    }
    let of = format!("refs/heads/{}", s.branch);
    let on = (!s.branch.is_empty()).then(|| (of, String::new()));
    for (name, _) in on.iter().map(|(n, i)| (n, i)).chain(&s.refs) {
        if !is_ref(at, name) {
            return wrong(name);
        }
    }
    if let Some(id) = s.refs.values().find(|i| !is_id(i)) {
        return wrong(id);
    }
    let odd = |f: &&String| !HALFWAY.contains(&f.as_str());
    if let Some(f) = s.halfway.keys().find(odd) {
        return wrong(f);
    }
    Ok(())
}

/// Makes a repository at `at`, a folder that is there and empty. What the one at `like` has needn't
/// come from elsewhere.
pub(super) fn make(at: &Path, s: &Stands, like: &str) -> Result<(), String> {
    let format = if s.format == "sha256" {
        "sha256"
    } else {
        "sha1"
    };
    let format = format!("--object-format={format}");
    git(at, &["init", "-q", &format, "--template="])?;
    if !like.is_empty() {
        let (from, to) = (common_dir(Path::new(like)), git_dir(at));
        link(&from.join("objects"), &to.join("objects"))
            .map_err(|e| format!("What {like} has can't be taken along: {e}"))?;
    }
    Ok(())
}

/// Takes in all objects of another repository of this machine, as `git clone` does: a file of them
/// never changes, so both can have the same one.
fn link(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let at = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            link(&e.path(), &at)?;
        } else if !at.exists() && fs::hard_link(e.path(), &at).is_err() {
            fs::copy(e.path(), &at)?;
        }
    }
    Ok(())
}

/// Whether others can take from its objects all that belongs to its commits.
pub(super) fn is_full(at: &Path) -> bool {
    let dir = common_dir(at);
    let partly = ask(
        at,
        &["config", "--local", "--get", "extensions.partialclone"],
    );
    partly.is_empty()
        && !dir.join("objects/info/alternates").exists()
        && !dir.join("shallow").exists()
}

/// Makes a further checkout of the repository at `of`, with no files in it yet.
pub(super) fn make_beside(of: &Path, at: &Path, s: &Stands) -> Result<(), String> {
    let at = at.display().to_string();
    let mut args = vec!["worktree", "add", "-q", "--detach", "--no-checkout", &at];
    if s.head.is_empty() {
        return Err("A checkout without a commit can't be made anew".to_owned());
    }
    args.push(&s.head);
    git(of, &args).map(drop)
}

/// Takes in what [`pack`] wrote elsewhere.
pub(super) fn unpack(at: &Path, from: &Path) -> Result<(), String> {
    let input = File::open(from).map_err(|e| format!("{} can't be read: {e}", from.display()))?;
    let mut c = git_in(at);
    c.args(UNPACK).stdin(input).stdout(Stdio::null());
    c.stderr(Stdio::piped());
    run_with(c, b"").map_err(|e| format!("git index-pack: {e}"))
}

/// What a checkout was before it was made another.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Before {
    head: String,
    branch: String,
    /// What the branch that came was here, or nothing.
    refs: BTreeMap<String, String>,
}

pub(super) fn before(at: &Path, s: &Stands) -> Before {
    let of = |n: &String| ask(at, &["rev-parse", "-q", "--verify", n]);
    Before {
        head: head(at),
        branch: branch(at),
        refs: s.refs.keys().map(|n| (n.clone(), of(n))).collect(),
    }
}

/// Puts what `s` says in place, with the index from the file `index`: the branches and tags, what is
/// checked out, and whom it follows. `new` says that nobody has the repository yet; in one that
/// was there other branches and tags stay as they are.
pub(super) fn become_like(at: &Path, s: &Stands, index: &Path, new: bool) -> Result<(), String> {
    check(at, s)?;
    let own = format!("refs/heads/{}", s.branch);
    if !s.shallow.is_empty() && new {
        let odd = |l: &str| !is_id(l);
        if s.shallow.lines().any(odd) {
            return Err("What came of a shallow repository can't be read".to_owned());
        }
        fs::write(common_dir(at).join("shallow"), &s.shallow).map_err(|e| e.to_string())?;
    }
    let mut list = String::new();
    for (name, id) in &s.refs {
        let had = ask(at, &["rev-parse", "-q", "--verify", name]);
        let older = || git(at, &["merge-base", "--is-ancestor", &had, id]).is_ok();
        let far = name.starts_with("refs/remotes/");
        if new || had.is_empty() || *name == own || (far && older()) {
            list.push_str(&format!("update {name} {id}\n"));
        }
    }
    git_with(at, &["update-ref", "--stdin"], &list)?;
    if s.branch.is_empty() {
        git(at, &["update-ref", "--no-deref", "HEAD", &s.head])?;
    } else {
        git(at, &["symbolic-ref", "HEAD", &own])?;
    }
    let set = |k: &str, v: &str| git(at, &["config", "--local", k, v]).map(drop);
    if new {
        for (name, url) in &s.remotes {
            git(at, &["remote", "add", "--", name, url])?;
        }
        for (name, main) in &s.mains {
            let head = format!("refs/remotes/{name}/HEAD");
            if is_ref(at, &head) && is_ref(at, main) {
                git(at, &["symbolic-ref", &head, main])?;
            }
        }
        for (k, v) in s.whose.iter().filter(|(k, _)| WHOSE.contains(&k.as_str())) {
            set(k, v)?;
        }
    }
    if let Some((remote, merge)) = &s.follows
        && !s.branch.is_empty()
        && remotes(at).contains_key(remote)
    {
        set(&format!("branch.{}.remote", s.branch), remote)?;
        set(&format!("branch.{}.merge", s.branch), merge)?;
    }
    let dir = git_dir(at);
    put_index(at, Some(index).filter(|i| i.exists()))?;
    for (f, text) in &s.halfway {
        fs::write(dir.join(f), text).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn put_index(at: &Path, from: Option<&Path>) -> Result<(), String> {
    let to = git_dir(at).join("index");
    let new = to.with_file_name("index.cheaphand");
    let put = match from {
        Some(f) => fs::copy(f, &new).and_then(|_| fs::rename(&new, &to)),
        None => match fs::remove_file(&to) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    };
    put.map_err(|e| format!("{} can't be written: {e}", to.display()))
}

/// Puts a checkout back to what it was.
pub(super) fn go_back(at: &Path, b: &Before, index: Option<&Path>) -> Result<(), String> {
    let line = |(name, id): (&String, &String)| match id.as_str() {
        "" => format!("delete {name}\n"),
        id => format!("update {name} {id}\n"),
    };
    // One that is checked out can't be taken away.
    if b.branch.is_empty() {
        git(at, &["update-ref", "--no-deref", "HEAD", &b.head])?;
    } else {
        let name = format!("refs/heads/{}", b.branch);
        git(at, &["symbolic-ref", "HEAD", &name])?;
    }
    let list: String = b.refs.iter().map(line).collect();
    git_with(at, &["update-ref", "--stdin"], &list)?;
    let dir = git_dir(at);
    for f in HALFWAY {
        let _ = fs::remove_file(dir.join(f));
    }
    put_index(at, index)
}

/// Whether all is there that the checkout is made of. `known` was there before.
pub(super) fn is_whole(at: &Path, s: &Stands, known: &[String]) -> Result<(), String> {
    if head(at) != s.head || branch(at) != s.branch {
        return Err(format!("{} isn't at the commit that came", at.display()));
    }
    let known = there(at, known.iter().cloned())?;
    let mut args = vec!["rev-list", "--objects", "--quiet"];
    args.extend(s.refs.values().map(String::as_str));
    if !s.head.is_empty() {
        args.push(&s.head);
    }
    if args.len() > 3 {
        args.push("--not");
        args.extend(known.iter().take(200).map(String::as_str));
        git(at, &args)?;
    }
    Ok(())
}

/// Has Git look at the files once, so that it needn't later.
pub(super) fn refresh(at: &Path) {
    let _ = git(at, &["update-index", "-q", "--refresh"]);
}

/// The last commits of the branch that is checked out.
pub(super) fn line(at: &Path) -> Vec<String> {
    let all = ask(at, &["rev-list", "--max-count=2000", "HEAD"]);
    lines(&all).map(str::to_owned).collect()
}

/// Whether the branch `name` may become another commit, `id`, in the repository at `at` and nothing of it
/// is lost: it isn't there, or `id` came after what it is, by its `line` of commits. If not, why.
pub(super) fn may_move(at: &Path, name: &str, line: &[String]) -> Result<(), String> {
    let full = format!("refs/heads/{name}");
    let had = ask(at, &["rev-parse", "-q", "--verify", &full]);
    if had.is_empty() {
        return Ok(());
    }
    let all = ask(at, &["worktree", "list", "--porcelain"]);
    let own = branch(at) == name;
    if !own && lines(&all).any(|l| l == format!("branch {full}")) {
        return Err(format!("{name} is checked out elsewhere there"));
    }
    if line.contains(&had) {
        return Ok(());
    }
    Err(format!("{name} has commits of its own there"))
}

/// The files that Git knows of.
pub(super) fn tracked(at: &Path) -> HashSet<String> {
    let all = ask(at, &["ls-files", "-z"]);
    let all = all.split('\0').filter(|p| !p.is_empty());
    all.map(str::to_owned).collect()
}

pub(super) fn stashes(at: &Path) -> usize {
    lines(&ask(at, &["stash", "list"])).count()
}

/// How many files are changed or new.
pub(super) fn changed(at: &Path) -> usize {
    let args = ["status", "--porcelain", "--untracked-files=all"];
    lines(&ask(at, &args)).count()
}

/// Whether something is changed, staged or new. What can't be known counts as such.
pub(super) fn is_changed(at: &Path) -> bool {
    git(at, &["status", "--porcelain"]).map_or(true, |t| !t.is_empty())
}

/// Whether some branch or tag has the commit that is checked out.
pub(super) fn is_reached(at: &Path) -> bool {
    let args = ["for-each-ref", "--contains", "HEAD", "--count=1"];
    !ask(at, &args).is_empty()
}

/// How many branches but the one that is checked out have commits that no remote has.
pub(super) fn other_branches(at: &Path) -> usize {
    let args = ["for-each-ref", "--format=%(refname:short)", "refs/heads"];
    let all = ask(at, &args);
    let own = branch(at);
    // More of them take too long to go through.
    let of = lines(&all).filter(|b| *b != own).take(100);
    let ahead = |b: &&str| {
        let name = format!("refs/heads/{b}");
        let args = [
            "rev-list",
            "--max-count=1",
            &name,
            "--not",
            "--remotes",
            "HEAD",
        ];
        !ask(at, &args).is_empty()
    };
    of.filter(ahead).count()
}

/// The object that a file is, if it is as the index has it and nothing is done to it on the way.
pub(super) fn same_blob(at: &Path, path: &str) -> Option<String> {
    let entry = git(
        at,
        &["ls-files", "--stage", "--", &format!(":(literal){path}")],
    )
    .ok()?;
    let id = entry.split(' ').nth(1)?.to_owned();
    let own = git(at, &["hash-object", "--no-filters", "--", path]).ok()?;
    (own == id).then_some(id)
}

/// Writes an object of the repository into a file.
pub(super) fn write_blob(at: &Path, id: &str, to: &Path) -> Result<(), String> {
    if !is_id(id) {
        return Err(format!("What came names {id:?}, which can't be"));
    }
    let out = File::create(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut c = git_in(at);
    c.args(["cat-file", "blob", id]).stdout(out);
    c.stderr(Stdio::piped());
    run_with(c, b"").map_err(|e| format!("git cat-file: {e}"))
}

/// Whether a branch here can become `new` without losing a commit, now that all of those are here.
pub(super) fn comes_after(at: &Path, name: &str, new: &str) -> Result<(), String> {
    let full = format!("refs/heads/{name}");
    let had = ask(at, &["rev-parse", "-q", "--verify", &full]);
    if had.is_empty() || git(at, &["merge-base", "--is-ancestor", &had, new]).is_ok() {
        return Ok(());
    }
    Err(format!("{name} has commits of its own in {}", at.display()))
}
