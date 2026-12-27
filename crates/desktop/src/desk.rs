//! What the app is at, and what changes it: a reducer over the saved sessions and those that are
//! open, each of which is a [`Chat`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use cheaphand_client::{News, Question, ShowIt};
use cheaphand_protocol::{
    About, AboutChange, AgentMode, Attachment, AttachmentKind, Command, Event, IntentTo,
    NoteChange, OpenSession, Permissions, Pulled, Review, SessionEntry, SettingView, SettingsView,
    Spot, Stands, pull_of,
};
use cheaphand_view::{
    Ask, Body, Chat, Effect as Wish, History, KindPick, KindWish, Leaving, Menu, Pick, Wanted,
    Which, app_link,
};
use serde_json::{Value, json};
use tca::{Effect, Reducer};

use crate::aside::{Changed, Head, Page, PageOf, Palette, Purpose, Reading};
use crate::beside::{Beside, Kid, What};
use crate::carry::Carrying;
use crate::changes::spot_of;
use crate::drafts::{Drafts, Place};
use crate::intents::{Deed, Plan};
use crate::machines::{Fleet, read_list, short};
use crate::pair::{Pair, Pairing};
use crate::screen::Terminal;
use crate::shells::Typing;
use crate::subs::{Of, Where};
use crate::tree::{Group, Machine};
use crate::world::{Link, World};
use cheaphand_view::settings::LOOKS;

/// How many sessions stay open that nobody looks at and that have nothing to do.
const WARM: usize = 6;
/// How often the list of sessions is asked for again, since other windows make some too.
const RELIST: Duration = Duration::from_secs(15);

/// How long what isn't sent yet may wait to be written down.
const JOT: Duration = Duration::from_millis(400);

/// What a part of a message box is to be replaced with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Put {
    pub at: Range<usize>,
    pub text: String,
}

/// An open session.
pub struct Talk {
    pub id: u64,
    pub chat: Chat,
    /// Changes when the message box is to be filled with the chat's draft.
    pub refill: u64,
    /// What a part of the message box is to be replaced with, as the user could have done it, and
    /// how often there was such a thing.
    pub put: Option<Put>,
    pub puts: u64,
    /// The session that this one is to stand under, until the server knows.
    pub parent: String,
    /// The session whose draft is in the box.
    drafts: String,
    /// The second conversation, while there is one.
    pub beside: Option<Beside>,
    /// The chats beside it that are put away, to go on with them.
    pub kept: Vec<Beside>,
    pub kids: Vec<Kid>,
    /// Whether the intent shows whole.
    pub intent_open: bool,
    /// Why comments couldn't be sent.
    pub unsent_why: String,
    /// The files as the session left them.
    pub changed: Changed,
    /// What of it is to show once the session is there.
    wants: Option<Of>,
    /// When the user last looked, counted in switches.
    shown: u64,
    /// The one that waits for this one's pull request, and shows until it is there.
    wanted_by: u64,
}

/// How things stand with the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Linked {
    Starting,
    Up,
    Failed(String),
}

pub struct Desk {
    pub talks: Vec<Talk>,
    /// The one in view, which always is one of them.
    pub front: u64,
    /// The last name whose definition was asked for from elsewhere than the page with it.
    pub define: Option<Define>,
    /// What a command that was sent is to do, once the message box is done with it.
    soon: Vec<Action>,
    pub linked: Linked,
    pub sessions: Vec<SessionEntry>,
    /// Changes with the list, and when it was made.
    pub listed: u64,
    pub listed_at: u64,
    pub sidebar: bool,
    pub panel: bool,
    pub sought: String,
    /// Only sessions that stand like this show.
    pub only: Option<Group>,
    /// The other machines whose sessions show, and the one that only shows; this one has no name.
    pub machines: Vec<Machine>,
    pub machine: Option<String>,
    /// The machine that a session was last begun on, and those that `ssh` knows by a name.
    pub last_on: String,
    pub ssh_names: Vec<String>,
    /// What `ssh` asks, each with the machine that it is about.
    pub questions: Vec<(String, Question)>,
    /// When the list of each machine came.
    pub(crate) heard: HashMap<String, u64>,
    /// Parts and sessions whose insides don't show.
    folded: HashSet<String>,
    /// Changes with those.
    pub folds: u64,
    pub palette: Option<Palette>,
    /// Every session of the machine in view, those of other programs too, as they were when the box
    /// was opened. Only the box shows them.
    pub everywhere: Vec<SessionEntry>,
    /// What is looked for among the archived sessions, while those are in view.
    pub archive: Option<String>,
    /// A session on its way to another machine, and the one that it is to stand under there.
    pub(crate) lands_under: Option<(String, String)>,
    /// The session that the window begins with, or empty for a new one.
    first: String,
    /// One that another window wants to have shown, until it is known which machines there are.
    to_show: Option<ShowIt>,
    /// The settings of this computer, by which the window looks whatever session is in view.
    pub own: Vec<SettingView>,
    /// The page with the settings is in view.
    pub settings: Option<SettingsPage>,
    pub page: Option<Page>,
    /// The intents and the inbox.
    pub plan: Plan,
    /// The pages that were left, each with its conversation, the last one at the end.
    pub(crate) pages: Vec<(u64, Page)>,
    /// Where the user is, and where they were before.
    pub(crate) here: Where,
    pub(crate) was: Where,
    pub pair: Pair,
    pub noted: Vec<(u64, Result<(), String>)>,
    /// The checkouts to pick one of.
    pub checkouts: Vec<String>,
    /// The person's own shells, and which of them shows of each session.
    pub terminals: Vec<Terminal>,
    pub terminal: HashMap<String, u64>,
    /// What came of a shell before the answer that it is there.
    pub(crate) early: Vec<(String, Event)>,
    /// A terminal that is only closed if the user says so, since something runs in it.
    pub closing: Option<(u64, String)>,
    /// What is kept about sessions that aren't saved yet.
    pub(crate) fresh: Vec<(String, About)>,
    /// Changes with everything that may show.
    pub rev: u64,
    active: bool,
    /// The end of the conversation in view shows.
    pub at_end: bool,
    opening: OpenSession,
    pub home: String,
    /// What waits for a connection.
    held: Vec<(u64, String, Ask)>,
    pub(crate) last: u64,
    shows: u64,
    /// What isn't sent yet, for the next time, and whether that is about to be written down.
    pub drafts: Drafts,
    jots: bool,
    pub(crate) jotted: bool,
    /// The sessions whose message box was looked after already.
    refilled: HashSet<String>,
    /// The user wants to pick a folder with the system's own dialog.
    pub browses: bool,
    /// And to see this one.
    pub opens: Option<String>,
}

/// How far the page with the settings is unfolded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsPage {
    pub more: bool,
    /// The one that is being written, by its part of the page and its key.
    pub writes: Option<(String, String)>,
    /// What is looked for among all of them.
    pub sought: String,
    /// The kind of chat whose page is open, and whether all that is sent shows there.
    pub kind: Option<String>,
    pub sent: bool,
    /// It was opened for the kinds of chats, and goes to where they are.
    pub at_kinds: bool,
}

/// Something done to the session in view.
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    Typed {
        text: String,
        caret: usize,
    },
    /// A long text is pasted, for which a word stands in the message box.
    Pasted(Arc<str>),
    /// Files that were pasted or dropped go into the box.
    Files(Vec<PathBuf>),
    /// Opens the pasted text of a word, which ends there in the box.
    OpenPaste {
        word: String,
        at: usize,
    },
    ClosePaste,
    /// Puts the text that is open into the message box, or takes it out.
    PutPaste {
        whole: bool,
    },
    Submit {
        queue: bool,
    },
    Complete,
    Choose,
    PickAt(usize),
    /// Sets this level of a line of the list, which stays.
    SetLevel {
        at: usize,
        level: usize,
    },
    /// The same for how much context a model gets.
    SetSize {
        at: usize,
        size: usize,
    },
    /// The next level of the chosen line, or the one before.
    Turn {
        back: bool,
    },
    /// The next size of the chosen line.
    TurnSize,
    /// Stops what this line of the list of what is at work is about, or the chosen one.
    StopOne(Option<usize>),
    /// Shows the sessions of one source.
    Source(usize),
    Step {
        back: bool,
    },
    /// What is looked for in the list.
    Seek(String),
    Escape,
    /// Something was done that isn't a second Escape.
    Calm,
    /// Leaves the list, and nothing else.
    CloseMenu,
    Stop,
    Recall {
        back: bool,
    },
    Earlier,
    Answer(usize),
    StepAnswer {
        back: bool,
    },
    /// Writes something to go with the chosen answer.
    Amend,
    /// The other times that an answer can hold for: the next one, or this of the answer `at`.
    TurnAnswer {
        back: bool,
    },
    SetScope {
        at: usize,
        scope: usize,
    },
    /// The next of several questions that are asked at once, or the one before.
    TurnPage {
        back: bool,
    },
    GoToPage(usize),
    /// Ticks the chosen answer, where several can be.
    Tick,
    /// Gives no answer, and says so.
    Decline,
    /// Opens or folds the entry with this key.
    Fold(u64),
    NextMode,
    NextPermissions,
    Mode(AgentMode),
    Permissions(Permissions),
    /// A slash command, without the message box.
    Slash(String),
    /// Takes back what waits.
    Unqueue(Which),
    /// Sends what is typed and what waits right now.
    Force,
    /// Sends what waits, and leaves alone what is being written.
    SendWaiting,
    CopyEntry(u64),
    /// Puts back what a pill holds.
    Uncompact(String),
    Copy(String, String),
    Background,
    /// Puts the beginning of a search into the message box.
    Find,
    /// The place that was found is in view.
    Revealed,
    /// The user comes near the first of what is here of the session, and wants to see its begin.
    NearsBegin,
    Begin,
}

impl Do {
    /// Whether it is about the list in view.
    fn is_for_menu(&self) -> bool {
        matches!(
            self,
            Self::Choose
                | Self::Complete
                | Self::PickAt(_)
                | Self::SetLevel { .. }
                | Self::SetSize { .. }
                | Self::Turn { .. }
                | Self::TurnSize
                | Self::Source(_)
                | Self::Step { .. }
                | Self::Seek(_)
                | Self::Escape
                | Self::CloseMenu
        )
    }
}

/// A name whose definition is wanted from elsewhere than the page with the code.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Define {
    /// Counts them.
    pub at: u64,
    pub root: String,
    pub path: String,
    pub line: u32,
    /// Where it starts in the line, in bytes.
    pub col: u32,
    pub word: String,
}

#[derive(Debug, Clone)]
pub enum Action {
    /// Shows where a name is defined, on the page with the code of its checkout.
    Define(Define),
    DefineIn(Define, Result<Value, String>),
    Start,
    Link(Link),
    Answered {
        talk: u64,
        machine: String,
        ask: Box<Ask>,
        answer: Result<Value, String>,
    },
    Relist,
    /// Whether the end of the conversation in view shows.
    AtEnd(bool),
    /// Marks a session as unread, or as read.
    Unread {
        session: String,
        on: bool,
    },
    /// All sessions of a machine, for the box over the window.
    Everywhere {
        machine: String,
        answer: Result<Value, String>,
    },
    Listed {
        machine: String,
        answer: Result<Value, String>,
    },
    /// Opens a session, or the pull request that it is about, in the GitHub Copilot app.
    App(String),
    Deleted(Result<Value, String>),
    /// Time went by.
    Tick,
    /// The user looks at the window, or away from it.
    Active(bool),
    /// A new session, in this folder or the one in view.
    New(Option<String>),
    /// Puts a session away with those under it, or brings them back.
    Away {
        session: String,
        on: bool,
    },
    /// Asks whether to delete a session, with what would be lost.
    Remove(String),
    Rename {
        session: String,
        title: String,
    },
    /// Tells the person something for a moment.
    Say(String),
    /// What can be done with a session of the tree.
    Row(String),
    /// The button for a new session at the top: asks where, if there is a choice.
    Add,
    /// A new session under this one, with nothing in it yet, where that one works.
    Under(String),
    /// A new session on this machine.
    On(String),
    /// A saved session.
    Go {
        session: String,
        cwd: String,
    },
    /// One that another window wants to have shown here.
    Show(ShowIt),
    /// An open one.
    Front(u64),
    Delete(Vec<String>),
    Sidebar,
    Panel,
    Search(String),
    /// Shows the archived sessions in place of the conversation, or closes them.
    Archive,
    SeekArchive(String),
    SeekSettings(String),
    Only(Group),
    /// The other machines, and how they can be reached.
    Machines(Vec<Machine>),
    /// Where the last session was begun, and the names that `ssh` knows.
    Places {
        last: String,
        names: Vec<String>,
    },
    Fleet(Fleet),
    /// Something about another machine.
    Far(String, News),
    /// A session that goes to one.
    Carry(Carrying),
    /// Shows only what is on this machine, or everything again.
    OnlyOn(String),
    /// Folds or opens a part or a session of the tree, or a part of the panel.
    Fold(String),
    Change {
        session: String,
        change: AboutChange,
    },
    Changed {
        session: String,
        answer: Result<Value, String>,
    },
    /// Goes back to the box that this one was opened from, or closes it.
    LeavePalette,
    /// Opens the box, or closes it.
    Palette(Option<Purpose>),
    Words(String),
    StepOffer {
        back: bool,
    },
    Take(usize),
    /// Shows the diff of a pull request, read again if it was.
    Pull {
        attachment: Attachment,
        again: bool,
    },
    PullRead {
        session: String,
        id: u64,
        answer: Result<Value, String>,
    },
    /// Shows what a turn changed, by the key of its entry.
    Changes(u64),
    /// Shows all that the session in view changed.
    SessionChanges,
    /// Opens what the agent sent for review, by its attachment, or the last of it with 0.
    Review(u64),
    ReviewRead {
        session: String,
        id: u64,
        answer: Result<Value, String>,
    },
    /// The one with this title, or else the last.
    ReviewNamed(String),
    /// Goes to the comments that wait.
    Unsent,
    ClosePage,
    /// Goes to a session, or to something that belongs to it.
    Into {
        session: String,
        cwd: String,
        of: Of,
    },
    /// Shows the conversation of the session in view, and nothing else of it.
    Alone,
    /// Back to where the user was before.
    WayBack,
    Pair(Pairing),
    /// Shows all that is changed in the checkout of the session, or asks in which one.
    AllChanges,
    Checkouts(Result<Value, String>),
    Checkout(String),
    CheckoutRead {
        root: String,
        answer: Result<Value, String>,
    },
    /// Something about the comments on the page. With `send` the agent gets that one right away.
    Note {
        ticket: u64,
        change: NoteChange,
        send: bool,
    },
    /// Gives the session's agent all comments that it doesn't have yet.
    SendNotes,
    /// The comments as they are after one of those, or why it wasn't done.
    Noted {
        session: String,
        ticket: u64,
        answer: Result<Value, String>,
        /// Why the comment wasn't sent, though it is kept.
        unsent: Option<String>,
    },
    /// Opens the shells of the session in view, or folds them away.
    Terminals,
    NewTerminal,
    FrontTerminal(u64),
    CloseTerminal(u64),
    /// Something of the terminal in view, or of the server about one.
    Terminal(Typing),
    /// A shell wrote this.
    Shell {
        id: u64,
        bytes: Vec<u8>,
    },
    Do(Do),
    /// Gives a command as if it had been typed, or writes its name where it asks for more.
    Command {
        name: String,
        asks: bool,
    },
    /// Opens a second conversation beside the one in view, or closes it.
    Beside(Option<What>),
    /// Goes to a session by its id.
    Visit(String),
    /// Leaves it: from a sub-agent of a sub-agent up to that one, and otherwise altogether.
    Back,
    /// The sub-agent before or after the one that is open.
    NextTo {
        back: bool,
    },
    /// Gives the session in view an answer of the side chat, by the key of its entry.
    SendOver(u64),
    /// Something done to that one.
    DoBeside(Do),
    /// Its owner wants to write the intent in the box.
    WriteIntent,
    /// The chat is to make an intent of what was said in it.
    MakeIntent,
    /// The intent that is being worked out reads like this now, and whether the box knows it.
    Intend {
        text: String,
        typed: bool,
    },
    /// Holds the session in view to the intent beside it, and closes that.
    PinIntent,
    /// Does this with the intent of the session in view.
    Intent(IntentTo),
    /// Shows the whole intent, or its line.
    ShowIntent,
    /// A new session about this pull request, which is checked out for it.
    OpenPull(String),
    /// Asks whether to put the comments on GitHub that the agent doesn't have, with their text.
    PostNotes,
    /// Shows the changes of the pull request that the session in view is about.
    PullChanges,
    /// Has the session in view work in this folder, or in one of its own. One in which something
    /// was said stays where it is, and a new one takes its place.
    InFolder(Option<String>),
    /// Picks the folder with the system's own dialog, or has done so.
    Browse(bool),
    /// Opens a folder in the program that the system has for those, or has done so.
    OpenFolder(Option<String>),
    /// A comment is being written there.
    Jot {
        at: Place,
        text: String,
    },
    /// Writes down what isn't sent yet.
    KeepDrafts,
    /// Opens the page with the settings, or closes it.
    Settings,
    MoreSettings,
    WriteSetting(Option<(String, String)>),
    /// Opens the page of a kind of chat, or goes back to all settings.
    Kind(Option<String>),
    /// Shows all that is sent with it, or folds that.
    KindSent,
    /// The models to pick its own from.
    KindModel(String),
    /// Changes something about it, or without a value takes that back.
    SetKind {
        name: String,
        key: String,
        value: Option<String>,
    },
    /// Adds one that starts from `of`, or with `models` what that goes by with those.
    AddKind {
        of: String,
        name: String,
        models: String,
    },
    RemoveKind(String),
    /// Nothing takes the setting back to what it is by itself.
    SetSetting {
        key: String,
        value: String,
    },
    /// What the settings of this computer are now, for a session that is on another.
    OwnSettings(Result<Value, String>),
    /// Something about the intents or the inbox.
    Intents(Deed),
}

impl Desk {
    pub fn new(cwd: &str, home: &str, opening: OpenSession) -> Self {
        let mut d = Self {
            talks: Vec::new(),
            front: 0,
            linked: Linked::Starting,
            sessions: Vec::new(),
            listed: 0,
            listed_at: 0,
            sidebar: true,
            panel: false,
            sought: String::new(),
            only: None,
            machines: Vec::new(),
            machine: None,
            last_on: String::new(),
            ssh_names: Vec::new(),
            questions: Vec::new(),
            heard: HashMap::new(),
            folded: HashSet::new(),
            folds: 0,
            palette: None,
            everywhere: Vec::new(),
            archive: None,
            lands_under: None,
            first: String::new(),
            to_show: None,
            own: Vec::new(),
            settings: None,
            page: None,
            plan: Plan::default(),
            pages: Vec::new(),
            here: Where::default(),
            was: Where::default(),
            define: None,
            soon: Vec::new(),
            pair: Pair::default(),
            noted: Vec::new(),
            checkouts: Vec::new(),
            terminals: Vec::new(),
            terminal: HashMap::new(),
            early: Vec::new(),
            closing: None,
            fresh: Vec::new(),
            rev: 0,
            active: true,
            at_end: false,
            opening,
            home: home.to_owned(),
            held: Vec::new(),
            last: 0,
            shows: 0,
            drafts: Drafts::default(),
            jots: false,
            jotted: false,
            refilled: HashSet::new(),
            browses: false,
            opens: None,
        };
        let talk = d.make(cwd, "");
        d.front = talk;
        d
    }

    /// Has the window begin with this session, unless it is empty.
    pub fn begin_with(&mut self, session: &str) {
        session.clone_into(&mut self.first);
    }

    /// Adds a talk that has no session yet.
    pub(crate) fn make(&mut self, cwd: &str, host: &str) -> u64 {
        self.last += 1;
        self.shows += 1;
        let mut chat = Chat::new(cwd, &self.home_on(host), self.opening.clone());
        chat.now = { self.talks.iter() }.map(|t| t.chat.now).max().unwrap_or(0);
        host.clone_into(&mut chat.host);
        if let Some(m) = self.machine_of(host).filter(|_| !self.is_up(host)) {
            chat.cut = Some(m.why.clone());
        }
        chat.keys_help = crate::keys::help();
        chat.has_page = true;
        self.talks.push(Talk {
            id: self.last,
            chat,
            refill: 1,
            put: None,
            puts: 0,
            parent: String::new(),
            drafts: String::new(),
            beside: None,
            kept: Vec::new(),
            kids: Vec::new(),
            intent_open: false,
            unsent_why: String::new(),
            changed: Changed::default(),
            shown: self.shows,
            wants: None,
            wanted_by: 0,
        });
        self.last
    }

    /// Whether what is inside of something shows.
    pub fn shows(&self, key: &str) -> bool {
        !self.folded.contains(key)
    }

    pub fn talk(&self, id: u64) -> Option<&Talk> {
        self.talks.iter().find(|t| t.id == id)
    }

    /// The chat with this id beside another, open or put away.
    fn chat_beside(&mut self, id: u64) -> Option<&mut Chat> {
        let all = self.talks.iter_mut();
        let mut all = all.flat_map(|t| t.beside.iter_mut().chain(&mut t.kept));
        let b = all.find(|b| b.id == id)?;
        Some(&mut b.chat)
    }

    pub(crate) fn talk_mut(&mut self, id: u64) -> Option<&mut Talk> {
        self.talks.iter_mut().find(|t| t.id == id)
    }

    /// Whether this is the id of a conversation that is open, on its own or beside another.
    pub fn has_pane(&self, id: u64) -> bool {
        let kid = |t: &Talk| t.kids.iter().any(|k| k.id == id);
        let chat = |t: &Talk| t.beside.iter().chain(&t.kept).any(|b| b.id == id);
        let beside = |t: &Talk| chat(t) || kid(t);
        self.talks.iter().any(|t| t.id == id || beside(t))
    }

    /// The session in view.
    pub fn in_view(&self) -> &Talk {
        self.talk(self.front).unwrap_or(&self.talks[0])
    }

    /// Its id, which is known while it is still being opened for a review.
    fn session_in_view(&self) -> &str {
        let open = &self.in_view().chat.session;
        match &self.plan.reviews {
            Some(w) if open.is_empty() => &w.session,
            _ => open,
        }
    }

    pub(crate) fn in_view_mut(&mut self) -> &mut Talk {
        let at = self.talks.iter().position(|t| t.id == self.front);
        &mut self.talks[at.unwrap_or(0)]
    }

    /// Whether the list in view belongs to the conversation beside the one in view.
    pub fn picks_beside(&self) -> bool {
        let b = self.in_view().beside.as_ref();
        b.is_some_and(Beside::picks)
    }

    /// The conversation whose list is in view, if there is any.
    pub fn picking(&self) -> &Chat {
        let t = self.in_view();
        match &t.beside {
            Some(b) if self.picks_beside() => &b.chat,
            _ => &t.chat,
        }
    }

    /// What sessions are to have in their environment.
    pub(crate) fn env(&self) -> &BTreeMap<String, String> {
        &self.opening.env
    }

    /// The user looks at `id`.
    pub(crate) fn show(&mut self, id: u64) {
        if self.front != id {
            self.at_end = false;
        }
        self.turn_to(None);
        self.front = id;
        self.palette = None;
        self.archive = None;
        self.settings = None;
        self.plan.inbox = false;
        self.plan.reviews = None;
        self.shows += 1;
        let shows = self.shows;
        if let Some(t) = self.talk_mut(id) {
            t.shown = shows;
        }
        self.look();
    }

    /// Tells each chat whether it is looked at.
    pub(crate) fn look(&mut self) {
        // What waits in a chat that a page lies over stands in the inbox.
        let (front, active) = (self.front, self.active && !self.plan.inbox);
        for t in &mut self.talks {
            let looked = active && t.id == front;
            t.chat.look(looked);
        }
    }

    /// All sessions of a machine go by the same settings, also those that didn't ask for them.
    fn settings_are(&mut self, host: &str, answer: &Value) {
        let Ok(now) = serde_json::from_value::<SettingsView>(answer.clone()) else {
            return;
        };
        for t in self.talks.iter_mut().filter(|t| t.chat.host == host) {
            t.sides().for_each(|b| b.chat.settings.clone_from(&now));
            t.chat.settings.clone_from(&now);
        }
        if host.is_empty() {
            self.own = now.settings;
        }
    }

    /// How this window is to look.
    pub fn looks(&self, key: &str) -> &str {
        let s = self.own.iter().find(|s| s.key == key);
        s.map_or("", |s| &s.value)
    }

    /// Takes over what is kept about a session.
    fn keep(&mut self, session: &str, about: About) {
        self.listed += 1;
        if let Some(s) = self.sessions.iter_mut().find(|s| s.id == session) {
            s.about = about;
        } else if let Some(f) = self.fresh.iter_mut().find(|f| f.0 == session) {
            f.1 = about;
        } else {
            self.fresh.push((session.to_owned(), about));
        }
    }

    /// What the agent of a session sent for review: the attachment with this id, or the last one
    /// that was sent with 0.
    pub fn review_of(&self, session: &str, id: u64) -> Option<(&Attachment, &Review)> {
        let all = self.about(session).attachments.iter();
        let all = all.filter_map(|a| Some((a, a.review.as_deref()?)));
        if id == 0 {
            return { all }.max_by_key(|(_, r)| r.sent);
        }
        { all }.find(|(a, _)| a.id == id)
    }

    /// Where the pull request of the page is checked out, if its files are there as it has them.
    fn checkout_of_pull(&self, read: Option<&Value>) -> String {
        let c = &self.in_view().chat;
        let url = self.page.as_ref().map(|p| p.url.as_str());
        let here = c.pull.as_ref().filter(|p| Some(&*p.url()) == url);
        let same = here.is_some_and(|p| read.is_some_and(|v| v["head"] == p.head.as_str()));
        if same { c.cwd.clone() } else { String::new() }
    }

    /// The line of the page's diff that stands there.
    pub fn code_at(&self, at: &Spot) -> String {
        let Some(Page {
            state: Reading::There(c),
            ..
        }) = &self.page
        else {
            return String::new();
        };
        let is = |l: &&crate::changes::Line| spot_of(&c.files[l.file].name, l).as_ref() == Some(at);
        let line = c.lines.iter().find(is);
        line.map(|l| l.text.clone()).unwrap_or_default()
    }

    /// Keeps what the session in view changed in step with the files, and a page that shows it.
    fn mind_changed(&mut self) {
        let t = self.in_view_mut();
        if t.changed.take(&t.chat) {
            let text = t.changed.text.clone();
            if let Some(p) = self.page.as_mut().filter(|p| p.of == PageOf::Session) {
                p.show(&text);
            }
        }
    }

    /// Gives the page its diff once the conversation has it, and has it read again when there is
    /// more. Gives the checkout to read.
    fn mind_page(&mut self) -> Option<PageOf> {
        let front = self.front;
        let session = self.session_in_view().to_owned();
        let sent = self.page.as_ref().and_then(|p| match p.of {
            PageOf::Review(id) => Some(self.review_of(&session, id)?.1.sent),
            _ => None,
        });
        let c = &mut self.talks.iter_mut().find(|t| t.id == front)?.chat;
        let p = self.page.as_mut()?;
        let last = c.entries.iter().rev().find(|e| e.changed());
        let seen = (last.map_or(0, |e| e.key), c.busy);
        let was = std::mem::replace(&mut p.seen, seen);
        match &p.of {
            PageOf::Pull(_) | PageOf::Session => None,
            PageOf::Checkout(_) | PageOf::Review(_) => {
                let again = sent.is_some_and(|at| at != p.head.at);
                p.head.at = sent.unwrap_or(p.head.at);
                let more = again || seen.0 != was.0 || (was.1 && !seen.1);
                more.then(|| p.of.clone())
            }
            PageOf::Turn(key) => {
                let at = c.entries.iter().position(|e| e.key == *key)?;
                let Body::Changed { turn, diff, .. } = &c.entries[at].body else {
                    return None;
                };
                let later = seen.0 != *key && (p.follows || !c.notes.is_empty());
                if later {
                    if let Some((of, text, n)) = &c.since_turn
                        && of == turn
                        && *n > p.read
                    {
                        let n = *n;
                        p.show(text);
                        p.read = n;
                        p.about = "with what came after".to_owned();
                    }
                    if was.0 != seen.0 || !p.follows {
                        p.follows = true;
                        c.want_since(at);
                    }
                } else if matches!(p.state, Reading::Waits) && !diff.is_empty() {
                    p.show(diff);
                    p.read = c.since_turn.as_ref().map_or(0, |s| s.2);
                }
                None
            }
        }
    }

    /// Whether this only goes on with what is written in a session that isn't in view, so that
    /// nothing has to be drawn.
    fn is_unseen(&self, a: &Action) -> bool {
        let (Action::Link(Link::Happened(session, h)) | Action::Far(_, News::Happened(session, h))) =
            a
        else {
            return false;
        };
        let writes = matches!(
            h.event,
            Event::Delta { .. } | Event::Thinking { .. } | Event::ToolOutput { .. }
        );
        let t = self.in_view();
        let beside = t.beside.as_ref().map(|b| &b.chat);
        writes
            && std::iter::once(&t.chat)
                .chain(beside)
                .all(|c| c.session != *session)
    }

    /// Whether something in view moves by itself, so that it is to be drawn again soon.
    pub fn moves(&self) -> bool {
        // One that waits for its user stands still until it has its answer.
        let works = |c: &Chat| {
            let starts = !c.ready && !c.ended && !c.session.is_empty();
            let lists = c.menu.as_ref().is_some_and(|m| m.works) || c.agents_at_work() > 0;
            let waits = c.compacting || c.flashed().is_some();
            c.busy && c.questions.is_empty() || starts || lists || waits
        };
        let t = self.in_view();
        works(&t.chat) || t.beside.as_ref().is_some_and(|b| works(&b.chat))
    }

    /// How long until then. Nobody sees more than the seconds of a window that isn't in front.
    pub const fn pace(&self) -> Duration {
        Duration::from_millis(if self.active { 100 } else { 1000 })
    }
}

/// Carries out what is done to a [`Desk`].
pub struct Desking {
    pub world: World,
}

impl Reducer for Desking {
    type State = Desk;
    type Action = Action;

    fn reduce(&self, d: &mut Desk, action: Action) -> Effect<Action> {
        if !d.is_unseen(&action) {
            d.rev += 1;
        }
        let now = self.world.desktop.now();
        for t in &mut d.talks {
            t.chat.tick(now);
            for b in t.beside.iter_mut().chain(&mut t.kept) {
                b.chat.tick(now);
            }
        }
        let more = self.act(d, action);
        let more = Effect::merge([more, self.show_wanted(d)]);
        let wanted = d.in_view().chat.setting("pair").to_owned();
        d.pair.mind_setting(&wanted);
        for t in &mut d.talks {
            // What stands beside belongs to the session that it was opened from.
            t.mind_sides();
            t.mind_intent();
        }
        for t in &mut d.talks {
            // Beside the changes only the answers to comments on them show.
            let shows = d.archive.is_none()
                && !d.plan.inbox
                && match d.page {
                    None => d.at_end && d.settings.is_none(),
                    Some(_) => t.chat.answers_comments(),
                };
            t.chat.sees(shows && t.id == d.front);
            // What only now comes into view takes no key or click that was for what was there.
            let there = t.id == d.front;
            let bare = d.page.is_none() && d.settings.is_none() && d.archive.is_none();
            // A list stands in its place, unless it is that of the pane beside, or a pasted text does.
            let picks = t.chat.menu.is_some() && !t.beside.as_ref().is_some_and(Beside::picks);
            let covered = picks || t.chat.opened_paste().is_some();
            t.chat.shows_question(there && bare && !covered);
            if let Some(b) = &mut t.beside {
                b.chat.shows_question(there);
            }
            for b in &mut t.kept {
                b.chat.shows_question(false);
            }
        }
        d.mind_place();
        d.mind_changed();
        let files = self.ask_changed(d);
        let page = d
            .mind_page()
            .map_or_else(Effect::none, |of| self.read_page(d, &of));
        let looked = self.look_at_review(d);
        let wishes = self.carry_out(d);
        let looks = self.mind_pair(d);
        let jots = d.mind_drafts();
        Effect::merge([more, page, looked, files, wishes, looks, jots])
    }
}

impl Desking {
    /// Has the server tell what the session in view changed, which comes as an event. It is asked
    /// for unseen, so a server that doesn't know says so to nobody.
    fn ask_changed(&self, d: &mut Desk) -> Effect<Action> {
        let t = d.in_view_mut();
        if !t.changed.wants(&t.chat) {
            return Effect::none();
        }
        let params = json!({"session": t.chat.session, "turn": "", "since": true});
        let answer = self.call(d.host_in_view(), "session.diff", params);
        Effect::future(async move {
            let _ = answer.await;
            Action::Tick
        })
    }

    /// Shows what was wanted of the session in view, once that is there.
    fn show_wanted(&self, d: &mut Desk) -> Effect<Action> {
        let t = d.in_view_mut();
        let there = !t.chat.session.is_empty();
        match t.wants.take_if(|_| there) {
            Some(Of::Review(id)) => return self.act(d, Action::Review(id)),
            Some(Of::Beside(what)) => self.put_beside(d, Some(what)),
            Some(Of::Talk) => self.put_beside(d, None),
            None => {}
        }
        Effect::none()
    }

    pub(crate) fn act(&self, d: &mut Desk, action: Action) -> Effect<Action> {
        match action {
            Action::Start => {
                d.look();
                d.drafts = self.world.desktop.drafts();
                let first = std::mem::take(&mut d.first);
                self.begin(d, d.front, &first);
                let server = self.world.server.clone();
                return Effect::run(move |tell| server.link(tell));
            }
            Action::Link(l) => return self.link(d, "", l),
            Action::Far(machine, news) => return self.news(d, &machine, news),
            Action::Fleet(it) => return self.with_fleet(d, it),
            Action::Carry(it) => return self.with_carry(d, it),
            Action::Intents(it) => return self.with_intents(d, it),
            Action::Places { last, names } => (d.last_on, d.ssh_names) = (last, names),
            Action::Answered {
                talk,
                machine: host,
                ask,
                answer,
            } => {
                // What an old connection didn't answer was asked again.
                if !d.takes(&host) {
                    return Effect::none();
                }
                if matches!(*ask, Ask::Settings { .. } | Ask::Set { .. })
                    && let Ok(v) = &answer
                {
                    if host.is_empty() {
                        self.mind_list(d, v);
                    }
                    d.settings_are(&host, v);
                    if let Some(s) = d.to_show.take() {
                        self.show(d, s);
                    }
                }
                if let Some(t) = d.talk_mut(talk) {
                    let opens = matches!(
                        *ask,
                        Ask::Open(_) | Ask::Archive { .. } | Ask::Delete { .. }
                    );
                    let gone = match &*ask {
                        Ask::Delete { session } if answer.is_ok() => session.clone(),
                        _ => String::new(),
                    };
                    let pull =
                        matches!(*ask, Ask::OpenPull(_)).then(|| answer.as_ref().err().cloned());
                    let by = t.wanted_by;
                    t.chat.answered(*ask, answer);
                    if let Some(why) = pull {
                        return self.pull_came(d, talk, by, why, &host);
                    }
                    let open = |t: &&Talk| !gone.is_empty() && t.chat.session == gone;
                    if let Some(id) = d.talks.iter().find(open).map(|t| t.id) {
                        self.forget(d, id);
                    }
                    d.sessions.retain(|s| gone.is_empty() || s.id != gone);
                    d.jotted |= !gone.is_empty() && d.drafts.forget(&gone);
                    let sure = |d: &Desk| d.in_view().chat.menu.as_ref().is_some_and(|m| m.sure);
                    if d.front == talk && sure(d) {
                        self.choose(d);
                    }
                    if opens {
                        return self.list(d, &host);
                    }
                } else if let Some(c) = d.chat_beside(talk) {
                    c.answered(*ask, answer);
                }
            }
            Action::Relist => {
                return if d.active { self.list_all(d) } else { again() };
            }
            Action::Listed { machine, answer } => {
                // A list that can't be had stays as it was.
                if let Some(list) = answer.ok().and_then(read_list) {
                    let now = self.world.desktop.now();
                    d.listed_on(&machine, list, now);
                    d.heard.insert(machine.clone(), now);
                    if machine.is_empty() {
                        d.listed_at = now;
                    }
                }
                return if machine.is_empty() {
                    again()
                } else {
                    Effect::none()
                };
            }
            Action::App(session) => {
                let pull = d.about(&session).pull.as_ref().map(|p| p.name.clone());
                let link = app_link(&session, pull.as_deref());
                let title = d.title_of(&session);
                let c = &mut d.in_view_mut().chat;
                match self.world.desktop.open_app(&link) {
                    Ok(()) => c.flash(format!("Opening \"{title}\" in the GitHub Copilot app.")),
                    Err(why) => c.note(why),
                }
            }
            Action::Deleted(r) => {
                if let Err(why) = r {
                    d.in_view_mut().chat.error(why);
                }
                return self.list_all(d);
            }
            Action::Tick => {}
            Action::AtEnd(on) => d.at_end = on,
            Action::Unread { session, on } => {
                let c = &mut d.in_view_mut().chat;
                if on && c.session == session {
                    c.mark_unread();
                } else {
                    c.ask_about(Ask::Unread { session, on });
                }
            }
            Action::Active(on) => {
                d.active = on;
                d.look();
                if on {
                    return self.list_all(d);
                }
            }
            Action::Away { session, on } => {
                let title = format!("\"{}\"", d.title_of(&session));
                d.in_view_mut().chat.ask_about(Ask::Archive {
                    session,
                    title,
                    on,
                    force: false,
                });
            }
            Action::Remove(session) => {
                let title = format!("\"{}\"", d.title_of(&session));
                let ask = Ask::Losses { session, title };
                d.archive = None;
                d.in_view_mut().chat.ask_about(ask);
            }
            Action::Rename { session, title } => {
                let cwd = d.entry_of(&session).map(|s| s.cwd.clone());
                self.go(d, &session, &cwd.unwrap_or_default());
                d.in_view_mut().chat.command(&format!("rename {title}"));
            }
            Action::Say(text) => d.in_view_mut().chat.flash(text),
            Action::Row(session) => {
                d.palette = Some(Palette {
                    purpose: Purpose::Row,
                    of: session,
                    text: String::new(),
                    at: 0,
                    before: None,
                });
            }
            Action::New(cwd) => self.new_talk(d, cwd, "", ""),
            Action::Add => {
                if d.machines.is_empty() {
                    self.new_talk(d, None, "", "");
                } else {
                    return self.act(d, Action::Palette(Some(Purpose::New)));
                }
            }
            Action::Under(session) => {
                let open = d.talks.iter().find(|t| t.chat.session == session);
                let cwd = open.map(|t| t.chat.cwd.clone());
                let cwd = cwd.or_else(|| d.entry_of(&session).map(|s| s.cwd.clone()));
                let host = d.host_of(&session);
                self.new_talk(d, cwd, &session, &host);
                if !d.shows(&session) {
                    return self.act(d, Action::Fold(session));
                }
            }
            Action::On(machine) => {
                self.new_talk(d, None, "", &machine);
                d.last_on = machine;
            }
            Action::Go { session, cwd } => self.go(d, &session, &cwd),
            Action::Show(s) => self.show(d, s),
            Action::Front(id) => {
                if d.talk(id).is_some() {
                    d.show(id);
                }
            }
            Action::Delete(sessions) => {
                let open = |t: &Talk| sessions.contains(&t.chat.session);
                let shut: Vec<_> = d.talks.iter().filter(|t| open(t)).map(|t| t.id).collect();
                for id in shut {
                    self.shut(d, id);
                }
                let mut by: HashMap<String, Vec<String>> = HashMap::new();
                for s in sessions {
                    by.entry(d.host_of(&s)).or_default().push(s);
                }
                let gone: Vec<&String> = by.values().flatten().collect();
                for s in &gone {
                    d.jotted |= d.drafts.forget(s);
                }
                d.sessions.retain(|s| !gone.contains(&&s.id));
                d.listed += 1;
                let all = by.iter().map(|(host, sessions)| {
                    let gone = json!({"sessions": sessions});
                    let answer = self.call(host, "session.delete", gone);
                    Effect::future(async move { Action::Deleted(answer.await) })
                });
                return Effect::merge(all.collect::<Vec<_>>());
            }
            Action::Sidebar => d.sidebar = !d.sidebar,
            Action::Panel if d.intent_in_view().is_some() => d.plan.shut = !d.plan.shut,
            Action::Panel => d.panel = !d.panel,
            Action::Search(text) => d.sought = text,
            Action::Archive => {
                d.settings = None;
                d.plan.inbox = false;
                d.archive = if d.archive.is_none() {
                    Some(String::new())
                } else {
                    None
                };
            }
            Action::SeekArchive(text) => {
                if d.archive.is_some() {
                    d.archive = Some(text);
                }
            }
            Action::Only(group) => {
                d.only = if d.only == Some(group) {
                    None
                } else {
                    Some(group)
                };
            }
            Action::Fold(key) => {
                d.folds += 1;
                if !d.folded.remove(&key) {
                    d.folded.insert(key);
                }
            }
            Action::Machines(all) => {
                d.folds += 1;
                d.machines = all;
                return self.list_all(d);
            }
            Action::OnlyOn(name) => {
                d.folds += 1;
                d.machine = if d.machine.as_ref() == Some(&name) {
                    None
                } else {
                    Some(name)
                };
            }
            Action::Change { session, change } => {
                if session.is_empty() {
                    let c = &mut d.in_view_mut().chat;
                    c.flash("This session is still starting. Try again in a moment.");
                    return Effect::none();
                }
                let params = json!({"session": session, "change": change});
                let answer = self.call(&d.host_of(&session), "about.change", params);
                return Effect::future(async move {
                    Action::Changed {
                        session,
                        answer: answer.await,
                    }
                });
            }
            Action::Changed { session, answer } => {
                let read = answer.and_then(|v| {
                    serde_json::from_value::<About>(v).map_err(|e| format!("about.change: {e}."))
                });
                match read {
                    Ok(about) => d.keep(&session, about),
                    Err(why) => d.in_view_mut().chat.flash(why),
                }
            }
            Action::Palette(purpose) => {
                let of = d.palette.take().map(|p| p.of).unwrap_or_default();
                let goes = purpose == Some(Purpose::Go);
                // The name it has is there to change.
                let text = match purpose {
                    Some(Purpose::Rename) if of.is_empty() => d.name_of(&d.in_view().chat.session),
                    Some(Purpose::Rename) => d.name_of(&of),
                    _ => String::new(),
                };
                d.palette = purpose.map(|purpose| Palette {
                    purpose,
                    of,
                    text,
                    at: 0,
                    before: None,
                });
                if goes {
                    return self.list_everywhere(d);
                }
            }
            Action::LeavePalette => {
                d.palette = d.palette.take().and_then(|p| p.before).map(|p| *p);
            }
            Action::Everywhere { machine, answer } => {
                if let Some(mut all) = answer.ok().and_then(read_list) {
                    for s in &mut all {
                        machine.clone_into(&mut s.host);
                    }
                    d.everywhere = all;
                }
            }
            Action::Words(text) => {
                if let Some(p) = &mut d.palette
                    && p.text != text
                {
                    (p.text, p.at) = (text, 0);
                }
            }
            Action::StepOffer { back } => {
                let n = d.offers().len();
                if let Some(p) = &mut d.palette
                    && n > 0
                {
                    p.at = (p.at + if back { n - 1 } else { 1 }) % n;
                }
            }
            Action::Take(at) => {
                let mut offers = d.offers();
                if at < offers.len() {
                    // One that asks for more does so about the same session.
                    let Some(mut was) = d.palette.take() else {
                        return Effect::none();
                    };
                    was.at = at;
                    let go = offers.swap_remove(at).go;
                    if let [Action::Palette(Some(_))] = go[..] {
                        d.palette = Some(was.clone());
                    }
                    let go = go.into_iter().map(|a| self.act(d, a));
                    let go = Effect::merge(go.collect::<Vec<_>>());
                    if let Some(p) = &mut d.palette {
                        p.follows(was);
                    }
                    return go;
                }
            }
            Action::Pull { attachment, again } => {
                let id = attachment.id;
                let params = json!({"url": attachment.target, "again": again});
                let is = pull_of(&attachment.target);
                d.turn_to(Some(Page {
                    head: Head {
                        number: is.as_ref().map_or(0, |p| p.1),
                        pull: is
                            .map(|(repo, n)| format!("{repo}#{n}"))
                            .unwrap_or_default(),
                        status: "open".to_owned(),
                        ..Head::default()
                    },
                    url: attachment.target,
                    ..Page::new(PageOf::Pull(id), &attachment.name, &attachment.about)
                }));
                let session = d.in_view().chat.session.clone();
                let answer = self.call(d.host_in_view(), "pull.read", params);
                return Effect::future(async move {
                    Action::PullRead {
                        session,
                        id,
                        answer: answer.await,
                    }
                });
            }
            Action::PullRead {
                session,
                id,
                answer,
            } => {
                if d.in_view().chat.session != session {
                    return Effect::none();
                }
                let here = d.checkout_of_pull(answer.as_ref().ok());
                if let Some(p) = &mut d.page
                    && p.of == PageOf::Pull(id)
                {
                    match answer {
                        Ok(v) => {
                            let text = |k: &str| v[k].as_str().unwrap_or_default();
                            p.show(text("diff"));
                            let r: Pulled = serde_json::from_value(v.clone()).unwrap_or_default();
                            let state = r.about.split(" · ").next().unwrap_or_default();
                            state.to_lowercase().clone_into(&mut p.head.status);
                            if !r.title.is_empty() {
                                p.title = r.title;
                            }
                            p.head = Head {
                                by: r.by,
                                at: 0,
                                body: r.body,
                                branch: r.branch,
                                base: r.base,
                                commits: r.commits,
                                commit: r.head,
                                ..std::mem::take(&mut p.head)
                            };
                            p.root = here;
                        }
                        Err(why) => p.state = Reading::Failed(why),
                    }
                }
            }
            Action::Changes(key) => {
                let c = &mut d.in_view_mut().chat;
                if let Some(at) = c.entries.iter().position(|e| e.key == key) {
                    c.want_diff(at);
                    let last = c.entries.iter().rev().find(|e| e.changed());
                    let is_last = last.is_some_and(|e| e.key == key);
                    let page = Page {
                        follows: is_last,
                        seen: (key, c.busy),
                        ..Page::new(PageOf::Turn(key), "What changed", "")
                    };
                    d.turn_to(Some(page));
                }
            }
            Action::SessionChanges => {
                let text = d.in_view().changed.text.clone();
                let p = Page::new(PageOf::Session, "What changed", "in this session");
                d.turn_to(Some(p));
                if let Some(p) = &mut d.page {
                    p.show(&text);
                }
            }
            Action::AllChanges => {
                let cwd = d.in_view().chat.cwd.clone();
                let answer = self.call(d.host_in_view(), "review.list", json!({"cwd": cwd}));
                return Effect::future(async move { Action::Checkouts(answer.await) });
            }
            Action::Checkouts(answer) => {
                let all = answer.and_then(|v| {
                    serde_json::from_value::<Vec<String>>(v["checkouts"].clone())
                        .map_err(|e| e.to_string())
                });
                match all {
                    Ok(all) if all.is_empty() => {
                        let why = "There is no Git checkout in this folder.";
                        d.in_view_mut().chat.flash(why);
                        // Then it is only known what a turn changed.
                        let last = d.in_view().chat.entries.iter().rev().find(|e| e.changed());
                        if let Some(key) = last.map(|e| e.key) {
                            return self.act(d, Action::Changes(key));
                        }
                    }
                    Ok(mut all) if all.len() == 1 => {
                        return self.act(d, Action::Checkout(all.remove(0)));
                    }
                    Ok(all) => {
                        d.checkouts = all;
                        return self.act(d, Action::Palette(Some(Purpose::Checkout)));
                    }
                    Err(why) => d.in_view_mut().chat.flash(why),
                }
            }
            Action::Define(g) => {
                let cwd = d.in_view().chat.cwd.clone();
                let answer = self.call(d.host_in_view(), "review.list", json!({"cwd": cwd}));
                return Effect::future(async move { Action::DefineIn(g, answer.await) });
            }
            Action::DefineIn(g, answer) => {
                let all = answer.and_then(|v| {
                    serde_json::from_value::<Vec<String>>(v["checkouts"].clone())
                        .map_err(|e| e.to_string())
                });
                let at = std::path::Path::new(&d.in_view().chat.cwd).join(&g.path);
                let within = |root: String| {
                    let path = at.strip_prefix(&root).ok()?.to_str()?.to_owned();
                    Some((root, path))
                };
                // The innermost one that it is in.
                let found = all.map(|all| {
                    let there = all.into_iter().filter_map(within);
                    there.max_by_key(|f| f.0.len())
                });
                match found {
                    Ok(Some((root, path))) => {
                        let at = d.define.as_ref().map_or(1, |g| g.at + 1);
                        d.define = Some(Define {
                            at,
                            root: root.clone(),
                            path,
                            ..g
                        });
                        return self.act(d, Action::Checkout(root));
                    }
                    Ok(None) => {
                        let why = "This file is in no Git checkout, so nothing leads on from it.";
                        d.in_view_mut().chat.flash(why);
                    }
                    Err(why) => d.in_view_mut().chat.flash(why),
                }
            }
            Action::Checkout(root) => {
                let about = cheaphand_text::tilde(&root, &d.in_view().chat.home);
                d.palette = None;
                let page = Page::new(PageOf::Checkout(root.clone()), "All changes", &about);
                d.turn_to(Some(page));
                if let Some(p) = &mut d.page {
                    "You".clone_into(&mut p.head.by);
                    "open".clone_into(&mut p.head.status);
                }
                let _ = d.mind_page();
                return self.read_page(d, &PageOf::Checkout(root));
            }
            Action::Review(id) => {
                let session = d.in_view().chat.session.clone();
                let Some(a) = d.review_of(&session, id).map(|r| r.0.clone()) else {
                    d.in_view_mut()
                        .chat
                        .flash("There is no review in this session.");
                    return Effect::none();
                };
                return self.show_review(d, &a);
            }
            Action::ReviewNamed(title) => {
                let all = &d.about(&d.in_view().chat.session).attachments;
                let of = |a: &&Attachment| a.review.is_some() && a.name == title;
                let id = all.iter().find(of).map_or(0, |a| a.id);
                return self.act(d, Action::Review(id));
            }
            Action::ReviewRead {
                session,
                id,
                answer,
            } => {
                if d.session_in_view() != session {
                    return Effect::none();
                }
                let now = d
                    .review_of(&session, id)
                    .map(|(a, r)| (a.name.clone(), r.body.clone()));
                if let Some(p) = &mut d.page
                    && p.of == PageOf::Review(id)
                {
                    if let Some((title, body)) = now {
                        (p.title, p.head.body) = (title, body);
                    }
                    p.read_or(answer, &mut Vec::new());
                }
            }
            Action::Unsent => {
                let t = &d.in_view().chat;
                let waits = t.notes.iter().find(|t| t.stands == Stands::Unsent);
                let root = waits.map(|t| t.root.clone()).unwrap_or_default();
                let about = d.about(&t.session);
                let sent = about.attachments.iter().find(|a| {
                    a.kind == AttachmentKind::Review && (root.is_empty() || a.target == root)
                });
                let go = match (sent.map(|a| a.id), &t.pull) {
                    (Some(id), _) => Action::Review(id),
                    (None, Some(_)) => Action::PullChanges,
                    _ if root.is_empty() => Action::AllChanges,
                    _ => Action::Checkout(root),
                };
                return self.act(d, go);
            }
            Action::CheckoutRead { root, answer } => {
                if let Some(p) = &mut d.page
                    && p.of == PageOf::Checkout(root)
                {
                    let mut said = Vec::new();
                    p.read_or(answer, &mut said);
                    for why in said {
                        d.in_view_mut().chat.flash(why);
                    }
                }
            }
            Action::ClosePage => self.close_page(d),
            Action::Into { session, cwd, of } => {
                self.go(d, &session, &cwd);
                d.in_view_mut().wants = Some(of);
            }
            Action::Alone => {
                d.show(d.front);
                self.put_beside(d, None);
            }
            Action::WayBack => {
                let all = d.way_back().into_iter().map(|a| self.act(d, a));
                return Effect::merge(all.collect::<Vec<_>>());
            }
            Action::Pair(it) => d.pair.act(it),
            Action::Note {
                ticket,
                change,
                send,
            } => {
                let session = d.in_view().chat.session.clone();
                let id = match &change {
                    NoteChange::Reply { id, .. } if send => Some(*id),
                    _ => None,
                };
                let server = self.world.server.clone();
                let host = d.host_in_view().to_owned();
                let params = json!({"session": session, "change": change});
                let answer = server.call(&host, "notes.change", params);
                return Effect::future(async move {
                    let mut answer = answer.await;
                    let mut unsent = None;
                    if let (Ok(_), Some(id)) = (&answer, id) {
                        let params = json!({"session": session, "only": id});
                        match server.call(&host, "notes.send", params).await {
                            Ok(v) => answer = Ok(v),
                            Err(why) => unsent = Some(why),
                        }
                    }
                    Action::Noted {
                        session,
                        ticket,
                        answer,
                        unsent,
                    }
                });
            }
            Action::SendNotes => {
                let session = d.in_view().chat.session.clone();
                if d.in_view().unsent() == 0 {
                    return Effect::none();
                }
                let params = json!({"session": session});
                let answer = self.call(d.host_in_view(), "notes.send", params);
                return Effect::future(async move {
                    let (answer, unsent) = match answer.await {
                        Ok(v) => (Ok(v), None),
                        Err(why) => (Ok(Value::Null), Some(why)),
                    };
                    Action::Noted {
                        session,
                        ticket: 0,
                        answer,
                        unsent,
                    }
                });
            }
            Action::Noted {
                session,
                ticket,
                answer,
                unsent,
            } => {
                let of = d.talks.iter_mut().find(|t| t.chat.session == session);
                if let Some(t) = of {
                    if let Ok(v) = &answer
                        && let Ok(all) = serde_json::from_value(v["threads"].clone())
                    {
                        t.chat.notes_are(all);
                    }
                    t.unsent_why = unsent.unwrap_or_default();
                }
                if ticket == 0 {
                    self.comments_went(d, !d.in_view().unsent_why.is_empty());
                }
                d.noted.push((ticket, answer.map(|_| ())));
                // They are taken note of at once.
                let old = d.noted.len().saturating_sub(16);
                d.noted.drain(..old);
            }
            Action::Terminals => {
                let session = d.in_view().chat.session.clone();
                if d.terminal.remove(&session).is_none() {
                    match d.terminals.iter().find(|t| t.session == session) {
                        Some(t) => {
                            d.terminal.insert(session, t.id);
                        }
                        None => return self.new_terminal(d),
                    }
                }
            }
            Action::NewTerminal => return self.new_terminal(d),
            Action::FrontTerminal(id) => {
                let session = d.in_view().chat.session.clone();
                d.terminal.insert(session, id);
            }
            Action::CloseTerminal(id) => return self.close_terminal(d, id),
            Action::Terminal(it) => return self.with_terminal(d, it),
            Action::Shell { id, bytes } => {
                if let Some(t) = d.terminals.iter_mut().find(|t| t.id == id) {
                    t.screen.write(&bytes);
                }
            }
            // The list of the pane beside goes first while there is one.
            Action::Do(it) if it.is_for_menu() && d.picks_beside() => {
                do_beside(d.in_view_mut(), it);
            }
            Action::Do(it) => {
                if let Do::Typed { text, .. } = &it {
                    let t = d.in_view_mut();
                    let new = t.chat.draft() != text;
                    if let Some(b) = &mut t.beside {
                        b.chat.menu.take_if(|m| m.typed || new);
                    }
                }
                self.do_it(d, it);
            }
            Action::Command { name, asks } => self.command(d, &name, asks),
            Action::Beside(what) => self.put_beside(d, what),
            Action::Visit(session) => {
                let cwd = d.entry_of(&session).map(|s| s.cwd.clone());
                let cwd = cwd.unwrap_or_else(|| d.in_view().chat.cwd.clone());
                self.go(d, &session, &cwd);
            }
            Action::Back => {
                let t = d.in_view();
                let up = match t.beside.as_ref().map(|b| &b.what) {
                    Some(What::Agent(call)) => t.up_from(call),
                    _ => None,
                };
                self.put_beside(d, up);
            }
            Action::NextTo { back } => {
                let t = d.in_view();
                if let Some(What::Agent(call)) = t.beside.as_ref().map(|b| &b.what)
                    && let Some(k) = t.next_to(call, back)
                {
                    let to = What::Agent(k.call.clone());
                    self.put_beside(d, Some(to));
                }
            }
            Action::SendOver(key) => {
                let t = d.in_view_mut();
                let entries = t.beside.as_ref().map(|b| &b.chat.entries);
                let said = entries.and_then(|all| all.iter().find(|e| e.key == key));
                if let Some((text, _)) = said.map(cheaphand_view::Entry::source) {
                    // Its owner sees it, and sends it.
                    let had = t.chat.message();
                    let had = had.trim_end();
                    let sep = if had.is_empty() { "" } else { "\n\n" };
                    let text = format!("{had}{sep}{text}");
                    t.chat.fill(&text);
                    t.refill += 1;
                }
            }
            Action::DoBeside(it) => {
                if matches!(it, Do::Typed { .. }) {
                    d.in_view_mut().chat.menu.take_if(|m| m.typed);
                }
                let t = d.in_view_mut();
                if matches!(it, Do::Submit { .. }) {
                    t.keep_intent();
                }
                do_beside(t, it);
            }
            Action::Intend { text, typed } => {
                if let Some(b) = &mut d.in_view_mut().beside {
                    b.intent = text;
                    b.by_hand |= typed;
                    b.refill += u64::from(!typed);
                }
            }
            Action::WriteIntent => {
                if let Some(b) = &mut d.in_view_mut().beside {
                    b.by_hand = true;
                }
            }
            Action::MakeIntent => {
                let t = d.in_view_mut();
                // It goes on from what stands in the box.
                t.keep_intent();
                if let Some(b) = &mut t.beside {
                    b.chat.write_intent("");
                }
            }
            Action::PinIntent => {
                let t = d.in_view_mut();
                if let Some(b) = &mut t.beside
                    && !b.intent.trim().is_empty()
                {
                    let text = b.intent.trim().to_owned();
                    b.has_it();
                    t.chat.tell(Command::Intent {
                        to: IntentTo::Pin,
                        text,
                    });
                    t.close_beside();
                }
            }
            Action::Intent(to) => {
                let t = d.in_view_mut();
                t.intent_open &= to != IntentTo::Clear;
                // The one in the line, and not a draft.
                let text = match to {
                    IntentTo::Pin => t.chat.intent.text.clone(),
                    _ => String::new(),
                };
                t.chat.tell(Command::Intent { to, text });
            }
            Action::ShowIntent => {
                let t = d.in_view_mut();
                t.intent_open = !t.intent_open;
            }
            Action::OpenPull(url) => {
                d.palette = None;
                let host = d.host_in_view().to_owned();
                let id = d.make("", &host);
                let front = d.front;
                if let Some(t) = d.talk_mut(id) {
                    t.wanted_by = front;
                    t.chat.history = History::new(self.world.desktop.said(""));
                    t.chat.open_pull(&url);
                }
                d.in_view_mut().chat.fetching(&url);
            }
            Action::InFolder(cwd) => {
                d.palette = None;
                let host = d.host_in_view().to_owned();
                let t = d.in_view_mut();
                match cwd {
                    Some(cwd) if !t.chat.has_talk() && !t.chat.busy => {
                        t.chat.command(&format!("cd {cwd}"));
                    }
                    Some(cwd) => self.new_talk(d, Some(cwd), "", &host),
                    None => self.new_talk(d, None, "", &host),
                }
            }
            Action::Browse(on) => {
                d.palette = None;
                d.browses = on;
            }
            Action::OpenFolder(folder) => d.opens = folder,
            Action::Jot { at, text } => {
                d.jotted |= d.drafts.set_comment(&at, &text);
            }
            Action::Settings => {
                d.settings = match d.settings {
                    Some(_) => None,
                    None => Some(SettingsPage::default()),
                };
                d.archive = None;
                d.plan.inbox = false;
                let c = &mut d.in_view_mut().chat;
                c.menu = None;
                c.ask_about(Ask::Settings { show: false });
                c.with_kinds(KindWish::See, None);
            }
            Action::Kind(name) => {
                let name = name.filter(|n| !n.is_empty());
                let opened = d.settings.is_none();
                let s = d.settings.get_or_insert_default();
                (s.writes, s.sent) = (None, false);
                s.at_kinds |= opened && name.is_none();
                s.kind.clone_from(&name);
                d.archive = None;
                let c = &mut d.in_view_mut().chat;
                c.menu = None;
                if c.kinds.kinds.is_empty() {
                    c.ask_about(Ask::Settings { show: false });
                    c.with_kinds(KindWish::See, None);
                }
            }
            Action::KindSent => {
                if let Some(s) = &mut d.settings {
                    s.sent = !s.sent;
                }
            }
            Action::KindModel(name) => {
                let pick = Pick::Kind(KindPick::Key(name, "model"));
                d.in_view_mut().chat.pick(pick);
            }
            Action::SetKind { name, key, value } => {
                let c = &mut d.in_view_mut().chat;
                c.set_kind(&name, &key, value.as_deref(), None);
            }
            Action::AddKind { of, name, models } => {
                let line = match models.as_str() {
                    "" => format!("kinds add {name} of {of}"),
                    models => format!("kinds {of} for {models}"),
                };
                d.in_view_mut().chat.command(&line);
            }
            Action::RemoveKind(name) => {
                let c = &mut d.in_view_mut().chat;
                // One that came from elsewhere is still there.
                let k = c.kind(&name).cloned().unwrap_or_default();
                c.with_kinds(KindWish::Remove(name), None);
                if !k.given
                    && let Some(s) = &mut d.settings
                {
                    s.kind = (!k.leads()).then_some(k.kind);
                }
            }
            Action::SeekSettings(text) => {
                if let Some(s) = &mut d.settings {
                    s.sought = text;
                }
            }
            Action::MoreSettings => {
                if let Some(s) = &mut d.settings {
                    s.more = !s.more;
                }
            }
            Action::WriteSetting(at) => {
                if let Some(s) = &mut d.settings {
                    s.writes = at;
                }
            }
            Action::SetSetting { key, value } => {
                let (key, value) = match (key.as_str(), value.trim()) {
                    // With nothing to tell of there is nothing to tell.
                    ("notify_on", "") => ("notify", "off"),
                    (key, "") => (key, "default"),
                    (key, value) => (key, value),
                };
                if !LOOKS.contains(&key) || d.host_in_view().is_empty() {
                    d.in_view_mut().chat.set(key, value);
                } else {
                    // How this window looks is no matter of the machine that the session is on.
                    let params = json!({"key": key, "value": value});
                    let answer = self.call("", "settings.set", params);
                    return Effect::future(async move { Action::OwnSettings(answer.await) });
                }
            }
            Action::OwnSettings(answer) => match answer {
                Ok(v) => d.settings_are("", &v),
                Err(why) => d.in_view_mut().chat.flash(why),
            },
            Action::KeepDrafts => {
                d.jots = false;
                self.world.desktop.keep(&d.drafts);
            }
            Action::PostNotes => {
                d.turn_to(None);
                d.in_view_mut().chat.command("pr post");
            }
            Action::PullChanges => {
                if let Some(p) = &d.in_view().chat.pull {
                    let url = p.url();
                    let kept = &d.about(&d.in_view().chat.session).attachments;
                    let kept = kept.iter().find(|a| a.target == url).cloned();
                    let attachment = kept.or_else(|| Attachment::read(&url));
                    let again = false;
                    if let Some(attachment) = attachment {
                        return self.act(d, Action::Pull { attachment, again });
                    }
                }
            }
        }
        Effect::none()
    }

    /// Opens the page of a review that the session in view has.
    pub(crate) fn show_review(&self, d: &mut Desk, a: &Attachment) -> Effect<Action> {
        let Some(r) = a.review.as_deref() else {
            return Effect::none();
        };
        let of = PageOf::Review(a.id);
        let page = Page {
            root: a.target.clone(),
            head: Head {
                number: r.number,
                status: "open".to_owned(),
                by: "cheaphand".to_owned(),
                at: r.first,
                body: r.body.clone(),
                branch: r.branch.clone(),
                base: r.base.clone(),
                ..Head::default()
            },
            ..Page::new(of.clone(), &a.name, "")
        };
        d.turn_to(Some(page));
        let _ = d.mind_page();
        self.read_page(d, &of)
    }

    fn read_page(&self, d: &Desk, of: &PageOf) -> Effect<Action> {
        match of {
            PageOf::Checkout(root) => self.read_checkout(d, root.clone()),
            PageOf::Review(id) => {
                let id = *id;
                let session = d.session_in_view().to_owned();
                let params = json!({"session": session, "id": id});
                let answer = self.call(d.host_in_view(), "review.read", params);
                Effect::future(async move {
                    Action::ReviewRead {
                        session,
                        id,
                        answer: answer.await,
                    }
                })
            }
            _ => Effect::none(),
        }
    }

    /// A review counts as seen once its page is open.
    fn look_at_review(&self, d: &mut Desk) -> Effect<Action> {
        let Some(PageOf::Review(id)) = d.page.as_ref().map(|p| p.of.clone()) else {
            return Effect::none();
        };
        let session = d.session_in_view().to_owned();
        let mut about = d.about(&session).clone();
        let all = about.attachments.iter_mut().filter(|a| a.id == id);
        let Some(r) = { all }.find_map(|a| a.review.as_mut().filter(|r| r.new)) else {
            return Effect::none();
        };
        r.new = false;
        d.keep(&session, about);
        let change = AboutChange::Looked { id };
        self.act(d, Action::Change { session, change })
    }

    fn read_checkout(&self, d: &Desk, root: String) -> Effect<Action> {
        let answer = self.call(d.host_in_view(), "review.diff", json!({"root": root}));
        Effect::future(async move {
            Action::CheckoutRead {
                root,
                answer: answer.await,
            }
        })
    }

    /// Something of the connection to a machine; this one has no name.
    pub(crate) fn link(&self, d: &mut Desk, host: &str, l: Link) -> Effect<Action> {
        match l {
            Link::Up => {
                if host.is_empty() {
                    d.linked = Linked::Up;
                }
                let home = d.home_on(host);
                for t in d.talks.iter_mut().filter(|t| t.chat.host == host) {
                    t.chat.cut = None;
                    t.chat.home.clone_from(&home);
                }
                let held = std::mem::take(&mut d.held);
                let (now, later): (Vec<_>, _) = held.into_iter().partition(|h| h.1 == host);
                d.held = later;
                let asked = now.into_iter().map(|(talk, h, a)| self.send(talk, h, a));
                let asked = Effect::merge(asked.collect::<Vec<_>>());
                let intents = if host.is_empty() {
                    Effect::merge([self.save_words(d), self.get_intents()])
                } else {
                    Effect::none()
                };
                return Effect::merge([asked, self.list(d, host), intents]);
            }
            Link::Says(what) => d.in_view_mut().chat.note(what),
            Link::Happened(session, h) => {
                if matches!(h.event, Event::Sessions) {
                    return self.list(d, host);
                }
                if matches!(h.event, Event::Intents) {
                    return if host.is_empty() {
                        self.get_intents()
                    } else {
                        Effect::none()
                    };
                }
                if matches!(h.event, Event::Settings) {
                    // One asks for all of them.
                    if let Some(t) = d.talks.iter_mut().find(|t| t.chat.host == host) {
                        t.chat.ask_about(Ask::Settings { show: false });
                    }
                    return Effect::none();
                }
                if let Some(more) = self.shell_said(d, host, &h.event) {
                    return more;
                }
                if d.pair.session == session {
                    let talk = d.talks.iter().find(|t| t.chat.session == session);
                    let cwd = talk.map(|t| t.chat.cwd.clone()).unwrap_or_default();
                    d.pair.happened(&h, &cwd);
                }
                if matches!(h.event, Event::Writing { .. } | Event::Wrote { .. }) {
                    return Effect::none();
                }
                // The checkout went on, and what shows of it with it.
                let mut renew = false;
                if let Event::Pull { pull } = &h.event {
                    let had = &d.in_view().chat;
                    let went = had.pull.as_ref().is_some_and(|p| p.head != pull.head);
                    let shows = d.page.as_ref().is_some_and(|p| p.url == pull.url());
                    renew = had.session == session && went && shows;
                }
                let mut last = d.last;
                let mut ended = false;
                for t in d.talks.iter_mut().filter(|t| t.chat.host == host) {
                    let busy = t.chat.busy;
                    t.pass_on(&session, &h, &mut last);
                    t.chat.happened(&session, h.clone());
                    ended |= busy && !t.chat.busy;
                }
                d.last = last;
                if renew {
                    return self.act(d, Action::PullChanges);
                }
                if ended {
                    return self.list(d, host);
                }
            }
            Link::Lost => {
                if host.is_empty() {
                    d.linked = Linked::Starting;
                }
                let (gone, kept) = std::mem::take(&mut d.held)
                    .into_iter()
                    .partition(|h| h.1 == host);
                d.held = kept;
                for (id, _, ask) in gone {
                    if let Some(t) = d.talks.iter_mut().find(|t| t.id == id) {
                        t.chat.unsent(ask);
                    }
                }
                if d.pair.host == host {
                    d.pair.session.clear();
                }
                for t in d.terminals.iter_mut().filter(|t| t.host == host) {
                    t.over = true;
                }
                for t in d.talks.iter_mut().filter(|t| t.chat.host == host) {
                    // One in which nothing was said is gone with its session.
                    let talks = t.chat.has_talk();
                    if !talks {
                        // What stands beside goes along to the one that takes its place.
                        t.sides().for_each(|b| b.main.clear());
                    }
                    t.chat.lost();
                    t.chat.reconnect();
                    for b in t.sides().filter(|b| talks || b.chat.has_talk()) {
                        b.chat.lost();
                        b.chat.reconnect();
                    }
                }
            }
            Link::Cut(why) => {
                for t in d.talks.iter_mut().filter(|t| t.chat.host == host) {
                    t.chat.cut.clone_from(&why);
                }
            }
            Link::Unreachable(why) => d.linked = Linked::Failed(why),
        }
        Effect::none()
    }

    /// Does what the chats want done.
    fn carry_out(&self, d: &mut Desk) -> Effect<Action> {
        let mut out = Vec::new();
        let mut leaves = Vec::new();
        let desktop = &self.world.desktop;
        let mut asks = Vec::new();
        let mut wanted = Vec::new();
        let mut machines = Vec::new();
        let mut carries = Vec::new();
        let mut goes = Vec::new();
        let (mut pulls, mut handed) = (std::mem::take(&mut d.soon), Vec::new());
        for t in &mut d.talks {
            for w in t.chat.effects() {
                match w {
                    Wish::Ask(a) => asks.push((t.id, t.chat.host.clone(), a)),
                    Wish::Draft(_) => t.refill += 1,
                    Wish::Put { at, text } => {
                        t.put = Some(Put { at, text });
                        t.puts += 1;
                    }
                    Wish::Copy(text) => desktop.copy(text),
                    Wish::Notify(n) => desktop.notify(t.id, n),
                    Wish::Remember(text) => desktop.say(&t.chat.cwd, &text),
                    Wish::Leave(how) => leaves.push((t.id, how)),
                    Wish::Beside(w) => wanted.push((t.id, w)),
                    Wish::Machine(w) => machines.push(w),
                    Wish::Carry(w) => carries.push((t.id, w)),
                    Wish::Elsewhere { session, cwd, .. } => goes.push((session, cwd)),
                    Wish::Pull(url) => pulls.push(Action::OpenPull(url)),
                    Wish::PullChanges => pulls.push(Action::PullChanges),
                    Wish::Review(id) => pulls.push(Action::Review(id)),
                    Wish::KindPrompt(name) => pulls.push(Action::Kind(Some(name))),
                    Wish::Agent { call, .. } => handed.push(call),
                    Wish::Pair => pulls.push(Action::Pair(Pairing::Toggle)),
                    Wish::Intents(wish) => pulls.push(Action::Intents(Deed::Wish {
                        session: t.chat.session.clone(),
                        wish,
                    })),
                    Wish::App { link, says } => {
                        let opened = desktop.open_app(&link);
                        t.chat.note(opened.map_or_else(|why| why, |()| says));
                    }
                    Wish::Inbox => pulls.push(Action::Intents(Deed::Inbox)),
                }
            }
        }
        pulls.extend(handed.iter().map(|call: &String| d.to_handed(call)));
        for a in pulls {
            out.push(self.act(d, a));
        }
        for (id, w) in wanted {
            self.opens_side(d, id, &w);
        }
        for w in machines {
            let a = d.of_wish(w);
            out.push(self.act(d, a));
        }
        for (id, w) in carries {
            out.push(self.wants_carry(d, id, w));
        }
        for (session, cwd) in goes {
            self.go(d, &session, &cwd);
        }
        for t in &mut d.talks {
            let host = t.chat.host.clone();
            for (id, w) in t.wishes_beside() {
                match w {
                    Wish::Ask(a) => asks.push((id, host.clone(), a)),
                    Wish::Copy(text) => desktop.copy(text),
                    _ => {}
                }
            }
        }
        for (id, how) in leaves {
            let gone = d
                .talk(id)
                .map(|t| (t.chat.session.clone(), t.chat.host.clone()));
            match (how, gone) {
                (Leaving::Close | Leaving::Copilot, _) => self.shut(d, id),
                (Leaving::Detach, Some((s, host))) if !s.is_empty() => {
                    asks.push((id, host, Ask::Leave(s)));
                    self.forget(d, id);
                }
                _ => {}
            }
        }
        // Shutting one down asks for more.
        for t in &mut d.talks {
            for w in t.chat.effects() {
                match w {
                    Wish::Ask(a) => asks.push((t.id, t.chat.host.clone(), a)),
                    Wish::Draft(_) => t.refill += 1,
                    _ => {}
                }
            }
        }
        for (talk, host, a) in asks {
            // One conversation can ask about a session that is elsewhere.
            let host = a.session().map_or(host, |s| d.host_of(s));
            if d.is_up(&host) || a.session().is_none() && d.takes(&host) {
                out.push(self.send(talk, host, a));
            } else if a.session().is_some() && !host.is_empty() {
                let why = format!("{} is away. Nothing was done.", short(&host));
                d.in_view_mut().chat.flash(why);
            } else {
                d.held.push((talk, host, a));
            }
        }
        Effect::merge(out)
    }

    fn send(&self, talk: u64, machine: String, a: Ask) -> Effect<Action> {
        let (method, params) = a.request();
        let answer = self.call(&machine, &method, params);
        let ask = Box::new(a);
        Effect::future(async move {
            Action::Answered {
                talk,
                machine,
                ask,
                answer: answer.await,
            }
        })
    }

    fn list(&self, d: &Desk, host: &str) -> Effect<Action> {
        if !d.is_up(host) {
            return Effect::none();
        }
        let answer = self.call(host, "session.list", json!({"cwd": ""}));
        let machine = host.to_owned();
        let id = format!("list {host}");
        let listed = async move {
            Action::Listed {
                machine,
                answer: answer.await,
            }
        };
        Effect::future(listed).cancellable(id, true)
    }

    /// Asks for the sessions of other programs too, and how near all of them are to the folder of
    /// the session in view.
    fn list_everywhere(&self, d: &Desk) -> Effect<Action> {
        let c = &d.in_view().chat;
        let machine = c.host.clone();
        if !d.is_up(&machine) {
            return Effect::none();
        }
        let of = json!({"cwd": "", "elsewhere": true, "near": c.cwd});
        let answer = self.call(&machine, "session.list", of);
        Effect::future(async move {
            Action::Everywhere {
                machine,
                answer: answer.await,
            }
        })
    }

    pub(crate) fn list_all(&self, d: &Desk) -> Effect<Action> {
        let others = d.machines.iter().map(|m| self.list(d, &m.name));
        let all = others.chain([self.list(d, "")]);
        Effect::merge(all.collect::<Vec<_>>())
    }

    // ------------------------------------------------------------ sessions

    fn begin(&self, d: &mut Desk, id: u64, resume: &str) {
        let Some(t) = d.talk_mut(id) else { return };
        t.chat.history = History::new(self.world.desktop.said(&t.chat.cwd));
        t.chat.open(resume);
    }

    fn new_talk(&self, d: &mut Desk, cwd: Option<String>, parent: &str, host: &str) {
        // With no folder it gets one of its own.
        let cwd = cwd.unwrap_or_default();
        // One that nothing was said in is as good as new.
        let unused = |t: &&Talk| {
            let c = &t.chat;
            let there = c.cwd == cwd || cwd.is_empty() && c.folder.space;
            there && c.host == host && t.parent == parent && !c.has_talk() && !c.busy
        };
        if let Some(id) = d.talks.iter().find(unused).map(|t| t.id) {
            return d.show(id);
        }
        let id = d.make(&cwd, host);
        if let Some(t) = d.talk_mut(id) {
            parent.clone_into(&mut t.parent);
            t.chat.stand_under(parent);
        }
        self.begin(d, id, "");
        d.show(id);
        self.let_go(d);
    }

    /// Begins a session that works where and as the one in view does, and shows it. The one there
    /// was stays in the tree, and goes on if it is at work.
    fn start_afresh(&self, d: &mut Desk, says: &str) {
        let c = &d.in_view().chat;
        let (as_here, host) = (c.as_here(), c.host.clone());
        // One that has a folder of its own gets another one.
        let cwd = if c.folder.space { "" } else { &c.cwd }.to_owned();
        if c.has_talk() || c.busy {
            let id = d.make(&cwd, &host);
            if let Some(t) = d.talk_mut(id) {
                t.chat.history = History::new(self.world.desktop.said(&cwd));
                t.chat.open_as(as_here);
            }
            d.show(id);
            self.let_go(d);
        }
        say(&mut d.in_view_mut().chat, says);
    }

    /// Shows a session that is open in another window too. One on another machine waits until it is
    /// known which machines there are.
    fn show(&self, d: &mut Desk, s: ShowIt) {
        let there = |t: &&Talk| t.chat.host == s.machine && t.chat.is_or_opens(&s.session);
        if let Some(id) = d.talks.iter().find(there).map(|t| t.id) {
            d.show(id);
        } else if s.machine.is_empty() || d.machine_of(&s.machine).is_some() {
            self.go_at(d, &s.session, &s.cwd, &s.machine);
        } else if d.own.is_empty() {
            d.to_show = Some(s);
        } else {
            let m = &s.machine;
            d.in_view_mut().chat.note(format!(
                "That session is on {m}, which this app doesn't know yet. /machine {m} adds it."
            ));
        }
    }

    pub(crate) fn go(&self, d: &mut Desk, session: &str, cwd: &str) {
        let open = |t: &&Talk| t.chat.session == session;
        if let Some(id) = d.talks.iter().find(open).map(|t| t.id) {
            return d.show(id);
        }
        self.go_at(d, session, cwd, &d.host_of(session));
    }

    fn go_at(&self, d: &mut Desk, session: &str, cwd: &str, host: &str) {
        let id = d.make(cwd, host);
        self.begin(d, id, session);
        d.show(id);
        self.let_go(d);
    }

    /// Leaves sessions that are open for nothing, those first that weren't looked at for longest.
    pub(crate) fn let_go(&self, d: &mut Desk) {
        let front = d.front;
        let idle = |t: &&Talk| {
            let c = &t.chat;
            t.id != front && !c.busy && c.questions.is_empty() && c.draft().is_empty()
        };
        // A new one that nothing was said in isn't worth keeping at all.
        let empty = |t: &&Talk| idle(t) && c_is_new(&t.chat);
        while let Some(id) = d.talks.iter().find(empty).map(|t| t.id) {
            self.shut(d, id);
        }
        while d.talks.len() > WARM {
            let oldest = d.talks.iter().filter(idle).min_by_key(|t| t.shown);
            let Some(id) = oldest.map(|t| t.id) else {
                return;
            };
            self.shut(d, id);
        }
    }

    /// The session about a pull request is there, or isn't for a reason. It shows where it was
    /// wanted, and one that isn't there changes nothing.
    fn pull_came(
        &self,
        d: &mut Desk,
        id: u64,
        by: u64,
        why: Option<String>,
        host: &str,
    ) -> Effect<Action> {
        let failed = why.is_some();
        let by = if d.talk(by).is_some() { by } else { d.front };
        if let Some(t) = d.talk_mut(by) {
            t.chat.fetched(why);
        }
        if failed {
            d.talks.retain(|t| t.id != id);
        } else if d.front == by {
            d.show(id);
            self.let_go(d);
        }
        self.list(d, host)
    }

    /// Closes a session here; one that somebody else watches goes on.
    pub(crate) fn shut(&self, d: &mut Desk, id: u64) {
        if let Some(t) = d.talk(id)
            && !t.chat.session.is_empty()
        {
            let ask = Ask::Leave(t.chat.session.clone());
            if d.takes(&t.chat.host) {
                let (method, params) = ask.request();
                drop(self.call(&t.chat.host, &method, params));
            }
        }
        self.forget(d, id);
    }

    /// Takes a talk away, and shows another if it was in view.
    fn forget(&self, d: &mut Desk, id: u64) {
        let cwd = d.talk(id).map(|t| t.chat.cwd.clone()).unwrap_or_default();
        let host = d.talk(id).map(|t| t.chat.host.clone()).unwrap_or_default();
        let up = d.takes(&host);
        // The chats beside it stay with the server, for the next time.
        for b in d.talk_mut(id).into_iter().flat_map(Talk::sides) {
            if !b.chat.session.is_empty() && up {
                let (method, params) = Ask::Leave(b.chat.session.clone()).request();
                drop(self.call(&host, &method, params));
            }
        }
        d.talks.retain(|t| t.id != id);
        d.held.retain(|h| h.0 != id);
        if d.front != id {
            return;
        }
        let next = d.talks.iter().max_by_key(|t| t.shown).map(|t| t.id);
        let next = next.unwrap_or_else(|| {
            let new = d.make(if host.is_empty() { &cwd } else { "" }, "");
            self.begin(d, new, "");
            new
        });
        d.show(next);
    }

    // ------------------------------------------------------------ the session in view

    fn put_beside(&self, d: &mut Desk, what: Option<What>) {
        let Some(what) = what else {
            return d.in_view_mut().close_beside();
        };
        d.last += 1;
        let id = d.last;
        let t = d.in_view_mut();
        let main = t.chat.session.clone();
        t.mind_sides();
        if main.is_empty() || t.chat.ended {
            return t
                .chat
                .flash("The session isn't open yet. Try again in a moment.");
        }
        let kept = t.beside.iter().chain(&t.kept).any(|b| b.what == what);
        let side = what.side().filter(|_| !kept);
        let chat = side.map(|side| {
            let mut c = t.chat.beside(side, false);
            c.drafts_apart = what == What::Intent;
            c
        });
        let new = what.clone();
        t.open_beside(what, chat.map(|c| Beside::new(new, id, c, &main)));
        t.intent_open = false;
        if let Some(b) = &mut t.beside
            && b.what == What::Intent
            && b.intent.is_empty()
        {
            b.intent = t.chat.intent.latest().to_owned();
            b.has_it();
        }
    }

    /// Carries out the commands that open something beside the conversation.
    fn opens_beside(&self, d: &mut Desk, line: &str) -> bool {
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        let a = match (word, rest) {
            ("/agents" | "/subagents", "") if !d.in_view().kids.is_empty() => {
                Action::Palette(Some(Purpose::Agents))
            }
            ("/go", "-") => Action::WayBack,
            ("/go", _) => {
                let go = self.act(d, Action::Palette(Some(Purpose::Go)));
                drop(go);
                Action::Words(rest.to_owned())
            }
            // One that is a switch is on the page, and the others open a list for themselves.
            ("/settings" | "/config", key)
                if matches!(d.in_view().chat.setting(key), "true" | "false") || key.is_empty() =>
            {
                Action::Settings
            }
            ("/diff", "") => Action::AllChanges,
            ("/diff", "turn") => {
                let mut all = d.in_view().chat.entries.iter().rev();
                let Some(e) = all.find(|e| e.changed()) else {
                    return false;
                };
                Action::Changes(e.key)
            }
            _ => return false,
        };
        let t = d.in_view_mut();
        t.chat.typed("", 0);
        t.refill += 1;
        d.soon.push(a);
        true
    }

    /// Opens a chat beside the one in view, and says something there.
    fn opens_side(&self, d: &mut Desk, id: u64, w: &Wanted) {
        d.show(id);
        let what = What::from(w.side);
        self.put_beside(d, Some(what.clone()));
        let t = d.in_view_mut();
        let Some(b) = t.beside.as_mut().filter(|b| b.what == what) else {
            // What was typed stays, to be sent again.
            t.chat.fill(&w.line());
            t.refill += 1;
            return;
        };
        if w.anew && b.chat.has_talk() {
            b.chat.command("new");
        }
        if !w.text.is_empty() {
            let had = b.chat.draft().to_owned();
            b.chat.fill(&w.text);
            b.chat.submit(false);
            b.chat.typed(&had, had.len());
            b.refill += 1;
        }
    }

    /// What was being written stays in the message box.
    fn command(&self, d: &mut Desk, name: &str, asks: bool) {
        let id = d.front;
        let c = &mut d.in_view_mut().chat;
        let had = c.draft().to_owned();
        c.menu = None;
        let line = if asks {
            format!("/{name} {had}")
        } else {
            format!("/{name}")
        };
        c.typed(&line, line.len());
        c.menu = None;
        if !asks {
            self.do_it(d, Do::Submit { queue: false });
        }
        if let Some(t) = d.talk_mut(id) {
            if !asks && t.chat.draft().is_empty() && !had.is_empty() {
                t.chat.typed(&had, had.len());
                t.chat.menu = t.chat.menu.take().filter(|m| !m.typed);
            }
            t.refill += 1;
        }
    }

    fn do_it(&self, d: &mut Desk, it: Do) {
        if matches!(
            it,
            Do::Submit { .. } | Do::Force | Do::SendWaiting | Do::Choose | Do::Slash(_)
        ) {
            // It may leave the session that the intent beside it is for.
            d.in_view_mut().keep_intent();
        }
        let c = &mut d.in_view_mut().chat;
        match it {
            Do::Typed { text, caret } => {
                if typed(c, &text, caret) {
                    d.in_view_mut().refill += 1;
                }
            }
            Do::Pasted(_)
            | Do::Files(_)
            | Do::OpenPaste { .. }
            | Do::ClosePaste
            | Do::PutPaste { .. } => {
                with_paste(c, it);
            }
            Do::Submit { queue } => {
                if matches!(c.draft().trim(), "/archived" | "/unarchive") {
                    c.typed("", 0);
                    d.in_view_mut().refill += 1;
                    d.archive = Some(String::new());
                    return;
                }
                let line = c.draft().trim().to_owned();
                let (first, rest) = line.split_once(char::is_whitespace).unwrap_or((&line, ""));
                if matches!(first, "/sub" | "/child") && c.has_talk() {
                    c.typed("", 0);
                    let (parent, cwd) = (c.session.clone(), c.cwd.clone());
                    d.in_view_mut().refill += 1;
                    let host = d.host_in_view().to_owned();
                    self.new_talk(d, Some(cwd), &parent, &host);
                    return say(&mut d.in_view_mut().chat, rest.trim());
                }
                if self.opens_beside(d, &line) {
                    return;
                }
                let c = &mut d.in_view_mut().chat;
                if matches!(first, "/new" | "/clear" | "/reset") && !c.is_beside() {
                    c.typed("", 0);
                    d.in_view_mut().refill += 1;
                    return self.start_afresh(d, rest.trim());
                }
                c.submit(queue);
            }
            Do::Complete => c.complete(),
            Do::Turn { .. }
            | Do::TurnSize
            | Do::Source(_)
            | Do::SetLevel { .. }
            | Do::SetSize { .. } => at_menu(c, it),
            Do::Choose => self.choose(d),
            Do::PickAt(at) => {
                if let Some(m) = &mut c.menu {
                    m.at = at;
                }
                self.choose(d);
            }
            Do::Step { .. } | Do::Seek(_) | Do::CloseMenu | Do::StopOne(_) => at_menu(c, it),
            Do::Escape => c.escape(),
            Do::Calm => c.calm(),
            Do::Force => {
                let session = c.session.clone();
                // Some commands are for the window.
                if c.draft().trim().starts_with(['/', '@']) {
                    self.do_it(d, Do::Submit { queue: false });
                }
                let c = &mut d.in_view_mut().chat;
                if c.session == session {
                    c.force();
                }
            }
            Do::SendWaiting => c.send_waiting(),
            Do::Stop => {
                if c.busy || c.compacting {
                    c.tell(Command::Abort);
                }
            }
            Do::Recall { back } => {
                c.recall(back);
            }
            Do::Earlier => c.look_through_history(),
            Do::Answer(at) => {
                c.answer(at);
            }
            Do::StepAnswer { .. }
            | Do::Amend
            | Do::TurnAnswer { .. }
            | Do::SetScope { .. }
            | Do::TurnPage { .. }
            | Do::GoToPage(_)
            | Do::Tick
            | Do::Decline => at_question(c, &it),
            Do::Fold(key) => {
                if let Some(at) = c.entries.iter().position(|e| e.key == key) {
                    c.fold(at, false);
                }
            }
            Do::NextMode if c.answers_now() => {
                if !c.turn_page(true) && !c.allow_edits() {
                    c.step_answer(true);
                }
            }
            Do::NextMode => c.next_mode(),
            Do::NextPermissions => c.next_permissions(),
            Do::Mode(m) => c.pick(Pick::Mode(m)),
            Do::Permissions(p) => c.pick(Pick::Permissions(p)),
            Do::Slash(line) if line == "settings" => drop(self.act(d, Action::Settings)),
            Do::Slash(line) => c.command(&line),
            Do::Unqueue(id) => c.pick(Pick::Unqueue(id)),
            Do::CopyEntry(key) => {
                let e = c.entries.iter().find(|e| e.key == key);
                if let Some((text, what)) = e.map(cheaphand_view::Entry::source) {
                    c.copy(text, what);
                }
            }
            Do::Uncompact(id) => c.tell(Command::Uncompact { id }),
            Do::Copy(text, what) => c.copy(text, &what),
            Do::Background => c.to_background(),
            Do::Find => c.find(""),
            Do::NearsBegin => c.nears_begin(),
            Do::Begin => c.go_to_begin(),
            Do::Revealed => {
                c.found = None;
                c.reveal = None;
                // Where that is, is known once it is drawn.
                d.at_end = false;
            }
        }
    }

    fn choose(&self, d: &mut Desk) {
        let c = &mut d.in_view_mut().chat;
        let picked = c.menu.as_ref().and_then(Menu::chosen).map(|i| &i.pick);
        if let Some(Pick::Session { id, cwd, .. }) = picked {
            // Another session doesn't take the place of this one.
            let (id, cwd) = (id.clone(), cwd.clone());
            c.menu = None;
            // The list is of the machine in view, and one of Copilot CLI's is in no other list.
            let host = c.host.clone();
            let open = d.talks.iter().any(|t| t.chat.session == id);
            if d.host_of(&id).is_empty() && !host.is_empty() && !open {
                return self.go_at(d, &id, &cwd, &host);
            }
            return self.go(d, &id, &cwd);
        }
        if let Some(Pick::Command(name)) = picked {
            // As if it had been typed, since some are for the window.
            let line = format!("/{name}");
            let (trail, id) = (c.trail(), d.front);
            let c = &mut d.in_view_mut().chat;
            c.menu = None;
            c.typed(&line, line.len());
            self.do_it(d, Do::Submit { queue: false });
            if d.front == id {
                d.in_view_mut().chat.came_by(trail);
            }
            return;
        }
        c.choose();
    }
}

/// Sends the words that came with the command which opened this.
fn say(c: &mut Chat, says: &str) {
    if !says.is_empty() {
        c.typed(says, says.len());
        c.submit(false);
    }
}

/// Does something with the list that is in view, which leaves it there.
fn at_menu(c: &mut Chat, it: Do) {
    let Some(m) = &mut c.menu else { return };
    match it {
        Do::Step { back } => m.step(back),
        Do::Turn { back } => drop(m.turn(back) || m.turn_source(back)),
        Do::TurnSize => drop(m.turn_size() || m.turn_sort()),
        Do::Source(at) => m.set_source(at),
        Do::SetLevel { at, level } => m.set_level(at, level),
        Do::SetSize { at, size } => m.set_size(at, size),
        Do::PickAt(at) => m.at = at,
        Do::StopOne(at) => {
            m.at = at.unwrap_or(m.at);
            c.stop_chosen();
        }
        Do::Seek(text) => m.look_for(text),
        Do::CloseMenu => c.close_menu(),
        Do::Escape => drop(c.back_a_list()),
        _ => {}
    }
}

/// Does something with the question in view.
fn at_question(c: &mut Chat, it: &Do) {
    match *it {
        Do::StepAnswer { back } => c.step_answer(back),
        // Tab and the arrows go from one question to the next, where several are asked at once.
        Do::Amend if c.turn_page(false) => {}
        Do::Amend => c.amend(),
        Do::TurnAnswer { back } => drop(c.turn_page(back) || c.turn_answer(back)),
        Do::SetScope { at, scope } => c.set_scope(at, scope),
        Do::TurnPage { back } => drop(c.turn_page(back)),
        Do::GoToPage(at) => c.go_to_page(at),
        Do::Tick => drop(c.tick_answer()),
        Do::Decline => drop(c.decline()),
        _ => {}
    }
}

/// What is in a message box changed. Whether the box has to hold something else now.
fn typed(c: &mut Chat, text: &str, caret: usize) -> bool {
    // Enter is for what is written now, and no more for a list that was open before.
    if c.draft() != text {
        c.menu.take_if(|m| !m.typed);
    }
    c.typed(text, caret).is_some_and(|(t, _)| t != text)
}

/// Does something with a text that was pasted into a message box.
fn with_paste(c: &mut Chat, it: Do) {
    match it {
        Do::Pasted(text) => drop(c.pasted(&text)),
        Do::Files(files) => drop(c.files(&files)),
        // A second click closes it.
        Do::OpenPaste { word, .. } if c.opened_paste().is_some_and(|p| p.word == word) => {
            c.close_paste();
        }
        Do::OpenPaste { word, at } => c.open_paste(&word, at),
        Do::PutPaste { whole: true } => c.put_in(),
        Do::PutPaste { whole: false } => c.take_out(),
        _ => drop(c.close_paste()),
    }
}

/// Does something to the conversation beside the one in view.
fn do_beside(t: &mut Talk, it: Do) {
    let Some(b) = &mut t.beside else { return };
    let c = &mut b.chat;
    match it {
        Do::Typed { text, caret } => b.refill += u64::from(typed(c, &text, caret)),
        Do::Pasted(_)
        | Do::Files(_)
        | Do::OpenPaste { .. }
        | Do::ClosePaste
        | Do::PutPaste { .. } => {
            with_paste(c, it);
        }
        Do::Submit { queue } => {
            c.submit(queue);
            b.refill += 1;
        }
        Do::Stop => c.tell(Command::Abort),
        Do::Force => {
            c.force();
            b.refill += 1;
        }
        Do::SendWaiting => c.send_waiting(),
        Do::Recall { back } => {
            c.recall(back);
        }
        Do::Unqueue(which) => c.take_away(which),
        Do::Escape if c.shell().is_some() => c.escape(),
        Do::Answer(at) => {
            c.answer(at);
        }
        Do::Fold(key) => {
            if let Some(at) = c.entries.iter().position(|e| e.key == key) {
                c.fold(at, false);
            }
        }
        Do::CopyEntry(key) => {
            let e = c.entries.iter().find(|e| e.key == key);
            if let Some((text, what)) = e.map(cheaphand_view::Entry::source) {
                c.copy(text, what);
            }
        }
        Do::Slash(line) => c.command(&line),
        // What was typed for the list goes with it.
        Do::Choose => {
            c.choose();
            b.refill += 1;
        }
        Do::Complete => {
            c.complete();
            b.refill += 1;
        }
        Do::StepAnswer { .. }
        | Do::Amend
        | Do::TurnAnswer { .. }
        | Do::SetScope { .. }
        | Do::TurnPage { .. }
        | Do::GoToPage(_)
        | Do::Tick
        | Do::Decline => at_question(c, &it),
        Do::PickAt(_) => {
            at_menu(c, it);
            c.choose();
            b.refill += 1;
        }
        it => at_menu(c, it),
    }
}

impl Desk {
    /// Keeps what isn't sent yet in step with the message boxes, and gives a box what it held the
    /// last time.
    /// What isn't sent yet, if it is still to be written down.
    pub fn unkept(&self) -> Option<&Drafts> {
        self.jots.then_some(&self.drafts)
    }

    fn mind_drafts(&mut self) -> Effect<Action> {
        let mut new = std::mem::take(&mut self.jotted);
        // Those that nothing was said in are gone with the window, so one place does for all. What
        // is written in more than one stands there one after the other.
        let mut fresh = (String::new(), Vec::new());
        for t in &mut self.talks {
            let known = t.chat.has_talk();
            let key = if known {
                t.chat.session.clone()
            } else {
                String::new()
            };
            if known && key.is_empty() {
                continue;
            }
            let was = std::mem::replace(&mut t.drafts, key.clone());
            if was != key && !was.is_empty() {
                // Its box went along to another session.
                new |= self.drafts.set_message(&was, "", Vec::new());
            }
            if self.refilled.insert(key.clone())
                && t.chat.draft().is_empty()
                && refill(&mut t.chat, &self.drafts.message(&key))
            {
                t.refill += 1;
            }
            if known {
                new |= self
                    .drafts
                    .set_message(&key, t.chat.draft(), t.chat.pastes_in_draft());
            } else if fresh.0.is_empty() {
                fresh = (t.chat.draft().to_owned(), t.chat.pastes_in_draft());
            } else if !t.chat.draft().is_empty() {
                fresh.0 = format!("{}\n\n{}", fresh.0, t.chat.message());
            }
            for b in t.sides().filter(|b| !b.chat.session.is_empty()) {
                let key = b.chat.session.clone();
                let was = std::mem::replace(&mut b.drafts, key.clone());
                if was != key && !was.is_empty() {
                    // Its box went along to another chat.
                    new |= self.drafts.set_message(&was, "", Vec::new());
                }
                if self.refilled.insert(key.clone())
                    && b.chat.draft().is_empty()
                    && refill(&mut b.chat, &self.drafts.message(&key))
                {
                    b.refill += 1;
                }
                new |= self
                    .drafts
                    .set_message(&key, b.chat.draft(), b.chat.pastes_in_draft());
            }
        }
        new |= self.drafts.set_message("", &fresh.0, fresh.1);
        if !new || self.jots {
            return Effect::none();
        }
        self.jots = true;
        Effect::future(async {
            tokio::time::sleep(JOT).await;
            Action::KeepDrafts
        })
    }
}

/// Puts `text` into the message box as it was, without what typing it would open.
fn refill(c: &mut Chat, text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    c.fill(text);
    c.menu = None;
    true
}

fn c_is_new(c: &Chat) -> bool {
    !c.has_talk() && c.ready
}

/// Asks for the list again after a while.
fn again() -> Effect<Action> {
    Effect::run(|send| async move {
        tokio::time::sleep(RELIST).await;
        send.send(Action::Relist);
    })
    .cancellable("relist", true)
}
