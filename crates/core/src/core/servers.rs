//! The MCP servers of a session: how they are, and which the user turned off. That is up to the
//! settings, which the engine reads; here the runtime is made to go by them.

use std::collections::{HashMap, HashSet};

use cheaphand_protocol::{Event, McpServer};
use serde_json::{Value, json};

use super::{Ask, Core, Fx};
use crate::json::Json;
use crate::mcp::ServersOff;

/// How often an MCP server that ended is started again.
const MOST_FALLS: u32 = 3;

const OFF: &str = "disabled";

#[derive(Debug, Default)]
pub(crate) struct Servers {
    pub off: ServersOff,
    /// Those that the runtime has, by name, and whether each is on there.
    there: Vec<(String, bool)>,
    /// Those that are being turned on or off. The runtime answers calls in no order, so the next one
    /// for a server waits for the last.
    moving: HashSet<String>,
    /// What was told of each that isn't there.
    told: HashMap<String, String>,
    /// How often each of them ended by itself.
    fallen: HashMap<String, u32>,
}

impl Servers {
    /// The session is opened with these.
    pub fn begin(&mut self, names: impl Iterator<Item = String>) {
        self.there = names.map(|n| (n.clone(), !self.off.has(&n))).collect();
        self.moving.clear();
    }

    pub fn is_moving(&self) -> bool {
        !self.moving.is_empty()
    }

    pub fn any_on(&self) -> bool {
        self.there.iter().any(|t| t.1)
    }
}

fn mcp_server(s: &Value) -> McpServer {
    let name = if s.text("name").is_empty() {
        s.text("serverName")
    } else {
        s.text("name")
    };
    McpServer {
        name: name.to_owned(),
        status: s.text("status").to_owned(),
        error: s.text("error").to_owned(),
        ..McpServer::default()
    }
}

impl Core {
    /// Only these are off from now on.
    pub fn turn_off(&mut self, off: ServersOff, fx: &mut Fx) {
        self.servers.off = off;
        self.settle_servers(fx);
    }

    /// Turns those on and off in the runtime that aren't as the user has them.
    pub(super) fn settle_servers(&mut self, fx: &mut Fx) {
        if !self.ready {
            return;
        }
        let s = &mut self.servers;
        let mut calls = Vec::new();
        for (name, is) in &mut s.there {
            let on = !s.off.has(name);
            if on != *is && s.moving.insert(name.clone()) {
                *is = on;
                calls.push((name.clone(), on));
            }
        }
        for (name, on) in calls {
            self.move_server(name, on, fx);
        }
    }

    fn move_server(&self, name: String, on: bool, fx: &mut Fx) {
        let method = if on {
            "session.mcp.enable"
        } else {
            "session.mcp.disable"
        };
        let params = self.of(json!({"serverName": name}));
        // One that can't start says so itself.
        fx.call(method, params, Ask::McpSwitch { name, told: !on });
    }

    pub(super) fn server_switched(&mut self, name: &str, fx: &mut Fx) {
        self.servers.moving.remove(name);
        self.settle_servers(fx);
    }

    /// The user turned `name` on or off, or with an empty name all of them.
    pub(super) fn switch_server(&mut self, name: &str, on: bool, fx: &mut Fx) {
        if on {
            let s = &mut self.servers;
            let again = |n: &String| !name.is_empty() && n != name;
            s.told.retain(|n, _| again(n));
            s.fallen.retain(|n, _| again(n));
            let known = s.there.iter().any(|t| t.0 == name);
            if self.ready && !name.is_empty() && !s.off.has(name) {
                if !known {
                    fx.note(format!(
                        "{name} is on. Sessions opened from now on start it where it is set up."
                    ));
                } else if s.moving.insert(name.to_owned()) {
                    // It is on already, and is tried again.
                    self.move_server(name.to_owned(), true, fx);
                }
            }
        }
        self.tell_servers(fx);
    }

    /// Says how they are.
    pub(super) fn tell_servers(&mut self, fx: &mut Fx) {
        if self.ready {
            let list = Ask::Mcp { show: true };
            return fx.call("session.mcp.list", self.of(json!({})), list);
        }
        self.told_servers(&Value::Null, fx);
    }

    /// Tells of those in the runtime's list, and of those that are off.
    pub(super) fn told_servers(&self, r: &Value, fx: &mut Fx) {
        let s = &self.servers;
        let mut list: Vec<_> = r.list("servers").iter().map(mcp_server).collect();
        // What was only named to the runtime, in case it brings that, isn't there.
        let known = |n: &String| s.off.by_itself(n) || s.there.iter().any(|t| t.0 == *n);
        list.retain(|m| m.status != OFF || known(&m.name));
        for name in s.there.iter().map(|t| &t.0).chain(&s.off.names) {
            if !list.iter().any(|m| m.name == *name) {
                list.push(McpServer {
                    name: name.clone(),
                    status: "pending".to_owned(),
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

    /// Tells of a server that isn't there, once and not each time it is said.
    pub(super) fn mcp_note(&mut self, s: &Value, fx: &mut Fx) {
        let McpServer {
            name,
            status,
            error,
            ..
        } = mcp_server(s);
        if self.servers.off.has(&name) {
            // One that nobody here knew of, such as the runtime's own.
            let known = self.servers.there.iter().any(|t| t.0 == name);
            if status != OFF && !known {
                self.servers.there.push((name, true));
                self.settle_servers(fx);
            }
            return;
        }
        let text = match status.as_str() {
            "failed" if error.is_empty() => format!("The MCP server {name} failed to start."),
            "failed" => format!("The MCP server {name} failed: {error}"),
            "needs-auth" => format!("The MCP server {name} needs a sign-in: /mcp login {name}"),
            "connected" => return drop(self.servers.told.remove(&name)),
            _ => return,
        };
        if self.servers.told.insert(name, text.clone()).as_ref() != Some(&text) {
            fx.note(text);
        }
    }

    /// Starts an MCP server again that ended in the middle of a call. The call isn't made again,
    /// since nobody knows how far it came: that is up to the model.
    pub(super) fn mind_server(&mut self, data: &Value, fx: &mut Fx) {
        let why = data.at("error").text("message");
        let name = why
            .strip_prefix("MCP server '")
            .filter(|w| w.to_lowercase().contains("transport closed"))
            .and_then(|w| w.split_once('\''));
        let Some((name, _)) = name else {
            return;
        };
        let s = &mut self.servers;
        // Or the user turned it off meanwhile.
        if s.off.has(name) || !s.moving.insert(name.to_owned()) {
            return;
        }
        let times = s.fallen.entry(name.to_owned()).or_default();
        *times += 1;
        if *times > MOST_FALLS {
            s.moving.remove(name);
            return fx.note(format!(
                "The MCP server {name} ended again. /mcp turns it off and on."
            ));
        }
        match s.there.iter_mut().find(|t| t.0 == name) {
            Some(t) => t.1 = false,
            None => s.there.push((name.to_owned(), false)),
        }
        // Once it is off it is found to be one that should be on.
        self.move_server(name.to_owned(), false, fx);
        fx.note(format!(
            "The MCP server {name} ended by itself. It starts again."
        ));
    }
}
