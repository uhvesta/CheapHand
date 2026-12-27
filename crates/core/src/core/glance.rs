//! The end of a conversation, read from the runtime's records before there is a runtime. It takes as
//! long for a session of 20,000 turns as for one of ten. What the runtime says of the conversation is
//! what counts, and whoever shows this compares the two once that is there.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use cheaphand_protocol::Event;
use serde_json::Value;

use super::{Core, Fx};
use crate::json::Json;

/// How much of the end is read at first, and at most.
const LEAST: u64 = 512 << 10;
const MOST: u64 = 8 << 20;

/// The records that tell what was said and done.
const TOLD: [&str; 5] = [
    "user.message",
    "assistant.message",
    "tool.execution_start",
    "tool.execution_complete",
    "session.compaction_complete",
];

/// How far the records are told: the messages whose turn's changes, commands and costs are to be told
/// next.
#[derive(Debug, Clone, Default)]
pub(super) struct Walk {
    pub due: String,
    pub own_after: String,
    pub due_cost: String,
}

/// The records at the end of the file, the oldest first: `turns` messages at least, if there are as
/// many, and whether these are all.
fn end_of(path: &Path, turns: usize) -> Option<(Vec<Value>, bool)> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut size = LEAST;
    loop {
        let from = len.saturating_sub(size);
        let mut bytes = Vec::with_capacity((len - from) as usize);
        file.seek(SeekFrom::Start(from)).ok()?;
        // What was written meanwhile is left alone.
        file.by_ref()
            .take(len - from)
            .read_to_end(&mut bytes)
            .ok()?;
        let whole = from == 0;
        let begin = match whole {
            true => 0,
            false => bytes
                .iter()
                .position(|b| *b == b'\n')
                .map_or(bytes.len(), |i| i + 1),
        };
        // The last one may still be on its way.
        let end = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let lines = bytes.get(begin..end).unwrap_or_default();
        let lines = || lines.split(|b| *b == b'\n').filter(|l| !l.is_empty());
        let is = |l: &[u8], kind: &str| {
            let of = l.strip_prefix(b"{\"type\":\"");
            of.is_none_or(|l| l.starts_with(kind.as_bytes()) && l.get(kind.len()) == Some(&b'"'))
        };
        let said = |l: &&[u8]| is(l, "user.message");
        if whole || size >= MOST || lines().filter(said).nth(turns).is_some() {
            let told = lines().filter(|l| TOLD.iter().any(|k| is(l, k)));
            let all: Result<Vec<Value>, _> = told.map(serde_json::from_slice).collect();
            return Some((all.ok()?, whole));
        }
        size *= 4;
    }
}

impl Core {
    /// Whether the runtime has something of it, which it tells as [`Event::Past`].
    pub const fn resumes(&self) -> bool {
        self.resuming
    }

    /// The last of what was said, with `turns` messages of the user's at least, as it is told once the
    /// runtime is there. Nothing where only that knows.
    pub fn glance(&self, records: &Path, turns: usize) -> Vec<Event> {
        // It begins with another conversation than the one that the runtime has.
        if self.begins_with().is_some() {
            return Vec::new();
        }
        let Some((all, whole)) = end_of(records, turns) else {
            return Vec::new();
        };
        let kind = |e: &Value| e.text("type").to_owned();
        // How many there were before is only known from all of them.
        let summed = all
            .iter()
            .rposition(|e| kind(e) == "session.compaction_complete");
        let from = summed.map_or(0, |i| i + 1);
        let whole = whole && summed.is_none();
        let (mut fx, mut walk) = (Fx::default(), Walk::default());
        let mut begun = whole;
        for e in &all[from..] {
            let message = kind(e) == "user.message";
            if !e.at("data").text("parentToolCallId").is_empty() || !(begun || message) {
                continue;
            }
            if message {
                self.tell_message(e, &mut walk, &mut fx);
            } else {
                super::events::tell_record(&kind(e), e.at("data"), &mut fx);
            }
            if !std::mem::replace(&mut begun, true) {
                // What the message before it still has to tell belongs further up.
                let at = fx.events.iter().position(is_message);
                fx.events.drain(..at.unwrap_or(fx.events.len()));
            }
        }
        if self.parts_owed().is_empty() && !fx.events.is_empty() {
            self.tell_rest(&mut walk, &mut fx);
        }
        fx.events
    }
}

fn is_message(e: &Event) -> bool {
    matches!(
        e,
        Event::User { .. } | Event::Told { .. } | Event::Pill { .. }
    )
}
