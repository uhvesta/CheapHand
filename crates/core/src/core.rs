//! The agent's logic without its machinery: what happened goes in, from the runtime, the commands
//! in flight and the user, and what to do about it comes out as [`Fx`]. It starts no process and
//! waits for nothing, so tests drive it with plain data.

mod aim;
mod cut;
mod drive;
mod events;
mod form;
mod glance;
pub(crate) mod instruct;
mod intent;
mod line;
mod login;
mod own;
mod pastes;
mod permit;
mod pills;
mod replies;
pub(crate) mod servers;
mod swap;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use cheaphand_protocol::{
    AgentMode, Checkpoint, Command, ContextPart, Event, FileChange, Keep, LONG, Listing, ModelInfo,
    OwnPrompt, Permissions, Point, Reaction, Rule, Schedule, Tally, TaskInfo, Verdict, Way,
};
use serde_json::{Value, json};

pub use aim::{BEGUN, DRAFT, WRITTEN, above_path, aim_path};
pub(crate) use drive::Goal;
use drive::{Landing, Timer};
pub(crate) use events::{PROVIDER_NAME, plain_model, tool_line};
use form::Question;
pub(crate) use intent::{Beside, intent_skill};
pub use intent::{keep_draft, said_path};
use line::{Line, Say};
use login::Login;
pub(crate) use own::{load_own, save_own};
use permit::Pending;
use pills::Put;
pub(crate) use pills::{START, Want};
pub(crate) use servers::LOGIN_TO;
use swap::{Moving, Stage, Withheld};

use crate::between::{Bounds, find_session, from_other};
use crate::config::{Borrowed, expand_home};
use crate::filetools::{FileCall, Seen};
use crate::json::Json;
use crate::limits::CompactRules;
use crate::pressed::Items;
use crate::profile::{Profile, Profiles, Sizes, Unpicked};
use crate::prompt::{Prompts, tokens_of};
use crate::rules::{Ground, Rules};
use crate::runtime::sees;
use crate::served::Wish;
use crate::spending::{Charge, For, Ledger};
use crate::store::{Owed, no_way_in, room_in, session_dir};
use crate::text::{count, duration, first_line, next_paste, one_line};
use crate::toolset::{Doer, Toolset};
use crate::transcript::{Item, Written, encode, fold};

/// What a call to the runtime was for, so that its reply finds its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ask {
    Auth,
    /// Why nobody is signed in.
    AuthWhy,
    /// Whether a sign-in has turned up since, and then that the session has it.
    AuthAgain,
    AuthApply {
        login: bool,
    },
    /// Who is signed in as `/login` is asked for.
    LoginLook,
    LoginBegin,
    LoginStep {
        flow: String,
    },
    ModelNow,
    /// Which models are small, to pick a profile by.
    Sizes,
    History,
    Send,
    /// A message for the turn that runs, by its number in the line; what is added to it; and that it
    /// is taken back.
    Give {
        id: u64,
    },
    Append {
        id: u64,
    },
    Withdraw {
        id: u64,
    },
    /// What the runtime still has of those, once a turn is over.
    Pending(u64),
    /// Stops the summary that is being written.
    GiveUp,
    /// With `more` it is what was known before, and the new list follows.
    Models {
        more: bool,
    },
    Quota,
    Model {
        id: String,
        effort: String,
        /// It had to wait.
        waited: bool,
    },
    Compact,
    /// Whether the turn of this number still runs, after it was stopped or this was asked so many
    /// times before.
    Stopped(u64, u8),
    /// How full the context is, to know it before the next message or to show it. The runtime can
    /// only tell once the session's tools are in place.
    Tools {
        show: bool,
    },
    Room {
        show: bool,
    },
    /// A copy of the conversation before the message `at`.
    Branch {
        at: String,
        title: String,
        rewind: bool,
        /// What it begins with, when that isn't what the runtime copies.
        start: Option<Vec<Value>>,
    },
    /// The conversation, to go back to a message that is put aside.
    BranchIn {
        at: String,
        title: String,
        rewind: bool,
    },
    /// The steps that put another context in place.
    SwapAbort,
    /// The whole conversation, to put it aside or to put back what was.
    PillKeep(Want),
    /// A summary of a part, and one that is only to be looked at.
    PillWords(u64),
    PillDraft,
    PillBack {
        id: String,
    },
    SwapEmpty,
    SwapImport,
    SwapPoints,
    /// How far it came, after something failed.
    SwapCheck,
    SwapCompact,
    SwapGo,
    GoalCheck,
    Aside {
        question: String,
    },
    McpLogin {
        name: String,
    },
    /// The conversation as it was written down, for a turn that goes on in another runtime.
    Caught,
    /// Nothing depends on the reply.
    Other,
}

/// What is to be run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Work {
    Shell,
    /// The command of a tool of the user's, with the arguments as JSON and as variables.
    Custom {
        input: String,
        vars: Vec<(String, String)>,
    },
    File(FileCall),
}

/// What a model hears that hands nothing on.
const NO_TASK: &str = "agent: task is empty; nothing was started";

/// Whose command it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Runner {
    Model,
    /// The user, and whether the model gets to see it.
    User {
        share: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JobSpec {
    /// The tool call, or a name for the user's own command.
    pub call: String,
    pub work: Work,
    /// Of a shell; empty for work on a file.
    pub command: String,
    /// Seconds it may take.
    pub timeout: u64,
    pub runner: Runner,
    pub background: bool,
}

/// How a command went: `text` is its output, cut to size, and `status` says how it ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct JobDone {
    pub text: String,
    /// Empty where the text says it all.
    pub status: String,
    pub ok: bool,
    pub ms: u64,
    /// What the user sees in place of the text and the status, where that is something else.
    pub shown: Option<String>,
    /// It was a tool for files, whose text says how it went.
    pub file: bool,
}

/// A command that goes on in the background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Started {
    pub call: String,
    /// Its name there.
    pub id: String,
    pub command: String,
    pub log: String,
}

/// A task for a sub-agent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AgentSpec {
    pub call: String,
    pub task: String,
    /// The named agent that is asked for, or empty.
    pub kind: String,
    /// Whoever asks goes on, and hears of it when it is done.
    pub background: bool,
    /// Empty for a sub-agent, `new` for a session of its own, or the id of one that it is for.
    pub session: String,
    /// A few words on what it is for.
    pub title: String,
    /// The model that is asked for, and whether that is its id by now and not what people call it.
    pub model: String,
    pub named: bool,
    /// How hard that is to think, or empty.
    pub effort: String,
    /// It isn't the user's word that led to it.
    pub guest: bool,
}

/// A tool call for a second model to look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JudgeSpec {
    pub id: String,
    pub tool: String,
    pub detail: String,
    /// What the user said, the latest last.
    pub said: Vec<String>,
}

/// A copy of the conversation that was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Branched {
    pub id: String,
    /// The message it stops before, or empty.
    pub at: String,
    pub title: String,
    pub rewind: bool,
    /// What it begins with, when that isn't what the runtime copied.
    pub start: Option<Vec<Value>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Outgoing {
    pub method: &'static str,
    pub params: Value,
    pub ask: Ask,
}

/// What the core wants done.
#[derive(Debug, Default)]
pub(crate) struct Fx {
    pub events: Vec<Event>,
    /// How many of these tell what was said before the session was opened, once that is known.
    pub past: Option<usize>,
    /// To be done as if the user gave them now, one after the other.
    pub commands: Vec<Command>,
    pub calls: Vec<Outgoing>,
    /// Open the session, or resume it.
    pub open: bool,
    /// Close it before that, since it is there already with nothing in it.
    pub anew: bool,
    /// Tell which models there are.
    pub models: Option<Listing>,
    /// The runtime works for this account, or for nobody.
    pub account: Option<String>,
    pub jobs: Vec<JobSpec>,
    pub agents: Vec<AgentSpec>,
    /// Calls of the tools of MCP servers, and what each wants.
    pub served: Vec<(String, Wish)>,
    /// How far the agent says that it is with its intent: the call, and its arguments.
    pub progress: Vec<(String, Value)>,
    /// What requests took, to be written down.
    pub charges: Vec<Charge>,
    pub judge: Vec<JudgeSpec>,
    /// Answers to tool calls: the call, the text and whether it went well.
    pub results: Vec<(String, String, bool)>,
    /// Answers to permission requests: the request, the answer, and what to say with a no.
    pub permits: Vec<(String, bool, String)>,
    /// Answers to what MCP servers ask: the request, what the user did, and what is filled in.
    pub filled: Vec<(String, Reaction, Option<Value>)>,
    /// End every command that isn't in the background.
    pub kill: bool,
    pub kill_tasks: Vec<String>,
    /// With `kill`: the sub-agents go on in the background instead.
    pub leave: bool,
    /// Commands to go on in the background.
    pub detach: Vec<String>,
    /// Start the runtime anew without these variables; its session isn't open yet.
    pub start_without: Vec<String>,
    /// Messages that have another id now.
    pub renamed: Vec<(String, String)>,
    /// The conversation was put in again, so its messages are counted anew.
    pub repointed: bool,
    pub branched: Option<Branched>,
    /// Rules to write down, or to take out where the flag says so.
    pub keep: Vec<(Rule, bool)>,
    /// The file with the context, if it can't be written, and why.
    pub unwritten: Option<(PathBuf, String)>,
}

impl Fx {
    fn call(&mut self, method: &'static str, params: Value, ask: Ask) {
        self.calls.push(Outgoing {
            method,
            params,
            ask,
        });
    }

    fn note(&mut self, text: impl Into<String>) {
        self.events.push(Event::Note { text: text.into() });
    }

    fn error(&mut self, text: impl Into<String>) {
        self.failed(text, Way::None);
    }

    /// An error that the user has a way out of.
    fn failed(&mut self, text: impl Into<String>, way: Way) {
        self.events.push(Event::Error {
            text: text.into(),
            way,
        });
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CoreOptions {
    pub home: PathBuf,
    pub profiles: Arc<Profiles>,
    /// The kind of chat that it is, by the name of its profile; empty for a session.
    pub kind: String,
    /// Nobody said how hard the model should think, so its profile may.
    pub free_effort: bool,
    pub prompts: Arc<Prompts>,
    /// What comes after the text of the prompt, such as a named agent's instructions.
    pub role: String,
    pub bash_timeout: u64,
    pub compact: bool,
    pub compact_rules: CompactRules,
    pub compact_keep: String,
    pub autopilot_turns: u64,
    pub goal_turns: u64,
    /// How many AI credits they may use by themselves, 0 for no limit.
    pub most_credits: u64,
    /// The model for plan mode; empty takes the session's.
    pub plan_model: String,
    pub builtins: Vec<String>,
    /// Offer the model the tools `agent` and `ask`.
    pub agents: bool,
    pub questions: bool,
    /// Nobody is there to answer anything.
    pub unattended: bool,
    /// The tool `agent` can start sessions too.
    pub sessions: bool,
    /// The session has an intent in the tree of them.
    pub intent: bool,
    /// It works for another agent.
    pub child: bool,
    /// The task that it begins with came of another session's message.
    pub guest: bool,
    /// The models come from a provider with the user's own key.
    pub own_provider: bool,
    /// They take pictures.
    pub vision: bool,
    /// The models of that provider, for a user to pick from.
    pub models: Vec<String>,
    /// Variables with a GitHub token that the runtime was given and that it can do without.
    pub shared_tokens: Vec<String>,
    /// The runtime was given a token that is meant for Copilot.
    pub copilot_token: bool,
}

/// A model and its effort.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Using {
    pub model: String,
    pub effort: String,
}

#[derive(Debug, Default)]
pub(crate) struct Core {
    pub opts: CoreOptions,
    pub session: String,
    pub model: String,
    pub effort: String,
    /// What the session goes back to after planning with another model.
    pub after_plan: Option<Using>,
    /// Set once a session has one, which it keeps.
    pub profile: Option<Profile>,
    pub tools: Toolset,
    /// Which models are small, as far as that is known.
    pub sizes: Sizes,
    /// Copilot was asked for that.
    sizes_asked: bool,
    /// The runtime is told which size of context the model is to have.
    pub tiers: bool,
    /// Its front end was told that it is open.
    greeted: bool,
    /// The MCP servers that there are here, and those that the user turned off.
    pub servers: servers::Servers,
    /// Tool calls that can't work, with the reason, which needed no answer.
    doomed: Vec<(String, String)>,
    /// The calls that were judged, each with its command. A hook can let one run without.
    weighed: Vec<(String, String)>,
    /// The calls of servers' tools that the user was asked about before they were made, each with the
    /// tool. The server is asked for it only then, and no hook there comes in between.
    agreed: Vec<(String, String)>,
    /// The calls that a hook let run, and that wait for the user's word all the same.
    let_by_hook: Vec<Value>,
    /// The files of calls that were judged and haven't run yet.
    looked: Vec<(String, Seen)>,
    /// What it has from the settings of other programs.
    pub lent: Borrowed,
    pub title: String,
    /// The user gave the title, so the runtime's own don't replace it.
    pub named: bool,
    pub ready: bool,
    pub busy: bool,
    pub mode: AgentMode,
    pub permissions: Permissions,
    pub rules: Rules,
    pub ground: Ground,
    /// What the agent hears with the first message, while there was none.
    pub hears: String,
    /// What it hears with the next one, since it came from another machine.
    pub came: String,
    /// The user's messages with their ids, to go back to.
    pub points: Vec<Point>,
    /// Files that earlier turns changed, by the message each began with, to show on a resume.
    pub known_files: HashMap<String, Vec<FileChange>>,
    pub goal: Option<Goal>,
    /// The session that this is a chat beside.
    pub beside: Option<Beside>,
    /// What that one lets happen, and so the most that happens here.
    pub most: Option<Bounds>,
    intent: intent::Intent,
    /// The intent that the agent has in its conversation.
    told_intent: Option<String>,
    /// The instructions of its own that its system prompt has, and those that its agent heard of last,
    /// where that is known.
    own_prompt: OwnPrompt,
    told_prompt: Option<String>,
    /// A chat beside a session was told so, and how long the other conversation was.
    oriented: bool,
    said_lines: usize,
    pub context: u64,
    pub limit: u64,
    /// Pictures that messages may name, with their full paths.
    pub images: HashMap<String, PathBuf>,
    resuming: bool,
    /// How far the records are told.
    walk: glance::Walk,
    /// What the user ran themselves.
    pub own: Vec<own::OwnCall>,
    old_points: Vec<Point>,
    /// The conversation as the model sees it.
    items: Items,
    /// What the user said, the latest last. Not from `items`: the model edits those, and what a
    /// sub-agent or a pill begins with is the model's own.
    words: Vec<String>,
    /// Events that are in it already.
    seen: HashSet<String>,
    /// The first event of the conversation: truncating there empties it.
    first: String,
    /// What goes in place of the conversation, until it is there.
    moving: Option<Moving>,
    /// What to tell once it is in place.
    placed: Vec<Event>,
    /// It began with a conversation that wasn't in place yet.
    starting: bool,
    /// Summaries that the runtime wrote by itself, for which there is no pill.
    lone: Vec<Checkpoint>,
    /// What the summary that is being written took so far.
    summing: Tally,
    /// What a summary is being written of.
    put: Option<Put>,
    /// The user stopped it, and which one of a part that is asked for now.
    given_up: bool,
    pill_no: u64,
    /// The summary is of a part, which is asked for as a question.
    wording: bool,
    /// The context file as it was last written, if it could be.
    written: Option<Written>,
    edited: Option<Vec<Item>>,
    /// The context goes in as a summary.
    squeeze: bool,
    withheld: Vec<Withheld>,
    stage: Stage,
    /// The conversation is being summarized between turns.
    pub compacting: bool,
    /// The session or its model is new, and it isn't known yet how full the context is.
    sizing: bool,
    /// The context after the last summary, below which another would gain nothing.
    floor: u64,
    /// Tool calls that have started and not ended.
    open_calls: Vec<String>,
    ended: Vec<String>,
    pending: Vec<Pending>,
    questions: Vec<Question>,
    /// What the user said that hasn't happened yet.
    line: Line,
    /// The turn is over for an agent that goes on by itself, once this is done: another model, or a
    /// summary.
    turning: bool,
    /// The turn is stopped to go on with what waits.
    forced: bool,
    /// The model was given a message and hasn't said anything since.
    unanswered: bool,
    /// What the harness says, as the model gets it, that waits for the summary.
    parked: Vec<String>,
    /// What it said to the running turn and the model hasn't come to. The runtime drops that where
    /// the turn is stopped.
    steered: Vec<String>,
    /// The last message that the model had read when it was written down what it hadn't.
    owed_after: Option<String>,
    /// The prompt that a turn began with, until it is in the conversation.
    begins: Option<String>,
    /// The messages of the turn that are, by their ids. The runtime writes them down a moment later.
    read: Vec<(String, String)>,
    /// How many the runtime hasn't said it has. A stop that comes before it has one doesn't stop it.
    sending: usize,
    timers: Vec<Timer>,
    tasks: Vec<TaskInfo>,
    ids: u64,
    /// For the model, with the next message.
    notices: Vec<String>,
    /// The same of sub-agents that go on without their turn, which can't wait for a message where
    /// one went in without it.
    left: Vec<String>,
    /// The runtime works on a turn, or was given one. The session is also busy between two of them.
    running: bool,
    stopping: bool,
    /// How many turns there were.
    turns: u64,
    /// The last turn was taken for over before the runtime told its end, which may still come once
    /// the next one is on its way.
    end_comes: bool,
    /// The user stopped it, and nothing was said to it since.
    rests: bool,
    failed: bool,
    /// The organization requires that a person approves.
    locked: bool,
    login: Login,
    calls_made: u64,
    tools_run: u64,
    /// The effort of a model that is picked and not yet in use.
    next_effort: String,
    model_asked: usize,
    /// The user was told that the model is being tried again.
    retried: bool,
    /// Why the last call of the model failed: the status that came, or how the connection broke.
    failing: (u64, String),
    turn_from: u64,
    /// What it used, and whether the user's next message begins another turn.
    pub ledger: Ledger,
    new_turn: bool,
    /// The last message came from another session.
    guest: bool,
    /// The sessions that calls were found to be about when they were asked about.
    meant: Vec<(String, String)>,
    landing: Landing,
    /// The start of an answer that may be a word to the harness.
    held: Option<String>,
    /// The front ends have pieces of an answer that isn't whole yet.
    writing: bool,
    /// What there is of the answer that is being written.
    part: String,
    /// What the model was given last, and the same once it is known that it never got there.
    sent: String,
    unsent: Option<String>,
    /// It goes on from an error as soon as it is open.
    again: bool,
    /// The folder that the runtime can't write the conversation to, and why. It says so once, and
    /// the next turn that runs something would hang.
    unkept: Option<(PathBuf, String)>,
    /// It was read back, and its last turn never came to an answer.
    unfinished: bool,
    /// It can't be, by the session's record, which knows of a stop.
    pub was_over: bool,
    /// It was closed at work, which ends a turn like a stop by the user.
    pub was_at_work: bool,
    /// What waited goes since the session was opened, and no turn came to its end after that.
    goes_by_itself: bool,
    /// The user was told so, and nothing was said since.
    cut_off: bool,
    last_answer: String,
}

/// How often it is asked whether a turn is over, so that word of its end has time to come.
const MOST_ASKED: u8 = 3;
const UNHEARD: &str =
    "The model hadn't read your last message yet. It goes along with the next one.";

/// What is left of `text` once the model has read `read`.
fn unread(text: &str, read: &str) -> Option<String> {
    let (all, has) = (format!("\n{read}\n"), format!("\n{text}\n"));
    if all.contains(&has) {
        return None;
    }
    let rest = text.strip_prefix(read).filter(|r| r.starts_with('\n'));
    Some(rest.map_or(text, str::trim_start).to_owned())
}

/// The mark around what the harness says in a message of the user's.
pub(crate) const OPEN: &str = "<harness>";
const CLOSE: &str = "</harness>";
const NO_CLOSE: &str = "< /harness>";

pub(crate) fn aside(text: &str) -> String {
    // It can hold what a command printed, which mustn't pass for the user's.
    let text = text.replace(CLOSE, NO_CLOSE);
    format!("{OPEN}{text}{CLOSE}")
}

/// What the user said in a message, without what the harness added.
pub(crate) fn said(text: &str) -> String {
    let mut out = String::new();
    for (theirs, t) in by_whom(text) {
        if theirs {
            out.push_str(t);
        }
    }
    out.trim().to_owned()
}

/// The parts of a message, and whether they are the user's. In what the user pasted a mark of the
/// harness is only text.
fn by_whom(text: &str) -> Vec<(bool, &str)> {
    let (mut out, mut rest) = (Vec::new(), text);
    loop {
        let open = rest.find(OPEN);
        let paste = next_paste(rest).filter(|p| open.is_none_or(|o| p.start < o));
        if let Some(p) = paste {
            out.push((true, &rest[..p.end]));
            rest = &rest[p.end..];
        } else if let Some(o) = open {
            out.push((true, &rest[..o]));
            let own = &rest[o + OPEN.len()..];
            let (own, after) = own.split_once(CLOSE).unwrap_or((own, ""));
            out.push((false, own));
            rest = after;
        } else {
            out.push((true, rest));
            return out;
        }
    }
}

impl Core {
    /// `session` names a new session, or an earlier one when `resuming`.
    pub fn new(opts: CoreOptions, session: String, resuming: bool) -> Self {
        Self {
            tiers: !opts.own_provider,
            opts,
            session,
            resuming,
            ..Self::default()
        }
    }

    pub fn resuming(&self) -> bool {
        self.resuming
    }

    pub fn context_path(&self) -> PathBuf {
        session_dir(&self.opts.home, &self.session).join("context.jsonl")
    }

    /// The first thing to do once the runtime answers.
    pub fn start(&mut self, fx: &mut Fx) {
        if self.opts.own_provider || self.opts.child {
            self.open(fx);
            return;
        }
        fx.call("auth.getStatus", json!({}), Ask::Auth);
        // With a token that may have to go, the session waits until it is known to be good.
        if !self.waits_for_auth() {
            self.open(fx);
        }
    }

    fn open(&mut self, fx: &mut Fx) {
        self.ready = false;
        self.read_own_prompt();
        if self.profile.is_some() {
            fx.open = true;
            return;
        }
        let ask = !self.opts.own_provider && !self.sizes_asked;
        match self.picked(ask) {
            Ok(p) => {
                self.wear(p);
                fx.open = true;
            }
            Err(Unpicked::Unsure) => {
                self.sizes_asked = true;
                fx.call("models.list", json!({}), Ask::Sizes);
            }
            Err(Unpicked::Bad(why)) => {
                fx.error(why);
                fx.events.push(Event::Stopped);
            }
        }
    }

    /// The profile for the session's own model, which isn't the one it only plans with.
    fn picked(&self, ask: bool) -> Result<Profile, Unpicked> {
        let model = self.own_model().model;
        let kind = &self.opts.kind;
        self.opts
            .profiles
            .pick(kind, &model, &self.sizes, ask)
            .cloned()
    }

    /// Goes by this profile from now on.
    pub fn wear(&mut self, p: Profile) {
        let o = &self.opts;
        self.tools = Toolset::of(&p, &o.profiles.tools, o.agents, o.questions, &o.builtins);
        self.tools.sessions = o.sessions;
        self.tools.agents = o.prompts.has_agents();
        if o.intent {
            self.tools.serve();
        }
        if o.free_effort && !p.effort.is_empty() {
            self.effort.clone_from(&p.effort);
        }
        self.profile = Some(p);
    }

    /// The model is another, or known only now. As long as nothing was said, the session gets the
    /// profile that is for it. Answers `true` when it has to be opened again for that.
    fn suit(&mut self, fx: &mut Fx) -> bool {
        if self.resuming || self.busy || !self.items.is_empty() {
            return false;
        }
        let Ok(next) = self.picked(false) else {
            return false;
        };
        if self.profile.as_ref() == Some(&next) {
            return false;
        }
        self.wear(next);
        self.ready = false;
        (fx.open, fx.anew) = (true, true);
        true
    }

    /// The system prompt.
    pub fn system(&self) -> String {
        let Some(p) = &self.profile else {
            return String::new();
        };
        let role = &self.opts.role;
        let text = self
            .opts
            .prompts
            .text(p, &self.tools, &self.own_prompt, role);
        text.replace("{context}", &self.context_path().display().to_string())
    }

    /// What the model has in every request, piece by piece.
    fn loaded(&self) -> Vec<ContextPart> {
        let mut all = Vec::new();
        if let Some(p) = &self.profile {
            let timeout = self.opts.bash_timeout;
            all =
                self.opts
                    .prompts
                    .sizes(p, &self.tools, &self.own_prompt, &self.opts.role, timeout);
        }
        let intent = self.told_intent.as_deref().unwrap_or_default();
        all.push(("the pinned intent".to_owned(), tokens_of(intent)));
        let all: Vec<_> = all.iter().map(|(name, n)| (name.as_str(), *n)).collect();
        parts_of(&all)
    }

    pub fn profile_name(&self) -> &str {
        self.profile.as_ref().map_or("", |p| &p.name)
    }

    fn of(&self, more: Value) -> Value {
        let mut v = json!({"sessionId": self.session});
        if let (Some(o), Value::Object(m)) = (v.as_object_mut(), more) {
            o.extend(m);
        }
        v
    }

    /// Counts what a request took.
    pub fn charge(&mut self, what: For, model: &str, used: Tally, fx: &mut Fx) {
        let own = matches!(what, For::Talk);
        if what == For::Compacting {
            self.summing += used;
        }
        let c = Charge {
            what,
            model: model.to_owned(),
            used,
        };
        self.ledger.add(&c);
        fx.charges.push(c);
        self.push_usage(fx);
        self.mind_credits(own, fx);
        if !self.busy {
            self.tell_cost(fx);
        }
    }

    /// Tells what the turn has used.
    fn tell_cost(&self, fx: &mut Fx) {
        let last = self.ledger.turns.last().filter(|_| !self.opts.child);
        if let Some(t) = last.filter(|t| !t.used.but_compacting().is_empty()) {
            fx.events.push(Event::Spent {
                turn: t.id.clone(),
                used: t.used.but_compacting(),
            });
        }
    }

    /// The tool calls that wait for their result.
    pub fn open_calls(&self) -> &[String] {
        &self.open_calls
    }

    /// The user stopped this call before it did anything, and it won't. Says whether it is one of this
    /// session's.
    pub fn stop_early(&mut self, call: &str) -> bool {
        let is = self.calls_at_work().any(|c| c == call) && !self.is_doomed(call);
        if is {
            let why = format!("{BY_USER}.{}", not_again(BY_USER));
            self.doomed.push((call.to_owned(), why));
        }
        is
    }

    fn is_doomed(&self, call: &str) -> bool {
        self.doomed.iter().any(|d| d.0 == call)
    }

    pub fn has_point(&self, id: &str) -> bool {
        self.all_points().iter().any(|p| p.id == id)
    }

    /// The tool calls that aren't done and don't wait for the user.
    pub fn calls_at_work(&self) -> impl Iterator<Item = &String> {
        let asks = |c: &String| {
            self.pending.iter().any(|p| p.is_for(c)) || self.questions.iter().any(|q| q.holds(c))
        };
        self.open_calls.iter().filter(move |c| !asks(c))
    }

    /// It waits for the user, and for nothing else.
    pub fn asks(&self) -> bool {
        let waits = !self.pending.is_empty() || !self.questions.is_empty();
        waits && self.calls_at_work().next().is_none()
    }

    /// Another conversation goes in, or a summary of it.
    pub fn is_moving(&self) -> bool {
        self.stage != Stage::None || self.moving.is_some() || self.compacting
    }

    pub fn has_tasks(&self) -> bool {
        !self.tasks.is_empty()
    }

    /// The runtime has nothing to do for it, and nothing is on its way to or from it.
    pub fn is_idle(&self) -> bool {
        self.ready
            && !self.busy
            && !self.running
            && !self.compacting
            && !self.sizing
            && self.stage == Stage::None
            && self.sending == 0
            && self.model_asked == 0
            && self.moving.is_none()
            && self.pending.is_empty()
            && self.questions.is_empty()
            && self.unkept.is_none()
            && !self.login.is_open()
    }

    /// It isn't looked at for a while.
    pub fn press(&mut self) {
        self.items.press();
    }

    /// Nothing was said in it yet.
    pub fn is_new(&self) -> bool {
        !self.resuming && self.seen.is_empty()
    }

    /// Whether something was said in it before the turn that runs.
    pub fn is_begun(&self) -> bool {
        let new = |p: &Point| self.read.iter().any(|r| r.0 == p.id);
        !self.points.iter().all(new)
    }

    /// Whether it can go on where the runtime ended in the middle of it: not while that had the
    /// conversation in parts, was asked for something that can't be asked twice, or the user stops
    /// the turn.
    pub fn can_go_on(&self) -> bool {
        self.ready
            && self.stage == Stage::None
            && !self.compacting
            && !self.stopping
            && self.moving.is_none()
            && self.unkept.is_none()
            && !self.login.is_open()
    }

    /// The runtime ended in the middle of a turn, and the next one has what was written down.
    pub fn goes_on_elsewhere(&mut self, fx: &mut Fx) {
        self.sending = 0;
        self.model_asked = 0;
        self.sizing = false;
        self.ask_no_more(fx);
        self.settle_all(fx);
        if !self.busy {
            return;
        }
        fx.note("The Copilot runtime stopped by itself and is started again. The turn goes on.");
        self.running = false;
        self.failed = true;
        self.again = true;
        self.part.clear();
        if std::mem::take(&mut self.writing) {
            fx.events.push(Event::Again);
        }
        let begins = self.begins.take();
        let steered = std::mem::take(&mut self.steered);
        begins
            .into_iter()
            .chain(steered)
            .for_each(|p| self.comes_again(&p));
        fx.call("session.getMessages", self.of(json!({})), Ask::Caught);
    }

    /// The runtime ended with this prompt, so the next one gets it.
    fn comes_again(&mut self, prompt: &str) {
        if !said(prompt).is_empty() {
            let before = self.unsent.take().map(|t| t + "\n\n").unwrap_or_default();
            self.unsent = Some(before + prompt);
            return;
        }
        let new = |t: &&str| *t != drive::AGAIN && !self.notices.iter().any(|n| n == t);
        let new: Vec<_> = intent::asides(prompt)
            .filter(new)
            .map(str::to_owned)
            .collect();
        self.notices.extend(new);
    }

    /// Takes the messages out of the conversation that the runtime ended before it wrote down.
    fn give_back_unwritten(&mut self, r: &Value, fx: &mut Fx) {
        let there: HashSet<_> = r.list("events").iter().map(|e| e.text("id")).collect();
        let lost: Vec<_> = { self.read.drain(..) }
            .skip_while(|(id, _)| there.contains(id.as_str()))
            .collect();
        let Some((_, first)) = lost.first() else {
            return;
        };
        let is = |i: &Item| matches!(i, Item::User { text, .. } if text == first);
        if let Some(at) = self.items.iter().rposition(is) {
            self.items.truncate(at);
        }
        self.points.retain(|p| !lost.iter().any(|l| l.0 == p.id));
        fx.renamed = lost.iter().map(|l| (l.0.clone(), String::new())).collect();
        fx.repointed = true;
        let after = self.unsent.take();
        lost.iter().for_each(|l| self.comes_again(&l.1));
        after.iter().for_each(|p| self.comes_again(p));
    }

    /// The runtime ended, and nobody can ask it what it wrote down. So whoever opens the session next
    /// gets the messages of this turn again, but for those that are there then.
    pub fn may_lack_words(&mut self) {
        let read = std::mem::take(&mut self.read);
        self.points.retain(|p| !read.iter().any(|r| r.0 == p.id));
        let after = self.unsent.take();
        let all = read.into_iter().map(|r| r.1).chain(after);
        all.for_each(|p| self.comes_again(&p));
    }

    /// Goes on with the turn, once what it lacks of the conversation is there.
    fn caught_up(&mut self, r: &Value, now: u64, fx: &mut Fx) {
        for e in r.list("events") {
            let (kind, data) = (e.text("type"), e.at("data"));
            if data.text("parentToolCallId").is_empty() && self.known(kind, e.text("id"), data) {
                fold(&mut self.items, kind, data);
            }
        }
        self.give_back_unwritten(r, fx);
        // Or the user stopped it meanwhile.
        if !self.busy || !self.again {
            return;
        }
        let ended = self.ended.clone();
        self.turn_over(false, now, fx);
        if self.busy {
            // It is the same turn to all others.
            self.ended = ended;
            let ends = |e: &Event| matches!(e, Event::Idle { .. } | Event::Busy);
            fx.events.retain(|e| !ends(e));
        }
    }

    fn next_id(&mut self) -> u64 {
        self.ids += 1;
        self.ids
    }

    // ------------------------------------------------------------ commands

    /// The session gets this title for good.
    pub fn is_called(&mut self, title: &str, fx: &mut Fx) {
        self.title = first_line(title, 80);
        self.named = true;
        let name = self.of(json!({"name": name_of(&self.title)}));
        fx.call("session.name.set", name, Ask::Other);
        fx.events.push(Event::Title {
            text: self.title.clone(),
        });
    }

    pub fn command(&mut self, cmd: Command, now: u64, fx: &mut Fx) {
        match cmd {
            Command::Prompt { text, queue } => self.prompt(text, "", queue, now, fx),
            Command::Unqueue { id } => self.take_back(id, 0, true, now, fx),
            Command::TakeBack { id, to } => self.take_back(id, to, false, now, fx),
            Command::Later { line, then, to } => self.do_later(line, then, to, now, fx),
            Command::Done { id } => self.done(id, now, fx),
            Command::Gone { to } => self.gone(to, now, fx),
            Command::Force => self.force(now, fx),
            Command::Shell { command, share } => {
                let call = format!("own-{}", self.next_id());
                fx.events.push(Event::ToolStart {
                    id: call.clone(),
                    tool: "!".to_owned(),
                    args: command.clone(),
                });
                fx.jobs.push(JobSpec {
                    call,
                    work: Work::Shell,
                    command,
                    timeout: self.opts.bash_timeout,
                    runner: Runner::User { share },
                    background: false,
                });
            }
            Command::Answer {
                id,
                decision,
                feedback,
                rule,
                keep,
            } => self.answer(&id, decision, &feedback, &rule, keep, fx),
            Command::Reply {
                id,
                text,
                filled,
                how,
            } => self.reply_to_question(&id, &text, filled, how, fx),
            Command::Abort => {
                self.force_no_more();
                if self.busy || self.compacting {
                    self.stops();
                }
                self.abort(fx);
            }
            Command::WrapUp => self.has_no_more(fx),
            Command::Model { id, effort } => {
                self.after_plan = None;
                self.switch_model(id, effort, fx);
            }
            Command::Compact { show: false, .. } | Command::Uncompact { .. }
                if self.put_off(&cmd, now, fx) => {}
            Command::Models { listing } => self.list_models(listing, fx),
            // The engine answers it, which knows of other sessions too.
            Command::Usage => {}
            Command::Quota if self.opts.own_provider => {}
            Command::Quota => fx.call("account.getQuota", json!({}), Ask::Quota),
            Command::Compact {
                focus,
                with,
                label,
                from,
                to,
                show,
            } => {
                let want = Want {
                    focus,
                    with,
                    label,
                    from,
                    to,
                };
                if show {
                    self.draft_summary(&want, fx);
                } else {
                    self.compact_now(want, fx);
                }
            }
            Command::ReadPill { id } => self.read_pill(&id, fx),
            Command::Checkpoints => fx.events.push(Event::Checkpoints {
                list: self.checkpoints(),
            }),
            Command::Uncompact { id } => self.uncompact(&id, fx),
            Command::Context if self.ready => self.ask_room(true, fx),
            Command::Rename { title } => {
                self.is_called(&title, fx);
                fx.note(format!("This session is called \"{}\" now.", self.title));
            }
            Command::Mode { mode } => self.set_mode(mode, fx),
            Command::Permissions { mode } => self.set_permissions(mode, fx),
            Command::Yolo { on } => self.set_permissions(
                if on {
                    Permissions::All
                } else {
                    Permissions::Ask
                },
                fx,
            ),
            Command::Rule {
                verdict,
                rule,
                keep,
                remove,
            } => self.change_rule(verdict, &rule, keep, remove, fx),
            Command::Rules => fx.events.push(Event::Rules {
                list: self.rules.list(),
            }),
            Command::Goal { text } => self.set_goal(&text, now, fx),
            Command::Resume => self.resume_goal(now, fx),
            Command::Retry => self.retry(now, fx),
            Command::Intent { to, text } => self.change_intent(to, &text, fx),
            Command::Btw { text } if self.ready => {
                fx.call(
                    "session.ui.ephemeralQuery",
                    self.of(json!({"question": text})),
                    Ask::Aside { question: text },
                );
            }
            Command::Schedule {
                text,
                seconds,
                once,
            } => self.add_timer(text, seconds, once, now, fx),
            Command::Unschedule { id } => {
                self.timers.retain(|t| t.id != id);
                self.push_timers(now, fx);
            }
            Command::Background { call } => fx.detach.push(call),
            Command::Kill { id } => fx.kill_tasks.push(id),
            // The engine has them.
            Command::Say { .. }
            | Command::Report { .. }
            | Command::Halt { .. }
            | Command::Within { .. }
            | Command::Pair { .. }
            | Command::Stir => {}
            Command::AddDir { path } => self.add_dir(&path, fx),
            Command::Mcp => self.tell_servers(fx),
            Command::McpLogin { name } if self.ready => {
                let params = json!({"serverName": name, "clientName": "cheaphand"});
                fx.call(LOGIN_TO, self.of(params), Ask::McpLogin { name });
            }
            // The engine has written it down.
            Command::McpSwitch { name, on } => self.switch_server(&name, on, fx),
            Command::Login => self.login_asked(fx),
            Command::Context | Command::Btw { .. } | Command::McpLogin { .. } => {
                fx.note("The session isn't open yet. Try again in a moment.");
            }
            // The engine does these, because they are about more than the conversation.
            Command::Run { .. }
            | Command::Points
            | Command::Fork { .. }
            | Command::Plan { .. }
            | Command::Rewind { .. }
            | Command::Diff { .. } => {}
        }
    }

    /// The user's own message, and what goes along `with` it.
    pub fn prompt(&mut self, text: String, with: &str, queue: bool, now: u64, fx: &mut Fx) {
        let s = Say::new(text).with(with);
        self.say(if queue { s.later() } else { s }, now, fx);
    }

    /// A message that is kept under a name, of which the user sees what they typed.
    pub fn run(&mut self, text: String, shown: String, now: u64, fx: &mut Fx) {
        self.say(Say::new(text).shown(shown), now, fx);
    }

    /// Another session's agent says something. It is no word of the user's, and until they say
    /// something themselves nothing goes on to a further session unasked.
    pub fn told_by(&mut self, session: String, title: String, text: String, now: u64, fx: &mut Fx) {
        let said = Say::new(from_other(&title, &text)).shown(text);
        self.say(said.from(session, title), now, fx);
    }

    /// What came of something that the agent did: it hears of it at its next step, or else with the
    /// next message.
    pub fn came(&mut self, text: String, fx: &mut Fx) {
        if self.running && !self.compacting && !self.stopping && self.stage == Stage::None {
            self.deliver(aside(&text), fx);
        } else {
            self.learn(text);
        }
    }

    /// Something to tell the agent with the next message.
    pub fn learn(&mut self, text: String) {
        if self.hears.is_empty() {
            self.notices.push(text);
        } else {
            self.hears = format!("{} {text}", self.hears);
        }
    }

    /// Whether the session's folder is gone, or the conversation can't be kept, and then says so. A
    /// folder that was made for the session is made again.
    fn place_gone(&self, fx: &mut Fx) -> bool {
        if let Some((dir, why)) = &self.unkept
            && room_in(dir).is_err()
        {
            let text = format!("{why}\nNothing was sent. Go on with /retry after that.");
            fx.failed(text, Way::Retry);
            return true;
        }
        let cwd = &self.ground.cwd;
        let why = match no_way_in(cwd) {
            Some(why) if !self.opts.child => why,
            _ => return false,
        };
        let made = crate::spaces::space_of(&self.opts.home, cwd).is_some();
        if made && !cwd.exists() && std::fs::create_dir_all(cwd).is_ok() {
            fx.note(format!(
                "The folder {} was gone, and is there again, empty.",
                cwd.display()
            ));
            return false;
        }
        fx.failed(
            format!(
                "The folder {} {why}, so nothing was sent.\nPut that right and go on with /retry, or go on elsewhere with /cd FOLDER.",
                cwd.display()
            ),
            Way::Retry,
        );
        true
    }

    /// Begins a turn, if none runs.
    fn begin(&mut self, now: u64, fx: &mut Fx) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.turns += 1;
        self.new_turn = true;
        self.rests = false;
        self.stops_no_more();
        self.calls_made = 0;
        self.tools_run = 0;
        self.retried = false;
        self.failed = false;
        self.unanswered = false;
        self.cut_off = false;
        self.turn_from = now;
        self.ended.clear();
        self.read.clear();
        fx.events.push(Event::Busy);
    }

    /// Gives the model a prompt: to the running turn if there is one.
    fn deliver(&mut self, prompt: String, fx: &mut Fx) {
        if self.compacting {
            return self.parked.push(prompt);
        }
        let steer = std::mem::replace(&mut self.running, true);
        if !steer && self.wants_summary() {
            self.running = false;
            self.parked.push(prompt);
            return self.begin_pill(Want::default(), fx);
        }
        let prompt = match self.intent_word() {
            Some(word) => format!("{prompt}\n\n{}", aside(&word)).trim().to_owned(),
            None => prompt,
        };
        self.sent.clone_from(&prompt);
        if steer {
            self.steered.push(prompt.clone());
        } else {
            self.begins = Some(prompt.clone());
        }
        let files = self.pictures(&prompt);
        let mut params =
            json!({"prompt": prompt, "mode": if steer { "immediate" } else { "enqueue" }});
        if !files.is_empty() {
            params["attachments"] = files.into();
        }
        self.sending += 1;
        fx.call("session.send", self.of(params), Ask::Send);
    }

    /// The session can go on.
    fn flush_waiting(&mut self, now: u64, fx: &mut Fx) {
        // A message is a way on too.
        if std::mem::take(&mut self.again) && !self.has_next() {
            return self.retry(now, fx);
        }
        if std::mem::take(&mut self.unfinished) && !self.was_over && !self.opts.child {
            if !self.has_next() {
                self.cut_off = true;
                fx.failed(
                    "The last turn wasn't finished.\nGo on with /retry.",
                    Way::Retry,
                );
            } else if self.goes_by_itself {
                fx.note("The last turn wasn't finished. What waited for it goes now.");
            }
        }
        self.serve(now, fx);
    }

    /// Nobody waits for the answers to these any more.
    fn ask_no_more(&mut self, fx: &mut Fx) {
        for q in std::mem::take(&mut self.questions) {
            fx.events.push(Event::Answered {
                id: q.id,
                text: String::new(),
            });
        }
    }

    fn abort(&mut self, fx: &mut Fx) {
        fx.kill = true;
        if self.busy {
            self.stopping = true;
        }
        let own = |p: &&String| !said(p).is_empty();
        let own: Vec<_> = self.parked.iter().filter(own).cloned().collect();
        if !own.is_empty() {
            let before = self.unsent.take().into_iter();
            self.unsent = Some(before.chain(own).collect::<Vec<_>>().join("\n\n"));
        }
        self.parked.clear();
        self.ask_no_more(fx);
        self.give_up_summary(fx);
        if self.stage != Stage::None {
            return;
        }
        if !self.busy {
            // Nothing goes on behind a summary that the user stopped.
            if self.compacting && !self.forced {
                self.hold();
                self.tell_line(fx);
            }
            return;
        }
        if self.running {
            self.stop_turn(fx);
        } else {
            // A goal is being checked or a summary written, and no turn runs that could end.
            self.turn_over(true, self.turn_from, fx);
        }
    }

    /// Stops the turn once the runtime has what it was given.
    fn stop_turn(&self, fx: &mut Fx) {
        if self.sending == 0 {
            fx.call(
                "session.abort",
                self.of(json!({})),
                Ask::Stopped(self.turns, 0),
            );
        }
    }

    /// The runtime has a prompt.
    pub(super) fn was_sent(&mut self, fx: &mut Fx) {
        self.sending = self.sending.saturating_sub(1);
        if self.stopping && self.running && self.stage == Stage::None {
            self.stop_turn(fx);
        }
    }

    /// The runtime says when a turn that was stopped is over, but not where it had yet to begin.
    pub(super) fn is_stopped(
        &mut self,
        r: &Value,
        (turn, times): (u64, u8),
        now: u64,
        fx: &mut Fx,
    ) {
        // It may be late word of a turn that is over.
        let stops = self.stopping && self.running && turn == self.turns;
        if !stops || self.stage != Stage::None {
        } else if times < MOST_ASKED {
            let ask = Ask::Stopped(turn, times + 1);
            fx.call("session.metadata.isProcessing", self.of(json!({})), ask);
        } else if r.get("processing") == Some(&json!(false)) {
            self.never_began(fx);
            self.end_comes = true;
            self.turn_over(true, now, fx);
        }
    }

    /// Keeps what the turn began with, if it never got into the conversation.
    pub(super) fn never_began(&mut self, fx: &mut Fx) {
        if let Some(p) = self.begins.take().filter(|p| !said(p).is_empty()) {
            if !self.failed {
                fx.note(UNHEARD);
            }
            self.unsent = Some(p);
        }
    }

    /// What the agent didn't hear yet, for whoever opens the session next.
    pub fn owed(&self) -> Owed {
        let own = |p: &&String| !said(p).is_empty();
        let said = { self.unsent.iter() }
            .chain(&self.begins)
            .chain(&self.parked)
            .filter(own);
        // Its mode is told anew.
        let lasts = |n: &&String| !drive::is_mode(n);
        let all = self.notices_given().chain(&self.notices);
        let mut notices: Vec<_> = all.filter(lasts).cloned().collect();
        notices.extend(self.tasks.iter().map(|t| {
            let log = match t.log.as_str() {
                "" => String::new(),
                log => format!(" Its output until then is in {log}."),
            };
            format!(
                "The background command {}, `{}`, ended when the session was closed.{log}",
                t.id, t.command
            )
        }));
        let (said, waits): (Vec<_>, _) = (said.cloned().collect(), self.own_words());
        let after = match self.points.last() {
            _ if said.is_empty() && waits.is_empty() => String::new(),
            Some(p) => p.id.clone(),
            None => self.owed_after.clone().unwrap_or_default(),
        };
        Owed {
            said,
            waits,
            notices,
            after,
            went: self.goes_by_itself,
        }
    }

    /// Takes up what an earlier run of the session still owed its agent.
    pub fn owes(&mut self, o: Owed) {
        self.unsent = Some(o.said.join("\n\n")).filter(|s| !s.is_empty());
        self.notices.extend(o.notices);
        if self.unsent.is_some() || !o.waits.is_empty() {
            self.owed_after = Some(o.after);
        }
        // Nobody stopped what was at work, so what waits for it goes on by itself. But that is done
        // once: where it doesn't end well either, its user has to look.
        self.goes_by_itself =
            !o.waits.is_empty() && self.was_at_work && !o.went && !self.opts.child;
        self.waits_again(o.waits, !self.goes_by_itself);
    }

    /// Forgets of that what the model did read while the session was closed.
    pub(super) fn owes_less(&mut self) {
        let Some(after) = self.owed_after.take() else {
            return;
        };
        let from = match self.points.iter().position(|p| p.id == after) {
            Some(at) => at + 1,
            None if after.is_empty() => 0,
            // It isn't there any more, so nobody knows how much came since.
            None => self.points.len().saturating_sub(1),
        };
        let read = self.points[from..].iter().map(|p| self.picked_up(&p.text));
        let read: Vec<_> = read.collect();
        for t in &read {
            self.unsent = self.unsent.take().and_then(|p| match unread(&said(&p), t) {
                Some(rest) if rest == said(&p) => Some(p),
                rest => rest,
            });
            self.waits_less(|w| unread(w, t));
        }
    }

    /// Whether the last turn is at work or failed.
    pub fn is_unfinished(&self) -> bool {
        let works = self.busy && !self.was_stopped();
        works || self.failed || self.cut_off || (self.unfinished && !self.was_over)
    }

    pub(super) fn switch_model(&mut self, id: String, effort: String, fx: &mut Fx) {
        if !self.ready {
            return fx.note("The session isn't open yet. Pick the model again in a moment.");
        }
        if self.put_off_model(&id, &effort, fx) {
            return;
        }
        if !self.opts.models.is_empty() && !self.opts.models.contains(&id) {
            fx.note(format!("{id} isn't among your provider's models in the settings. It is tried as you wrote it."));
        }
        // Without an effort the model's own holds, which has to be said, since the runtime would
        // keep the one there is.
        let level = if effort.is_empty() {
            Value::Null
        } else {
            json!(effort)
        };
        self.model_asked += 1;
        let (name, long) = tier_of(&id);
        let mut params = json!({"modelId": name, "reasoningEffort": level});
        if long || self.tiers || tier_of(&self.model).1 {
            params["contextTier"] = json!(if long { "long_context" } else { "default" });
        }
        if self.opts.own_provider {
            params["modelCapabilities"] = sees(self.opts.vision);
        }
        fx.call(
            "session.model.switchTo",
            self.of(params),
            Ask::Model {
                id,
                effort,
                waited: self.does_one(),
            },
        );
    }

    fn list_models(&self, listing: Listing, fx: &mut Fx) {
        if !self.opts.own_provider {
            fx.models = Some(listing);
        } else if self.opts.models.is_empty() {
            fx.events.push(Event::Models {
                list: Vec::new(),
                failed: "Models come from your own provider here, which doesn't list them. Use /model NAME, or name them in \"models\" of the provider in the settings file.".to_owned(),
                more: false,
            });
        } else {
            let one = |id: &String| ModelInfo {
                id: id.clone(),
                ..ModelInfo::default()
            };
            fx.events.push(Event::Models {
                list: self.opts.models.iter().map(one).collect(),
                failed: String::new(),
                more: false,
            });
        }
    }

    fn add_dir(&mut self, path: &str, fx: &mut Fx) {
        let at = self
            .ground
            .cwd
            .join(expand_home(path, &self.ground.user_home));
        let Some(at) = at.canonicalize().ok().filter(|p| p.is_dir()) else {
            return fx.error(format!("There is no folder {}.", at.display()));
        };
        if !self.ground.roots.contains(&at) {
            self.notices.push(format!(
                "The folder {} belongs to the work too.",
                at.display()
            ));
            self.ground.roots.push(at.clone());
        }
        fx.note(format!(
            "{} belongs to the work now. The model hears of it with your next message.",
            at.display()
        ));
    }

    pub fn branch(&self, at: &str, title: &str, rewind: bool, fx: &mut Fx) {
        if !at.is_empty() && !self.points.iter().any(|p| p.id == at) {
            let (at, title) = (at.to_owned(), title.to_owned());
            let ask = Ask::BranchIn { at, title, rewind };
            return fx.call("session.getMessages", self.of(json!({})), ask);
        }
        let mut p = self.of(json!({}));
        for (key, value) in [("toEventId", at), ("name", &name_of(title))] {
            if !value.is_empty() {
                p[key] = json!(value);
            }
        }
        fx.call(
            "sessions.fork",
            p,
            Ask::Branch {
                at: at.to_owned(),
                title: title.to_owned(),
                rewind,
                start: None,
            },
        );
    }

    fn push_usage(&self, fx: &mut Fx) {
        let t = self.ledger.total();
        fx.events.push(Event::Usage {
            context: self.context,
            limit: self.limit,
            compact_at: self.compact_at(),
            input: t.input,
            output: t.output,
            cached: t.cached,
            millicredits: t.nano / 1_000_000,
            requests: t.requests,
            untold: t.untold,
        });
    }

    // ------------------------------------------------------------ commands of the model's

    /// The model called one of cheaphand's own tools.
    fn run_tool(&mut self, data: &Value, fx: &mut Fx) {
        let call = data.text("toolCallId").to_owned();
        let name = data.text("toolName");
        let args = data.at("arguments");
        if !self.is_judged(&call, args) && !self.is_doomed(&call) && self.needs_a_word(name, args) {
            return self.hold_call(data, fx);
        }
        let refuse =
            |fx: &mut Fx, why: &str| fx.results.push((call.clone(), why.to_owned(), false));
        self.tools_run += 1;
        if let Some(at) = self.doomed.iter().position(|d| d.0 == call) {
            let why = self.doomed.remove(at).1;
            return self.refused(call, why, fx);
        }
        if let Some(wish) = self.wish(name, args) {
            return fx.served.push((call, wish));
        }
        let Some(doer) = self.tools.doer(name).cloned() else {
            return refuse(fx, "There is no such tool.");
        };
        let to_other = matches!(doer, Doer::Agent) && !args.text("session").is_empty();
        let rule = if to_other { "session" } else { name };
        // The rules may have changed since it was judged.
        if let Some(why) = self.rules.forbids(rule, args.text("command")) {
            return refuse(fx, &format!("not run: {why}"));
        }
        let limit = match args.num("timeout") {
            0 => self.opts.bash_timeout,
            n => n.min(86_400),
        };
        let spec = match doer {
            Doer::Agent => {
                let mut session = args.text("session").trim().to_owned();
                if !self.opts.sessions {
                    if !session.is_empty() {
                        return refuse(fx, "agent: only a sub-agent can be started here");
                    }
                } else if let Some(at) = self.meant.iter().position(|m| m.0 == call) {
                    session = self.meant.remove(at).1;
                } else if !session.is_empty() && session != "new" {
                    match find_session(&self.opts.home, &self.session, &session) {
                        Ok(s) => session = s.id,
                        Err(why) => return self.refused(call, why, fx),
                    }
                }
                if args.text("task").trim().is_empty() {
                    return refuse(fx, NO_TASK);
                }
                return fx.agents.push(AgentSpec {
                    call,
                    task: args.text("task").to_owned(),
                    kind: args.text("agent").to_owned(),
                    background: args.flag("background"),
                    session,
                    title: one_line(args.text("title")),
                    model: args.text("model").trim().to_owned(),
                    named: false,
                    effort: String::new(),
                    guest: self.guest,
                });
            }
            Doer::Ask => return self.ask_user(call, &args.unpacked(), fx),
            Doer::Servers(_) | Doer::Served(_) => return,
            Doer::Progress => return fx.progress.push((call, args.unpacked())),
            Doer::File => match self.file_call(name, args) {
                Err(why) => return self.refused(call, why, fx),
                Ok(f) => {
                    let at = self.looked.iter().position(|s| s.0 == call);
                    let seen = at.map(|at| self.looked.remove(at).1);
                    if seen.is_some_and(|s| s != f.seen()) {
                        let path = f.path().display().to_string();
                        let path = FileCall::short(&path, &self.ground.cwd);
                        let why = format!(
                            "{path} was changed by somebody else while this waited, so nothing was done. Read it again"
                        );
                        return self.refused(call, why, fx);
                    }
                    JobSpec {
                        call,
                        work: Work::File(f),
                        command: String::new(),
                        timeout: 0,
                        runner: Runner::Model,
                        background: false,
                    }
                }
            },
            Doer::Bash => {
                let command = args.text("command").to_owned();
                if command.trim().is_empty() {
                    return refuse(fx, "bash: command is empty; nothing was run");
                }
                JobSpec {
                    call,
                    work: Work::Shell,
                    command,
                    timeout: limit,
                    runner: Runner::Model,
                    background: args.flag("background"),
                }
            }
            Doer::Custom(t) => JobSpec {
                call,
                work: Work::Custom {
                    input: args.to_string(),
                    vars: t.vars(args),
                },
                command: t.command.clone(),
                timeout: t.timeout.unwrap_or(self.opts.bash_timeout),
                runner: Runner::Model,
                background: false,
            },
        };
        if self.profile.as_ref().is_some_and(|p| p.edited) && self.edited.is_none() {
            self.write_context(fx);
        }
        fx.jobs.push(spec);
    }

    /// What a tool for files is asked to do.
    fn file_call(&self, tool: &str, args: &Value) -> Result<FileCall, String> {
        FileCall::parse(tool, args, &self.ground.cwd, &self.ground.user_home)
            .map_err(|why| format!("{tool}: {why}"))
    }

    /// A tool call that can't work. The user sees why, too.
    fn refused(&mut self, call: String, why: String, fx: &mut Fx) {
        fx.events.push(Event::ToolEnd {
            id: call.clone(),
            ok: false,
            output: why.clone(),
            ms: 0,
        });
        self.ended.push(call.clone());
        fx.results.push((call, why, false));
    }

    fn write_context(&mut self, fx: &mut Fx) {
        let text = encode(&self.items);
        let path = self.context_path();
        self.written = match Written::anew(&path, &text, self.written.take()) {
            Ok(w) => Some(w),
            Err(e) => {
                fx.unwritten = Some((path, e.to_string()));
                None
            }
        };
    }

    /// The line at the end of each result.
    fn meter(&self, status: &str, ms: u64, now: u64) -> String {
        let (context, limit) = (count(self.context), count(self.limit));
        let turn = duration(now.saturating_sub(self.turn_from));
        format!(
            "[{status}, {}; context {context} of {limit} tokens; model call {}, {turn}]",
            duration(ms),
            self.calls_made
        )
    }

    /// A command ended, or a sub-agent.
    pub fn job_done(
        &mut self,
        call: &str,
        runner: Runner,
        command: &str,
        d: JobDone,
        now: u64,
        fx: &mut Fx,
    ) {
        let body = d.text.trim_end();
        let shown = match d.shown {
            Some(t) => t,
            None if body.is_empty() => d.status.clone(),
            None => format!("{body}\n{}", d.status),
        };
        if let Runner::User { .. } = runner {
            self.ran(command, &shown, d.ok, d.ms);
        }
        fx.events.push(Event::ToolEnd {
            id: call.to_owned(),
            ok: d.ok,
            output: shown,
            ms: d.ms,
        });
        if let Runner::User { share } = runner {
            if share {
                self.notices.push(format!(
                    "The user ran `{command}` themselves. {}\n```\n{body}\n```",
                    d.status
                ));
            }
            return;
        }
        self.ended.push(call.to_owned());
        if self.stopping || !self.busy {
            return;
        }
        let end = match &self.profile {
            Some(p) if d.file && p.meter && d.status.is_empty() => {
                self.meter(if d.ok { "done" } else { "failed" }, d.ms, now)
            }
            _ if d.status.is_empty() => String::new(),
            Some(p) if !p.meter => format!("[{}]", d.status),
            _ => self.meter(&d.status, d.ms, now),
        };
        let text = [body, &end, not_again(&d.status).trim_start()]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        self.give_result(call, text, fx);
    }

    // ------------------------------------------------------------ commands in the background

    /// A command of the model's goes on in the background, from its start or from now on.
    pub fn task_started(&mut self, t: &Started, so_far: &str, now: u64, fx: &mut Fx) {
        let info = TaskInfo {
            id: t.id.clone(),
            call: t.call.clone(),
            command: t.command.clone(),
            status: "running".to_owned(),
            ms: 0,
            log: t.log.clone(),
        };
        self.tasks.push(info);
        self.push_tasks(fx);
        if self.stopping {
            self.sub_stays(&t.command);
        }
        let d = JobDone {
            text: so_far.to_owned(),
            status: if t.log.is_empty() {
                format!("at work as {}; you are told when it is done", t.id)
            } else {
                format!(
                    "running in the background as {}; its output goes to {}",
                    t.id, t.log
                )
            },
            ok: true,
            ..JobDone::default()
        };
        self.job_done(&t.call, Runner::Model, &t.command, d, now, fx);
    }

    /// The turn is stopped for a message, but not this sub-agent. No result can say so any more.
    pub fn sub_stays(&mut self, task: &str) {
        self.left.push(format!(
            "The sub-agent for `{task}` wasn't stopped. It goes on in the background, and you are told when it is done."
        ));
    }

    pub fn task_ended(&mut self, id: &str, d: &JobDone, now: u64, fx: &mut Fx) {
        let Some(at) = self.tasks.iter().position(|t| t.id == id) else {
            return;
        };
        let t = self.tasks.remove(at);
        self.push_tasks(fx);
        // The line of a sub-agent says so itself.
        if !t.log.is_empty() {
            fx.note(format!(
                "In the background, `{}` ended: {}, after {}.",
                first_line(&t.command, 60),
                d.status,
                duration(d.ms)
            ));
        }
        let body = d.text.trim_end();
        let last = if body.is_empty() {
            String::new()
        } else {
            format!("\n```\n{body}\n```")
        };
        let text = format!(
            "The background command {id}, `{}`, ended: {}, after {}.{}{last}",
            t.command,
            d.status,
            duration(d.ms),
            not_again(&d.status)
        );
        if d.status.contains(BY_USER) && !self.busy {
            // They know, and asked for nothing.
            return self.notices.push(text);
        }
        self.hear(text, now, fx);
    }

    /// The model hears of something at once, unless the user has stopped it or it is somewhere in
    /// between. Then it comes with the next message.
    pub fn hear(&mut self, text: String, now: u64, fx: &mut Fx) {
        if self.ready
            && self.stage == Stage::None
            && !self.stopping
            && !self.rests
            && !self.compacting
            && !self.landing.checking
            && !self.waits_for_credits(fx)
        {
            self.begin(now, fx);
            self.deliver(aside(&text), fx);
        } else {
            self.notices.push(text);
        }
    }

    fn push_tasks(&self, fx: &mut Fx) {
        fx.events.push(Event::Tasks {
            list: self.tasks.clone(),
        });
    }
}

/// A title as the runtime takes it, which refuses quotes and what doesn't show.
fn name_of(title: &str) -> String {
    title.replace('"', "'").replace(char::is_control, " ")
}

/// How a sub-agent ended that there never was. The model gets why with it.
pub(crate) const NO_START: &str = "nothing was started";

/// How something ended that the user stopped, while the turn that it is of goes on.
pub(crate) const BY_USER: &str = "stopped by the user";
pub(crate) const BY_RUNTIME: &str = "stopped, because the Copilot runtime ended by itself";

/// What the model is told besides, where the user stopped what it had started.
fn not_again(status: &str) -> &'static str {
    if status.contains(BY_USER) {
        " Don't start it again unless they ask for it."
    } else {
        ""
    }
}

/// The rules a session starts with.
pub(crate) fn rules_of(lists: &[(Verdict, Keep, &[String])]) -> Rules {
    let mut r = Rules::default();
    for (verdict, keep, list) in lists {
        for text in *list {
            // The settings were checked when they were read.
            let _ = r.add(*verdict, text, *keep);
        }
    }
    r
}

/// A model's own name, and whether it is meant with long context.
pub(crate) fn tier_of(model: &str) -> (&str, bool) {
    match model.strip_suffix(LONG) {
        Some(name) => (name, true),
        None => (model, false),
    }
}

/// How a model's price compares with the base rate, such as `0.33x`, or empty.
fn cost_of(billing: &Value) -> String {
    match billing.get("multiplier") {
        Some(Value::Number(n)) => format!("{n}x"),
        _ => String::new(),
    }
}

fn parts_of(list: &[(&str, u64)]) -> Vec<ContextPart> {
    list.iter()
        .filter(|(_, n)| *n > 0)
        .map(|(name, tokens)| ContextPart {
            name: (*name).to_owned(),
            tokens: *tokens,
        })
        .collect()
}

fn schedule_of(t: &Timer, now: u64) -> Schedule {
    Schedule {
        id: t.id,
        text: t.text.clone(),
        seconds: t.seconds,
        once: t.once,
        due: t.due.saturating_sub(now),
    }
}

#[cfg(test)]
mod tests;
