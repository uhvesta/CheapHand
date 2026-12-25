//! An open session, and what happened in it, for clients that join later.

use std::collections::BTreeMap;

use cheaphand_core::{Env, Family, Word};
use cheaphand_protocol::{Command, Event, Happened, Permissions};
use tokio::sync::mpsc;

/// How much of a running command's output is kept.
const MOST_OUTPUT: usize = 256 << 10;

/// How far back the last word of a sub-agent is looked for.
const NEAR: usize = 64;

pub(crate) struct Live {
    pub cwd: String,
    /// Without it the session ends.
    pub commands: Option<mpsc::UnboundedSender<Command>>,
    log: Vec<Happened>,
    /// The last word on what holds until it changes.
    state: BTreeMap<&'static str, Happened>,
    busy: bool,
    tasks: bool,
    /// The user's own commands that run.
    own: Vec<String>,
    /// The sessions that wait for what this one does, each with its call.
    pub errands: Vec<Errand>,
    /// What it hears from other sessions.
    pub words: mpsc::UnboundedSender<Word>,
    /// Its environment, and its share of the places for agents.
    pub env: Env,
    pub family: Family,
    pub permissions: Permissions,
    /// The last answer, and what went wrong since the last message.
    pub answer: String,
    pub wrong: String,
}

/// Something that a session does for the one above.
pub(crate) struct Errand {
    pub to: String,
    pub call: String,
    /// It has the message. Before that an end is that of an earlier turn.
    pub heard: bool,
}

/// The name of an event that only matters until the next of its kind.
fn state_of(e: &Event) -> Option<&'static str> {
    Some(match e {
        Event::Usage { .. } => "usage",
        Event::Mode { .. } => "mode",
        Event::Queue { .. } => "queue",
        Event::Schedules { .. } => "schedules",
        Event::Tasks { .. } => "tasks",
        Event::Goal { .. } => "goal",
        Event::Title { .. } => "title",
        _ => return None,
    })
}

/// Whether it was only an answer to whoever asked for it.
fn momentary(e: &Event) -> bool {
    matches!(
        e,
        Event::Models { .. }
            | Event::Device { .. }
            | Event::Points { .. }
            | Event::Plan { .. }
            | Event::Diff { .. }
            | Event::Moved { .. }
            | Event::Rules { .. }
            | Event::Mcp { .. }
            | Event::Context { .. }
            | Event::Aside { .. }
    )
}

impl Live {
    pub fn new(
        cwd: String,
        commands: mpsc::UnboundedSender<Command>,
        words: mpsc::UnboundedSender<Word>,
        env: Env,
        family: Family,
    ) -> Self {
        Self {
            cwd,
            words,
            env,
            family,
            errands: Vec::new(),
            permissions: Permissions::default(),
            answer: String::new(),
            wrong: String::new(),
            commands: Some(commands),
            log: Vec::new(),
            state: BTreeMap::new(),
            busy: false,
            tasks: false,
            own: Vec::new(),
        }
    }

    /// Whether the model or a command is at work.
    pub fn working(&self) -> bool {
        self.busy || self.tasks || !self.own.is_empty() || !self.errands.is_empty()
    }

    /// Whether it still takes commands.
    pub fn open(&self) -> bool {
        self.commands.is_some()
    }

    /// What a client that joins has to hear.
    pub fn replay(&self) -> impl Iterator<Item = &Happened> {
        self.log.iter().chain(self.state.values())
    }

    pub fn log(&self) -> &[Happened] {
        &self.log
    }

    pub fn title(&self) -> String {
        match self.state.get("title") {
            Some(Happened {
                event: Event::Title { text },
                ..
            }) => text.clone(),
            _ => String::new(),
        }
    }

    /// Takes in what happened. Pieces grow together, and a whole replaces its pieces.
    pub fn remember(&mut self, h: &Happened) {
        let main = h.agent.is_none();
        match &h.event {
            Event::Busy if main => self.busy = true,
            Event::Idle { .. } if main => self.busy = false,
            Event::Ready { permissions, .. } | Event::Mode { permissions, .. } if main => {
                self.permissions = *permissions;
            }
            Event::User { .. } | Event::Told { .. } if main => self.wrong.clear(),
            Event::Answer { text } if main => self.answer.clone_from(text),
            Event::Error { text } if main => self.wrong.clone_from(text),
            Event::Tasks { list } if main => self.tasks = !list.is_empty(),
            Event::ToolStart { id, tool, .. } if tool == "!" => self.own.push(id.clone()),
            Event::ToolEnd { id, .. } => self.own.retain(|o| o != id),
            _ => {}
        }
        if momentary(&h.event) {
            return;
        }
        if main && let Some(name) = state_of(&h.event) {
            self.state.insert(name, h.clone());
            return;
        }
        // Several may write at the same time.
        let near = self.log.iter_mut().rev().take(NEAR);
        if let Some(last) = { near }.find(|l| l.agent == h.agent) {
            match (&mut last.event, &h.event) {
                (Event::Delta { text: had }, Event::Delta { text })
                | (Event::Thinking { text: had }, Event::Thinking { text }) => {
                    had.push_str(text);
                    return;
                }
                (Event::ToolOutput { id: a, text: had }, Event::ToolOutput { id: b, text })
                    if a == b =>
                {
                    had.push_str(text);
                    // It comes whole with its command's end. Until then its latest part is enough.
                    if had.len() > MOST_OUTPUT {
                        let from = had.ceil_char_boundary(had.len() - MOST_OUTPUT / 2);
                        had.drain(..from);
                    }
                    return;
                }
                (Event::Delta { .. }, Event::Answer { .. }) => {
                    *last = h.clone();
                    return;
                }
                (Event::ToolOutput { id: a, .. }, Event::ToolEnd { id: b, .. }) if a == b => {
                    *last = h.clone();
                    return;
                }
                _ => {}
            }
        }
        // A sub-agent's output comes whole with its command's end too.
        if !main && matches!(h.event, Event::ToolOutput { .. }) {
            return;
        }
        self.log.push(h.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live(events: impl IntoIterator<Item = Event>) -> Live {
        let mut l = Live::new(
            "/w".into(),
            mpsc::unbounded_channel().0,
            mpsc::unbounded_channel().0,
            Env::default(),
            Family::default(),
        );
        events.into_iter().for_each(|e| l.remember(&e.into()));
        l
    }

    #[test]
    fn pieces_grow_together_and_a_whole_replaces_them() {
        let d = |t: &str| Event::Delta { text: t.into() };
        let out = |t: &str| Event::ToolOutput {
            id: "1".into(),
            text: t.into(),
        };
        let end = Event::ToolEnd {
            id: "1".into(),
            ok: true,
            output: "ab".into(),
            ms: 1,
        };
        let l = live([d("a"), d("b")]);
        assert_eq!(l.log(), [d("ab").into()]);
        let answer = Event::Answer { text: "abc".into() };
        let l = live([
            d("a"),
            d("b"),
            answer.clone(),
            out("a"),
            out("b"),
            end.clone(),
            d("x"),
        ]);
        assert_eq!(l.log(), [answer.into(), end.into(), d("x").into()]);
    }

    #[test]
    fn a_state_is_told_once_and_last() {
        let title = |t: &str| Event::Title { text: t.into() };
        let l = live([
            title("a"),
            Event::Busy,
            title("b"),
            Event::Tasks { list: vec![] },
        ]);
        assert_eq!(l.title(), "b");
        assert_eq!(
            l.replay()
                .filter(|h| matches!(h.event, Event::Title { .. }))
                .count(),
            1
        );
        assert!(l.working());
        assert!(!live([Event::Busy, Event::Idle { aborted: false }]).working());
    }

    #[test]
    fn output_that_goes_on_and_on_keeps_its_end() {
        let piece = "é".repeat(50_000);
        let l = live((0..20).map(|_| Event::ToolOutput {
            id: "1".into(),
            text: piece.clone(),
        }));
        let Event::ToolOutput { text, .. } = &l.log()[0].event else {
            panic!()
        };
        assert!(text.len() <= MOST_OUTPUT + piece.len() && text.len() > MOST_OUTPUT / 2);
    }
}
