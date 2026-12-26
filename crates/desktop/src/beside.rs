//! What stands beside the conversation for as long as it is wanted: a second conversation, such as
//! a side chat, one that works out an intent, or a sub-agent's own.

use cheaphand_protocol::{
    AgentMode, Command, Event, Happened, IntentState, IntentTo, OpenSession, Permissions,
};
use cheaphand_view::{Ask, Chat, Effect as Wish, Side};

use crate::desk::{Put, Talk};

/// What the second conversation is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum What {
    /// A chat that the main one learns nothing of.
    Side,
    /// A chat that works out what is wanted.
    Intent,
    /// A chat of another kind, by its name.
    Kind(Side),
    /// The sub-agent that this call started.
    Agent(String),
}

impl From<Side> for What {
    fn from(s: Side) -> Self {
        match s {
            Side::Chat => Self::Side,
            Side::Intent => Self::Intent,
            s @ Side::Kind(_) => Self::Kind(s),
        }
    }
}

impl What {
    /// The kind of chat that it is, unless it is a sub-agent.
    pub fn side(&self) -> Option<Side> {
        Some(match self {
            Self::Side => Side::Chat,
            Self::Intent => Side::Intent,
            Self::Kind(s) => *s,
            Self::Agent(_) => return None,
        })
    }
}

pub struct Beside {
    pub what: What,
    pub id: u64,
    pub chat: Chat,
    /// The session that it is beside.
    pub main: String,
    /// The intent as it stands in the box, how the session had it when it came there, and which
    /// one the box was last filled with.
    pub intent: String,
    had: String,
    /// Its owner writes in the box, which stays for as long, also with nothing in it.
    pub by_hand: bool,
    /// The last one that the session told of.
    seen: String,
    pub refill: u64,
    /// The session whose draft is in the box.
    pub(crate) drafts: String,
    /// The same as for the box of the session.
    pub put: Option<Put>,
    pub puts: u64,
}

impl Beside {
    /// What is to be put into the message box waits here for the window.
    fn takes(&mut self, w: Wish) -> Option<Wish> {
        let Wish::Put { at, text } = w else {
            return Some(w);
        };
        self.put = Some(Put { at, text });
        self.puts += 1;
        None
    }

    pub fn new(what: What, id: u64, chat: Chat, main: &str) -> Self {
        Self {
            main: main.to_owned(),
            what,
            id,
            chat,
            intent: String::new(),
            had: String::new(),
            by_hand: false,
            seen: String::new(),
            refill: 0,
            drafts: String::new(),
            put: None,
            puts: 0,
        }
    }

    /// Whether a list of it is in view. A sub-agent takes no commands, so what completes them shows
    /// nowhere there.
    pub fn picks(&self) -> bool {
        let agent = matches!(self.what, What::Agent(_));
        let m = self.chat.menu.as_ref();
        m.is_some_and(|m| !agent || !m.typed)
    }

    /// The session has it as it is in the box, or will in a moment.
    pub(crate) fn has_it(&mut self) {
        self.had.clone_from(&self.intent);
    }

    /// Whether its owner wrote in the intent, and the session doesn't have that yet.
    fn written(&self) -> bool {
        self.what == What::Intent && self.intent.trim() != self.had.trim()
    }
}

/// A sub-agent, with all that it did, which can be opened while it works and afterwards.
pub struct Kid {
    /// The session it works in: this one, or that of a chat beside it.
    pub of: String,
    /// The call that started it, and the one that started the sub-agent whose call that is.
    pub call: String,
    pub above: Option<String>,
    pub task: String,
    pub id: u64,
    /// Not there while it is open, since it is the open one then.
    chat: Option<Box<Chat>>,
}

/// How a sub-agent stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stands {
    Asks,
    Works,
    Done,
}

impl Talk {
    /// How many comments a press of Send takes along.
    pub fn unsent(&self) -> usize {
        let waits =
            |t: &&cheaphand_protocol::Thread| t.stands == cheaphand_protocol::Stands::Unsent;
        self.chat.notes.iter().filter(waits).count()
    }

    pub fn kid(&self, call: &str) -> Option<&Kid> {
        self.kids.iter().find(|k| k.call == call)
    }

    /// The conversation of a sub-agent.
    pub fn chat_of<'a>(&'a self, k: &'a Kid) -> Option<&'a Chat> {
        let open = || self.beside.as_ref().map(|b| &b.chat);
        k.chat.as_deref().or_else(open)
    }

    pub fn stands(&self, k: &Kid) -> Stands {
        match self.chat_of(k) {
            Some(c) if self.asks(&k.call) || !c.questions.is_empty() => Stands::Asks,
            Some(c) if c.busy => Stands::Works,
            _ => Stands::Done,
        }
    }

    /// Whether a sub-agent, or one under it, asks something.
    fn asks(&self, call: &str) -> bool {
        let mut under = vec![call];
        let mut at = 0;
        while let Some(c) = under.get(at).copied() {
            under.extend(self.beneath(Some(c)).map(|k| k.call.as_str()));
            at += 1;
        }
        let chats = self.beside.iter().chain(&self.kept).map(|b| &b.chat);
        let asking = chats.chain([&self.chat]).flat_map(|c| &c.questions);
        let asking = asking.filter_map(|q| q.agent.as_deref());
        asking.into_iter().any(|a| under.contains(&a))
    }

    /// Those that a sub-agent started, or the conversation itself.
    pub fn beneath<'a>(&'a self, above: Option<&'a str>) -> impl Iterator<Item = &'a Kid> {
        self.kids
            .iter()
            .filter(move |k| k.above.as_deref() == above)
            .filter(move |k| above.is_some() || k.of == self.chat.session)
    }

    /// Those that were started by the same one as this.
    pub fn beside_it<'a>(&'a self, k: &'a Kid) -> impl Iterator<Item = &'a Kid> {
        self.kids
            .iter()
            .filter(move |o| o.above == k.above && o.of == k.of)
    }

    /// Where a sub-agent was opened from, if that isn't the session itself.
    pub fn up_from(&self, call: &str) -> Option<What> {
        let k = self.kid(call)?;
        if let Some(a) = &k.above {
            return Some(What::Agent(a.clone()));
        }
        { self.kept.iter() }
            .find(|b| b.chat.session == k.of)
            .map(|b| b.what.clone())
    }

    /// All sub-agents, each followed by its own, with how far down it is.
    pub fn family(&self) -> Vec<(usize, &Kid)> {
        fn add<'a>(
            t: &'a Talk,
            above: Option<&'a str>,
            depth: usize,
            out: &mut Vec<(usize, &'a Kid)>,
        ) {
            for k in t.beneath(above) {
                out.push((depth, k));
                add(t, Some(&k.call), depth + 1, out);
            }
        }
        let mut out = Vec::new();
        add(self, None, 0, &mut out);
        out
    }

    /// The sub-agent before or after the one that is open, among those of whoever started it.
    pub fn next_to(&self, call: &str, back: bool) -> Option<&Kid> {
        let k = self.kid(call)?;
        let all: Vec<_> = self.beside_it(k).collect();
        let at = all.iter().position(|o| o.call == call)?;
        let to = (at + if back { all.len() - 1 } else { 1 }) % all.len();
        all.get(to).copied()
    }

    /// Whether there is an intent that isn't pinned.
    pub fn intent_waits(&self) -> bool {
        let i = &self.chat.intent;
        let begun = |b: &Beside| b.chat.has_talk() && b.seen.is_empty();
        let begun = i.state == IntentState::None && { self.kept.iter() }
            .any(|b| b.what == What::Intent && begun(b));
        !i.holds() && (begun || !i.draft.is_empty())
    }

    /// Shows an intent that the session has anew, unless its owner is writing in the one there is.
    pub(crate) fn mind_intent(&mut self) {
        let now = self.chat.intent.latest();
        for b in self.beside.iter_mut().chain(&mut self.kept) {
            if b.what != What::Intent || b.seen == now {
                continue;
            }
            now.clone_into(&mut b.seen);
            if b.intent.trim() != now.trim() {
                if b.written() {
                    b.chat.note("You were writing in the intent, so yours stays. The other one is in the answer.");
                } else {
                    now.clone_into(&mut b.intent);
                    b.refill += 1;
                }
            }
            now.clone_into(&mut b.had);
        }
    }

    /// Gives the session what was written into the box, so that nothing of it is lost and the chat
    /// goes on from it.
    pub(crate) fn keep_intent(&mut self) {
        let Some(b) = self.beside.as_mut().filter(|b| b.written()) else {
            return;
        };
        b.had = b.intent.trim().to_owned();
        let text = b.had.clone();
        self.chat.tell(Command::Intent {
            to: IntentTo::Draft,
            text,
        });
    }

    /// The chats beside it, which have sessions of their own.
    pub(crate) fn sides(&mut self) -> impl Iterator<Item = &mut Beside> {
        { self.beside.iter_mut().chain(&mut self.kept) }
            .filter(|b| !matches!(b.what, What::Agent(_)))
    }

    /// Those whose session went on as a copy have nothing to do with this one any more.
    pub(crate) fn mind_sides(&mut self) {
        let main = &self.chat.session;
        if main.is_empty() {
            return;
        }
        for b in self.beside.iter_mut().chain(&mut self.kept) {
            if b.main.is_empty() {
                b.main.clone_from(main);
            }
        }
        self.kept.retain(|b| b.main == *main);
        let gone = |b: &Beside| !matches!(b.what, What::Agent(_)) && b.main != *main;
        if self.beside.as_ref().is_some_and(gone) {
            self.beside = None;
        }
    }

    /// Opens a sub-agent, or the chat that was there before.
    pub(crate) fn open_beside(&mut self, what: What, fresh: Option<Beside>) {
        self.close_beside();
        let kept = match &what {
            What::Side | What::Intent | What::Kind(_) => {
                let at = self.kept.iter().position(|b| b.what == what);
                at.map(|at| self.kept.remove(at))
            }
            What::Agent(call) => {
                let k = self.kids.iter_mut().find(|k| k.call == *call);
                let Some((id, chat)) = k.and_then(|k| Some((k.id, k.chat.take()?))) else {
                    return;
                };
                let main = &self.chat.session;
                Some(Beside::new(what.clone(), id, *chat, main))
            }
        };
        let Some(mut b) = kept.or(fresh) else { return };
        b.what = what;
        b.refill += 1;
        self.beside = Some(b);
    }

    /// What the chat beside this one wants done. What is said to a sub-agent goes through the
    /// session that it works for.
    pub(crate) fn wishes_beside(&mut self) -> Vec<(u64, Wish)> {
        let mut out = Vec::new();
        for b in self.sides() {
            for w in b.chat.effects() {
                // A chat beside a session doesn't end it.
                if matches!(w, Wish::Draft(_)) {
                    b.refill += 1;
                }
                out.extend(b.takes(w).map(|w| (b.id, w)));
            }
        }
        let of_agent = self.wishes_of_agent();
        if let Some(b) = &mut self.beside {
            let id = b.id;
            let of_agent = of_agent.into_iter().filter_map(|w| b.takes(w));
            out.extend(of_agent.map(|w| (id, w)));
        }
        out
    }

    fn wishes_of_agent(&mut self) -> Vec<Wish> {
        for k in &mut self.kids {
            if let Some(c) = &mut k.chat {
                c.effects();
            }
        }
        let Some(b) = &mut self.beside else {
            return Vec::new();
        };
        let What::Agent(call) = &b.what else {
            return Vec::new();
        };
        let all = b.chat.effects();
        let of = self.kids.iter().find(|k| k.call == *call).map(|k| &k.of);
        let session = of.unwrap_or(&self.chat.session);
        let ask = |command| {
            let session = session.clone();
            Some(Wish::Ask(Ask::Command { session, command }))
        };
        let agent = || call.clone();
        let pass = |w: Wish| match w {
            Wish::Ask(Ask::Command { command, .. }) => match command {
                Command::Prompt { text, .. } => ask(Command::Say {
                    agent: agent(),
                    text,
                }),
                Command::Abort => ask(Command::Halt { agent: agent() }),
                // The session knows the question by its id, whoever asks it.
                c @ (Command::Answer { .. } | Command::Reply { .. }) => ask(c),
                _ => None,
            },
            Wish::Ask(_) | Wish::Leave(_) | Wish::Notify(_) | Wish::Beside(_) => None,
            w => Some(w),
        };
        all.into_iter().filter_map(pass).collect()
    }

    /// Puts what is open away, to go on with it later.
    pub(crate) fn close_beside(&mut self) {
        self.keep_intent();
        let Some(mut b) = self.beside.take() else {
            return;
        };
        b.by_hand = false;
        match &b.what {
            What::Side | What::Intent | What::Kind(_) => self.kept.push(b),
            What::Agent(call) => {
                if let Some(k) = self.kids.iter_mut().find(|k| k.call == *call) {
                    k.chat = Some(Box::new(b.chat));
                }
            }
        }
    }

    /// The conversation of a sub-agent, wherever it is.
    fn kid_chat(&mut self, call: &str) -> Option<&mut Chat> {
        let open = matches!(&self.beside, Some(b) if b.what == What::Agent(call.to_owned()));
        if open {
            return self.beside.as_mut().map(|b| &mut b.chat);
        }
        let k = self.kids.iter_mut().find(|k| k.call == call)?;
        k.chat.as_deref_mut()
    }

    /// Gives sub-agents and the chats beside this one what came of them. `id` is for a new one.
    pub(crate) fn pass_on(&mut self, session: &str, h: &Happened, id: &mut u64) {
        if session != self.chat.session {
            let mut its = false;
            for b in self.beside.iter_mut().chain(&mut self.kept) {
                its |= b.chat.session == session && !matches!(b.what, What::Agent(_));
                b.chat.happened(session, h.clone());
            }
            // Its sub-agents can be opened too.
            if !its {
                return;
            }
        }
        if let Event::Child {
            call,
            handed: false,
            ..
        } = &h.event
        {
            // That one is a session, which goes its own way.
            self.kids.retain(|k| k.call != *call);
        }
        let mut to = h.agent.clone();
        let mut from: Option<String> = None;
        while let Some(call) = to {
            let own = format!("{session}/{call}");
            let agent = from.as_ref().and(h.agent.clone());
            let event = h.event.clone();
            if let Some(c) = self.kid_chat(&call) {
                c.happened(&own, Happened { agent, event });
            }
            to = self.kid(&call).and_then(|k| k.above.clone());
            from = Some(call);
        }
        match &h.event {
            Event::ToolStart {
                id: call,
                tool,
                args,
            } if tool == "agent" => {
                if self.kid(call).is_some() {
                    return;
                }
                *id += 1;
                self.kids.push(Kid {
                    of: session.to_owned(),
                    call: call.clone(),
                    above: h.agent.clone(),
                    task: args.clone(),
                    id: *id,
                    chat: Some(Box::new(self.begin(session, call))),
                });
            }
            Event::ToolEnd {
                id: call,
                ok: false,
                ..
            } => {
                let own = format!("{session}/{call}");
                if let Some(c) = self.kid_chat(call).filter(|c| c.busy) {
                    c.happened(&own, Event::Idle { aborted: true }.into());
                }
            }
            _ => {}
        }
    }

    fn begin(&self, session: &str, call: &str) -> Chat {
        let own = format!("{session}/{call}");
        let mut chat = Chat::new(&self.chat.cwd, "", OpenSession::default());
        chat.now = self.chat.now;
        chat.session.clone_from(&own);
        let ready = Event::Ready {
            model: self.chat.model.clone(),
            effort: self.chat.effort.clone(),
            cwd: self.chat.cwd.clone(),
            resumed: false,
            mode: AgentMode::Chat,
            permissions: Permissions::Ask,
        };
        chat.happened(&own, ready.into());
        chat.happened(&own, Event::Busy.into());
        chat
    }
}
