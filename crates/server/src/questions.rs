//! Comments that ask another kind of chat, such as `@ask why?`: each goes to a chat of that kind
//! beside the session, whose answer comes back into its thread. The session's agent hears nothing of
//! it.

use std::path::{Path, PathBuf};

use cheaphand_core::text::{count, first_line};
use cheaphand_core::{
    Config, Env, Kit, Start, load_about, load_session, make_space, rb_file, whereabouts,
};
use cheaphand_protocol::{
    AgentMode, Command, Event, Happened, RpcError, Said, Thread, addressed, question_message,
};

use crate::folder::folder_of;
use crate::hub::Hub;
use crate::live::Live;

/// Where to find the change of a session in `at`, what it is measured against and what is said of it.
fn pointers(home: &Path, session: &str, env: &Env, at: &Path) -> String {
    let about = load_about(home, session);
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    let is = |target: &str| real(Path::new(target)) == real(at);
    let mut all = about.attachments.into_iter();
    let sent = all.rfind(|a| a.review.is_some() && is(&a.target));
    let title = sent.as_ref().map(|a| a.name.clone()).unwrap_or_default();
    let r = sent.and_then(|a| a.review).unwrap_or_default();
    let base = match (&r.base, &about.pull) {
        (b, Some(p)) if b.is_empty() => &p.base,
        (b, _) => b,
    };
    let mut out = whereabouts(at, &r.branch, base);
    if !title.is_empty() {
        out.push_str(&format!("Its title: {title}\n"));
    }
    if let Some(p) = &about.pull {
        out.push_str(&format!("On GitHub: {}\n", p.url()));
    }
    if let (Some(rb), Some(file)) = (r.rb, rb_file(env)) {
        out.push_str(&format!(
            "In review-base: review {}, with its description and all comments in {} under \"reviews\"\n",
            rb.number,
            file.display()
        ));
    }
    out
}

/// What a command in a comment has its chat do, in place of answering.
enum Wish {
    /// With what the summary is to keep.
    Compact(String),
    Rewind,
    /// The model, and how hard it thinks.
    Model(String, String),
}

/// What somebody says to a chat, where it begins with a command.
enum Slash {
    /// Another chat, which is asked this if it is anything.
    Clear(String),
    Do(Wish),
    /// What a skill or a kept message makes of it.
    Say(String),
    /// What is wrong with it.
    No(String),
}

/// Whether what was said before this is over for the chat, or for one that has nothing left.
fn begins_anew(text: &str, empty: bool) -> bool {
    match text.split_whitespace().next().unwrap_or_default() {
        "/clear" | "/new" | "/reset" => true,
        "/rewind" | "/undo" | "/checkpoint" => empty,
        _ => false,
    }
}

/// The command at the beginning of what is said, with what it has to say on it. The names are those
/// that the same has in the message box.
fn slash(text: &str, kit: impl FnOnce() -> Option<Kit>) -> Option<Slash> {
    let line = text.strip_prefix('/')?;
    let (name, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.');
    if name.is_empty() || !name.chars().all(plain) {
        // Such as a path.
        return None;
    }
    let rest = rest.trim();
    Some(match name {
        "clear" | "new" | "reset" => Slash::Clear(rest.to_owned()),
        "compact" | "compress" => Slash::Do(Wish::Compact(rest.to_owned())),
        "rewind" | "undo" | "checkpoint" => Slash::Do(Wish::Rewind),
        "model" | "models" => match rest.split_whitespace().collect::<Vec<_>>()[..] {
            [m] => Slash::Do(Wish::Model(m.to_owned(), String::new())),
            [m, e] => Slash::Do(Wish::Model(m.to_owned(), e.to_owned())),
            _ => Slash::No("Name one, as in /model NAME, or /model NAME low. For all new questions it is set in the settings.".to_owned()),
        },
        name => {
            let k = kit();
            // Elsewhere what a plugin brings goes by /PLUGIN:NAME.
            let own = name.split_once(':').map_or(name, |n| n.1);
            let k = k.as_ref();
            let kept = k.and_then(|k| k.prompts.iter().find(|p| p.name == name || p.name == own));
            let skill = k.and_then(|k| k.skills.iter().find(|s| s.name == name || s.name == own));
            match (kept, skill) {
                (Some(p), _) => Slash::Say(p.fill(rest)),
                (_, Some(s)) => {
                    let use_it = || {
                        let text = format!("Use the {} skill ({}). {rest}", s.name, s.path.display());
                        text.trim_end().to_owned()
                    };
                    Slash::Say(s.handed(rest).unwrap_or_else(use_it))
                }
                _ => Slash::No(format!(
                    "There is no /{name} in a comment. Here you have /clear, /compact, /rewind, /model NAME and your skills."
                )),
            }
        }
    })
}

/// A question at work in a chat.
pub(crate) struct Question {
    /// The session with the comment, and the comment.
    pub main: String,
    id: u64,
    kind: String,
    /// What was said last, and what went wrong.
    last: String,
    wrong: String,
    /// What it does in place of answering, and whether it was told to.
    wish: Option<(Wish, bool)>,
}

impl Hub {
    /// The kind of chat that a comment is for by its first word, or nothing for the session's agent.
    pub(crate) fn addressee(&self, session: &str, text: &str) -> Result<String, RpcError> {
        let Some(a) = addressed(text) else {
            return Ok(String::new());
        };
        let cwd = self.folder_of_session(session)?;
        let c = Config::load(&self.env).map_err(|e| RpcError::failed(format!("{e}.")))?;
        let all = Kit::gather(&c, &self.env, &cwd).profiles;
        let names = || {
            let all = all
                .kinds()
                .filter(|p| !p.is_main() && p.offered.in_reviews());
            let all: Vec<_> = all.map(|p| format!("@{}", p.name)).collect();
            all.join(", ")
        };
        let why = match all.get(&a.to) {
            Ok(p) if p.leads() && !p.is_main() && p.offered.in_reviews() => {
                if a.text.is_empty() {
                    return Err(RpcError::bad(format!("There is nothing after @{}.", a.to)));
                }
                return Ok(p.name.clone());
            }
            Ok(p) if p.leads() && !p.is_main() => format!(
                "@{} is for a chat and answers no comments. Those that do: {}.",
                a.to,
                names()
            ),
            // It is meant to be one, and can't be used.
            Err(why) if all.broken.iter().any(|b| b.name == a.to) => why,
            _ if a.sure => format!("There is no @{} for comments. There is {}.", a.to, names()),
            // Such as a word of the code.
            _ => return Ok(String::new()),
        };
        Err(RpcError::bad(why))
    }

    fn folder_of_session(&self, session: &str) -> Result<PathBuf, RpcError> {
        if let Some(l) = self.live.get(session) {
            return Ok(PathBuf::from(&l.cwd));
        }
        let known = load_session(&self.s.home, session);
        let gone = || RpcError::failed(format!("There is no session {session}."));
        Ok(known.ok_or_else(gone)?.cwd)
    }

    /// Whether this comment is with a chat, which has it already.
    pub(crate) fn is_question(&mut self, session: &str, id: Option<u64>) -> bool {
        let Some(id) = id else { return false };
        let n = self.notes_of(session).ok();
        n.and_then(|n| n.thread(id))
            .is_some_and(|t| !t.with.is_empty())
    }

    /// Hands what was said in a comment to the chat that it is with, if it is with one.
    pub(crate) fn put_question(&mut self, main: &str, id: u64) {
        let t = self.notes_of(main).ok().and_then(|n| n.thread(id).cloned());
        let Some(t) = t.filter(|t| !t.with.is_empty()) else {
            return;
        };
        if self.live.get(&t.chat).is_some_and(|l| !l.open()) {
            // It still writes its files.
            if let Ok(n) = self.notes_of(main) {
                n.asked(id, &t.chat);
            }
            return self.questions_later.push((main.to_owned(), id));
        }
        let mut t = t;
        let mut wish = None;
        // What was said before it began anew is over for it.
        let own = |s: &Said| addressed(&s.text).filter(|a| !s.agent && a.to == t.with);
        let over = |s: &Said| own(s).is_some_and(|a| begins_anew(&a.text, t.chat.is_empty()));
        let last = t.said.len().saturating_sub(1);
        if let Some(at) = t.said[..last].iter().rposition(over) {
            t.said.drain(..(at + 2).min(last));
        }
        let said = t.said.last().and_then(|s| {
            let own = addressed(&s.text).filter(|a| !s.agent && a.to == t.with);
            Some(own?.text)
        });
        match said.and_then(|text| slash(&text, || self.kit_of(main))) {
            None => {}
            Some(Slash::Say(text)) => {
                if let Some(s) = t.said.last_mut() {
                    s.text = text;
                }
            }
            Some(Slash::Clear(text)) => {
                if let Ok(n) = self.notes_of(main) {
                    n.asked(id, "");
                }
                if text.is_empty() {
                    let done = "What you ask next here goes to a chat that knows nothing of this.";
                    return self.says_there(main, id, &t.with, done);
                }
                t.chat.clear();
                t.said = vec![Said {
                    text,
                    by: t.with.clone(),
                    ..Said::default()
                }];
            }
            Some(Slash::No(why)) => return self.says_there(main, id, &t.with, &why),
            Some(Slash::Do(_)) if t.chat.is_empty() => {
                return self.says_there(main, id, &t.with, "Nothing was asked here yet.");
            }
            Some(Slash::Do(_)) if self.questions.contains_key(&t.chat) => {
                let why = "It is still at work on your question. Try it again after that.";
                return self.says_there(main, id, &t.with, why);
            }
            Some(Slash::Do(w)) => wish = Some(w),
        }
        let first = t.chat.is_empty();
        let about = match t.root.as_str() {
            "" => self.folder_of_session(main).unwrap_or_default(),
            root => PathBuf::from(root),
        };
        let was_open = self.live.get(&t.chat).is_some_and(Live::open);
        let chat = match self.chat_for(main, &t, &about) {
            Ok(chat) => chat,
            Err(e) => {
                if let Ok(n) = self.notes_of(main) {
                    n.told(id, &t.with, format!("_{}_", e.message));
                }
                let _ = self.save_notes(main);
                return;
            }
        };
        self.write_said(&chat);
        if wish.is_some() {
            // It does it once it is open.
            if let Some(l) = self.live.get_mut(&chat) {
                l.told();
            }
        } else if let Some(l) = self.live.get_mut(&chat) {
            // It works elsewhere, so files go by their whole path.
            let mut t = t.clone();
            about.display().to_string().clone_into(&mut t.root);
            let where_it_is = first.then(|| pointers(&self.s.home, main, &l.env, &about));
            let text = question_message(&t, where_it_is.as_deref());
            l.give(0, Command::Prompt { text, queue: false });
            // It is let go of once it has answered.
            l.told();
        }
        if let Ok(n) = self.notes_of(main) {
            n.asked(id, &chat);
        }
        let _ = self.save_notes(main);
        let waits = wish.is_some() && was_open;
        self.questions.insert(
            chat.clone(),
            Question {
                main: main.to_owned(),
                id,
                kind: t.with,
                last: String::new(),
                wrong: String::new(),
                wish: wish.map(|w| (w, false)),
            },
        );
        if waits {
            self.begin_wish(&chat);
        }
    }

    /// The skills and kept messages of a session's folder.
    fn kit_of(&self, session: &str) -> Option<Kit> {
        let cwd = self.folder_of_session(session).ok()?;
        let c = Config::load(&self.env).ok()?;
        Some(Kit::gather(&c, &self.env, &cwd))
    }

    /// Answers a command in the thread of a comment.
    fn says_there(&mut self, main: &str, id: u64, by: &str, text: &str) {
        if let Ok(n) = self.notes_of(main) {
            n.told(id, by, format!("_{text}_"));
        }
        let _ = self.save_notes(main);
        self.tell_notes(main);
    }

    /// Tells the chat what a command wants of it.
    fn begin_wish(&mut self, chat: &str) {
        let Some(q) = self.questions.get_mut(chat) else {
            return;
        };
        let Some((w, begun @ false)) = &mut q.wish else {
            return;
        };
        *begun = true;
        let c = match w {
            Wish::Compact(focus) => Command::Compact {
                focus: focus.clone(),
                with: String::new(),
                label: String::new(),
                from: String::new(),
                to: String::new(),
                show: false,
            },
            Wish::Rewind => Command::Points,
            Wish::Model(id, effort) => Command::Model {
                id: id.clone(),
                effort: effort.clone(),
            },
        };
        if let Some(l) = self.live.get_mut(chat) {
            l.give(0, c);
        }
    }

    /// Takes in what comes of that.
    fn mind_wish(&mut self, chat: &str, e: &Event) {
        let Some(q) = self.questions.get(chat) else {
            return;
        };
        let Some((w, begun)) = &q.wish else { return };
        if !begun {
            if let Event::Ready { .. } = e {
                self.begin_wish(chat);
            }
            return;
        }
        let (main, id) = (q.main.clone(), q.id);
        // Where it goes on: here, elsewhere or, with nothing left, in a new one.
        let mut to = chat.to_owned();
        let done = match (w, e) {
            (
                Wish::Compact(_),
                Event::Pill { before, after, .. } | Event::Compacted { before, after, .. },
            ) => format!(
                "What was said here is a summary now: about {} tokens in place of {}.",
                count(*after),
                count(*before)
            ),
            (Wish::Rewind, Event::Points { list, .. }) => match &list[..] {
                [] | [_] => {
                    to.clear();
                    "The last question and its answer are taken back.".to_owned()
                }
                [.., last] => {
                    let c = Command::Rewind {
                        at: last.id.clone(),
                        talk: true,
                        files: false,
                        mine: false,
                    };
                    if let Some(l) = self.live.get_mut(chat) {
                        l.give(0, c);
                    }
                    return;
                }
            },
            (Wish::Rewind, Event::Moved { to: now, .. }) => {
                to.clone_from(now);
                "The last question and its answer are taken back.".to_owned()
            }
            (Wish::Model(..), Event::ModelChanged { id, effort, .. }) => {
                format!("{id} {effort}").trim_end().to_owned() + " answers here from now on."
            }
            (_, Event::Error { text, .. } | Event::Note { text }) => text.clone(),
            _ => return,
        };
        let Some(q) = self.questions.remove(chat) else {
            return;
        };
        if let Some(l) = self.live.get_mut(chat) {
            l.done();
        }
        if let Ok(n) = self.notes_of(&main) {
            n.asked(id, &to);
        }
        self.says_there(&main, id, &q.kind, &done);
    }

    /// The chat of a comment, opened again, or a new one.
    fn chat_for(&mut self, main: &str, t: &Thread, about: &Path) -> Result<String, RpcError> {
        if self.live.get(&t.chat).is_some_and(|l| l.open()) {
            return Ok(t.chat.clone());
        }
        let env = self.live.get(main).map(|l| l.env.clone());
        let env = env.unwrap_or_else(|| self.env.clone());
        if let Some(known) = load_session(&self.s.home, &t.chat).filter(|_| !t.chat.is_empty()) {
            // It was taken away if nothing was in it.
            let _ = std::fs::create_dir_all(&known.cwd);
            return self.launch(Start {
                env,
                cwd: known.cwd,
                resume: t.chat.clone(),
                ..Start::default()
            });
        }
        let about = folder_of(&about.display().to_string())?;
        let cwd = make_space(&self.s.home)
            .map_err(|e| RpcError::failed(format!("There can't be a folder for it: {e}.")))?;
        let saved = load_session(&self.s.home, main).unwrap_or_default();
        let text = t.said.last().map(|s| s.text.as_str()).unwrap_or_default();
        let live = self.live.get(main).and_then(crate::live::Live::permissions);
        self.launch(Start {
            env,
            cwd,
            like: (saved.model, saved.effort),
            // What asks first there does here as well.
            permissions: live.or(saved.permissions),
            mode: Some(AgentMode::Chat),
            maker: main.to_owned(),
            side: t.with.clone(),
            title: first_line(text, 60),
            brief: true,
            about,
            ..Start::default()
        })
    }

    /// Takes in what a chat says to a question, and has its own questions asked where the user is.
    pub(crate) fn mind_questions(&mut self, chat: &str, h: &Happened) {
        let Some(q) = self.questions.get_mut(chat) else {
            return;
        };
        if q.wish.is_some() {
            if h.agent.is_none() {
                self.mind_wish(chat, &h.event);
            }
            return;
        }
        let main = q.main.clone();
        match &h.event {
            Event::Permission { .. }
            | Event::Settled { .. }
            | Event::Question { .. }
            | Event::Answered { .. } => {
                let h = Happened {
                    agent: Some(format!("@{}", q.kind)),
                    event: h.event.clone(),
                };
                if let Some(l) = self.live.get_mut(&main) {
                    l.remember(&h);
                }
                self.publish(&main, &h);
            }
            _ if h.agent.is_some() => {}
            Event::Answer { text } => {
                q.last.clone_from(text);
                q.wrong.clear();
            }
            Event::Error { text, .. } => q.wrong.clone_from(text),
            Event::Idle { .. } => self.answered(chat),
            _ => {}
        }
    }

    /// The chat is done with its question, or gone.
    pub(crate) fn answered(&mut self, chat: &str) {
        let Some(q) = self.questions.remove(chat) else {
            return;
        };
        let text = match (q.wrong.trim(), q.last.trim()) {
            ("", "") => "_It ended without an answer. Reply to ask again._".to_owned(),
            ("", last) => last.to_owned(),
            (why, _) => format!("_This couldn't be answered: {why}_"),
        };
        if let Ok(n) = self.notes_of(&q.main) {
            n.told(q.id, &q.kind, text);
        }
        // They are still there while the server runs, and are written with the next change.
        let _ = self.save_notes(&q.main);
        self.tell_notes(&q.main);
    }

    /// The session that waits for this answer, where that isn't the one it was given to.
    pub(crate) fn asker(&self, session: &str, c: &Command) -> Option<String> {
        let (Command::Answer { id, .. } | Command::Reply { id, .. }) = c else {
            return None;
        };
        let by = self.asks.get(id).filter(|by| *by != session)?;
        let q = self.questions.get(by)?;
        (q.main == session).then(|| by.clone())
    }
}
