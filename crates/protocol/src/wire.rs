//! JSON-RPC 2.0, one object on each line, both ways.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use thiserror::Error;

use crate::{Event, Happened};

/// The generation of the methods and events. It changes when an older client would misread them.
pub const PROTOCOL: u64 = 3;

/// What the error of `session.open` begins with where `runtime.install` helps.
pub const NO_RUNTIME: &str = "The Copilot runtime isn't installed.";

/// Where the server of this cheaphand folder listens.
pub fn socket_path(home: &Path) -> PathBuf {
    home.join("server.sock")
}

/// A request that can't be done. `code` is JSON-RPC's: -32700 not JSON, -32601 no such method,
/// -32602 bad parameters, and 1 for everything else.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{message}")]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    pub const NOT_JSON: i64 = -32700;
    pub const NO_METHOD: i64 = -32601;
    pub const BAD_PARAMS: i64 = -32602;
    pub const FAILED: i64 = 1;
    /// Whoever would have to answer isn't there. A client says it to itself.
    pub const GONE: i64 = 2;
    /// Its user hasn't turned that on.
    pub const OFF: i64 = 3;

    pub fn failed(message: impl Into<String>) -> Self {
        Self {
            code: Self::FAILED,
            message: message.into(),
        }
    }

    pub fn bad(message: impl Into<String>) -> Self {
        Self {
            code: Self::BAD_PARAMS,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Reply {
        id: u64,
        result: Value,
    },
    Fault {
        id: u64,
        error: RpcError,
    },
    /// What happened in a session.
    Event {
        session: String,
        happened: Happened,
    },
    /// Something a newer program may know, such as an event of a later version.
    Other,
}

fn line(v: &Value) -> String {
    let mut s = v.to_string();
    s.push('\n');
    s
}

pub fn request_line(id: u64, method: &str, params: Value) -> String {
    line(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
}

pub fn reply_line(id: &Value, result: Value) -> String {
    reply_text(id, &result.to_string())
}

/// The same for a result that is JSON already.
pub fn reply_text(id: &Value, result: &str) -> String {
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{result}}}\n")
}

pub fn fault_line(id: &Value, e: &RpcError) -> String {
    line(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": e.code, "message": e.message}}))
}

#[derive(Serialize)]
struct EventLine<'a> {
    jsonrpc: &'a str,
    method: &'a str,
    params: EventParams<'a>,
}

#[derive(Serialize)]
struct EventParams<'a> {
    session: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<&'a str>,
    #[serde(flatten)]
    event: &'a Event,
}

/// Events are nearly all there is on a wire, so they are written and read without a tree of values
/// between.
pub fn event_line(session: &str, h: &Happened) -> String {
    let all = EventLine {
        jsonrpc: "2.0",
        method: "event",
        params: EventParams {
            session,
            agent: h.agent.as_deref(),
            event: &h.event,
        },
    };
    let mut s = serde_json::to_string(&all).unwrap_or_default();
    s.push('\n');
    s
}

/// What every line has at its top.
#[derive(Deserialize)]
struct Top<'a> {
    #[serde(borrow)]
    method: Option<&'a RawValue>,
    #[serde(borrow)]
    params: Option<&'a RawValue>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Whose {
    session: String,
}

/// The event that a line is, if it is one.
fn read_event(text: &str) -> Option<Frame> {
    let top: Top = serde_json::from_str(text).ok()?;
    if top.method?.get() != "\"event\"" {
        return None;
    }
    let params = top.params?.get();
    let Whose { session } = serde_json::from_str(params).ok()?;
    let happened = Happened::from_json(params);
    Some(happened.map_or(Frame::Other, |happened| Frame::Event { session, happened }))
}

/// Reads one line from either side.
pub fn read_frame(text: &str) -> Result<Frame, RpcError> {
    if let Some(e) = read_event(text) {
        return Ok(e);
    }
    let mut v: Value = serde_json::from_str(text).map_err(|e| RpcError {
        code: RpcError::NOT_JSON,
        message: format!("This line isn't JSON: {e}."),
    })?;
    let method = v
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if method == "event" {
        return Ok(Frame::Other);
    }
    if !method.is_empty() {
        return Ok(Frame::Request {
            id: v["id"].take(),
            method,
            params: v["params"].take(),
        });
    }
    let id = v.get("id").and_then(Value::as_u64).unwrap_or_default();
    if let Some(e) = v.get("error") {
        let code = e
            .get("code")
            .and_then(Value::as_i64)
            .unwrap_or(RpcError::FAILED);
        let message = e
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        return Ok(Frame::Fault {
            id,
            error: RpcError { code, message },
        });
    }
    if v.get("result").is_some() {
        return Ok(Frame::Reply {
            id,
            result: v["result"].take(),
        });
    }
    Err(RpcError {
        code: -32600,
        message: "This isn't a JSON-RPC request.".to_owned(),
    })
}

/// Bytes on their way in, handed out line by line.
#[derive(Debug, Default)]
pub struct Lines {
    held: Vec<u8>,
    /// How much of `held` is known to have no line end.
    searched: usize,
}

impl Lines {
    pub fn feed(&mut self, bytes: &[u8]) {
        self.held.extend_from_slice(bytes);
    }

    /// How much is held that isn't a whole line yet, once [`Lines::take`] has nothing more.
    pub fn len(&self) -> usize {
        self.held.len()
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// What isn't a whole line yet.
    pub fn into_rest(self) -> Vec<u8> {
        self.held
    }

    /// Every whole line there is.
    pub fn take(&mut self) -> Vec<String> {
        let Some(last) = self.held[self.searched..].iter().rposition(|b| *b == b'\n') else {
            self.searched = self.held.len();
            return Vec::new();
        };
        let rest = self.held.split_off(self.searched + last + 1);
        let whole = std::mem::replace(&mut self.held, rest);
        self.searched = self.held.len();
        String::from_utf8_lossy(&whole)
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_owned)
            .collect()
    }
}
