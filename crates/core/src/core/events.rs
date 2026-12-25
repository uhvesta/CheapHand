//! What the runtime says happens in the session.

use cheaphand_protocol::{Event, McpServer, Point};
use serde_json::Value;

use super::swap::Stage;
use super::{Core, Fx, said};
use crate::json::Json;
use crate::text::first_line;
use crate::transcript::fold;

/// The name that a provider of the user's own is given in the runtime.
pub(crate) const PROVIDER_NAME: &str = "byok";

/// `byok/gpt-x` is `gpt-x` to the user.
pub(super) fn plain_model(id: &str) -> String {
    id.strip_prefix(PROVIDER_NAME)
        .and_then(|m| m.strip_prefix('/'))
        .unwrap_or(id)
        .to_owned()
}

/// Which file a tool is given, and which part of it.
fn of_file(args: &Value) -> String {
    let path = args.text("path");
    match (args.num("offset"), args.num("limit")) {
        (0, 0) => path.to_owned(),
        (from, 0) => format!("{path}, from line {from}"),
        (from, n) => format!("{path}, lines {} to {}", from.max(1), from.max(1) + n - 1),
    }
}

fn tool_start(data: &Value) -> Event {
    let tool = data.text("toolName");
    let args = data.at("arguments");
    let shown = match tool {
        "bash" if !args.text("command").is_empty() => args.text("command").to_owned(),
        "agent" if !args.text("agent").is_empty() => {
            format!("{}: {}", args.text("agent"), args.text("task"))
        }
        "agent" if !args.text("task").is_empty() => args.text("task").to_owned(),
        "ask" => args.text("question").to_owned(),
        "read" | "edit" | "write" if !args.text("path").is_empty() => of_file(args),
        _ if args.is_null() => String::new(),
        _ => args.to_string(),
    };
    Event::ToolStart {
        id: data.text("toolCallId").to_owned(),
        tool: tool.to_owned(),
        args: shown,
    }
}

fn tool_end(data: &Value) -> Event {
    let result = data.at("result").text("content");
    let output = if result.is_empty() {
        data.at("error").text("message")
    } else {
        result
    };
    Event::ToolEnd {
        id: data.text("toolCallId").to_owned(),
        ok: data.flag("success"),
        output: output.to_owned(),
        ms: 0,
    }
}

/// What went wrong with the model, and what the user can do about it. `own` says that the model
/// comes from a provider in the settings and not from Copilot.
pub(super) fn explain(data: &Value, own: bool) -> String {
    let (kind, code, status) = (
        data.text("errorType"),
        data.text("errorCode"),
        data.num("statusCode"),
    );
    // The runtime's own advice names settings that cheaphand doesn't have.
    let kept: Vec<_> = data
        .text("message")
        .lines()
        .filter(|l| !l.trim_start().starts_with("Check "))
        .collect();
    let text = Some(kept.join("\n").trim().to_owned())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "The model failed.".to_owned());
    let hint = if kind == "authentication"
        || status == 401
        || code == "no_account"
        || data.text("remediation") == "sign_in"
    {
        if own {
            "Check the key in the environment variable that \"api_key_env\" of your provider names."
        } else {
            "Sign in with /login."
        }
    } else if kind == "quota" || status == 402 {
        "Pick another model with /model, or look at your Copilot plan's allowance."
    } else if kind == "rate_limit" || status == 429 {
        "Send the message again in a while, or pick another model with /model."
    } else if status == 404 || code.contains("model") {
        "Pick another model with /model."
    } else if status == 0 && (kind == "connection" || kind == "network" || text.contains("onnect"))
    {
        "Check the network, then send the message again."
    } else if code == "request_too_large" {
        "Make room with /compact, or go back with /rewind."
    } else {
        return text;
    };
    format!("{text}\n{hint}")
}

pub(super) fn mcp_server(s: &Value) -> McpServer {
    let name = if s.text("name").is_empty() {
        s.text("serverName")
    } else {
        s.text("name")
    };
    McpServer {
        name: name.to_owned(),
        status: s.text("status").to_owned(),
        error: s.text("error").to_owned(),
        tools: Vec::new(),
    }
}

impl Core {
    /// Tells of a server that isn't there, once and not each time it is said.
    pub(super) fn mcp_note(&mut self, s: &Value, fx: &mut Fx) {
        let McpServer {
            name,
            status,
            error,
            ..
        } = mcp_server(s);
        let text = match status.as_str() {
            "failed" if error.is_empty() => format!("The MCP server {name} failed to start."),
            "failed" => format!("The MCP server {name} failed: {error}"),
            "needs-auth" => format!("The MCP server {name} needs a sign-in: /mcp login {name}"),
            "connected" => return drop(self.servers.remove(&name)),
            _ => return,
        };
        if self.servers.insert(name, text.clone()).as_ref() != Some(&text) {
            fx.note(text);
        }
    }

    /// Takes an event into the conversation. Answers `false` for one that is in it already.
    pub(super) fn known(&mut self, kind: &str, id: &str, data: &Value) -> bool {
        let lasts = matches!(
            kind,
            "user.message"
                | "assistant.message"
                | "tool.execution_start"
                | "tool.execution_complete"
                | "session.compaction_complete"
        );
        if lasts && !id.is_empty() && !self.seen.insert(id.to_owned()) {
            return false;
        }
        if kind == "user.message" {
            if self.first.is_empty() {
                self.first = id.to_owned();
            }
            let text = said(data.text("content"));
            if !text.is_empty() {
                self.points.push(Point {
                    id: id.to_owned(),
                    text,
                    files: Vec::new(),
                });
            }
        }
        true
    }

    /// Shows the files that the turn before the message `id` changed, when that message began a turn.
    pub(super) fn show_due(&mut self, id: &str, fx: &mut Fx) {
        if !id.is_empty() && !self.known_files.contains_key(id) {
            return;
        }
        let turn = std::mem::replace(&mut self.due, id.to_owned());
        if let Some(files) = self.known_files.get(&turn).filter(|f| !f.is_empty()) {
            fx.events.push(Event::Changed {
                turn,
                files: files.clone(),
            });
        }
    }

    /// One event of a resumed session: into the conversation, and shown.
    pub(super) fn replay(&mut self, e: &Value, fx: &mut Fx) {
        let (kind, id, data) = (e.text("type"), e.text("id"), e.at("data"));
        if !data.text("parentToolCallId").is_empty() || !self.known(kind, id, data) {
            return;
        }
        fold(&mut self.items, kind, data);
        match kind {
            "user.message" => {
                self.show_due(id, fx);
                if let Some(pill) = self.pill_event(e) {
                    return fx.events.push(pill);
                }
                let text = said(data.text("content"));
                if let Some((title, text)) = crate::between::read_from_other(&text) {
                    fx.events.push(Event::Told {
                        from: String::new(),
                        title: title.to_owned(),
                        text: text.to_owned(),
                    });
                } else if !text.is_empty() {
                    fx.events.push(Event::User { text });
                }
            }
            "session.compaction_complete" if data.flag("success") => {
                fx.events.push(Event::Compacted {
                    before: data.num("preCompactionTokens"),
                    after: data.num("postCompactionTokens"),
                    summary: data.text("summaryContent").to_owned(),
                })
            }
            "session.title_changed"
                if !self.named && !crate::between::is_from_other(data.text("title")) =>
            {
                self.title = first_line(&said(data.text("title")), 80)
            }
            _ => show(kind, data, fx),
        }
    }

    pub fn event(&mut self, kind: &str, id: &str, data: &Value, now: u64, fx: &mut Fx) {
        // While another context goes in, the session replays itself; only its milestones matter.
        if self.stage != Stage::None {
            match kind {
                "session.idle" if self.stage == Stage::Aborting => self.swap_stopped(fx),
                "session.compaction_complete" if self.stage == Stage::Squeezing => {
                    self.compaction(data, now, fx)
                }
                "session.error" if self.stage != Stage::Aborting => {
                    fx.error(explain(data, self.opts.own_provider))
                }
                _ => {}
            }
            return;
        }
        if !data.text("parentToolCallId").is_empty() || !self.known(kind, id, data) {
            return;
        }
        // The summary is folded in where it is dealt with.
        if kind != "session.compaction_complete" {
            fold(&mut self.items, kind, data);
        }
        match kind {
            "assistant.turn_start" => {
                self.begin(now, fx);
                self.running = true;
                self.calls_made += 1;
            }
            "assistant.message_delta" => self.delta(data.text("deltaContent"), fx),
            "assistant.reasoning_delta" => fx.events.push(Event::Thinking {
                text: data.text("deltaContent").to_owned(),
            }),
            "assistant.message" => self.answered(data.text("content"), fx),
            "tool.execution_start" => {
                self.open_calls.push(data.text("toolCallId").to_owned());
                fx.events.push(tool_start(data));
            }
            "tool.execution_complete" => {
                let call = data.text("toolCallId");
                self.open_calls.retain(|c| c != call);
                if !self.ended.iter().any(|c| c == call) {
                    fx.events.push(tool_end(data));
                }
                self.begin_swap(fx);
            }
            "external_tool.requested" => self.run_tool(data, fx),
            "permission.requested" => self.ask_permission(data, fx),
            "permission.completed" => {
                let allowed = data.at("result").text("kind").starts_with("approved");
                self.settled(data.text("requestId"), allowed, fx);
            }
            "assistant.usage" => {
                self.spent.input += data.num("inputTokens");
                self.spent.output += data.num("outputTokens");
                self.spent.cached += data.num("cacheReadTokens");
                let nano = data.at("copilotUsage").at("totalNanoAiu").as_f64();
                self.spent.nano += nano.unwrap_or_default() as u64;
                self.mind_credits(fx);
                self.push_usage(fx);
            }
            "session.usage_info" => {
                self.context = data.num("currentTokens");
                self.limit = data.num("tokenLimit");
                self.push_usage(fx);
            }
            "session.idle" => self.turn_over(data.flag("aborted"), now, fx),
            "session.title_changed"
                if !self.named && !crate::between::is_from_other(data.text("title")) =>
            {
                self.title = first_line(&said(data.text("title")), 80);
                fx.events.push(Event::Title {
                    text: self.title.clone(),
                });
            }
            "session.error" => {
                self.failed = true;
                fx.error(explain(data, self.opts.own_provider));
            }
            "assistant.turn_retry" if !self.retried => {
                // Once a turn is enough: the runtime may try for a while.
                self.retried = true;
                let why = if data.text("reason") == "rate_limit" {
                    "The model is over its rate limit for now."
                } else {
                    "The model didn't answer."
                };
                fx.note(format!("{why} Trying again…"));
            }
            "session.warning" if !data.text("message").is_empty() => fx.note(data.text("message")),
            "session.model_change" => {
                let m = self.with_tier(plain_model(data.text("newModel")), data);
                // While a pick waits for its reply, the reply says it.
                if !m.is_empty() && m != self.model && self.model_asked == 0 {
                    self.model = m.clone();
                    self.effort = std::mem::take(&mut self.next_effort);
                    fx.events.push(Event::ModelChanged {
                        id: m,
                        effort: self.effort.clone(),
                    });
                }
            }
            "session.compaction_start" if !self.compacting => fx.events.push(Event::Compacting),
            "session.compaction_complete" => self.compaction(data, now, fx),
            "session.mcp_servers_loaded" => data
                .list("servers")
                .iter()
                .for_each(|s| self.mcp_note(s, fx)),
            "session.mcp_server_status_changed" => self.mcp_note(data, fx),
            "session.managed_settings_resolved"
                if data.flag("bypassPermissionsDisabled") || data.flag("failClosed") =>
            {
                self.lock(fx)
            }
            _ => {}
        }
    }

    fn compaction(&mut self, data: &Value, now: u64, fx: &mut Fx) {
        if data.flag("success") {
            self.summarized(Ok(data), now, fx);
        } else {
            self.summarized(Err(data.text("error")), now, fx);
        }
    }
}

/// Shows one record of a conversation as it did when it happened.
pub(super) fn show(kind: &str, data: &Value, fx: &mut Fx) {
    match kind {
        "user.message" => {
            let text = said(data.text("content"));
            if !text.is_empty() {
                fx.events.push(Event::User { text });
            }
        }
        "assistant.message" if !data.text("content").is_empty() => {
            let text = data.text("content").to_owned();
            // It was a word to the harness.
            if text.trim() != "DONE" {
                fx.events.push(Event::Answer { text });
            }
        }
        "tool.execution_start" => fx.events.push(tool_start(data)),
        "tool.execution_complete" => fx.events.push(tool_end(data)),
        _ => {}
    }
}
