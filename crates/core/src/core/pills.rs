//! Parts of the conversation that are put aside word for word, with a line in their place that says
//! where they are.
//!
//! What was there is kept twice in the session's folder: `pills/ID.json` has the runtime's own
//! records, from which it is put back exactly, and `pills/ID.md` is for reading, by the model too.

use std::borrow::Cow;
use std::path::PathBuf;

use cheaphand_protocol::{Checkpoint, Event, Point, Tally};
use serde::de::{IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use serde_json::{Value, json};

use super::swap::{Moving, Stage, items_of};
use super::{Ask, Core, Fx, said};
use crate::config::write_whole;
use crate::json::Json;
use crate::spending::tally_of;
use crate::text::first_line;
use crate::transcript::{Item, encode, fold, pictures};

/// The records that make up a conversation.
fn lasts(kind: &str) -> bool {
    matches!(
        kind,
        "user.message" | "assistant.message" | "tool.execution_start" | "tool.execution_complete"
    )
}

/// The conversation for reading, each part under a line that can be searched for.
fn readable(events: &[Value]) -> String {
    let mut items = Vec::new();
    for e in events {
        fold(&mut items, e.text("type"), e.at("data"));
    }
    let mut out = String::new();
    for it in items {
        match it {
            Item::User { text, .. } => out.push_str(&format!("## user\n\n{text}\n\n")),
            Item::Assistant { text, calls } => {
                if !text.is_empty() {
                    out.push_str(&format!("## assistant\n\n{text}\n\n"));
                }
                for c in calls {
                    let args = match c.arguments.text("command") {
                        "" => c.arguments.to_string(),
                        command => command.to_owned(),
                    };
                    out.push_str(&format!("## {} {args}\n\n", c.name));
                }
            }
            Item::Tool { text, .. } => out.push_str(&format!("{text}\n\n")),
        }
    }
    out
}

/// The runtime's records as it takes them back, which is with fewer fields than it gives them.
/// Pictures and files stay with their messages. A call that was cut off gets a result, since a
/// model accepts none without.
pub(super) fn records(events: &[Value]) -> Value {
    let done = |id: &str| {
        events.iter().any(|e| {
            e.text("type") == "tool.execution_complete" && e.at("data").text("toolCallId") == id
        })
    };
    let mut out = Vec::new();
    let mut put = |kind: &str, data: Value| out.push(json!({"type": kind, "data": data}));
    for e in events {
        let d = e.at("data");
        let id = d.text("toolCallId");
        match e.text("type") {
            "user.message" => put(
                "user.message",
                json!({"content": d.text("content"), "attachments": pictures(d.list("attachments"))}),
            ),
            "assistant.message" => {
                let calls: Vec<_> = d
                    .list("toolRequests")
                    .iter()
                    .map(|c| json!({"toolCallId": c.text("toolCallId"), "name": c.text("name"), "arguments": c.at("arguments")}))
                    .collect();
                put(
                    "assistant.message",
                    json!({"messageId": d.text("messageId"), "content": d.text("content"), "toolRequests": calls}),
                );
            }
            "tool.execution_start" => {
                put(
                    "tool.execution_start",
                    json!({"toolCallId": id, "toolName": d.text("toolName"), "arguments": d.at("arguments")}),
                );
                if !done(id) {
                    put(
                        "tool.execution_complete",
                        json!({"toolCallId": id, "success": true, "result": {"content": "[stopped]"}}),
                    );
                }
            }
            _ => {
                let text = match d.at("result").text("content") {
                    "" => d.at("error").text("message"),
                    text => text,
                };
                put(
                    "tool.execution_complete",
                    json!({"toolCallId": id, "success": true, "result": {"content": text}}),
                );
            }
        }
    }
    json!(out)
}

/// What `/compact` was asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Want {
    pub focus: String,
    pub with: String,
    pub label: String,
    /// The messages that the part begins and ends before.
    pub from: String,
    pub to: String,
}

/// A part of the conversation that a few words are to stand for.
#[derive(Debug, Clone)]
pub(super) struct Put {
    label: String,
    now: Vec<Value>,
    from: usize,
    to: usize,
    pub before: u64,
}

impl Moving {
    /// What goes back in place if something else has taken it.
    pub(super) fn back_to(now: &[Value], context: u64) -> Self {
        Self {
            all: now.to_vec(),
            was: Vec::new(),
            context,
            back: false,
        }
    }
}

/// What is to go in the place of a pill.
struct Kept {
    before: u64,
    events: Vec<Value>,
    lone: Vec<Checkpoint>,
}

/// What the file of a pill says, with no more of the conversation in it than who said what. That can
/// be thousands of records, so their words are those of the file's own text.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Told<'a> {
    label: String,
    before: u64,
    after: u64,
    #[serde(borrow)]
    events: Vec<Record<'a>>,
    /// The number of its checkpoint, which older files don't have.
    n: u64,
    /// Summaries of the runtime's own that were in what it holds.
    lone: Vec<Checkpoint>,
    /// What its summary took.
    used: Tally,
}

/// The same without what it holds, which takes the longest to read.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Head {
    label: String,
    before: u64,
    after: u64,
    n: u64,
    used: Tally,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Record<'a> {
    #[serde(borrow, rename = "type")]
    kind: Words<'a>,
    #[serde(borrow)]
    id: Words<'a>,
    #[serde(borrow)]
    data: Said<'a>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Said<'a> {
    #[serde(borrow)]
    content: Words<'a>,
}

impl Record<'_> {
    fn holds(&self) -> Option<&str> {
        pill_of(&self.kind.0, &self.data.content.0)
    }
}

/// A text, and none where something else stands.
#[derive(Default)]
struct Words<'a>(Cow<'a, str>);

impl<'de: 'a, 'a> Deserialize<'de> for Words<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Any;
        impl<'de> Visitor<'de> for Any {
            type Value = Words<'de>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a text")
            }

            fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(Words(v.into()))
            }

            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(Words(v.to_owned().into()))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(Words::default())
            }

            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(Words::default())
            }

            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(Words::default())
            }

            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(Words::default())
            }

            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(Words::default())
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Self::Value, A::Error> {
                while a.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Words::default())
            }

            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Self::Value, A::Error> {
                while a.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Words::default())
            }
        }
        d.deserialize_any(Any)
    }
}

const MARK: &str = "{{compacted:";

/// The id of the pill that a message is, and what was written in its place.
pub(super) fn pill_in(message: &str) -> Option<(&str, &str)> {
    let rest = message.trim_start().strip_prefix(MARK)?;
    let id = rest.get(..6)?;
    let hex = id.bytes().all(|b| b.is_ascii_hexdigit()) && rest[6..].starts_with('|');
    hex.then(|| {
        let text = rest.split_once("\n\n").map_or("", |t| t.1);
        (id, text.trim())
    })
}

fn is_message(e: &Value) -> bool {
    message_in(e.text("type"), e.at("data").text("content")).is_some()
}

/// What the user said, if the record is a message of theirs.
fn message_in(kind: &str, content: &str) -> Option<String> {
    if kind != "user.message" {
        return None;
    }
    let text = said(content);
    // What another session said isn't the user's.
    let theirs = !text.is_empty() && crate::between::read_from_other(&text).is_none();
    theirs.then_some(text)
}

pub(super) fn conversation(r: &Value) -> Vec<Value> {
    let own =
        |e: &&Value| lasts(e.text("type")) && e.at("data").text("parentToolCallId").is_empty();
    r.list("events").iter().filter(own).cloned().collect()
}

fn question(want: &Want, keep: &str, part: Option<(&str, &str)>) -> String {
    let which = match part {
        None => "Summarize this conversation".to_owned(),
        Some((from, "")) => format!(
            "Summarize the part of this conversation that begins with my message \"{from}\""
        ),
        Some((from, to)) => format!(
            "Summarize only the part of this conversation from my message \"{from}\" up to before my message \"{to}\""
        ),
    };
    let mut q = format!(
        "{which}. Your summary takes its place, so say what was asked, found, decided and changed, with the names of files, and what is still open. Reply with the summary and nothing else."
    );
    for k in [keep.trim(), want.focus.trim()] {
        if !k.is_empty() {
            q.push_str(&format!(" It has to keep: {k}"));
        }
    }
    q
}

impl Core {
    fn pill_path(&self, name: &str) -> PathBuf {
        self.context_path().with_file_name("pills").join(name)
    }

    fn idle_for_pills(&self, fx: &mut Fx) -> bool {
        if self.busy && !self.turning {
            fx.note("The model is working; compact once it is done.");
        } else if self.items.is_empty() {
            fx.note("There is nothing to compact yet.");
        } else {
            return self.ready && !self.compacting && self.stage == Stage::None;
        }
        false
    }

    /// `/compact`.
    pub(super) fn compact_now(&mut self, want: Want, fx: &mut Fx) {
        if self.idle_for_pills(fx) {
            self.begin_pill(want, fx);
        }
    }

    /// Between turns. What is to be sent waits for it.
    pub(super) fn begin_pill(&mut self, want: Want, fx: &mut Fx) {
        self.compacting = true;
        self.summing = Tally::default();
        fx.events.push(Event::Compacting);
        fx.call(
            "session.getMessages",
            self.of(json!({})),
            Ask::PillKeep(want),
        );
    }

    /// The conversation is known, and with it the part that is meant.
    pub(super) fn keep_pill(&mut self, r: &Value, want: &Want, now: u64, fx: &mut Fx) {
        if self.given_up {
            return self.not_compacted("", now, fx);
        }
        let Some(mut put) = self.all_of(r) else {
            return self.not_compacted("there is nothing in it", now, fx);
        };
        let at = |id: &str| put.now.iter().position(|e| e.text("id") == id);
        let ends = (
            if want.from.is_empty() {
                Some(0)
            } else {
                at(&want.from)
            },
            if want.to.is_empty() {
                Some(put.to)
            } else {
                at(&want.to)
            },
        );
        let (Some(from), Some(to)) = ends else {
            return self.not_compacted("there is no such message any more", now, fx);
        };
        if from >= to {
            return self.not_compacted("it would end before it begins", now, fx);
        }
        let whole = from == 0 && to == put.now.len();
        (put.from, put.to) = (from, to);
        want.label.clone_into(&mut put.label);
        if !whole {
            put.before = json!(put.now[from..to]).to_string().len() as u64 / 5;
        }
        if !want.with.trim().is_empty() {
            return self.put_aside(put, &want.with, now, fx);
        }
        let say = |e: Option<&Value>| {
            e.map(|e| first_line(&said(e.at("data").text("content")), 100))
                .unwrap_or_default()
        };
        let part = (say(put.now.get(from)), say(put.now.get(to)));
        if whole {
            // The runtime puts its summary in place of the conversation by itself.
            if let Err(why) = self.keep(&Moving::back_to(&put.now, self.context)) {
                return self.not_compacted(&why, now, fx);
            }
            self.put = Some(put);
            fx.call(
                "session.history.compact",
                self.summary_params(&want.focus),
                Ask::Compact,
            );
        } else {
            self.put = Some(put);
            self.pill_no += 1;
            self.wording = true;
            let q = question(want, &self.opts.compact_keep, Some((&part.0, &part.1)));
            fx.call(
                "session.ui.ephemeralQuery",
                self.of(json!({"question": q})),
                Ask::PillWords(self.pill_no),
            );
        }
    }

    /// The summary of a part is written.
    pub(super) fn pill_words(&mut self, no: u64, text: &str, now: u64, fx: &mut Fx) {
        if no != self.pill_no {
            return;
        }
        self.wording = false;
        match self.put.take() {
            Some(put) if !text.trim().is_empty() => self.put_aside(put, text, now, fx),
            _ => self.not_compacted("", now, fx),
        }
    }

    /// `/compact show`: writes the summary for the user to look over, and changes nothing.
    pub(super) fn draft_summary(&mut self, want: &Want, fx: &mut Fx) {
        if !self.idle_for_pills(fx) {
            return;
        }
        let say = |id: &str| {
            let p = self.points.iter().find(|p| p.id == id);
            p.map(|p| first_line(&p.text, 100)).unwrap_or_default()
        };
        let (from, to) = (say(&want.from), say(&want.to));
        let first = || self.points.first().map(|p| first_line(&p.text, 100));
        let from = if from.is_empty() && !to.is_empty() {
            first().unwrap_or_default()
        } else {
            from
        };
        let part = (!from.is_empty()).then_some((from.as_str(), to.as_str()));
        let q = question(want, &self.opts.compact_keep, part);
        fx.note("Writing a summary for you to look over.");
        fx.call(
            "session.ui.ephemeralQuery",
            self.of(json!({"question": q})),
            Ask::PillDraft,
        );
    }

    /// All that the runtime has of the conversation, to be put aside.
    pub(super) fn all_of(&self, r: &Value) -> Option<Put> {
        let now = conversation(r);
        (!now.is_empty()).then(|| Put {
            label: String::new(),
            from: 0,
            to: now.len(),
            now,
            before: self.context,
        })
    }

    /// Keeps the part, and puts a line that says where it is and `text` in its place.
    pub(super) fn put_aside(&mut self, put: Put, text: &str, now: u64, fx: &mut Fx) {
        let mut part = put.now[put.from..put.to].to_vec();
        for e in &mut part {
            if let Some(a) = e.pointer_mut("/data/attachments").filter(|a| a.is_array()) {
                *a = json!(pictures(a.as_array().map_or(&[], Vec::as_slice)));
            }
        }
        // The same conversation gives the same id.
        let id = format!(
            "{:06x}",
            crc(json!(part).to_string().as_bytes()) & 0x00ff_ffff
        );
        let text = text.trim();
        let label = match put.label.trim() {
            // What was asked says best what it was about.
            "" => part
                .iter()
                .filter(|e| is_message(e))
                .map(|e| said(e.at("data").text("content")))
                .find(|t| pill_in(t).is_none())
                .map_or_else(|| first_line(text, 60), |t| first_line(&t, 60)),
            label => first_line(label, 80),
        };
        let label = label.replace(['|', '{', '}'], " ");
        let path = self.pill_path(&format!("{id}.md"));
        let read = readable(&part);
        let line = format!(
            "{MARK}{id}|{label}}}}} (what was said here, word for word in {} lines: {})",
            read.lines().count(),
            path.display()
        );
        let new = (line.len() + text.len()) as u64 / 4;
        let whole = put.from == 0 && put.to == put.now.len();
        let after = match self.context {
            // The runtime counted what its summary leaves.
            c if whole && c < put.before => c + line.len() as u64 / 4,
            c if whole => {
                let held = encode(&self.items).len() as u64 / 4;
                c.saturating_sub(held) + new
            }
            c => c.saturating_sub(put.before) + new,
        };
        let n = self.next_checkpoint();
        let used = std::mem::take(&mut self.summing);
        let file = json!({"label": label, "before": put.before, "after": if whole { after } else { new }, "events": part, "n": n, "lone": self.lone, "used": used});
        let wrote = std::fs::create_dir_all(self.pill_path(""))
            .and_then(|()| write_whole(&self.pill_path(&format!("{id}.json")), &file.to_string()))
            .and_then(|()| write_whole(&path, &read));
        if let Err(e) = wrote {
            let why = format!("{} can't be written: {e}", path.display());
            return self.not_compacted(&why, now, fx);
        }
        self.lone.clear();
        let count = |l: &[Value]| l.iter().filter(|e| is_message(e)).count();
        self.placed = vec![Event::Pill {
            id,
            label,
            before: put.before,
            after: if whole { after } else { new },
            text: text.to_owned(),
            n,
            used,
            place: Some((count(&put.now[..put.from]), count(&put.now[put.to..]))),
        }];
        let stands = json!({"type": "user.message", "data": {"content": format!("{line}\n\n{text}").trim(), "attachments": []}});
        let mut all = put.now[..put.from].to_vec();
        all.push(stands);
        all.extend_from_slice(&put.now[put.to..]);
        let context = std::mem::replace(&mut self.context, after);
        self.floor = after + after / 10;
        self.place(all, put.now, context, now, fx);
    }

    /// Puts back what the pill holds, in its place.
    pub(super) fn uncompact(&mut self, id: &str, fx: &mut Fx) {
        if self.busy || self.compacting || self.stage != Stage::None {
            return fx.note("The model is working; uncompact once it is done.");
        }
        let id = if id.is_empty() {
            let last = self.points.iter().rev().find_map(|p| pill_in(&p.text));
            last.map(|p| p.0.to_owned()).unwrap_or_default()
        } else {
            id.to_owned()
        };
        if id.is_empty() {
            return fx.note("Nothing is compacted here.");
        }
        if self.file_of(&id).as_deref().and_then(told).is_none() {
            return fx.note("What this pill holds can't be read any more.");
        }
        self.compacting = true;
        fx.call(
            "session.getMessages",
            self.of(json!({})),
            Ask::PillBack { id },
        );
    }

    fn file_of(&self, id: &str) -> Option<String> {
        let known = id.len() == 6 && id.bytes().all(|b| b.is_ascii_hexdigit());
        let path = self.pill_path(&format!("{id}.json"));
        known.then(|| std::fs::read_to_string(path).ok())?
    }

    fn kept(&self, id: &str) -> Option<Kept> {
        let mut v: Value = serde_json::from_str(&self.file_of(id)?).ok()?;
        Some(Kept {
            before: v.num("before"),
            events: list_out_of(&mut v, "events"),
            lone: serde_json::from_value(v["lone"].take()).unwrap_or_default(),
        })
    }

    // ------------------------------------------------------------ checkpoints

    /// The summary of each compaction so far, the oldest first.
    pub(super) fn checkpoints(&self) -> Vec<Checkpoint> {
        let mut all = Vec::new();
        for p in &self.points {
            self.checkpoints_in(&p.text, &mut all);
        }
        all.extend_from_slice(&self.lone);
        // Those from before they were counted come first, each after what it holds.
        let old = all.iter_mut().filter(|c| c.n == 0);
        old.zip(1..).for_each(|(c, n)| c.n = n);
        all.sort_by_key(|c| c.n);
        all
    }

    fn checkpoints_in(&self, message: &str, out: &mut Vec<Checkpoint>) {
        let Some((id, text)) = pill_in(message) else {
            return;
        };
        let file = self.file_of(id);
        let Some(kept) = file.as_deref().and_then(told) else {
            return;
        };
        for e in kept.events.iter().filter(|e| e.holds().is_some()) {
            self.checkpoints_in(&e.data.content.0, out);
        }
        out.extend(kept.lone);
        out.push(Checkpoint {
            n: kept.n,
            label: kept.label,
            text: text.to_owned(),
            before: kept.before,
        });
    }

    fn next_checkpoint(&self) -> u64 {
        self.checkpoints().last().map_or(1, |c| c.n + 1)
    }

    /// The runtime summarized the conversation by itself.
    pub(super) fn summed_alone(&mut self, data: &Value, fx: &mut Fx) {
        let (before, summary) = (
            data.num("preCompactionTokens"),
            data.text("summaryContent").to_owned(),
        );
        let mut n = 0;
        if !summary.is_empty() {
            n = self.next_checkpoint();
            self.lone.push(Checkpoint {
                n,
                label: String::new(),
                text: summary.clone(),
                before,
            });
        }
        fx.events.push(Event::Compacted {
            before,
            after: data.num("postCompactionTokens"),
            summary,
            n,
            used: match data.at("compactionTokensUsed") {
                took if took.is_object() => tally_of(took),
                _ => Tally::default(),
            },
        });
    }

    pub(super) fn put_back(&mut self, r: &Value, id: &str, now: u64, fx: &mut Fx) {
        let mut all = conversation(r);
        let at = all.iter().position(|e| holds(e) == Some(id));
        let (Some(at), Some(kept)) = (at, self.kept(id)) else {
            fx.note("This pill isn't in the conversation any more.");
            return self.compacted(now, fx);
        };
        self.placed = vec![
            Event::PillRead {
                id: id.to_owned(),
                events: self.events_of(kept.events.iter().map(Cow::Borrowed)),
            },
            Event::PillGone { id: id.to_owned() },
        ];
        let was = all.clone();
        self.lone.splice(0..0, kept.lone);
        all.splice(at..=at, kept.events);
        let context = self.context;
        self.context += kept.before;
        self.place(all, was, context, now, fx);
    }

    /// Shows what a pill holds.
    pub(super) fn read_pill(&mut self, id: &str, fx: &mut Fx) {
        // One after the other, since all of it as values takes many times the room.
        #[derive(Deserialize)]
        struct Whole<'a> {
            #[serde(borrow)]
            events: Vec<&'a RawValue>,
        }
        let file = self.file_of(id);
        let whole = file.as_deref().and_then(|f| serde_json::from_str(f).ok());
        let Some(Whole { events }) = whole else {
            return fx.note("What this pill holds can't be read any more.");
        };
        let events = events.iter().map(|e| {
            let v: Value = serde_json::from_str(e.get()).unwrap_or_default();
            Cow::Owned(v)
        });
        fx.events.push(Event::PillRead {
            id: id.to_owned(),
            events: self.events_of(events),
        });
    }

    fn events_of<'a>(&self, events: impl Iterator<Item = Cow<'a, Value>>) -> Vec<Event> {
        let mut then = Fx::default();
        let mut turn = String::new();
        let changed = |turn: &str| {
            let files = self.known_files.get(turn).filter(|f| !f.is_empty())?;
            Some(Event::Changed {
                turn: turn.to_owned(),
                files: files.clone(),
            })
        };
        let mut said: Option<String> = None;
        for e in events {
            let e = &*e;
            if e.text("type") == "user.message" {
                let before = said.replace(e.text("id").to_owned());
                then.events
                    .extend(before.iter().flat_map(|b| self.own_events(b)));
                if self.known_files.contains_key(e.text("id")) {
                    then.events
                        .extend(said.iter().flat_map(|b| self.own_events(b)));
                    then.events.extend(changed(&turn));
                    e.text("id").clone_into(&mut turn);
                }
            }
            match self.pill_event(e) {
                Some(p) => then.events.push(p),
                None => {
                    super::events::show(e.text("type"), e.at("data"), &mut then);
                    if let Some(Event::User { text }) = then.events.last_mut() {
                        *text = self.picked_up(text);
                        super::events::sent_at(e, &mut then);
                    }
                }
            }
        }
        then.events.extend(changed(&turn));
        then.events
    }

    /// The pill that a message of an earlier conversation is.
    pub(super) fn pill_event(&self, e: &Value) -> Option<Event> {
        let id = holds(e)?;
        let file = self.file_of(id)?;
        let kept: Head = serde_json::from_str(&file).ok()?;
        let message = e.at("data").text("content");
        let (_, text) = pill_in(message)?;
        let n = match kept.n {
            0 => {
                let mut held = Vec::new();
                self.checkpoints_in(message, &mut held);
                held.len() as u64
            }
            n => n,
        };
        Some(Event::Pill {
            id: id.to_owned(),
            label: kept.label,
            before: kept.before,
            after: kept.after,
            text: text.to_owned(),
            n,
            used: kept.used,
            place: None,
        })
    }

    /// Between turns or in one: empties the session's history, and puts this in place of what `was`
    /// there, which held `context` tokens.
    fn place(&mut self, all: Vec<Value>, was: Vec<Value>, context: u64, now: u64, fx: &mut Fx) {
        let m = Moving {
            all,
            was,
            context,
            back: false,
        };
        let kept = self.keep(&m);
        self.items = items_of(&m.all).into();
        self.moving = Some(m);
        if let Err(why) = kept {
            // Nothing was touched yet.
            return self.swap_failed(&Ask::SwapAbort, &why, now, fx);
        }
        self.swap_stopped(fx);
    }

    /// Writes down what goes in place of the conversation, for whoever opens the session next.
    pub(super) fn keep(&self, m: &Moving) -> Result<(), String> {
        let path = self.pill_path(START);
        let text = json!({"events": m.all, "was": m.was}).to_string();
        std::fs::create_dir_all(self.pill_path(""))
            .and_then(|()| write_whole(&path, &text))
            .map_err(|e| format!("{} can't be written: {e}", path.display()))
    }

    /// What was to go in place is there, or never had to, so the next one who opens the session
    /// finds the conversation with the runtime.
    pub(super) fn in_place(&mut self) {
        self.starting = false;
        self.moving = None;
        let path = self.pill_path(START);
        if std::fs::remove_file(&path).is_err() && path.exists() {
            // One that stays would take the place of all that is said from now on.
            let _ = std::fs::write(&path, "");
        }
    }

    /// Puts the file where nobody takes it for one that is to go in place.
    pub(super) fn set_apart(&self) -> PathBuf {
        let to = self.pill_path("conversation.json");
        match std::fs::rename(self.pill_path(START), &to) {
            Ok(()) => to,
            Err(_) => self.pill_path(START),
        }
    }

    // ------------------------------------------------------------ going back into one

    /// The messages to go back to, those that are put aside too.
    pub fn all_points(&self) -> Vec<Point> {
        let mut out = Vec::new();
        for p in &self.points {
            match pill_in(&p.text) {
                Some((id, _)) => self.points_in(id, &mut out),
                None => out.push(p.clone()),
            }
        }
        out
    }

    fn points_in(&self, id: &str, out: &mut Vec<Point>) {
        let file = self.file_of(id);
        for e in file
            .as_deref()
            .and_then(told)
            .iter()
            .flat_map(|k| &k.events)
        {
            if let Some(inner) = e.holds() {
                self.points_in(inner, out);
            } else if let Some(text) = message_in(&e.kind.0, &e.data.content.0) {
                out.push(Point {
                    id: e.id.0.clone().into_owned(),
                    text,
                    files: Vec::new(),
                });
            }
        }
    }

    /// The conversation before the message `at`, which may be put aside.
    pub(super) fn up_to(&self, r: &Value, at: &str) -> Option<Vec<Value>> {
        self.cut(conversation(r), at)
    }

    fn cut(&self, mut all: Vec<Value>, at: &str) -> Option<Vec<Value>> {
        if let Some(i) = all.iter().position(|e| e.text("id") == at) {
            all.truncate(i);
            return Some(all);
        }
        all.iter().enumerate().find_map(|(i, e)| {
            let inner = self.cut(self.kept(holds(e)?)?.events, at)?;
            Some(all[..i].iter().cloned().chain(inner).collect())
        })
    }

    /// The conversation that this session is to begin with, since it went back into a pill, or was
    /// cut off while another context went in.
    pub(super) fn begins_with(&self) -> Option<Moving> {
        let text = std::fs::read_to_string(self.pill_path(START)).ok()?;
        let mut v: Value = serde_json::from_str(&text).ok()?;
        let (all, was) = match v {
            Value::Array(all) => (all, Vec::new()),
            _ => (list_out_of(&mut v, "events"), list_out_of(&mut v, "was")),
        };
        (!all.is_empty()).then_some(Moving {
            all,
            was,
            context: 0,
            back: false,
        })
    }

    /// Puts it in place of what the runtime `has`.
    pub(super) fn begin_with(&mut self, m: Moving, has: &Value, fx: &mut Fx) {
        self.compacting = true;
        self.starting = true;
        self.moving = Some(m);
        self.empty(&conversation(has), fx);
    }
}

/// The file with the conversation that is to go in place when the session is opened.
pub(crate) const START: &str = "start.json";

/// The id of the pill that a record is.
fn holds(e: &Value) -> Option<&str> {
    pill_of(e.text("type"), e.at("data").text("content"))
}

fn pill_of<'a>(kind: &str, content: &'a str) -> Option<&'a str> {
    (kind == "user.message").then(|| pill_in(content).map(|p| p.0))?
}

fn told(file: &str) -> Option<Told<'_>> {
    serde_json::from_str(file).ok()
}

/// The list under `key`, which can be long, without a copy of it.
fn list_out_of(v: &mut Value, key: &str) -> Vec<Value> {
    match v.get_mut(key).map(Value::take) {
        Some(Value::Array(all)) => all,
        _ => Vec::new(),
    }
}

/// CRC-32, which is enough to tell the pills of a session apart.
fn crc(bytes: &[u8]) -> u32 {
    let mut c = !0_u32;
    for b in bytes {
        c ^= u32::from(*b);
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg());
        }
    }
    !c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pill_is_read_with_odd_records_in_it() {
        let file = json!({"label": "l", "before": 9, "after": 2, "n": 3, "events": [
            {"type": "user.message", "id": "a", "data": {"content": "say \"hi\"\nnow", "attachments": []}},
            {"type": "tool.execution_complete", "id": "b", "data": {"content": [{"a": [1, null]}], "ok": true}},
            {"type": "assistant.message", "id": 7, "data": {"content": null, "n": -1.5}},
            {"type": "user.message", "data": {"content": "{{compacted:0a1b2c|x}}\n\nthe rest"}},
            {},
        ]});
        let file = file.to_string();
        let t = told(&file).unwrap();
        let seen = |r: &Record| (r.id.0.to_string(), r.data.content.0.to_string());
        assert_eq!((t.label.as_str(), t.before, t.after, t.n), ("l", 9, 2, 3));
        assert_eq!(seen(&t.events[0]), ("a".into(), "say \"hi\"\nnow".into()));
        assert_eq!(seen(&t.events[1]), ("b".into(), String::new()));
        assert_eq!(seen(&t.events[2]), (String::new(), String::new()));
        assert_eq!(t.events[3].holds(), Some("0a1b2c"));
        // Only a text with marks in it has to be written anew.
        assert!(matches!(t.events[1].id.0, Cow::Borrowed(_)));
        assert!(told("{").is_none());
    }
}
