//! What an agent hands off is a session of its own from the beginning. While it works for the one
//! that handed it off it shares that one's engine and runtime. After that it stays as it is, and an
//! engine of its own can go on with it.

use std::path::Path;
use std::time::Duration;

use cheaphand_protocol::{Event, Happened, Rule, Verdict};
use tokio::time::timeout;

use super::subs::Sub;
use super::{Engine, SLOW};
use crate::between::Want;
use crate::core::Core;
use crate::store::{
    HANDED, Origin, SessionInfo, forget_session, load_about, load_session, now_ms, save_session,
};

/// What the agent of a session hears first that ended before its conversation began.
const NOT_BEGUN: &str = "This was handed off by another session, which ended before anything was done here. The user goes on with it.";

/// How long a turn that is stopped may take to end before its session is closed all the same.
pub(super) const LAST_STEP: Duration = Duration::from_secs(2);

/// What is written down of a session that goes by `core`.
pub(super) fn record_of(core: &Core) -> SessionInfo {
    let using = core.own_model();
    SessionInfo {
        id: core.session.clone(),
        cwd: core.ground.cwd.clone(),
        about: core.ground.about.clone().unwrap_or_default(),
        title: core.title.clone(),
        model: using.model,
        effort: using.effort,
        mode: core.mode,
        permissions: Some(core.permissions),
        rules: core.own_rules(),
        named: core.named,
        hears: core.hears.clone(),
        profile: core.profile_name().to_owned(),
        ..SessionInfo::default()
    }
}

/// Those that handed off a session that came about like this, the nearest first.
pub(super) fn makers(home: &Path, origin: &Origin) -> Vec<SessionInfo> {
    let mut out: Vec<SessionInfo> = Vec::new();
    let mut at = Some(origin.clone());
    while let Some(o) = at.take_if(|o| o.how == HANDED) {
        let up = load_session(home, &o.from);
        // Damaged records could go round.
        if let Some(up) = up.filter(|up| out.iter().all(|s| s.id != up.id)) {
            at = Some(up.origin.clone());
            out.push(up);
        }
    }
    out
}

/// What is forbidden in a session, or asked about, is so in what it handed off, also where that came
/// later. These are such rules for one that came about like this. `now` knows those of open sessions.
pub fn rules_above(
    home: &Path,
    origin: &Origin,
    now: impl Fn(&str) -> Option<Vec<Rule>>,
) -> Vec<Rule> {
    let all = makers(home, origin);
    let all = all.into_iter().flat_map(|m| now(&m.id).unwrap_or(m.rules));
    all.filter(|r| r.verdict != Verdict::Allow).collect()
}

impl Engine {
    /// Writes down that there is this session, and tells which call it came from.
    pub(super) fn hand_off(&self, s: &Sub) {
        self.keep_sub(s);
        let event = Event::Child {
            call: s.spec.call.clone(),
            child: s.core.session.clone(),
            title: s.core.title.clone(),
            handed: true,
        };
        let agent = self.call_of(&s.parent);
        let _ = self.out.send(Happened { agent, event });
    }

    /// Writes down how a session stands that works for another here. Without it the session is only
    /// missing from the list later.
    pub(super) fn keep_sub(&self, s: &Sub) {
        let info = SessionInfo {
            agent: s.spec.kind.clone(),
            created: s.created,
            used: s.used,
            origin: Origin {
                from: s.parent.clone(),
                how: HANDED.to_owned(),
                call: s.spec.call.clone(),
                done: s.done,
                ..Origin::default()
            },
            owed: s.core.owed(),
            // Without a conversation in the runtime there is none to resume.
            hears: match s.core.ready {
                true => String::new(),
                false => NOT_BEGUN.to_owned(),
            },
            ..record_of(&s.core)
        };
        let _ = save_session(&s.core.opts.home, &info);
    }

    /// Something happened in such a session that its record is to say.
    pub(super) fn mind_record(&mut self, who: &str, events: &[Event]) {
        let is = |e: &Event| {
            matches!(
                e,
                Event::Busy
                    | Event::Title { .. }
                    | Event::Idle { .. }
                    | Event::ModelChanged { .. }
                    | Event::Mode { .. }
            )
        };
        let Some(at) = self.subs.iter().position(|s| s.core.session == who) else {
            return;
        };
        // What it hasn't heard is kept as that changes: nobody says when a server is killed.
        let owed = self.subs[at].core.owed();
        let news = owed != self.subs[at].owed;
        self.subs[at].owed = owed;
        if !news && !events.iter().any(is) {
            return;
        }
        let turn = |e: &Event| matches!(e, Event::Busy | Event::Idle { .. });
        if events.iter().any(turn) {
            self.subs[at].used = now_ms();
        }
        self.keep_sub(&self.subs[at]);
    }

    /// Lets go of a session that worked here, so that an engine of its own can go on with it. One
    /// that failed before it said anything is forgotten.
    pub(super) fn part_with(&mut self, s: &Sub) {
        let who = s.core.session.clone();
        self.parting.insert(who.clone());
        self.rest(&who);
        self.keep_sub(s);
        let (client, home) = (self.client(), s.core.opts.home.clone());
        self.rests.forget(&who);
        self.serving.remove(&who);
        // What its user said to it is theirs.
        let empty = s.failed && !s.said && !load_about(&home, &who).wrote;
        let busy = s.core.busy;
        let (open, wants) = (self.sessions.remove(&who), self.wants.clone());
        tokio::spawn(async move {
            if let Some(open) = &open {
                if busy {
                    let _ = timeout(LAST_STEP, open.abort()).await;
                }
                // The runtime writes down what was said, and only then may another open it.
                let _ = timeout(SLOW, open.disconnect()).await;
            }
            drop(open);
            if empty {
                if let Some(client) = client {
                    let _ = timeout(SLOW, client.delete_session(&who.as_str().into())).await;
                }
                let _ = forget_session(&home, &who);
            }
            let _ = wants.send(Want::Gone { session: who });
        });
    }

    /// The user goes on with such a session by itself: it is let go of as soon as its turn is over.
    pub(super) fn release(&mut self, session: String) {
        match self.subs.iter_mut().find(|s| s.core.session == session) {
            Some(s) => s.leaves = true,
            // It is told once that is over.
            None if self.parting.contains(&session) => {}
            None => drop(self.wants.send(Want::Gone { session })),
        }
    }

    /// The call that started the session `who`, if it is one that works for another here.
    pub(super) fn call_of(&self, who: &str) -> Option<String> {
        let s = self.subs.iter().find(|s| s.core.session == who)?;
        Some(s.spec.call.clone())
    }
}
