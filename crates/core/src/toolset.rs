//! The tools that a profile gives a session.

use std::sync::Arc;

use copilot_sdk::types::{DeferMode, Tool};
use serde_json::{Map, Value, json};

use crate::json::Json;
use crate::mcp::ServersOff;
use crate::profile::{CustomTool, Profile};
use crate::prompt;
use crate::text::cut;

/// The tool with which the agent of a session that has an intent says how far it is.
const PROGRESS: &str = "progress";

/// Who does what the model asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Doer {
    Bash,
    Agent,
    Ask,
    File,
    /// Looks into other sessions.
    Sessions,
    /// Whoever keeps the intents of the sessions.
    Progress,
    Custom(Arc<CustomTool>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Toolset {
    own: Vec<(String, Doer)>,
    /// Tools of the runtime that the settings name.
    builtins: Vec<String>,
    /// Those that the profile names, which the runtime has to have.
    named: Vec<String>,
    /// MCP servers with their tools, `*` for all; `None` for every server there is.
    mcp: Option<Vec<(String, String)>>,
    /// The tool `agent` can start sessions, and send them messages.
    pub sessions: bool,
}

impl Toolset {
    /// `agents` and `questions` say whether those tools can be had at all, and `more` names tools
    /// of the runtime that every profile gets.
    pub fn of(
        p: &Profile,
        custom: &[Arc<CustomTool>],
        agents: bool,
        questions: bool,
        more: &[String],
    ) -> Self {
        let mut s = Self {
            builtins: more.to_vec(),
            mcp: Some(Vec::new()),
            ..Self::default()
        };
        for t in &p.tools {
            // One of the user's own takes the place of any other with its name.
            if let Some(c) = custom.iter().find(|c| c.name == *t) {
                s.add(t, Doer::Custom(c.clone()));
                continue;
            }
            match t.as_str() {
                "bash" => s.add(t, Doer::Bash),
                "read" | "edit" | "write" => s.add(t, Doer::File),
                "agent" if agents => s.add(t, Doer::Agent),
                "ask" if questions => s.add(t, Doer::Ask),
                "sessions" => s.add(t, Doer::Sessions),
                "agent" | "ask" => {}
                "custom" => {
                    for c in custom {
                        s.add(&c.name, Doer::Custom(c.clone()));
                    }
                }
                "mcp" => s.mcp = None,
                _ => match t.split_once('/') {
                    Some((server, tool)) => {
                        if let Some(list) = &mut s.mcp {
                            list.push((server.to_owned(), tool.to_owned()));
                        }
                    }
                    None => s.named.push(t.clone()),
                },
            }
        }
        s
    }

    fn add(&mut self, name: &str, by: Doer) {
        if self.doer(name).is_none() {
            self.own.push((name.to_owned(), by));
        }
    }

    /// Adds the tool that goes with an intent in the tree. It has to be there, so none of the user's
    /// own takes its place.
    pub fn serve(&mut self) {
        self.own.retain(|(n, _)| n != PROGRESS);
        self.own.push((PROGRESS.to_owned(), Doer::Progress));
    }

    /// Takes away what cheaphand does under this name.
    pub fn without(&mut self, by: &Doer) {
        self.own.retain(|(_, d)| d != by);
    }

    pub fn doer(&self, name: &str) -> Option<&Doer> {
        self.own.iter().find(|(n, _)| n == name).map(|(_, d)| d)
    }

    pub fn has_agent(&self) -> bool {
        self.own.iter().any(|(_, d)| *d == Doer::Agent)
    }

    /// Tools of the runtime to offer.
    pub fn builtins(&self) -> impl Iterator<Item = &String> {
        self.builtins.iter().chain(&self.named)
    }

    /// Those of them that have to be there.
    pub fn named(&self) -> &[String] {
        &self.named
    }

    /// The servers that it names one by one.
    pub fn named_servers(&self) -> Vec<&str> {
        let mut out: Vec<_> = { self.mcp.iter().flatten() }
            .map(|s| s.0.as_str())
            .collect();
        out.dedup();
        out
    }

    /// The servers of `all` that it gets, with the tools it gets of each, or what is wrong. One that
    /// the user turned off needn't be there.
    pub fn servers(
        &self,
        all: &Map<String, Value>,
        off: &ServersOff,
    ) -> Result<Map<String, Value>, String> {
        let Some(list) = &self.mcp else {
            return Ok(all.clone());
        };
        let mut out = Map::new();
        for (server, tool) in list {
            let Some(s) = all.get(server) else {
                if off.has(server) {
                    continue;
                }
                return Err(format!("names the MCP server {server}, which isn't set up"));
            };
            let s = out.entry(server.clone()).or_insert_with(|| {
                let mut s = s.clone();
                s["tools"] = json!([]);
                s
            });
            if let Some(tools) = s["tools"].as_array_mut() {
                tools.push(json!(tool));
            }
        }
        for (name, s) in &mut out {
            // All of its tools are those that its own settings let through.
            if s.list("tools").iter().any(|t| t == "*") {
                *s = all.get(name).cloned().unwrap_or_default();
            }
        }
        Ok(out)
    }

    /// One line for each tool, for a prompt.
    pub fn lines(&self) -> String {
        let line = |(name, by): &(String, Doer)| {
            let what = match (name.as_str(), by) {
                (_, Doer::Custom(c)) => cut(c.description.lines().next().unwrap_or_default(), 160),
                (_, Doer::Bash) => "run commands, such as ls, rg, git and the tests".to_owned(),
                (_, Doer::Agent) => "hand a separate task to a sub-agent".to_owned(),
                (_, Doer::Ask) => "ask the user something that is theirs to decide".to_owned(),
                (_, Doer::Sessions) => "find or read what was said in other sessions".to_owned(),
                (_, Doer::Progress) => {
                    "say how far you are with the intent, and that it is done".to_owned()
                }
                ("read", _) => "see what is in a file, or look at a picture".to_owned(),
                ("edit", _) => "replace exact text in a file".to_owned(),
                _ => "make a new file, or replace all of one".to_owned(),
            };
            format!("- {name}: {what}")
        };
        self.own.iter().map(line).collect::<Vec<_>>().join("\n")
    }

    /// The tools that cheaphand runs, as the model sees them. `timeout` is that of a command.
    pub fn declared(&self, timeout: u64) -> Vec<Tool> {
        self.own
            .iter()
            .map(|(name, by)| {
                let mut t = declare(name, by, timeout);
                if self.sessions && *by == Doer::Agent {
                    let session = json!({"type": "string", "description": prompt::SESSION});
                    if let Some(p) = t.parameters.get_mut("properties") {
                        p["session"] = session;
                    }
                }
                t
            })
            .collect()
    }
}

fn declare(name: &str, by: &Doer, timeout: u64) -> Tool {
    let text = || json!({"type": "string"});
    let number = |what: &str| json!({"type": "integer", "description": what});
    let (about, properties, required): (&str, Value, &[&str]) = match (name, by) {
        (_, Doer::Custom(c)) => return tool(name, &c.description, c.parameters.clone()),
        (_, Doer::Bash) => (
            prompt::BASH,
            json!({"command": text(), "timeout": number(&format!("seconds, default {timeout}")), "background": {"type": "boolean"}}),
            &["command"],
        ),
        (_, Doer::Agent) => (
            prompt::AGENT,
            json!({
                "title": {"type": "string", "description": "5 words"},
                "task": text(),
                "agent": {"type": "string", "description": "if one fits"},
                "model": {"type": "string", "description": "if the user named it"},
                "background": {"type": "boolean"},
            }),
            &["task"],
        ),
        // What a question has stands in words, since a schema of it costs three times as much with
        // every request. One that is given without the list is understood as well.
        (_, Doer::Ask) => (
            prompt::ASK,
            json!({"questions": {"type": "array", "items": {"type": "object"}, "description": "each {title, question, choices, pickMany}"}}),
            &[],
        ),
        (_, Doer::Sessions) => {
            let said = |what| json!({"type": "string", "description": what});
            (
                prompt::SESSIONS,
                json!({"find": said(prompt::FIND), "session": said(prompt::PLACE)}),
                &[],
            )
        }
        (_, Doer::Progress) => {
            let step = json!({"type": "object", "properties": {"text": text(), "state": {"type": "string", "enum": ["open", "doing", "done"]}}, "required": ["text", "state"]});
            let later = json!({"type": "object", "properties": {"title": text(), "intent": {"type": "string", "description": "what done means, if that is clear"}, "open": {"type": "string", "description": "what is known, and what has to be found out first"}}, "required": ["title"]});
            (
                prompt::PROGRESS,
                json!({"steps": {"type": "array", "items": step}, "link": text(), "later": later, "done": text()}),
                &[],
            )
        }
        ("read", _) => (
            prompt::READ,
            json!({"path": text(), "offset": number("the first line, from 1"), "limit": number("how many lines")}),
            &["path"],
        ),
        ("edit", _) => {
            let one = json!({"type": "object", "properties": {"old": text(), "new": text()}, "required": ["old", "new"]});
            (
                prompt::EDIT,
                json!({"path": text(), "edits": {"type": "array", "items": one}}),
                // The runtime turns a call down that lacks what is required here, before it is seen
                // that a single change was given without a list.
                &["path"],
            )
        }
        _ => (
            prompt::WRITE,
            json!({"path": text(), "content": text()}),
            &["path", "content"],
        ),
    };
    let mut takes = json!({"type": "object", "properties": properties});
    if !required.is_empty() {
        takes["required"] = json!(required);
    }
    tool(name, about, takes)
}

fn tool(name: &str, description: &str, parameters: Value) -> Tool {
    Tool::new(name)
        .with_description(description)
        .with_parameters(parameters)
        .with_overrides_built_in_tool(true)
        .with_defer(DeferMode::Never)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn custom(name: &str) -> Arc<CustomTool> {
        Arc::new(CustomTool {
            name: name.into(),
            description: "Ships it.\nReally.".into(),
            parameters: json!({"type": "object", "properties": {}}),
            command: "c".into(),
            timeout: None,
            path: PathBuf::new(),
        })
    }

    fn of(tools: &[&str], own: &[Arc<CustomTool>], agents: bool) -> Toolset {
        let p = Profile {
            tools: tools.iter().map(|t| (*t).to_owned()).collect(),
            ..Profile::default()
        };
        Toolset::of(&p, own, agents, true, &["web_fetch".to_owned()])
    }

    fn names(s: &Toolset) -> Vec<String> {
        s.declared(9).into_iter().map(|t| t.name).collect()
    }

    #[test]
    fn a_profile_names_its_tools() {
        let own = [custom("deploy"), custom("read")];
        let s = of(
            &["bash", "read", "agent", "ask", "custom", "grep"],
            &own,
            true,
        );
        assert_eq!(names(&s), ["bash", "read", "agent", "ask", "deploy"]);
        assert!(
            matches!(s.doer("read"), Some(Doer::Custom(_))),
            "it took the place"
        );
        assert_eq!(s.builtins().collect::<Vec<_>>(), ["web_fetch", "grep"]);
        assert_eq!(s.named(), ["grep"]);
        let s = of(&["bash", "deploy", "agent"], &own, false);
        assert_eq!(names(&s), ["bash", "deploy"]);
        assert!(
            s.lines().ends_with("\n- deploy: Ships it."),
            "{}",
            s.lines()
        );
        assert!(!s.has_agent());
    }

    #[test]
    fn a_session_with_an_intent_has_one_small_tool_more() {
        let mut s = of(&["bash", "custom"], &[custom(PROGRESS)], true);
        s.serve();
        assert_eq!(s.doer(PROGRESS), Some(&Doer::Progress));
        let t = s.declared(9).pop().unwrap();
        assert_eq!(t.name, PROGRESS);
        let schema = serde_json::to_string(&t.parameters).unwrap();
        let size = prompt::tokens_of(&(t.name + &t.description + &schema));
        assert!(size < 260, "it takes {size} tokens");
    }

    #[test]
    fn servers_are_all_or_those_that_are_named() {
        let all = json!({"a": {"command": "x"}, "b": {"command": "y", "tools": ["p", "q"]}});
        let all = all.as_object().unwrap();
        let off = |n: &str| ServersOff {
            names: vec![n.to_owned()],
            ..ServersOff::default()
        };
        let get = |t: &[&str]| of(t, &[], true).servers(all, &off("d")).map(Value::Object);
        assert_eq!(get(&["mcp"]), Ok(Value::Object(all.clone())));
        assert_eq!(get(&["bash"]), Ok(json!({})));
        assert_eq!(
            get(&["a/s", "a/t", "b/*"]),
            Ok(json!({"a": {"command": "x", "tools": ["s", "t"]}, "b": all["b"]}))
        );
        assert!(
            get(&["c/*"])
                .unwrap_err()
                .contains("server c, which isn't set up")
        );
        // One that is off may not even be set up, and one that is there can be turned on again.
        assert_eq!(get(&["bash", "d/*"]), Ok(json!({})));
        let got = of(&["a/s"], &[], true).servers(all, &off("a")).unwrap();
        assert_eq!(got["a"]["tools"], json!(["s"]));
    }
}
