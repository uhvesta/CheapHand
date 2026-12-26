//! The tools that a profile gives a session.

use std::sync::Arc;

use copilot_sdk::types::{DeferMode, Tool};
use serde_json::{Map, Value, json};

use crate::json::Json;
use crate::mcp::ServersOff;
use crate::profile::{CustomTool, Profile};
use crate::prompt;
use crate::served::{Served, about_all};
use crate::text::{cut, one_line};

/// The tool with which the agent of a session that has an intent says how far it is.
const PROGRESS: &str = "progress";
/// The tool that stands for those of all MCP servers. No other can have the name.
pub(crate) const SERVERS: &str = "mcp";
/// What it takes in every request besides what it says of the servers, in bytes.
const SERVERS_TAKE: usize = 120;

/// Who does what the model asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Doer {
    Bash,
    Agent,
    Ask,
    File,
    /// Whoever keeps the intents of the sessions.
    Progress,
    Custom(Arc<CustomTool>),
    /// An MCP server, one of those that this one tool stands for: with what it says of them.
    Servers(Arc<str>),
    /// The same for one tool of one server, which is told as it is.
    Served(Arc<OfServer>),
}

impl Doer {
    /// Whether it goes to an MCP server.
    pub fn is_served(&self) -> bool {
        matches!(self, Self::Servers(_) | Self::Served(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OfServer {
    pub server: Arc<Served>,
    pub tool: Value,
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
    /// It can name one of those that there are.
    pub agents: bool,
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

    /// Offers the tools of these MCP servers, by one tool that stands for all of them, or each as it
    /// is, with `listed` or where that takes no more. One that never ran has none to list. It stays like that from then on, since
    /// all that was said comes after it, and would be read anew with it.
    pub fn offer(&mut self, mut servers: Vec<Arc<Served>>, listed: bool) {
        if self.own.iter().any(|(_, d)| d.is_served()) {
            return;
        }
        let about = about_all(&servers);
        let whole = |s: &Arc<Served>| s.tools().map(|t| t.to_string().len()).sum::<usize>();
        let small = servers.iter().all(|s| s.is_known())
            && servers.iter().map(whole).sum::<usize>() < about.len() + SERVERS_TAKE;
        if listed || small {
            for server in servers.extract_if(.., |s| s.is_known()) {
                for tool in server.tools() {
                    let name = name_of(&server.name, tool.text("name"));
                    let (server, tool) = (server.clone(), tool.clone());
                    self.add(&name, Doer::Served(Arc::new(OfServer { server, tool })));
                }
            }
        }
        if !servers.is_empty() {
            // Those that are listed need no line.
            self.add(SERVERS, Doer::Servers(about_all(&servers).into()));
        }
    }

    /// Whether it has the tools of this server one by one.
    pub fn lists(&self, server: &str) -> bool {
        let is = |d: &Doer| matches!(d, Doer::Served(t) if t.server.name == server);
        self.own.iter().any(|(_, d)| is(d))
    }

    /// They are offered anew the next time.
    pub fn offers_anew(&mut self) {
        self.own.retain(|(_, d)| !d.is_served());
    }

    /// Whether it gets whatever MCP server there is.
    pub fn has_all_servers(&self) -> bool {
        self.mcp.is_none()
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

    /// The servers that it gets, each with a tool or `*`, or `None` for all.
    pub fn served(&self) -> Option<&[(String, String)]> {
        self.mcp.as_deref()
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
                (_, Doer::Servers(_)) => "use a tool of an MCP server".to_owned(),
                (_, Doer::Served(t)) => cut(&one_line(t.tool.text("description")), 160),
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
                if *by == Doer::Agent
                    && let Some(p) = t.parameters.get_mut("properties")
                {
                    if self.agents {
                        p["agent"] = json!({"type": "string", "description": "if one fits"});
                    }
                    if self.sessions {
                        p["session"] = json!({"type": "string", "description": prompt::SESSION});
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
        (_, Doer::Served(t)) => {
            let takes = match t.tool.at("inputSchema") {
                Value::Null => json!({"type": "object", "properties": {}}),
                takes => takes.clone(),
            };
            return tool(name, t.tool.text("description"), takes);
        }
        (_, Doer::Servers(about)) => (
            about,
            json!({"server": text(), "tool": text(), "args": {"type": "object"}}),
            &[],
        ),
        (_, Doer::Bash) => (
            prompt::BASH,
            json!({"command": text(), "timeout": number(&format!("seconds, default {timeout}")), "background": {"type": "boolean"}}),
            &["command"],
        ),
        (_, Doer::Agent) => (
            prompt::AGENT,
            json!({
                "title": text(),
                "task": text(),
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
        (_, Doer::Progress) => {
            let list = |what: &str| json!({"type": "array", "items": {"type": "object"}, "description": what});
            let later = json!({"type": "object", "description": "{title, intent: what done means, or open: what has to be found out first}"});
            (
                prompt::PROGRESS,
                json!({"steps": list("all of them each time: {text, state: open, doing or done}"), "link": text(), "later": later, "done": text()}),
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

/// The name of a server's tool among all others, as the runtime makes it too.
fn name_of(server: &str, tool: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let all = format!("{server}-{tool}");
    let all = all.chars().map(|c| if plain(c) { c } else { '_' });
    all.take(64).collect()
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
