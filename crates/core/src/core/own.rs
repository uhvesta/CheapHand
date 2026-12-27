//! The commands that the user ran themselves. The runtime's record doesn't have them, so they are
//! kept beside it for whoever opens the session next.

use std::fs;
use std::path::Path;

use cheaphand_protocol::Event;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::glance::Walk;
use super::{Core, Fx};
use crate::config::write_whole;
use crate::store::session_dir;
use crate::text::cut_bytes;

/// Most of them that are kept, and most of the output of one.
const MOST: usize = 100;
const MOST_OUTPUT: usize = 16_384;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct OwnCall {
    /// The message whose turn it came in or after, or empty for before all of them.
    pub after: String,
    command: String,
    output: String,
    ok: bool,
    ms: u64,
}

pub(crate) fn load_own(home: &Path, id: &str) -> Vec<OwnCall> {
    let text = fs::read_to_string(session_dir(home, id).join("own.json")).ok();
    text.and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Without the file they are only missing the next time.
pub(crate) fn save_own(home: &Path, id: &str, all: &[OwnCall]) {
    let dir = session_dir(home, id);
    let _ = fs::create_dir_all(&dir);
    let _ = write_whole(&dir.join("own.json"), &json!(all).to_string());
}

impl Core {
    pub(super) fn save_own(&self) {
        save_own(&self.opts.home, &self.session, &self.own);
    }

    pub(super) fn ran(&mut self, command: &str, output: &str, ok: bool, ms: u64) {
        self.own.push(OwnCall {
            after: self.points.last().map(|p| p.id.clone()).unwrap_or_default(),
            command: command.to_owned(),
            output: cut_bytes(output, MOST_OUTPUT),
            ok,
            ms,
        });
        let more = self.own.len().saturating_sub(MOST);
        self.own.drain(..more);
        self.save_own();
    }

    /// Shows those that came after the message before this one, while a session is read back.
    pub(super) fn show_own(&self, w: &mut Walk, next: &str, fx: &mut Fx) {
        let after = std::mem::replace(&mut w.own_after, next.to_owned());
        fx.events.extend(self.own_events(&after));
    }

    pub(super) fn own_events(&self, after: &str) -> Vec<Event> {
        let mut out = Vec::new();
        let of = self
            .own
            .iter()
            .enumerate()
            .filter(|(_, o)| o.after == after);
        for (i, o) in of {
            let id = format!("own-before-{i}");
            out.push(Event::ToolStart {
                id: id.clone(),
                tool: "!".to_owned(),
                args: o.command.clone(),
            });
            out.push(Event::ToolEnd {
                id,
                ok: o.ok,
                output: o.output.clone(),
                ms: o.ms,
            });
        }
        out
    }
}
