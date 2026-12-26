//! The tree of sessions with their intents, and the inbox, which take the whole window while they are
//! open. The conversation goes on behind them.

use std::collections::BTreeMap;

use cheaphand_client::open_app;
use cheaphand_protocol::{
    Archived, Attachment, Event, Happened, Intent, IntentChange, Intents, NewIntent, SessionEntry,
    SessionList, Stage, Waiting, Why, WhyKind,
};
use cheaphand_text::plural;
use cheaphand_view::intents::{
    AT_ONCE, IntentAsk, Row, Tree, Wish, is_through, run_line, title_of,
};
use cheaphand_view::{Ask, Chat, Effect};
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::{Position, Rect};
use serde_json::{Value, json};

use crate::both::{Both, put};
use crate::keys::Act;
use crate::line::{Line, QUIET};
use crate::screen::Screen;
use crate::theme::Theme;

mod entry;
mod foot;
mod inbox;
mod intent;
mod page;
mod rows;
mod seen;
#[cfg(test)]
mod tests;

use entry::{Entry, Of};
pub(crate) use inbox::wait_line;
use page::Hit;
use seen::Seen;

/// How long a word about what was done stays, in milliseconds.
const SAYS: u64 = 5000;
const TOO_SOON: &str = "That only just came up. Press the key again if you mean it.";

/// What is in view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum View {
    /// The conversation.
    #[default]
    Shut,
    Tree,
    /// A session with its intent beside it.
    Intent,
    Inbox,
    /// A session without one that something in the inbox comes from.
    Chat,
}

/// What the server is asked, and whose question it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum To {
    Intents(IntentAsk),
    /// All sessions, for the tree.
    Sessions,
    /// Puts a session away with those under it. Those at work only go with `force`.
    Archive {
        session: String,
        force: bool,
    },
    /// Stops what a session is at.
    Stop(String),
    /// That of a chat in here, by its number.
    Talk(u64, Ask),
}

impl To {
    /// The method and its parameters.
    pub fn request(&self) -> (String, Value) {
        let (method, params) = match self {
            Self::Intents(a) => a.request(),
            Self::Sessions => ("session.list", json!({})),
            Self::Archive { session, force } => (
                "session.archive",
                json!({"session": session, "force": force}),
            ),
            Self::Stop(session) => ("session.abort", json!({"session": session})),
            Self::Talk(_, a) => return a.request(),
        };
        (method.to_owned(), params)
    }
}

/// What is left to do for the program around this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Want {
    Ask(To),
    Copy(String),
    /// Something to say in the conversation, and whether it is that something went wrong.
    Say(String, bool),
}

/// The chat of what is in view.
struct Talk {
    /// Answers to an earlier one are told from its own by it.
    number: u64,
    /// The one it was opened for.
    session: String,
    screen: Screen,
    /// A review to show once the session is there.
    review: Option<Attachment>,
}

pub(crate) struct Planner {
    tree: Tree,
    /// The sessions beside those with an intent, as the server listed them last.
    sessions: Vec<SessionEntry>,
    /// The lines of the tree that show, as they were last laid out, and what is said over them.
    rows: Vec<Row>,
    runs: String,
    /// The chosen line stands for the hand-offs that are done under `tree.at`.
    through: bool,
    view: View,
    /// The session whose intent is in view.
    of: String,
    /// The session that is to be chosen once it is in the tree, unless the user chooses another.
    from_there: Option<String>,
    /// It was only just made, so the tree may not have it yet.
    fresh: bool,
    /// Where Esc goes from a chat.
    back: View,
    /// The inbox was opened from the tree.
    over_tree: bool,
    talk: Option<Talk>,
    /// The session whose chat is wanted, and a review to show in it.
    wanted: Option<(String, Option<Attachment>)>,
    talks: u64,
    /// What was written in chats and not sent, by their sessions.
    drafts: BTreeMap<String, String>,
    /// The chat was to begin anew, and is shown again as it is.
    stays: bool,
    /// The keys go to the chat, and not to what stands beside it.
    at_chat: bool,
    /// What is being typed outside a chat.
    entry: Option<Entry>,
    /// Which line of the inbox is chosen.
    at: usize,
    /// More belongs to the question in view than shows.
    cut: bool,
    /// What the keys are about, and since when that is in view.
    seen: Seen,
    /// The next `x` puts this session away, and stops what is at work there if that was said too.
    sure: Option<(String, bool)>,
    /// All keys show.
    all_keys: bool,
    /// Ctrl-X was pressed, and the next key says what for.
    begun: bool,
    says: Option<(String, u64)>,
    /// What keeps the server from being asked anything.
    away: Option<String>,
    /// The first line in view, and whether the chosen one has to be.
    from: usize,
    follow: bool,
    /// The same for the text beside a chat, or under the inbox.
    down: usize,
    /// How many lines of that show under the inbox.
    room: usize,
    hits: Vec<Hit>,
    /// Where the chat was drawn.
    chat_area: Rect,
    /// The intents are asked for, and changed since. The same of the sessions.
    asked: bool,
    stale: bool,
    lists: bool,
    old_list: bool,
    /// The session of the conversation.
    main: String,
    /// The session that the conversation is to go to, and the one it left for that, which goes on.
    goes: Option<String>,
    left: Option<String>,
    out: Vec<Want>,
    /// What the user had done, until the server says that it is.
    sent: Vec<To>,
    env: BTreeMap<String, String>,
    now: u64,
}

impl Planner {
    /// `env` is what the sessions get that it starts.
    pub fn new(env: BTreeMap<String, String>) -> Self {
        let mut p = Self {
            tree: Tree::default(),
            sessions: Vec::new(),
            rows: Vec::new(),
            runs: String::new(),
            through: false,
            view: View::Shut,
            of: String::new(),
            from_there: None,
            fresh: false,
            back: View::Tree,
            over_tree: false,
            talk: None,
            wanted: None,
            cut: false,
            seen: Seen::default(),
            talks: 0,
            drafts: BTreeMap::new(),
            stays: false,
            at_chat: false,
            entry: None,
            at: 0,
            sure: None,
            all_keys: false,
            begun: false,
            says: None,
            away: None,
            from: 0,
            follow: true,
            down: 0,
            room: 1,
            hits: Vec::new(),
            chat_area: Rect::ZERO,
            asked: false,
            stale: false,
            lists: false,
            old_list: false,
            main: String::new(),
            goes: None,
            left: None,
            out: Vec::new(),
            sent: Vec::new(),
            env,
            now: 0,
        };
        p.get();
        p
    }

    pub fn is_open(&self) -> bool {
        self.view != View::Shut
    }

    /// How many things wait for the user.
    pub fn waiting(&self) -> usize {
        self.tree.all.inbox.len()
    }

    /// The chat that the keys go to.
    pub fn front(&mut self) -> Option<&mut Screen> {
        let talks = self.at_chat && matches!(self.view, View::Intent | View::Chat);
        self.talk.as_mut().filter(|_| talks).map(|t| &mut t.screen)
    }

    /// Whether something in view changes by itself.
    pub fn is_moving(&self) -> bool {
        let talks = self.talk.as_ref().map(|t| &t.screen.chat);
        let moves = |c: &Chat| {
            let starts = !c.ready && !c.ended && !c.session.is_empty();
            c.busy || c.compacting || starts || c.flashed().is_some() || c.warned()
        };
        self.is_open() && (talks.is_some_and(moves) || self.saying().is_some())
    }

    pub fn set_now(&mut self, now: u64) {
        self.now = now;
        if let Some(t) = &mut self.talk {
            t.screen.chat.now = now;
        }
    }

    pub fn recolor(&mut self, theme: &Theme) {
        if let Some(t) = &mut self.talk {
            t.screen.theme = *theme;
        }
    }

    // ------------------------------------------------------------ opening and going back

    /// Does what `/intents` asks for that was typed in the session `by`.
    pub fn wish(&mut self, w: Wish, by: &str) {
        match w {
            Wish::Show => self.open(by),
            Wish::New(word) if self.deed(&word, by) => {}
            Wish::New(title) => {
                self.open(by);
                self.add(&title, "", "");
            }
            Wish::Undo => self.undo(by),
            Wish::Run(on) => self.turn_run(on),
            Wish::RunWith(n) => {
                self.allow_at_once(n);
                self.turn_run(true);
            }
            Wish::AtOnce(n) => self.allow_at_once(n),
        }
    }

    /// Does to the intent of the session `by` what the keys beside it do, if `word` is one of
    /// those.
    fn deed(&mut self, word: &str, by: &str) -> bool {
        let key = match word {
            "ready" => 'r',
            "draft" => 'd',
            "start" | "stop" => 's',
            "done" => 'y',
            "edit" => 'e',
            "instructions" => 'o',
            "archive" => 'x',
            _ => return false,
        };
        if self.tree.all.of(by).is_none() {
            // It would be an odd title for a new one.
            self.say("This session has no intent. /intents shows those that have one.");
            return true;
        }
        if self.view != View::Intent || self.of != by {
            self.open_intent(by);
        }
        let key = KeyCode::Char(key);
        if self.does(key) {
            self.act(key, None);
        } else {
            self.say(format!("There is nothing to {word} here now."));
        }
        true
    }

    /// Shows the tree, with the session `by` chosen that the user comes from.
    fn open(&mut self, by: &str) {
        self.show(View::Tree);
        self.get();
        self.choose(by);
        if self.chosen_row().is_none() {
            // It may be in the list of sessions that is on its way.
            self.step(false);
            self.from_there = Some(by.to_owned());
        }
    }

    pub fn open_inbox(&mut self) {
        self.over_tree = self.view == View::Tree;
        self.show(View::Inbox);
        self.at = 0;
        self.get();
    }

    fn show(&mut self, view: View) {
        self.drop_talk();
        self.view = view;
        self.seen.by_user = true;
        self.entry = None;
        self.sure = None;
        self.down = 0;
        self.follow = true;
        self.from = 0;
        self.fresh = false;
        if self.is_open() {
            self.list();
        }
        self.lay();
    }

    /// Shows the session of an intent with that beside it.
    fn open_intent(&mut self, id: &str) {
        let id = id.to_owned();
        self.go_to(View::Intent);
        self.choose(&id);
        if self.chosen_row().is_none() {
            self.from_there = Some(id.clone());
        }
        self.wanted = Some((id.clone(), None));
        self.of = id;
    }

    /// Shows a chat, from which Esc goes back to where it was opened.
    fn go_to(&mut self, view: View) {
        self.back = match self.view {
            View::Inbox => View::Inbox,
            View::Shut => View::Shut,
            _ => View::Tree,
        };
        self.show(view);
        self.at_chat = true;
    }

    /// Opens a session as its kind wants it: one with an intent beside that, one that an agent handed
    /// something off to by itself, and any other in place of the conversation.
    fn open_session(&mut self, id: &str) {
        if self.tree.all.of(id).is_some() {
            return self.open_intent(id);
        }
        if self.handed(id).is_some() {
            self.go_to(View::Chat);
            self.wanted = Some((id.to_owned(), None));
            return;
        }
        self.goes = Some(id.to_owned());
        self.show(View::Shut);
    }

    /// Goes back to where this was opened from.
    fn go_back(&mut self) {
        self.show(self.behind());
    }

    /// What shows after Esc.
    fn behind(&self) -> View {
        match self.view {
            View::Intent | View::Chat => self.back,
            View::Inbox if self.over_tree => View::Tree,
            _ => View::Shut,
        }
    }

    /// The session goes on without anybody who watches.
    fn drop_talk(&mut self) {
        self.wanted = None;
        self.at_chat = false;
        let Some(t) = self.talk.take() else { return };
        let text = t.screen.chat.message().into_owned();
        if !text.trim().is_empty() {
            let d = self.drafts.entry(t.session.clone()).or_default();
            // Something may have been kept for it meanwhile.
            *d = [text.as_str(), d.as_str()].join("\n").trim_end().to_owned();
        }
        if !t.screen.chat.session.is_empty() {
            self.leave(t.number, t.screen.chat.session.clone());
        }
    }

    /// Stops watching a session that the conversation isn't in.
    fn leave(&mut self, number: u64, session: String) {
        if session != self.main {
            let to = To::Talk(number, Ask::Leave(session));
            self.out.push(Want::Ask(to));
        }
    }

    /// Whether the conversation left this session for another one of the tree. It goes on then until
    /// it has nothing left to do, with all that it handed off.
    pub fn goes_on(&mut self, session: &str) -> bool {
        self.left.take_if(|l| l == session).is_some()
    }

    /// Begins the chat that is wanted. `main` is the conversation, which has the folder and the
    /// settings; what waits there is shown there.
    fn begin(&mut self, main: &mut Screen) {
        self.main.clone_from(&main.chat.session);
        if let Some(to) = self.goes.take().filter(|to| *to != main.chat.session) {
            self.left = Some(main.chat.session.clone());
            main.chat.open(&to);
        }
        let Some((session, review)) = self.wanted.take() else {
            return;
        };
        if self.view == View::Chat && session == main.chat.session {
            if let Some(of) = review {
                main.chat.read_sent(of);
            }
            return self.show(View::Shut);
        }
        self.talks += 1;
        let mut screen = Screen::new(main.chat.of_session(&session), main.theme);
        // It takes the place of one that lost its connection.
        if let Some(had) = &self.talk {
            screen.fill(&had.screen.chat.message());
        } else if let Some(text) = self.drafts.remove(&session) {
            screen.fill(&text);
        }
        if std::mem::take(&mut self.stays) {
            let c = &mut screen.chat;
            c.flash("This chat stays with its session. /compact makes it shorter.");
        }
        self.talk = Some(Talk {
            number: self.talks,
            session,
            screen,
            review,
        });
    }

    // ------------------------------------------------------------ what the server tells

    /// Asks for the intents and the inbox, once at a time.
    fn get(&mut self) {
        if self.asked {
            self.stale = true;
            return;
        }
        self.asked = true;
        self.ask(IntentAsk::Get);
    }

    /// Asks for all sessions, once at a time. Nobody needs them while the tree isn't open.
    fn list(&mut self) {
        if self.lists {
            self.old_list = true;
            return;
        }
        self.lists = true;
        self.out.push(Want::Ask(To::Sessions));
    }

    fn ask(&mut self, a: IntentAsk) {
        self.out.push(Want::Ask(To::Intents(a)));
    }

    /// Whether what happened is only for this.
    pub fn happened(&mut self, session: &str, h: &Happened) -> bool {
        match &h.event {
            Event::Intents => {
                self.get();
                return true;
            }
            Event::Sessions if self.is_open() => self.list(),
            Event::Moved { to, how, .. } => self.moved(session, to, how, h),
            Event::Writing { .. } | Event::Wrote { .. } => {}
            _ => {
                if let Some(t) = &mut self.talk {
                    t.screen.chat.happened(session, h.clone());
                }
            }
        }
        false
    }

    /// After a rewind a session goes on as another one, with its intent.
    fn moved(&mut self, session: &str, to: &str, how: &str, h: &Happened) {
        let Some(t) = &mut self.talk else { return };
        let was_here = t.screen.chat.session == session;
        t.screen.chat.happened(session, h.clone());
        if !was_here || how == "fork" || t.screen.chat.session == session {
            return;
        }
        to.clone_into(&mut t.session);
        if self.view == View::Intent {
            to.clone_into(&mut self.of);
            self.from_there = Some(to.to_owned());
            self.fresh = true;
        }
    }

    pub fn answered(&mut self, to: To, answer: Result<Value, String>) {
        if let Some(n) = self.sent.iter().position(|s| *s == to) {
            self.sent.remove(n);
        }
        match to {
            To::Intents(a) => self.told(&a, answer),
            To::Sessions => {
                self.lists = false;
                if std::mem::take(&mut self.old_list) && self.is_open() {
                    self.list();
                }
                let list = answer.map(serde_json::from_value::<SessionList>);
                if let Ok(Ok(l)) = list {
                    self.sessions = l.sessions;
                    let place = self.place();
                    self.tree.with(&self.sessions);
                    self.keep_place(place);
                }
            }
            To::Archive { session, .. } => self.archived(session, answer),
            To::Stop(_) => {
                if let Err(why) = answer {
                    self.complain(why);
                }
            }
            To::Talk(n, a) => match &mut self.talk {
                Some(t) if t.number == n => t.screen.chat.answered(a, answer),
                // It was left before it was there.
                _ => {
                    if let (Ask::Open(_), Ok(v)) = (&a, &answer)
                        && let Some(s) = v["session"].as_str()
                    {
                        self.leave(n, s.to_owned());
                    }
                }
            },
        }
    }

    fn told(&mut self, a: &IntentAsk, answer: Result<Value, String>) {
        if *a == IntentAsk::Get {
            self.asked = false;
            if std::mem::take(&mut self.stale) {
                self.get();
            }
        }
        match (a, answer) {
            (IntentAsk::Get, Ok(v)) => {
                if let Ok(t) = serde_json::from_value(v) {
                    self.take(t);
                }
            }
            (IntentAsk::Add(_), Ok(v)) => {
                // The tree with the new one in it is on its way, and it can be opened without.
                if self.view == View::Tree && self.entry.is_none() {
                    self.open_intent(v["session"].as_str().unwrap_or_default());
                    self.fresh = true;
                }
                self.get();
            }
            // The session itself says it too.
            (IntentAsk::Undo { session }, Ok(v)) if *session != self.main || self.is_open() => {
                self.say(v["said"].as_str().unwrap_or_default());
            }
            // The line in the tree shows it.
            (IntentAsk::Run { on, .. }, Ok(_)) if self.view != View::Tree => {
                let n = self.tree.all.at_once.max(1);
                self.say(if *on {
                    format!("Agents take the ready intents now, {n} at once.")
                } else {
                    "No agent takes another intent. Those at work finish.".to_owned()
                });
            }
            (IntentAsk::AtOnce(n), Ok(_)) if self.view != View::Tree => {
                self.say(format!("{n} at once: {}.", small(AT_ONCE)));
            }
            (_, Ok(_)) => {}
            (_, Err(why)) => {
                let why = self.refused(a, why);
                self.complain(why);
                // What was shown as done at once wasn't.
                if *a != IntentAsk::Get {
                    self.get();
                }
            }
        }
    }

    fn take(&mut self, all: Intents) {
        let waits = self.waits().map(|w| (w.session.clone(), w.why.id.clone()));
        let place = self.place();
        self.tree.take(all);
        self.keep_place(place);
        // The same line of the inbox stays chosen.
        let inbox = &self.tree.all.inbox;
        let same = inbox
            .iter()
            .position(|w| Some((&w.session, &w.why.id)) == waits.as_ref().map(|w| (&w.0, &w.1)));
        self.at = same.unwrap_or(self.at).min(inbox.len().saturating_sub(1));
        if self.view == View::Intent {
            let there = self.tree.all.of(&self.of).is_some_and(|i| !i.archived);
            self.fresh &= !there;
            if !there && !self.fresh {
                let typed = self.entry.take().filter(|e| !e.is_title());
                let typed = typed.map(|e| e.editor.text().trim().to_owned());
                if let Some(text) = typed.filter(|t| !t.is_empty()) {
                    self.keep_words(self.of.clone(), &text);
                }
                self.go_back();
                // Whoever wrote there writes on for a moment, and it would be keys of the tree.
                self.seen.by_user = false;
                self.say("It is gone.");
            }
        }
    }

    /// The connection is another one.
    pub fn renew(&mut self) {
        let mut sent = std::mem::take(&mut self.sent);
        for w in std::mem::take(&mut self.out) {
            match w {
                Want::Ask(to) => sent.push(to),
                w => self.out.push(w),
            }
        }
        for to in sent {
            self.undone(to);
        }
        (self.asked, self.stale) = (false, false);
        (self.lists, self.old_list) = (false, false);
        if let Some(t) = &mut self.talk {
            if t.screen.chat.has_talk() {
                t.screen.chat.lost();
                t.screen.chat.reconnect();
            } else if !t.screen.chat.session.is_empty() {
                t.screen.chat.take_back_unsent();
                // One without a word in it would begin another session.
                let session = t.screen.chat.session.clone();
                self.wanted = Some((session, t.review.take()));
            }
        }
        self.get();
        if self.is_open() {
            self.list();
        }
    }

    /// What was written for a session and had no effect waits in its chat.
    fn keep_words(&mut self, session: String, text: &str) {
        let here = self.talk.as_mut().filter(|t| t.session == session);
        if let Some(t) = here.filter(|t| t.screen.chat.message().trim().is_empty()) {
            return t.screen.fill(text);
        }
        let d = self.drafts.entry(session).or_default();
        if !d.is_empty() {
            d.push('\n');
        }
        d.push_str(text);
    }

    /// Keeps what was written for something that isn't done, and gives what to say of it.
    fn refused(&mut self, a: &IntentAsk, why: String) -> String {
        let (IntentAsk::Reply { session, text, .. }
        | IntentAsk::Change {
            session,
            change: IntentChange::Text { text } | IntentChange::NotYet { text },
        }) = a
        else {
            return why;
        };
        if text.trim().is_empty() {
            return why;
        }
        self.keep_words(session.clone(), text);
        format!("{why} What you wrote waits in the chat of that session.")
    }

    /// The server that is gone never said that it did this.
    fn undone(&mut self, to: To) {
        match to {
            To::Intents(IntentAsk::Get) | To::Sessions | To::Talk(..) => {}
            // The question went with the server, and an agent isn't told twice. The words wait in
            // the chat.
            To::Intents(
                IntentAsk::Reply { session, text, .. }
                | IntentAsk::Change {
                    session,
                    change: IntentChange::NotYet { text },
                },
            ) => {
                self.keep_words(session, &text);
                self.say("The server ended before it had your words. They wait in the chat of that session.");
            }
            // Doing it twice changes nothing, or adds a draft that can be put away.
            To::Intents(
                IntentAsk::Add(_)
                | IntentAsk::Change { .. }
                | IntentAsk::AtOnce(_)
                | IntentAsk::Dealt { .. }
                | IntentAsk::Seen { .. },
            ) => self.out.push(Want::Ask(to)),
            To::Intents(_) | To::Archive { .. } | To::Stop(_) => {
                self.say("The server ended before that was done. Do it again if it has to be.");
            }
        }
    }

    /// What is left to do for the program around this.
    pub fn wants(&mut self, both: &mut Both) -> Vec<Want> {
        self.begin(&mut both.main);
        if self.is_open() {
            both.hide_questions();
            // What it waits for is in the inbox now.
            both.main.chat.sees(false);
        }
        self.away = both.main.away();
        if let Some(t) = &mut self.talk {
            t.screen.chat.cut.clone_from(&both.main.chat.cut);
        }
        self.do_effects();
        if let Some(t) = &mut self.talk
            && t.screen.chat.ready
            && let Some(of) = t.review.take()
        {
            t.screen.chat.read_sent(of);
        }
        self.do_effects();
        let asks = self.out.iter().filter_map(|w| match w {
            Want::Ask(To::Intents(IntentAsk::Get) | To::Sessions | To::Talk(..)) => None,
            Want::Ask(to) => Some(to.clone()),
            _ => None,
        });
        self.sent.extend(asks);
        std::mem::take(&mut self.out)
    }

    /// Does what the chat wants done.
    fn do_effects(&mut self) {
        let Some(t) = &mut self.talk else { return };
        let number = t.number;
        for e in t.screen.effects() {
            let Some(t) = &mut self.talk else { return };
            let c = &mut t.screen.chat;
            match e {
                // Work goes on where nobody watches it.
                Effect::Ask(Ask::Close(s)) => self.leave(number, s),
                Effect::Ask(Ask::Open(o)) if o.resume != t.session => {
                    self.stays = o.resume.is_empty();
                    if self.stays {
                        self.wanted = Some((t.session.clone(), None));
                    } else {
                        // It isn't what stands beside it any more.
                        self.open_session(&o.resume);
                    }
                    return;
                }
                Effect::Ask(a) => self.out.push(Want::Ask(To::Talk(number, a))),
                Effect::Copy(text) => self.out.push(Want::Copy(text)),
                Effect::Review(id) => c.read_review(id),
                Effect::PullChanges => c.read_pull(),
                Effect::Leave(_) => self.go_back(),
                Effect::Intents(w) => {
                    let by = c.session.clone();
                    self.wish(w, &by);
                }
                Effect::Inbox => self.open_inbox(),
                Effect::Agent { call, .. } => c.go_to_call(&call),
                Effect::App { link, says } => {
                    c.note(open_app(&link).map_or_else(|why| why, |()| says));
                }
                Effect::Beside(_)
                | Effect::Elsewhere { .. }
                | Effect::Machine(_)
                | Effect::Carry(_)
                | Effect::Pull(_)
                | Effect::KindPrompt(_)
                | Effect::Pair => c.flash("That only works in your conversation. Esc goes back."),
                Effect::Notify(_) | Effect::Remember(_) | Effect::Draft(_) | Effect::Put { .. } => {
                }
            }
        }
    }

    // ------------------------------------------------------------ the lines of the tree

    /// Lays the tree out anew after something in it changed.
    fn lay(&mut self) {
        let t = &self.tree.all;
        // How many are at work stands in the head already.
        self.runs = if t.ready() > 0 || !t.paused.is_empty() {
            run_line(t)
        } else {
            String::new()
        };
        let words = self.sought();
        self.rows = if words.is_empty() {
            self.tree.rows()
        } else {
            rows::found(&self.tree, &self.sessions, &words)
        };
    }

    /// The line that is chosen.
    fn chosen_row(&self) -> Option<usize> {
        let at = |r: &Row| r.id == self.tree.at && (r.through > 0) == self.through;
        self.rows.iter().position(at)
    }

    fn choose_row(&mut self, n: usize) {
        self.from_there = None;
        self.seen.by_user = true;
        if let Some(r) = self.rows.get(n.min(self.rows.len().saturating_sub(1))) {
            self.tree.at.clone_from(&r.id);
            self.through = r.through > 0;
        }
        self.follow = true;
    }

    /// Chooses a session, whatever is folded above it.
    fn choose(&mut self, id: &str) {
        self.tree.choose(id);
        self.through = false;
        self.lay();
    }

    fn step(&mut self, back: bool) {
        let last = self.rows.len().saturating_sub(1);
        self.choose_row(match self.chosen_row() {
            None if back => last,
            None => 0,
            Some(n) if back => n.saturating_sub(1),
            Some(n) => n + 1,
        });
    }

    /// Where the chosen line is, for [`Planner::keep_place`].
    fn place(&self) -> Option<(String, usize)> {
        Some((self.tree.at.clone(), self.chosen_row()?))
    }

    /// After the tree changed the same line stays chosen, or the one that is in its place now.
    fn keep_place(&mut self, was: Option<(String, usize)>) {
        self.lay();
        if let Some(id) = {
            self.from_there
                .take_if(|id| self.tree.all.get(id).is_some())
        } {
            return self.choose(&id);
        }
        let Some((id, n)) = was else {
            // Until the one that is waited for is there, the keys are about the first.
            if self.view == View::Tree && self.chosen_row().is_none() {
                let there = self.from_there.take();
                self.choose_row(0);
                self.from_there = there;
            }
            return;
        };
        self.tree.at = id;
        if self.chosen_row().is_none() {
            let follow = self.follow;
            self.choose_row(n);
            self.follow = follow;
            self.seen.by_user = false;
        }
    }

    // ------------------------------------------------------------ what can be done

    pub fn say(&mut self, what: impl Into<String>) {
        let what = what.into();
        if what.is_empty() {
            return;
        }
        if let Some(s) = self.front() {
            s.chat.flash(what);
        } else if self.is_open() {
            self.says = Some((what, self.now + SAYS));
        } else {
            self.out.push(Want::Say(what, false));
        }
    }

    /// Says that something couldn't be done.
    fn complain(&mut self, why: String) {
        if self.is_open() {
            self.say(why);
        } else {
            self.out.push(Want::Say(why, true));
        }
    }

    fn saying(&self) -> Option<&str> {
        let s = self.says.as_ref().filter(|s| self.now < s.1);
        s.map(|s| s.0.as_str())
    }

    /// Makes a change that shows at once. The server has the last word.
    fn change(&mut self, id: &str, change: IntentChange) {
        let now = self.now;
        let session = id.to_owned();
        if let Err(why) = self.tree.all.change(id, change.clone(), now) {
            let why = self.refused(&IntentAsk::Change { session, change }, why);
            return self.say(why);
        }
        self.lay();
        self.follow = true;
        self.seen.by_user = true;
        self.ask(IntentAsk::Change { session, change });
    }

    fn add(&mut self, title: &str, parent: &str, before: &str) {
        self.ask(IntentAsk::Add(NewIntent {
            title: title.trim().to_owned(),
            parent: parent.to_owned(),
            before: before.to_owned(),
            ..NewIntent::default()
        }));
    }

    /// The session that keys are about, outside the chat. It may have no intent.
    fn chosen(&self) -> Option<&Intent> {
        let id = match self.view {
            View::Tree if self.through => return None,
            View::Tree => &self.tree.at,
            View::Intent => &self.of,
            View::Inbox => &self.waits()?.session,
            View::Shut | View::Chat => return None,
        };
        self.tree.all.get(id)
    }

    /// The same with an intent.
    fn chosen_intent(&self) -> Option<&Intent> {
        self.chosen().filter(|i| !i.plain)
    }

    /// The chosen line of the inbox.
    fn waits(&self) -> Option<&Waiting> {
        self.tree.all.inbox.get(self.at)
    }

    /// What the chosen line waits for its user with, and the session that asks.
    fn why(&self) -> Option<(&Why, &str)> {
        if self.view == View::Inbox {
            return self.waits().map(|w| (&w.why, w.session.as_str()));
        }
        let i = self.chosen().filter(|i| i.stage == Stage::NeedsYou)?;
        let why = i.why.as_ref()?;
        // The chat beside an intent has its question.
        let there = self.view == View::Intent && foot::is_asked(why.kind);
        (!there).then_some((why, i.id.as_str()))
    }

    /// Answers the question in view with one of what there is to choose.
    fn answer(&mut self, nth: usize) {
        let Some((why, session)) = self.why() else {
            return;
        };
        let (session, question) = (session.to_owned(), why.id.clone());
        // Nobody allows what they haven't seen all of, or picks what they can't see.
        let unseen = match why.kind {
            WhyKind::Permission => nth == 0,
            _ => self.view == View::Inbox,
        };
        if unseen && self.cut {
            return match self.view {
                View::Inbox => self.open_waiting(false),
                _ => self.open_session(&session),
            };
        }
        let a = match (why.kind, why.choices.get(nth)) {
            (WhyKind::Question, Some(c)) => IntentAsk::Reply {
                session,
                question,
                text: c.label.clone(),
            },
            (WhyKind::Question, None) if nth == why.choices.len() => {
                self.entry = Some(Entry::new(Of::Answer { session, question }, ""));
                return;
            }
            (WhyKind::Permission, _) if nth < 2 => IntentAsk::Allow {
                session,
                question,
                yes: nth == 0,
            },
            _ => return,
        };
        self.answer_with(a);
    }

    /// Sends an answer, after which that question waits no more.
    fn answer_with(&mut self, a: IntentAsk) {
        if let IntentAsk::Reply { question, .. } | IntentAsk::Allow { question, .. } = &a {
            let t = &mut self.tree.all;
            t.inbox.retain(|w| w.why.id != *question);
            for i in &mut t.intents {
                if i.why.as_ref().is_some_and(|w| w.id == *question) {
                    (i.stage, i.why) = (Stage::Working, None);
                }
            }
            self.lay();
        }
        self.ask(a);
        self.at = self.at.min(self.waiting().saturating_sub(1));
    }

    /// The user is through with the chosen line: it is done, or was seen.
    fn agree(&mut self) {
        if let Some(id) = self.chosen_intent().map(|i| i.id.clone()) {
            self.tree.all.inbox.retain(|w| w.session != id);
            self.change(&id, IntentChange::Agree);
        } else if let Some(w) = self.waits().filter(|_| self.view == View::Inbox).cloned() {
            let session = w.session;
            self.ask(match &w.review {
                Some(r) => IntentAsk::Dealt {
                    session,
                    review: r.id,
                },
                None => IntentAsk::Seen { session },
            });
            self.tree.all.inbox.remove(self.at);
        }
        self.at = self.at.min(self.waiting().saturating_sub(1));
    }

    /// Opens what the chosen line of the inbox is about: the review if there is one and it is
    /// `reads`, and else the chat.
    fn open_waiting(&mut self, reads: bool) {
        let Some(w) = self.waits().cloned() else {
            return;
        };
        if self.tree.all.of(&w.session).is_some() {
            self.open_intent(&w.session);
        } else {
            self.go_to(View::Chat);
        }
        let review = w.review.filter(|_| reads);
        self.wanted = Some((w.session, review));
    }

    /// The session `id`, if an agent handed something off to it.
    fn handed(&self, id: &str) -> Option<&SessionEntry> {
        self.tree.session(id).filter(|s| s.how == "handed")
    }

    /// Whether the chosen one is at work on what an agent handed off to it.
    fn helps(&self) -> bool {
        let s = self.handed(&self.tree.at).filter(|_| !self.through);
        s.is_some_and(|s| s.working || s.asks)
    }

    /// Puts a session away. That is asked once where others go with it, and where something is at
    /// work; `sure` is there if it was asked, and says whether about that.
    fn archive(&mut self, id: String, sure: Option<bool>) {
        if id == self.main {
            return self.say("You are in this session. /archive there puts it away.");
        }
        let shows = |i: &&String| {
            let i = self.tree.all.get(i).filter(|i| !i.archived);
            i.is_some_and(|i| !i.plain || !self.tree.session(&i.id).is_some_and(is_through))
        };
        let under = self.tree.all.family(&id)[1..].iter().filter(shows).count();
        if under > 0 && sure.is_none() {
            let under = plural(under, "session");
            self.say(format!("x again puts it away, with {under} under it."));
            self.at_chat &= self.view != View::Intent;
            self.sure = Some((id, false));
            return;
        }
        self.out.push(Want::Ask(To::Archive {
            session: id,
            force: sure == Some(true),
        }));
    }

    fn archived(&mut self, session: String, answer: Result<Value, String>) {
        let a: Archived = match answer.map(serde_json::from_value) {
            Ok(Ok(a)) => a,
            Ok(Err(e)) => return self.complain(e.to_string()),
            Err(why) => return self.complain(why),
        };
        if !a.busy.is_empty() {
            let who = match &a.busy[..] {
                [one] => format!("\"{one}\" is at work or waits for you"),
                all => format!("{} are at work or wait for you", all.len()),
            };
            self.say(format!("x again puts it away, though {who}."));
            if self.at_chat && self.view == View::Intent {
                self.at_chat = false;
            }
            self.sure = Some((session, true));
            return;
        }
        if self.view == View::Intent && self.of == session {
            self.go_back();
        }
        self.say(match a.sessions.len() {
            0 | 1 => "Put away. /archived has it.".to_owned(),
            n => format!("Put {} away. /archived has them.", plural(n, "session")),
        });
        self.get();
        if self.is_open() {
            self.list();
        }
    }

    /// Moves the chosen one among the others.
    fn shift(&mut self, to: KeyCode) {
        let Some(i) = self.chosen_intent() else {
            return;
        };
        let (id, parent) = (i.id.clone(), i.parent.clone());
        let t = &self.tree.all;
        let shown = |i: &&Intent| !i.archived;
        let all: Vec<&str> = t.under(&parent).filter(shown).map(|i| &*i.id).collect();
        let at = all.iter().position(|a| *a == id).unwrap_or(0);
        let after = |id: &str| {
            let above = t.get(id).map_or("", |i| &i.parent);
            let mut next = t.under(above).skip_while(|i| i.id != id).skip(1);
            next.next().map_or("", |i| &i.id)
        };
        let to = match to {
            KeyCode::Up if at > 0 => (parent.as_str(), all[at - 1]),
            KeyCode::Down if at + 1 < all.len() => (parent.as_str(), after(all[at + 1])),
            KeyCode::Right if at > 0 => (all[at - 1], ""),
            KeyCode::Left if !parent.is_empty() => {
                (t.get(&parent).map_or("", |i| &i.parent), after(&parent))
            }
            _ => return,
        };
        let (parent, before) = (to.0.to_owned(), to.1.to_owned());
        self.change(&id, IntentChange::Move { parent, before });
        self.choose(&id);
    }

    fn ready(&mut self, under: bool) {
        let Some(i) = self.chosen_intent() else {
            return;
        };
        let id = i.id.clone();
        if i.stage == Stage::Done {
            self.change(&id, IntentChange::Reopen);
        } else if i.text.is_empty() {
            self.entry = Some(Entry::new(Of::Text { id, ready: true }, ""));
        } else {
            self.change(&id, IntentChange::Ready { under });
        }
    }

    fn turn_run(&mut self, on: bool) {
        self.tree.all.run = on;
        self.tree.all.paused.clear();
        self.lay();
        let env = self.env.clone();
        self.ask(IntentAsk::Run { on, env });
    }

    fn allow_at_once(&mut self, n: u64) {
        let n = n.max(1);
        if self.tree.all.at_once != n || !self.is_open() {
            self.tree.all.at_once = n;
            self.ask(IntentAsk::AtOnce(n));
        }
    }

    fn undo(&mut self, session: &str) {
        let session = session.to_owned();
        self.ask(IntentAsk::Undo { session });
    }

    fn start_or_stop(&mut self) {
        let Some(i) = self.chosen_intent() else {
            return;
        };
        let session = i.id.clone();
        if i.stage == Stage::Working {
            self.ask(IntentAsk::Stop { session });
        } else {
            let env = self.env.clone();
            self.ask(IntentAsk::Start { session, env });
        }
    }

    // ------------------------------------------------------------ keys and the mouse

    pub fn paste(&mut self, text: &str) {
        if let Some(e) = &mut self.entry {
            e.insert(text);
            self.mind_search();
        } else if let Some(s) = self.front() {
            s.paste(text);
        }
    }

    pub fn key(&mut self, k: KeyEvent) -> Act {
        if k.kind == KeyEventKind::Release {
            return Act::Nothing;
        }
        let said = self.says.take();
        if self.entry.is_some() {
            self.entry_key(k);
            return Act::Nothing;
        }
        if let Some(s) = self.front() {
            let c = &s.chat;
            let plain = c.menu.is_none() && c.opened_paste().is_none() && !s.shows_keys;
            if k.code == KeyCode::Esc && plain && s.editor.is_empty() && !s.close_opened() {
                self.go_back();
                return Act::Nothing;
            }
            return match s.key(k) {
                Act::Other => {
                    self.at_chat = self.view == View::Chat;
                    Act::Nothing
                }
                Act::Over | Act::Pair | Act::Follow => Act::Nothing,
                act => act,
            };
        }
        if std::mem::take(&mut self.begun) && k.code == KeyCode::Char('o') {
            self.at_chat = self.talk.is_some();
            return Act::Nothing;
        }
        if k.modifiers.contains(KeyModifiers::CONTROL) {
            match k.code {
                KeyCode::Char('l') => return Act::Repaint,
                KeyCode::Char('z') => return Act::Suspend,
                KeyCode::Char('c') => self.go_back(),
                KeyCode::Char('x') => self.begun = true,
                _ => {}
            }
            return Act::Nothing;
        }
        if self.acts(k.code) && !self.is_meant() {
            self.says = said.filter(|_| self.sure.is_some());
            if self.says.is_none() {
                self.say(TOO_SOON);
            }
            return Act::Nothing;
        }
        let sure = self.sure.take();
        if k.modifiers.contains(KeyModifiers::SHIFT)
            && let KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right = k.code
        {
            if self.view != View::Inbox {
                self.shift(k.code);
            }
            return Act::Nothing;
        }
        if self.does(k.code) {
            self.act(k.code, sure);
        } else {
            self.look_around(k.code);
        }
        Act::Nothing
    }

    /// Does what one of the keys at the foot stands for. `sure` is the session that was asked about
    /// before it was put away.
    fn act(&mut self, k: KeyCode, sure: Option<(String, bool)>) {
        let id = self.chosen().map(|i| i.id.clone());
        match (k, id) {
            (KeyCode::Esc, _) => self.go_back(),
            (KeyCode::Enter, _) if self.view == View::Inbox => self.open_waiting(true),
            (KeyCode::Tab | KeyCode::Enter, _) if self.view == View::Intent => {
                self.at_chat = self.talk.is_some();
            }
            (KeyCode::Enter, _) if self.through => self.turn_through(),
            (KeyCode::Enter, Some(id)) => self.open_session(&id),
            (KeyCode::Char('c'), _) => self.open_waiting(false),
            (KeyCode::Char('i'), _) => self.open_inbox(),
            (KeyCode::Char('/'), _) => {
                self.entry = Some(Entry::new(Of::Find, ""));
            }
            (KeyCode::Char('a'), _) => self.begin_adding(),
            (KeyCode::Char('e'), Some(id)) => {
                let text = self.tree.all.get(&id).map_or("", |i| &i.text);
                self.entry = Some(Entry::new(Of::Text { id, ready: false }, text));
            }
            (KeyCode::Char('o'), Some(id)) => {
                let text = self.own_prompt(&id).map_or("", |p| &p.text);
                self.entry = Some(Entry::new(Of::Prompt(id), text));
            }
            (KeyCode::Char('t'), Some(id)) => {
                let title = self.tree.all.get(&id).map_or("", title_of);
                self.entry = Some(Entry::new(Of::Title(id), title));
            }
            (KeyCode::Char('r'), _) => self.ready(false),
            (KeyCode::Char('R'), _) => self.ready(true),
            (KeyCode::Char('d'), Some(id)) => self.change(&id, IntentChange::Draft),
            (KeyCode::Char('u'), Some(id)) => self.undo(&id),
            (KeyCode::Char('x'), Some(id)) if self.helps() => {
                self.out.push(Want::Ask(To::Stop(id)));
            }
            (KeyCode::Char('x'), Some(id)) => {
                self.archive(id.clone(), sure.filter(|s| s.0 == id).map(|s| s.1));
            }
            (KeyCode::Char('s'), _) => self.start_or_stop(),
            (KeyCode::Char('p'), _) => self.turn_run(!self.tree.all.run),
            (KeyCode::Char('+' | '='), _) => self.allow_at_once(self.tree.all.at_once + 1),
            (KeyCode::Char('-'), _) => {
                self.allow_at_once(self.tree.all.at_once.saturating_sub(1));
            }
            (KeyCode::Char('y'), _) => self.agree(),
            (KeyCode::Char('n'), Some(id)) => {
                self.entry = Some(Entry::new(Of::NotYet(id), ""));
            }
            (KeyCode::Char('?'), _) => self.all_keys = !self.all_keys,
            (KeyCode::Char(c @ '1'..='9'), _) => self.answer(c as usize - '1' as usize),
            _ => {}
        }
    }

    /// The keys that only go through what is in view.
    fn look_around(&mut self, k: KeyCode) {
        match (self.view, k) {
            (View::Tree, KeyCode::PageUp | KeyCode::PageDown) => {
                let now = self.chosen_row().unwrap_or(0);
                self.choose_row(if k == KeyCode::PageUp {
                    now.saturating_sub(10)
                } else {
                    now + 10
                });
            }
            (_, KeyCode::PageUp) => self.scroll(8, true),
            (_, KeyCode::PageDown) => self.scroll(8, false),
            (View::Tree, k) => self.walk(k),
            (View::Inbox, KeyCode::Up) => self.choose_waiting(self.at.saturating_sub(1)),
            (View::Inbox, KeyCode::Down) => self.choose_waiting(self.at + 1),
            (View::Intent, KeyCode::Up | KeyCode::Down) => self.scroll(1, k == KeyCode::Up),
            _ => {}
        }
    }

    fn choose_waiting(&mut self, to: usize) {
        self.at = to.min(self.waiting().saturating_sub(1));
        self.seen.by_user = true;
        self.follow = true;
        self.down = 0;
    }

    fn walk(&mut self, k: KeyCode) {
        self.follow = true;
        let Some(n) = self.chosen_row() else {
            return self.step(false);
        };
        let (deep, open) = (self.rows[n].deep, self.rows[n].open);
        match k {
            KeyCode::Up => self.step(true),
            KeyCode::Down => self.step(false),
            KeyCode::Home => self.choose_row(0),
            KeyCode::End => self.choose_row(usize::MAX),
            KeyCode::Left if open == Some(true) => self.fold(true),
            // To the one it stands under.
            KeyCode::Left => {
                if let Some(n) = self.rows[..n].iter().rposition(|r| r.deep < deep) {
                    self.choose_row(n);
                }
            }
            KeyCode::Right if self.through => self.turn_through(),
            KeyCode::Right if open == Some(false) => self.fold(false),
            KeyCode::Right if open == Some(true) => self.choose_row(n + 1),
            _ => {}
        }
    }

    /// Hides what stands under the chosen one, or shows it.
    fn fold(&mut self, folded: bool) {
        let at = self.tree.at.clone();
        self.tree.fold(&at, folded);
        self.lay();
    }

    /// Shows the hand-offs one by one that the chosen line stands for, or no more.
    fn turn_through(&mut self) {
        let at = self.tree.at.clone();
        self.tree.turn_through(&at);
        self.lay();
    }

    fn scroll(&mut self, by: usize, up: bool) {
        self.follow = false;
        // No line of what waits is passed over unseen.
        let by = match self.view {
            View::Inbox => by.min(self.room.max(1)),
            _ => by,
        };
        let at = match self.view {
            View::Tree => &mut self.from,
            _ => &mut self.down,
        };
        // Drawing keeps it within what there is.
        *at = if up { at.saturating_sub(by) } else { *at + by };
    }

    pub fn mouse(&mut self, mut m: MouseEvent) {
        let at = Position::new(m.column, m.row);
        if self.chat_area.contains(at)
            && let Some(t) = &mut self.talk
        {
            if matches!(m.kind, MouseEventKind::Down(_)) {
                self.at_chat = true;
            }
            m.column -= self.chat_area.x;
            m.row -= self.chat_area.y;
            return t.screen.mouse(m);
        }
        match m.kind {
            MouseEventKind::ScrollUp => self.scroll(3, true),
            MouseEventKind::ScrollDown => self.scroll(3, false),
            MouseEventKind::Down(MouseButton::Left) => {
                let hit = { self.hits.iter() }
                    .find(|h| h.holds(at))
                    .map(|h| h.what.clone());
                match hit {
                    Some(what) => self.click(what),
                    None if self.view == View::Intent => self.at_chat = false,
                    None => {}
                }
            }
            _ => {}
        }
    }

    pub fn draw(&mut self, buf: &mut Buffer, theme: &Theme) -> Option<Position> {
        self.hits.clear();
        self.chat_area = Rect::ZERO;
        let area = buf.area;
        if area.width < 12 || area.height < 6 {
            if self.is_open() {
                put(buf, area, &Line::of("Too small", QUIET), theme);
                self.seen = Seen::default();
                self.hide_question();
            }
            return None;
        }
        self.notice();
        match self.view {
            View::Shut => None,
            View::Tree => self.draw_tree(buf, area, theme),
            View::Inbox => self.draw_inbox(buf, area, theme),
            View::Intent | View::Chat => self.draw_intent(buf, area, theme),
        }
    }
}

/// `text` as it goes on in a sentence.
fn small(text: &str) -> String {
    let mut all = text.chars();
    let first = all.next().map(char::to_lowercase);
    first.into_iter().flatten().chain(all).collect()
}
