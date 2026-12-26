//! Just enough of the OpenAI chat completions API.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

/// One reply of the model.
#[derive(Debug, Clone, Default)]
pub struct Say {
    text: String,
    calls: Vec<(String, Value)>,
    /// How its calls are named, if not each by another name.
    named: Option<String>,
    /// An HTTP status to fail with; the text is the message.
    status: u16,
    /// Tokens it claims to have read.
    tokens: u64,
    /// How many of them it had in its cache.
    cached: u64,
    /// Thousandths of an AI credit that it says it cost, as Copilot's do.
    cost: Option<u64>,
    after: Duration,
    /// The time between its words.
    pace: Duration,
    /// How many letters of a call's arguments come at once; all of them for 0.
    letters: usize,
    /// The connection breaks after so many pieces.
    cut: Option<usize>,
}

pub fn says(text: &str) -> Say {
    Say {
        text: text.to_owned(),
        tokens: 100,
        ..Say::default()
    }
}

pub fn call(tool: &str, args: Value) -> Say {
    says("").and(tool, args)
}

/// A call of an MCP server's tool, by the one tool that there is for those.
pub fn of_server(server: &str, tool: &str, args: Value) -> Say {
    call("mcp", json!({"server": server, "tool": tool, "args": args}))
}

pub fn bash(command: &str) -> Say {
    call("bash", json!({"command": command}))
}

impl Say {
    /// Calls a tool as well.
    pub fn and(mut self, tool: &str, args: Value) -> Self {
        self.calls.push((tool.to_owned(), args));
        self
    }

    pub fn fails(status: u16, message: &str) -> Self {
        Self {
            status,
            ..says(message)
        }
    }

    pub fn tokens(self, tokens: u64) -> Self {
        Self { tokens, ..self }
    }

    /// Some models name their calls in every conversation alike.
    pub fn named(self, name: &str) -> Self {
        Self {
            named: Some(name.to_owned()),
            ..self
        }
    }

    pub fn cached(self, cached: u64) -> Self {
        Self { cached, ..self }
    }

    /// Says what it cost, in thousandths of an AI credit.
    pub fn costs(self, milli: u64) -> Self {
        Self {
            cost: Some(milli),
            ..self
        }
    }

    pub fn after(self, wait: Duration) -> Self {
        Self {
            after: wait,
            ..self
        }
    }

    pub fn paced(self, pace: Duration) -> Self {
        Self { pace, ..self }
    }

    /// Its calls come in piece by piece, so many letters at a time.
    pub fn in_pieces(self, letters: usize) -> Self {
        Self { letters, ..self }
    }

    /// The connection breaks after so many of its words.
    pub fn cut_after(self, words: usize) -> Self {
        Self {
            // The headers and the first piece have none.
            cut: Some(words + 2),
            ..self
        }
    }

    /// Calls a tool with what isn't JSON.
    pub fn garbled(self, tool: &str) -> Self {
        self.and(tool, Value::Null)
    }

    fn response(&self, n: usize) -> String {
        if self.status != 0 {
            let body = json!({"error": {"message": self.text, "type": "error"}}).to_string();
            return format!(
                "HTTP/1.1 {} Failed\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                self.status,
                body.len()
            );
        }
        let id = format!("c{n}");
        let chunk = |delta: Value, finish: Value| {
            let v = json!({"id": id, "object": "chat.completion.chunk", "created": 1, "model": "scripted",
                "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]});
            format!("data: {v}\n\n")
        };
        let mut out =
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
                .to_owned();
        out += &chunk(json!({"role": "assistant", "content": ""}), Value::Null);
        for w in self.text.split_inclusive(' ') {
            out += &chunk(json!({"content": w}), Value::Null);
        }
        for (i, (tool, args)) in self.calls.iter().enumerate() {
            let args = if args.is_null() {
                "{\"command\": \"ls".to_owned()
            } else {
                args.to_string()
            };
            let args: Vec<char> = args.chars().collect();
            let letters = if self.letters == 0 {
                args.len()
            } else {
                self.letters
            };
            let name = self.named.clone().unwrap_or_else(|| format!("call_{n}"));
            for (at, piece) in args.chunks(letters.max(1)).enumerate() {
                let piece: String = piece.iter().collect();
                let call = if at == 0 {
                    json!({"index": i, "id": format!("{name}_{i}"), "type": "function", "function": {"name": tool, "arguments": piece}})
                } else {
                    json!({"index": i, "function": {"arguments": piece}})
                };
                out += &chunk(json!({"tool_calls": [call]}), Value::Null);
            }
        }
        out += &chunk(
            json!({}),
            json!(if self.calls.is_empty() {
                "stop"
            } else {
                "tool_calls"
            }),
        );
        let usage = json!({"prompt_tokens": self.tokens, "completion_tokens": 10, "total_tokens": self.tokens + 10, "prompt_tokens_details": {"cached_tokens": self.cached}});
        let mut last = json!({"id": id, "object": "chat.completion.chunk", "created": 1, "model": "scripted", "choices": [], "usage": usage});
        if let Some(milli) = self.cost {
            last["copilot_usage"] = json!({"total_nano_aiu": milli * 1_000_000});
        }
        out + &format!("data: {last}\n\ndata: [DONE]\n\n")
    }
}

type Answers = Box<dyn Fn(&Value) -> Say + Send>;
type Fits = Box<dyn Fn(&str) -> bool + Send>;

/// What the model says: replies in turn, and others for requests of a kind.
#[derive(Default)]
pub struct Script {
    by: Option<Answers>,
    kinds: Vec<(Fits, VecDeque<Say>)>,
    rest: VecDeque<Say>,
}

impl Script {
    pub fn new(rest: impl IntoIterator<Item = Say>) -> Self {
        Self {
            rest: rest.into_iter().collect(),
            ..Self::default()
        }
    }

    /// What is said to a request follows from that alone, so many sessions can ask at once.
    pub fn by(says: impl Fn(&Value) -> Say + Send + 'static) -> Self {
        Self {
            by: Some(Box::new(says)),
            ..Self::default()
        }
    }

    /// Replies for requests that hold `text` somewhere. The last one is said again and again.
    pub fn when(mut self, text: &str, replies: impl IntoIterator<Item = Say>) -> Self {
        let text = text.to_owned();
        self.kinds.push((
            Box::new(move |r| r.contains(&text)),
            replies.into_iter().collect(),
        ));
        self
    }

    fn next(&mut self, request: &str) -> Say {
        if let Some(by) = &self.by {
            return by(&serde_json::from_str(request).unwrap_or_default());
        }
        if let Some((_, list)) = self.kinds.iter_mut().find(|(fits, _)| fits(request)) {
            let last = list.len() < 2;
            let say = if last {
                list.front().cloned()
            } else {
                list.pop_front()
            };
            return say.unwrap_or_else(|| says("(nothing)"));
        }
        self.rest
            .pop_front()
            .unwrap_or_else(|| says("(the script is over)"))
    }
}

/// The model at work on a port of its own.
pub struct Model {
    pub url: String,
    asked: Arc<Mutex<Vec<Value>>>,
    server: JoinHandle<()>,
}

fn whole<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Model {
    /// # Panics
    /// Where this machine has no port to give.
    pub async fn start(script: Script) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let url = format!("http://{}/v1", listener.local_addr().expect("its address"));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (script, log) = (Arc::new(Mutex::new(script)), asked.clone());
        let server = tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                tokio::spawn(answer(s, script.clone(), log.clone()));
            }
        });
        Self { url, asked, server }
    }

    /// Nobody answers at its address any more.
    pub fn leave(&self) {
        self.server.abort();
    }

    /// Every request so far.
    pub fn asked(&self) -> Vec<Value> {
        whole(&self.asked).clone()
    }

    /// The text of the last message with this role in request `n`, or in the last one.
    pub fn last(&self, role: &str, n: Option<usize>) -> String {
        let asked = whole(&self.asked);
        let Some(r) = n.or(asked.len().checked_sub(1)).and_then(|n| asked.get(n)) else {
            return String::new();
        };
        let mut messages = r["messages"].as_array().into_iter().flatten();
        messages
            .rfind(|m| m["role"] == role)
            .map(|m| {
                m["content"]
                    .as_str()
                    .map_or_else(|| m["content"].to_string(), str::to_owned)
            })
            .unwrap_or_default()
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn answer(
    mut s: TcpStream,
    script: Arc<Mutex<Script>>,
    log: Arc<Mutex<Vec<Value>>>,
) -> Option<()> {
    let mut got = Vec::new();
    let body = loop {
        if s.read_buf(&mut got).await.ok()? == 0 {
            return None;
        }
        let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&got[..end]).to_ascii_lowercase();
        let need: usize = head
            .lines()
            .find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok())
            .unwrap_or(0);
        if let Some(b) = got.get(end + 4..end + 4 + need) {
            break String::from_utf8_lossy(b).into_owned();
        }
    };
    let n = {
        let mut l = whole(&log);
        l.push(serde_json::from_str(&body).unwrap_or_default());
        l.len()
    };
    let mut say = whole(&script).next(&body);
    // The session that the request names last, which no script can know.
    let last = body.rsplit("Started the session ").next();
    let last = last
        .and_then(|l| l.split(['(', ')']).nth(1))
        .unwrap_or_default();
    for (_, args) in &mut say.calls {
        if args["session"] == "$SESSION" {
            args["session"] = last.into();
        }
        // The same for the file with what was said in the session that a chat is beside.
        if let Some(c) = args["command"].as_str().filter(|c| c.contains("$SAID")) {
            let words = body.split([' ', ',', '"', '\\']);
            let said = words.into_iter().find(|w| w.ends_with("/said.md"));
            args["command"] = c.replace("$SAID", said.unwrap_or_default()).into();
        }
        // The file of the skill that somebody is told to use.
        for key in ["command", "path"] {
            if let Some(c) = args[key].as_str().filter(|c| c.contains("$SKILL")) {
                let file = body.split(['(', ')']).rfind(|w| w.ends_with("/SKILL.md"));
                args[key] = c.replace("$SKILL", file.unwrap_or_default()).into();
            }
        }
        // And for a file with a long text that was pasted.
        if let Some(c) = args["command"].as_str().filter(|c| c.contains("$PASTE")) {
            let mut words = body.split(['"', '\\']);
            let file = words.rfind(|w| w.contains("/pastes/") && w.ends_with(".txt"));
            args["command"] = c.replace("$PASTE", file.unwrap_or_default()).into();
        }
    }
    tokio::time::sleep(say.after).await;
    let response = say.response(n);
    if let Some(n) = say.cut {
        for part in response.split_inclusive("\n\n").take(n) {
            s.write_all(part.as_bytes()).await.ok()?;
            tokio::time::sleep(say.pace).await;
        }
        // What was sent is there before the end is.
        tokio::time::sleep(Duration::from_millis(100)).await;
        return s.set_zero_linger().ok();
    }
    if say.pace.is_zero() {
        s.write_all(response.as_bytes()).await.ok()?;
    } else {
        for part in response.split_inclusive("\n\n") {
            s.write_all(part.as_bytes()).await.ok()?;
            tokio::time::sleep(say.pace).await;
        }
    }
    s.shutdown().await.ok()
}
