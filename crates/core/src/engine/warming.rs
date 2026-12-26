//! Keeps the session's conversation in the provider's cache while its tools work.

use serde_json::Value;
use tokio::time::Instant;

use super::jobs::Running;
use super::{Engine, Inbox};
use crate::core::{Runner, plain_model};
use crate::json::Json;
use crate::spending::{For, tally_of};
use crate::store::now_ms;
use crate::warm::{Ping, read_again};

/// The context may be this full, in percent. Above it the copy would be summarized first.
const FULLEST: u64 = 90;

/// How a request went that was to read the cache.
pub(super) struct Warmed {
    ping: Ping,
    used: Result<Value, String>,
    /// When it began, by both clocks.
    from: u64,
    wall: u64,
}

impl Engine {
    /// Whether the session waits at that time for something that is at work, and not only for the user.
    /// A command in the background may be a server that never ends, so it counts only for a while.
    fn is_worked_for(&self, at: Instant) -> bool {
        let most = self.warmth.background();
        let waits = |j: &Running| !j.is_background() || at.duration_since(j.from) < most;
        { self.jobs.values() }.any(|j| j.spec.runner == Runner::Model && waits(j))
            || self.subs.iter().any(|s| s.works() && !s.core.asks())
            || {
                // Those of MCP servers run in the runtime.
                let subs = |c: &&String| self.subs.iter().any(|s| s.spec.call == **c);
                self.core.calls_at_work().any(|c| !subs(&c))
            }
    }

    /// When to look whether to keep it warm. No timer runs while nothing works.
    pub(super) fn warms_at(&self) -> Option<Instant> {
        let at = self.from + std::time::Duration::from_millis(self.warmth.due()?);
        self.is_worked_for(at).then_some(at)
    }

    pub(super) async fn keep_warm(&mut self) {
        // It may have been turned off meanwhile.
        self.look_at_servers().await;
        let full = self.core.context * 100 >= self.core.limit * FULLEST && self.core.limit > 0;
        if self.core.is_spent() || full || self.core.is_moving() {
            return self.warmth.forget();
        }
        if self.runtime.is_none() || self.rests.is_away(&self.core.session) {
            // One that rests is opened again first, and that is a moment before it is due.
            let id = self.core.session.clone();
            return if self.warmth.due().is_some() {
                self.warmth.waits = true;
                self.wake(&id);
            };
        }
        let (now, wall) = (self.now(), now_ms());
        let Some(ping) = self.warmth.take(now, wall) else {
            return;
        };
        let (Some(client), Some(mut setup)) = (self.client(), self.warmth.setup.clone()) else {
            return self.warmth.read(&ping.answer, None, now, wall);
        };
        // They may have changed since it was opened.
        setup.model.clone_from(&self.core.model);
        setup.effort.clone_from(&self.core.effort);
        let (of, env, inbox) = (
            self.core.session.clone(),
            self.env.clone(),
            self.inbox.clone(),
        );
        tokio::spawn(async move {
            let used = read_again(&client, &of, &ping, setup, env).await;
            let _ = inbox.send(Inbox::Warmed(Box::new(Warmed {
                ping,
                used,
                from: now,
                wall,
            })));
        });
    }

    pub(super) async fn warmed(&mut self, w: Warmed) {
        let used = w.used.as_ref().ok();
        self.warmth.read(&w.ping.answer, used, w.from, w.wall);
        if let Some(u) = used {
            let model = plain_model(u.text("model"));
            self.with_core(|c, _, fx| c.charge(For::Warming, &model, tally_of(u), fx))
                .await;
        }
    }
}
