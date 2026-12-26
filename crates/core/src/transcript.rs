//! The conversation as the model sees it, kept beside the runtime's own copy so that the model can
//! edit it: folded from session events, written as one JSON item per line, read back, checked and
//! turned into the events that the runtime imports.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use base64::prelude::{BASE64_STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::config::write_whole;
use crate::json::Json;
use crate::picture::{MOST_SENT, read_picture};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum Item {
    /// `files` are its pictures, as the runtime has them.
    User {
        text: String,
        files: Vec<Value>,
    },
    Assistant {
        text: String,
        calls: Vec<ToolCall>,
    },
    Tool {
        call: String,
        text: String,
    },
}

/// The file with the conversation as it was written: how long it is, and what tells it from others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Written(usize, [u8; 32]);

impl Written {
    fn of(text: &str) -> Self {
        Self(text.len(), Sha256::digest(text).into())
    }

    pub fn is(&self, text: &str) -> bool {
        self.0 == text.len() && *self == Self::of(text)
    }

    pub fn len(&self) -> usize {
        self.0
    }

    /// Makes `text` what the file at `path` holds, which `was` before. Where it only grew, no more
    /// than that is written.
    pub fn anew(path: &Path, text: &str, was: Option<Self>) -> io::Result<Self> {
        let grew = was.filter(|w| {
            let there = fs::metadata(path).is_ok_and(|m| m.len() == w.0 as u64);
            there && text.get(..w.0).is_some_and(|t| w.is(t))
        });
        if let Some(Self(had, _)) = grew {
            let mut file = File::options().append(true).open(path)?;
            file.write_all(&text.as_bytes()[had..])?;
        } else {
            path.parent().map_or(Ok(()), fs::create_dir_all)?;
            write_whole(path, text)?;
        }
        Ok(Self::of(text))
    }
}

/// The edited conversation can't be used. The text is for the model.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum BadTranscript {
    #[error("line {0} isn't valid JSON ({1})")]
    Json(usize, String),
    #[error("line {0} has a tool call without an id or a name")]
    Call(usize),
    #[error("line {0} has the role {1:?}; it has to be user, assistant or tool")]
    Role(usize, String),
    #[error("it has no user message left, so there would be no task")]
    NoTask,
}

/// Folds one session event into `items`; anything that isn't part of the conversation is ignored.
pub(crate) fn fold(items: &mut Vec<Item>, kind: &str, data: &Value) {
    let first = |a: &str, b: &str| {
        if a.is_empty() {
            b.to_owned()
        } else {
            a.to_owned()
        }
    };
    match kind {
        "user.message" => items.push(Item::User {
            text: first(data.text("content"), data.text("transformedContent")),
            files: data.list("attachments").to_vec(),
        }),
        "assistant.message" => {
            let call = |r: &Value| ToolCall {
                id: r.text("toolCallId").to_owned(),
                name: r.text("name").to_owned(),
                arguments: r.at("arguments").clone(),
            };
            let calls: Vec<_> = data.list("toolRequests").iter().map(call).collect();
            let text = data.text("content").to_owned();
            if !text.is_empty() || !calls.is_empty() {
                items.push(Item::Assistant { text, calls });
            }
        }
        "tool.execution_complete" => {
            let text = first(
                data.at("result").text("content"),
                data.at("error").text("message"),
            );
            items.push(Item::Tool {
                call: data.text("toolCallId").to_owned(),
                text,
            });
        }
        "session.compaction_complete"
            if data.flag("success") && !data.text("summaryContent").is_empty() =>
        {
            items.clear();
            items.push(Item::User {
                text: format!("{SUMMARY}\n\n{}", data.text("summaryContent")),
                files: Vec::new(),
            });
        }
        _ => {}
    }
}

pub(crate) fn encode(items: &[Item]) -> String {
    let mut out = String::new();
    for it in items {
        let line = match it {
            Item::User { text, .. } => json!({"role": "user", "content": text}),
            Item::Tool { call, text } => {
                json!({"role": "tool", "tool_call_id": call, "content": text})
            }
            Item::Assistant { text, calls } if calls.is_empty() => {
                json!({"role": "assistant", "content": text})
            }
            Item::Assistant { text, calls } => {
                let list: Vec<_> = calls
                    .iter()
                    .map(|c| json!({"id": c.id, "name": c.name, "arguments": c.arguments}))
                    .collect();
                json!({"role": "assistant", "content": text, "tool_calls": list})
            }
        };
        out.push_str(&line.to_string());
        out.push('\n');
    }
    out
}

pub(crate) fn decode(text: &str) -> Result<Vec<Item>, BadTranscript> {
    let mut out = Vec::new();
    for (n, line) in text
        .lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l))
        .filter(|(_, l)| !l.trim().is_empty())
    {
        let v: Value =
            serde_json::from_str(line).map_err(|e| BadTranscript::Json(n, e.to_string()))?;
        let text = v.text("content").replace('\0', "\u{FFFD}");
        out.push(match v.text("role") {
            "user" => Item::User {
                text,
                files: Vec::new(),
            },
            "tool" => Item::Tool {
                call: v.text("tool_call_id").to_owned(),
                text,
            },
            "assistant" => {
                let call = |c: &Value| {
                    let (id, name) = (c.text("id").to_owned(), c.text("name").to_owned());
                    if id.is_empty() || name.is_empty() {
                        return Err(BadTranscript::Call(n));
                    }
                    Ok(ToolCall {
                        id,
                        name,
                        arguments: c.at("arguments").clone(),
                    })
                };
                Item::Assistant {
                    text,
                    calls: v
                        .list("tool_calls")
                        .iter()
                        .map(call)
                        .collect::<Result<_, _>>()?,
                }
            }
            role => return Err(BadTranscript::Role(n, role.to_owned())),
        });
    }
    Ok(out)
}

/// Makes an edited conversation one that a model accepts: every tool call is followed by its
/// result, taken from the edit, or else from `results`; results without a call go; and it ends on
/// something to answer. An edit that leaves no user message is refused.
pub(crate) fn mend(edited: &[Item], results: &[Item]) -> Result<Vec<Item>, BadTranscript> {
    let mut out = Vec::new();
    for it in edited {
        match it {
            Item::User { text, .. } if !text.trim().is_empty() => out.push(it.clone()),
            Item::Assistant { text, calls } if !(text.is_empty() && calls.is_empty()) => {
                out.push(it.clone());
                for c in calls {
                    let text = result_of(edited, &c.id)
                        .or_else(|| result_of(results, &c.id))
                        .unwrap_or("[removed]");
                    out.push(Item::Tool {
                        call: c.id.clone(),
                        text: text.to_owned(),
                    });
                }
            }
            _ => {}
        }
    }
    if !out.iter().any(|it| matches!(it, Item::User { .. })) {
        return Err(BadTranscript::NoTask);
    }
    if let Some(Item::Assistant { .. }) = out.last() {
        out.push(Item::User {
            text: "Your context now holds your edited version. Go on.".to_owned(),
            files: Vec::new(),
        });
    }
    Ok(out)
}

fn result_of<'a>(items: &'a [Item], call: &str) -> Option<&'a str> {
    items.iter().find_map(|it| match it {
        Item::Tool { call: c, text } if c == call => Some(text.as_str()),
        _ => None,
    })
}

/// What a user's messages had with them goes along with those that an edit kept.
pub(crate) fn with_files(edited: &mut [Item], was: &[Item]) {
    let mut had: Vec<_> = was
        .iter()
        .filter_map(|it| match it {
            Item::User { text, files } if !files.is_empty() => Some((text, files)),
            _ => None,
        })
        .collect();
    for it in edited {
        if let Item::User { text, files } = it
            && let Some(at) = had.iter().position(|h| h.0 == text)
        {
            files.clone_from(had.remove(at).1);
        }
    }
}

/// Pictures with their bytes, since the runtime takes no others back, and a file may be another by
/// now. What else was attached goes.
pub(crate) fn pictures(files: &[Value]) -> Vec<Value> {
    let blob = |a: &Value| {
        if a.text("type") == "blob" {
            return Some(
                json!({"type": "blob", "data": a.text("data"), "mimeType": a.text("mimeType"), "displayName": a.text("displayName")}),
            );
        }
        let path = a.text("path");
        // It may be another file by now.
        let (bytes, kind) = read_picture(Path::new(path), MOST_SENT).ok()?;
        let name = path.rsplit('/').next().unwrap_or_default();
        Some(
            json!({"type": "blob", "data": BASE64_STANDARD.encode(bytes), "mimeType": kind, "displayName": name}),
        )
    };
    files.iter().filter_map(blob).collect()
}

/// How a summary begins, which stands as a message of the user's.
pub(crate) const SUMMARY: &str = "Summary of the conversation so far:";

/// The records that `session.history.importConversation` takes.
pub(crate) fn import_events(items: &[Item]) -> Vec<Value> {
    let record = |kind: &str, data: Value| json!({"type": kind, "data": data});
    // Providers refuse every request with a call that has anything else.
    let object = |a: &Value| match a {
        Value::Object(_) => a.clone(),
        Value::Null => json!({}),
        a => json!({"input": a}),
    };
    let mut out = Vec::new();
    for (n, it) in items.iter().enumerate() {
        match it {
            Item::User { text, files } => out.push(record(
                "user.message",
                json!({"content": text, "attachments": pictures(files)}),
            )),
            Item::Assistant { text, calls } => {
                let reqs: Vec<_> = calls
                    .iter()
                    .map(|c| json!({"toolCallId": c.id, "name": c.name, "arguments": object(&c.arguments)}))
                    .collect();
                out.push(record("assistant.message", json!({"messageId": format!("cheaphand-{}", n + 1), "content": text, "toolRequests": reqs})));
                for c in calls {
                    out.push(record(
                        "tool.execution_start",
                        json!({"toolCallId": c.id, "toolName": c.name, "arguments": object(&c.arguments)}),
                    ));
                }
            }
            Item::Tool { call, text } => {
                out.push(record(
                    "tool.execution_complete",
                    json!({"toolCallId": call, "success": true, "result": {"content": text}}),
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(id: &str) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: "bash".into(),
            arguments: json!({"command": "ls"}),
        }
    }

    fn user(t: &str) -> Item {
        Item::User {
            text: t.into(),
            files: Vec::new(),
        }
    }

    fn tool(c: &str, t: &str) -> Item {
        Item::Tool {
            call: c.into(),
            text: t.into(),
        }
    }

    #[test]
    fn an_edit_holds_nothing_that_a_provider_refuses() {
        let line = |a: Value| {
            let c = json!([{"id": "c", "name": "bash", "arguments": a}]);
            json!({"role": "assistant", "content": "a\0b", "tool_calls": c}).to_string()
        };
        for (given, want) in [
            (json!("ls"), json!({"input": "ls"})),
            (Value::Null, json!({})),
            (json!({"command": "ls"}), json!({"command": "ls"})),
        ] {
            let all = import_events(&decode(&line(given)).unwrap());
            let said = all[0].at("data");
            assert_eq!(said.text("content"), "a\u{FFFD}b");
            assert_eq!(said.list("toolRequests")[0].at("arguments"), &want);
            assert_eq!(all[1].at("data").at("arguments"), &want);
        }
    }

    #[test]
    fn what_is_written_is_read_back() {
        let items = vec![
            user("hi"),
            Item::Assistant {
                text: "a\nb".into(),
                calls: vec![call("1")],
            },
            tool("1", "out"),
        ];
        assert_eq!(decode(&encode(&items)), Ok(items));
    }

    #[test]
    fn events_become_the_conversation() {
        let mut items = Vec::new();
        fold(&mut items, "user.message", &json!({"content": "hi"}));
        fold(
            &mut items,
            "assistant.message",
            &json!({"content": "", "toolRequests": [{"toolCallId": "1", "name": "bash", "arguments": {"command": "ls"}}]}),
        );
        fold(
            &mut items,
            "tool.execution_complete",
            &json!({"toolCallId": "1", "result": {"content": "out"}}),
        );
        fold(&mut items, "session.idle", &json!({}));
        assert_eq!(
            items,
            [
                user("hi"),
                Item::Assistant {
                    text: String::new(),
                    calls: vec![call("1")]
                },
                tool("1", "out")
            ]
        );
        fold(
            &mut items,
            "session.compaction_complete",
            &json!({"success": true, "summaryContent": "S"}),
        );
        assert_eq!(items, [user("Summary of the conversation so far:\n\nS")]);
    }

    #[test]
    fn every_call_gets_its_result_and_no_result_is_left_alone() {
        let edited = [
            user("t"),
            Item::Assistant {
                text: String::new(),
                calls: vec![call("1"), call("2"), call("3")],
            },
            tool("1", "mine"),
            tool("9", "stray"),
        ];
        let got = mend(&edited, &[tool("1", "old"), tool("2", "kept")]).unwrap();
        assert_eq!(
            got[2..],
            [tool("1", "mine"), tool("2", "kept"), tool("3", "[removed]")]
        );
    }

    #[test]
    fn it_ends_on_something_to_answer() {
        let got = mend(
            &[
                user("t"),
                Item::Assistant {
                    text: "done".into(),
                    calls: vec![],
                },
            ],
            &[],
        )
        .unwrap();
        assert!(matches!(got.last(), Some(Item::User { .. })));
        assert_eq!(mend(&[tool("1", "x")], &[]), Err(BadTranscript::NoTask));
    }

    #[test]
    fn a_broken_edit_says_which_line() {
        assert!(
            decode("{\"role\":\"user\"}\nnope")
                .unwrap_err()
                .to_string()
                .starts_with("line 2 isn't valid JSON")
        );
        assert_eq!(
            decode("{\"role\":\"wizard\"}"),
            Err(BadTranscript::Role(1, "wizard".into()))
        );
        assert_eq!(
            decode(r#"{"role":"assistant","tool_calls":[{"id":""}]}"#),
            Err(BadTranscript::Call(1))
        );
    }
}
