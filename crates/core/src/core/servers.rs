//! The MCP servers of a session: how they are, and which the user turned off. That is up to the
//! settings, which the engine reads. The engine also starts them, once the model uses one.

use std::collections::HashMap;
use std::sync::Arc;

use cheaphand_protocol::{Event, McpServer};
use serde_json::Value;

use super::{Core, Fx};
use crate::json::Json;
use crate::mcp::ServersOff;
use crate::served::{Served, Wish};
use crate::toolset::{Doer, SERVERS};

const OFF: &str = "disabled";
/// It starts when it is used.
const UNUSED: &str = "unused";
/// Signs in to a server, which has to have been started for that.
pub(crate) const LOGIN_TO: &str = "session.mcp.oauth.login";

#[derive(Debug, Default)]
pub(crate) struct Servers {
    pub off: ServersOff,
    /// Those that the session has, on or off, and how each is.
    all: Vec<Arc<Served>>,
    there: Vec<McpServer>,
    /// What was told of each that isn't as it should be.
    told: HashMap<String, String>,
}

impl Servers {
    /// The session is opened with these. How one is that was there before is still known.
    pub fn begin(&mut self, all: &[Arc<Served>]) {
        let new = |s: &Arc<Served>| {
            let known = self.there.iter().find(|t| t.name == s.name).cloned();
            known.unwrap_or_else(|| McpServer {
                name: s.name.clone(),
                status: UNUSED.to_owned(),
                tools: s.names(),
                ..McpServer::default()
            })
        };
        self.there = all.iter().map(new).collect();
        self.all = all.to_vec();
    }
}

impl Core {
    /// What a call of one of the servers' tools wants, or `None` for any other tool.
    pub(super) fn wish(&self, tool: &str, args: &Value) -> Option<Wish> {
        match self.tools.doer(tool)? {
            Doer::Servers(_) => Some(Wish::read(args, &self.servers.all)),
            Doer::Served(t) => Some(Wish {
                server: t.server.name.clone(),
                tool: t.tool.text("name").to_owned(),
                args: Some(args.clone()),
            }),
            _ => None,
        }
    }

    /// The server of this name, as it was known when the session was opened.
    fn served(&self, name: &str) -> Option<&Arc<Served>> {
        self.servers.all.iter().find(|s| s.name == name)
    }

    /// Whether a rule says that this never runs, whoever else lets it.
    pub fn forbids_served(&self, w: &Wish) -> Option<String> {
        if self.servers.off.has(&w.server) {
            return Some("The user turned this MCP server off.".to_owned());
        }
        let tool = format!("{}/{}", w.server, w.tool);
        let why = self.rules.forbids(&tool, "")?;
        Some(format!("not run: {why}"))
    }

    /// The tool that a wish is about, as rules name it, where the user is to be asked before a hook of
    /// the server's own session can let it run: a rule says so, or nobody can say that none does.
    pub(super) fn is_asked_for(&self, w: &Wish) -> Option<String> {
        w.args.as_ref()?;
        let tool = format!("{}/{}", w.server, w.tool);
        let asked = self.rules.is_asked_about(&tool, "") || self.rules.unsure(&tool, "").is_some();
        asked.then_some(tool)
    }

    /// Whether the model has no way to one that is on.
    pub fn lacks_a_server(&self) -> bool {
        // By the one tool it can call any.
        if self.tools.doer(SERVERS).is_some() {
            return false;
        }
        let on = |s: &&Arc<Served>| !self.servers.off.has(&s.name);
        let has =
            |s: &Arc<Served>| s.is_known() && s.names().is_empty() || self.tools.lists(&s.name);
        self.servers.all.iter().filter(on).any(|s| !has(s))
    }

    /// Only these are off from now on.
    pub fn turn_off(&mut self, off: ServersOff) {
        self.servers.off = off;
    }

    /// The user turned `name` on or off, or with an empty name all of them.
    pub(super) fn switch_server(&mut self, name: &str, on: bool, fx: &mut Fx) {
        if on {
            let s = &mut self.servers;
            let tried = |t: &&mut McpServer| t.name == name || name.is_empty();
            for t in s.there.iter_mut().filter(tried) {
                if ["failed", "needs-auth"].contains(&t.status.as_str()) {
                    UNUSED.clone_into(&mut t.status);
                    t.error.clear();
                }
            }
            let known = s.there.iter().any(|t| t.name == name);
            // What the model was told of them in the beginning stands.
            let told = self.tools.doer(SERVERS);
            if let (Some(Doer::Servers(told)), Some(new)) = (told, self.served(name)) {
                let line = new.line();
                if !told.contains(&line) {
                    let news = format!("The tool {SERVERS} has one more server:\n{line}");
                    self.notices.push(news);
                }
            }
            let s = &self.servers;
            if self.ready && !name.is_empty() && !s.off.has(name) && !known {
                fx.note(format!(
                    "{name} is on. Sessions opened from now on have it where it is set up."
                ));
            }
        }
        self.tell_servers(fx);
    }

    /// Says how they are, and which are off.
    pub(super) fn tell_servers(&self, fx: &mut Fx) {
        let s = &self.servers;
        let mut list = s.there.clone();
        for name in &s.off.names {
            if !list.iter().any(|m| m.name == *name) {
                list.push(McpServer {
                    name: name.clone(),
                    ..McpServer::default()
                });
            }
        }
        for m in &mut list {
            m.off = s.off.by_itself(&m.name);
            if s.off.has(&m.name) {
                OFF.clone_into(&mut m.status);
                m.error.clear();
            }
        }
        fx.events.push(Event::Mcp {
            list,
            off: s.off.all,
        });
    }

    /// One is some other way now. What the user has to know of that is told once, and not each time
    /// that it is said.
    pub fn server_is(&mut self, data: &Value, fx: &mut Fx) {
        let (name, error) = (data.text("serverName"), data.text("error"));
        if self.servers.off.has(name) {
            return;
        }
        let Some(t) = self.servers.there.iter_mut().find(|t| t.name == name) else {
            return;
        };
        let text = match data.text("status") {
            "failed" if error.is_empty() => format!("The MCP server {name} failed to start."),
            "failed" => format!("The MCP server {name} failed: {error}"),
            "needs-auth" => format!("The MCP server {name} needs a sign-in: /mcp login {name}"),
            // The runtime forgets one that failed.
            "stopped" | "not_configured" if t.status != "failed" => {
                UNUSED.clone_into(&mut t.status);
                return;
            }
            is @ ("pending" | "connected") => {
                if data["signedIn"].as_bool() == Some(true) {
                    fx.note(format!("The MCP server {name} is signed in."));
                }
                is.clone_into(&mut t.status);
                if is == "connected" {
                    t.error.clear();
                    self.servers.told.remove(name);
                }
                return;
            }
            _ => return,
        };
        data.text("status").clone_into(&mut t.status);
        error.clone_into(&mut t.error);
        // An earlier session told it.
        let before = data["before"].as_bool() == Some(true);
        let told = self.servers.told.insert(name.to_owned(), text.clone());
        if !before && told.as_ref() != Some(&text) {
            fx.note(text);
        }
    }

    /// These are the tools of one by now.
    pub fn server_has(&mut self, name: &str, tools: Vec<String>) {
        if let Some(t) = self.servers.there.iter_mut().find(|t| t.name == name) {
            t.tools = tools;
        }
    }
}
