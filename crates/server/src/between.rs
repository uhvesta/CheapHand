//! What an agent wants of another session, because its user asked for it. Nothing else passes between
//! sessions.

use std::fs;
use std::io::Write as _;

use cheaphand_core::{
    Errand, Start, Word, conversation_path, load_session, now_ms, save_about, told_in, write_whole,
};
use cheaphand_protocol::{About, AgentMode, Event, Happened, RpcError, Verdict};

use crate::folder::Here;
use crate::hub::Hub;
use crate::live::Live;

/// How much of the end of a conversation an agent gets that reads it.
const END: usize = 3000;

/// How long ago something was, for a model.
fn ago(used: u64) -> String {
    match now_ms().saturating_sub(used) / 60_000 {
        0 => "just now".to_owned(),
        m @ 1..60 => format!("{m} minutes ago"),
        m @ 60..2880 => format!("{} hours ago", m / 60),
        m => format!("{} days ago", m / 1440),
    }
}

/// The end of a conversation, from the beginning of what somebody said.
fn end_of(text: &str) -> &str {
    if text.len() <= END {
        return text;
    }
    let from = text.ceil_char_boundary(text.len() - END);
    let end = &text[from..];
    end.find("\n\n").map_or(end, |at| &end[at + 2..])
}

impl Hub {
    pub(crate) fn here(&self, id: &str, l: &Live) -> Here {
        Here {
            id: id.to_owned(),
            working: l.working(),
            asks: self.asks.values().any(|s| s == id || self.is_beside(s, id)),
            failed: l.wrong && !l.working(),
        }
    }

    /// Keeps in mind who asks what, and writes the conversation down where others can read it.
    pub(crate) fn mind(&mut self, session: &str, h: &Happened) {
        match &h.event {
            Event::Permission { id, .. } | Event::Question { id, .. } => {
                self.asks.insert(id.clone(), session.to_owned());
            }
            Event::Settled { id, .. } | Event::Answered { id, .. } => {
                self.asks.remove(id);
            }
            Event::Idle { .. } if h.agent.is_none() => {
                self.asks.retain(|_, s| s != session);
                self.write_down(session);
            }
            Event::Intent { draft, .. } if h.agent.is_none() && !draft.is_empty() => {
                self.pass_draft(session, draft);
            }
            _ => {}
        }
    }

    fn write_down(&mut self, session: &str) {
        let Some(l) = self.live.get_mut(session) else {
            return;
        };
        let (new, log) = l.unwritten();
        let text = told_in(log);
        let at = conversation_path(&self.s.home, session);
        // Without it others can't read this session, and nothing else is lost.
        let _ = if new {
            write_whole(&at, &text)
        } else {
            let file = fs::File::options().append(true).open(at);
            file.and_then(|mut f| f.write_all(text.as_bytes()))
        };
    }

    /// Does what the agent of session `by` wants of another one.
    pub(crate) fn reach(&mut self, by: &str, e: Errand) {
        let call = e.call.clone();
        if let Some(c) = e.todo {
            let done = self.todo_call(by, c);
            let ok = done.is_ok();
            let w = Word::Back {
                call,
                text: done.unwrap_or_else(|e| e.message),
                ok,
                new: None,
            };
            return self.tell(by, w);
        }
        if !e.to.is_empty() && self.live.get(&e.to).is_some_and(|l| !l.open()) {
            // It still writes its files.
            return self.held.push((by.to_owned(), e));
        }
        let done = match (e.to.is_empty(), e.text.trim().is_empty()) {
            (true, _) => self.begin(by, e),
            (_, true) => self.read(&e.to).map(|t| (t, None)),
            _ => self.pass_on(by, e).map(|t| (t, None)),
        };
        let ok = done.is_ok();
        let (text, new) = done.unwrap_or_else(|e| (e.message, None));
        let w = Word::Back {
            call,
            text,
            ok,
            new,
        };
        self.tell(by, w);
    }

    fn tell(&self, session: &str, w: Word) {
        if let Some(l) = self.live.get(session) {
            let _ = l.words.send(w);
        }
    }

    fn title_of(&self, id: &str) -> String {
        let live = self.live.get(id).map(Live::title);
        let title = live.filter(|t| !t.is_empty());
        title
            .or_else(|| load_session(&self.s.home, id).map(|s| s.title))
            .unwrap_or_default()
    }

    /// Starts a session, which stands under the one that asked for it and has nothing else to do
    /// with it.
    fn begin(
        &mut self,
        by: &str,
        e: Errand,
    ) -> Result<(String, Option<(String, String)>), RpcError> {
        let Some(l) = self.live.get(by) else {
            return Err(RpcError::failed("The session is closing."));
        };
        let (env, cwd) = (l.env.clone(), l.cwd.clone());
        let rules = |v: Verdict| {
            let fits = e.rules.iter().filter(move |r| r.verdict == v);
            fits.map(|r| r.rule.clone()).collect::<Vec<_>>()
        };
        // A named agent may bring a model of its own.
        let own = |t: &str| if e.agent.is_empty() { t } else { "" }.to_owned();
        let id = self.launch(Start {
            env,
            cwd: cwd.into(),
            like: (own(&e.model), own(&e.effort)),
            mode: Some(match e.mode {
                AgentMode::Plan => AgentMode::Plan,
                _ => AgentMode::Chat,
            }),
            at_most: Some(e.permissions),
            ask: rules(Verdict::Ask),
            deny: rules(Verdict::Deny),
            agent: e.agent.clone(),
            sessions: true,
            maker: by.to_owned(),
            ..Start::default()
        })?;
        let about = About {
            parent: by.to_owned(),
            ..About::default()
        };
        save_about(&self.s.home, &id, &about)
            .map_err(|e| RpcError::failed(format!("Its place can't be written down: {e}.")))?;
        let title = cheaphand_core::text::first_line(&e.text, 60);
        self.say_to(&id, by, e.text);
        let text = format!(
            "Started the session \"{title}\" ({id}). It works by itself, and its answers don't come back here."
        );
        Ok((text, Some((id, title))))
    }

    /// Gives a session a message, and opens it for that if it is closed.
    fn pass_on(&mut self, by: &str, e: Errand) -> Result<String, RpcError> {
        if !self.live.contains_key(&e.to) {
            let known = load_session(&self.s.home, &e.to);
            let known = known.ok_or_else(|| RpcError::failed("That session is gone."))?;
            let env = self.live.get(by).map(|l| l.env.clone());
            self.launch(Start {
                env: env.unwrap_or_default(),
                cwd: known.cwd,
                resume: e.to.clone(),
                sessions: true,
                ..Start::default()
            })?;
        }
        let title = self.title_of(&e.to);
        self.say_to(&e.to, by, e.text);
        Ok(format!(
            "Told the session \"{title}\" ({}). Its answer doesn't come back here.",
            e.to
        ))
    }

    fn say_to(&mut self, to: &str, by: &str, text: String) {
        let title = self.title_of(by);
        if let Some(l) = self.live.get_mut(to) {
            // It has something to do, so it isn't let go of before it gets to it.
            l.told();
        }
        let told = Word::Told {
            session: by.to_owned(),
            title,
            text,
        };
        self.tell(to, told);
    }

    /// The end of what was said in a session, and where to read all of it.
    fn read(&mut self, id: &str) -> Result<String, RpcError> {
        let known = load_session(&self.s.home, id);
        let known = known.ok_or_else(|| RpcError::failed("That session is gone."))?;
        let state = match self.live.get(id).map(|l| self.here(id, l)) {
            Some(h) if h.asks => "waits for the user".to_owned(),
            Some(h) if h.working => "at work".to_owned(),
            _ => format!("last used {}", ago(known.used)),
        };
        self.write_down(id);
        let at = conversation_path(&self.s.home, id);
        let title = self.title_of(id);
        let head = format!(
            "Session \"{title}\" ({id}), {state}, in {}",
            known.cwd.display()
        );
        let Ok(text) = fs::read_to_string(&at) else {
            return Err(RpcError::failed(format!(
                "{head}. What was said there can only be read once it has been opened again."
            )));
        };
        let end = end_of(&text);
        let whole = if end.len() < text.len() {
            format!("This is the end; all of it is in {}", at.display())
        } else {
            format!("Its file: {}", at.display())
        };
        Ok(format!("{head}. {whole}\n\n{}", end.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_begins_where_something_begins() {
        assert_eq!(end_of("short"), "short");
        let long = format!("{}\n\n## You\n\nü{}", "x".repeat(END), "y".repeat(END - 20));
        assert!(
            end_of(&long).starts_with("## You\n\nü"),
            "{}",
            end_of(&long)
        );
        let one = "ü".repeat(END);
        assert_eq!(end_of(&one).chars().count(), END / 2);
    }
}
