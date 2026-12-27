use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::{AgentMode, Filled, Permissions, Reaction, Verdict};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// Run it.
    Once,
    /// Run it, and from now on what the rule in the answer fits.
    Always,
    Deny,
}

/// How long a rule holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Keep {
    #[default]
    Session,
    /// In this project, for this user.
    Project,
    /// Everywhere, for this user.
    User,
}

/// What is to be done with the intent of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntentTo {
    /// The text holds from now on; without one the draft does, or the one there was.
    Pin,
    /// It stays in the conversation, and isn't put back or given on any more.
    Unpin,
    /// The agent hears that it no longer holds. With only a draft, that goes.
    Clear,
    /// The way back from the last change.
    Back,
    /// The text is kept to be pinned later. The agent hears nothing of it.
    Draft,
}

/// How the list of models is told.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Listing {
    /// Once, as it is known, or as soon as it is.
    #[default]
    Once,
    /// What is known at once, and after that what is new.
    Twice,
    /// Once, and only when it was asked for anew.
    New,
}

/// What a front end asks of a session. Each is the method `session.NAME` on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum Command {
    /// A message from the user. While the model works it is delivered at its next step, or with
    /// `queue` once the turn is over. Until then it waits, and another one joins it.
    Prompt {
        text: String,
        #[serde(default, skip_serializing_if = "is_false")]
        queue: bool,
    },
    /// Takes something away that waits.
    Unqueue {
        id: u64,
    },
    /// The same, and [`crate::Event::TakenBack`] has its text. Without an `id` it is what the user
    /// said last.
    TakeBack {
        #[serde(default)]
        id: u64,
        /// Who gets the text. The server fills it in.
        #[serde(default)]
        to: u64,
    },
    /// A slash command that is done once all that was said before it is: the commands in `then`, or
    /// without any what the front end does when it hears [`crate::Event::Due`].
    Later {
        line: String,
        #[serde(default)]
        then: Vec<Command>,
        #[serde(default)]
        to: u64,
    },
    /// The front end has done what was due.
    Done {
        id: u64,
    },
    /// Goes on with what waits, without waiting for the turn: that is stopped, and so is a summary
    /// that is being written.
    Force,
    /// The front end `to` is gone, and does nothing any more. Only the server says so.
    Gone {
        #[serde(default)]
        to: u64,
    },
    /// Sends the message kept as the slash command `name`.
    Run {
        name: String,
        #[serde(default)]
        args: String,
    },
    /// A command the user runs; with `share` the model sees it and its output with the next message.
    Shell {
        command: String,
        #[serde(default)]
        share: bool,
    },
    /// Answers [`crate::Event::Permission`]. With [`Decision::Always`], `rule` is what is allowed from
    /// now on; without one it is the tool.
    Answer {
        id: String,
        decision: Decision,
        #[serde(default)]
        feedback: String,
        #[serde(default)]
        rule: String,
        #[serde(default)]
        keep: Keep,
    },
    /// Answers [`crate::Event::Question`].
    Reply {
        id: String,
        /// The answer in words. For a question with fields it is what is said of all of them.
        #[serde(default)]
        text: String,
        #[serde(default, skip_serializing_if = "Filled::is_empty")]
        filled: Filled,
        #[serde(default, skip_serializing_if = "Reaction::is_answer")]
        how: Reaction,
    },
    /// Stops the turn, and every command it runs but those in the background.
    Abort,
    /// It has no more credits until the user has their say again: it says where things stand, and
    /// stops.
    WrapUp,
    Model {
        id: String,
        #[serde(default)]
        effort: String,
    },
    /// Which models the account has, answered by [`crate::Event::Models`].
    Models {
        #[serde(default)]
        listing: Listing,
    },
    /// What the session used, by turn, model and what it was for, answered by
    /// [`crate::Event::Spending`].
    Usage,
    /// What the account has used of its quota, answered by [`crate::Event::Quota`].
    Quota,
    /// Summarizes the conversation, with what the user wants kept in `focus`.
    Compact {
        #[serde(default)]
        focus: String,
        /// What is to stand for the conversation instead of a summary, and the pill's name.
        #[serde(default)]
        with: String,
        #[serde(default)]
        label: String,
        /// Only a part: from this message of [`crate::Event::Points`] up to before that one. Empty
        /// is the beginning and the end.
        #[serde(default)]
        from: String,
        #[serde(default)]
        to: String,
        /// Only writes the summary, answered by [`crate::Event::Draft`], and leaves the rest as it is.
        #[serde(default)]
        show: bool,
    },
    /// What the pill `id` holds, answered by [`crate::Event::PillRead`].
    ReadPill {
        id: String,
    },
    /// The summaries of all that was compacted, answered by [`crate::Event::Checkpoints`].
    Checkpoints,
    /// Puts back what the pill `id` holds, or the last one without it.
    Uncompact {
        #[serde(default)]
        id: String,
    },
    /// What fills the context, answered by [`crate::Event::Context`].
    Context,
    /// The messages to go back to, answered by [`crate::Event::Points`].
    Points,
    /// Goes on in a copy of the conversation up to the message `at`, or all of it.
    Fork {
        #[serde(default)]
        at: String,
    },
    /// What going back to before the message `at` would do to the files, answered by
    /// [`crate::Event::Plan`]. `back` stands for the last rewind.
    Plan {
        at: String,
    },
    /// Goes back to before the message `at`: the conversation, the files as the last plan showed
    /// them, or both. With `mine`, also the files that changed outside the turns.
    Rewind {
        at: String,
        #[serde(default)]
        talk: bool,
        #[serde(default)]
        files: bool,
        #[serde(default)]
        mine: bool,
    },
    /// The changes of a turn as text, answered by [`crate::Event::Diff`]. With `since`, also those
    /// of all turns after it; with that and no turn, all that the session changed.
    Diff {
        turn: String,
        #[serde(default, skip_serializing_if = "is_false")]
        since: bool,
    },
    Rename {
        title: String,
    },
    Mode {
        mode: AgentMode,
    },
    Permissions {
        mode: Permissions,
    },
    /// `permissions` with `all` or `ask`, for a front end that knows no more than that.
    Yolo {
        on: bool,
    },
    /// Adds a rule, or takes one away.
    Rule {
        verdict: Verdict,
        rule: String,
        #[serde(default)]
        keep: Keep,
        #[serde(default)]
        remove: bool,
    },
    /// The rules in force, answered by [`crate::Event::Rules`].
    Rules,
    /// Works toward `text` until a check finds it met. Empty gives the goal up.
    Goal {
        #[serde(default)]
        text: String,
    },
    /// Goes on with a goal that is paused.
    Resume,
    /// Goes on from where the model failed. A message that never reached it is sent again, and
    /// nothing that was done is done twice.
    Retry,
    /// Pins, changes or takes away what the user wants of the session, answered by
    /// [`crate::Event::Intent`].
    Intent {
        to: IntentTo,
        #[serde(default)]
        text: String,
    },
    /// A question on the side: the model sees the conversation, and the conversation not the question.
    Btw {
        text: String,
    },
    /// Sends `text` every so many seconds, or once after them.
    Schedule {
        text: String,
        seconds: u64,
        #[serde(default)]
        once: bool,
    },
    Unschedule {
        id: u64,
    },
    /// Moves a running command of the model's into the background.
    Background {
        call: String,
    },
    /// Ends a command or a sub-agent in the background.
    Kill {
        id: String,
    },
    /// A message to the sub-agent that the call `agent` started: at its next step while it works,
    /// and otherwise it goes on with its conversation.
    Say {
        agent: String,
        text: String,
    },
    /// Gives whoever started a sub-agent what it said last.
    Report {
        agent: String,
    },
    /// Stops a sub-agent, and those under it.
    Halt {
        agent: String,
    },
    /// What waits for a sub-agent that works is taken back, taken away or sent now: `command` is
    /// [`Command::TakeBack`], [`Command::Unqueue`] or [`Command::Force`].
    Within {
        agent: String,
        command: Box<Command>,
    },
    /// The user is about to say something. A session that rests gets ready for it.
    Stir,
    /// Whether anybody wants [`crate::Event::Writing`] and [`crate::Event::Wrote`]. A client says it
    /// for itself with `session.pair`.
    Pair {
        on: bool,
    },
    /// Another folder that belongs to the work.
    AddDir {
        path: String,
    },
    /// The MCP servers and how they are, answered by [`crate::Event::Mcp`].
    Mcp,
    McpLogin {
        name: String,
    },
    /// Turns a server on or off for good, in every session, or with an empty name all of them.
    McpSwitch {
        name: String,
        on: bool,
    },
    Login,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// A command that means nothing.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BadCommand {
    #[error("There is no method session.{0}.")]
    Unknown(String),
    #[error("{0}")]
    Fields(String),
}

impl Command {
    /// An answer in words alone.
    pub fn reply(id: impl Into<String>, text: impl Into<String>) -> Self {
        Self::Reply {
            id: id.into(),
            text: text.into(),
            filled: Filled::new(),
            how: Reaction::Answer,
        }
    }

    /// The command's name, and its fields as JSON.
    pub fn to_params(&self) -> (String, Value) {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        let name = v
            .as_object_mut()
            .and_then(|o| o.shift_remove("method"))
            .and_then(|n| n.as_str().map(str::to_owned))
            .unwrap_or_default();
        (name, v)
    }

    /// Reads what [`Command::to_params`] wrote.
    pub fn from_params(name: &str, params: &Value) -> Result<Self, BadCommand> {
        let mut o = params.as_object().cloned().unwrap_or_default();
        o.insert("method".to_owned(), Value::from(name));
        let c: Self = serde_json::from_value(Value::Object(o)).map_err(|e| {
            let why = e.to_string();
            // One in its fields may be unknown too, and then the names of all are told.
            if why.starts_with(&format!("unknown variant `{name}`")) {
                BadCommand::Unknown(name.to_owned())
            } else {
                BadCommand::Fields(format!("session.{name}: {why}."))
            }
        })?;
        let empty = match &c {
            Self::Prompt { text, .. }
            | Self::Btw { text }
            | Self::Schedule { text, .. }
            | Self::Say { text, .. }
                if text.trim().is_empty() =>
            {
                "text"
            }
            Self::Say { agent, .. }
            | Self::Report { agent }
            | Self::Halt { agent }
            | Self::Within { agent, .. }
                if agent.is_empty() =>
            {
                "agent"
            }
            Self::Later { line, .. } if line.trim().is_empty() => "line",
            Self::Run { name, .. } if name.is_empty() => "name",
            Self::Shell { command, .. } if command.trim().is_empty() => "command",
            Self::Answer { id, .. } | Self::Model { id, .. } if id.is_empty() => "id",
            Self::Plan { at } | Self::Rewind { at, .. } if at.is_empty() => "at",
            Self::Diff { turn, since: false } if turn.is_empty() => "turn",
            Self::Rename { title } if title.trim().is_empty() => "title",
            Self::Rule { rule, .. } if rule.trim().is_empty() => "rule",
            _ => "",
        };
        if !empty.is_empty() {
            return Err(BadCommand::Fields(format!("{empty:?} is missing.")));
        }
        if let Self::Rewind {
            talk: false,
            files: false,
            ..
        } = c
        {
            return Err(BadCommand::Fields(
                "\"talk\", \"files\" or both have to be true.".to_owned(),
            ));
        }
        Ok(c)
    }
}
