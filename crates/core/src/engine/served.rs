//! What the model wants of MCP servers.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use cheaphand_protocol::Event;
use tokio::task::JoinSet;
use tokio::time::sleep;

use super::{Engine, Inbox};
use crate::config::Config;
use crate::core::Outgoing;
use crate::json::Json;
use crate::leftover::apart;
use crate::mcp::{OWN_PART, Runs, ServersOff};
use crate::runtime::{SessionSetup, served_result, tool_result};
use crate::served::{RUNTIMES_OWN, Served, Wish, runtimes_own};
use crate::serving::{Given, Home, News, Serving, keep_tools};
use crate::theirs::Tool;
use crate::toolset::Toolset;

/// How long a call of a server's tool may go on once its turn was stopped, before the user hears.
const LATE: Duration = Duration::from_secs(2);

/// A call that runs.
pub(super) struct Serve {
    who: String,
    /// The server and its tool.
    label: String,
    /// Nobody waits for it any more.
    left: bool,
}

impl Serve {
    fn server(&self) -> &str {
        self.label.split('/').next().unwrap_or_default()
    }
}

impl Engine {
    /// Has the servers of session `who` at hand from now on, which is being opened. They hear nothing of
    /// it when it is opened again.
    pub(super) fn has_servers(&mut self, who: &str, servers: &[Arc<Served>], setup: &SessionSetup) {
        if servers.is_empty() || self.serving.contains_key(who) {
            return;
        }
        let (inbox, to) = (self.inbox.clone(), who.to_owned());
        let tell = Arc::new(move |news| {
            let who = to.clone();
            let _ = inbox.send(Inbox::Server { who, news });
        });
        if let Some(above) = self.above(who) {
            if let Some(all) = self.serving.get(above) {
                let new = all.below(who, servers, tell);
                self.serving.insert(who.to_owned(), Arc::new(new));
            }
            return;
        }
        let home = Home {
            runtimes: self.runtimes.clone(),
            needs: self.needs.clone(),
            setup: SessionSetup {
                system: "You say nothing.".to_owned(),
                tools: Toolset::default(),
                serves: true,
                compact: None,
                // Which of the others are off can change, and is minded here.
                mcp_off: { setup.mcp_off.iter() }
                    .filter(|n| *n == RUNTIMES_OWN)
                    .cloned()
                    .collect(),
                // Copilot CLI's own can come while this one is open.
                apart: Some(apart(&self.c.home)),
                ..setup.clone()
            },
        };
        let new = Serving::new(who, servers, home, tell, self.wanted.clone());
        self.serving.insert(who.to_owned(), Arc::new(new));
    }

    /// The session that a sub-agent was started by.
    fn above(&self, who: &str) -> Option<&str> {
        let sub = self.subs.iter().find(|s| s.core.session == who)?;
        Some(&sub.parent)
    }

    /// The servers of a sub-agent: those that whoever started it has, as far as its profile and the
    /// list of tools in its file let it.
    pub(super) fn servers_below(&self, who: &str) -> Vec<Arc<Served>> {
        let Some(sub) = self.subs.iter().find(|s| s.core.session == who) else {
            return Vec::new();
        };
        let above = self.serving.get(&sub.parent).map(|all| all.servers());
        let kind = self.kit.agents.iter().find(|k| k.name == sub.spec.kind);
        let lists = [
            sub.core.tools.served(),
            kind.and_then(|k| k.servers.as_deref()),
        ];
        let narrow = |s: Arc<Served>| {
            let mut lists = lists.iter().flatten();
            lists.try_fold(s, |s, list| s.among(list).map(Arc::new))
        };
        above.into_iter().flatten().filter_map(narrow).collect()
    }

    /// The session is open: those begin that run from its beginning on, and one that never ran shows
    /// what it has.
    pub(super) fn begin_servers(&mut self, who: &str) {
        // Whoever started a sub-agent did that.
        if self.above(who).is_some() {
            return;
        }
        let (Some(all), Some(core)) = (self.serving.get(who).cloned(), self.core_of(who)) else {
            return;
        };
        let off = core.servers.off.clone();
        for s in all.servers() {
            if s.runs == Runs::Session && !off.has(&s.name) {
                let all = all.clone();
                tokio::spawn(async move { all.begin(&s.name).await });
            }
        }
        tokio::spawn(all.look(move |name| off.has(name)));
    }

    /// Has all of them end that no other session uses.
    pub(super) async fn end_servers(&mut self) {
        let all = self.serving.drain().map(|(_, all)| all);
        let all = all.map(|all| async move { all.end().await });
        all.collect::<JoinSet<()>>().join_all().await;
    }

    pub(super) fn serve(&mut self, who: &str, call: String, w: Wish) {
        let all = self.serving.get(who).cloned();
        let forbids = self.core_of(who).and_then(|c| c.forbids_served(&w));
        let label = format!("{}/{}", w.server, w.tool);
        let serve = Serve {
            who: who.to_owned(),
            label,
            left: false,
        };
        self.serves.insert(call.clone(), serve);
        let (inbox, who) = (self.inbox.clone(), who.to_owned());
        tokio::spawn(async move {
            let r = match (all, forbids) {
                (_, Some(why)) => Err(why),
                (None, _) => Err("There are no MCP servers here.".to_owned()),
                (Some(all), _) => Ok(match &w.args {
                    None => all.told(&w.server, &w.tool, &call).await,
                    Some(args) => all.call(&w.server, &w.tool, args, &call).await,
                }),
            };
            let _ = inbox.send(Inbox::Served { who, call, r });
        });
    }

    pub(super) fn was_served(&mut self, who: &str, call: String, r: Result<Given, String>) {
        // Or its turn was stopped meanwhile.
        if self.serves.remove(&call).is_none_or(|s| s.left) {
            return;
        }
        let result = match r {
            Ok(g) => served_result(g),
            Err(why) => tool_result(&why, false, Path::new("")),
        };
        self.tools.answer(who, call, result);
    }

    /// Nobody waits any more for what the servers of `who` do.
    pub(super) fn leave_served(&mut self, who: &str) {
        let waits = |s: &Serve| s.who == who && !s.left;
        if let Some(all) = self.serving.get(who).cloned()
            && self.serves.values().any(waits)
        {
            let theirs = self.serves.iter_mut().filter(|(_, s)| s.who == who);
            for (call, s) in theirs {
                if !std::mem::replace(&mut s.left, true) {
                    let (all, inbox, call) = (all.clone(), self.inbox.clone(), call.clone());
                    let server = s.server().to_owned();
                    tokio::spawn(async move {
                        sleep(LATE).await;
                        // One that is still starting makes no call any more.
                        if all.is_at(&server, &call).await {
                            let _ = inbox.send(Inbox::Serves { call });
                        }
                    });
                }
            }
            tokio::spawn(async move { all.call_off().await });
        }
    }

    pub(super) fn still_serves(&self, call: &str) {
        if let Some(s) = self.serves.get(call) {
            let (name, server) = (&s.label, s.server());
            self.tell(Event::Note {
                text: format!(
                    "{name} can't be called off while other sessions use {server}, so it goes on there until it is done."
                ),
            });
        }
    }

    pub(super) async fn server_news(&mut self, who: &str, news: News) {
        // How they are is shown for all of them together.
        let below = self.above(who).is_some();
        let main = if below { &self.core.session } else { who }.to_owned();
        match news {
            News::Is(is) => self.with(&main, |c, _, fx| c.server_is(&is, fx)).await,
            News::Has(name, tools) => {
                self.with(&main, |c, _, _| c.server_has(&name, tools)).await;
            }
            News::Waits(call, mut text) => {
                if self.serves.get(&call).is_some_and(|s| !s.left) {
                    text.push('\n');
                    self.show(who, Event::ToolOutput { id: call, text });
                }
            }
            News::Event(event) => {
                let who = who.to_owned();
                let _ = self.inbox.send(Inbox::Event { who, event });
            }
        }
    }

    /// These are off from now on, and no others.
    pub(super) fn servers_are_off(&mut self, off: ServersOff) {
        for s in &mut self.subs {
            s.core.turn_off(off.clone());
        }
        self.core.turn_off(off);
        for all in self.serving.values() {
            let (all, off) = (all.clone(), self.core.servers.off.clone());
            tokio::spawn(async move { all.turn_off(|name| off.has(name)).await });
        }
    }

    /// A turn is about to begin. Where a server was turned on that the model has no tool for, the
    /// session leaves the runtime, and is opened anew with one for the first message of the turn.
    pub(super) async fn offer_again(&mut self) {
        if (self.core.lacks_a_server() || self.outdated)
            && self.rests.asked == 0
            && self.has_idle_subs()
        {
            self.leave_runtime().await;
            if std::mem::take(&mut self.outdated) {
                self.end_servers().await;
            }
            self.core.tools.offers_anew();
        }
    }

    /// The user uses nothing any more of a program whose setup this session has. What lets something
    /// run is gone at once, and its servers are off. Its hooks run until the next turn begins, and
    /// until then they let nothing run by themselves.
    pub(super) async fn stop_using(&mut self, c: &Config) {
        let gone = |t: &Tool| !c.uses.contains(t);
        let gone: Vec<Tool> = self.kit.used.iter().copied().filter(gone).collect();
        if gone.is_empty() {
            return;
        }
        let kit = Arc::make_mut(&mut self.kit);
        let names: Vec<_> = gone.iter().map(|t| t.title()).collect();
        let last = kit.stop_using(&gone);
        let mut env = self.env.clone();
        match self.kit.hooks(&self.c.home, &mut env) {
            Ok(dirs) => {
                self.hook_dirs = dirs;
                self.needs.env = env.shared();
            }
            // Without any it goes on by the rules alone.
            Err(_) => self.hook_dirs.clear(),
        }
        self.outdated = true;
        let all = self.subs.iter_mut().map(|s| &mut s.core);
        for core in all.chain([&mut self.core]) {
            core.rules.stop_using(&names);
            if last {
                core.opts.plan_model.clone_from(&core.lent.own_plan_model);
            }
        }
        let told = names.join(" and ");
        let mut text = format!("Nothing of {told} is used in this session any more.");
        if last && self.core.lent.model.as_ref() == Some(&self.core.model) {
            let more = format!(
                " It goes on with its model, {}, and /model picks another.",
                self.core.model
            );
            text.push_str(&more);
        }
        self.tell(Event::Note { text });
        let lent = &self.core.lent;
        let own = lent.own_mode;
        if lent.mode_of.is_some_and(|t| gone.contains(&t)) && lent.mode == Some(self.core.mode) {
            self.with_core(|c, _, fx| c.set_mode(own, fx)).await;
        }
    }

    /// The servers that are off, with those of programs that aren't used any more.
    pub(super) fn with_gone(&self, mut off: ServersOff) -> ServersOff {
        for (name, s) in &self.mcp {
            let from = s.at(OWN_PART).text("from");
            let gone = !from.is_empty() && self.kit.gone.contains(&from);
            if gone && !off.by_itself(name) {
                off.names.push(name.clone());
            }
        }
        off
    }

    /// Signs in to a server, which runs in a session of its own.
    pub(super) fn login_to(&mut self, who: &str, c: Outgoing) {
        let all = self.serving.get(who).cloned();
        let (inbox, who) = (self.inbox.clone(), who.to_owned());
        tokio::spawn(async move {
            let result = match all {
                Some(all) => all.login(c.params.text("serverName")).await,
                None => Err("There are no MCP servers here.".to_owned()),
            };
            let _ = inbox.send(Inbox::Reply {
                who,
                ask: c.ask,
                result,
                whole: false,
            });
        });
    }

    /// The runtime has brought its own server. The sessions after this one can use that.
    pub(super) fn has_runtimes_own(&self, who: &str) {
        if let Some(client) = self.client() {
            let (who, s) = (who.to_owned(), runtimes_own(&self.c.home));
            tokio::spawn(async move { keep_tools(client, who, &s).await });
        }
    }
}
