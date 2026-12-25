//! What goes between sessions: one above gives one below something to do, and hears of it.

use std::collections::HashSet;

use cheaphand_core::{
    Errand as Asked, Start, Want, Word, load_about, load_session, looser, save_about,
};
use cheaphand_protocol::{
    About, AgentMode, Command, Event, Happened, Permissions, RpcError, Verdict,
};

use crate::folder::Here;
use crate::hub::Hub;
use crate::live::{Errand, Live};

impl Hub {
    pub(crate) fn here(&self, id: &str, l: &Live) -> Here {
        Here {
            id: id.to_owned(),
            working: l.working(),
            asks: self.asks.values().any(|s| s == id),
            failed: !l.wrong.is_empty() && !l.working(),
        }
    }

    /// Keeps in mind who asks what.
    pub(crate) fn mind(&mut self, session: &str, h: &Happened) {
        match &h.event {
            Event::Permission { id, .. } | Event::Question { id, .. } => {
                self.asks.insert(id.clone(), session.to_owned());
            }
            Event::Settled { id, .. } | Event::Answered { id, .. } => {
                self.asks.remove(id);
            }
            Event::Idle { .. } if h.agent.is_none() => self.asks.retain(|_, s| s != session),
            Event::Told { .. } => {
                if let Some(l) = self.live.get_mut(session) {
                    l.errands.iter_mut().for_each(|e| e.heard = true);
                }
            }
            _ => {}
        }
    }

    /// Whether `low` does something for `high`, or for one that does.
    pub(crate) fn works_for(&self, low: &str, high: &str) -> bool {
        let mut seen = HashSet::new();
        let mut next = vec![low];
        while let Some(s) = next.pop() {
            if s == high {
                return true;
            }
            if seen.insert(s)
                && let Some(l) = self.live.get(s)
            {
                next.extend(l.errands.iter().map(|e| e.to.as_str()));
            }
        }
        false
    }

    /// The sessions that one stands under, the nearest first.
    fn above(&self, id: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut at = id.to_owned();
        loop {
            let p = load_about(&self.s.home, &at).parent;
            if p.is_empty() || p == "-" || p == id || out.contains(&p) {
                return out;
            }
            out.push(p.clone());
            at = p;
        }
    }

    fn permissions_of(&self, id: &str) -> Option<Permissions> {
        match self.live.get(id) {
            Some(l) => Some(l.permissions),
            None => load_session(&self.s.home, id)?.permissions,
        }
    }

    /// Whether a session may do this: one that an agent started lets nothing happen that the one
    /// above it would ask about.
    pub(crate) fn may(&self, session: &str, c: &Command) -> Result<(), RpcError> {
        let wanted = match c {
            Command::Permissions { mode } => *mode,
            Command::Yolo { on: true } => Permissions::All,
            _ => return Ok(()),
        };
        let made = load_session(&self.s.home, session).is_some_and(|s| s.origin.how == "agent");
        let above = self.above(session).into_iter().next();
        let most = above.filter(|_| made).and_then(|p| self.permissions_of(&p));
        if most.is_some_and(|m| looser(wanted, m)) {
            return Err(RpcError::failed(
                "An agent started this session, so it can't let more happen than the one above it. Change it there first.",
            ));
        }
        Ok(())
    }

    /// What a session does also shows in those that wait for it, as a sub-agent's does.
    pub(crate) fn pass_up(&mut self, session: &str, h: &Happened) {
        let shows = matches!(
            h.event,
            Event::Told { .. }
                | Event::User { .. }
                | Event::Delta { .. }
                | Event::Thinking { .. }
                | Event::Answer { .. }
                | Event::ToolStart { .. }
                | Event::ToolOutput { .. }
                | Event::ToolEnd { .. }
                | Event::Permission { .. }
                | Event::Settled { .. }
                | Event::Question { .. }
                | Event::Answered { .. }
                | Event::Busy
                | Event::Idle { .. }
                | Event::Error { .. }
        );
        let Some(l) = self.live.get(session).filter(|_| shows) else {
            return;
        };
        let to: Vec<_> = l
            .errands
            .iter()
            .map(|e| (e.to.clone(), e.call.clone()))
            .collect();
        for (up, call) in to {
            let h = Happened {
                agent: Some(h.agent.clone().unwrap_or(call)),
                event: h.event.clone(),
            };
            let Some(l) = self.live.get_mut(&up) else {
                continue;
            };
            l.remember(&h);
            self.publish(&up, &h);
            self.pass_up(&up, &h);
        }
    }

    /// Gives those that wait for a session its answer once it is done, and keeps those below it
    /// from letting more happen than it does.
    pub(crate) fn settle(&mut self, session: &str, h: &Happened) {
        if h.agent.is_some() {
            return;
        }
        let how = match &h.event {
            Event::Idle { aborted: true } => "stopped",
            Event::Idle { .. } => "done",
            Event::Stopped => "closed",
            Event::Mode { permissions, .. } => return self.hold(session, *permissions),
            _ => return,
        };
        let Some(l) = self.live.get_mut(session) else {
            return;
        };
        let all = how == "closed";
        let over: Vec<_> = l.errands.extract_if(.., |e| e.heard || all).collect();
        let failed = !l.wrong.is_empty();
        let text = if failed { &l.wrong } else { &l.answer }.clone();
        let (how, ok) = if failed {
            ("failed", false)
        } else {
            (how, how == "done")
        };
        for e in over {
            let w = Word::Done {
                call: e.call,
                text: text.clone(),
                status: how.to_owned(),
                ok,
            };
            self.tell(&e.to, w);
        }
    }

    fn hold(&self, session: &str, most: Permissions) {
        for (id, l) in &self.live {
            if !looser(l.permissions, most) || !self.above(id).iter().any(|a| a == session) {
                continue;
            }
            let made = load_session(&self.s.home, id).is_some_and(|s| s.origin.how == "agent");
            if let Some(c) = l.commands.as_ref().filter(|_| made) {
                let _ = c.send(Command::Permissions { mode: most });
            }
        }
    }

    fn tell(&self, session: &str, w: Word) {
        if let Some(l) = self.live.get(session) {
            let _ = l.words.send(w);
        }
    }

    pub(crate) fn wants(&mut self, session: &str, w: Want) {
        match w {
            Want::Child(a) => {
                let call = a.call.clone();
                if let Err(e) = self.errand(session, a) {
                    let text = e.message;
                    let status = "nothing was started".to_owned();
                    let w = Word::Done {
                        call,
                        text,
                        status,
                        ok: false,
                    };
                    self.tell(session, w);
                }
            }
            Want::Stop { call } => {
                let does = |e: &Errand| e.to == session && e.call == call;
                let l = self.live.values().find(|l| l.errands.iter().any(does));
                if let Some(c) = l.and_then(|l| l.commands.as_ref()) {
                    let _ = c.send(Command::Abort);
                }
            }
            Want::Used(s) => {
                let above = self.above(session).into_iter().next();
                let above = above.filter(|a| self.live.contains_key(a));
                let doing = self.live.get(session).and_then(|l| l.errands.first());
                if let Some(up) = doing.map(|e| e.to.clone()).or(above) {
                    self.tell(&up, Word::Used(s));
                }
            }
        }
    }

    /// Gives a session below something to do, or starts one for it.
    fn errand(&mut self, by: &str, a: Asked) -> Result<(), RpcError> {
        let Some(above) = self.live.get(by) else {
            return Ok(());
        };
        let (env, family, title) = (above.env.clone(), above.family.clone(), above.title());
        let (cwd, allowed) = (above.cwd.clone(), above.permissions);
        let to = if a.to.is_empty() {
            let rules = |v: Verdict| {
                let fits = a.rules.iter().filter(move |r| r.verdict == v);
                fits.map(|r| r.rule.clone()).collect::<Vec<_>>()
            };
            let id = self.launch(Start {
                env,
                cwd: cwd.into(),
                model: if a.agent.is_empty() {
                    a.model
                } else {
                    String::new()
                },
                effort: if a.agent.is_empty() {
                    a.effort
                } else {
                    String::new()
                },
                mode: Some(match a.mode {
                    AgentMode::Plan => AgentMode::Plan,
                    _ => AgentMode::Chat,
                }),
                permissions: Some(a.permissions),
                allow: rules(Verdict::Allow),
                ask: rules(Verdict::Ask),
                deny: rules(Verdict::Deny),
                agent: a.agent,
                family: Some(family),
                maker: by.to_owned(),
                depth: a.depth,
                ..Start::default()
            })?;
            let about = About {
                parent: by.to_owned(),
                ..About::default()
            };
            save_about(&self.s.home, &id, &about)
                .map_err(|e| RpcError::failed(format!("Its place can't be written down: {e}.")))?;
            id
        } else {
            if !self.above(&a.to).iter().any(|p| p == by) {
                let why = format!("There is no session {} below this one.", a.to);
                return Err(RpcError::failed(why));
            }
            if !self.live.get(&a.to).is_some_and(Live::open) {
                if self.live.contains_key(&a.to) {
                    // It still writes its files.
                    self.held.push((by.to_owned(), a));
                    return Ok(());
                }
                let known = load_session(&self.s.home, &a.to);
                let known = known.ok_or_else(|| RpcError::failed("It is gone."))?;
                self.launch(Start {
                    env,
                    cwd: known.cwd,
                    resume: a.to.clone(),
                    family: Some(family),
                    ..Start::default()
                })?;
            }
            let l = self.live.get(&a.to);
            if let Some(c) = l.and_then(|l| l.commands.as_ref()) {
                let mode = self.permissions_of(&a.to).unwrap_or_default();
                let made =
                    load_session(&self.s.home, &a.to).is_some_and(|s| s.origin.how == "agent");
                if made && looser(mode, allowed) {
                    let _ = c.send(Command::Permissions { mode: allowed });
                }
            }
            a.to
        };
        if let Some(l) = self.live.get_mut(&to) {
            l.errands.push(Errand {
                to: by.to_owned(),
                call: a.call.clone(),
                heard: false,
            });
        }
        let known = self.live.get(&to).map(Live::title).unwrap_or_default();
        let shown = if known.is_empty() {
            cheaphand_core::text::first_line(&a.task, 60)
        } else {
            known
        };
        let took = Word::Took {
            call: a.call,
            session: to.clone(),
            title: shown,
        };
        self.tell(by, took);
        let told = Word::Told {
            session: by.to_owned(),
            title,
            text: a.task,
        };
        self.tell(&to, told);
        Ok(())
    }
}
