//! What passes between the agent and a front end: [`Command`] in, [`Event`] out, and the
//! JSON-RPC frames that carry them. A front end needs nothing else of cheaphand.

mod about;
mod api;
mod carry;
mod command;
mod event;
mod form;
mod intents;
mod kinds;
pub mod link;
mod modes;
mod notes;
mod setting;
mod spending;
mod wire;

pub use about::{
    About, AboutChange, Attachment, AttachmentKind, LinkTo, OwnPrompt, Past, PullOf, RbReview,
    Review, Sent, Standing, pull_of,
};
pub use api::{
    Archived, Commit, Earlier, FileText, FolderFiles, FolderInfo, Kept, Losses, OpenSession,
    Opened, PluginAdded, PluginEntry, PluginList, PluginOffer, PluginsUpdated, PullEntry, PullList,
    PullNote, Pulled, Reviewed, SaidIn, ServerInfo, SessionEntry, SessionList, ShellInfo,
    SkillEntry, SkillList,
};
pub use carry::{
    Checkout, Going, GoingFile, GoingRoot, GoingSession, Haul, How, Known, Leg, Needs, Parcel,
    Placed, Plot, Room, RoomRoot, Take, Went,
};
pub use command::{BadCommand, Command, Decision, IntentTo, Keep, Listing};
pub use event::{
    Checkpoint, Choice, ContextPart, Event, FileChange, Happened, McpServer, ModelInfo, Point,
    Queued, Quota, Rule, Schedule, TaskInfo, Waits, Way,
};
pub use form::{Field, FieldKind, Filled, Reaction};
pub use intents::{
    Intent, IntentChange, Intents, Laid, Lot, NewIntent, Stage, Step, StepState, Waiting, Why,
    WhyKind, parts_of, title_line,
};
pub use kinds::{KindView, KindsView, ToolView};
pub use modes::{AgentMode, GoalState, IntentState, NoSuchMode, Permissions, Verdict};
pub use notes::{
    Addressed, NoteChange, RbThread, Said, Side, Spot, Stands, Thread, addressed, note_ids,
    note_message, question_message, read_answers, read_notes,
};
pub use setting::{SettingKind, SettingView, SettingsView};
pub use spending::{AgentUse, ModelUse, Parts, SessionUse, Spending, Tally};
pub use wire::{
    Frame, Lines, NO_RUNTIME, PROTOCOL, RpcError, event_line, fault_line, read_frame, reply_line,
    reply_text, request_line, socket_path,
};

/// Behind a model's name: the same model with long context.
pub const LONG: &str = ":long";

/// The version of this program, the same for the server and every front end built with it.
pub const VERSION: &str = "0.2.0";

/// What [`VERSION`] is where somebody built it. Two builds of that may be different programs, and two
/// of a release aren't, whatever system or package they were built for.
pub const BY_HAND: &str = "0.2.0";
