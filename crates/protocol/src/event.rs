use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    AgentMode, Command, Field, GoalState, IntentState, Keep, Permissions, PullOf, Spending, Tally,
    Thread, Verdict,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    /// The most tokens a conversation has with it, as it is by itself.
    pub context: u64,
    /// What it holds with long context, for one that holds more then: it is used as its id with
    /// [`crate::LONG`] behind it.
    pub long: u64,
    /// What long context costs beside the other, such as `2x`, for what goes in and what comes out.
    /// Empty where nobody says.
    pub long_in: String,
    pub long_out: String,
    /// The levels of effort it takes, if any, and the one it has by itself.
    pub efforts: Vec<String>,
    pub effort: String,
    /// Its price beside the base rate, such as `0.33x`.
    pub cost: String,
    /// The account's settings have it turned off.
    pub off: bool,
}

/// What the account may use in a period, and has used.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Quota {
    /// Such as `premium requests`.
    pub name: String,
    pub used: u64,
    /// 0 for no limit.
    pub limit: u64,
    /// The share that is left, in percent.
    pub left: u64,
    /// When it starts anew, as a date.
    pub resets: String,
}

/// A file that differs between two moments. `kind` is `added`, `deleted` or `changed`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileChange {
    pub path: String,
    pub kind: String,
    pub add: u64,
    pub del: u64,
    /// Somebody else changed it too, so taking it back loses more than the turn's work.
    pub mine: bool,
}

/// One message of the user's that a session can go back to, with the files its turn changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Point {
    pub id: String,
    pub text: String,
    pub files: Vec<FileChange>,
}

/// What it is that waits.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Waits {
    /// A message for when the turn is over.
    #[default]
    Message,
    /// A message for the model's next step.
    Step,
    /// A slash command.
    Command,
    /// Another model or effort.
    Model { model: String, effort: String },
}

/// Something that was said and hasn't happened yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queued {
    pub id: u64,
    pub text: String,
    #[serde(default)]
    pub what: Waits,
    /// It came by itself, such as a message on a schedule.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub comes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub verdict: Verdict,
    pub rule: String,
    pub keep: Keep,
    /// The program that it is set up in, where that isn't cheaphand.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub from: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: u64,
    pub text: String,
    pub seconds: u64,
    pub once: bool,
    /// Milliseconds until it is due.
    pub due: u64,
}

/// A command in the background, or a sub-agent, which has no log.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskInfo {
    pub id: String,
    /// The tool call that started it.
    pub call: String,
    pub command: String,
    /// `running`, or how it ended.
    pub status: String,
    pub ms: u64,
    /// The file its output goes to.
    pub log: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServer {
    pub name: String,
    /// `unused` until a tool of it is called, then `pending`, `connected`, `failed` or
    /// `needs-auth`; `disabled` while it is off.
    pub status: String,
    pub error: String,
    pub tools: Vec<String>,
    /// The user turned this one off, whatever holds for all of them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
}

/// One kind of thing in the context, and its tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextPart {
    pub name: String,
    pub tokens: u64,
}

/// The summary that stands for what was compacted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    /// They are counted through the whole session, from 1.
    pub n: u64,
    /// What it is called where the summary has no title of its own.
    #[serde(default)]
    pub label: String,
    /// As the model has it.
    pub text: String,
    /// About how many tokens it stands for.
    #[serde(default)]
    pub before: u64,
}

/// What the user can do about an error of the model's. Each is a slash command too.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    #[default]
    None,
    /// Only try again, with [`crate::Command::Retry`], which goes on after the others too.
    Retry,
    Login,
    Model,
    Compact,
}

impl Way {
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }

    pub fn command(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Retry => "retry",
            Self::Login => "login",
            Self::Model => "model",
            Self::Compact => "compact",
        }
    }
}

/// An answer to choose for [`Event::Question`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub label: String,
    pub about: String,
    /// What the answer is where that isn't the label.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub value: String,
}

impl Choice {
    pub fn new(label: impl Into<String>, about: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            about: about.into(),
            value: String::new(),
        }
    }

    /// What the answer is when this is picked.
    pub fn given(&self) -> &str {
        if self.value.is_empty() {
            &self.label
        } else {
            &self.value
        }
    }

    pub(crate) fn is(&self, given: &str) -> bool {
        self.given() == given
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// A session is open. `resumed` says its earlier messages come before this.
    Ready {
        model: String,
        effort: String,
        cwd: String,
        resumed: bool,
        #[serde(default)]
        mode: AgentMode,
        #[serde(default)]
        permissions: Permissions,
        /// Which of these are so because another program's settings say it, by their names.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lent: Vec<String>,
    },
    User {
        text: String,
    },
    /// A piece of the answer being written, and of the model's reasoning.
    Delta {
        text: String,
    },
    Thinking {
        text: String,
    },
    /// The whole message the pieces made.
    Answer {
        text: String,
    },
    ToolStart {
        id: String,
        tool: String,
        args: String,
    },
    ToolOutput {
        id: String,
        text: String,
    },
    ToolEnd {
        id: String,
        ok: bool,
        output: String,
        ms: u64,
    },
    /// The turn waits for a [`crate::Command::Answer`] with this id. `call` is the tool call it is
    /// about, `why` says why it is asked, and `suggest` are rules that would let it through.
    Permission {
        id: String,
        call: String,
        tool: String,
        detail: String,
        #[serde(default)]
        why: String,
        #[serde(default)]
        suggest: Vec<String>,
        /// It only changes files of the project, which [`crate::Permissions::Edits`] lets run.
        #[serde(default)]
        edits: bool,
    },
    Settled {
        id: String,
        allowed: bool,
    },
    /// The model asks the user something, or an MCP server does, and the turn waits for a
    /// [`crate::Command::Reply`].
    Question {
        id: String,
        text: String,
        choices: Vec<Choice>,
        /// What is asked where that is more than one thing with some choices.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        fields: Vec<Field>,
        /// The MCP server that asks, or nothing for the model.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        server: String,
    },
    Answered {
        id: String,
        text: String,
    },
    /// `context` of `limit` tokens are in use, and at `compact_at` the conversation is summarized.
    /// The rest are totals of this session.
    Usage {
        context: u64,
        limit: u64,
        #[serde(default)]
        compact_at: u64,
        input: u64,
        output: u64,
        cached: u64,
        /// Thousandths of an AI credit, where Copilot tells the cost.
        #[serde(default)]
        millicredits: u64,
        /// How many requests that is, and how many of them had no cost told: with all of them, 0
        /// credits is no zero.
        #[serde(default)]
        requests: u64,
        #[serde(default)]
        untold: u64,
    },
    /// What was used since the message `turn` of the user's, until the next one. It may come again,
    /// since work in the background goes on.
    Spent {
        turn: String,
        used: Tally,
    },
    /// An answer to [`crate::Command::Usage`].
    Spending {
        spending: Box<Spending>,
    },
    /// An answer to [`crate::Command::Quota`].
    Quota {
        list: Vec<Quota>,
    },
    Busy,
    /// The turn is over.
    Idle {
        aborted: bool,
    },
    /// All that waits, in the order in which it is done. `held`: after a stop or a failure it stays
    /// until the user says something, or [`crate::Command::Force`].
    Queue {
        list: Vec<Queued>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        held: bool,
    },
    /// What `to` took back, for its message box. Without a text it was too late: the model has it.
    TakenBack {
        to: u64,
        id: u64,
        text: String,
    },
    /// The model never answered this message, which was taken back just as it went in: the
    /// conversation is as if it hadn't been said.
    Unsaid {
        text: String,
    },
    /// All that was said before this slash command of `to` is done, so it does it now, and says so
    /// with [`crate::Command::Done`].
    Due {
        to: u64,
        id: u64,
        line: String,
    },
    Title {
        text: String,
    },
    /// Those that the account has, or why they can't be had.
    Models {
        list: Vec<ModelInfo>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        failed: String,
        /// This is what was known before. The list is being asked for anew, and follows.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        more: bool,
    },
    /// With `waited` it was asked for a while ago.
    ModelChanged {
        id: String,
        effort: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        waited: bool,
    },
    Mode {
        mode: AgentMode,
        permissions: Permissions,
    },
    Rules {
        list: Vec<Rule>,
    },
    /// The goal, how many turns it took so far, and what the last check found.
    Goal {
        text: String,
        state: GoalState,
        turns: u64,
        why: String,
    },
    /// What the user wants of the session, in their words, and one that isn't pinned yet.
    Intent {
        text: String,
        state: IntentState,
        #[serde(default)]
        draft: String,
    },
    /// Why it goes on no further: autopilot is `done`, `blocked`, at its `limit` or `failed`, or the
    /// `credits` are used up, whatever way it works in.
    Landed {
        how: String,
        why: String,
    },
    /// An answer to [`crate::Command::Btw`].
    Aside {
        question: String,
        answer: String,
    },
    Schedules {
        list: Vec<Schedule>,
    },
    Tasks {
        list: Vec<TaskInfo>,
    },
    Mcp {
        list: Vec<McpServer>,
        /// The user turned all of them off.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        off: bool,
    },
    /// The model edited its own context.
    ContextEdited {
        before: u64,
        after: u64,
    },
    Compacting,
    Compacted {
        before: u64,
        after: u64,
        summary: String,
        /// The number of its checkpoint, or 0.
        #[serde(default)]
        n: u64,
        /// What the summary took.
        #[serde(default, skip_serializing_if = "Tally::is_empty")]
        used: Tally,
    },
    /// A part of the conversation was put aside: `text` stands for it, after a line that says where
    /// it is. What was there is kept word for word under `id`.
    Pill {
        id: String,
        label: String,
        /// About how many tokens it held, and how many stand for it now.
        before: u64,
        after: u64,
        text: String,
        /// The number of its checkpoint, or 0.
        #[serde(default)]
        n: u64,
        /// What the summary took.
        #[serde(default, skip_serializing_if = "Tally::is_empty")]
        used: Tally,
        /// Where it stands, when it was made just now: after how many of the user's messages and
        /// other pills, and before how many. Without it, it stands where it is told.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<(usize, usize)>,
    },
    /// A summary to look over before it stands for anything.
    Draft {
        text: String,
    },
    /// What a pill holds, as it happened.
    PillRead {
        id: String,
        events: Vec<Event>,
    },
    /// What a pill held is back in its place.
    PillGone {
        id: String,
    },
    /// The summaries of all that was compacted, the oldest first.
    Checkpoints {
        list: Vec<Checkpoint>,
    },
    Context {
        parts: Vec<ContextPart>,
        /// What of that goes with every request, piece by piece: those of the prompt, each file
        /// of instructions, each tool. The tokens are estimated.
        #[serde(default)]
        loaded: Vec<ContextPart>,
        limit: u64,
        compact_at: u64,
        /// The profile that the session goes by.
        #[serde(default)]
        profile: String,
    },
    /// The pull request that the session is about, and what is new there.
    Pull {
        pull: PullOf,
    },
    /// The model writes the arguments of a call that isn't made yet: the next `piece` of their
    /// JSON. Like [`Event::Wrote`] it only goes to a client that asked for it with `session.pair`.
    Writing {
        call: String,
        tool: String,
        piece: String,
    },
    /// Files that a command changed, by their paths from `root`.
    Wrote {
        root: String,
        files: Vec<FileChange>,
    },
    /// What a shell of the user's own wrote, in Base64, up to the byte `at` of all it ever wrote.
    /// With `anew` it doesn't go on from the last piece: what was there before is gone. It only goes
    /// to a client that has the shell open.
    ShellOutput {
        shell: String,
        at: u64,
        #[serde(default)]
        anew: bool,
        data: String,
    },
    /// The shell is over.
    ShellEnded {
        shell: String,
    },
    /// All that was said in a session before it was opened, as the server gets it. Clients get each of
    /// these by itself, or the last of them.
    Past {
        events: Vec<Event>,
    },
    /// To a client that asks for pages and got a `glance`: what it has of the past isn't what was said,
    /// and all of it goes. What follows takes its place, with `before` things before that, which
    /// [`session.earlier`](crate::Earlier) tells.
    Earlier {
        before: u64,
    },
    /// Files that a turn changed.
    Changed {
        turn: String,
        files: Vec<FileChange>,
    },
    Diff {
        turn: String,
        /// It has what came after the turn too.
        #[serde(default)]
        since: bool,
        text: String,
    },
    /// The user's messages, oldest first. `back` says what of the last rewind can be taken back:
    /// `talk`, `files`, `both` or nothing. `why` says why the changes of files aren't known.
    Points {
        list: Vec<Point>,
        back: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        why: String,
    },
    /// What a rewind would do to the files. `left` can't be put back; `why` says why there is nothing.
    Plan {
        at: String,
        files: Vec<FileChange>,
        left: Vec<String>,
        why: String,
    },
    /// The conversation goes on in the session `to`. `how` is `fork`, `rewind` or `back`, and `text`
    /// the message a rewind went back to.
    Moved {
        to: String,
        how: String,
        text: String,
    },
    /// Sign in by entering `code` at `url`. Without a code, opening `url` is enough.
    Device {
        url: String,
        code: String,
    },
    SignedIn {
        login: String,
    },
    Note {
        text: String,
    },
    /// `way` is what helps, once the turn is over.
    Error {
        text: String,
        #[serde(default, skip_serializing_if = "Way::is_none")]
        way: Way,
    },
    /// The message before this was sent then, in milliseconds of Unix time.
    Sent {
        at: u64,
    },
    /// Only an older server on another machine says it: the message before this is for the
    /// sub-agent's turn at work, and the model hasn't read it yet. Now that is in [`Event::Queue`].
    Waits,
    /// The model reads the first of those messages now.
    Heard,
    /// No summary is being written any more, and the conversation is as it was.
    Uncompacted,
    /// The model broke off and is asked again: what it had written of its answer is void.
    Again,
    /// The call `call` of the `agent` tool started the session `child`, which goes its own way. With
    /// `handed` it works for this one until it has given its result, and what it does comes here too.
    Child {
        call: String,
        child: String,
        title: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        handed: bool,
    },
    /// More about the sub-agent that the call `call` of the `agent` tool started: a few words on what
    /// it is for, the named agent that it works as, the model it is on, and what it used so far.
    /// What isn't known is empty. The latest one holds.
    Agent {
        call: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        title: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        name: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        model: String,
        #[serde(default, skip_serializing_if = "Tally::is_empty")]
        used: Tally,
    },
    /// A message that the agent of another session sent, because its user asked for it.
    Told {
        from: String,
        title: String,
        text: String,
    },
    /// The comments on lines of the changes, all of them, whenever one of them is different.
    Notes {
        threads: Vec<Thread>,
    },
    /// The session is closed; nothing more comes.
    Stopped,
    /// These came too late for the session, which was ending. They go to whoever gave them, after
    /// [`Event::Stopped`], and are for the session that is opened in its place.
    Unheard {
        commands: Vec<Command>,
    },
    /// Something in the list of sessions is different now, of whichever session: one came or went,
    /// began or ended to work or to wait, or its owner changed what is kept about it. It comes to
    /// everybody who asked for the list, with no session.
    Sessions,
    /// An intent or the inbox is different now. It comes to everybody who asked for them, with no
    /// session.
    Intents,
    /// A setting was changed, here or in another window. It comes to the same people.
    Settings,
}

impl Event {
    /// Whether a session shows this of what it handed off, or it is only for those who look at that.
    pub const fn shows_above(&self) -> bool {
        matches!(
            self,
            Self::Child { .. }
                | Self::Agent { .. }
                | Self::User { .. }
                | Self::Delta { .. }
                | Self::Answer { .. }
                | Self::Thinking { .. }
                | Self::Queue { .. }
                | Self::Busy
                | Self::Idle { .. }
                | Self::Error { .. }
                | Self::ToolStart { .. }
                | Self::ToolOutput { .. }
                | Self::ToolEnd { .. }
                | Self::Writing { .. }
                | Self::Wrote { .. }
                | Self::Permission { .. }
                | Self::Settled { .. }
                | Self::Note { .. }
                | Self::ContextEdited { .. }
        )
    }

    /// One that nothing helps against but to do something else.
    pub fn error(text: impl Into<String>) -> Self {
        Self::Error {
            text: text.into(),
            way: Way::None,
        }
    }

    /// A question of the model's with some choices.
    pub fn question(
        id: impl Into<String>,
        text: impl Into<String>,
        choices: impl IntoIterator<Item = Choice>,
    ) -> Self {
        Self::Question {
            id: id.into(),
            text: text.into(),
            choices: choices.into_iter().collect(),
            fields: Vec::new(),
            server: String::new(),
        }
    }
}

/// An event, and the sub-agent that it is about if it isn't about the session itself: `agent` is
/// the id of the `agent` tool call that started it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Happened {
    pub agent: Option<String>,
    pub event: Event,
}

impl From<Event> for Happened {
    fn from(event: Event) -> Self {
        Self { agent: None, event }
    }
}

impl Happened {
    /// It in one JSON object, written and read without a tree of values between.
    pub fn to_json(&self) -> String {
        #[derive(Serialize)]
        struct Flat<'a> {
            #[serde(skip_serializing_if = "Option::is_none")]
            agent: Option<&'a str>,
            #[serde(flatten)]
            event: &'a Event,
        }
        let flat = Flat {
            agent: self.agent.as_deref(),
            event: &self.event,
        };
        serde_json::to_string(&flat).unwrap_or_default()
    }

    /// Reads it from a value.
    pub fn from_value(v: Value) -> Option<Self> {
        let agent = v["agent"].as_str().filter(|a| !a.is_empty());
        let agent = agent.map(str::to_owned);
        let event = serde_json::from_value(v).ok()?;
        Some(Self { agent, event })
    }

    /// Reads what [`Happened::to_json`] wrote. `None` for an event that this version doesn't know.
    pub fn from_json(text: &str) -> Option<Self> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Whose {
            agent: Option<String>,
        }
        let Whose { agent } = serde_json::from_str(text).ok()?;
        let agent = agent.filter(|a| !a.is_empty());
        let event = serde_json::from_str(text).ok()?;
        Some(Self { agent, event })
    }
}
