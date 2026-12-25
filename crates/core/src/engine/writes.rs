//! What the model writes while it writes it, and what its commands changed: for somebody who looks
//! on. Nothing of it happens unless a client asked for it.

use std::time::Duration;

use cheaphand_protocol::Event;
use copilot_sdk::types::SessionEvent;
use tokio::time::Instant;

use super::Engine;
use super::files::What;
use crate::json::Json;

/// The runtime's name for a piece of a call's arguments.
const PIECE: &str = "assistant.tool_call_delta";
/// Pieces are gathered for this long: more often than this nobody sees a difference.
const GATHERED: Duration = Duration::from_millis(33);
/// And are passed on at once when there is this much.
const MUCH: usize = 32 << 10;

#[derive(Default)]
pub(super) struct Writes {
    on: bool,
    held: Vec<Held>,
    due: Option<Instant>,
}

struct Held {
    who: String,
    call: String,
    tool: String,
    piece: String,
}

impl Writes {
    pub fn on(&self) -> bool {
        self.on
    }

    pub fn set(&mut self, on: bool) {
        self.on = on;
        if !on {
            self.held.clear();
            self.due = None;
        }
    }

    /// When to pass on what is held.
    pub fn due(&self) -> Option<Instant> {
        self.due
    }
}

impl Engine {
    /// Takes in a piece of a call. `false` if the event is something else, which comes after all
    /// the pieces that it is about.
    pub(super) fn writing(&mut self, who: &str, e: &SessionEvent) -> bool {
        if e.event_type != PIECE {
            self.tell_pieces();
            return false;
        }
        if !self.writes.on {
            return true;
        }
        let (call, piece) = (e.data.text("toolCallId"), e.data.text("inputDelta"));
        let w = &mut self.writes;
        match w.held.iter_mut().find(|h| h.call == call && h.who == who) {
            Some(h) => h.piece.push_str(piece),
            None => w.held.push(Held {
                who: who.to_owned(),
                call: call.to_owned(),
                tool: e.data.text("toolName").to_owned(),
                piece: piece.to_owned(),
            }),
        }
        w.due.get_or_insert_with(|| Instant::now() + GATHERED);
        if w.held.iter().map(|h| h.piece.len()).sum::<usize>() > MUCH {
            self.tell_pieces();
        }
        true
    }

    pub(super) fn tell_pieces(&mut self) {
        self.writes.due = None;
        for h in std::mem::take(&mut self.writes.held) {
            let e = Event::Writing {
                call: h.call,
                tool: h.tool,
                piece: h.piece,
            };
            self.show(&h.who, e);
        }
    }

    /// A call ended that may have changed any file.
    pub(super) fn look_for_changes(&mut self, who: &str) {
        self.look_at(What::Seen {
            who: who.to_owned(),
        });
    }
}
