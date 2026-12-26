//! Another context in place of the one there is: the model's own edit of it, or a summary, also in
//! the middle of a turn.
//!
//! The runtime can't take one while a turn runs. So once every tool call of a step has its result,
//! the turn is stopped before the results go back, the session's history is emptied, the new
//! context goes in with the results in it, and the model goes on from there.

use cheaphand_protocol::Event;
use serde_json::{Value, json};

use super::pills::{conversation, records};
use super::{Ask, Core, Fx, said};
use crate::json::Json;
use crate::limits::CompactRules;
use crate::transcript::{
    BadTranscript, Item, Written, decode, encode, fold, import_events, mend, with_files,
};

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

/// What goes in place of the conversation, as records of the runtime. It is in a file from before
/// the old one goes until the new one is there: whoever opens the session next puts it in place.
#[derive(Debug, Clone)]
pub(super) struct Moving {
    pub all: Vec<Value>,
    /// What is there now, and goes back if the runtime doesn't take the other.
    pub was: Vec<Value>,
    pub context: u64,
    /// It is going back.
    pub back: bool,
}

pub(super) fn items_of(events: &[Value]) -> Vec<Item> {
    let mut out = Vec::new();
    for e in events {
        fold(&mut out, e.text("type"), e.at("data"));
    }
    out
}

fn read_edit(file: &str, was: &[Item]) -> Result<Vec<Item>, BadTranscript> {
    let mut items = decode(file)?;
    with_files(&mut items, was);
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

    /// Whether the limit is reached. The runtime only sees to it by itself when a single step runs
    /// far past it.
    pub(super) fn wants_summary(&self) -> bool {
        let at = self.compact_at();
        // Right after a summary there is nothing to gain from another.
        at > 0 && self.context >= at && self.context > self.floor && !self.items.is_empty()
    }

    pub(super) fn summary_params(&self, focus: &str) -> Value {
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

    /// The runtime's summary is there, or `Err` says why it isn't.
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
                let summary = data.text("summaryContent");
                if after > 0 {
                    self.context = after;
                }
                self.floor = self.context + self.context / 10;
                if let Some(mut put) = self.put.take()
                    && !summary.is_empty()
                {
                    put.before = put.before.max(before);
                    return self.put_aside(put, summary, now, fx);
                }
                // The runtime did it by itself.
                fx.events.push(Event::Compacted {
                    before,
                    after,
                    summary: summary.to_owned(),
                });
                fold(&mut self.items, "session.compaction_complete", data);
            }
            Err(why) => return self.not_compacted(why, now, fx),
        }
        self.compacted(now, fx);
    }

    /// The conversation stays as it is.
    pub(super) fn not_compacted(&mut self, why: &str, now: u64, fx: &mut Fx) {
        self.put = None;
        self.wording = false;
        // Not again until there is clearly more of it.
        self.floor = self.context + self.context / 10;
        if std::mem::take(&mut self.given_up) {
            fx.note("Not summarized. The conversation is as it was.");
            fx.events.push(Event::Uncompacted);
            return self.compacted(now, fx);
        }
        let why = if why.is_empty() {
            String::new()
        } else {
            format!(": {why}")
        };
        fx.error(format!("The conversation couldn't be summarized{why}"));
        fx.events.push(Event::Uncompacted);
        self.compacted(now, fx);
    }

    /// The user wants no summary after all. One that is there already goes in.
    pub(super) fn give_up_summary(&mut self, fx: &mut Fx) {
        let writes = self.compacting && self.stage == Stage::None;
        if !writes && self.stage != Stage::Squeezing {
            return;
        }
        self.given_up = true;
        let params = self.of(json!({}));
        fx.call("session.history.abortManualCompaction", params, Ask::GiveUp);
    }

    /// Whether the runtime stopped it.
    pub(super) fn gave_up(&mut self, r: &Value, now: u64, fx: &mut Fx) {
        if !self.given_up {
        } else if std::mem::take(&mut self.wording) {
            // Nothing stops a question, but its answer isn't waited for.
            self.pill_no += 1;
            self.not_compacted("", now, fx);
        } else if r["aborted"] == false {
            // It was asked for a moment ago and hasn't begun.
            self.give_up_summary(fx);
        }
    }

    /// Goes on after a summary, whatever came of it.
    pub(super) fn compacted(&mut self, now: u64, fx: &mut Fx) {
        self.given_up = false;
        self.in_place();
        if self.stage == Stage::Squeezing {
            return self.swapped(now, fx);
        }
        self.mind_intent();
        if std::mem::take(&mut self.compacting) {
            for p in std::mem::take(&mut self.parked) {
                self.deliver(p, fx);
            }
            self.flush_waiting(now, fx);
        } else {
            // The runtime made room in the middle of a turn.
            self.say_intent(fx);
        }
    }

    // ------------------------------------------------------------ putting it in place

    /// Gives the model the result of one of cheaphand's own tools, unless its context changes first.
    pub(super) fn give_result(&mut self, call: &str, mut text: String, fx: &mut Fx) {
        if self.edited.is_none()
            && let Some(was) = &self.written
        {
            let file = std::fs::read_to_string(self.context_path()).unwrap_or_default();
            if !was.is(&file) {
                match read_edit(&file, &self.items) {
                    Ok(items) => {
                        self.edited = Some(items);
                        self.squeeze = false;
                    }
                    Err(e) => {
                        text.push_str(&format!("\n[Your edit of the context was not used: {e}. The file will be written again.]"));
                        self.written = None;
                    }
                }
            }
        }
        if self.edited.is_none() && self.wants_summary() {
            self.edited = Some(self.items.to_vec());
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
        let moving = Moving {
            all: self.named(&next),
            was: self.named(&results),
            context: self.context,
            back: false,
        };
        if let Err(why) = self.keep(&moving) {
            fx.error(why);
            self.edited = None;
            self.squeeze = false;
            for w in std::mem::take(&mut self.withheld) {
                fx.results.push((w.call, w.text, true));
            }
            return;
        }
        self.moving = Some(moving);
        if !self.squeeze {
            let (before, after) = (
                self.written.as_ref().map_or(0, Written::len) as u64 / 4,
                encode(&next).len() as u64 / 4,
            );
            fx.events.push(Event::ContextEdited { before, after });
        }
        self.items = next.into();
        self.edited = None;
        self.withheld.clear();
        self.open_calls.clear();
        self.stage = Stage::Aborting;
        fx.call("session.abort", self.of(json!({})), Ask::SwapAbort);
    }

    /// The conversation as records, with the ids that its messages have now.
    fn named(&self, items: &[Item]) -> Vec<Value> {
        let mut all = import_events(items);
        let mut points = self.points.iter();
        for e in &mut all {
            let text = said(e.at("data").text("content"));
            if e.text("type") == "user.message"
                && !text.is_empty()
                && let Some(p) = points.clone().position(|p| p.text == text)
                && let Some(p) = points.nth(p)
            {
                e["id"] = json!(p.id);
            }
        }
        all
    }

    /// Empties the history, which `has` this, so that the other one can go in.
    pub(super) fn empty(&mut self, has: &[Value], fx: &mut Fx) {
        let first = has.iter().find(|e| e.text("type") == "user.message");
        self.first = first.map(|e| e.text("id").to_owned()).unwrap_or_default();
        self.swap_stopped(fx);
    }

    /// The turn has stopped.
    pub(super) fn swap_stopped(&mut self, fx: &mut Fx) {
        self.stage = Stage::Placing;
        if self.first.is_empty() {
            return self.swap_emptied(fx);
        }
        fx.call(
            "session.history.truncate",
            self.of(json!({"eventId": self.first})),
            Ask::SwapEmpty,
        );
    }

    pub(super) fn swap_emptied(&mut self, fx: &mut Fx) {
        self.first.clear();
        self.old_points = self.all_points();
        self.points.clear();
        self.import(fx);
    }

    fn import(&self, fx: &mut Fx) {
        let all = self.moving.as_ref().map_or(&[][..], |m| &m.all);
        fx.call(
            "session.history.importConversation",
            self.of(json!({"events": records(all)})),
            Ask::SwapImport,
        );
    }

    /// The new context is in; its events say which ids the messages have now.
    pub(super) fn swap_placed(&mut self, r: &Value, now: u64, fx: &mut Fx) {
        for e in r.list("events") {
            self.known(e.text("type"), e.text("id"), e.at("data"));
        }
        // What lies in a pill keeps its name.
        let all = self.all_points();
        self.old_points
            .retain(|o| !all.iter().any(|p| p.id == o.id));
        let mut from = 0;
        for p in &self.points {
            if let Some(i) = self.old_points[from..]
                .iter()
                .position(|o| o.text == p.text)
            {
                let was = self.old_points[from + i].id.clone();
                if let Some(files) = self.known_files.remove(&was) {
                    self.known_files.insert(p.id.clone(), files);
                }
                self.ledger.rename(&was, &p.id);
                for o in self.own.iter_mut().filter(|o| o.after == was) {
                    o.after.clone_from(&p.id);
                }
                fx.renamed.push((was, p.id.clone()));
                from += i + 1;
            }
        }
        if !self.own.is_empty() {
            self.save_own();
        }
        self.old_points.clear();
        fx.repointed = true;
        if std::mem::take(&mut self.squeeze) && !self.stopping {
            self.put = self.all_of(r);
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
        fx.events.append(&mut self.placed);
        self.in_place();
        self.mind_intent();
        // These were dropped with the step that was stopped for this.
        let steered = std::mem::take(&mut self.steered);
        self.take_all_from(fx);
        if !self.stopping {
            self.parked.splice(0..0, steered);
        }
        if std::mem::take(&mut self.compacting) {
            if self.stopping {
                self.turn_over(true, now, fx);
            }

            for p in std::mem::take(&mut self.parked) {
                self.deliver(p, fx);
            }
        } else if self.stopping {
            self.turn_over(true, now, fx);
        } else {
            let word = self.intent_word();
            let messages: Vec<_> = word
                .iter()
                .map(|w| json!({"prompt": super::aside(w)}))
                .collect();
            fx.call(
                "session.sendMessages",
                self.of(json!({"messages": messages})),
                Ask::SwapGo,
            );
            for p in std::mem::take(&mut self.parked) {
                self.deliver(p, fx);
            }
        }
        self.flush_waiting(now, fx);
    }

    /// A step on the way failed. The conversation that was there stays or goes back, and if not
    /// even that can be, it is in the file.
    pub(super) fn swap_failed(&mut self, ask: &Ask, why: &str, now: u64, fx: &mut Fx) {
        self.placed.clear();
        self.put = None;
        self.squeeze = false;
        if *ask == Ask::SwapCheck {
            return self.swap_lost(why, fx);
        }
        let Some(m) = &mut self.moving else {
            // It is in place, only the model doesn't go on.
            self.stage = Stage::None;
            self.compacting = false;
            fx.error(format!("The model can't go on: {why}"));
            fx.events.push(Event::Uncompacted);
            self.turn_over(true, now, fx);
            return self.flush_waiting(now, fx);
        };
        if m.back
            || m.was.is_empty()
            || (self.starting && *ask != Ask::SwapImport)
            || *ask == Ask::SwapPoints
        {
            if !self.starting {
                return self.swap_lost(why, fx);
            }
            // Opening it again didn't help, or else this runtime ended too.
            self.moving = None;
            return fx.call("session.getMessages", self.of(json!({})), Ask::SwapCheck);
        }
        fx.error(format!(
            "The changed context can't be put in place, so the conversation stays as it was: {why}"
        ));
        m.back = true;
        m.all = std::mem::take(&mut m.was);
        self.items = items_of(&m.all).into();
        self.context = m.context;
        // Not again until there is clearly more of it.
        self.floor = self.context + self.context / 10;
        if *ask == Ask::SwapAbort {
            return self.stayed(now, fx);
        }
        let m = m.clone();
        // The other one in the file does no harm if this one can't be written.
        let _ = self.keep(&m);
        // How far it came isn't known: a runtime that ends fails too, whatever it did before.
        fx.call("session.getMessages", self.of(json!({})), Ask::SwapCheck);
    }

    /// What the runtime has after something failed: the conversation as it was, or it goes back.
    pub(super) fn swap_checked(&mut self, r: &Value, now: u64, fx: &mut Fx) {
        let asked = |all: &[Value]| {
            let users = all.iter().filter(|e| e.text("type") == "user.message");
            let text = users.map(|e| e.at("data").text("content").to_owned());
            text.collect::<Vec<_>>()
        };
        let has = conversation(r);
        let Some(m) = &self.moving else {
            let at = self.set_apart();
            fx.error(format!(
                "The conversation can't be put in place. It is kept in {}.",
                at.display()
            ));
            self.items = items_of(&has).into();
            return self.stayed(now, fx);
        };
        if asked(&has) == asked(&m.all) {
            return self.stayed(now, fx);
        }
        self.empty(&has, fx);
    }

    /// The conversation is where it was.
    fn stayed(&mut self, now: u64, fx: &mut Fx) {
        self.stage = Stage::None;
        self.in_place();
        if self.compacting && !self.stopping {
            return self.compacted(now, fx);
        }
        self.compacting = false;
        fx.events.push(Event::Uncompacted);
        self.turn_over(true, now, fx);
        self.flush_waiting(now, fx);
    }

    /// The runtime takes neither, or is gone, so the conversation is only in the file.
    fn swap_lost(&mut self, why: &str, fx: &mut Fx) {
        self.stage = Stage::None;
        self.compacting = false;
        self.moving = None;
        self.starting = false;
        fx.error(format!("The conversation can't be put in place: {why}. It is kept, and goes back in when the session is opened again."));
        fx.events.push(Event::Stopped);
    }
}
