//! Parts of the conversation that are put aside word for word, with a line in their place that says
//! where they are.
//!
//! What was there is kept twice in the session's folder: `pills/ID.json` has the runtime's own
//! records, from which it is put back exactly, and `pills/ID.md` is for reading, by the model too.

use base64::prelude::{BASE64_STANDARD, Engine as _};
use cheaphand_protocol::Event;
use serde_json::{Value, json};

use super::swap::Stage;
use super::{Ask, Core, Fx};
use crate::json::Json;
use crate::text::first_line;
use crate::transcript::{Item, fold};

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
            Item::User { text } => out.push_str(&format!("## user\n\n{text}\n\n")),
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

/// A message whose pictures came from files gets their bytes, since the runtime only takes those
/// back, and the file may be another by then.
fn with_bytes(mut e: Value) -> Value {
    let Some(all) = e
        .pointer_mut("/data/attachments")
        .and_then(Value::as_array_mut)
    else {
        return e;
    };
    for a in all.iter_mut().filter(|a| a["type"] == "file") {
        let path = a.text("path").to_owned();
        let kind = match path
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_lowercase()
            .as_str()
        {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            _ => continue,
        };
        if let Ok(bytes) = std::fs::read(&path) {
            let name = path.rsplit('/').next().unwrap_or_default();
            *a = json!({"type": "blob", "data": BASE64_STANDARD.encode(bytes), "mimeType": kind, "displayName": name});
        }
    }
    all.retain(|a| a["type"] == "blob");
    e
}

/// The runtime's records as it takes them back, which is with fewer fields than it gives them.
/// Pictures and files stay with their messages. A call that was cut off gets a result, since a
/// model accepts none without.
fn records(events: &[Value]) -> Value {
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
                json!({"content": d.text("content"), "attachments": d.list("attachments")}),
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

impl Core {
    fn pill_path(&self, id: &str, kind: &str) -> std::path::PathBuf {
        let name = format!("pills/{id}.{kind}");
        self.context_path().with_file_name(name)
    }

    /// `/compact` with the words that are to stand for the conversation.
    pub(super) fn begin_pill(&mut self, label: String, text: String, fx: &mut Fx) {
        if self.busy {
            fx.note("The model is working; compact once it is done.");
        } else if self.items.is_empty() {
            fx.note("There is nothing to compact yet.");
        } else if self.ready && !self.compacting && self.stage == Stage::None {
            self.compacting = true;
            fx.events.push(Event::Compacting);
            let ask = Ask::PillKeep { label, text };
            fx.call("session.getMessages", self.of(json!({})), ask);
        }
    }

    /// The conversation is known: it is kept, and the pill takes its place.
    pub(super) fn keep_pill(&mut self, r: &Value, label: String, text: &str, fx: &mut Fx) {
        let events: Vec<Value> = r
            .list("events")
            .iter()
            .filter(|e| lasts(e.text("type")) && e.at("data").text("parentToolCallId").is_empty())
            .cloned()
            .map(with_bytes)
            .collect();
        let whole = json!(events).to_string();
        // The same conversation gives the same id.
        let id = format!("{:06x}", crc(whole.as_bytes()) & 0x00ff_ffff);
        let path = self.pill_path(&id, "md");
        let wrote = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(self.pill_path(&id, "json"), &whole))
            .and_then(|()| std::fs::write(&path, readable(&events)));
        if let Err(e) = wrote {
            self.compacting = false;
            return fx.error(format!(
                "The conversation stays as it is, since {} can't be written: {e}",
                path.display()
            ));
        }
        let label = if label.is_empty() {
            first_line(text, 60)
        } else {
            label
        };
        let label = label.replace(['|', '{', '}'], " ");
        let text = text.trim();
        let line = format!(
            "{{{{compacted:{id}|{label}}}}} (what was said before, in {})",
            path.display()
        );
        let before = self.context;
        self.items = vec![Item::User {
            text: format!("{line}\n\n{text}").trim().to_owned(),
        }];
        self.raw = None;
        self.placed = Some(Event::Pill {
            id,
            label,
            before,
            after: (line.len() + text.len()) as u64 / 4,
            text: text.to_owned(),
        });
        self.place(fx);
    }

    /// Puts back what the pill at the beginning holds, and what was said after it.
    pub(super) fn uncompact(&mut self, id: &str, fx: &mut Fx) {
        if self.busy || self.stage != Stage::None {
            return fx.note("The model is working; uncompact once it is done.");
        }
        if self.kept(id).is_none() {
            return fx.note("What this pill holds can't be read any more.");
        }
        let ask = Ask::PillBack { id: id.to_owned() };
        fx.call("session.getMessages", self.of(json!({})), ask);
    }

    fn kept(&self, id: &str) -> Option<Vec<Value>> {
        let known = id.len() == 6 && id.bytes().all(|b| b.is_ascii_hexdigit());
        let text = known.then(|| std::fs::read_to_string(self.pill_path(id, "json")).ok())??;
        serde_json::from_str(&text).ok()
    }

    pub(super) fn put_back(&mut self, r: &Value, id: &str, fx: &mut Fx) {
        let mark = format!("{{{{compacted:{id}|");
        let now: Vec<Value> = r
            .list("events")
            .iter()
            .filter(|e| lasts(e.text("type")))
            .cloned()
            .collect();
        let at = now
            .iter()
            .position(|e| e.at("data").text("content").starts_with(&mark));
        let (Some(at), Some(kept)) = (at, self.kept(id)) else {
            return fx.note("This pill isn't in the conversation any more.");
        };
        let mut all = now[..at].to_vec();
        all.extend(kept);
        all.extend_from_slice(&now[at + 1..]);
        self.items.clear();
        for e in &all {
            fold(&mut self.items, e.text("type"), e.at("data"));
        }
        self.raw = Some(records(&all));
        self.placed = Some(Event::PillGone { id: id.to_owned() });
        self.place(fx);
    }

    /// Shows what a pill holds.
    pub(super) fn read_pill(&mut self, id: &str, fx: &mut Fx) {
        let Some(kept) = self.kept(id) else {
            return fx.note("What this pill holds can't be read any more.");
        };
        let mut then = Fx::default();
        for e in &kept {
            super::events::show(e.text("type"), e.at("data"), &mut then);
        }
        fx.events.push(Event::PillRead {
            id: id.to_owned(),
            events: then.events,
        });
    }

    /// Between turns: empties the session's history, and puts the new context in.
    fn place(&mut self, fx: &mut Fx) {
        // Messages wait until it is there.
        self.compacting = true;
        self.stage = Stage::Placing;
        fx.call(
            "session.history.truncate",
            self.of(json!({"eventId": self.first})),
            Ask::SwapEmpty,
        );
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
