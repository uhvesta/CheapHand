//! What stands beside the conversation for as long as it is wanted: a second conversation, such as
//! a side chat, one that works out an intent, or a sub-agent's own.

use cheaphand_protocol::{AgentMode, Event, Happened, Permissions};
use cheaphand_view::{Body, CallState, Chat};

use crate::desk::Talk;

/// What the second conversation is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// A chat that the main one learns nothing of.
    Side,
    /// A chat that works out what is wanted.
    Intent,
    /// The sub-agent that this call started.
    Agent(String),
}

pub struct Beside {
    pub what: What,
    pub id: u64,
    pub chat: Chat,
    /// The intent as it stands there, and which one the box was last filled with.
    pub intent: String,
    pub refill: u64,
}

/// What is wanted of a session, as its owner put it down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Intent {
    pub text: String,
    /// It is put back after the conversation is compacted, and given to new child sessions. One
    /// that isn't pinned still holds: it stays where it stands in the conversation.
    pub pinned: bool,
    /// Whether it shows whole.
    pub open: bool,
}

impl Intent {
    /// What it comes to on one line.
    pub fn line(&self) -> String {
        let line = self.text.lines().find(|l| !l.trim().is_empty());
        let line = line.unwrap_or_default().trim_start_matches(['#', ' ']);
        cheaphand_text::first_line(line.strip_prefix("What: ").unwrap_or(line), 200)
    }

    /// About how many tokens it takes.
    pub fn tokens(&self) -> u64 {
        self.text.len().div_ceil(4) as u64
    }
}

/// The remote pull request that a session is about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pulled {
    /// `owner/repo#12`.
    pub name: String,
    pub title: String,
    /// Commits that came since its checkout was made.
    pub newer: usize,
}

/// A sub-agent of a conversation: the call that started it, its task, and how it stands.
pub struct Agent<'a> {
    pub call: &'a str,
    pub task: &'a str,
    pub state: CallState,
}

/// The sub-agents of a conversation, in the order in which they were started.
pub fn agents(c: &Chat) -> impl Iterator<Item = Agent<'_>> {
    c.entries.iter().filter_map(|e| match &e.body {
        Body::Call(c) if c.is_agent() => Some(Agent {
            call: &c.id,
            task: &c.args,
            state: c.state,
        }),
        _ => None,
    })
}

impl Talk {
    /// Gives a sub-agent's conversation what came of that sub-agent.
    pub(crate) fn pass_on(&mut self, session: &str, h: &Happened) {
        let Some(b) = &mut self.beside else { return };
        if session != self.chat.session {
            return b.chat.happened(session, h.clone());
        }
        let What::Agent(call) = &b.what else { return };
        let own = b.chat.session.clone();
        if h.agent.as_deref() == Some(call) {
            b.chat.happened(&own, h.event.clone().into());
        } else if let (None, Event::ToolEnd { id, output, .. }) = (&h.agent, &h.event)
            && id == call
        {
            let text = output.clone();
            b.chat.happened(&own, Event::Answer { text }.into());
            b.chat.happened(&own, Event::Idle { aborted: false }.into());
        }
    }

    /// Starts a sub-agent's conversation with its task.
    pub(crate) fn begin_agent(&mut self) {
        let Some(b) = &mut self.beside else { return };
        let What::Agent(call) = &b.what else { return };
        let Some(a) = agents(&self.chat).find(|a| a.call == call) else {
            return;
        };
        let own = format!("{}/{call}", self.chat.session);
        b.chat.session.clone_from(&own);
        let ready = Event::Ready {
            model: self.chat.model.clone(),
            effort: self.chat.effort.clone(),
            cwd: self.chat.cwd.clone(),
            resumed: false,
            mode: AgentMode::Chat,
            permissions: Permissions::Ask,
        };
        let text = a.task.to_owned();
        let over = !matches!(a.state, CallState::Running | CallState::Asking);
        for e in [ready, Event::User { text }] {
            b.chat.happened(&own, e.into());
        }
        if !over {
            b.chat.happened(&own, Event::Busy.into());
        }
    }
}
