//! What the server tells of folders, settings and saved sessions. All of it reads files, so it is
//! done away from the sessions at work.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use cheaphand_core::{
    Config, Env, Kit, SessionInfo, add_kind, checkouts, describe_kinds, describe_settings,
    find_said, left_for, list_foreign, list_sessions, load_about, markdown_of, now_ms, on_github,
    open_worktree, project_files, remove_kind, repository_of, review, sessions_beside, set_kind,
    set_setting,
};
use cheaphand_protocol::{
    About, AboutChange, FolderFiles, FolderInfo, Happened, Intents, Kept, RpcError, SaidIn,
    SessionEntry, SessionList, Waiting,
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::intents::whole;
use crate::names::Names;
use crate::{files, plugins, pulls, reviews, tree};

/// The folder in cheaphand's own for files that clients send.
pub(crate) const RECEIVED: &str = "received";

/// Work that reads files, with what it needs of the open sessions.
pub(crate) enum KindChange {
    None,
    Set {
        name: String,
        key: String,
        value: Option<String>,
    },
    Add {
        name: String,
        of: String,
        models: String,
    },
    Remove {
        name: String,
    },
}

/// Most sessions that a search in what was said gives.
const FOUND: usize = 50;

pub(crate) enum Task {
    /// Fetches the Copilot runtime, where there is none.
    Runtime,
    /// The kinds of chats, after a change to one.
    Kinds {
        cwd: String,
        change: KindChange,
    },
    /// The saved sessions, with those that are open here and whether each is at work.
    List {
        cwd: String,
        /// Those that other programs keep too.
        elsewhere: bool,
        /// The folder that somebody asks from, or empty.
        near: String,
        open: Vec<Here>,
    },
    /// Where a folder is on GitHub.
    GitHub {
        cwd: String,
    },
    /// The sessions in which something was said.
    Find {
        text: String,
    },
    /// The intents, and what waits in open sessions.
    Intents {
        all: Intents,
        inbox: Vec<Waiting>,
    },
    /// The chats beside a session.
    Beside {
        main: String,
        open: Vec<Here>,
    },
    About {
        session: String,
        live: bool,
        change: AboutChange,
    },
    Archive {
        session: String,
        on: bool,
        force: bool,
        busy: Vec<String>,
    },
    Losses {
        sessions: Vec<String>,
        /// The folders of the other open ones.
        open: Vec<PathBuf>,
    },
    Pull {
        url: String,
        again: bool,
    },
    Pulls,
    /// The checkouts at a folder, and what changed in one.
    Checkouts {
        cwd: String,
    },
    Checkout {
        root: String,
    },
    /// Where names in the code of a checkout are defined and used.
    Names {
        ask: Value,
        names: Arc<Names>,
    },
    /// What is in a review that a session's agent sent.
    Review {
        session: String,
        id: u64,
    },
    Settings,
    Set {
        key: String,
        value: String,
    },
    Files {
        cwd: String,
    },
    Folder {
        cwd: String,
        trust: bool,
    },
    Worktree {
        cwd: String,
        name: String,
    },
    Read {
        cwd: String,
        path: String,
    },
    Write {
        cwd: String,
        path: String,
        text: String,
        stamp: String,
    },
    Plugins {
        cwd: String,
    },
    Skills {
        cwd: String,
    },
    Add {
        cwd: String,
        source: String,
    },
    /// One plugin, or with an empty name all.
    Update {
        name: String,
    },
    Remove {
        name: String,
    },
    /// The programs whose setup can be used here.
    Uses,
    Use {
        name: String,
        on: bool,
        /// What the user was shown.
        seen: Option<String>,
    },
    Switch {
        skill: bool,
        name: String,
        on: bool,
    },
    Export {
        cwd: String,
        path: String,
        title: String,
        log: Vec<Happened>,
        /// Give the text, and write no file.
        inline: bool,
    },
}

fn json_of(v: impl Serialize) -> String {
    serde_json::to_string(&v).unwrap_or_else(|_| "null".to_owned())
}

fn load(env: &Env) -> Result<Config, RpcError> {
    Config::load(env).map_err(|e| RpcError::failed(format!("{e}.")))
}

/// The folder that a client names, by its full path.
pub(crate) fn folder_of(cwd: &str) -> Result<PathBuf, RpcError> {
    if !cwd.starts_with('/') {
        return Err(RpcError::bad(
            "\"cwd\" has to be the full path of a folder.",
        ));
    }
    let real = fs::canonicalize(cwd).ok().filter(|p| p.is_dir());
    real.ok_or_else(|| RpcError::bad(format!("There is no folder {cwd}.")))
}

/// Does it, and gives the answer as JSON. Some are megabytes, so none is a `Value` first.
pub(crate) fn work(home: &Path, env: &Env, t: Task) -> Result<String, RpcError> {
    Ok(match t {
        Task::List {
            cwd,
            elsewhere,
            near,
            open,
        } => json_of(sessions(home, env, (&cwd, &near), elsewhere, &open)),
        Task::GitHub { cwd } => {
            let (repo, branch) = on_github(Path::new(&cwd));
            json_of(json!({"repo": repo, "branch": branch}))
        }
        Task::Find { text } => {
            let found = find_said(env, home, &text, FOUND).into_iter();
            let found: Vec<_> = found.map(|(id, text)| SaidIn { id, text }).collect();
            json_of(json!({"sessions": found}))
        }
        Task::Intents { all, inbox } => json_of(whole(home, all, inbox)),
        Task::Beside { main, open } => {
            let fits = |s: &SessionInfo| s.origin.from == main;
            json_of(list(home, sessions_beside(home), fits, &open))
        }
        Task::About {
            session,
            live,
            change,
        } => json_of(tree::change(home, &session, live, change)?),
        Task::Archive {
            session,
            on,
            force,
            busy,
        } => json_of(tree::archive(home, &session, on, force, &busy)?),
        Task::Losses { sessions, open } => json_of(tree::lost_with(home, &sessions, &open)),
        Task::Pull { url, again } => json_of(pulls::read(home, env, &url, again)?),
        Task::Pulls => json_of(pulls::list(env)?),
        Task::Settings => json_of(describe_settings(&load(env)?)),
        Task::Set { key, value } => {
            // What it is about may be out of view, and the change looks as if it was made.
            let c = Config::load(env).map_err(|e| {
                RpcError::failed(format!(
                    "Nothing was changed, as the settings have to be put right first. {e}."
                ))
            })?;
            set_setting(&c, &key, &value).map_err(|e| RpcError::bad(format!("{e}.")))?;
            json_of(describe_settings(&load(env)?))
        }
        Task::Kinds { cwd, change } => {
            let (c, cwd) = (load(env)?, folder_of(&cwd)?);
            let done = match change {
                KindChange::None => Ok(()),
                KindChange::Set { name, key, value } => {
                    set_kind(&c, env, &cwd, &name, &key, value.as_deref())
                }
                KindChange::Add { name, of, models } => {
                    add_kind(&c, env, &cwd, &name, &of, &models)
                }
                KindChange::Remove { name } => remove_kind(&c, env, &cwd, &name),
            };
            done.map_err(RpcError::bad)?;
            let c = load(env)?;
            json_of(describe_kinds(&c, &Kit::gather(&c, env, &cwd)))
        }
        Task::Files { cwd } => json_of(FolderFiles {
            files: project_files(&folder_of(&cwd)?),
        }),
        Task::Folder { cwd, trust } => json_of(folder(env, &folder_of(&cwd)?, trust)?),
        Task::Worktree { cwd, name } => {
            let w = open_worktree(&folder_of(&cwd)?, &name)
                .map_err(|e| RpcError::failed(format!("{e}.")))?;
            json_of(json!({"cwd": w.at.display().to_string(), "known": w.known}))
        }
        Task::Read { cwd, path } => json_of(files::read(&cwd, &path)?),
        Task::Write {
            cwd,
            path,
            text,
            stamp,
        } => json_of(files::write(&cwd, &path, &text, &stamp)?),
        Task::Checkouts { cwd } => json_of(json!({"checkouts": checkouts(&folder_of(&cwd)?)})),
        Task::Checkout { root } => {
            json_of(review(&folder_of(&root)?, "", "").map_err(RpcError::failed)?)
        }
        Task::Names { mut ask, names } => {
            let root = ask["root"].as_str().unwrap_or_default();
            ask["root"] = json!(folder_of(root)?);
            json_of(names.ask(env, &ask)?)
        }
        Task::Review { session, id } => json_of(reviews::read(home, &session, id)?),
        Task::Plugins { cwd } => {
            let k = Kit::gather(&load(env)?, env, &folder_of(&cwd)?);
            json_of(plugins::plugins(home, &k))
        }
        Task::Skills { cwd } => {
            let k = Kit::gather(&load(env)?, env, &folder_of(&cwd)?);
            json_of(plugins::skills(&k))
        }
        Task::Add { cwd, source } => {
            let user = env.get("HOME").map(String::as_str).unwrap_or_default();
            json_of(plugins::add(home, &plugins::placed(&source, user, &cwd))?)
        }
        Task::Runtime => {
            // This is on a thread for work that takes long.
            let done = tokio::runtime::Handle::current()
                .block_on(cheaphand_core::install_runtime(&load(env)?, env));
            let why = |e| RpcError::failed(format!("The Copilot runtime isn't here yet: {e}."));
            done.map_err(why)?;
            json_of(json!({}))
        }
        Task::Update { name } => json_of(plugins::update(home, &name)?),
        Task::Remove { name } => {
            plugins::remove(&load(env)?, &name)?;
            json_of(json!({}))
        }
        Task::Switch { skill, name, on } => {
            plugins::switch(&load(env)?, skill, &name, on)?;
            json_of(json!({}))
        }
        Task::Uses => json_of(plugins::uses(&load(env)?)),
        Task::Use { name, on, seen } => {
            plugins::switch_use(&load(env)?, &name, on, seen.as_deref())?;
            json_of(plugins::uses(&load(env)?))
        }
        Task::Export {
            cwd,
            path,
            title,
            log,
            inline,
        } => {
            if inline {
                let name = name_for(&title);
                return Ok(json_of(
                    json!({"name": name, "text": markdown_of(&title, &log)}),
                ));
            }
            json_of(json!({"path": export(Path::new(&cwd), &path, &title, &log)?}))
        }
    })
}

/// An open session, for the list.
pub(crate) struct Here {
    pub id: String,
    pub working: bool,
    pub asks: bool,
    pub failed: bool,
}

/// The saved sessions of a folder or of all, with those of Copilot CLI if they are asked for, and
/// how near each is to the folder `near`.
fn sessions(
    home: &Path,
    env: &Env,
    (cwd, near): (&str, &str),
    elsewhere: bool,
    open: &[Here],
) -> SessionList {
    let within = |at: &Path| cwd.is_empty() || at == Path::new(cwd);
    let fits = |s: &SessionInfo| within(&s.cwd) || s.damaged.is_some();
    let known = list_sessions(home);
    let others = if elsewhere {
        list_foreign(env, home, &known)
    } else {
        Vec::new()
    };
    let mut l = list(home, known, fits, open);
    let now = now_ms();
    let others = others.into_iter().filter(|f| within(&f.cwd));
    // What a record says of a folder that may be gone by now.
    let mut repos = HashMap::new();
    l.sessions.extend(others.map(|f| {
        let cwd = f.cwd.display().to_string();
        if !f.repo.is_empty() {
            repos.insert(cwd.clone(), f.repo.to_lowercase());
        }
        SessionEntry {
            id: f.id,
            cwd,
            title: f.title,
            used: f.used,
            ago: now.saturating_sub(f.used),
            created: f.created,
            kept_by: f.by,
            cant: f.cant,
            ..SessionEntry::default()
        }
    }));
    l.sessions.sort_by_key(|s| std::cmp::Reverse(s.used));
    if !near.is_empty() {
        nearness(&mut l.sessions, near, repos);
    }
    l
}

/// Says of each session how near its folder is to `near`. `repos` has what is known of some folders,
/// as `OWNER/REPO`.
fn nearness(all: &mut [SessionEntry], near: &str, repos: HashMap<String, String>) {
    let own = repository_of(Path::new(near));
    let mut same: HashMap<String, bool> = HashMap::new();
    let on_github = own.strip_prefix("github.com/");
    for s in all.iter_mut().filter(|s| !s.cwd.is_empty()) {
        s.near = if s.cwd == near {
            2
        } else if own.is_empty() {
            0
        } else {
            let known = || {
                let told = repos.get(&s.cwd).map(String::as_str);
                (told.is_some() && told == on_github) || repository_of(Path::new(&s.cwd)) == own
            };
            u8::from(*same.entry(s.cwd.clone()).or_insert_with(known))
        };
    }
}

/// Those of these sessions that fit.
fn list(
    home: &Path,
    all: Vec<SessionInfo>,
    fits: impl Fn(&SessionInfo) -> bool,
    open: &[Here],
) -> SessionList {
    let now = now_ms();
    let next = left_for(&all);
    let left: HashSet<String> = next.keys().map(|id| (*id).to_owned()).collect();
    let under = |s: &SessionInfo| {
        let mut about = load_about(home, &s.id);
        if let Some(now) = tree::moved(&next, s, &about) {
            now.clone_into(&mut about.parent);
        }
        about
    };
    let abouts: Vec<_> = all.iter().filter(|s| fits(s)).map(under).collect();
    let entry = |(s, about): (SessionInfo, About)| {
        let here = open.iter().find(|h| h.id == s.id);
        SessionEntry {
            cwd: s.cwd.display().to_string(),
            title: s.called(),
            model: s.model,
            used: s.used,
            created: s.created,
            ago: now.saturating_sub(s.used),
            from: s.origin.from,
            how: s.origin.how,
            at: s.origin.at,
            call: s.origin.call,
            left: left.contains(&s.id),
            open: here.is_some(),
            working: here.is_some_and(|h| h.working),
            asks: here.is_some_and(|h| h.asks),
            failed: here.is_some_and(|h| h.failed),
            about,
            id: s.id,
            ..SessionEntry::default()
        }
    };
    SessionList {
        sessions: { all.into_iter().filter(fits) }
            .zip(abouts)
            .map(entry)
            .collect(),
    }
}

/// What a session in `cwd` would load, after trusting the folder if asked.
fn folder(env: &Env, cwd: &Path, trust: bool) -> Result<FolderInfo, RpcError> {
    let mut c = load(env)?;
    if trust {
        c.trust_project(cwd)
            .map_err(|e| RpcError::failed(format!("{e}.")))?;
    }
    let k = Kit::gather(&c, env, cwd);
    let kept = |name: &str, description: &str, path: &Path| Kept {
        name: name.to_owned(),
        description: description.to_owned(),
        path: path.display().to_string(),
    };
    let broken = k.profiles.broken.iter().map(|b| format!("{b}."));
    let broken = broken.collect::<Vec<_>>().into_iter();
    Ok(FolderInfo {
        cwd: cwd.display().to_string(),
        root: k.place.root().display().to_string(),
        main: if k.place.main == k.place.root() {
            String::new()
        } else {
            k.place.main.display().to_string()
        },
        space: cheaphand_core::space_of(&c.home, cwd).is_some_and(|s| s == cwd),
        trusted: k.place.trusted && k.changed.is_empty(),
        has_files: k.place.has_project_files(&c.uses),
        // The rest is for the model alone.
        skills: k
            .skills
            .iter()
            .filter(|s| s.named)
            .map(|s| kept(&s.name, &s.description, &s.path))
            .collect(),
        agents: k
            .agents
            .iter()
            .map(|a| kept(&a.name, &a.description, &a.path))
            .collect(),
        profiles: k
            .profiles
            .list
            .iter()
            .map(|p| {
                kept(
                    &p.name,
                    &p.description,
                    p.path.as_deref().unwrap_or(Path::new("")),
                )
            })
            .collect(),
        kinds: k
            .profiles
            .kinds()
            .filter(|p| !p.is_main() && p.offered.in_chats())
            .map(|p| {
                let path = p.path.as_deref().unwrap_or(Path::new(""));
                kept(&p.name, &p.description, path)
            })
            .collect(),
        commands: k
            .prompts
            .iter()
            .map(|p| kept(&p.name, &p.description, &p.path))
            .collect(),
        plugins: k
            .plugins
            .iter()
            .map(|p| plugins::entry(&c.home, p, true))
            .collect(),
        mcp_servers: k.mcp.keys().cloned().collect(),
        notes: broken.chain(k.notes).collect(),
    })
}

/// The name of a file for a conversation.
fn name_for(title: &str) -> String {
    let words = title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty());
    let name = words.collect::<Vec<_>>().join("-");
    let name = if name.is_empty() {
        "conversation"
    } else {
        &name
    };
    format!("{name}.md")
}

/// Keeps a file that a client on another machine sends, such as a picture for the model.
pub(crate) fn put_file(home: &Path, name: &str, data: &str) -> Result<String, RpcError> {
    let plain = |c: char| c.is_alphanumeric() || "-_. ".contains(c);
    if name.is_empty() || name.starts_with('.') || name.len() > 200 || !name.chars().all(plain) {
        return Err(RpcError::bad(
            "\"name\" has to be the plain name of a file.",
        ));
    }
    let data = BASE64_STANDARD
        .decode(data)
        .map_err(|e| RpcError::bad(format!("\"data\" has to be Base64: {e}.")))?;
    let dir = home.join(RECEIVED);
    let at = dir.join(name);
    let wrote = fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .and_then(|()| {
            let mut o = File::options();
            o.write(true).create(true).truncate(true).mode(0o600);
            o.open(&at)?.write_all(&data)
        });
    wrote.map_err(|e| RpcError::failed(format!("{} can't be written: {e}.", at.display())))?;
    Ok(at.display().to_string())
}

/// Writes a conversation as Markdown into a file that isn't there yet.
fn export(cwd: &Path, path: &str, title: &str, log: &[Happened]) -> Result<PathBuf, RpcError> {
    let at = cwd.join(if path.is_empty() {
        name_for(title)
    } else {
        path.to_owned()
    });
    let wrote = File::options()
        .write(true)
        .create_new(true)
        .open(&at)
        .and_then(|mut f| f.write_all(markdown_of(title, log).as_bytes()));
    match wrote {
        Ok(()) => Ok(at),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(RpcError::bad(format!(
            "There is a file {} already. Give another name.",
            at.display()
        ))),
        Err(e) => Err(RpcError::bad(format!(
            "{} can't be written: {e}.",
            at.display()
        ))),
    }
}
