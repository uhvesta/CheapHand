//! The conversations of the sub-agents, each of which can be opened while it works and afterwards.

use cheaphand_protocol::{Event, Happened};
use cheaphand_view::{Chat, Effect, of_agent};

use crate::screen::Screen;
use crate::theme::Theme;

struct Agent {
    /// The session it works in, which is the one in view or that of a chat beside it.
    of: String,
    /// The call that started it, and the one that started the sub-agent whose call that is.
    call: String,
    above: Option<String>,
    screen: Screen,
}

#[derive(Default)]
pub(crate) struct Agents {
    all: Vec<Agent>,
    /// Those that are open, by their calls: each was opened from the one before.
    open: Vec<String>,
    /// The first was opened from the list of what is at work, which comes back after it.
    listed: bool,
}

impl Agents {
    fn at(&self, call: &str) -> Option<usize> {
        self.all.iter().position(|a| a.call == call)
    }

    /// The one in view.
    pub fn front(&mut self) -> Option<&mut Screen> {
        let at = self.at(self.open.last()?)?;
        Some(&mut self.all[at].screen)
    }

    pub fn is_open(&self) -> bool {
        self.open.last().is_some_and(|c| self.at(c).is_some())
    }

    pub fn is_moving(&self) -> bool {
        let at = self.open.last().and_then(|c| self.at(c));
        at.is_some_and(|at| self.all[at].screen.chat.busy)
    }

    pub fn screens(&mut self) -> impl Iterator<Item = &mut Screen> {
        self.all.iter_mut().map(|a| &mut a.screen)
    }

    /// Shows the sub-agent `call`. `false` where nothing is known of what it did.
    pub fn show(&mut self, call: &str, listed: bool) -> bool {
        if !self
            .at(call)
            .is_some_and(|at| self.all[at].screen.chat.has_talk())
        {
            return false;
        }
        if self.open.is_empty() {
            self.listed = listed;
        }
        self.open.retain(|c| c != call);
        self.open.push(call.to_owned());
        true
    }

    /// Goes back from the one in view. Answers with its call if the list of what is at work is
    /// where it was opened from.
    pub fn back(&mut self) -> Option<String> {
        let call = self.open.pop()?;
        (self.open.is_empty() && self.listed).then_some(call)
    }

    pub fn close(&mut self) {
        self.open.clear();
    }

    /// All of it is told again, since the connection is another one.
    pub fn renew(&mut self) {
        self.all.clear();
    }

    /// Lets go of those whose session isn't in view any more.
    pub fn keep(&mut self, sessions: &[&str]) {
        let n = self.all.len();
        self.all.retain(|a| sessions.contains(&a.of.as_str()));
        if self.all.len() < n && !self.is_open() {
            self.close();
        }
    }

    /// Gives each what it did. `main` is the session in view.
    pub fn happened(&mut self, main: &Chat, theme: Theme, session: &str, h: &Happened) {
        let mut to = h.agent.clone();
        let mut from: Option<String> = None;
        while let Some(call) = to.take() {
            let Some(at) = self.at(&call) else { break };
            let a = &mut self.all[at];
            let agent = from.as_ref().and(h.agent.clone());
            a.screen.chat.agent_did_so(agent, h.event.clone());
            to.clone_from(&a.above);
            from = Some(call);
        }
        match &h.event {
            Event::ToolStart { id, tool, .. } if tool == "agent" && self.at(id).is_none() => {
                let chat = main.conversation_of(session, id);
                self.all.push(Agent {
                    of: session.to_owned(),
                    call: id.clone(),
                    above: h.agent.clone(),
                    screen: Screen::new(chat, theme),
                });
            }
            Event::ToolEnd { id, ok: false, .. } => {
                if let Some(at) = self.at(id)
                    && self.all[at].screen.chat.busy
                {
                    let chat = &mut self.all[at].screen.chat;
                    chat.agent_did_so(None, Event::Idle { aborted: true });
                }
            }
            e @ Event::Agent { call, .. } => {
                if let Some(at) = self.at(call) {
                    self.all[at].screen.chat.is_agent(e);
                }
            }
            // That one is a session, which goes its own way.
            Event::Child {
                call,
                handed: false,
                ..
            } => self.all.retain(|a| a.call != *call),
            _ => {}
        }
    }

    /// What is left to do for the program around this.
    pub fn effects(&mut self) -> Vec<Effect> {
        let mut out = Vec::new();
        for a in &mut self.all {
            let all = a.screen.effects().into_iter();
            if self.open.contains(&a.call) {
                out.extend(all.filter_map(|e| of_agent(&a.of, &a.call, e)));
            }
        }
        out
    }
}
