//! Questions about tool calls, and what the user, the rules and a second model say to them.

use cheaphand_protocol::{AgentMode, Decision, Event, Keep, Permissions, Rule, Verdict};
use serde_json::{Value, json};

use super::login::PLAINTEXT;
use super::pills::pill_in;
use super::{Core, Fx, JudgeSpec, NO_TASK, said};
use crate::between::{Bounds, find_session, looser, read_from_other};
use crate::filetools::FileCall;
use crate::json::Json;
use crate::rules::{Call, EDITS, Judgement};
use crate::shell::reaches_others;
use crate::text::one_line;
use crate::text::without_pastes;
use crate::toolset::Doer;
use crate::transcript::SUMMARY;

/// A tool call that waits for an answer.
#[derive(Debug, Clone)]
pub(super) struct Pending {
    id: String,
    call: String,
    tool: String,
    detail: String,
    /// The file that it is about, and whether it would change it.
    file: Option<(String, bool)>,
    must_ask: bool,
    /// The second model has it; the user wasn't asked yet.
    judged: bool,
    /// It is about another session, on the word of one that isn't the user.
    guest: bool,
}

impl Pending {
    pub fn is_for(&self, call: &str) -> bool {
        self.call == call
    }
}

/// How much of the user's own words a second model gets to see.
const MOST_SAID: usize = 12;
/// What a second model can look at whole. Of a longer call the end could say anything.
const MOST_JUDGED: usize = 20_000;

/// The tool a question is about. The runtime names an MCP tool `server-tool`; here it is `server/tool`.
fn tool_name(kind: &str, r: &Value) -> String {
    let name = r.text("toolName");
    match (kind, r.text("serverName")) {
        ("mcp", server) => {
            let short = name
                .strip_prefix(server)
                .and_then(|n| n.strip_prefix('-'))
                .unwrap_or(name);
            format!("{server}/{short}")
        }
        _ if name.is_empty() => kind.to_owned(),
        _ => name.to_owned(),
    }
}

/// What the tool would do, for a person to read.
fn detail_of(kind: &str, tool: &str, r: &Value) -> String {
    let args = r.at("args");
    if kind == "custom-tool" && tool == "bash" {
        args.text("command").to_owned()
    } else if kind == "shell" {
        r.text("fullCommandText").to_owned()
    } else if !args.is_null() {
        serde_json::to_string_pretty(args).unwrap_or_default()
    } else {
        let lines = ["fileName", "path", "url", "intention", "diff"].map(|k| r.text(k));
        lines
            .into_iter()
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// How the ids of questions begin that the runtime didn't ask.
const HELD: &str = "held-";

impl Core {
    pub(super) fn ask_permission(&mut self, data: &Value, fx: &mut Fx) {
        if data.flag("resolvedByHook") {
            return;
        }
        let asked = data.at("permissionRequest");
        // A hook answered that the user is to be asked. It says so in words of its own, and of our
        // tools it has to be known what they would do.
        let hooked = (asked.text("kind") == "hook").then(|| self.of_hook(asked));
        let r = hooked.as_ref().unwrap_or(asked);
        let command = r.at("args").text("command").to_owned();
        self.weighed
            .push((r.text("toolCallId").to_owned(), command));
        let kind = r.text("kind");
        let of_server = tool_name(kind, r);
        let agreed = |a: &(String, String)| a.0 == r.text("toolCallId") && a.1 == of_server;
        if kind == "mcp" && self.agreed.iter().any(agreed) {
            // A rule may forbid it since.
            let why = self.rules.forbids(&of_server, "");
            let id = data.text("requestId").to_owned();
            fx.permits
                .push((id, why.is_none(), why.unwrap_or_default()));
            return;
        }
        // It was turned off while the model wrote the call.
        if kind == "mcp" && self.servers.off.has(r.text("serverName")) {
            let why = "The user turned this MCP server off.".to_owned();
            fx.permits
                .push((data.text("requestId").to_owned(), false, why));
            return;
        }
        let tool = if kind == "shell" {
            "shell".to_owned()
        } else {
            tool_name(kind, r)
        };
        if self.is_doomed(r.text("toolCallId")) {
            // It does nothing, and says why.
            fx.permits
                .push((data.text("requestId").to_owned(), true, String::new()));
            return;
        }
        let mut p = Pending {
            id: data.text("requestId").to_owned(),
            call: r.text("toolCallId").to_owned(),
            detail: detail_of(kind, &tool, r),
            file: None,
            must_ask: self.locked || r.flag("managedApprovalRequired"),
            judged: false,
            guest: false,
            tool,
        };
        let wish = { self.wish(&p.tool, r.at("args")) }
            .and_then(|w| Some((self.is_asked_for(&w)?, w)))
            .filter(|_| kind == "custom-tool");
        // Handing a task to a sub-agent does nothing by itself: each of its commands is asked about.
        match self.tools.doer(&p.tool).filter(|_| kind == "custom-tool") {
            // The server's own tool is asked about when that is called, and by then a hook may have let
            // it run. What the user wants to be asked about can't wait for that.
            _ if let Some((tool, w)) = &wish => {
                p.detail = detail_of("", "", &json!({"args": w.args}));
                self.agreed.push((p.call.clone(), tool.clone()));
                p.tool.clone_from(tool);
            }
            Some(Doer::Agent) if self.opts.sessions && !r.at("args").text("session").is_empty() => {
                match self.about_session(&p.call, r.at("args")) {
                    Ok(detail) => {
                        "session".clone_into(&mut p.tool);
                        p.detail = detail;
                        p.guest = self.guest;
                    }
                    Err(why) => {
                        self.doomed.push((p.call, why));
                        fx.permits.push((p.id, true, String::new()));
                        return;
                    }
                }
            }
            // Nor does this: the server's own tool is asked about when that is called.
            Some(Doer::Agent | Doer::Ask | Doer::Progress | Doer::Servers(_) | Doer::Served(_))
                if hooked.is_none() =>
            {
                fx.permits.push((p.id, true, String::new()));
                return;
            }
            Some(Doer::File) => {
                let f = self.file_call(&p.tool, r.at("args"));
                let looked = f.and_then(|f| {
                    let seen = f.seen();
                    let change = f.preview().map_err(|why| format!("{}: {why}", p.tool))?;
                    Ok((f, seen, change))
                });
                match looked {
                    Ok((f, seen, change)) => {
                        self.looked.push((p.call.clone(), seen));
                        let path = f.path().display().to_string();
                        let name = FileCall::short(&path, &self.ground.cwd);
                        p.detail = format!("{name}\n{change}").trim_end().to_owned();
                        p.file = Some((path, f.writes()));
                    }
                    // There is nothing to ask about: the model is told what is wrong.
                    Err(why) => {
                        let why = FileCall::short(&why, &self.ground.cwd);
                        self.doomed.push((p.call, why));
                        fx.permits.push((p.id, true, String::new()));
                        return;
                    }
                }
            }
            Some(Doer::Custom(t)) if p.tool != "bash" || p.detail.is_empty() => {
                let args = detail_of("", "", r);
                p.detail = format!("{args}\n\nruns: {}", t.command);
            }
            _ if matches!(kind, "shell" | "custom-tool") => {
                p.guest = self.guest && reaches_others(&p.detail);
            }
            _ => {}
        }
        if hooked.is_none() {
            return self.weigh(p, fx);
        }
        // Whatever the rules let run, for the hook knows of a reason not to.
        match self.judge(&p) {
            Judgement::Refuse { why } => fx.permits.push((p.id, false, why)),
            _ => {
                let why = match asked.text("hookMessage") {
                    "" => "A hook says to ask.".to_owned(),
                    why => format!("A hook says to ask: {why}"),
                };
                self.put(p, why, Vec::new(), fx);
            }
        }
    }

    /// The question that a hook wants put, as the runtime asks about the tool itself.
    fn of_hook(&self, asked: &Value) -> Value {
        let mut r = asked.clone();
        let args = asked.at("toolArgs");
        let text = args.as_str().and_then(|t| serde_json::from_str(t).ok());
        r["args"] = text.unwrap_or_else(|| args.clone());
        if self.tools.doer(asked.text("toolName")).is_some() {
            r["kind"] = "custom-tool".into();
        }
        r
    }

    /// Whether the call was judged before it came to be run. Where a hook has let it run without a
    /// question it wasn't, and that says nothing of what the user forbade or wants to be asked about.
    pub(super) fn is_judged(&self, call: &str, args: &Value) -> bool {
        let command = args.text("command");
        self.weighed.iter().any(|(c, w)| c == call && w == command)
    }

    /// Whether a call that a hook has let run is judged all the same, however it is written: a rule
    /// may be about it, or something in another program that nobody can say here.
    pub(super) fn needs_a_word(&self, tool: &str, args: &Value) -> bool {
        if let Some(w) = self.wish(tool, args) {
            return self.is_asked_for(&w).is_some();
        }
        let command = args.text("command");
        // What it does would go for the user's word.
        if tool == "bash" && crate::shell::may_run(command, "cheaphand") {
            return true;
        }
        let doer = self.tools.doer(tool);
        let to_other = matches!(doer, Some(Doer::Agent)) && !args.text("session").is_empty();
        let call = Call {
            tool: if to_other { "session" } else { tool },
            detail: command,
            file: None,
            must_ask: false,
        };
        let all = Permissions::All;
        let runs = self.rules.judge(call, AgentMode::Chat, all, &self.ground) == Judgement::Run;
        // Handing a task to a sub-agent does nothing by itself.
        let does = !matches!(doer, Some(Doer::Agent | Doer::Ask | Doer::Progress));
        !runs || does && self.rules.unsure(tool, command).is_some()
    }

    /// Judges a call that a hook has let run, as if the runtime had asked about it. It waits for the
    /// answer.
    pub(super) fn hold_call(&mut self, data: &Value, fx: &mut Fx) {
        let call = data.text("toolCallId");
        let r = json!({
            "kind": "custom-tool",
            "toolName": data.at("toolName"),
            "toolCallId": call,
            "args": data.at("arguments"),
        });
        let id = format!("{HELD}{call}");
        self.let_by_hook.push(data.clone());
        self.ask_permission(&json!({"requestId": id, "permissionRequest": r}), fx);
    }

    /// Runs those that waited and may run by now, and tells the model of the rest.
    pub fn let_go(&mut self, fx: &mut Fx) {
        while let Some(at) = { fx.permits.iter() }.position(|p| p.0.starts_with(HELD)) {
            let (id, allow, why) = fx.permits.remove(at);
            let is = |d: &Value| id.strip_prefix(HELD) == Some(d.text("toolCallId"));
            let Some(at) = self.let_by_hook.iter().position(is) else {
                continue;
            };
            let data = self.let_by_hook.remove(at);
            if allow {
                self.run_tool(&data, fx);
                continue;
            }
            let call = data.text("toolCallId").to_owned();
            if why.is_empty() {
                // As the runtime does it: whoever says only no wants it to stop.
                self.refused(call, "not run: the user said no.".to_owned(), fx);
                self.stop_turn(fx);
            } else {
                self.refused(call, format!("not run: {why}"), fx);
            }
        }
    }

    fn judge(&self, p: &Pending) -> Judgement {
        self.judge_as(p, self.permissions)
    }

    /// What would be done with it under `permissions`.
    fn judge_as(&self, p: &Pending, permissions: Permissions) -> Judgement {
        let call = Call {
            tool: &p.tool,
            detail: &p.detail,
            file: p.file.as_ref().map(|(f, writes)| (f.as_str(), *writes)),
            must_ask: p.must_ask,
        };
        let mode = match &self.most {
            Some(m) if m.plan => AgentMode::Plan,
            _ => self.mode,
        };
        let j = self.rules.judge(call, mode, permissions, &self.ground);
        if !p.guest || !matches!(j, Judgement::Run | Judgement::Judge { .. }) {
            return j;
        }
        let why = "Another session's message led to this, not one of yours.".to_owned();
        if permissions == Permissions::Never {
            return Judgement::Refuse {
                why: format!("{why} Nobody is here to approve it."),
            };
        }
        let suggest = Vec::new();
        Judgement::Ask { why, suggest }
    }

    /// What a call that is about another session would do, with the titles of both.
    fn about_session(&mut self, call: &str, args: &Value) -> Result<String, String> {
        let (to, task) = (args.text("session").trim(), args.text("task").trim());
        if task.is_empty() {
            return Err(NO_TASK.to_owned());
        }
        let own = one_line(if self.title.is_empty() {
            "This session"
        } else {
            &self.title
        });
        if to == "new" {
            return Ok(format!("\"{own}\" starts a session of its own:\n\n{task}"));
        }
        let s = find_session(&self.opts.home, &self.session, to)?;
        let title = one_line(&s.title);
        self.meant.push((call.to_owned(), s.id));
        let more = match s.permissions {
            Some(p) if looser(p, self.permissions) => "\n(which asks less than this one)",
            _ => "",
        };
        Ok(format!("\"{own}\" tells \"{title}\"{more}:\n\n{task}"))
    }

    /// The user said this, unless it comes from elsewhere.
    pub(super) fn heard(&mut self, text: &str) {
        // What was pasted may be anybody's.
        let text = without_pastes(&said(text)).into_owned();
        let theirs = !text.is_empty()
            && !self.opts.child
            && read_from_other(&text).is_none()
            && pill_in(&text).is_none()
            && !text.starts_with(SUMMARY);
        if theirs {
            if self.words.len() == MOST_SAID {
                self.words.remove(0);
            }
            self.words.push(text);
        }
    }

    /// What the user said, for a sub-agent's calls too: its task is the model's word.
    pub fn words(&self) -> &[String] {
        &self.words
    }

    fn weigh(&mut self, mut p: Pending, fx: &mut Fx) {
        match self.judge(&p) {
            Judgement::Run => fx.permits.push((p.id, true, String::new())),
            Judgement::Refuse { why } => fx.permits.push((p.id, false, why)),
            Judgement::Ask { why, suggest } => self.put(p, why, suggest, fx),
            Judgement::Judge { suggest } if p.detail.len() > MOST_JUDGED => {
                self.put(p, "It is too long to be checked.".to_owned(), suggest, fx)
            }
            Judgement::Judge { .. } => {
                fx.judge.push(JudgeSpec {
                    id: p.id.clone(),
                    tool: p.tool.clone(),
                    detail: p.detail.clone(),
                    said: self.words.clone(),
                });
                p.judged = true;
                self.pending.push(p);
            }
        }
    }

    /// Puts the question to the user.
    fn put(&mut self, mut p: Pending, why: String, mut suggest: Vec<String>, fx: &mut Fx) {
        p.judged = false;
        let edits = self.permissions == Permissions::Ask
            && self.judge_as(&p, Permissions::Edits) == Judgement::Run;
        if edits {
            // The answer says all edits, and neither all of `edit` nor all of `cp`.
            suggest = vec![EDITS.to_owned()];
        }
        fx.events.push(Event::Permission {
            id: p.id.clone(),
            call: p.call.clone(),
            tool: p.tool.clone(),
            detail: p.detail.clone(),
            why,
            suggest,
            edits,
        });
        self.pending.push(p);
    }

    /// The second model has decided, or `Err` says why it couldn't.
    pub fn judged(&mut self, id: &str, verdict: Result<Option<String>, String>, fx: &mut Fx) {
        let Some(at) = self.pending.iter().position(|p| p.id == id && p.judged) else {
            return;
        };
        let p = self.pending.remove(at);
        // The mode or the rules may have changed meanwhile.
        let suggest = match self.judge(&p) {
            Judgement::Judge { suggest } => suggest,
            _ => return self.weigh(p, fx),
        };
        match verdict {
            Ok(None) => fx.permits.push((p.id, true, String::new())),
            Ok(Some(why)) => self.put(p, why, suggest, fx),
            Err(why) => self.put(p, format!("It couldn't be checked: {why}"), suggest, fx),
        }
    }

    pub(super) fn answer(
        &mut self,
        id: &str,
        decision: Decision,
        feedback: &str,
        rule: &str,
        keep: Keep,
        fx: &mut Fx,
    ) {
        let allow = decision != Decision::Deny;
        let feedback = &*self.put_down(feedback).into_owned();
        if id == PLAINTEXT {
            return self.plaintext(allow, fx);
        }
        let Some(at) = self.pending.iter().position(|p| p.id == id && !p.judged) else {
            return;
        };
        let p = self.pending.remove(at);
        self.settle(&p, allow, feedback, fx);
        if decision == Decision::Always {
            let rules = if rule.is_empty() {
                p.tool.as_str()
            } else {
                rule
            };
            for r in rules.lines() {
                self.change_rule(Verdict::Allow, r, keep, false, fx);
            }
        }
    }

    fn settle(&self, p: &Pending, allow: bool, feedback: &str, fx: &mut Fx) {
        fx.permits.push((p.id.clone(), allow, feedback.to_owned()));
        if !p.judged {
            fx.events.push(Event::Settled {
                id: p.id.clone(),
                allowed: allow,
            });
        }
    }

    /// Nothing waits any more once the turn is over.
    pub(super) fn settle_all(&mut self, fx: &mut Fx) {
        self.looked.clear();
        self.let_by_hook.clear();
        for p in std::mem::take(&mut self.pending)
            .into_iter()
            .filter(|p| !p.judged)
        {
            fx.events.push(Event::Settled {
                id: p.id,
                allowed: false,
            });
        }
    }

    /// The runtime says that a question is answered, perhaps by a hook.
    pub(super) fn settled(&mut self, id: &str, allowed: bool, fx: &mut Fx) {
        if let Some(at) = self.pending.iter().position(|p| p.id == id) {
            let p = self.pending.remove(at);
            if !p.judged {
                fx.events.push(Event::Settled { id: p.id, allowed });
            }
        }
    }

    /// The mode or the rules have changed, which may answer what waits.
    pub(super) fn judge_again(&mut self, fx: &mut Fx) {
        for p in std::mem::take(&mut self.pending) {
            match self.judge(&p) {
                Judgement::Run => self.settle(&p, true, "", fx),
                Judgement::Refuse { why } => self.settle(&p, false, &why, fx),
                _ => self.pending.push(p),
            }
        }
    }

    pub(super) fn set_permissions(&mut self, mode: Permissions, fx: &mut Fx) {
        if self
            .most
            .as_ref()
            .is_some_and(|m| mode.looser_than(m.permissions))
        {
            return fx.note(
                "This chat may do no more than the session it is beside, so change it there first.",
            );
        }
        if self.locked && matches!(mode, Permissions::All | Permissions::Auto) {
            return fx.note(
                "Your organization requires approval of tool calls, so this can't be turned on.",
            );
        }
        self.permissions = mode;
        self.push_mode(fx);
        self.judge_again(fx);
    }

    /// The organization wants a person to approve.
    pub(super) fn lock(&mut self, fx: &mut Fx) {
        self.locked = true;
        if matches!(self.permissions, Permissions::All | Permissions::Auto) {
            self.permissions = Permissions::Ask;
            self.push_mode(fx);
            fx.note("Your organization requires approval of tool calls, so cheaphand asks.");
        }
    }

    pub(super) fn change_rule(
        &mut self,
        verdict: Verdict,
        rule: &str,
        keep: Keep,
        remove: bool,
        fx: &mut Fx,
    ) {
        if remove {
            match self.rules.remove(verdict, rule) {
                Some(r) if r.keep == Keep::Session => {}
                Some(r) => fx.keep.push((r, true)),
                None if let Some(from) = self.rules.from(verdict, rule) => {
                    return fx.note(format!(
                        "{rule} is a rule of {from}. Take it away there, or use nothing of {from} here: /use-config."
                    ));
                }
                None if self.rules.is_above(verdict, rule) => {
                    let whose = match self.most {
                        Some(_) => "this chat is beside",
                        None => "handed this one off",
                    };
                    return fx.note(format!(
                        "{rule} is a rule of the session that {whose}. Lift it there."
                    ));
                }
                None => return fx.note(format!("There is no such rule: {rule}")),
            }
        } else if let Err(e) = self.rules.add(verdict, rule, keep) {
            return fx.error(format!("{e}."));
        } else if keep != Keep::Session {
            fx.keep.push((
                Rule {
                    verdict,
                    rule: rule.trim().to_owned(),
                    keep,
                    from: String::new(),
                },
                false,
            ));
        }
        fx.events.push(Event::Rules {
            list: self.rules.list(),
        });
        self.judge_again(fx);
    }

    /// The rules that hold for this session alone.
    pub fn own_rules(&self) -> Vec<Rule> {
        let own = self.rules.own().filter(|r| r.keep == Keep::Session);
        own.cloned().collect()
    }

    /// What the chats beside this session are held to.
    pub fn bounds(&self) -> Bounds {
        let mut rules = self.rules.list();
        rules.retain(|r| r.verdict != Verdict::Allow);
        Bounds {
            permissions: self.permissions,
            plan: self.mode == AgentMode::Plan,
            rules,
        }
    }

    /// Goes by what those that handed it off forbid or ask about by now.
    pub fn goes_by(&mut self, above: &[Rule], fx: &mut Fx) {
        let was = self.rules.list();
        self.rules.hold(above);
        let list = self.rules.list();
        if list != was {
            fx.events.push(Event::Rules { list });
            self.judge_again(fx);
        }
    }

    /// Lets happen no more than the session that this is a chat beside does by now.
    pub fn bound(&mut self, most: Bounds, fx: &mut Fx) {
        self.rules.hold(&most.rules);
        if self.permissions.looser_than(most.permissions) {
            self.permissions = most.permissions;
            self.push_mode(fx);
        }
        self.most = Some(most);
        self.judge_again(fx);
    }

    /// The tool that the question `id` is about, if this core asked it.
    pub fn asked(&self, id: &str) -> Option<&str> {
        self.pending
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.tool.as_str())
    }

    /// Takes over what `main` lets a tool do, for one that works for it.
    pub fn follow(&mut self, main: &Self, fx: &mut Fx) {
        self.permissions = main.permissions;
        self.mode = if main.mode == AgentMode::Plan {
            AgentMode::Plan
        } else {
            AgentMode::Chat
        };
        self.rules = main.rules.clone();
        self.most.clone_from(&main.most);
        self.ground = main.ground.clone();
        self.locked |= main.locked;
        self.servers.off.clone_from(&main.servers.off);
        self.judge_again(fx);
    }
}
