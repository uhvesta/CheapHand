//! The list of models, which is shared with the other sessions.

use std::time::Duration;

use cheaphand_protocol::Listing;
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

use super::{Engine, Inbox};
use crate::core::{AgentSpec, Ask};

/// How long a new session waits for the list.
const PATIENCE: Duration = Duration::from_secs(5);
/// Nobody waits for a list that is asked for because it is time to, so what is just being opened
/// comes first.
const LATER: Duration = Duration::from_secs(2);

impl Engine {
    /// Tells `who` which models there are: what is known at once, and what is new once it is here.
    pub(super) fn list_models(&self, who: &str, listing: Listing) {
        let (models, needs) = (self.runtimes.models.clone(), self.needs.clone());
        let (who, inbox) = (who.to_owned(), self.inbox.clone());
        let tell = move |more, list| {
            let ask = Ask::Models { more };
            let who = who.clone();
            let _ = inbox.send(Inbox::Listed { who, ask, list });
        };
        if listing != Listing::New {
            let known = models.known(&needs).map(|k| k.answer());
            let more = listing == Listing::Twice && models.may_have_changed(&needs);
            if more || known.is_some() {
                // Without any it says that they are being asked for.
                tell(more, Ok(known.unwrap_or_else(|| json!({"models": []}))));
                if !more {
                    return self.mind_models();
                }
            }
        }
        tokio::spawn(async move {
            tell(false, models.ask(&needs).await.map(|k| k.answer()));
        });
    }

    /// Has the list asked for anew if it is time to.
    pub(super) fn mind_models(&self) {
        // Where the runtime goes with the session, there is nobody to have it later.
        if self.core.opts.own_provider || !self.runtimes.stay() {
            return;
        }
        let (models, needs) = (self.runtimes.models.clone(), self.needs.clone());
        if models.is_due(&needs) {
            tokio::spawn(async move {
                if models.known(&needs).is_some() {
                    sleep(LATER).await;
                }
                let _ = models.ask(&needs).await;
            });
        }
    }

    /// The runtime works for this account.
    pub(super) fn is_account(&self, who: &str) {
        self.runtimes.models.is_of(&self.needs, who);
        if !who.is_empty() {
            self.mind_models();
        }
    }

    /// Finds out how big the models are for the session `who`, which waits for that, but not for long.
    pub(super) fn ask_sizes(&self, who: &str) {
        let list = self.asked_models();
        let (who, inbox) = (who.to_owned(), self.inbox.clone());
        tokio::spawn(async move {
            let ask = Ask::Sizes;
            let list = timeout(PATIENCE, list).await;
            let list = list.unwrap_or_else(|_| Err("no answer".to_owned()));
            let _ = inbox.send(Inbox::Listed { who, ask, list });
        });
    }

    /// Asks for the list for what `who` hands off to a model of its own.
    pub(super) fn ask_for_named(&self, who: &str, spec: AgentSpec) {
        let list = self.asked_models();
        let (who, inbox) = (who.to_owned(), self.inbox.clone());
        tokio::spawn(async move {
            let list = list.await;
            let _ = inbox.send(Inbox::Models { who, spec, list });
        });
    }

    /// The list as it is now. It is asked for to its end even if nobody waits for it any more.
    fn asked_models(&self) -> impl Future<Output = Result<Value, String>> + Send + use<> {
        let (models, needs) = (self.runtimes.models.clone(), self.needs.clone());
        let work = tokio::spawn(async move { models.ask(&needs).await.map(|k| k.answer()) });
        async move { work.await.unwrap_or_else(|e| Err(e.to_string())) }
    }
}
