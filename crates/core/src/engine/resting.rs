//! A session that has nothing to do leaves its runtime, which keeps it in memory otherwise. All that
//! was said is in the runtime's files by then, so the next call opens the session again first, on
//! whatever runtime has room, and nobody hears of it.

use std::collections::HashSet;
use std::time::Duration;

use cheaphand_protocol::{Event, Way};
use copilot_sdk::Client;
use copilot_sdk::session::Session;
use copilot_sdk::types::SessionEvent;
use tokio::time::{Instant, timeout_at};

use super::{Engine, Inbox, give_back_soon};
use crate::core::{BY_RUNTIME, Outgoing};
use crate::elsewhere::kept_in;
use crate::json::Json;
use crate::runtime::{CantOpen, RuntimeError};
use crate::runtimes::Lease;
use crate::store::room_in;

/// How much longer one stays whose MCP servers run: they end with it, and take a while to start.
const WITH_SERVERS: u32 = 10;
/// How long the runtime may take to write what it has of the sessions.
const GOODBYE: Duration = Duration::from_secs(3);

/// How a session stands with its runtime.
pub(super) struct Rests {
    after: Option<Duration>,
    /// When something last happened, unless it was found since that it can't rest.
    since: Option<Instant>,
    /// Those that were open and are on no runtime now, and those of them that are being opened again.
    away: HashSet<String>,
    waking: HashSet<String>,
    placing: bool,
    /// Those that were opened again, and were given no message since.
    unproven: HashSet<String>,
    /// What waits for that.
    calls: Vec<(String, Outgoing)>,
    /// How many calls have no answer yet.
    pub asked: usize,
    /// It holds something that would be lost: what an MCP server keeps in memory once it was used, or
    /// a sign-in that was made for this session.
    holds: bool,
}

impl Rests {
    pub fn after(after: Option<Duration>) -> Self {
        Self {
            after,
            since: Some(Instant::now()),
            away: HashSet::new(),
            waking: HashSet::new(),
            placing: false,
            unproven: HashSet::new(),
            calls: Vec::new(),
            asked: 0,
            holds: false,
        }
    }

    /// Something happened, or it was only looked whether it can rest.
    pub fn moved(&mut self, looked: bool) {
        self.since = (!looked).then(Instant::now);
    }

    pub fn is_away(&self, who: &str) -> bool {
        self.away.contains(who)
    }

    pub fn wakes(&self, who: &str) -> bool {
        self.waking.contains(who)
    }

    pub fn forget(&mut self, who: &str) {
        self.away.remove(who);
        self.waking.remove(who);
    }

    pub fn opens(&mut self, who: &str, again: bool) {
        self.unproven.remove(who);
        if again {
            self.unproven.insert(who.to_owned());
        }
    }

    /// Whether the core is to hear of this. Of what the runtime tells as it opens a session again,
    /// only how the MCP servers are is news.
    pub fn minds(&mut self, who: &str, e: &SessionEvent) -> bool {
        self.holds |=
            e.event_type == "tool.execution_start" && !e.data.text("mcpServerName").is_empty();
        !self.away.contains(who) || e.event_type.starts_with("session.mcp_server")
    }

    pub fn signed_in(&mut self) {
        self.holds = true;
    }
}

impl Engine {
    pub(super) fn client(&self) -> Option<Client> {
        self.runtime.as_ref().map(|r| r.client.clone())
    }

    /// When it is time to look whether it can rest.
    pub(super) fn rests_at(&self) -> Option<Instant> {
        let after = self.rests.after.filter(|_| self.runtime.is_some())?;
        let after = after
            * if self.core.servers.any_on() {
                WITH_SERVERS
            } else {
                1
            };
        Some(self.rests.since? + after)
    }

    /// Nothing is at work here that the runtime has a part in.
    fn is_idle(&self) -> bool {
        self.rests.asked == 0
            && !self.warmth.under_way
            && !self.rests.placing
            && self.rests.waking.is_empty()
            && self.core.is_idle()
            && self.waiting_subs.is_empty()
            && self.subs.iter().all(|s| !s.works() && s.core.is_idle())
    }

    /// It is on no runtime, and isn't being opened again.
    pub(super) fn is_resting(&self) -> bool {
        let who = &self.core.session;
        self.rests.is_away(who) && !self.rests.wakes(who)
    }

    /// Whether the runtime has written down what was said in the session.
    pub(super) fn is_written(&self, who: &str) -> bool {
        let at = kept_in(&self.needs.env).join(who).join("events.jsonl");
        at.metadata().is_ok_and(|m| m.len() > 0)
    }

    pub(super) async fn rest_if_idle(&mut self) {
        // What can't be written is only there.
        let lasts = |s: &String| match self.core_of(s) {
            Some(c) => c.is_new() || self.is_written(s),
            None => true,
        };
        let kept = !self.full && !self.unkept && self.sessions.keys().all(lasts);
        if self.is_idle() && !self.rests.holds && kept {
            self.leave_runtime().await;
            self.runtimes.healed(&self.core.session);
            self.core.press();
            self.subs.iter_mut().for_each(|s| s.core.press());
            give_back_soon();
        }
    }

    /// Lets go of the sessions that are open, and of the runtime, once all of them are written down.
    pub(super) async fn leave_runtime(&mut self) {
        let Some(lease) = self.runtime.take() else {
            return;
        };
        self.warmth.setup = None;
        let open: Vec<(String, Box<Session>)> = self.sessions.drain().collect();
        self.rests.away.extend(open.iter().map(|o| o.0.clone()));
        let until = Instant::now() + GOODBYE;
        for (_, s) in &open {
            if timeout_at(until, s.disconnect()).await.is_err() {
                lease.is_stuck();
            }
        }
        drop(open);
        lease.leave().await;
    }

    /// Why the runtime would lose this. Where it can't write down the first message to a session that it
    /// opened again, it says nothing, and never answers.
    pub(super) fn would_lose(&mut self, who: &str, c: &Outgoing) -> Option<String> {
        if c.method != "session.send" || !self.rests.unproven.contains(who) {
            return None;
        }
        let dir = kept_in(&self.needs.env).join(who);
        let Err(e) = room_in(&dir) else {
            self.rests.unproven.remove(who);
            return None;
        };
        // As the runtime says it where it says something.
        let at = dir.join("events.jsonl");
        Some(format!(
            "Failed to persist session events: Failed to append to JSONL file {}: {e}",
            at.display()
        ))
    }

    /// Opens the session `who` again, if it isn't open. What it is needed for can come later.
    pub(super) fn wake(&mut self, who: &str) {
        if !self.rests.is_away(who) {
            return;
        }
        if self.runtime.is_some() {
            if self.rests.waking.insert(who.to_owned()) {
                self.open(who, false);
            }
        } else if !std::mem::replace(&mut self.rests.placing, true) {
            let (runtimes, needs) = (self.runtimes.clone(), self.needs.clone());
            let (id, inbox) = (self.core.session.clone(), self.inbox.clone());
            tokio::spawn(async move {
                let _ = inbox.send(Inbox::Placed(runtimes.place(&id, &needs).await));
            });
        }
    }

    /// The call waits until the session is open again.
    pub(super) fn call_later(&mut self, who: &str, c: Outgoing) {
        self.rests.calls.push((who.to_owned(), c));
        self.wake(who);
    }

    pub(super) fn is_placed(&mut self, place: Result<Lease, RuntimeError>) {
        self.rests.placing = false;
        match place {
            Ok(lease) => {
                self.runtime = Some(lease);
                let mut who: Vec<_> = self.rests.calls.iter().map(|c| c.0.clone()).collect();
                who.push(self.core.session.clone());
                who.iter().for_each(|w| self.wake(w));
            }
            Err(e) => self.cant_wake(&e.to_string()),
        }
    }

    pub(super) async fn is_awake(&mut self, who: String, r: Result<Box<Session>, CantOpen>) {
        self.rests.forget(&who);
        let theirs: Vec<_> = { self.rests.calls.extract_if(.., |c| c.0 == who) }.collect();
        if who == self.core.session {
            // One that waited for this goes out now.
            self.warmth.waits = false;
        }
        let why = match r {
            Ok(s) => {
                self.sessions.insert(who.clone(), s);
                self.with(&who, |c, _, fx| c.name_again(fx)).await;
                for (who, c) in theirs {
                    if let Some(client) = self.client() {
                        self.call_now(client, &who, c).await;
                    }
                }
                return;
            }
            Err(why) => why.to_string(),
        };
        self.rests.away.insert(who.clone());
        if who == self.core.session {
            return self.cant_wake(&why);
        }
        for (who, c) in theirs {
            self.rests.asked -= 1;
            let why = why.clone();
            self.with(&who, |core, now, fx| core.reply(c.ask, Err(why), now, fx))
                .await;
        }
    }

    /// What it is to do is written down, and goes on once it is opened anew.
    fn cant_wake(&mut self, why: &str) {
        self.tell(Event::Error {
            text: format!(
                "The session can't be resumed: {why}\nWhat was said is kept. Try again with /retry."
            ),
            way: Way::Retry,
        });
        self.ended = true;
    }

    /// The runtime ended by itself. Where nothing was at work on it that is no loss. Others may have
    /// been, so a turn goes on by itself, and in the end on a runtime that no other session is on.
    /// `false` says that this isn't possible.
    pub(super) async fn goes_on_without(&mut self) -> bool {
        let idle = self.is_idle();
        let Some(lease) = self.runtime.take() else {
            return true;
        };
        self.rests.away.extend(self.sessions.drain().map(|s| s.0));
        self.rests.waking.clear();
        if idle && !self.rests.holds {
            return true;
        }
        let ends = |c: &crate::core::Core| !c.is_idle() && !c.can_go_on();
        if lease.is_alone()
            || self.rests.holds
            || ends(&self.core)
            || self.subs.iter().any(|s| ends(&s.core))
        {
            return false;
        }
        self.runtimes.hurt(&self.core.session);
        self.rests.asked = self.rests.calls.len();
        self.stop_all_for(BY_RUNTIME, true).await;
        let subs = self.subs.iter().map(|s| s.core.session.clone());
        let all: Vec<_> = subs.chain([self.core.session.clone()]).collect();
        for who in all {
            self.tools.clear(&who);
            self.permits.clear(&who);
            self.forms.clear(&who);
            self.with(&who, |c, _, fx| c.goes_on_elsewhere(fx)).await;
        }
        true
    }
}
