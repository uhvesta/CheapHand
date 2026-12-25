//! What is asked of the server, and what its answers do.

use cheaphand_protocol::{
    Command, FolderFiles, OpenSession, Opened, SessionEntry, SessionList, SettingsView,
};
use cheaphand_text::{cut, duration, plural, tilde};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::Chat;
use crate::menu::{Item, Menu, Pick};

/// What to tell of the folder once it is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Says {
    Skills,
    Plugins,
    Agents,
    Profiles,
}

/// A request, kept until its answer is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Open(Box<OpenSession>),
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
    /// The saved sessions of a folder, or with an empty `cwd` of all.
    Sessions {
        cwd: String,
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
    Export {
        session: String,
        path: String,
    },
}

impl Ask {
    /// The method and its parameters.
    pub fn request(&self) -> (String, Value) {
        let (method, params) = match self {
            Self::Command { session, command } => {
                let (name, mut params) = command.to_params();
                params["session"] = Value::from(session.as_str());
                return (format!("session.{name}"), params);
            }
            Self::Open(o) => ("session.open", serde_json::to_value(o).unwrap_or_default()),
            Self::Close(s) => ("session.close", json!({"session": s})),
            Self::Leave(s) => ("session.leave", json!({"session": s})),
            Self::Folder { cwd, .. } => ("folder.info", json!({"cwd": cwd})),
            Self::Trust { cwd } => ("folder.trust", json!({"cwd": cwd})),
            Self::Files { cwd } => ("folder.files", json!({"cwd": cwd})),
            Self::Sessions { cwd } => ("session.list", json!({"cwd": cwd})),
            Self::Settings { .. } => ("settings.get", json!({})),
            Self::Set { key, value, .. } => ("settings.set", json!({"key": key, "value": value})),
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
        let opens = matches!(ask, Ask::Open(_));
        if let Err(why) = answer.and_then(|v| self.take_answer(ask, v)) {
            self.moving = false;
            self.error(why);
            if opens {
                self.opens = false;
                self.give_back();
            }
        }
    }

    /// What couldn't be sent goes back to where it was typed.
    fn give_back(&mut self) {
        let texts: Vec<_> = std::mem::take(&mut self.after)
            .into_iter()
            .filter_map(|c| match c {
                Command::Prompt { text, .. } => Some(text),
                Command::Shell { command, share } => {
                    Some(format!("{}{command}", if share { "!" } else { "!!" }))
                }
                _ => None,
            })
            .collect();
        if !texts.is_empty() && self.draft.is_empty() {
            self.write(&texts.join("\n"));
        }
    }

    fn take_answer(&mut self, ask: Ask, v: Value) -> Result<(), String> {
        match ask {
            Ask::Open(_) => {
                let o: Opened = read(v)?;
                self.session = o.session;
                self.opens = false;
                self.first = None;
                for (session, h) in std::mem::take(&mut self.early) {
                    self.happened(&session, h);
                }
            }
            Ask::Folder { says, .. } => {
                self.folder = read(v)?;
                match says {
                    None => {}
                    Some(Says::Skills) => self.tell_skills(),
                    Some(Says::Plugins) => self.tell_plugins(),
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
                    self.offer();
                }
            }
            Ask::Sessions { cwd } => {
                let list: SessionList = read(v)?;
                self.offer_sessions(&list.sessions, &cwd);
            }
            Ask::Set {
                key,
                value,
                show: false,
            } => {
                self.settings = read::<SettingsView>(v)?;
                if key == self.setting {
                    self.flash(format!("{key} is {value} from now on."));
                }
            }
            Ask::Settings { show } | Ask::Set { show, .. } => {
                self.settings = read::<SettingsView>(v)?;
                if show {
                    self.offer_settings();
                }
            }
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
            Ask::Close(_) | Ask::Leave(_) | Ask::Command { .. } => {}
        }
        Ok(())
    }

    /// Opens the session again, so that it loads what is new, and says why. What was said stays.
    fn start_over(&mut self, why: &str) {
        if self.has_talk() {
            let id = self.session.clone();
            self.open(&id);
        } else {
            // There is nothing to resume yet, but what was picked shouldn't be forgotten.
            let mut o = self.first.clone().unwrap_or_else(|| self.opening.clone());
            if self.ready {
                o.model.clone_from(&self.model);
                o.effort.clone_from(&self.effort);
                o.mode = Some(self.mode);
                o.permissions = Some(self.permissions);
            }
            self.first = Some(o);
            self.open("");
        }
        self.later = Some(why.to_owned());
    }

    fn tell_skills(&mut self) {
        if self.folder.skills.is_empty() {
            return self.note("There are no skills here. Put them in ~/.agents/skills/NAME/SKILL.md or this project's .agents/skills.");
        }
        let mut text = "Skills (the model uses them by itself, or run one with /NAME):".to_owned();
        for k in &self.folder.skills {
            text.push_str(&format!("\n  /{}  {}", k.name, cut(&k.description, 100)));
        }
        self.note(text);
    }

    fn tell_plugins(&mut self) {
        if self.folder.plugins.is_empty() {
            return self.note(
                "There are no plugins here. Add one in a shell with cheaphand plugin add SOURCE.",
            );
        }
        let mut text = "Plugins:".to_owned();
        for p in &self.folder.plugins {
            let whose = if p.project { ", from this project" } else { "" };
            text.push_str(&format!(
                "\n  {} {}  {}{whose}",
                p.name, p.version, p.brings
            ));
        }
        self.note(text);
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

    fn offer_sessions(&mut self, all: &[SessionEntry], cwd: &str) {
        let here = !cwd.is_empty();
        let item = |s: &SessionEntry| {
            let title = if s.title.is_empty() {
                "(no title)"
            } else {
                &s.title
            };
            let at_work = if s.working { "at work, " } else { "" };
            let folder = if here {
                String::new()
            } else {
                format!("  {}", tilde(&s.cwd, &self.home))
            };
            let hint = format!("{at_work}{}{folder}", origin_of(s));
            let pick = Pick::Session {
                id: s.id.clone(),
                cwd: s.cwd.clone(),
            };
            Item::new(title, hint, pick)
        };
        let mut items: Vec<_> = all
            .iter()
            .filter(|s| s.id != self.session)
            .map(item)
            .collect();
        let count = items.len();
        if here {
            items.push(Item::new("Sessions of every folder", "", Pick::AllSessions));
        } else if items.is_empty() {
            return self.note("There are no other sessions.");
        }
        let title = match (here, count) {
            (true, 0) => "This folder has no other sessions".to_owned(),
            (true, n) => format!("{} in this folder", plural(n, "other session")),
            (false, n) => plural(n, "other session"),
        };
        let mut menu = Menu::new(title, items).searched();
        for c in std::mem::take(&mut self.seeks).chars() {
            menu.seek(Some(c));
        }
        self.menu = Some(menu);
    }
}

/// When a session was used and how it came from another, to tell sessions of one title apart.
fn origin_of(s: &SessionEntry) -> String {
    let ago = format!("{} ago", duration(s.ago));
    let before = if s.at.is_empty() {
        String::new()
    } else {
        format!(", before: {}", s.at)
    };
    match s.how.as_str() {
        _ if s.left => format!("before a rewind, {ago}"),
        "" => ago,
        "rewind" => format!("rewound, {ago}{before}"),
        _ => format!("fork, {ago}{before}"),
    }
}
