//! The tree of sessions with their intents as a front end shows it: its lines with what they say, what
//! is folded and chosen, and what is asked of the server.

use std::collections::{BTreeMap, HashMap, HashSet};

use cheaphand_protocol::{
    Decision, Intent, IntentChange, Intents, NewIntent, SessionEntry, Stage, Standing, StepState,
    Waiting, Why, WhyKind,
};
use cheaphand_text::{first_line, plural};
use serde_json::{Value, json};

use crate::show::{clean, plain_command};

/// What stands for how many may be at work at the same time, wherever that can be changed.
pub const AT_ONCE: &str = "How many intents agents work on at the same time";

/// What the user wants with `/intents` and the words after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wish {
    /// Show the tree.
    Show,
    /// A new one with this title, under no other session.
    New(String),
    /// Take back what the agent of this session laid out last.
    Undo,
    Run(bool),
    /// Run, with this many at once.
    RunWith(u64),
    AtOnce(u64),
}

impl Wish {
    pub fn read(words: &str) -> Self {
        match words.trim() {
            "" => Self::Show,
            "undo" => Self::Undo,
            "run" => Self::Run(true),
            "pause" => Self::Run(false),
            w => match w.strip_prefix("run ").unwrap_or(w).trim().parse() {
                Ok(n) if n > 0 && w.starts_with("run") => Self::RunWith(n),
                Ok(n) if n > 0 => Self::AtOnce(n),
                _ => Self::New(w.to_owned()),
            },
        }
    }
}

/// What is asked of the server about the tree and the inbox. Whatever it changes comes back with
/// the event `intents`, after which [`IntentAsk::Get`] has it all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntentAsk {
    Get,
    /// The answer has the `session` that was made for it.
    Add(NewIntent),
    Change {
        session: String,
        change: IntentChange,
    },
    /// Whether agents take what is next, and how many at once. The environment is what their
    /// sessions get.
    Run {
        on: bool,
        env: BTreeMap<String, String>,
    },
    AtOnce(u64),
    /// Only this one, whether the rest runs or not.
    Start {
        session: String,
        env: BTreeMap<String, String>,
    },
    Stop {
        session: String,
    },
    /// Takes back what the agent of a session laid out last. The answer says it in `said`.
    Undo {
        session: String,
    },
    /// Answers a question of any session.
    Reply {
        session: String,
        question: String,
        text: String,
    },
    Allow {
        session: String,
        question: String,
        yes: bool,
    },
    /// The user is through with a review, which leaves the inbox until it is sent again.
    Dealt {
        session: String,
        review: u64,
    },
    /// Instructions for the agent of a session alone, or none any more without a text.
    Prompt {
        session: String,
        text: String,
        alone: bool,
    },
    /// The user has seen what a session came to.
    Seen {
        session: String,
    },
}

impl IntentAsk {
    /// The method and its parameters.
    pub fn request(&self) -> (&'static str, Value) {
        match self {
            Self::Get => ("intents.get", json!({})),
            Self::Add(n) => ("intents.add", json!(n)),
            Self::Change { session, change } => (
                "intents.change",
                json!({"session": session, "change": change}),
            ),
            Self::Run { on, env } => ("intents.run", json!({"on": on, "env": env})),
            Self::AtOnce(n) => ("intents.run", json!({"at_once": n})),
            Self::Start { session, env } => {
                ("intents.start", json!({"session": session, "env": env}))
            }
            Self::Stop { session } => ("intents.stop", json!({"session": session})),
            Self::Undo { session } => ("intents.undo", json!({"session": session})),
            Self::Reply {
                session,
                question,
                text,
            } => (
                "session.reply",
                json!({"session": session, "id": question, "text": text}),
            ),
            Self::Allow {
                session,
                question,
                yes,
            } => {
                let decision = if *yes { Decision::Once } else { Decision::Deny };
                (
                    "session.answer",
                    json!({"session": session, "id": question, "decision": decision}),
                )
            }
            Self::Dealt { session, review } => (
                "about.change",
                json!({"session": session, "change": {"do": "dealt", "id": review}}),
            ),
            Self::Prompt {
                session,
                text,
                alone,
            } => (
                "about.change",
                json!({"session": session, "change": {"do": "prompt", "text": text, "alone": alone}}),
            ),
            Self::Seen { session } => (
                "about.change",
                json!({"session": session, "change": {"do": "unread", "on": false}}),
            ),
        }
    }
}

/// The sign before a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mark {
    /// It has no intent, and nothing goes on there.
    Chat,
    /// It has none, and its agent is at something.
    Busy,
    Draft,
    Ready,
    Working,
    NeedsYou,
    Done,
}

impl Mark {
    pub fn of(i: &Intent) -> Self {
        match i.stage {
            _ if i.plain => Self::Chat,
            Stage::Open if i.draft => Self::Draft,
            Stage::Open => Self::Ready,
            Stage::Working => Self::Working,
            Stage::NeedsYou => Self::NeedsYou,
            Stage::Done => Self::Done,
        }
    }

    pub const fn word(self) -> &'static str {
        match self {
            Self::Chat => "",
            Self::Draft => "Draft",
            Self::Ready => "Ready",
            Self::Busy | Self::Working => "Working",
            Self::NeedsYou => "Needs you",
            Self::Done => "Done",
        }
    }
}

/// What a session is called that has no title yet.
pub fn title_of(i: &Intent) -> &str {
    match i.title.as_str() {
        "" if i.plain => "New session",
        "" => "New intent",
        t => t,
    }
}

pub fn why_line(w: &Why) -> String {
    let text = match w.kind {
        // What the user allows has to be what runs.
        WhyKind::Permission => first_line(&plain_command(&w.text), 200),
        _ => first_line(&clean(&w.text), 200),
    };
    match w.kind {
        WhyKind::Question if !text.is_empty() => text,
        WhyKind::Question => "It has a question".to_owned(),
        WhyKind::Permission if !text.is_empty() => format!("May it run {text}"),
        WhyKind::Permission => "It asks for your permission".to_owned(),
        WhyKind::SaysDone => "Says it's done".to_owned(),
        WhyKind::AllDone => "All under it is done. Is it?".to_owned(),
        WhyKind::Stopped => "Stopped before it was done".to_owned(),
        WhyKind::Failed if text.is_empty() => "Something went wrong".to_owned(),
        WhyKind::Failed => text,
        WhyKind::Review => "Review".to_owned(),
    }
}

/// How far its agent is: the step it is at, of how many.
pub fn step_line(i: &Intent) -> String {
    let all = i.steps.len();
    let at = { i.steps.iter() }
        .position(|s| s.state == StepState::Doing)
        .or_else(|| i.steps.iter().position(|s| s.state == StepState::Open));
    match at {
        Some(at) => format!(
            "Step {} of {all}: {}",
            at + 1,
            first_line(&i.steps[at].text, 80)
        ),
        None if all > 0 => format!("All {all} steps done"),
        None => String::new(),
    }
}

/// Where something that waits comes from: the sessions above it and itself.
pub fn path_of(t: &Intents, w: &Waiting) -> Vec<String> {
    match t.get(&w.session) {
        Some(i) => {
            let mut all: Vec<_> = t.above(&i.id).into_iter().map(title_of).collect();
            all.reverse();
            all.push(title_of(i));
            all.into_iter().map(str::to_owned).collect()
        }
        None => vec![w.chat.clone()],
    }
}

/// What the line `Run` says beside that: how many are ready, or why it paused.
pub fn run_line(t: &Intents) -> String {
    match (t.ready(), t.working()) {
        _ if !t.paused.is_empty() => format!("Paused: {}", first_line(&t.paused, 80)),
        (0, 0) => String::new(),
        (0, n) => format!("{n} working"),
        (n, _) => format!("{n} ready"),
    }
}

/// Whether a session was only handed a piece of work by another, and nothing goes on there any more.
/// One that failed isn't done.
pub fn is_through(s: &SessionEntry) -> bool {
    s.how == "handed" && !s.working && !s.asks && !s.failed && s.about.unread == 0
}

/// A line of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    /// How far it stands to the right.
    pub deep: usize,
    pub title: String,
    pub mark: Mark,
    /// Whether what stands under it shows, or nothing where there is none.
    pub open: Option<bool>,
    /// An agent takes this one next.
    pub next: bool,
    /// Nobody can say yet what done means.
    pub needs: bool,
    /// It is the draft that is to be settled next in its tree.
    pub settle: bool,
    /// Something in it hasn't been seen.
    pub unread: bool,
    pub says: String,
    /// It stands for so many that were handed off by the session `id` and are done.
    pub through: usize,
}

/// The tree with what its user folded and chose.
#[derive(Debug, Clone, Default)]
pub struct Tree {
    /// The intents, and with [`Tree::with`] all other sessions beside them.
    pub all: Intents,
    /// The server told of it.
    pub known: bool,
    sessions: HashMap<String, SessionEntry>,
    folded: HashSet<String>,
    /// The sessions under which those that are through show one by one.
    unfolded: HashSet<String>,
    /// The chosen one, or empty.
    pub at: String,
}

impl Tree {
    /// Whether there is any intent. Until then nothing says that there is such a thing.
    pub fn is_used(&self) -> bool {
        self.all.intents.iter().any(|i| !i.plain && !i.archived)
    }

    /// Takes what the server gave.
    pub fn take(&mut self, all: Intents) {
        self.all = all;
        self.known = true;
        let sessions = std::mem::take(&mut self.sessions);
        self.join(sessions);
    }

    /// Has the other sessions show in it too.
    pub fn with(&mut self, sessions: &[SessionEntry]) {
        let here = |s: &&SessionEntry| {
            !s.left && s.host.is_empty() && s.about.standing != Standing::Archived
        };
        let all = sessions.iter().filter(here);
        self.join(all.map(|s| (s.id.clone(), s.clone())).collect());
    }

    fn join(&mut self, sessions: HashMap<String, SessionEntry>) {
        let all = &mut self.all.intents;
        all.retain(|i| !i.plain || !sessions.contains_key(&i.id));
        let has: HashSet<String> = all.iter().map(|i| i.id.clone()).collect();
        let mut more: Vec<&SessionEntry> = { sessions.values() }
            .filter(|s| !has.contains(&s.id))
            .collect();
        more.sort_by(|a, b| b.used.cmp(&a.used).then_with(|| a.id.cmp(&b.id)));
        for s in more {
            let parent = match s.about.parent.as_str() {
                "-" => "",
                "" => &s.from,
                p => p,
            };
            all.push(Intent {
                id: s.id.clone(),
                title: s.title.clone(),
                plain: true,
                parent: parent.to_owned(),
                ..Intent::default()
            });
        }
        self.sessions = sessions;
        let t = &self.all;
        self.folded.retain(|f| t.get(f).is_some());
        if t.get(&self.at).is_none() {
            self.at.clear();
        }
    }

    pub fn session(&self, id: &str) -> Option<&SessionEntry> {
        self.sessions.get(id)
    }

    pub fn is_folded(&self, id: &str) -> bool {
        self.folded.contains(id)
    }

    pub fn fold(&mut self, id: &str, folded: bool) {
        if folded && self.all.under(id).next().is_some() {
            self.folded.insert(id.to_owned());
        } else {
            self.folded.remove(id);
        }
    }

    /// Shows those under a session one by one that are through, or no more.
    pub fn turn_through(&mut self, id: &str) {
        if !self.unfolded.remove(id) {
            self.unfolded.insert(id.to_owned());
        }
    }

    /// Has one in view, whatever was folded above it.
    pub fn choose(&mut self, id: &str) {
        for i in self.all.above(id) {
            self.folded.remove(&i.id);
        }
        id.clone_into(&mut self.at);
    }

    fn mark(&self, i: &Intent) -> Mark {
        match (Mark::of(i), self.sessions.get(&i.id)) {
            (Mark::Chat, Some(s)) if s.asks => Mark::NeedsYou,
            (Mark::Chat, Some(s)) if s.working => Mark::Busy,
            (m, _) => m,
        }
    }

    /// The lines that show.
    pub fn rows(&self) -> Vec<Row> {
        let next = self.all.next().map(|i| i.id.as_str());
        let settle: HashSet<&str> = self.all.to_settle().into_iter().collect();
        let all = self.all.rows();
        // Looked up in one go, since there may be thousands.
        let shown = all.iter().filter(|(i, _)| !i.archived);
        let above: HashSet<&str> = shown.map(|(i, _)| i.parent.as_str()).collect();
        let mut done: HashMap<&str, (usize, usize)> = HashMap::new();
        for (i, _) in all.iter().rev() {
            let own = match done.get(i.id.as_str()).filter(|c| c.1 > 0) {
                Some(under) => *under,
                None if i.archived || i.plain => (0, 0),
                None => (usize::from(i.stage == Stage::Done), 1),
            };
            let sum = done.entry(&i.parent).or_default();
            *sum = (sum.0 + own.0, sum.1 + own.1);
        }
        let mut held: HashMap<&str, &Intent> = HashMap::new();
        let mut through: HashMap<&str, usize> = HashMap::new();
        for (i, _) in &all {
            let holds = i.draft || i.is_over();
            let over = held.get(i.parent.as_str()).copied();
            if let Some(h) = over.or(holds.then_some(*i)) {
                held.insert(&i.id, h);
            }
            if self.is_through(i) {
                *through.entry(&i.parent).or_default() += 1;
            }
        }
        let mut out: Vec<Row> = Vec::new();
        let mut hidden = usize::MAX;
        // Those under which some are through, which one line stands for behind all others there.
        let mut open: Vec<(&str, usize)> = Vec::new();
        let close = |open: &mut Vec<(&str, usize)>, to: usize, out: &mut Vec<Row>| {
            while let Some((id, deep)) = open.pop_if(|o| o.1 >= to) {
                out.push(through_row(id, deep + 1, through[id]));
            }
        };
        for (i, deep) in all {
            if deep > hidden {
                continue;
            }
            let folds = !self.unfolded.contains(&i.parent) && self.is_through(i);
            if i.archived || folds {
                hidden = deep;
                continue;
            }
            close(&mut open, deep, &mut out);
            let folded = self.is_folded(&i.id);
            hidden = if folded { deep } else { usize::MAX };
            let id = i.id.as_str();
            if through.contains_key(id) && !folded {
                open.push((id, deep));
            }
            let holds = above.contains(id);
            let count = done.get(id).filter(|c| c.1 > 0).copied();
            let s = self.sessions.get(id);
            out.push(Row {
                id: i.id.clone(),
                deep,
                title: title_of(i).to_owned(),
                mark: self.mark(i),
                open: holds.then_some(!folded),
                next: next == Some(id),
                needs: i.needs_intent(),
                settle: settle.contains(id),
                unread: s.is_some_and(|s| s.about.unread > 0),
                says: self.says(i, count, held.get(i.parent.as_str()).copied()),
                through: 0,
            });
        }
        close(&mut open, 0, &mut out);
        out
    }

    fn is_through(&self, i: &Intent) -> bool {
        i.plain && self.sessions.get(&i.id).is_some_and(is_through)
    }

    /// What a line says beside its title: `count` are those under it that are done, and all of them,
    /// and `held` what keeps it from starting.
    fn says(&self, i: &Intent, count: Option<(usize, usize)>, held: Option<&Intent>) -> String {
        match i.stage {
            Stage::Working => step_line(i),
            Stage::NeedsYou => i.why.as_ref().map(why_line).unwrap_or_default(),
            Stage::Done => String::new(),
            Stage::Open if let Some((done, all)) = count => format!("{done} of {all} done"),
            Stage::Open if i.plain => String::new(),
            Stage::Open if i.draft => match self.all.get(&i.from) {
                Some(f) => format!("from {}", title_of(f)),
                None => String::new(),
            },
            Stage::Open => match held {
                Some(h) => format!("Waits for {}", title_of(h)),
                None => String::new(),
            },
        }
    }

    /// Chooses the line below, or the one above.
    pub fn step(&mut self, back: bool) {
        let mut rows = self.rows();
        rows.retain(|r| r.through == 0);
        let now = rows.iter().position(|r| r.id == self.at);
        let to = match now {
            None if back => rows.len().checked_sub(1),
            None => Some(0),
            Some(n) if back => n.checked_sub(1),
            Some(n) => Some(n + 1),
        };
        if let Some(r) = to.and_then(|t| rows.get(t)) {
            self.at.clone_from(&r.id);
        }
    }

    /// What the tree comes to: `1 working, 2 need you`.
    pub fn sum(&self) -> String {
        let count = |stage| {
            let all = self.all.intents.iter();
            all.filter(|i| i.stage == stage && !i.archived).count()
        };
        let need = count(Stage::NeedsYou);
        let mut all = Vec::new();
        if self.all.working() > 0 {
            all.push(format!("{} working", self.all.working()));
        }
        if need > 0 {
            all.push(format!(
                "{need} need{} you",
                if need == 1 { "s" } else { "" }
            ));
        }
        all.join(", ")
    }
}

fn through_row(id: &str, deep: usize, n: usize) -> Row {
    Row {
        id: id.to_owned(),
        deep,
        title: format!("{} done", plural(n, "hand-off")),
        mark: Mark::Done,
        open: None,
        next: false,
        needs: false,
        settle: false,
        unread: false,
        says: String::new(),
        through: n,
    }
}

#[cfg(test)]
mod tests {
    use cheaphand_protocol::Step;

    use super::*;

    fn tree() -> Tree {
        let mut t = Intents::default();
        for (id, parent, ready) in [
            ("shop", "", true),
            ("pay", "shop", true),
            ("coupons", "shop", true),
            ("news", "", false),
            ("footer", "news", true),
            ("", "", false),
        ] {
            let n = NewIntent {
                title: id.into(),
                text: if id.is_empty() { "" } else { "it works" }.into(),
                parent: parent.into(),
                ..NewIntent::default()
            };
            let id = if id.is_empty() { "new" } else { id };
            t.add(id, n, 1).unwrap();
            if ready {
                t.change(id, IntentChange::Ready { under: false }, 1)
                    .unwrap();
            }
        }
        let mut v = Tree::default();
        v.take(t);
        v
    }

    fn lines(t: &Tree) -> Vec<String> {
        let line = |r: Row| {
            let next = if r.next { " next" } else { "" };
            format!(
                "{}{}|{}|{}{next}",
                " ".repeat(r.deep),
                r.title,
                r.mark.word(),
                r.says
            )
        };
        t.rows().into_iter().map(line).collect()
    }

    #[test]
    fn each_line_says_how_it_is() {
        let mut t = tree();
        let i = t.all.get_mut("pay").unwrap();
        i.stage = Stage::Working;
        let step = |text: &str, state| Step {
            text: text.into(),
            state,
        };
        i.steps = vec![
            step("look", StepState::Done),
            step("write", StepState::Doing),
        ];
        let n = NewIntent {
            title: "refunds".into(),
            ..NewIntent::default()
        };
        t.all.add_later("pay", "refunds", n, 1).unwrap();
        assert_eq!(
            lines(&t),
            [
                "shop|Ready|0 of 3 done",
                " pay|Working|Step 2 of 2: write",
                " refunds|Draft|from pay",
                " coupons|Ready| next",
                "news|Draft|0 of 1 done",
                " footer|Ready|Waits for news",
                "New intent|Draft|",
            ]
        );
        assert_eq!(t.sum(), "1 working");
        assert_eq!(run_line(&t.all), "1 ready");
        assert!(t.rows().iter().filter(|r| r.needs).count() == 2);
    }

    #[test]
    fn all_sessions_stand_in_it() {
        let mut t = tree();
        let s = |id: &str, from: &str, how: &str, working| SessionEntry {
            id: id.into(),
            title: id.into(),
            from: from.into(),
            how: how.into(),
            working,
            ..SessionEntry::default()
        };
        t.with(&[
            s("chat", "", "", false),
            s("pay", "", "", false),
            s("a", "pay", "handed", true),
            s("b", "pay", "handed", false),
            s("c", "pay", "handed", false),
            s("d", "chat", "agent", false),
        ]);
        let shop = |t: &Tree| lines(t)[..5].join("; ");
        assert_eq!(
            shop(&t),
            "shop|Ready|0 of 2 done;  pay|Ready| next;   a|Working|;   2 hand-offs done|Done|;  coupons|Ready|"
        );
        assert_eq!(lines(&t)[8..], ["chat||", " d||"]);
        t.turn_through("pay");
        assert_eq!(
            lines(&t)[3..6],
            ["  b||", "  c||", "  2 hand-offs done|Done|"]
        );
        // What comes next from the server changes nothing of the others.
        let now = tree().all;
        t.take(now);
        assert_eq!(lines(&t).len(), 12);
    }

    #[test]
    fn it_folds_and_is_gone_through() {
        let mut t = tree();
        t.fold("shop", true);
        t.fold("new", true);
        assert!(!t.is_folded("new"), "there is nothing under it");
        assert_eq!(
            t.rows().into_iter().map(|r| r.id).collect::<Vec<_>>(),
            ["shop", "news", "footer", "new"]
        );
        t.step(false);
        t.step(false);
        assert_eq!(t.at, "news");
        t.step(true);
        t.step(true);
        assert_eq!(t.at, "shop");
        t.choose("coupons");
        assert!(!t.is_folded("shop"));
        let mut now = t.all.clone();
        now.intents.retain(|i| i.id != "coupons");
        t.take(now);
        assert_eq!(t.at, "");
    }

    #[test]
    fn what_is_asked_goes_over_the_wire_by_its_names() {
        let (change, session) = (IntentChange::Ready { under: true }, "s".to_owned());
        let (method, params) = IntentAsk::Change { session, change }.request();
        assert_eq!(method, "intents.change");
        assert_eq!(
            params,
            json!({"session": "s", "change": {"do": "ready", "under": true}})
        );
        let (method, params) = IntentAsk::AtOnce(2).request();
        assert_eq!((method, params), ("intents.run", json!({"at_once": 2})));
    }

    #[test]
    fn the_words_after_the_command_say_what_is_wanted() {
        assert_eq!(Wish::read(" "), Wish::Show);
        assert_eq!(Wish::read("3"), Wish::AtOnce(3));
        assert_eq!(Wish::read("0"), Wish::New("0".into()));
        assert_eq!(Wish::read("pause"), Wish::Run(false));
        assert_eq!(Wish::read("run 2"), Wish::RunWith(2));
        assert_eq!(Wish::read(" Run it all "), Wish::New("Run it all".into()));
    }
}
