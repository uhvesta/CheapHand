//! Another context in place of the one there is: the model's own edit of it, or a summary, also in
//! the middle of a turn.
//!
//! The runtime can't take one while a turn runs. So once every tool call of a step has its result,
//! the turn is stopped before the results go back, the session's history is emptied, the new
//! context goes in with the results in it, and the model goes on from there.

use cheaphand_protocol::Event;
use serde_json::{Value, json};

use super::{Ask, Core, Fx};
use crate::json::Json;
use crate::limits::CompactRules;
use crate::transcript::{BadTranscript, Item, decode, encode, fold, import_events, mend};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Stage {
    #[default]
    None,
    /// The turn is being stopped.
    Aborting,
    /// The new context goes in.
    Placing,
    /// It is being summarized.
    Squeezing,
}

/// The result of a tool call that the runtime wasn't given yet.
#[derive(Debug, Clone)]
pub(super) struct Withheld {
    call: String,
    text: String,
}

fn read_edit(file: &str) -> Result<Vec<Item>, BadTranscript> {
    let items = decode(file)?;
    mend(&items, &[])?;
    Ok(items)
}

impl Core {
    // ------------------------------------------------------------ when to summarize

    /// At how many tokens the conversation is summarized, or 0 while that isn't known.
    pub(super) fn compact_at(&self) -> u64 {
        if !self.opts.compact {
            return 0;
        }
        self.opts
            .compact_rules
            .threshold(&self.model, self.limit)
            .unwrap_or_else(|| CompactRules::runtime_threshold(self.limit))
    }

    /// Whether the user's own limit is reached. Without one, and with nothing that a summary has to
    /// keep, the runtime sees to it by itself.
    pub(super) fn wants_summary(&self) -> bool {
        let at = self.compact_at();
        let own = !(self.opts.compact_rules.is_default()
            && self.opts.compact_keep.trim().is_empty())
            && at > 0;
        // Right after a summary there is nothing to gain from another.
        own && self.context >= at && self.context > self.floor && !self.items.is_empty()
    }

    fn summary_params(&self, focus: &str) -> Value {
        let keep = [self.opts.compact_keep.trim(), focus.trim()]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let mut p = json!({"trigger": "manual"});
        if !keep.is_empty() {
            p["customInstructions"] = json!(keep);
        }
        self.of(p)
    }

    /// Summarizes between turns. What is to be sent waits for it.
    pub(super) fn begin_summary(&mut self, focus: &str, fx: &mut Fx) {
        self.compacting = true;
        fx.events.push(Event::Compacting);
        fx.call(
            "session.history.compact",
            self.summary_params(focus),
            Ask::Compact,
        );
    }

    /// `/compact`.
    pub(super) fn compact_now(&mut self, focus: &str, fx: &mut Fx) {
        if self.busy {
            fx.note("The model is working; compact once it is done.");
        } else if self.items.is_empty() {
            fx.note("There is nothing to compact yet.");
        } else if self.ready && !self.compacting {
            self.begin_summary(focus, fx);
        }
    }

    /// The summary is there, or `Err` says why it isn't.
    pub(super) fn summarized(&mut self, r: Result<&Value, &str>, now: u64, fx: &mut Fx) {
        if !self.compacting && self.stage != Stage::Squeezing && r.is_err() {
            return;
        }
        match r {
            Ok(data) => {
                let (before, after) = (
                    data.num("preCompactionTokens"),
                    data.num("postCompactionTokens"),
                );
                fx.events.push(Event::Compacted {
                    before,
                    after,
                    summary: data.text("summaryContent").to_owned(),
                });
                if after > 0 {
                    self.context = after;
                }
                self.floor = self.context + self.context / 10;
                fold(&mut self.items, "session.compaction_complete", data);
            }
            Err(why) => {
                // Not again until there is clearly more of it.
                self.floor = self.context + self.context / 10;
                let why = if why.is_empty() {
                    String::new()
                } else {
                    format!(": {why}")
                };
                fx.error(format!("The conversation couldn't be summarized{why}"));
            }
        }
        if self.stage == Stage::Squeezing {
            return self.swapped(now, fx);
        }
        if std::mem::take(&mut self.compacting) {
            for p in std::mem::take(&mut self.parked) {
                self.deliver(p, fx);
            }
            self.flush_waiting(now, fx);
        }
    }

    // ------------------------------------------------------------ putting it in place

    /// Gives the model the result of one of cheaphand's own tools, unless its context changes first.
    pub(super) fn give_result(&mut self, call: &str, mut text: String, fx: &mut Fx) {
        if self.edited.is_none() && !self.written.is_empty() {
            let file = std::fs::read_to_string(self.context_path()).unwrap_or_default();
            if file != self.written {
                match read_edit(&file) {
                    Ok(items) => {
                        self.edited = Some(items);
                        self.squeeze = false;
                    }
                    Err(e) => text.push_str(&format!("\n[Your edit of the context was not used: {e}. The file will be written again.]")),
                }
            }
        }
        if self.edited.is_none() && self.wants_summary() {
            self.edited = Some(self.items.clone());
            self.squeeze = true;
        }
        if self.edited.is_none() {
            fx.results.push((call.to_owned(), text, true));
            return;
        }
        self.withheld.push(Withheld {
            call: call.to_owned(),
            text,
        });
        self.begin_swap(fx);
    }

    /// Begins once every tool call of the step has its result.
    pub(super) fn begin_swap(&mut self, fx: &mut Fx) {
        let Some(edited) = &self.edited else { return };
        let whole = self
            .open_calls
            .iter()
            .all(|c| self.withheld.iter().any(|w| w.call == *c));
        if self.stopping || !self.busy || !whole || self.stage != Stage::None {
            return;
        }
        let mut results = self.items.clone();
        results.extend(self.withheld.iter().map(|w| Item::Tool {
            call: w.call.clone(),
            text: w.text.clone(),
        }));
        let Ok(next) = mend(edited, &results) else {
            return;
        };
        if !self.squeeze {
            let (before, after) = (
                self.written.len() as u64 / 4,
                encode(&next).len() as u64 / 4,
            );
            fx.events.push(Event::ContextEdited { before, after });
        }
        self.items = next;
        self.edited = None;
        self.withheld.clear();
        self.open_calls.clear();
        self.stage = Stage::Aborting;
        fx.call("session.abort", self.of(json!({})), Ask::SwapAbort);
    }

    /// The turn has stopped.
    pub(super) fn swap_stopped(&mut self, fx: &mut Fx) {
        self.stage = Stage::Placing;
        fx.call(
            "session.history.truncate",
            self.of(json!({"eventId": self.first})),
            Ask::SwapEmpty,
        );
    }

    pub(super) fn swap_emptied(&mut self, fx: &mut Fx) {
        self.first.clear();
        self.old_points = std::mem::take(&mut self.points);
        let events = self
            .raw
            .take()
            .unwrap_or_else(|| import_events(&self.items));
        fx.call(
            "session.history.importConversation",
            self.of(json!({"events": events})),
            Ask::SwapImport,
        );
    }

    /// The new context is in; its events say which ids the messages have now.
    pub(super) fn swap_placed(&mut self, r: &Value, now: u64, fx: &mut Fx) {
        for e in r.list("events") {
            self.known(e.text("type"), e.text("id"), e.at("data"));
        }
        let mut from = 0;
        for p in &self.points {
            if let Some(i) = self.old_points[from..]
                .iter()
                .position(|o| o.text == p.text)
            {
                fx.renamed
                    .push((self.old_points[from + i].id.clone(), p.id.clone()));
                from += i + 1;
            }
        }
        self.old_points.clear();
        if std::mem::take(&mut self.squeeze) && !self.stopping {
            self.stage = Stage::Squeezing;
            fx.events.push(Event::Compacting);
            fx.call(
                "session.history.compact",
                self.summary_params(""),
                Ask::SwapCompact,
            );
        } else {
            self.swapped(now, fx);
        }
    }

    /// The model goes on in its new context.
    fn swapped(&mut self, now: u64, fx: &mut Fx) {
        self.stage = Stage::None;
        if !self.busy {
            fx.events.extend(self.placed.take());
            self.compacting = false;
            for p in std::mem::take(&mut self.parked) {
                self.deliver(p, fx);
            }
        } else if self.stopping {
            self.turn_over(true, now, fx);
        } else {
            fx.call(
                "session.sendMessages",
                self.of(json!({"messages": []})),
                Ask::SwapGo,
            );
        }
        self.flush_waiting(now, fx);
    }

    pub(super) fn swap_failed(&mut self, why: &str, now: u64, fx: &mut Fx) {
        self.stage = Stage::None;
        self.compacting &= self.busy;
        self.placed = None;
        fx.error(format!("The changed context can't be put in place: {why}"));
        self.turn_over(true, now, fx);
        self.flush_waiting(now, fx);
    }
}
