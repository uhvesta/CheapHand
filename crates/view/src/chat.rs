//! One session as a front end sees it: what was said and done, what it waits for, and what the
//! user is about to do.

mod app;
pub(crate) mod ask;
mod beside;
pub(crate) mod carry;
mod earlier;
mod events;
mod extras;
pub(crate) mod form;
pub(crate) mod kinds;
mod line;
mod lists;
pub(crate) mod models;
mod pasting;
mod places;
mod pulls;
pub(crate) mod questions;
mod resume;
mod slash;
pub(crate) mod trail;
mod travel;
mod tree;
mod unread;
mod uses;
pub(crate) mod work;

pub use app::app_link;
pub use resume::since;
use std::collections::BTreeMap;
use std::ops::Range;

use cheaphand_protocol::{
    AgentMode, Attachment, Command, FolderInfo, GoalState, Happened, Haul, KindsView, McpServer,
    ModelInfo, OpenSession, Permissions, PluginEntry, PullOf, Queued, Rule, Schedule, SessionEntry,
    SettingsView, SkillEntry, Tally, TaskInfo, Thread, UseEntry, Way,
};
use cheaphand_text::{Pastes, count, first_line, plural, tilde};

use self::ask::Ask;
use self::carry::CarryWish;
pub(crate) use self::earlier::Whole;
use self::line::Own;
pub use self::line::{Waiting, When, Which};
use self::models::Choosing;
use self::questions::Asked;
use self::travel::Trip;
use crate::brief::Brief;
use crate::commands::DOCTOR;
use crate::entry::{Body, Call, CallState, Entry, Part, Shown, Step};
use crate::find::Found;
use crate::history::History;
use crate::intent::{Intent, Side, Wanted};
use crate::intents::Wish;
use crate::menu::{Item, MachineWish, Menu, Pick};
use crate::spending::figure;

/// What a front end has to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Send this to the server, and give its answer to [`Chat::answered`].
    Ask(Ask),
    /// Put this into the message box, with the caret at its end.
    Draft(String),
    /// Put this in the place of a part of what the message box holds, as one change that can be
    /// taken back.
    Put {
        at: std::ops::Range<usize>,
        text: String,
    },
    /// Put this on the clipboard.
    Copy(String),
    Notify(Notice),
    /// Add this to the folder's message history.
    Remember(String),
    Leave(Leaving),
    /// Open a chat beside this one. One that has no place for it gives the words back.
    Beside(Wanted),
    /// Go to a session on another machine, or with no id begin one there.
    Elsewhere {
        host: String,
        session: String,
        cwd: String,
    },
    Machine(MachineWish),
    /// Open a session about this pull request.
    Pull(String),
    /// Show the changes of the pull request that the session is about.
    PullChanges,
    /// Show the review of this number that the agent sent.
    Review(u64),
    /// Let the user write the prompt of this kind of chat, for [`Chat::set_kind`], or where there is
    /// a page for them show that; with an empty name the one with all.
    KindPrompt(String),
    /// Open what goes along with the agent's writing, or close it.
    Pair,
    /// Something about the tree of sessions and their intents.
    Intents(Wish),
    /// Show what waits for the user.
    Inbox,
    /// Open this link in the GitHub Copilot app, and say this once it is on its way.
    App {
        link: String,
        says: String,
    },
    /// Something for moving a session to another machine.
    Carry(CarryWish),
    /// Open the conversation of the sub-agent that this call started.
    Agent {
        call: String,
        /// It was opened from the list of what is at work, which comes back after it.
        listed: bool,
    },
}

/// How the user leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leaving {
    /// The session ends with them.
    Close,
    /// It goes on in the server.
    Detach,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Done,
    Question,
    Error,
}

impl NoticeKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Question => "question",
            Self::Error => "error",
        }
    }
}

/// Something the user wants to know of while they look elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub kind: NoticeKind,
    /// What it is from: the project's folder.
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    /// Tokens in the context now, what the model holds, and where it is summarized.
    pub context: u64,
    pub limit: u64,
    pub compact_at: u64,
    /// Tokens of the whole session.
    pub input: u64,
    pub output: u64,
    pub cached: u64,
    /// Thousandths of an AI credit, or `None` where no request had its cost told.
    pub millicredits: Option<u64>,
    /// There were requests whose cost wasn't told, so that it is more than that.
    pub more: bool,
}

impl Usage {
    /// What there is to fill until something happens: a summary, or else the end.
    fn full(&self) -> u64 {
        if self.compact_at > 0 {
            self.compact_at
        } else {
            self.limit
        }
    }

    /// How full the context is, in as few characters as there can be.
    pub fn brief(&self) -> String {
        format!("{}/{}", count(self.context), count(self.full()))
    }

    /// The same with what the second number is.
    pub fn told(&self) -> String {
        if self.compact_at > 0 {
            format!("{} until it compacts", self.brief())
        } else {
            format!("{} of {}", count(self.context), count(self.limit))
        }
    }

    /// Whether it is worth knowing how full it is.
    pub fn near(&self) -> bool {
        self.full() > 0 && self.context * 10 >= self.full() * 9
    }
}

/// What `/context` begins with.
pub fn in_use(used: u64, limit: u64, compact_at: u64) -> String {
    let share = (used * 100).checked_div(limit).unwrap_or(0);
    let head = format!(
        "{} of {} tokens in use, {share}%.",
        count(used),
        count(limit)
    );
    if compact_at > 0 && compact_at < limit {
        let of = compact_at * 100 / limit;
        return format!(
            "{head} It compacts at {}, {of}% of that.",
            count(compact_at)
        );
    }
    head
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Goal {
    pub text: String,
    pub state: GoalState,
    pub turns: u64,
    pub why: String,
}

/// The title of the list of what was sent before.
const EARLIER: &str = "Earlier messages";
/// What the clock of a program shows as it starts, in milliseconds: so long ago can something have
/// begun that is at work in a session which is opened now.
pub const EPOCH: u64 = 30 * 24 * 3600 * 1000;
/// How long a word at the edge of the window stays, in milliseconds.
const FLASH: u64 = 3000;
/// How long after a first Escape or Ctrl-C a second one counts with it.
const TWICE: u64 = 1500;
/// How long nothing happened in a session that may have let go of its runtime since.
const STILL: u64 = 30_000;

/// What was going on when the connection was lost, and is nowhere else.
#[derive(Default)]
struct CutOff {
    said: Vec<String>,
    waited: Vec<String>,
    answer: String,
    /// Something else that nobody heard whether it was done.
    undone: bool,
}

/// What was picked while a turn goes on, and holds only from the next one on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Next {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<AgentMode>,
    pub permissions: Option<Permissions>,
}

pub struct Chat {
    /// Milliseconds of any clock that only goes forward. The front end sets it before it calls.
    pub now: u64,
    /// Whether the user looks at this window, once that is known.
    pub focused: Option<bool>,
    unread: unread::Unread,

    pub session: String,
    pub cwd: String,
    pub home: String,
    pub title: String,
    pub model: String,
    /// What of these another program's settings say, by name.
    lent: Vec<String>,
    pub effort: String,
    pub mode: AgentMode,
    pub permissions: Permissions,
    pub usage: Usage,
    /// The last turn whose cost is known, and the entry that has it.
    cost_at: Option<(String, u64)>,
    /// The session takes messages.
    pub ready: bool,
    /// The session ended without being told to. The next message takes it up again.
    pub ended: bool,
    /// The connection to the server is lost.
    pub gone: bool,
    /// The machine that the session is on, where that is another one.
    pub host: String,
    /// The wire to it is cut and is being mended; why, where that is known.
    pub cut: Option<String>,
    pub busy: bool,
    /// When the turn began.
    pub since: u64,
    pub compacting: bool,
    pub goal: Option<Goal>,
    pub intent: Intent,
    /// The pull request that the session is about.
    pub pull: Option<PullOf>,
    /// What the agent sent for review, once it was asked for.
    reviews: Vec<Attachment>,
    /// The one to show once the session is there that it is of.
    then: Option<Attachment>,
    /// The session that was here before this one.
    before: Option<String>,
    /// The entry that says that it is on its way.
    getting: u64,
    /// What waits in the session. [`Self::line`] has all that waits.
    pub queue: Vec<Queued>,
    /// It waits for the user to say something, since the turn was stopped or failed.
    pub stays: bool,
    /// The user said something that the session hasn't shown to know of yet.
    said: bool,
    /// A command that is done here once what was said before it is, and what was typed after it,
    /// with whether it is for the end of the turn.
    does: Option<Own>,
    behind: Vec<(String, bool)>,
    /// Something was asked of the session for that, and isn't there yet.
    plans: bool,
    pub next: Next,
    /// Each with the time here at which it was seen to begin as its `ms`, or 0.
    pub tasks: Vec<TaskInfo>,
    pub schedules: Vec<Schedule>,
    pub servers: Vec<McpServer>,
    /// All of them are off, whatever each is by itself.
    pub servers_off: bool,
    pub rules: Vec<Rule>,

    pub entries: Vec<Entry>,
    /// The comments on lines of the changes, and a number that is another whenever they are.
    pub notes: Vec<Thread>,
    pub notes_rev: u64,
    /// The comments that the turn at work has, and the entry that tells of them.
    noted: Vec<u64>,
    noted_in: u64,
    /// A turn and all changes since before it, as they were asked for last, and which answer it is.
    pub since_turn: Option<(String, String, u64)>,
    pub questions: Vec<Asked>,
    /// The answer that Enter would give, and since when the question is in view.
    pub answer_at: usize,
    asked_since: u64,
    /// When something last happened in the session.
    moved: u64,
    /// When an answer last came too soon to be meant.
    pressed_early: u64,
    /// How long that holds, where it is a choice.
    answer_scope: usize,
    /// What is typed goes with that answer.
    amends: bool,
    /// What was being written when the question came. It comes back after it.
    held: String,

    pub menu: Option<Menu>,
    trail: trail::Trail,
    pub folder: FolderInfo,
    pub settings: SettingsView,
    /// The kinds of chats, once somebody asked for them, and which was shown last.
    pub kinds: KindsView,
    kind_at: String,
    /// The line in the list of its tools that was just turned.
    kind_tool: Option<usize>,
    /// The chats beside the session that this one is beside, with this one.
    others: Vec<SessionEntry>,
    /// The plugins and skills, as they were last listed.
    pub plugins: Vec<PluginEntry>,
    pub skills: Vec<SkillEntry>,
    /// The programs whose setup can be used here, as they were asked for last.
    uses: Vec<UseEntry>,
    /// They were changed since this session loaded them.
    stale: bool,
    /// The session that had ended when the one that is opened now was asked for.
    ran_out: String,
    pub history: History,
    models: Vec<ModelInfo>,
    files: Vec<String>,
    files_since: Option<u64>,
    /// The draft of an intent shows in a place of its own, and not in the answer that holds it.
    pub drafts_apart: bool,
    /// The session has an intent in the tree of them, which is found out and worked on right here.
    pub in_tree: bool,
    /// The answer that is being written, with its draft.
    whole: String,
    /// What the pieces of the answer that is being written stand in.
    pieces: Vec<u64>,
    /// When the folder was last looked at for what it brings.
    folder_since: Option<u64>,

    /// The text of the message box, and where the caret is in it. A word stands in it for each
    /// long text that was pasted.
    draft: String,
    caret: usize,
    pastes: Pastes,
    /// The word of the one that is open.
    opened: String,
    /// What was in it before a search took its place.
    set_aside: String,
    flash: Option<(String, u64)>,
    last_escape: Option<u64>,
    last_break: Option<u64>,

    /// What every session of this front end is opened with, and what only the first is.
    /// The session that a new one here stands under.
    under: String,
    opening: OpenSession,
    first: Option<OpenSession>,
    /// Messages to send once the session takes them.
    after: Vec<Command>,
    /// Its past isn't there yet, before which nothing new can stand.
    catches_up: bool,
    /// When a session was opened that has one. 0 for a new one.
    came: u64,
    /// The entries up to this one are of the connection that is gone, and show until the past is
    /// there.
    stands_in: Option<u64>,
    /// The last entry when the turn began.
    turn_from: u64,
    cut_off: CutOff,
    /// What was said before the entries.
    older: earlier::Older,
    /// How many entries there were that are to be here again.
    had: u64,
    /// What the user had done, until the server says that it has it.
    on_way: Vec<Ask>,
    /// What to say once the session is open and its history is in view.
    later: Option<String>,
    /// What came before it was known which session is this one.
    early: Vec<(String, Happened)>,
    opens: bool,
    /// The sessions that are being opened, and whether the user went on to another one meanwhile.
    openings: Vec<(OpenSession, bool)>,
    /// This front end asked to go on in another session.
    moving: bool,
    trip: Option<Trip>,
    /// The checkpoint that was asked for, or nothing for the list of them.
    checks: Option<String>,
    /// The part of the conversation that the next `/compact` is about.
    part: Option<(String, String)>,
    back_to: String,
    back_text: String,
    undoing: bool,
    can_back: String,
    /// The event that is waited for to show it as a list.
    shows: Option<Shows>,
    choosing: Choosing,
    awaits: models::Awaits,
    /// Thoughts are open, or folded, whatever the rest is.
    thoughts: Option<bool>,
    /// Which session is looked for, once their list is there.
    pub(crate) seeks: String,
    /// Where the settings list was left.
    setting: String,
    /// What was looked for last, and which place it was at.
    pub(crate) sought: Option<(String, usize)>,
    /// A place or an entry that the front end is to bring into view. It takes them.
    pub found: Option<Found>,
    /// What the user opened and didn't fold again, in that order.
    unfolded: Vec<u64>,
    /// The error that the last turn ended with, and what helps.
    way: Option<(u64, Way)>,
    pub reveal: Option<usize>,
    /// What the help says of this front end's keys.
    pub keys_help: Vec<Item>,
    /// It is the conversation of a sub-agent, and what is said goes to that alone.
    pub of_agent: bool,
    /// How a time is written here, where the front end can tell.
    pub clock: Option<fn(u64) -> String>,
    /// It has a page for the settings, so that no list of them has to come up.
    pub has_page: bool,

    /// A session that is to go to another machine, while the user is asked about it, and one that is
    /// on its way.
    haul: Option<Haul>,
    trek: Option<carry::Trek>,

    effects: Vec<Effect>,
    keys: u64,
}

/// A list that the server's answer is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shows {
    Permissions,
    Rules,
    Servers,
}

impl Chat {
    /// `opening` is what every session of this front end is opened with, such as its environment;
    /// `first` is what the user asked for the first one. `home` is the user's home directory.
    pub fn new(cwd: &str, home: &str, opening: OpenSession) -> Self {
        Self {
            now: 0,
            focused: None,
            unread: unread::Unread::default(),
            session: String::new(),
            cwd: cwd.to_owned(),
            home: home.to_owned(),
            title: String::new(),
            model: String::new(),
            lent: Vec::new(),
            effort: String::new(),
            mode: AgentMode::default(),
            permissions: Permissions::default(),
            usage: Usage::default(),
            cost_at: None,
            ready: false,
            ended: false,
            gone: false,
            host: String::new(),
            cut: None,
            busy: false,
            since: 0,
            compacting: false,
            goal: None,
            intent: Intent::default(),
            pull: None,
            reviews: Vec::new(),
            then: None,
            before: None,
            getting: 0,
            queue: Vec::new(),
            stays: false,
            said: false,
            does: None,
            behind: Vec::new(),
            plans: false,
            next: Next::default(),
            tasks: Vec::new(),
            schedules: Vec::new(),
            servers: Vec::new(),
            servers_off: false,
            rules: Vec::new(),
            entries: Vec::new(),
            notes: Vec::new(),
            notes_rev: 0,
            noted: Vec::new(),
            noted_in: 0,
            since_turn: None,
            questions: Vec::new(),
            answer_at: 0,
            asked_since: 0,
            moved: 0,
            pressed_early: 0,
            answer_scope: 0,
            amends: false,
            held: String::new(),
            menu: None,
            trail: trail::Trail::default(),
            folder: FolderInfo {
                trusted: true,
                ..FolderInfo::default()
            },
            others: Vec::new(),
            settings: SettingsView {
                path: String::new(),
                settings: Vec::new(),
            },
            kinds: KindsView::default(),
            kind_at: String::new(),
            kind_tool: None,
            plugins: Vec::new(),
            skills: Vec::new(),
            uses: Vec::new(),
            stale: false,
            ran_out: String::new(),
            history: History::default(),
            models: Vec::new(),
            files: Vec::new(),
            files_since: None,
            drafts_apart: false,
            in_tree: false,
            whole: String::new(),
            pieces: Vec::new(),
            folder_since: None,
            draft: String::new(),
            caret: 0,
            pastes: Pastes::default(),
            opened: String::new(),
            set_aside: String::new(),
            flash: None,
            last_escape: None,
            last_break: None,
            under: String::new(),
            first: Some(opening.clone()),
            opening: if opening.beside.is_empty() {
                OpenSession {
                    env: opening.env,
                    dirs: opening.dirs,
                    ..OpenSession::default()
                }
            } else {
                // It stays beside that session, whatever becomes of the connection.
                OpenSession {
                    anew: false,
                    ..opening
                }
            },
            after: Vec::new(),
            catches_up: false,
            came: 0,
            of_agent: false,
            stands_in: None,
            turn_from: 0,
            cut_off: CutOff::default(),
            older: earlier::Older::default(),
            had: 0,
            on_way: Vec::new(),
            openings: Vec::new(),
            later: None,
            early: Vec::new(),
            opens: false,
            moving: false,
            trip: None,
            checks: None,
            part: None,
            back_to: String::new(),
            back_text: String::new(),
            undoing: false,
            can_back: String::new(),
            shows: None,
            choosing: Choosing::default(),
            awaits: models::Awaits::default(),
            thoughts: None,
            seeks: String::new(),
            setting: String::new(),
            sought: None,
            found: None,
            way: None,
            reveal: None,
            keys_help: Vec::new(),
            unfolded: Vec::new(),
            clock: None,
            has_page: false,
            haul: None,
            trek: None,
            effects: Vec::new(),
            keys: 0,
        }
    }

    /// What there is to do since the last time, in order.
    pub fn effects(&mut self) -> Vec<Effect> {
        self.is_it_done();
        self.look_up();
        self.mind_trail();
        let sent = self.effects.iter().filter_map(|e| match e {
            Effect::Ask(a) if a.changes() => Some(a.clone()),
            _ => None,
        });
        self.on_way.extend(sent);
        std::mem::take(&mut self.effects)
    }

    // ------------------------------------------------------------ small things

    fn add(&mut self, body: Body) -> &mut Entry {
        if !matches!(body, Body::Note(_) | Body::Error(_)) {
            self.past_comes();
        }
        self.keys += 1;
        self.entries.push(Entry {
            key: self.keys,
            rev: 0,
            live: false,
            open: None,
            reads: false,
            said: false,
            apart: false,
            parts: Part::all(&body),
            waits: false,
            sent: String::new(),
            cost: None,
            aside: None,
            body,
        });
        let at = self.entries.len() - 1;
        &mut self.entries[at]
    }

    pub fn note(&mut self, text: impl Into<String>) {
        self.add(Body::Note(text.into()));
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.add(Body::Error(text.into()));
    }

    fn ask(&mut self, a: Ask) {
        self.effects.push(Effect::Ask(a));
    }

    /// Gives the open session a command.
    pub fn tell(&mut self, command: Command) {
        self.said |= matches!(
            command,
            Command::Prompt { .. } | Command::Run { .. } | Command::Later { .. }
        );
        let session = self.session.clone();
        self.ask(Ask::Command { session, command });
    }

    /// Says something for a moment, outside the conversation.
    pub fn flash(&mut self, text: impl Into<String>) {
        self.flash = Some((text.into(), self.now + FLASH));
    }

    pub(crate) fn unflash(&mut self) {
        self.flash = None;
    }

    pub fn flashed(&self) -> Option<&str> {
        let (text, until) = self.flash.as_ref()?;
        (self.now < *until).then_some(text)
    }

    pub fn setting(&self, key: &str) -> &str {
        let all = &self.settings.settings;
        all.iter()
            .find(|s| s.key == key)
            .map_or("", |s| s.value.as_str())
    }

    /// The session's folder as a person writes it.
    pub fn place(&self) -> String {
        // The name of one that was made for the session says nothing.
        if self.folder.space || self.cwd.is_empty() {
            return self.host.clone();
        }
        let folder = tilde(&self.cwd, &self.home);
        if self.host.is_empty() {
            folder
        } else {
            format!("{}:{folder}", self.host)
        }
    }

    /// The folder that was made for the session, whose name [`Self::place`] leaves out.
    pub fn own_folder(&self) -> Option<String> {
        let made = self.folder.space && !self.cwd.is_empty();
        made.then(|| tilde(&self.cwd, &self.home))
    }

    /// The name of the session's folder, and of the machine that it is on.
    pub fn folder_name(&self) -> String {
        let folder = self.cwd.rsplit('/').next().unwrap_or_default();
        if self.host.is_empty() {
            folder.to_owned()
        } else {
            format!("{folder} on {}", self.host)
        }
    }

    /// Whether the session is worth going on with: the user has said something, or it was opened
    /// for a pull request.
    pub fn has_talk(&self) -> bool {
        // All that was said may be put aside by now.
        let said = |e: &Entry| matches!(e.body, Body::User(_) | Body::Pill(_));
        self.pull.is_some() || self.is_part() || self.entries.iter().any(said)
    }

    /// Whether the server has it on disk, so that it can be opened again. One with an intent is
    /// there from the moment it is made.
    fn is_kept(&self) -> bool {
        self.has_talk() || self.in_tree
    }

    fn notify(&mut self, kind: NoticeKind, body: &str) {
        let when = self.setting("notify");
        if when == "off" || (when != "always" && self.focused == Some(true)) {
            return;
        }
        if !self.setting("notify_on").contains(kind.name()) {
            return;
        }
        let one = |s: &str| {
            let words = crate::clean(s);
            words.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let folder = self.folder_name();
        self.effects.push(Effect::Notify(Notice {
            kind,
            title: format!("cheaphand: {}", cheaphand_text::cut(&one(&folder), 60)),
            body: cheaphand_text::cut(&one(body), 160),
        }));
    }

    pub fn copy(&mut self, text: String, what: &str) {
        if text.trim().is_empty() {
            return self.flash("There is nothing to copy.");
        }
        self.effects.push(Effect::Copy(text));
        self.flash(format!("Copied {what}."));
    }

    // ------------------------------------------------------------ sessions

    /// Whether this is a chat beside another session.
    pub fn is_beside(&self) -> bool {
        !self.opening.beside.is_empty()
    }

    pub(crate) fn env(&self) -> &BTreeMap<String, String> {
        &self.opening.env
    }

    /// Whether this is one for questions.
    pub(crate) fn is_side_chat(&self) -> bool {
        self.is_beside() && self.opening.side == Side::Chat.name()
    }

    /// The other chats beside the same session and for the same, the latest first.
    pub fn earlier(&self) -> impl Iterator<Item = &SessionEntry> {
        self.others.iter().filter(|s| s.id != self.session)
    }

    /// Begins the chat beside a session over, with the model that it has. What was said stays among
    /// the earlier ones.
    pub(crate) fn begin_anew(&mut self, text: &str) {
        if !self.model.is_empty() {
            self.opening.model.clone_from(&self.model);
            self.opening.effort.clone_from(&self.effort);
        }
        if self.ready {
            self.opening.permissions = Some(self.permissions);
        }
        self.opening.anew = true;
        self.first = None;
        self.open("");
        self.opening.anew = false;
        if !text.is_empty() {
            self.send(Command::Prompt {
                text: text.to_owned(),
                queue: false,
            });
        }
    }

    /// Another in the same folder, with the same settings.
    pub(crate) fn like(&self, opening: OpenSession) -> Self {
        let mut c = Self::new(&self.cwd, &self.home, opening);
        c.now = self.now;
        c.folder = self.folder.clone();
        c.settings = self.settings.clone();
        c.host = self.host.clone();
        c.has_page = self.has_page;
        c.clock = self.clock;
        c.keys_help = self.keys_help.clone();
        (c.model, c.effort) = (self.model.clone(), self.effort.clone());
        c
    }

    /// Opens a session, new or `resume`, in place of the one there is.
    pub fn open(&mut self, resume: &str) {
        if !self.session.is_empty() && self.session != resume && self.has_talk() {
            self.before = Some(self.session.clone());
        }
        self.then = None;
        self.part_with(resume);
        self.clear();
        self.opens = true;
        self.catches_up = !resume.is_empty();
        if resume.is_empty() && !self.is_beside() {
            self.add(Body::Hello);
        }
        if !resume.is_empty() && !self.openings.is_empty() {
            // What was meant for the one that is still being opened isn't for this one.
            self.first = None;
        }
        // What the command line names is for the first session.
        let mut o = self.first.clone().unwrap_or_else(|| self.opening.clone());
        if resume.is_empty() {
            o.cwd.clone_from(&self.cwd);
            o.parent.clone_from(&self.under);
        } else {
            resume.clone_into(&mut o.resume);
            // For one that nobody knows the folder of.
            o.cwd.clone_from(&self.cwd);
            if self.is_beside() {
                // It keeps the model that it had, and what may run there.
                o.model.clear();
                o.effort.clear();
                o.permissions = None;
            }
        }
        // A chat beside another is short, and shows as a whole.
        let had = std::mem::take(&mut self.had);
        o.last = (!self.is_beside()).then_some(had);
        self.look_around();
        for (_, left) in &mut self.openings {
            *left = true;
        }
        self.openings.push((o.clone(), false));
        self.ask(Ask::Open(Box::new(o)));
    }

    /// Whether this is the session here, or the one that is being opened.
    pub fn is_or_opens(&self, session: &str) -> bool {
        let opens = |(o, left): &(OpenSession, bool)| !left && o.resume == session;
        self.session == session || self.openings.iter().any(opens)
    }

    /// Goes from the session that was here to `next`. What it does goes on without a window, with
    /// its sub-agents and what waits. Only the same one is closed, to be opened anew.
    fn part_with(&mut self, next: &str) {
        if self.session == next {
            return self.close();
        }
        let works = self.does_something();
        self.leave_session();
        if works && !self.is_beside() {
            self.flash("The session before goes on. /go - goes back to it.");
        }
    }

    /// Whether the session, a sub-agent or a command of it is at work, or waits for its user.
    fn does_something(&self) -> bool {
        let agents = || self.agents_at_work() > 0;
        let turn = self.busy || self.compacting || !self.questions.is_empty();
        !self.ended && (turn || !self.tasks.is_empty() || agents())
    }

    /// Leaves nothing of the session that was here.
    fn clear(&mut self) {
        self.entries.clear();
        self.questions.clear();
        self.held.clear();
        self.amends = false;
        self.menu = None;
        self.session.clear();
        self.title.clear();
        self.ready = false;
        self.ended = false;
        self.busy = false;
        self.compacting = false;
        self.usage = Usage::default();
        self.cost_at = None;
        self.goal = None;
        self.intent = Intent::default();
        self.pull = None;
        self.queue.clear();
        self.next = Next::default();
        (self.stays, self.said, self.plans) = (false, false, false);
        self.does = None;
        self.tasks.clear();
        self.schedules.clear();
        self.servers.clear();
        self.rules.clear();
        self.moving = false;
        self.stale = false;
        self.ran_out.clear();
        self.trip = None;
        self.checks = None;
        self.part = None;
        self.shows = None;
        self.sought = None;
        self.early.clear();
        self.getting = 0;
        self.stands_in = None;
        self.cut_off = CutOff::default();
        self.older = earlier::Older::default();
    }

    /// Asks for the folder and the settings again.
    fn look_around(&mut self) {
        if self.is_beside() {
            // It has them from the session.
            return self.ask_beside(false);
        }
        // One that is to be made is looked at once it is there.
        if !self.cwd.is_empty() {
            let cwd = self.cwd.clone();
            self.folder_since = Some(self.now);
            self.ask(Ask::Folder { cwd, says: None });
        }
        self.ask(Ask::Settings { show: false });
    }

    /// Takes the session up again on a new connection.
    pub fn reconnect(&mut self) {
        let id = if self.is_kept() {
            std::mem::take(&mut self.session)
        } else {
            String::new()
        };
        // What was only just said didn't get there any more.
        for e in std::mem::take(&mut self.effects) {
            match e {
                Effect::Ask(a) => self.unsent(a),
                e => self.effects.push(e),
            }
        }
        self.gone = false;
        self.openings.clear();
        self.session.clear();
        let cut_off = std::mem::take(&mut self.cut_off);
        let shown = std::mem::take(&mut self.entries);
        let title = std::mem::take(&mut self.title);
        self.had = shown.len() as u64;
        self.open(&id);
        self.cut_off = cut_off;
        if !id.is_empty() {
            (self.entries, self.title, self.stands_in) = (shown, title, Some(self.keys));
        }
        let text = match (id.is_empty(), self.host.as_str()) {
            (true, "") => "The server ended, so this is a new session.".to_owned(),
            (false, "") => {
                "The server ended and was started again. What was running has stopped.".to_owned()
            }
            (true, host) => format!("The connection to {host} was made anew, with a new session."),
            (false, host) => format!("The connection to {host} was made anew."),
        };
        self.later = Some(text);
    }

    /// This never reached the server that is gone. What the user said waits for the next one.
    pub fn unsent(&mut self, a: Ask) {
        self.on_way.retain(|w| *w != a);
        if let Ask::Command { command, .. } = a
            && matches!(command, Command::Prompt { .. } | Command::Shell { .. })
        {
            self.after.push(command);
        }
    }

    /// The connection is lost.
    pub fn lost(&mut self) {
        self.gone = true;
        if self.stands_in.is_none() {
            self.keep_cut_off();
        }
        self.busy = false;
    }

    /// What showed in its place goes.
    fn past_comes(&mut self) {
        if let Some(last) = self.stands_in.take() {
            self.entries.retain(|e| e.key > last);
        }
    }

    /// Keeps what the server has only in its memory of a turn that is going on.
    fn keep_cut_off(&mut self) {
        let mut cut = CutOff {
            waited: self.unheard(),
            ..CutOff::default()
        };
        let mut now = self.entries.iter().skip_while(|e| e.key < self.turn_from);
        for e in now.by_ref().filter(|_| self.busy) {
            match &e.body {
                Body::User(text) => cut.said.push(text.clone()),
                Body::Answer(text) if e.live => cut.answer.clone_from(text),
                _ => {}
            }
        }
        for a in std::mem::take(&mut self.on_way) {
            match a.words() {
                Some(w) if cut.said.contains(&w) || cut.waited.contains(&w) => {}
                Some(w) => cut.waited.push(w),
                None => cut.undone = true,
            }
        }
        self.cut_off = cut;
    }

    /// Shows what the session doesn't know of the turn that was cut off, and gives back the messages
    /// that never came to the model.
    fn mend_cut_off(&mut self) {
        let CutOff {
            said,
            waited,
            answer,
            undone,
        } = std::mem::take(&mut self.cut_off);
        let whole = answer.trim();
        let has = |e: &Entry| matches!(&e.body, Body::Answer(t) if t.contains(whole));
        if !whole.is_empty() && !self.entries.iter().any(has) {
            self.add(Body::Answer(answer));
        }
        let users = self.entries.iter().filter_map(|e| match &e.body {
            Body::User(t) => Some(t.as_str()),
            _ => None,
        });
        let waits = self.queue.iter().map(|q| q.text.as_str());
        let mut known: Vec<_> = users.chain(waits).collect();
        let back: Vec<_> = said
            .into_iter()
            .chain(waited)
            .filter(|t| match known.iter().rposition(|k| k == t) {
                Some(at) => {
                    known.remove(at);
                    false
                }
                None => true,
            })
            .collect();
        if !back.is_empty() {
            if let Some(why) = &mut self.later {
                why.push_str(" What it hadn't come to is in the message box again.");
            }
            self.write_before(&back.join("\n\n"));
        }
        if let Some(why) = self.later.as_mut().filter(|_| undone) {
            why.push_str(" What you changed just before may have to be done again.");
        }
    }

    /// Writes what was said and never arrived in the message box again.
    pub fn take_back_unsent(&mut self) {
        let sent = std::mem::take(&mut self.on_way);
        let words: Vec<_> = sent.iter().filter_map(Ask::words).collect();
        if !words.is_empty() {
            self.write_before(&words.join("\n\n"));
        }
    }

    /// Puts something before what is in the message box.
    fn write_before(&mut self, text: &str) {
        let draft = self.pastes.whole(&self.draft);
        let gap = if draft.trim().is_empty() { "" } else { "\n\n" };
        self.write(&format!("{text}{gap}{draft}"));
    }

    pub fn close(&mut self) {
        if !self.session.is_empty() && !self.ended {
            let session = self.session.clone();
            self.ask(Ask::Close(session));
        }
    }

    // ------------------------------------------------------------ the message box

    /// What it holds, with a word for each long text that was pasted.
    pub fn draft(&self) -> &str {
        &self.draft
    }

    /// What Enter does with a message that is a command of the user's own.
    pub fn runs_yourself(message: &str) -> Option<&'static str> {
        let m = message.trim_start();
        if m.starts_with("!!") {
            Some("runs it as you, and the model doesn't see it")
        } else if m.starts_with('!') {
            Some("runs it as you, and shows it to the model")
        } else {
            None
        }
    }

    /// Puts a message into the message box.
    fn write(&mut self, message: &str) {
        self.draft = self.pastes.boxed(message);
        self.caret = self.draft.len();
        self.effects.push(Effect::Draft(self.draft.clone()));
    }

    /// Begins a search in the message box. What was in there comes back after it.
    pub(crate) fn write_find(&mut self) {
        if !self.draft.trim().is_empty() && !self.finds() {
            self.set_aside = std::mem::take(&mut self.draft);
        }
        self.write("/find ");
    }

    fn finds(&self) -> bool {
        self.draft.trim() == "/find" || self.draft.starts_with("/find ")
    }

    /// Leaves the message box empty, or with what a search had taken the place of.
    fn emptied(&mut self) {
        self.opened.clear();
        let text = std::mem::take(&mut self.set_aside);
        self.write(&text);
    }

    /// The user changed what is in the message box, or moved the caret. Where that would break the
    /// word of a pasted text, or put the caret into it, what the box has to hold instead comes back.
    pub fn typed(&mut self, text: &str, caret: usize) -> Option<(String, usize)> {
        let caret = caret.min(text.len());
        let mended = self.pastes.mend(&self.draft, text, caret);
        let (text, went) = mended.as_ref().map_or((text, caret), |(t, c)| (t, *c));
        let at = self.pastes.beside(text, self.caret, went);
        let other = mended.is_some() || at != caret;
        let other = other.then(|| (text.to_owned(), at));
        let (text, was_empty) = (text.to_owned(), self.draft.is_empty());
        let changed = self.draft != text;
        self.caret = at;
        if changed {
            self.leave_trail();
            self.calm();
            self.draft = text;
            self.history.rest();
            if was_empty {
                self.stir();
            }
            self.words_come(was_empty);
        }
        self.offer(changed);
        other
    }

    /// A session that did nothing for long has let go of its runtime. It has it back by the time the
    /// message is written.
    fn stir(&mut self) {
        let open = !self.session.is_empty() && !self.ended && !self.catches_up && !self.gone;
        let still = self.now.saturating_sub(self.moved) > STILL;
        if open && still && !self.busy && !self.of_agent {
            self.moved = self.now;
            self.tell(Command::Stir);
        }
    }

    /// Takes back what waits, else brings back an earlier message, or a later one. `false` where
    /// there is none.
    pub fn recall(&mut self, back: bool) -> bool {
        // What waits is the last that was said.
        if back && self.draft.is_empty() && self.take_back() {
            return true;
        }
        let Some(text) = self.history.step(back, &self.pastes.whole(&self.draft)) else {
            return false;
        };
        self.write(&text);
        self.menu = None;
        true
    }

    /// The list of earlier messages, or in it the one before.
    pub fn look_through_history(&mut self) {
        if let Some(m) = self.menu.as_mut().filter(|m| m.title == EARLIER) {
            return m.step(false);
        }
        let items: Vec<_> = self
            .history
            .latest()
            .into_iter()
            .map(|t| Item::new(first_line(t, 200), "", Pick::Say(t.to_owned())))
            .collect();
        if items.is_empty() {
            return self.flash("There are no earlier messages here.");
        }
        self.menu = Some(Menu::new(EARLIER, items).searched());
    }

    /// Sends what is in the message box, or does what it says. With `queue` a message waits for
    /// the end of the turn.
    pub fn submit(&mut self, queue: bool) {
        self.leave_trail();
        self.send_box(queue, false);
    }

    /// The same. With `now` it is no answer to a question.
    fn send_box(&mut self, queue: bool, now: bool) {
        let t = self.draft.trim().to_owned();
        if !queue && !now && self.answers_now() {
            return self.answer_written();
        }
        if t.is_empty() {
            return;
        }
        if self.of_agent && self.not_here(&t) {
            return;
        }
        let shell = t.starts_with('!');
        let t = match shell {
            true => self.pastes.plain(&t),
            false => self.pastes.whole(&t),
        };
        self.emptied();
        self.menu = None;
        if self.history.add(&t) {
            self.effects.push(Effect::Remember(t.clone()));
        }
        if !self.stands_behind(&t, queue) {
            self.do_typed(t, queue);
        }
    }

    fn do_typed(&mut self, t: String, queue: bool) {
        if let Some(line) = t.strip_prefix('/')
            && self.slash(line)
        {
            return;
        }
        if t.starts_with('@')
            && let Some(w) = self.wants_side(&t)
        {
            if self.is_beside() {
                self.flash(format!(
                    "@{} is beside a session, and this is a chat beside one.",
                    w.side.name()
                ));
                return self.fill(&t);
            }
            return self.effects.push(Effect::Beside(w));
        }
        if let Some(to) = self.moves_to().filter(|_| self.ended) {
            let why = format!("The session is on its way to {to}. /move stop keeps it here.");
            self.flash(why);
            return self.fill(&t);
        }
        let c = if let Some(command) = t.strip_prefix("!!") {
            Command::Shell {
                command: command.trim().to_owned(),
                share: false,
            }
        } else if let Some(command) = t.strip_prefix('!') {
            Command::Shell {
                command: command.trim().to_owned(),
                share: true,
            }
        } else {
            Command::Prompt { text: t, queue }
        };
        if matches!(&c, Command::Shell { command, .. } if command.is_empty()) {
            return;
        }
        self.send(c);
    }

    /// Gives the session a command that is worth opening one for.
    fn send(&mut self, c: Command) {
        if !self.session.is_empty() && !self.ended && !self.catches_up {
            return self.tell(c);
        }
        self.after.push(c);
        if !self.opens && !self.catches_up {
            // Tried again with each message, since what stood in the way may be dealt with.
            let id = if self.is_kept() {
                self.session.clone()
            } else {
                String::new()
            };
            let was = self.session.clone();
            self.open(&id);
            self.ran_out = was;
        }
    }

    /// Whether what couldn't be given to a session came too late for it. Then it goes to the one
    /// that takes its place.
    fn came_late(&mut self, session: &str, c: &Command) -> bool {
        let says = matches!(
            c,
            Command::Prompt { .. }
                | Command::Run { .. }
                | Command::Later { .. }
                | Command::Shell { .. }
                | Command::Retry
        );
        let ran_out = match self.ended {
            true => session == self.session,
            false => self.opens && session == self.ran_out,
        };
        let late = says && ran_out && !session.is_empty();
        if late {
            self.send(c.clone());
        }
        late
    }

    // ------------------------------------------------------------ leaving things

    /// Leaves the list for the one before it, else stops the turn. Twice with nothing else to leave offers the earlier
    /// messages to go back to.
    pub fn escape(&mut self) {
        if self.back_a_list() {
            return;
        }
        if self.close_paste() {
            return;
        }
        if self.finds() {
            return self.emptied();
        }
        if self.unamend() || self.cancel_question() {
            return;
        }
        // A sub-agent works on while its user goes back.
        if (self.busy || self.compacting || self.runs_own()) && !self.of_agent {
            return self.tell(Command::Abort);
        }
        let typed = !self.draft.is_empty();
        if !typed && !self.has_talk() {
            return;
        }
        if self.last_escape.is_some_and(|t| self.now < t + TWICE) {
            self.calm();
            if typed {
                return self.put_away();
            }
            return self.travel(Trip::Rewind);
        }
        self.last_escape = Some(self.now);
        let hint = if typed {
            "Esc again empties the message box. Up brings it back."
        } else {
            "Esc again goes back to an earlier message."
        };
        // For as long as it is true.
        self.flash = Some((hint.to_owned(), self.now + TWICE));
    }

    /// Whether a second Escape would count with a first.
    pub fn hints(&self) -> bool {
        self.last_escape.is_some()
    }

    /// Something else was done, so a second Escape isn't one any more, and nothing says that it is.
    pub fn calm(&mut self) {
        if self.last_escape.take().is_some() {
            self.flash = None;
        }
    }

    /// Empties the message box. Up finds what was in it.
    fn put_away(&mut self) {
        let text = std::mem::take(&mut self.draft);
        self.history.keep(&self.pastes.whole(&text));
        self.emptied();
        self.menu = None;
        // It may have been about what is gone now.
        self.unflash();
    }

    /// Empties the message box, else stops the turn, and with nothing of that to do leaves the
    /// second time.
    pub fn interrupt(&mut self) {
        if self.menu.as_ref().is_some_and(|m| !m.typed) {
            self.menu = None;
        } else if self.close_paste() {
        } else if !self.draft.is_empty() {
            self.put_away();
        } else if (self.busy || self.compacting || self.runs_own()) && !self.warned() {
            self.last_break = Some(self.now);
            self.tell(Command::Abort);
        } else if self.warned() {
            self.leave(Leaving::Close);
        } else {
            self.last_break = Some(self.now);
        }
    }

    /// A command that the user started with `!` is running.
    pub fn runs_own(&self) -> bool {
        let mut calls = self.entries.iter().rev().filter_map(Entry::call);
        calls.any(|c| c.tool == "!" && c.state == CallState::Running)
    }

    /// A first Ctrl-C was pressed, and a second one leaves.
    pub fn warned(&self) -> bool {
        self.last_break.is_some_and(|t| self.now < t + TWICE)
    }

    pub fn leave(&mut self, how: Leaving) {
        self.effects.push(Effect::Leave(how));
    }

    // ------------------------------------------------------------ modes

    /// Goes on to the next way of working: chat, plan, autopilot.
    pub fn next_mode(&mut self) {
        let mode = self.mode.next();
        self.set_mode(mode);
    }

    /// Goes on to the next of the permission modes that still guard something. The others have to
    /// be picked by name.
    pub fn next_permissions(&mut self) {
        let mode = match self.permissions {
            Permissions::Ask => Permissions::Edits,
            Permissions::Edits => Permissions::Auto,
            _ => Permissions::Ask,
        };
        self.send(Command::Permissions { mode });
    }

    fn set_mode(&mut self, mode: AgentMode) {
        if mode != self.mode {
            self.send(Command::Mode { mode });
        }
    }

    fn shows_cost(&self) -> bool {
        self.setting("show_credits") != "false"
    }

    /// What the turn took that ends with this entry, where that is to show.
    pub fn cost(&self, e: &Entry) -> Option<String> {
        let used = e.cost.as_ref().filter(|_| self.shows_cost())?;
        Some(figure(
            used.credits(),
            used.untold > 0,
            used.input,
            used.output,
        ))
    }

    /// What the session took so far, in a few letters for the edge of the window.
    pub fn spend(&self) -> Option<String> {
        let u = self.usage;
        if !self.shows_cost() || u.input + u.output == 0 {
            return None;
        }
        let nano = u.millicredits.map(|m| m.saturating_mul(1_000_000));
        Some(figure(nano, u.more, u.input, u.output))
    }

    /// Puts what a turn took at its end, which moves as long as work of it goes on.
    fn spent(&mut self, turn: String, used: Tally) {
        if let Some((_, key)) = self.cost_at.take_if(|c| c.0 == turn)
            && let Some(e) = self.entries.iter_mut().rfind(|e| e.key == key)
        {
            e.cost = None;
            e.rev += 1;
        }
        let of_turn = |e: &&mut Entry| !matches!(e.body, Body::User(_));
        let mut last = None;
        for e in self.entries.iter_mut().rev().take_while(of_turn) {
            if matches!(e.body, Body::Answer(_)) {
                last = Some(e);
                break;
            }
            if last.is_none() && matches!(e.body, Body::Call(_) | Body::Error(_)) {
                last = Some(e);
            }
        }
        if let Some(e) = last.filter(|_| used.requests > 0) {
            e.cost = Some(used);
            e.rev += 1;
            self.cost_at = Some((turn, e.key));
        }
    }

    // ------------------------------------------------------------ entries

    /// How much shows of the entry `at`. `turned` says that the user asked for the other of
    /// everything and nothing but lines.
    pub fn shown(&self, at: usize, turned: bool) -> Shown {
        self.shown_by(self.usual(), at, turned)
    }

    /// How much shows of an entry that nobody opened or folded.
    fn usual(&self) -> Shown {
        match self.setting("details") {
            "all" => Shown::All,
            "some" => Shown::Some,
            _ => Shown::Line,
        }
    }

    fn shown_by(&self, usual: Shown, at: usize, turned: bool) -> Shown {
        let e = &self.entries[at];
        let least = match &e.body {
            // What the user ran is there to be read.
            Body::Call(c) if c.tool == "!" => Shown::Some,
            _ if usual == Shown::Some => Shown::Some,
            _ => Shown::Line,
        };
        let thoughts = self
            .thoughts
            .filter(|_| matches!(e.body, Body::Thinking(_)));
        // What it found wrong may stand anywhere in it.
        let doctor = matches!(&e.body, Body::Call(c) if c.tool == "!" && c.args == DOCTOR);
        let open = e
            .open
            .or(thoughts)
            .unwrap_or(doctor || (usual == Shown::All) != turned);
        if open { Shown::All } else { least }
    }

    /// For each line of the conversation: its entry, how much of that shows, and how many entries
    /// share it.
    pub fn lines(&self, turned: bool) -> impl Iterator<Item = (usize, Shown, usize)> {
        let usual = self.usual();
        let mut at = 0;
        std::iter::from_fn(move || {
            let i = at;
            self.entries.get(i)?;
            let shown = self.shown_by(usual, i, turned);
            let n = self.sharing_by(usual, i, turned);
            at += n;
            Some((i, shown, n))
        })
    }

    /// What helps against the error with this key, if that is still what stands in the way.
    pub fn way_on(&self, key: u64) -> Way {
        let is = self.way.filter(|(k, _)| *k == key && !self.busy);
        is.map_or(Way::None, |(_, w)| w)
    }

    /// How many entries from `at` on share its line: files that were read one after another.
    pub fn sharing(&self, at: usize, turned: bool) -> usize {
        self.sharing_by(self.usual(), at, turned)
    }

    fn sharing_by(&self, usual: Shown, at: usize, turned: bool) -> usize {
        let line = |i| self.shown_by(usual, at + i, turned) == Shown::Line;
        let n = self.entries[at..]
            .iter()
            .enumerate()
            .take_while(|(i, e)| e.reads && !e.apart && line(*i))
            .count();
        n.max(1)
    }

    /// Whether the entry `at` is on the line of one before it.
    pub fn is_shared(&self, at: usize, turned: bool) -> bool {
        at > 0 && self.sharing(at - 1, turned) > 1
    }

    /// What was read on a line that `n` entries from `at` on share.
    pub fn shared_line(&self, at: usize, n: usize) -> Brief {
        let mut files: Vec<String> = Vec::new();
        for c in self.entries[at..at + n].iter().filter_map(Entry::call) {
            // Which part of a file it was matters less than which files.
            let what = c.brief().what;
            for f in what.split(", ") {
                if !(f.starts_with("line")
                    || f.starts_with("from line")
                    || files.iter().any(|x| x == f))
                {
                    files.push(f.to_owned());
                }
            }
        }
        Brief {
            verb: "Read".into(),
            what: files.join(", "),
            note: if files.len() > 1 {
                plural(files.len(), "file")
            } else {
                String::new()
            },
            ..Brief::default()
        }
    }

    /// Opens an entry that is folded, and folds one that is open. A line that several share comes
    /// apart first.
    pub fn fold(&mut self, at: usize, turned: bool) {
        if at >= self.entries.len() || !self.entries[at].folds() {
            return;
        }
        if let Body::Pill(_) = &self.entries[at].body {
            return self.read_on(at);
        }
        let n = self.sharing(at, turned);
        if n > 1 {
            for e in &mut self.entries[at..at + n] {
                e.apart = true;
            }
            return;
        }
        let open = self.shown(at, turned) != Shown::All;
        let e = &mut self.entries[at];
        e.open = Some(open);
        let key = e.key;
        self.opens(key, open);
        if open {
            self.want_diff(at);
        }
    }

    fn opens(&mut self, key: u64, open: bool) {
        self.unfolded.retain(|k| *k != key);
        if open {
            self.unfolded.push(key);
        }
    }

    /// Whether Escape closes what the user opened, as there is nothing nearer that it is for.
    pub fn escape_folds(&self) -> bool {
        !(self.unfolded.is_empty()
            || self.menu.is_some()
            || self.opened_paste().is_some()
            || self.finds()
            || !self.questions.is_empty()
            || self.busy
            || self.compacting
            || self.runs_own())
    }

    /// Whether the user opened the entry `at` itself.
    pub fn user_opened(&self, at: usize) -> bool {
        let e = self.entries.get(at);
        e.is_some_and(|e| self.unfolded.contains(&e.key))
    }

    /// What Escape closes among the entries `seen`, which are in view: what is open in the one
    /// whose first line is out of it, `within`, and else what was opened last. Answers with its
    /// key and the entry that it is in.
    pub fn to_fold(&self, seen: Range<usize>, within: Option<usize>) -> Option<(u64, usize)> {
        if !self.escape_folds() {
            return None;
        }
        let find = |among: Range<usize>| {
            self.unfolded.iter().rev().find_map(|k| {
                let mut among = among.clone();
                let at = among.find(|at| self.entries.get(*at).is_some_and(|e| e.key == *k))?;
                Some((*k, at))
            })
        };
        within
            .and_then(|at| find(at..at + 1))
            .or_else(|| find(seen))
    }

    /// The user scrolls up with these entries in view: what was said before the first of them that
    /// is only a line by now comes in its place.
    pub fn scrolls_up(&mut self, seen: Range<usize>) {
        let mut seen = seen.filter(|at| *at < self.entries.len());
        if let Some(at) = seen.find(|at| matches!(self.entries[*at].body, Body::Pill(_))) {
            self.read_on(at);
        }
    }

    /// Asks for what the pill at `at` holds.
    fn read_on(&mut self, at: usize) {
        let e = &mut self.entries[at];
        if let Body::Pill(p) = &mut e.body
            && !p.asked
        {
            p.asked = true;
            e.rev += 1;
            let id = p.id.clone();
            self.tell(Command::ReadPill { id });
        }
    }

    /// Opens every thought, or folds them all again.
    pub fn turn_thoughts(&mut self, turned: bool) {
        let at = |e: &Entry| matches!(e.body, Body::Thinking(_));
        let all: Vec<_> = (0..self.entries.len())
            .filter(|i| at(&self.entries[*i]))
            .collect();
        let open = match all.last() {
            Some(i) => self.shown(*i, turned) != Shown::All,
            None => !self.thoughts.unwrap_or_default(),
        };
        self.thoughts = Some(open);
        for i in all {
            self.entries[i].open = None;
        }
        self.flash(if open {
            "Thoughts are open."
        } else {
            "Thoughts are folded."
        });
    }

    /// Asks for the diff of the turn whose files the entry `at` lists, if it isn't there.
    pub fn want_diff(&mut self, at: usize) {
        if let Some(Body::Changed { turn, diff, .. }) = self.entries.get(at).map(|e| &e.body)
            && diff.is_empty()
        {
            let turn = turn.clone();
            self.tell(Command::Diff { turn, since: false });
        }
    }

    /// Asks for what is different now from before the turn whose files the entry `at` lists. It
    /// comes into [`Chat::since_turn`].
    pub fn want_since(&mut self, at: usize) {
        if let Some(Body::Changed { turn, .. }) = self.entries.get(at).map(|e| &e.body) {
            let turn = turn.clone();
            self.tell(Command::Diff { turn, since: true });
        }
    }

    /// The entries go with the rest again.
    pub fn unfold_all(&mut self) {
        self.thoughts = None;
        self.unfolded.clear();
        for e in &mut self.entries {
            (e.open, e.apart) = (None, false);
        }
    }

    /// How many sub-agents are at work.
    pub fn agents_at_work(&self) -> usize {
        let below = |c: &Call| {
            let steps = Step::flat(&c.steps);
            steps.iter().filter(|s| s.1.sub.works).count()
        };
        let calls = self.entries.iter().filter_map(Entry::call);
        let agents = calls.filter(|c| c.is_agent());
        agents.map(|c| usize::from(c.sub.works) + below(c)).sum()
    }

    /// Moves the command that runs into the background.
    pub fn to_background(&mut self) {
        let running = self.entries.iter().rev().find_map(|e| {
            let c = e.call()?;
            (c.tool == "bash" && c.state == CallState::Running).then(|| c.id.clone())
        });
        match running {
            Some(call) => self.tell(Command::Background { call }),
            None => self.flash("No command is running."),
        }
    }
}

#[cfg(test)]
mod tests;
