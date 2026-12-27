//! What is asked of the server, and what its answers do.

use std::collections::HashMap;

use cheaphand_protocol::{
    Attachment, Command, FolderFiles, NO_RUNTIME, OpenSession, Opened, PluginList, PullNote,
    SaidIn, SessionEntry, SessionList, SkillList,
};
use cheaphand_text::{ago, cut, tilde};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::Chat;
use super::app::OnGitHub;
use super::kinds::KindWish;
use crate::menu::{HERE, Item, Pick};

/// What to tell of the folder once it is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Says {
    Agents,
    Profiles,
}

/// A request, kept until its answer is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Open(Box<OpenSession>),
    /// Opens a session about a pull request, while the one that is here stays.
    OpenPull(Box<OpenSession>),
    Close(String),
    /// Stops watching a session, which goes on for others.
    Leave(String),
    Command {
        session: String,
        command: Command,
    },
    Folder {
        cwd: String,
        says: Option<Says>,
    },
    Trust {
        cwd: String,
    },
    Files {
        cwd: String,
    },
    /// Where the folder is on GitHub, to begin a session there with these words.
    OnGitHub {
        cwd: String,
        words: String,
    },
    /// Begins another session than the one here with this message, to be shown in the desktop app.
    Begin {
        open: Box<OpenSession>,
        text: String,
    },
    /// Shows a session in the desktop app. This is for the front end and not for the server.
    InApp {
        session: String,
        cwd: String,
    },
    /// All saved sessions, as seen from a folder.
    Sessions {
        near: String,
    },
    /// In which of them this was said.
    Said {
        text: String,
    },
    /// The chats beside a session, to show them as a list or only to know them.
    Beside {
        session: String,
        show: bool,
    },
    /// The sessions that were put away.
    Archived,
    /// What is kept about this session.
    Links,
    /// Whether this window wants the agent's writing as it goes, and a file that shows with it.
    Pair {
        session: String,
        on: bool,
    },
    PairFile {
        cwd: String,
        path: String,
    },
    /// The user's open pull requests, and those that wait for their review.
    Pulls,
    /// All that one can go to.
    Places,
    /// What the agent of this session sent for review, and one of those.
    Reviews,
    ReviewRead {
        session: String,
        of: Box<Attachment>,
    },
    /// The Git checkouts of a folder, for `/diff`, and all that one of them changed.
    Checkouts {
        cwd: String,
    },
    Checkout {
        root: String,
    },
    /// The changes of a pull request.
    PullRead {
        url: String,
    },
    /// Whether that of a session has something new, and to get that.
    PullLook {
        session: String,
    },
    PullUpdate {
        session: String,
    },
    /// Puts this on GitHub. Its writer has seen all of it, and agreed.
    PullPost {
        session: String,
        text: String,
        notes: Vec<PullNote>,
    },
    /// The user has the end of this session before their eyes, or no more.
    Look {
        session: String,
        on: bool,
    },
    /// Marks a session as unread, or as read.
    Unread {
        session: String,
        on: bool,
    },
    /// Puts a session away with those under it, or brings them back. Those at work only go with
    /// `force`.
    Archive {
        session: String,
        title: String,
        on: bool,
        force: bool,
    },
    /// Goes on with a session that went to another machine, as it was then.
    Back {
        session: String,
    },
    /// What would be lost with a session.
    Losses {
        session: String,
        title: String,
    },
    Delete {
        session: String,
    },
    /// The settings, to show or only to know.
    Settings {
        show: bool,
    },
    Set {
        key: String,
        value: String,
        show: bool,
    },
    /// The kinds of chats, after something was done to them. `show` is the one to show then, or with
    /// an empty name all.
    Kinds {
        cwd: String,
        wish: KindWish,
        show: Option<String>,
    },
    Export {
        session: String,
        path: String,
    },
    /// What was said before the `before`th thing: a page of about `size` bytes, or of the usual size.
    Earlier {
        session: String,
        before: u64,
        size: usize,
    },
    /// The plugins, or the skills, of a folder: to show them, or the one of this name, or to
    /// switch that one if it isn't `to` yet.
    Extras {
        cwd: String,
        skills: bool,
        name: String,
        to: Option<bool>,
    },
    /// The programs whose setup can be used, to show them all or one, or to turn that on or off.
    Uses {
        name: String,
        to: Option<bool>,
    },
    /// Uses one from now on, as far as `seen` stands for, or no longer.
    Use {
        name: String,
        on: bool,
        seen: String,
    },
    /// Adds a plugin, or shows what a marketplace offers.
    AddPlugin {
        /// Where a folder that is named may be.
        cwd: String,
        source: String,
    },
    /// Fetches the Copilot runtime, and then opens this session, or a new one.
    Runtime {
        resume: String,
    },
    /// One plugin, or with an empty name all.
    UpdatePlugins {
        name: String,
    },
    RemovePlugin {
        name: String,
    },
    Switch {
        skill: bool,
        name: String,
        on: bool,
        /// Shows the list once more.
        again: bool,
    },
}

impl Ask {
    /// What the user said with it, as they typed it.
    fn said(&self) -> Option<String> {
        if let Self::Begin { text, .. } = self {
            return Some(format!("/app {text}"));
        }
        let Self::Command { command, .. } = self else {
            return None;
        };
        match command {
            Command::Prompt { text, .. } => Some(text.clone()),
            Command::Shell { command, share } => {
                Some(format!("{}{command}", if *share { "!" } else { "!!" }))
            }
            _ => None,
        }
    }

    /// The same, or the words of an answer, whose question goes with the server.
    pub(super) fn words(&self) -> Option<String> {
        match self {
            Self::Command {
                command: Command::Reply { text, .. },
                ..
            } => Some(text.clone()),
            _ => self.said(),
        }
    }

    /// Whether the user changes something with it that the next server doesn't know of.
    pub(super) fn changes(&self) -> bool {
        match self {
            Self::Set { .. } | Self::Use { .. } | Self::Archive { .. } | Self::Delete { .. } => {
                true
            }
            Self::Command { command, .. } => matches!(
                command,
                Command::Prompt { .. }
                    | Command::Shell { .. }
                    | Command::Reply { .. }
                    | Command::Later { .. }
                    | Command::Run { .. }
                    | Command::Model { .. }
                    | Command::Rename { .. }
                    | Command::Mode { .. }
                    | Command::Permissions { .. }
                    | Command::Rule { .. }
                    | Command::Goal { .. }
                    | Command::Intent { .. }
                    | Command::Schedule { .. }
                    | Command::Unschedule { .. }
                    | Command::AddDir { .. }
                    | Command::McpSwitch { .. }
            ),
            _ => false,
        }
    }

    /// The session that it is about, if it is about one, which need not be the one that asks.
    pub fn session(&self) -> Option<&str> {
        match self {
            Self::Unread { session, .. }
            | Self::Archive { session, .. }
            | Self::Back { session }
            | Self::Losses { session, .. }
            | Self::Delete { session } => Some(session),
            _ => None,
        }
    }

    /// The method and its parameters.
    pub fn request(&self) -> (String, Value) {
        let (method, params) = match self {
            Self::Command { session, command } => {
                let (name, mut params) = command.to_params();
                params["session"] = Value::from(session.as_str());
                return (format!("session.{name}"), params);
            }
            Self::Open(o) | Self::OpenPull(o) => {
                ("session.open", serde_json::to_value(o).unwrap_or_default())
            }
            Self::Close(s) => ("session.close", json!({"session": s})),
            Self::Leave(s) => ("session.leave", json!({"session": s})),
            Self::Folder { cwd, .. } => ("folder.info", json!({"cwd": cwd})),
            Self::Trust { cwd } => ("folder.trust", json!({"cwd": cwd})),
            Self::Files { cwd } => ("folder.files", json!({"cwd": cwd})),
            Self::Sessions { near } => (
                "session.list",
                json!({"cwd": "", "near": near, "elsewhere": true}),
            ),
            Self::OnGitHub { cwd, .. } => ("folder.github", json!({"cwd": cwd})),
            Self::Begin { open, .. } => ("session.open", json!(open)),
            Self::InApp { session, .. } => ("app.show", json!({"session": session})),
            Self::Said { text } => ("session.find", json!({"text": text})),
            Self::Beside { session, .. } => ("session.list", json!({"beside": session})),
            Self::Archived | Self::Links | Self::Places | Self::Reviews => {
                ("session.list", json!({"cwd": ""}))
            }
            Self::Pair { session, on } => ("session.pair", json!({"session": session, "on": on})),
            Self::PairFile { cwd, path } => ("file.read", json!({"cwd": cwd, "path": path})),
            Self::Pulls => ("pull.list", json!({})),
            Self::Checkouts { cwd } => ("review.list", json!({"cwd": cwd})),
            Self::Checkout { root } => ("review.diff", json!({"root": root})),
            Self::PullRead { url } => ("pull.read", json!({"url": url, "again": true})),
            Self::ReviewRead { session, of } => {
                ("review.read", json!({"session": session, "id": of.id}))
            }
            Self::PullLook { session } => ("pull.look", json!({"session": session})),
            Self::PullUpdate { session } => ("pull.update", json!({"session": session})),
            Self::PullPost {
                session,
                text,
                notes,
            } => (
                "pull.post",
                json!({"session": session, "text": text, "notes": notes}),
            ),
            Self::Look { session, on } => ("session.look", json!({"session": session, "on": on})),
            Self::Unread { session, on } => (
                "about.change",
                json!({"session": session, "change": {"do": "unread", "on": on}}),
            ),
            Self::Archive {
                session, on, force, ..
            } => (
                "session.archive",
                json!({"session": session, "on": on, "force": force}),
            ),
            Self::Back { session } => ("move.back", json!({"session": session})),
            Self::Losses { session, .. } => ("session.losses", json!({"sessions": [session]})),
            Self::Delete { session } => (
                "session.delete",
                json!({"sessions": [session], "force": true}),
            ),
            Self::Settings { .. } => ("settings.get", json!({})),
            Self::Set { key, value, .. } => ("settings.set", json!({"key": key, "value": value})),
            Self::Extras { cwd, skills, .. } => (
                if *skills { "skill.list" } else { "plugin.list" },
                json!({"cwd": cwd}),
            ),
            Self::Uses { .. } => ("use.list", json!({})),
            Self::Use { name, on, seen } => {
                ("use.set", json!({"name": name, "on": on, "seen": seen}))
            }
            Self::AddPlugin { cwd, source } => {
                ("plugin.add", json!({"cwd": cwd, "source": source}))
            }
            Self::Runtime { .. } => ("runtime.install", json!({})),
            Self::UpdatePlugins { name } => ("plugin.update", json!({"name": name})),
            Self::RemovePlugin { name } => ("plugin.remove", json!({"name": name})),
            Self::Switch {
                skill, name, on, ..
            } => (
                if *skill {
                    "skill.switch"
                } else {
                    "plugin.switch"
                },
                json!({"name": name, "on": on}),
            ),
            Self::Kinds { cwd, wish, .. } => match wish {
                KindWish::See => ("kinds.get", json!({"cwd": cwd})),
                KindWish::Set { name, key, value } => (
                    "kinds.set",
                    json!({"cwd": cwd, "name": name, "key": key, "value": value}),
                ),
                KindWish::Add { name, of, models } => (
                    "kinds.add",
                    json!({"cwd": cwd, "name": name, "of": of, "models": models}),
                ),
                KindWish::Remove(name) => ("kinds.remove", json!({"cwd": cwd, "name": name})),
            },
            Self::Earlier {
                session,
                before,
                size,
            } => (
                "session.earlier",
                json!({"session": session, "before": before, "size": size}),
            ),
            Self::Export { session, path } => {
                ("session.export", json!({"session": session, "path": path}))
            }
        };
        (method.to_owned(), params)
    }
}

fn read<T: DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| format!("The server's answer can't be read: {e}."))
}

impl Chat {
    /// The server answered.
    pub fn answered(&mut self, ask: Ask, answer: Result<Value, String>) {
        let on_way = self.on_way.iter().position(|a| *a == ask);
        on_way.map(|n| self.on_way.remove(n));
        if let Ask::Open(o) = &ask
            && self.was_left(o)
        {
            return self.leave_opened(answer);
        }
        if let Ask::Earlier {
            session, before, ..
        } = &ask
        {
            return match answer {
                Ok(v) => self.earlier_came(session, *before, v),
                Err(_) if *session == self.session => self.earlier_failed(),
                Err(_) => {}
            };
        }
        let opens = matches!(ask, Ask::Open(_));
        let installs = matches!(ask, Ask::Runtime { .. });
        let resumes = match &ask {
            Ask::Open(o) => o.resume.clone(),
            Ask::Runtime { resume } => resume.clone(),
            _ => String::new(),
        };
        if let (Err(why), Ask::OpenPull(_)) = (&answer, &ask) {
            return self.fetched(Some(why.clone()));
        }
        let fetched = matches!(
            ask,
            Ask::AddPlugin { .. }
                | Ask::UpdatePlugins { .. }
                | Ask::Runtime { .. }
                | Ask::Pulls
                | Ask::PullUpdate { .. }
        );
        if fetched {
            // It says that this is being fetched.
            self.flash = None;
        }
        if let (Err(_), Ask::Command { session, command }) = (&answer, &ask)
            && self.came_late(session, command)
        {
            return;
        }
        // What wasn't taken can be sent again.
        if answer.is_err()
            && on_way.is_some()
            && let Some(words) = ask.said()
        {
            self.write_before(&words);
        }
        // Nor is a list that nobody asked for, or the end of a session that nothing more is wanted of.
        let unasked = matches!(
            ask,
            Ask::Beside { show: false, .. }
                | Ask::Pair { on: false, .. }
                | Ask::Command {
                    command: Command::Stir,
                    ..
                }
        );
        if answer.is_err() && unasked {
            return;
        }
        // An older server can't look into the conversations, and the names are there all the same.
        if let (Err(_), Ask::Said { text }) = (&answer, &ask) {
            if let Some(m) = &mut self.menu {
                m.said_in(text, HashMap::new());
            }
            return;
        }
        // A page that shows the settings hides the conversation.
        let quiet = matches!(&ask, Ask::Set { show: false, .. }) && self.setting.is_empty()
            || matches!(&ask, Ask::Kinds { show: None, .. });
        if let Err(why) = answer.and_then(|v| self.take_answer(ask, v)) {
            if quiet {
                return self.flash(why);
            }
            self.moving = false;
            let lacks_runtime = installs || opens && why.starts_with(NO_RUNTIME);
            if opens && self.stands_in.take().is_some() {
                // The next message tries again.
                self.session.clone_from(&resumes);
                self.ended = true;
            }
            if lacks_runtime && !installs {
                // Nothing went wrong, and what helps is offered.
                self.note(why);
            } else {
                self.error(why);
            }
            if opens {
                self.opens = false;
                self.catches_up = false;
                self.give_back();
            }
            if lacks_runtime {
                self.offer_runtime(&resumes);
            }
        }
    }

    /// Whether the user went on to another session before this one was open.
    fn was_left(&mut self, o: &OpenSession) -> bool {
        let at = self.openings.iter().position(|(a, _)| a == o);
        at.is_some_and(|n| self.openings.remove(n).1)
    }

    /// One is open that nobody waits for any more.
    fn leave_opened(&mut self, answer: Result<Value, String>) {
        let Ok(o) = answer.and_then(read::<Opened>) else {
            return;
        };
        self.early.retain(|(s, _)| *s != o.session);
        let again = { self.openings.iter() }.any(|(a, _)| a.resume == o.session);
        if !again && self.session != o.session {
            self.ask(Ask::Leave(o.session));
        }
    }

    /// What couldn't be sent goes back to where it was typed.
    pub(super) fn give_back(&mut self) {
        let behind = std::mem::take(&mut self.behind);
        let texts: Vec<_> = std::mem::take(&mut self.after)
            .into_iter()
            .filter_map(|c| match c {
                Command::Prompt { text, .. } => Some(text),
                Command::Shell { command, share } => {
                    Some(format!("{}{command}", if share { "!" } else { "!!" }))
                }
                _ => None,
            })
            .chain(behind.into_iter().map(|b| b.0))
            .collect();
        if !texts.is_empty() {
            self.write_before(&texts.join("\n"));
        }
    }

    fn take_answer(&mut self, ask: Ask, v: Value) -> Result<(), String> {
        match ask {
            // It was dealt with before.
            Ask::Earlier { .. } => {}
            Ask::Open(_) => {
                let o: Opened = read(v)?;
                self.opened_with(&o);
                self.session = o.session;
                self.in_tree = o.intent;
                self.opens = false;
                self.first = None;
                self.came = if self.catches_up { self.now.max(1) } else { 0 };
                for (session, h) in std::mem::take(&mut self.early) {
                    self.happened(&session, h);
                }
                self.show_then();
            }
            Ask::OpenPull(_) => {
                let o: Opened = read(v)?;
                self.take_pull(o);
            }
            Ask::Folder { says, .. } => {
                self.folder = read(v)?;
                match says {
                    None if self.menu.as_ref().is_some_and(|m| m.typed) => self.offer(false),
                    None => {}
                    Some(Says::Agents) => self.tell_agents(),
                    Some(Says::Profiles) => self.tell_profiles(),
                }
            }
            Ask::Trust { .. } => {
                self.folder = read(v)?;
                self.start_over("This folder is trusted: its instructions, skills, plugins and MCP servers are loaded.");
            }
            Ask::Files { .. } => {
                self.files = read::<FolderFiles>(v)?.files;
                if self.menu.as_ref().is_none_or(|m| m.typed) {
                    self.offer(false);
                }
            }
            Ask::Sessions { .. } => {
                let list: SessionList = read(v)?;
                self.offer_sessions(&list.sessions);
            }
            Ask::OnGitHub { words, .. } => {
                let at: OnGitHub = read(v)?;
                self.app_begins(&at, &words);
            }
            Ask::Begin { text, .. } => self.begun_for_app(read(v)?, text),
            Ask::InApp { session, .. } => self.flash(if session == self.session {
                "It is in the desktop app too now. Both windows show the same."
            } else {
                "The new session is in the desktop app."
            }),
            Ask::Said { text } => {
                let all: Vec<SaidIn> = read(v["sessions"].clone()).unwrap_or_default();
                if let Some(m) = &mut self.menu {
                    let all = all.into_iter().map(|s| (s.id, s.text)).collect();
                    m.said_in(&text, all);
                }
            }
            Ask::Beside { show, .. } => {
                let list: SessionList = read(v)?;
                self.beside_are(list.sessions, show);
            }
            Ask::Archived => {
                let list: SessionList = read(v)?;
                self.offer_archived(&list.sessions);
            }
            Ask::Links => {
                let list: SessionList = read(v)?;
                self.tell_links(&list.sessions);
            }
            Ask::Places => {
                let list: SessionList = read(v)?;
                self.offer_places(&list.sessions);
            }
            Ask::Reviews => {
                let list: SessionList = read(v)?;
                self.offer_reviews(&list.sessions);
            }
            Ask::ReviewRead { of, .. } => self.show_review(&of, read(v)?),
            Ask::Pulls => self.offer_pulls(&read(v)?),
            Ask::Checkouts { .. } => self.offer_checkouts(read(v["checkouts"].clone())?),
            Ask::Checkout { root } => self.show_checkout(&root, read(v)?),
            Ask::PullRead { .. } => self.show_pull(read(v)?),
            Ask::PullLook { .. } => {
                self.pull_is(read(v["pull"].clone())?);
                self.pull_looked_at();
            }
            Ask::PullUpdate { .. } => {
                self.pull_is(read(v["pull"].clone())?);
                self.flash("The checkout has all that is new. The agent hears of it with your next message.");
            }
            Ask::PullPost { .. } => {
                let url = v["url"].as_str().unwrap_or_default();
                self.note(format!("Posted on GitHub: {url}"));
            }
            Ask::Archive {
                session, title, on, ..
            } => self.archived(session, title, on, &read(v)?),
            Ask::Back { session } => {
                self.open(&session);
                self.later = Some("This is the session as it was when it went. The other one goes its own way from there.".to_owned());
            }
            Ask::Losses { session, title } => self.offer_delete(session, &title, &read(v)?),
            Ask::Delete { session } => self.deleted(&session),
            Ask::Set {
                key,
                value,
                show: false,
            } => {
                self.settings_are(read(v)?);
                if key == self.setting {
                    self.flash(format!("{key} is {value} from now on."));
                }
            }
            Ask::Set { .. } => {
                self.settings_are(read(v)?);
                self.setting_changed();
            }
            Ask::Settings { show } => {
                self.settings_are(read(v)?);
                if show {
                    self.offer_settings();
                }
            }
            Ask::Kinds { show, .. } => self.kinds_are(read(v)?, show.as_deref()),
            Ask::Export { .. } => {
                let path = v["path"].as_str().unwrap_or_default();
                // With the session elsewhere, the file is here all the same.
                let (path, here) = if self.host.is_empty() {
                    (tilde(path, &self.home), "")
                } else {
                    (path.to_owned(), " on this machine")
                };
                self.note(format!("Wrote the conversation to {path}{here}."));
            }
            Ask::Extras {
                skills, name, to, ..
            } => {
                if skills {
                    self.take_skills(read::<SkillList>(v)?.skills, &name, to);
                } else {
                    self.take_plugins(read::<PluginList>(v)?.plugins, &name, to);
                }
            }
            Ask::Uses { name, to } => self.uses_are(read(v)?, &name, to),
            Ask::Use { name, on, .. } => self.use_is_set(read(v)?, &name, on),
            Ask::AddPlugin { source, .. } => self.plugin_added(read(v)?, &source),
            Ask::Runtime { resume } => {
                self.open(&resume);
                self.later = Some("The Copilot runtime is installed.".to_owned());
            }
            Ask::UpdatePlugins { .. } => self.plugins_updated(&read(v)?),
            Ask::RemovePlugin { name } => self.plugin_removed(&name),
            Ask::Switch {
                skill,
                name,
                on,
                again,
            } => self.switched(skill, &name, on, again),
            Ask::Close(_)
            | Ask::Leave(_)
            | Ask::Look { .. }
            | Ask::Pair { .. }
            | Ask::PairFile { .. }
            | Ask::Unread { .. }
            | Ask::Command { .. } => {}
        }
        Ok(())
    }

    /// Opens the session again, so that it loads what is new, and says why. What was said stays.
    pub(super) fn start_over(&mut self, why: &str) {
        if self.has_talk() {
            let id = self.session.clone();
            self.open(&id);
        } else {
            // There is nothing to resume yet, but what was picked shouldn't be forgotten.
            let mut o = self.first.clone().unwrap_or_else(|| self.opening.clone());
            if self.ready {
                // What another program's settings say is taken from there again, if it still is.
                let lent = |name: &str| self.lent.iter().any(|l| l == name);
                if !lent("model") {
                    o.model.clone_from(&self.model);
                    o.effort.clone_from(&self.effort);
                }
                if !lent("mode") {
                    o.mode = Some(self.mode);
                }
                o.permissions = Some(self.permissions);
            }
            self.first = Some(o);
            self.open("");
        }
        self.later = Some(why.to_owned()).filter(|w| !w.is_empty());
    }

    fn tell_agents(&mut self) {
        if self.folder.agents.is_empty() {
            return self.note("There are no named agents here. The model can still hand tasks to plain sub-agents.");
        }
        let mut text = "Agents the model can hand tasks to:".to_owned();
        for a in &self.folder.agents {
            text.push_str(&format!("\n  {}  {}", a.name, cut(&a.description, 100)));
        }
        self.note(text);
    }

    fn tell_profiles(&mut self) {
        let mut text =
            "Profiles, each a prompt with its tools (/profile NAME starts a new session with one):"
                .to_owned();
        for p in &self.folder.profiles {
            text.push_str(&format!("\n  {}  {}", p.name, cut(&p.description, 100)));
            if !p.path.is_empty() {
                text.push_str(&format!("  ({})", tilde(&p.path, &self.home)));
            }
        }
        self.note(text);
    }

    /// A line that goes to a session.
    pub(super) fn session_item(&self, s: &SessionEntry) -> Item {
        let title = if s.title.is_empty() && !s.cant.is_empty() {
            &s.id
        } else if s.title.is_empty() {
            "(no title)"
        } else {
            &s.title
        };
        let at_work = if s.working { "at work, " } else { "" };
        let folder = format!("  {}", tilde(&s.cwd, &self.home));
        let on = match s.host.as_str() {
            "" => String::new(),
            host => format!(", on {}", host_name(host)),
        };
        let hint = format!("{at_work}{}{on}{folder}", origin_of(s));
        let pick = if s.cant.is_empty() {
            Pick::Session {
                id: s.id.clone(),
                cwd: s.cwd.clone(),
                host: s.host.clone(),
            }
        } else {
            Pick::Cant(s.cant.clone())
        };
        Item {
            unread: s.about.unread > 0,
            ..Item::new(title, hint, pick)
        }
    }
}

/// The machine of a session, if that isn't the one of the window.
pub(super) fn host_name(host: &str) -> &str {
    match host {
        HERE => "this computer",
        _ => host.rsplit_once('@').map_or(host, |x| x.1),
    }
}

/// When a session was used and how it came from another, to tell sessions of one title apart.
pub(super) fn origin_of(s: &SessionEntry) -> String {
    let ago = ago(s.ago);
    let before = if s.at.is_empty() {
        String::new()
    } else {
        format!(", before: {}", s.at)
    };
    match s.how.as_str() {
        _ if !s.kept_by.is_empty() => format!("{}, {ago}", s.kept_by),
        "copilot" => format!("from Copilot CLI, {ago}"),
        _ if s.left => format!("before a rewind, {ago}"),
        "" => ago,
        "rewind" => format!("rewound, {ago}{before}"),
        "handed" => format!("handed off by an agent, {ago}"),
        "agent" => format!("begun by an agent, {ago}"),
        _ => format!("fork, {ago}{before}"),
    }
}
