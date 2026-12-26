//! What a session is that is to go elsewhere, and how it would stand here.

use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use cheaphand_protocol::{
    Checkout, Going, GoingFile, GoingRoot, GoingSession, How, Known, Needs, Plot, Room, RoomRoot,
    VERSION,
};
use cheaphand_text::tilde;
use serde_json::Value;

use super::pack::LEFT;
use super::{Left, git, in_root, this};
use crate::config::{Config, Env};
use crate::elsewhere::kept_in;
use crate::json::Json;
use crate::kit::Kit;
use crate::profile::load_sizes;
use crate::runtime::find_runtime;
use crate::skills::SkillFrom;
use crate::snapshot::{Shadow, SnapError};
use crate::spaces::{is_made, space_of, spaces};
use crate::store::{SessionInfo, load_session, session_dir, sessions_beside};
use crate::turns::Turns;

/// How deep repositories in repositories are looked for.
const DEEP: usize = 6;
/// Most files that somebody is asked about.
const MOST_ASKED: usize = 200;
/// Most names of something that is missing in one line.
const FEW: usize = 4;
/// How much of a conversation's end is looked through for the programs that it uses.
const MOST_READ: u64 = 8 << 20;
/// Programs that every machine has, or that are the shell's own.
const COMMON: [&str; 62] = [
    ".", ":", "[", "alias", "awk", "bash", "break", "cat", "cd", "chmod", "command", "continue",
    "cp", "curl", "cut", "date", "diff", "dirname", "basename", "echo", "env", "eval", "exec",
    "exit", "export", "false", "find", "git", "grep", "head", "kill", "ln", "ls", "mkdir", "mv",
    "printf", "ps", "pwd", "read", "rm", "rmdir", "sed", "set", "sh", "sleep", "sort", "source",
    "tail", "tar", "tee", "test", "time", "touch", "tr", "trap", "true", "uniq", "unset", "wait",
    "wc", "which", "xargs",
];

/// The folder whose files go with a session that works in `cwd`.
pub(super) fn root_of(home: &Path, cwd: &Path) -> PathBuf {
    if let Some(s) = space_of(home, cwd) {
        return s;
    }
    let top = cwd.ancestors().find(|d| d.join(".git").exists());
    top.unwrap_or(cwd).to_owned()
}

/// The sessions that a rewind left behind on the way to this one.
fn left_behind(home: &Path, id: &str, out: &mut Vec<String>) {
    let back = Turns::load(home, id).0.back;
    let Some(b) = back.filter(|b| !b.session.is_empty()) else {
        return;
    };
    if !out.contains(&b.session) && load_session(home, &b.session).is_some() {
        out.push(b.session.clone());
        left_behind(home, &b.session, out);
    }
}

/// All that goes with the sessions `ids`: also what rewinds left behind, and the chats beside them.
pub(super) fn all_of(home: &Path, ids: &[String]) -> Vec<(SessionInfo, bool)> {
    let mut all: Vec<String> = Vec::new();
    for id in ids {
        if !all.contains(id) {
            all.push(id.clone());
        }
    }
    let shown = all.len();
    for id in ids {
        left_behind(home, id, &mut all);
    }
    let left = all[shown..].to_vec();
    for b in sessions_beside(home) {
        if all.contains(&b.origin.from) && !all.contains(&b.id) {
            all.push(b.id);
        }
    }
    let known = all.iter().filter_map(|id| load_session(home, id));
    known
        .map(|s| (left.contains(&s.id), s))
        .map(|(l, s)| (s, l))
        .collect()
}

/// Why the files of a folder don't go along, if so.
fn too_much(home: &Path, user_home: &Path, root: &Path) -> Option<String> {
    if user_home.starts_with(root) {
        return Some("It works in your home directory, whose files stay".to_owned());
    }
    if root.starts_with(home) && space_of(home, root).is_none() {
        return Some("It works in cheaphand's own folder, which stays".to_owned());
    }
    (!root.is_dir()).then(|| "Its folder is gone".to_owned())
}

/// The plots in a folder: itself, and the repositories in it.
fn plots(
    home: &Path,
    root: &Path,
    at: &str,
    deep: usize,
    out: &mut Vec<(String, Shadow)>,
) -> Result<(), SnapError> {
    let dir = in_root(root, at);
    let shadow = Shadow::open(home, &dir)?;
    let mut inner = shadow.inner()?;
    if git::is_one(&dir) {
        inner.extend(git::modules(&dir));
    }
    out.push((at.to_owned(), shadow));
    inner.sort();
    inner.dedup();
    for i in inner {
        let below = if at.is_empty() {
            i
        } else {
            format!("{at}/{i}")
        };
        if deep > 0 && git::is_one(&root.join(&below)) {
            plots(home, root, &below, deep - 1, out)?;
        }
    }
    Ok(())
}

pub(super) fn plots_of(home: &Path, root: &Path) -> Result<Vec<(String, Shadow)>, SnapError> {
    let mut out = Vec::new();
    plots(home, root, "", DEEP, &mut out)?;
    Ok(out)
}

/// The files of a tree that keys are kept in and that no commit has.
pub(super) fn secrets(dir: &Path, shadow: &Shadow, tree: &str) -> Result<Vec<String>, SnapError> {
    let all = shadow.files(tree)?;
    let mut kept: Vec<String> = { all.into_iter() }
        .filter(|f| crate::shell::is_kept(f, &dir.join(f)))
        .collect();
    if !kept.is_empty() && git::is_one(dir) {
        let known = git::tracked(dir);
        kept.retain(|f| !known.contains(f));
    }
    Ok(kept)
}

fn size_of(at: &Path, left: &mut usize) -> u64 {
    let Ok(m) = fs::symlink_metadata(at) else {
        return 0;
    };
    if !m.is_dir() {
        return m.len();
    }
    let mut sum = 0;
    for e in fs::read_dir(at).into_iter().flatten().flatten() {
        if *left == 0 {
            break;
        }
        *left -= 1;
        sum += size_of(&e.path(), left);
    }
    sum
}

/// Which files somebody has to decide about.
fn asked(dir: &Path, secret: &[String]) -> Vec<GoingFile> {
    let mut left = 50_000;
    let mut one = |p: &str, secret: bool| GoingFile {
        path: dir.join(p).display().to_string(),
        bytes: size_of(&dir.join(p), &mut left),
        secret,
    };
    let mut out: Vec<_> = secret.iter().map(|s| one(s, true)).collect();
    if git::is_one(dir) {
        for p in git::ignored(dir).iter().filter(|p| !is_made(p)) {
            let plain = p.trim_end_matches('/');
            out.push(one(p, crate::shell::is_kept(plain, &dir.join(plain))));
        }
    }
    // The ones that matter most come first.
    out.sort_by(|a, b| b.secret.cmp(&a.secret).then_with(|| a.path.cmp(&b.path)));
    out
}

/// The names of what the model ran last.
fn programs_of(env: &Env, id: &str, out: &mut BTreeSet<String>) {
    use std::io::{Seek, SeekFrom};
    let at = kept_in(env).join(id).join("events.jsonl");
    let Ok(mut f) = fs::File::open(at) else {
        return;
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(MOST_READ)));
    for l in BufReader::new(f).split(b'\n').map_while(Result::ok) {
        if !l.starts_with(b"{\"type\":\"tool.execution_start\"") {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&l) else {
            continue;
        };
        let command = v.at("data").at("arguments").text("command");
        for c in &crate::shell::parse(command).commands {
            let first = crate::shell::unwrapped(&c.words).first();
            let name = first.filter(|w| w.plain()).map(|w| w.text.as_str());
            if let Some(n) = name.filter(|n| !n.contains('/') && !COMMON.contains(n)) {
                out.insert(n.to_owned());
            }
        }
    }
}

fn is_on_path(env: &Env, name: &str) -> bool {
    let path = env.get("PATH").map(String::as_str).unwrap_or_default();
    std::env::split_paths(path).any(|d| d.join(name).is_file())
}

/// The version of the runtime that is installed, as its package says.
fn runtime_of(c: &Config, env: &Env) -> String {
    let Some(at) = find_runtime(c, env) else {
        return String::new();
    };
    let at = fs::canonicalize(&at).unwrap_or(at);
    let read = |d: &Path| -> Option<String> {
        let v: Value = serde_json::from_slice(&fs::read(d.join("package.json")).ok()?).ok()?;
        Some(v.text("version").to_owned())
    };
    at.ancestors()
        .skip(1)
        .take(4)
        .find_map(read)
        .unwrap_or_default()
}

/// What is told of the sessions `ids`, the first of which was asked for. With `bare` their files stay.
///
/// # Errors
/// Says why they can't go, to the user.
pub fn look(home: &Path, env: &Env, ids: &[String], bare: bool) -> Result<Going, String> {
    let c = Config::load(env).map_err(|e| format!("{e}."))?;
    let all = all_of(home, ids);
    let Some((main, _)) = all.first().filter(|s| ids.first() == Some(&s.0.id)) else {
        return Err("There is no such session, or nothing was said in it yet.".to_owned());
    };
    if let Some((s, _)) = all.iter().find(|s| s.0.damaged.is_some()) {
        return Err(s.damage().unwrap_or_default());
    }
    let (host, system) = this();
    let mut g = Going {
        session: main.id.clone(),
        title: main.title.clone(),
        host,
        system,
        home: c.user_home.display().to_string(),
        folder: real_home(home).display().to_string(),
        version: VERSION.to_owned(),
        runtime: runtime_of(&c, env),
        ..Going::default()
    };
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut programs = BTreeSet::new();
    let mut needs = Needs {
        own_provider: !c.provider.is_null(),
        ..Needs::default()
    };
    for (s, left) in &all {
        let root = root_of(home, &s.cwd);
        if !roots.contains(&root) {
            roots.push(root);
        }
        for (name, list) in [
            (&s.model, &mut needs.models),
            (&s.profile, &mut needs.profiles),
            (&s.agent, &mut needs.agents),
        ] {
            if !name.is_empty() && !list.contains(name) {
                list.push(name.clone());
            }
        }
        if !left {
            programs_of(env, &s.id, &mut programs);
        }
        g.sessions.push(GoingSession {
            id: s.id.clone(),
            title: s.title.clone(),
            cwd: s.cwd.display().to_string(),
            model: s.model.clone(),
            profile: s.profile.clone(),
            beside: s.origin.is_beside(),
            left: *left,
        });
    }
    programs.retain(|p| is_on_path(env, p));
    needs.programs = programs.into_iter().collect();
    let kit = Kit::gather(&c, env, &c.user_home);
    let own = kit.skills.iter().filter(|s| s.from != SkillFrom::Own);
    needs.skills = own.map(|s| s.name.clone()).collect();
    needs.plugins = kit.plugins.iter().map(|p| p.name.clone()).collect();
    needs.mcp_servers = kit.mcp.keys().cloned().collect();
    g.needs = needs;
    for root in roots {
        let r = look_at(home, &c, &root, bare, &mut g)?;
        g.roots.push(r);
    }
    g.asks.truncate(MOST_ASKED);
    Ok(g)
}

/// cheaphand's folder as sessions write it down.
pub(super) fn real_home(home: &Path) -> PathBuf {
    fs::canonicalize(home).unwrap_or_else(|_| home.to_owned())
}

fn look_at(
    home: &Path,
    c: &Config,
    root: &Path,
    bare: bool,
    g: &mut Going,
) -> Result<GoingRoot, String> {
    let short = |p: &Path| tilde(&p.display().to_string(), &c.user_home.display().to_string());
    let mut r = GoingRoot {
        path: root.display().to_string(),
        space: space_of(home, root).is_some(),
        ..GoingRoot::default()
    };
    if bare {
        "You want it so".clone_into(&mut r.bare);
        return Ok(r);
    }
    if let Some(why) = too_much(home, &c.user_home, root) {
        r.bare = why;
        return Ok(r);
    }
    let all = match plots_of(home, root) {
        Ok(p) => p,
        Err(why) => {
            r.bare = format!("The files of {} can't go along: {why}", short(root));
            return Ok(r);
        }
    };
    for (at, shadow) in &all {
        let dir = in_root(root, at);
        let snap = match shadow.take() {
            Ok(s) => s,
            Err(why) => {
                r.bare = format!("The files of {} can't go along: {why}", short(&dir));
                r.plots.clear();
                return Ok(r);
            }
        };
        let hidden = secrets(&dir, shadow, &snap.tree).map_err(|e| format!("{e}."))?;
        g.asks.extend(asked(&dir, &hidden));
        let is_git = git::is_one(&dir);
        let files = if is_git {
            0
        } else {
            shadow.files(&snap.tree).map_or(0, |f| f.len()) - hidden.len() + snap.skipped.len()
        };
        if !is_git {
            r.plots.push(Plot {
                at: at.clone(),
                git: None,
                files,
            });
            continue;
        }
        if let Some(what) = git::is_in(&dir) {
            return Err(format!(
                "A {what} is under way in {}. Finish it or stop it first.",
                short(&dir)
            ));
        }
        let remotes = git::remotes(&dir);
        let stashes = git::stashes(&dir);
        if stashes > 0 {
            let many = if stashes == 1 {
                "1 stash".to_owned()
            } else {
                format!("{stashes} stashes")
            };
            g.stays.push(format!("{many} of {}", short(&dir)));
        }
        let whole = r.space && dir.join(".git").is_dir();
        let others = if whole { 0 } else { git::other_branches(&dir) };
        if others > 0 {
            let many = if others == 1 {
                "1 other branch".to_owned()
            } else {
                format!("{others} other branches")
            };
            g.stays.push(format!(
                "{many} of {} with commits that are pushed nowhere",
                short(&dir)
            ));
        }
        r.plots.push(Plot {
            at: at.clone(),
            files,
            git: Some(Checkout {
                first: if remotes.is_empty() {
                    git::first(&dir)
                } else {
                    Vec::new()
                },
                remotes,
                branch: git::branch(&dir),
                head: git::head(&dir),
                ahead: git::ahead(&dir),
                changed: git::changed(&dir),
                line: git::line(&dir),
            }),
        });
    }
    Ok(r)
}

/// Where a folder of another machine belongs here: at the same place in the user's home directory.
fn wanted(home: &Path, user_home: &Path, g: &Going, r: &GoingRoot) -> PathBuf {
    let path = Path::new(&r.path);
    if r.space {
        return spaces(home).join(path.file_name().unwrap_or_default());
    }
    if let Ok(rest) = path.strip_prefix(&g.home)
        && !g.home.is_empty()
    {
        return user_home.join(rest);
    }
    // Such as /srv/shop, if there is something like it here.
    let same = path
        .parent()
        .is_some_and(|p| p != Path::new("/") && is_ours(p));
    if same {
        return path.to_owned();
    }
    user_home.join(path.file_name().unwrap_or_default())
}

/// Whether new folders can be made in this one.
fn is_ours(dir: &Path) -> bool {
    use rustix::fs::{Access, access};
    dir.is_dir() && access(dir, Access::WRITE_OK | Access::EXEC_OK).is_ok()
}

/// Where these sessions worked when they were here before.
fn before(home: &Path, g: &Going, r: &GoingRoot) -> Option<PathBuf> {
    let root = Path::new(&r.path);
    g.sessions.iter().find_map(|s| {
        let within = Path::new(&s.cwd).strip_prefix(root).ok()?;
        let own = load_session(home, &s.id)?.cwd;
        let at = if within.as_os_str().is_empty() {
            own
        } else {
            let skip = within.components().count();
            own.ends_with(within)
                .then(|| own.ancestors().nth(skip).map(Path::to_owned))??
        };
        // A folder that was made for it is made again if it is gone.
        Some(at)
    })
}

/// Whether a folder is as the sessions left it when they went from here.
pub(super) fn is_as_left(home: &Path, ids: &[String], dir: &Path) -> bool {
    let left = ids.iter().filter_map(|id| {
        let at = session_dir(home, id).join(LEFT);
        serde_json::from_slice::<Left>(&fs::read(at).ok()?).ok()
    });
    let path = dir.display().to_string();
    let Some(was) = { left }.find_map(|l| l.plots.into_iter().find(|p| p.path == path)) else {
        return false;
    };
    let now = Shadow::open(home, dir).and_then(|s| s.take());
    now.is_ok_and(|n| n.tree == was.tree)
        && git::head(dir) == was.head
        && git::branch(dir) == was.branch
}

/// Why what is in a folder that is here can't become what comes, if so.
fn in_the_way(home: &Path, ids: &[String], p: &Plot, dir: &Path) -> Option<String> {
    if !dir.exists() || is_as_left(home, ids, dir) {
        return None;
    }
    let empty = fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none());
    if empty {
        return None;
    }
    let Some(git) = &p.git else {
        return Some("has files of its own".to_owned());
    };
    if !git::is_one(dir) {
        return Some("is another folder".to_owned());
    }
    if !git::is_same(dir, &git.remotes, &git.first) {
        return Some("is another repository".to_owned());
    }
    if git::is_in(dir).is_some() || git::is_changed(dir) {
        return Some("has changes of its own".to_owned());
    }
    if git::branch(dir).is_empty() && !git::is_reached(dir) {
        return Some("has commits that no branch has".to_owned());
    }
    if git.branch.is_empty() {
        return None;
    }
    git::may_move(dir, &git.branch, &git.line).err()
}

/// A folder beside `at` that isn't there yet.
fn beside(at: &Path, branch: &str) -> PathBuf {
    let name = at.file_name().unwrap_or_default().to_string_lossy();
    let word: String = branch
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .take(40)
        .collect();
    let first = (!word.is_empty()).then(|| format!("{name}-{word}"));
    let more = (2..).map(|n| format!("{name}-{n}"));
    let mut all = first.into_iter().chain(more).map(|n| at.with_file_name(n));
    all.find(|p| fs::symlink_metadata(p).is_err())
        .unwrap_or_default()
}

/// The folders of repositories that are known here, to look for one in.
fn repositories(home: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for s in crate::store::list_sessions(home) {
        let top = s.cwd.ancestors().find(|d| d.join(".git").exists());
        if let Some(t) = top.filter(|t| !out.iter().any(|o| o == t)) {
            out.push(t.to_owned());
        }
        if out.len() >= 200 {
            break;
        }
    }
    out
}

/// How what is told of in `g` would stand here. `live` are the folders of open sessions.
#[must_use]
pub fn room(home: &Path, env: &Env, g: &Going, live: &[PathBuf]) -> Room {
    let (host, _) = this();
    let mut out = Room {
        host,
        ..Room::default()
    };
    let c = match Config::load(env) {
        Ok(c) => c,
        Err(e) => {
            out.no = format!("{e}.");
            return out;
        }
    };
    out.home = c.user_home.display().to_string();
    let here = |s: &GoingSession| {
        load_session(home, &s.id).is_some() && crate::load_about(home, &s.id).went.is_none()
    };
    if g.sessions.iter().any(here) {
        out.no = format!(
            "{} has this session already. It is the same machine, or somebody copied it there.",
            out.host
        );
        return out;
    }
    let runtime = runtime_of(&c, env);
    if is_older(&runtime, &g.runtime) || is_older(VERSION, &g.version) {
        out.no = format!(
            "cheaphand on {} is older than the one that the session comes from, and may not be able to read it. Bring that one up to date first.",
            out.host
        );
        return out;
    }
    // What was laid out here earlier waits for nothing: the session is still there.
    super::drop_waiting(home, &g.session);
    let known = repositories(home);
    for r in &g.roots {
        out.roots.push(room_for(home, &c, g, r, live, &known));
    }
    out.misses = misses(&c, env, g);
    out
}

/// By the numbers in them; what can't be read is no reason.
fn is_older(a: &str, b: &str) -> bool {
    let read = |t: &str| {
        let all: Option<Vec<u64>> = t.split('.').map(|n| n.parse().ok()).collect();
        all
    };
    matches!((read(a), read(b)), (Some(a), Some(b)) if a < b)
}

fn room_for(
    home: &Path,
    c: &Config,
    g: &Going,
    r: &GoingRoot,
    live: &[PathBuf],
    known: &[PathBuf],
) -> RoomRoot {
    let user_home = &c.user_home;
    let was = before(home, g, r);
    let want = was.unwrap_or_else(|| wanted(home, user_home, g, r));
    let want = fs::canonicalize(&want).unwrap_or(want);
    if !r.bare.is_empty() {
        // Whatever is there is where it goes on.
        let there = want.is_dir();
        return RoomRoot {
            path: if there {
                want.display().to_string()
            } else {
                String::new()
            },
            how: How::Bare,
            ..RoomRoot::default()
        };
    }
    let short = tilde(
        &want.display().to_string(),
        &user_home.display().to_string(),
    );
    let ids: Vec<String> = g.sessions.iter().map(|s| s.id.clone()).collect();
    let mut why = String::new();
    if want.exists() && live.iter().any(|l| l.starts_with(&want)) {
        why = format!("Another session works in {short} there");
    }
    for p in &r.plots {
        if why.is_empty()
            && let Some(w) = in_the_way(home, &ids, p, &in_root(&want, &p.at))
        {
            let at = if p.at.is_empty() {
                short.clone()
            } else {
                format!("{short}/{}", p.at)
            };
            why = format!("{at} there {w}");
        }
    }
    // A repository in a folder that is there otherwise would have to be put into it.
    let (path, how) = match (why.is_empty(), want.exists()) {
        (true, false) => (want.clone(), How::New),
        (true, true) => (want.clone(), How::There),
        _ => {
            let branch = r.plots.first().and_then(|p| p.git.as_ref());
            let branch = branch.map_or("", |g| g.branch.as_str());
            (beside(&want, branch), How::Beside)
        }
    };
    let has = |p: &Plot| {
        let Some(g) = &p.git else {
            return Known::default();
        };
        let own = in_root(&want, &p.at);
        let mut all = std::iter::once(&own).chain(known);
        let fits = |d: &&PathBuf| {
            git::is_one(d) && git::is_same(d, &g.remotes, &g.first) && git::is_full(d)
        };
        // One that stays as it is has to be known by itself.
        let one = if how == How::There && git::is_one(&own) {
            Some(&own)
        } else {
            all.find(fits)
        };
        one.map(|d| git::known(d)).unwrap_or_default()
    };
    RoomRoot {
        path: path.display().to_string(),
        how,
        why,
        plots: r.plots.iter().map(has).collect(),
    }
}

/// A few names, and how many more there are.
fn some(names: &[&String]) -> String {
    let few: Vec<&str> = names.iter().take(FEW).map(|n| n.as_str()).collect();
    match names.len().saturating_sub(FEW) {
        0 => few.join(", "),
        n => format!("{} and {n} more", few.join(", ")),
    }
}

/// What the sessions have where they are and wouldn't have here.
fn misses(c: &Config, env: &Env, g: &Going) -> Vec<String> {
    let kit = Kit::gather(c, env, &c.user_home);
    let n = &g.needs;
    let mut out = Vec::new();
    if find_runtime(c, env).is_none() {
        out.push("The Copilot runtime".to_owned());
    }
    out.extend(
        models_gone(c, n)
            .into_iter()
            .map(|m| match c.model.as_str() {
                "" => format!("The model {m}: it goes on with the account's own there"),
                own => format!("The model {m}: it goes on with {own}"),
            }),
    );
    let mut line = |all: &[String], has: &dyn Fn(&str) -> bool, one: &str, many: &str| {
        let gone: Vec<&String> = all.iter().filter(|x| !has(x)).collect();
        match gone.len() {
            0 => {}
            1 => out.push(format!("{one} {}", gone[0])),
            _ => out.push(format!("{many} {}", some(&gone))),
        }
    };
    line(
        &n.programs,
        &|p| is_on_path(env, p),
        "The program",
        "The programs",
    );
    line(
        &n.profiles,
        &|p| kit.profiles.get(p).is_ok(),
        "The profile",
        "The profiles",
    );
    let has = |a: &str| kit.agents.iter().any(|k| k.name == a);
    line(&n.agents, &has, "The agent", "The agents");
    let has = |s: &str| kit.skills.iter().any(|k| k.name == s);
    line(&n.skills, &has, "The skill", "The skills");
    let has = |p: &str| kit.plugins.iter().any(|k| k.name == p);
    line(&n.plugins, &has, "The plugin", "The plugins");
    let has = |m: &str| kit.mcp.contains_key(m);
    line(&n.mcp_servers, &has, "The MCP server", "The MCP servers");
    out
}

/// The models that can't be had here, as far as that is known.
pub(super) fn models_gone(c: &Config, n: &Needs) -> Vec<String> {
    let sizes = load_sizes(&c.home);
    let plain = |m: &str| m.trim_end_matches(cheaphand_protocol::LONG).to_owned();
    let has = |m: &&String| {
        if n.own_provider || !c.provider.is_null() {
            // Whose names mean the same only where the same provider is meant.
            return n.own_provider && !c.provider.is_null();
        }
        sizes.is_empty() || sizes.keys().any(|k| plain(k) == plain(m))
    };
    n.models.iter().filter(|m| !has(m)).cloned().collect()
}
