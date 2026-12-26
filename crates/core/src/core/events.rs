//! What the runtime says happens in the session.

use std::path::{Path, PathBuf};

use cheaphand_protocol::{Event, Point, Tally, Way};
use serde_json::{Value, json};

use super::glance::Walk;
use super::swap::Stage;
use super::{Ask, Core, CoreOptions, Fx, NO_START, said};
use crate::json::Json;
use crate::spending::{For, tally_of};
use crate::store::time_of;
use crate::text::{first_line, one_line, without_paths};
use crate::toolset::SERVERS;
use crate::transcript::fold;

/// The name that a provider of the user's own is given in the runtime.
pub(crate) const PROVIDER_NAME: &str = "byok";

/// `byok/gpt-x` is `gpt-x` to the user.
pub(crate) fn plain_model(id: &str) -> String {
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

/// How far an agent says that it is, in a line.
fn of_progress(args: &Value) -> String {
    let steps = args.at("steps").as_array();
    let mut steps = steps.into_iter().flatten();
    let now = steps.find(|s| s.text("state") == "doing");
    let parts = [
        args.text("done").to_owned(),
        now.map(|s| s.text("text").to_owned()).unwrap_or_default(),
        args.at("later").text("title").to_owned(),
        args.text("link").to_owned(),
    ];
    let said = parts.into_iter().filter(|p| !p.is_empty());
    said.collect::<Vec<_>>().join("; ")
}

/// A call of a tool that Copilot CLI has, as one of cheaphand's that does the same.
fn of_the_cli(tool: &str, args: &Value) -> Option<(&'static str, String)> {
    let path = args.text("path");
    Some(match tool {
        "view" if !path.is_empty() => {
            let line = |n: usize| args.list("view_range").get(n).and_then(Value::as_i64);
            let shown = match (line(0), line(1)) {
                (Some(a), Some(b)) if b >= a => format!("{path}, lines {a} to {b}"),
                (Some(a), _) => format!("{path}, from line {a}"),
                _ => path.to_owned(),
            };
            ("read", shown)
        }
        "create" if !path.is_empty() => ("write", path.to_owned()),
        "str_replace_editor" if !path.is_empty() => match args.text("command") {
            "view" => ("read", path.to_owned()),
            "create" => ("write", path.to_owned()),
            _ => ("edit", path.to_owned()),
        },
        "apply_patch" => {
            let patch = [
                args.as_str().unwrap_or_default(),
                args.text("input"),
                args.text("patch"),
            ];
            let patch = patch.into_iter().find(|p| !p.is_empty())?;
            let file = |l: &str| {
                let (_, name) = l.strip_prefix("*** ")?.split_once(" File: ")?;
                Some(name.trim().to_owned())
            };
            let files: Vec<_> = patch.lines().filter_map(file).collect();
            if files.is_empty() {
                return None;
            }
            ("edit", files.join(", "))
        }
        "task" if !args.text("description").is_empty() => {
            ("agent", args.text("description").to_owned())
        }
        "ask_user" => {
            let asked = [args.text("question"), args.text("message")].concat();
            ("ask", Some(asked).filter(|a| !a.is_empty())?)
        }
        _ => return None,
    })
}

/// What is known of a sub-agent from the call that starts it.
fn agent_of(data: &Value) -> Option<Event> {
    let args = data.at("arguments");
    let (title, name) = (one_line(args.text("title")), args.text("agent").to_owned());
    let says = data.text("toolName") == "agent" && !(title.is_empty() && name.is_empty());
    says.then(|| Event::Agent {
        call: data.text("toolCallId").to_owned(),
        title,
        name,
        model: String::new(),
        used: Tally::default(),
    })
}

/// What a call of cheaphand's own tools shows.
fn of_call(tool: &str, args: &Value) -> String {
    match tool {
        "bash" if !args.text("command").is_empty() => args.text("command").to_owned(),
        "agent" if !args.text("task").is_empty() => args.text("task").to_owned(),
        "ask" => super::form::asked_in(&args.unpacked()),
        "read" | "edit" | "write" if !args.text("path").is_empty() => of_file(args),
        "progress" if args.is_object() => of_progress(&args.unpacked()),
        _ if args.is_null() => String::new(),
        _ => args.to_string(),
    }
}

/// A call as it is shown, whichever program made it: the tool, and what it was asked.
pub(crate) fn tool_line(tool: &str, args: &Value) -> (String, String) {
    match of_the_cli(tool, args) {
        Some((tool, shown)) => (tool.to_owned(), shown),
        None => shown(tool, args),
    }
}

fn tool_start(data: &Value) -> Event {
    let (tool, args) = shown(data.text("toolName"), data.at("arguments"));
    Event::ToolStart {
        id: data.text("toolCallId").to_owned(),
        tool,
        args,
    }
}

fn shown(tool: &str, args: &Value) -> (String, String) {
    // The tool of an MCP server, by the name that rules have for it.
    if tool == SERVERS && !args.text("server").is_empty() {
        let args = args.unpacked();
        let name = [args.text("server"), args.text("tool")];
        let name = name.join("/").trim_end_matches('/').to_owned();
        let given = args.get("args").map(Value::to_string);
        return (name, given.unwrap_or_default());
    }
    (tool.to_owned(), of_call(tool, args))
}

fn tool_end(data: &Value) -> Event {
    let result = data.at("result").text("content");
    let output = if result.is_empty() {
        data.at("error").text("message")
    } else {
        result
    };
    // In a session that is read back it is what the model was told.
    let refused = output.strip_prefix(REFUSED).map(|why| {
        let why = why.trim().trim_start_matches("User feedback:").trim();
        if why.is_empty() {
            "not run".to_owned()
        } else {
            format!("not run: {why}")
        }
    });
    let output = refused.as_deref().unwrap_or(output);
    // The runtime counts a command that ran as a success, however it ended.
    let last = output.trim_end().rsplit('\n').next().unwrap_or_default();
    let none = last
        .strip_prefix('[')
        .is_some_and(|l| l.starts_with(NO_START));
    let killed = none || last.starts_with("[killed") || last.starts_with("[lost");
    let failed = killed || (last.starts_with("[exit ") && !last.starts_with("[exit 0"));
    Event::ToolEnd {
        id: data.text("toolCallId").to_owned(),
        ok: data.flag("success") && !(failed && last.ends_with(']')),
        output: output.to_owned(),
        ms: 0,
    }
}

/// How the runtime tells the model that the user said no.
const REFUSED: &str = "The user rejected this tool call.";

/// A warning of the runtime, in plain words where they are known.
fn warning(message: &str) -> String {
    let (n, rest) = message.split_once(' ').unwrap_or(("", message));
    match n.parse::<usize>() {
        Ok(n) if rest.contains("no recorded result") => format!(
            "The last turn was cut off while {} ran, so files may be changed only in part.",
            if n == 1 {
                "a tool".to_owned()
            } else {
                format!("{n} tools")
            }
        ),
        _ => message.to_owned(),
    }
}

/// What the runtime tells of its own tries, before the error itself.
const TRIED: &str = "Last error: ";

const NOBODY: &str = "You aren't signed in.";

/// The runtime's words without what only its makers can read.
fn plain(message: &str, status: u64) -> String {
    let last = message.rsplit_once(TRIED).map_or(message, |(_, e)| e);
    let broke = [
        "ECONNRESET",
        "reading a body",
        "error sending request",
        "connection closed",
        "missing finish_reason",
    ];
    if status == 0 && broke.iter().any(|b| last.contains(b)) {
        return "The connection to the model broke off.".to_owned();
    }
    if last.starts_with("Not authenticated") {
        return NOBODY.to_owned();
    }
    if last.contains("No space left") {
        return "The disk is full, so the conversation can't be kept. Make room on it.".to_owned();
    }
    if last.starts_with("Failed to persist") {
        let why = last.rsplit(": ").next().unwrap_or_default();
        return format!("The conversation can't be kept: {why}");
    }
    let lines: Vec<_> = last
        .lines()
        // Its advice names settings that cheaphand doesn't have.
        .filter(|l| !l.trim_start().starts_with("Check "))
        .collect();
    let text = lines.join("\n");
    let text = text.trim();
    // `500 Overloaded` is for programs.
    let code = text.split_once(' ').filter(|(c, _)| {
        c.len() == 3 && c.starts_with(['4', '5']) && c.bytes().all(|b| b.is_ascii_digit())
    });
    match code {
        Some((c, rest)) if !rest.trim().is_empty() => {
            let who = match c {
                "429" => "The model is over its rate limit",
                "401" | "403" => "The model's provider doesn't let you in",
                "402" => "The model's provider wants more credits",
                _ if c.starts_with('5') => "The model's provider has trouble",
                _ => "The model's provider refused",
            };
            format!("{who}: {}", rest.trim())
        }
        _ if text.is_empty() => "The model failed.".to_owned(),
        _ => text.to_owned(),
    }
}

/// Where the runtime couldn't write the conversation, and why.
fn unkept(message: &str) -> Option<(PathBuf, String)> {
    let (_, at) = message.split_once("JSONL file ")?;
    let file = Path::new(at.split(": ").next()?);
    Some((file.parent()?.to_owned(), plain(message, 0)))
}

/// Why the model is asked once more.
fn again_since(reason: &str, (status, broke): &(u64, String)) -> String {
    match (status, broke.as_str()) {
        (429, _) => "The model is over its rate limit for now".to_owned(),
        _ if reason == "rate_limit" => "The model is over its rate limit for now".to_owned(),
        (503 | 529, _) => format!("The model is overloaded ({status})"),
        (500.., _) => format!("The model's provider has trouble ({status})"),
        (400.., _) => format!("The model's provider refused ({status})"),
        (_, "timeout") => "The model took too long".to_owned(),
        (_, "dns" | "tls" | "connection_reset") => "The connection to the model broke".to_owned(),
        _ => "The model didn't answer".to_owned(),
    }
}

/// What went wrong with the model, and what the user can do about it.
pub(super) fn explain(data: &Value, opts: &CoreOptions) -> (String, Way) {
    let (kind, code, status) = (
        data.text("errorType"),
        data.text("errorCode"),
        data.num("statusCode"),
    );
    let text = plain(data.text("message"), status);
    let has = |words: &[&str]| words.iter().any(|w| text.to_lowercase().contains(w));
    let (hint, way) = if kind == "authentication"
        || status == 401
        || code == "no_account"
        || data.text("remediation") == "sign_in"
        || text == NOBODY
    {
        if opts.own_provider {
            let hint = "Check the key in the environment variable that \"api_key_env\" of your provider names. Start cheaphand again after that, and go on with /retry.";
            (hint, Way::Retry)
        } else {
            ("Sign in with /login, then go on with /retry.", Way::Login)
        }
    } else if kind == "quota" || status == 402 {
        let hint = "Pick another model with /model, or look at your Copilot plan's allowance. Then go on with /retry.";
        (hint, Way::Model)
    } else if kind == "rate_limit" || status == 429 {
        let hint = "Go on with /retry in a while, or pick another model with /model.";
        (hint, Way::Retry)
    } else if code == "request_too_large"
        || status == 413
        || has(&["too long", "context length", "too large", "prompt budget"])
    {
        let hint = "Make room with /compact, then go on with /retry. Or go back with /rewind.";
        (hint, Way::Compact)
    } else if status == 404 || code.contains("model") {
        let hint = "Pick another model with /model, then go on with /retry.";
        (hint, Way::Model)
    } else if status == 0
        && (kind == "connection" || kind == "network" || has(&["connect", "network", "timed out"]))
    {
        ("Check the network, then go on with /retry.", Way::Retry)
    } else {
        ("Go on with /retry.", Way::Retry)
    };
    if opts.child {
        // Whoever started it hears of it, and decides.
        return (text, Way::None);
    }
    (format!("{text}\n{hint}"), way)
}

impl Core {
    /// The runtime names the session by the beginning of the first message. One that ends within
    /// what was pasted says less than the name it has.
    fn is_titled(&mut self, title: &str) {
        let mut title = first_line(&said(title), 80);
        // The path of a picture says little, and may fill all of it.
        let asked = said(&self.sent);
        if title.contains('@') && asked.starts_with(title.trim_end_matches('…')) {
            title = first_line(&without_paths(&asked), 80);
        }
        if self.title.is_empty() || !title.contains("<pasted") {
            self.title = title;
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
                if std::mem::take(&mut self.new_turn) {
                    self.ledger.begin_turn(id);
                }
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
    fn show_due(&self, w: &mut Walk, id: &str, fx: &mut Fx) {
        if !id.is_empty() && !self.known_files.contains_key(id) {
            return;
        }
        let turn = std::mem::replace(&mut w.due, id.to_owned());
        if let Some(files) = self.known_files.get(&turn).filter(|f| !f.is_empty()) {
            fx.events.push(Event::Changed {
                turn,
                files: files.clone(),
            });
        }
    }

    /// Tells what the turn before the message `id` cost, when that message began a turn.
    fn show_cost(&self, w: &mut Walk, id: &str, fx: &mut Fx) {
        if !id.is_empty() && self.ledger.turn(id).is_none() {
            return;
        }
        let turn = std::mem::replace(&mut w.due_cost, id.to_owned());
        let used = self.ledger.turn(&turn).map(|t| t.used.but_compacting());
        if let Some(used) = used.filter(|u| !u.is_empty()) {
            fx.events.push(Event::Spent { turn, used });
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
                let mut walk = std::mem::take(&mut self.walk);
                let text = self.tell_message(e, &mut walk, fx);
                self.walk = walk;
                let Some(text) = text else { return };
                self.unfinished |= !text.is_empty();
                if !text.is_empty() {
                    // It may go on with that.
                    self.guest = crate::between::read_from_other(&text).is_some();
                }
            }
            "session.compaction_complete" if data.flag("success") => self.summed_alone(data, fx),
            "session.title_changed"
                if !self.named && !crate::between::is_from_other(data.text("title")) =>
            {
                self.is_titled(data.text("title"));
            }
            _ => {
                match kind {
                    "assistant.message" => {
                        self.unfinished = !data.list("toolRequests").is_empty();
                    }
                    "abort" => self.unfinished = self.was_at_work,
                    _ => {}
                }
                tell_record(kind, data, fx);
            }
        }
    }

    /// Tells of a message in the records, after what the turn before it still has to tell. Answers
    /// with what the user said in it, unless it stands for a conversation that was put aside.
    pub(super) fn tell_message(&self, e: &Value, w: &mut Walk, fx: &mut Fx) -> Option<String> {
        let (id, content) = (e.text("id"), e.at("data").text("content"));
        Self::show_part(content, fx);
        self.show_own(w, id, fx);
        self.show_cost(w, id, fx);
        self.show_due(w, id, fx);
        if let Some(pill) = self.pill_event(e) {
            fx.events.push(pill);
            return None;
        }
        let text = said(content);
        if let Some((title, text)) = crate::between::read_from_other(&text) {
            fx.events.push(Event::Told {
                from: String::new(),
                title: title.to_owned(),
                text: text.to_owned(),
            });
        } else if !text.is_empty() {
            let text = self.picked_up(&text);
            fx.events.push(Event::User { text });
            sent_at(e, fx);
        }
        Some(text)
    }

    /// Tells what the last turn still has to tell.
    pub(super) fn tell_rest(&self, w: &mut Walk, fx: &mut Fx) {
        self.show_own(w, "", fx);
        self.show_cost(w, "", fx);
        self.show_due(w, "", fx);
    }

    pub fn event(&mut self, kind: &str, id: &str, data: &Value, now: u64, fx: &mut Fx) {
        if kind == "assistant.usage" {
            let model = plain_model(data.text("model"));
            return self.charge(For::Talk, &model, tally_of(data), fx);
        }
        // While another context goes in, the session replays itself; only its milestones matter.
        if self.stage != Stage::None {
            match kind {
                "session.idle" if self.stage == Stage::Aborting => self.swap_stopped(fx),
                "session.compaction_complete" if self.stage == Stage::Squeezing => {
                    self.compaction(data, now, fx)
                }
                "session.error" if self.stage != Stage::Aborting => {
                    let (text, way) = explain(data, &self.opts);
                    fx.failed(text, way);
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
            "user.message" => {
                let text = data.text("content");
                self.steered.retain(|p| !text.contains(p.as_str()));
                let began = self.begins.take_if(|p| text.contains(p.as_str()));
                self.end_comes &= began.is_none();
                self.reads(data, now, fx);
                self.read.push((id.to_owned(), text.to_owned()));
            }
            "model.call_failure" => {
                let broke = data.text("transportErrorKind").to_owned();
                self.failing = (data.num("statusCode"), broke);
            }
            "assistant.turn_start" => {
                self.begin(now, fx);
                self.running = true;
                self.calls_made += 1;
                self.end_comes &= self.begins.is_some();
            }
            "assistant.message_delta" => self.delta(data.text("deltaContent"), fx),
            "assistant.reasoning_delta" => fx.events.push(Event::Thinking {
                text: data.text("deltaContent").to_owned(),
            }),
            "assistant.message" => {
                self.unanswered = false;
                self.answered(data.text("content"), fx);
            }
            "tool.execution_start" => {
                self.open_calls.push(data.text("toolCallId").to_owned());
                fx.events.push(tool_start(data));
                fx.events.extend(agent_of(data));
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
            "elicitation.requested" => self.server_asks(data, fx),
            "elicitation.completed" => self.server_asked(data.text("requestId"), fx),
            "permission.completed" => {
                let allowed = data.at("result").text("kind").starts_with("approved");
                self.settled(data.text("requestId"), allowed, fx);
            }
            "session.usage_info" => {
                self.context = data.num("currentTokens");
                self.limit = data.num("tokenLimit");
                self.push_usage(fx);
            }
            // One that ended for a failure wasn't stopped by the user.
            "session.idle" => {
                // The end of the turn before this one, which is still on its way.
                let late = std::mem::take(&mut self.end_comes);
                if late && self.busy && !self.failed && self.calls_made == 0 {
                    return;
                }
                self.steered.clear();
                // A stop can come before the runtime wrote down what the turn began with.
                if self.calls_made == 0 && data.flag("aborted") {
                    self.never_began(fx);
                }
                self.begins = None;
                let stopped = data.flag("aborted") && (self.stopping || !self.failed);
                self.turn_over(stopped, now, fx)
            }
            "session.title_changed"
                if !self.named && !crate::between::is_from_other(data.text("title")) =>
            {
                self.is_titled(data.text("title"));
                fx.events.push(Event::Title {
                    text: self.title.clone(),
                });
            }
            "session.error" => {
                self.failed = true;
                self.writing = false;
                // Without a sign-in it takes the message, and says no before it writes that down.
                if data.text("errorType") == "authentication" {
                    self.never_began(fx);
                }
                let (text, way) = explain(data, &self.opts);
                fx.failed(text, way);
                // The runtime would leave the turn hanging, and all that is said to it after that.
                if data.text("errorType") == "persistence" {
                    self.unkept = unkept(data.text("message"));
                    if self.running && !self.stopping {
                        fx.kill = true;
                        fx.call("session.abort", self.of(json!({})), Ask::Other);
                    }
                }
            }
            "session.info" if data.text("infoType") == "persistence" => self.unkept = None,
            "assistant.turn_retry" => {
                // What it wrote so far comes again, from the beginning.
                self.part.clear();
                if std::mem::take(&mut self.writing) {
                    fx.events.push(Event::Again);
                }
                // Once a turn is enough: the runtime may try for a while.
                if std::mem::replace(&mut self.retried, true) {
                    return;
                }
                let why = again_since(data.text("reason"), &std::mem::take(&mut self.failing));
                fx.note(format!("{why}. Trying again…"));
            }
            "session.warning" if !data.text("message").is_empty() => {
                fx.note(warning(data.text("message")));
            }
            "session.model_change" => {
                let m = self.with_tier(plain_model(data.text("newModel")), data);
                // While a pick waits for its reply, the reply says it.
                if !m.is_empty() && m != self.model && self.model_asked == 0 {
                    self.model = m.clone();
                    self.effort = std::mem::take(&mut self.next_effort);
                    fx.events.push(Event::ModelChanged {
                        id: m,
                        effort: self.effort.clone(),
                        waited: false,
                    });
                }
            }
            // With no turn at work it is late word of a summary that failed already.
            "session.compaction_start" if self.running && !self.compacting => {
                fx.events.push(Event::Compacting)
            }
            "session.compaction_complete" => self.compaction(data, now, fx),
            "session.mcp_server_status_changed" => self.server_is(data, fx),
            "session.managed_settings_resolved"
                if data.flag("bypassPermissionsDisabled") || data.flag("failClosed") =>
            {
                self.lock(fx)
            }
            _ => {}
        }
    }

    fn compaction(&mut self, data: &Value, now: u64, fx: &mut Fx) {
        let took = data.at("compactionTokensUsed");
        if took.is_object() {
            let model = match plain_model(took.text("model")) {
                m if m.is_empty() => self.model.clone(),
                m => m,
            };
            self.charge(For::Compacting, &model, tally_of(took), fx);
        }
        if data.flag("success") {
            self.summarized(Ok(data), now, fx);
        } else {
            self.summarized(Err(data.text("error")), now, fx);
        }
    }
}

/// Says when the message `e` was sent, where that is known.
pub(super) fn sent_at(e: &Value, fx: &mut Fx) {
    let at = time_of(e.text("timestamp"));
    if at > 0 {
        fx.events.push(Event::Sent { at });
    }
}

/// The same for a session that is read back, which may have been held in Copilot CLI.
pub(super) fn tell_record(kind: &str, data: &Value, fx: &mut Fx) {
    let of = match kind {
        "tool.execution_start" => of_the_cli(data.text("toolName"), data.at("arguments")),
        _ => None,
    };
    let Some((tool, args)) = of else {
        return show(kind, data, fx);
    };
    fx.events.push(Event::ToolStart {
        id: data.text("toolCallId").to_owned(),
        tool: tool.to_owned(),
        args,
    });
    fx.events.extend(agent_of(data));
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
        "tool.execution_start" => {
            fx.events.push(tool_start(data));
            fx.events.extend(agent_of(data));
        }
        "tool.execution_complete" => fx.events.push(tool_end(data)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn why_it_is_tried_again_is_what_came() {
        let since = |status: u64, broke: &str| again_since("", &(status, broke.to_owned()));
        assert_eq!(since(401, ""), "The model's provider refused (401)");
        assert_eq!(since(500, ""), "The model's provider has trouble (500)");
        assert_eq!(since(429, ""), "The model is over its rate limit for now");
        assert_eq!(since(0, ""), "The model didn't answer");
    }

    #[test]
    fn what_the_cli_did_looks_like_what_is_done_here() {
        let patch = "*** Begin Patch\n*** Update File: a.rs\n@@\n-x\n+y\n*** Add File: b.rs\n+z\n*** End Patch";
        for (tool, args, want) in [
            ("view", json!({"path": "/w/a"}), "read /w/a"),
            (
                "view",
                json!({"path": "/w/a", "view_range": [3, 9]}),
                "read /w/a, lines 3 to 9",
            ),
            (
                "view",
                json!({"path": "/w/a", "view_range": [3, -1]}),
                "read /w/a, from line 3",
            ),
            (
                "create",
                json!({"path": "/w/a", "file_text": "x"}),
                "write /w/a",
            ),
            ("apply_patch", json!(patch), "edit a.rs, b.rs"),
            (
                "task",
                json!({"description": "Look", "prompt": "x"}),
                "agent Look",
            ),
            ("ask_user", json!({"message": "Which?"}), "ask Which?"),
        ] {
            let got = of_the_cli(tool, &args).map(|(t, a)| format!("{t} {a}"));
            assert_eq!(got.as_deref(), Some(want));
        }
        assert_eq!(of_the_cli("view", &json!({})), None);
        assert_eq!(of_the_cli("bash", &json!({"command": "ls"})), None);
    }

    #[test]
    fn what_the_runtime_says_of_its_calls_is_told_in_plain_words() {
        let was = "1 tool call(s) had no recorded result at resume. Files or other state may be partially changed.";
        assert_eq!(
            warning(was),
            "The last turn was cut off while a tool ran, so files may be changed only in part."
        );
        assert!(warning(&was.replacen('1', "3", 1)).contains("while 3 tools ran"));
        assert_eq!(warning("3 things"), "3 things");
        for (said, told) in [
            (
                "The user rejected this tool call. User feedback: yes please",
                "not run: yes please",
            ),
            ("The user rejected this tool call.", "not run"),
            ("The user", "The user"),
        ] {
            let e = tool_end(&json!({"toolCallId": "c", "error": {"message": said}}));
            assert!(matches!(e, Event::ToolEnd { output, .. } if output == told));
        }
    }

    #[test]
    fn errors_are_told_in_plain_words() {
        let copilot = CoreOptions::default();
        let say = |v: Value| explain(&v, &copilot);
        let retried = |e: &str| json!({"message": format!("Failed to get response from the AI model; retried 5 times (total retry wait time: 5.00 seconds) Last error: {e}")});
        for (v, words, way) in [
            (
                retried(
                    "Failed native model HTTP request: error reading a body from connection (os error 104) [ECONNRESET]",
                ),
                "The connection to the model broke off.\nCheck the network",
                Way::Retry,
            ),
            (
                retried("503 Come back later"),
                "The model's provider has trouble: Come back later\nGo on with /retry.",
                Way::Retry,
            ),
            (
                json!({"message": "Not authenticated. Run copilot login", "errorType": "authentication"}),
                "You aren't signed in.\nSign in with /login",
                Way::Login,
            ),
            (
                json!({"message": "You have no premium requests left", "errorType": "quota", "statusCode": 402}),
                "You have no premium requests left\nPick another model",
                Way::Model,
            ),
            (
                json!({"message": "Failed to append to JSONL file: No space left on device (os error 28)"}),
                "The disk is full",
                Way::Retry,
            ),
            (
                json!({"message": "Failed to finalize chat-completions stream: missing finish_reason for choice 0"}),
                "The connection to the model broke off.\nCheck the network",
                Way::Retry,
            ),
            (
                json!({"message": "Failed to persist session events: GenericFailure, Failed to append to JSONL file /c/events.jsonl: Permission denied (os error 13)", "errorType": "persistence"}),
                "The conversation can't be kept: Permission denied (os error 13)\nGo on",
                Way::Retry,
            ),
            (
                json!({}),
                "The model failed.\nGo on with /retry.",
                Way::Retry,
            ),
        ] {
            let (text, is) = say(v);
            assert!(text.starts_with(words), "{text}");
            assert_eq!(is, way, "{text}");
        }
        let child = CoreOptions {
            child: true,
            ..CoreOptions::default()
        };
        let (text, way) = explain(&json!({"message": "402 Empty"}), &child);
        assert_eq!(text, "The model's provider wants more credits: Empty");
        assert!(way.is_none());
    }
}
