//! The runtime's answers to what was asked of it.

use cheaphand_protocol::{Event, LONG, ModelInfo, Quota, Way};
use serde_json::{Value, json};

use super::events::{explain, plain_model};
use super::{Ask, Branched, Core, Fx, cost_of, name_of, parts_of, tier_of};
use crate::between::conversation_path;
use crate::json::Json;
use crate::profile::sizes_in;
use crate::prompt::OF_SERVERS;
use crate::runtime::CantOpen;
use crate::spending::{For, unheard};
use crate::store::no_way_in;
use crate::text::first_line;

impl Core {
    pub fn reply(&mut self, ask: Ask, r: Result<Value, String>, now: u64, fx: &mut Fx) {
        match r {
            Ok(v) => self.told(ask, &v, now, fx),
            Err(why) => self.fault(ask, &why, now, fx),
        }
    }

    /// Says so, and where what was said is still to be read.
    fn cant_open(&self, why: &str, fx: &mut Fx) {
        let how = if self.resuming { "resumed" } else { "opened" };
        let mut text = format!("The session can't be {how}: {why}");
        let said = conversation_path(&self.opts.home, &self.session);
        if self.resuming && said.exists() {
            text.push_str(&format!(
                "\nWhat was said in it is still to be read in {}.",
                said.display()
            ));
        }
        fx.error(text);
    }

    /// The session is open, or can't be opened.
    pub fn opened(&mut self, r: Result<(), CantOpen>, fx: &mut Fx) {
        let why = match r {
            Ok(()) => {
                return fx.call(
                    "session.model.getCurrent",
                    self.of(json!({})),
                    Ask::ModelNow,
                );
            }
            Err(CantOpen::Runtime(why) | CantOpen::Lost(why)) => why,
            Err(CantOpen::Setup(why)) => {
                fx.error(why);
                return fx.events.push(Event::Stopped);
            }
        };
        // One with a single size may not take a word on it.
        if self.tiers && why.to_lowercase().contains("tier") {
            self.tiers = false;
            return self.open(fx);
        }
        // A model or an effort from the settings may not be there for this account.
        if !self.effort.is_empty() {
            let who = if self.model.is_empty() {
                "The model"
            } else {
                &self.model
            };
            fx.note(format!(
                "{who} doesn't take the effort {}, so this session goes without it.",
                self.effort
            ));
            self.effort.clear();
            return self.open(fx);
        }
        if !self.model.is_empty() && !self.opts.own_provider && why.contains("odel") {
            fx.note(format!(
                "The model {} can't be used, so Copilot picks one: {why}",
                self.model
            ));
            self.model.clear();
            return self.open(fx);
        }
        self.cant_open(&why, fx);
        fx.events.push(Event::Stopped);
    }

    /// The model that the runtime names in `data`, with what it says of its context.
    pub(super) fn with_tier(&self, model: String, data: &Value) -> String {
        let long = match data.text("contextTier") {
            "" => tier_of(&self.model) == (model.as_str(), true),
            tier => tier == "long_context",
        };
        if long && !model.is_empty() {
            model + LONG
        } else {
            model
        }
    }

    fn open_done(&mut self, now: u64, fx: &mut Fx) {
        self.ready = true;
        if std::mem::replace(&mut self.greeted, true) {
            // It is open again with another profile, and only the runtime has to hear of it all.
            return self.opened_again(now, fx);
        }
        let mut walk = std::mem::take(&mut self.walk);
        self.tell_rest(&mut walk, fx);
        fx.past = self.resuming.then_some(fx.events.len());
        if let Some(p) = &self.unsent {
            let text = self.picked_up(&super::said(p));
            fx.events.push(Event::User { text });
            fx.note(super::UNHEARD);
        }
        self.tell_line(fx);
        if !self.title.is_empty() {
            fx.events.push(Event::Title {
                text: self.title.clone(),
            });
        }
        self.login_if_wanted(fx);
        fx.events.push(Event::Ready {
            model: self.model.clone(),
            effort: self.effort.clone(),
            cwd: self.ground.cwd.display().to_string(),
            resumed: self.resuming,
            mode: self.mode,
            permissions: self.permissions,
            lent: self.lent.told(&self.model, self.mode),
        });
        let cwd = &self.ground.cwd;
        let made = crate::spaces::space_of(&self.opts.home, cwd).is_some();
        if self.resuming
            && !self.opts.child
            && let Some(why) = no_way_in(cwd).filter(|_| !made)
        {
            fx.note(format!(
                "The folder {} {why}. What was said is here to read, and nothing is sent before that is put right. /cd FOLDER goes on elsewhere.",
                cwd.display()
            ));
        }
        if self.goal.is_some() {
            self.push_goal(fx);
        }
        self.mind_intent();
        if self.has_intent() {
            self.push_intent(fx);
        }
        if self.resuming && !self.items.is_empty() {
            // It may be past the limit already; what was typed waits until that is known.
            return self.ask_room(false, fx);
        }
        self.flush_waiting(now, fx);
    }

    fn opened_again(&mut self, now: u64, fx: &mut Fx) {
        self.name_again(fx);
        self.flush_waiting(now, fx);
    }

    /// One in which nothing was said has its name from nobody else.
    pub fn name_again(&self, fx: &mut Fx) {
        if self.named && self.is_new() {
            let name = self.of(json!({"name": name_of(&self.title)}));
            fx.call("session.name.set", name, Ask::Other);
        }
    }

    pub(super) fn ask_room(&mut self, show: bool, fx: &mut Fx) {
        self.sizing |= !show;
        fx.call(
            "session.tools.initializeAndValidate",
            self.of(json!({})),
            Ask::Tools { show },
        );
    }

    fn room(&self, show: bool, fx: &mut Fx) {
        let params =
            json!({"promptTokenLimit": 0, "outputTokenLimit": 0, "resolveOutputTokenLimit": true});
        fx.call(
            "session.metadata.contextInfo",
            self.of(params),
            Ask::Room { show },
        );
    }

    fn sized(&mut self, now: u64, fx: &mut Fx) {
        self.sizing = false;
        self.flush_waiting(now, fx);
    }

    fn told(&mut self, ask: Ask, r: &Value, now: u64, fx: &mut Fx) {
        // The runtime answers these with another request, and says nothing of what that took.
        let what = match ask {
            Ask::GoalCheck => Some(For::Checks),
            Ask::PillWords(_) | Ask::PillDraft => Some(For::Compacting),
            Ask::Aside { .. } => Some(For::Talk),
            _ => None,
        };
        if let Some(what) = what {
            let model = self.model.clone();
            self.charge(what, &model, unheard(), fx);
        }
        match ask {
            Ask::Auth => self.auth(r, fx),
            Ask::AuthWhy => self.auth_why(r, fx),
            Ask::AuthAgain => self.auth_again(r, now, fx),
            Ask::AuthApply { login } => self.auth_applied(r, login, now, fx),
            Ask::LoginLook => self.login_look(r, fx),
            Ask::LoginBegin => self.login_begun(r, fx),
            Ask::LoginStep { flow } => self.login_stepped(&flow, Ok(r), fx),
            Ask::ModelNow => {
                let m = self.with_tier(plain_model(r.text("modelId")), r);
                if !m.is_empty() {
                    self.model = m;
                }
                if self.suit(fx) {
                    return;
                }
                if self.resuming {
                    fx.call("session.getMessages", self.of(json!({})), Ask::History);
                } else {
                    self.open_done(now, fx);
                }
            }
            Ask::History => {
                let start = self.begins_with();
                let all = start.as_ref().map_or(r.list("events"), |m| &m.all);
                for e in all {
                    self.replay(e, fx);
                }
                for p in self.all_points() {
                    self.heard(&p.text);
                }
                self.owes_less();
                self.show_parts_owed(fx);
                if let Some(m) = start {
                    self.begin_with(m, r, fx);
                }
                self.open_done(now, fx);
            }
            Ask::Sizes => {
                self.learn_sizes(r);
                self.open(fx);
            }
            Ask::Models { more } => {
                self.learn_sizes(r);
                fx.events.push(Event::Models {
                    list: r.list("models").iter().map(model_info).collect(),
                    failed: String::new(),
                    more,
                });
            }
            Ask::Quota => {
                let mut list: Vec<Quota> = r
                    .at("quotaSnapshots")
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(name, q)| quota_of(name, q))
                    .collect();
                list.sort_by(|a, b| b.name.cmp(&a.name));
                fx.events.push(Event::Quota { list });
            }
            Ask::Model { id, effort, waited } => {
                self.model_asked = self.model_asked.saturating_sub(1);
                if r.flag("deferred") {
                    self.next_effort = effort;
                    fx.note(format!("The model changes to {id} once this turn is over."));
                    return self.serve(now, fx);
                }
                let now_used = plain_model(r.text("modelId"));
                self.model = if now_used.is_empty() || tier_of(&id).0 == now_used {
                    id
                } else {
                    now_used
                };
                self.effort = effort;
                fx.events.push(Event::ModelChanged {
                    id: self.model.clone(),
                    effort: self.effort.clone(),
                    waited,
                });
                if self.suit(fx) {
                    return;
                }
                if self.items.is_empty() {
                    self.serve(now, fx);
                } else {
                    // It may hold less than the conversation has by now.
                    self.ask_room(false, fx);
                }
            }
            Ask::Tools { show } => self.room(show, fx),
            Ask::Room { show } => {
                let i = r.at("contextInfo");
                if i.is_object() {
                    self.context = i.num("totalTokens");
                    let limit = i.num("limit").max(i.num("promptTokenLimit"));
                    if limit > 0 {
                        self.limit = limit;
                    }
                    self.push_usage(fx);
                }
                if show {
                    let loaded = self.loaded();
                    let mcp = loaded.iter().find(|p| p.name == OF_SERVERS);
                    let mcp = mcp.map_or(0, |p| p.tokens);
                    let parts = parts_of(&[
                        ("system prompt", i.num("systemTokens")),
                        ("tools", i.num("toolDefinitionsTokens").saturating_sub(mcp)),
                        ("MCP tools", mcp),
                        ("conversation", i.num("conversationTokens")),
                    ]);
                    fx.events.push(Event::Context {
                        parts,
                        loaded,
                        limit: self.limit,
                        compact_at: self.compact_at(),
                        profile: self.profile_name().to_owned(),
                    });
                } else {
                    self.sized(now, fx);
                }
            }
            Ask::BranchIn { at, title, rewind } => {
                let Some(start) = self.up_to(r, &at) else {
                    return fx.error("There is no such message to go back to.");
                };
                let p = self.of(json!({"toEventId": self.first, "name": name_of(&title)}));
                let ask = Ask::Branch {
                    at,
                    title,
                    rewind,
                    start: Some(start).filter(|s| !s.is_empty()),
                };
                fx.call("sessions.fork", p, ask);
            }
            Ask::Branch {
                at,
                title,
                rewind,
                start,
            } => {
                let id = r.text("sessionId").to_owned();
                let text = self
                    .all_points()
                    .iter()
                    .find(|p| rewind && p.id == at)
                    .map(|p| self.picked_up(&p.text))
                    .unwrap_or_default();
                fx.branched = Some(Branched {
                    id: id.clone(),
                    at,
                    title,
                    rewind,
                    start,
                });
                fx.events.push(Event::Moved {
                    to: id,
                    how: if rewind { "rewind" } else { "fork" }.to_owned(),
                    text,
                });
            }
            Ask::PillKeep(want) => self.keep_pill(r, &want, now, fx),
            Ask::PillWords(n) => self.pill_words(n, r.text("answer"), now, fx),
            Ask::Give { id } => {
                self.is_given(id, Ok(r.text("messageId")), now, fx);
                self.force_after(now, fx);
            }
            Ask::Append { id } => {
                self.is_added(id, r.flag("updated"), now, fx);
                self.force_after(now, fx);
            }
            Ask::Withdraw { id } => self.is_withdrawn(id, r, now, fx),
            Ask::Pending(no) => self.pending(no, r, now, fx),
            Ask::GiveUp => self.gave_up(r, now, fx),
            Ask::PillDraft => fx.events.push(Event::Draft {
                text: r.text("answer").trim().to_owned(),
            }),
            Ask::PillBack { id } => self.put_back(r, &id, now, fx),
            Ask::SwapEmpty => self.swap_emptied(fx),
            Ask::SwapImport => fx.call("session.getMessages", self.of(json!({})), Ask::SwapPoints),
            Ask::SwapPoints => self.swap_placed(r, now, fx),
            Ask::SwapCheck => self.swap_checked(r, now, fx),
            Ask::Caught => self.caught_up(r, now, fx),
            Ask::GoalCheck => self.goal_checked(Ok(r.text("answer")), now, fx),
            Ask::Aside { question } => fx.events.push(Event::Aside {
                question,
                answer: r.text("answer").to_owned(),
            }),
            Ask::McpLogin { name } => match r.text("authorizationUrl") {
                "" => fx.note(format!("The MCP server {name} is signed in.")),
                url => fx.events.push(Event::Device {
                    url: url.to_owned(),
                    code: String::new(),
                }),
            },
            Ask::Stopped(turn, times) => self.is_stopped(r, (turn, times), now, fx),
            // What comes of these is told by events.
            Ask::Send => self.was_sent(fx),
            Ask::Compact | Ask::SwapAbort | Ask::SwapCompact | Ask::SwapGo | Ask::Other => {}
        }
    }

    /// Which models Copilot calls small.
    fn learn_sizes(&mut self, r: &Value) {
        let sizes = sizes_in(r);
        if !sizes.is_empty() {
            self.sizes = sizes;
        }
    }

    fn fault(&mut self, ask: Ask, why: &str, now: u64, fx: &mut Fx) {
        match ask {
            Ask::Auth => {
                if self.waits_for_auth() {
                    self.open(fx);
                }
            }
            Ask::Sizes => self.open(fx),
            Ask::AuthWhy => self.auth_why(&Value::Null, fx),
            Ask::AuthAgain => self.looked(now, fx),
            Ask::AuthApply { login } => self.auth_applied(&Value::Null, login, now, fx),
            Ask::LoginLook => self.login_begin(fx),
            Ask::LoginStep { flow } => self.login_stepped(&flow, Err(why), fx),
            // The session is open; it only can't say which model it has.
            Ask::ModelNow => self.told(Ask::ModelNow, &Value::Null, now, fx),
            Ask::History => {
                self.cant_open(why, fx);
                fx.events.push(Event::Stopped);
            }
            Ask::Send => {
                self.sending = self.sending.saturating_sub(1);
                // It never got to the conversation, so it goes along with the next try.
                let sent = std::mem::take(&mut self.sent);
                self.begins = None;
                self.unsent = Some(sent).filter(|s| !s.is_empty());
                let (text, way) = explain(&json!({"message": why}), &self.opts);
                fx.failed(text, way);
                self.mind_intent();
                self.failed = true;
                self.turn_over(false, now, fx);
            }
            Ask::PillWords(n) if n != self.pill_no => {}
            Ask::PillKeep(_) | Ask::PillWords(_) | Ask::PillBack { .. } => {
                self.not_compacted(why, now, fx)
            }
            Ask::Give { id } => {
                self.is_given(id, Err(why), now, fx);
                self.force_after(now, fx);
            }
            Ask::Append { id } => {
                self.is_added(id, false, now, fx);
                self.force_after(now, fx);
            }
            Ask::Withdraw { id } => self.is_withdrawn(id, &Value::Null, now, fx),
            // Then it has nothing, as far as that can be known.
            Ask::Pending(no) => self.pending(no, &Value::Null, now, fx),
            Ask::Compact | Ask::SwapCompact => self.summarized(Err(why), now, fx),
            Ask::Tools { show } => self.room(show, fx),
            Ask::Room { show: true } => fx.error(why),
            Ask::Room { show: false } => self.sized(now, fx),
            Ask::SwapAbort
            | Ask::SwapEmpty
            | Ask::SwapImport
            | Ask::SwapPoints
            | Ask::SwapCheck
            | Ask::SwapGo => self.swap_failed(&ask, why, now, fx),
            Ask::Caught => {
                self.again = false;
                fx.failed(
                    format!("The conversation can't be read: {why}\nGo on with /retry."),
                    Way::Retry,
                );
                self.turn_over(false, now, fx);
            }
            Ask::GoalCheck => self.goal_checked(Err(why), now, fx),
            Ask::Model { id, .. } => {
                self.model_asked = self.model_asked.saturating_sub(1);
                let at = now;
                let now = if self.model.is_empty() {
                    "This session stays as it was.".to_owned()
                } else {
                    format!("This session stays with {}.", self.model)
                };
                fx.error(if is_gone(why) {
                    format!("There is no model {id} for your account. {now} /model has those that there are.")
                } else {
                    format!("{} {now}", stopped(&friendly(why)))
                });
                self.serve(at, fx);
            }
            Ask::Models { .. } => fx.events.push(Event::Models {
                list: Vec::new(),
                failed: friendly(why),
                more: false,
            }),
            Ask::Quota
            | Ask::Branch { .. }
            | Ask::BranchIn { .. }
            | Ask::PillDraft
            | Ask::LoginBegin
            | Ask::Aside { .. }
            | Ask::McpLogin { .. } => fx.error(friendly(why)),
            Ask::Stopped(..) | Ask::GiveUp | Ask::Other => {}
        }
    }
}

/// A model as Copilot lists it.
fn model_info(m: &Value) -> ModelInfo {
    let (context, long) = windows(m);
    let prices = m.at("billing").at("tokenPrices");
    let dearer = |what: &str| {
        let price = |v: &Value| v.at(what).as_f64().filter(|p| *p > 0.0);
        let times = Some(price(prices.at("longContext"))? / price(prices)?);
        times.map(|t| format!("{}x", (t * 100.0).round() / 100.0))
    };
    let dearer = |what| dearer(what).filter(|_| long > 0).unwrap_or_default();
    ModelInfo {
        id: m.text("id").to_owned(),
        name: m.text("name").to_owned(),
        context,
        long,
        long_in: dearer("inputPrice"),
        long_out: dearer("outputPrice"),
        efforts: m.texts("supportedReasoningEfforts"),
        effort: m.text("defaultReasoningEffort").to_owned(),
        cost: cost_of(m.at("billing")),
        off: m.at("policy").text("state") == "disabled",
    }
}

/// The most tokens that a conversation has with the model: by itself, and with long context, or 0
/// where that isn't more. What the model writes has room of its own beside that, so it isn't
/// counted, as the runtime doesn't in what it says of a session. The limits in the capabilities are
/// those of the longest.
fn windows(m: &Value) -> (u64, u64) {
    let limits = m.at("capabilities").at("limits");
    let whole = match limits.num("max_prompt_tokens") {
        0 => limits.num("max_context_window_tokens"),
        n => n,
    };
    let prices = m.at("billing").at("tokenPrices");
    let normal = match prices.num("maxPromptTokens") {
        0 => whole,
        n if whole > 0 => n.min(whole),
        n => n,
    };
    let long = prices.at("longContext").num("maxPromptTokens");
    (normal, if long > normal && normal > 0 { long } else { 0 })
}

/// The parts of an account's quota that cheaphand uses. Unlimited ones say little.
fn quota_of(name: &str, q: &Value) -> Option<Quota> {
    let name = match name {
        "premium_interactions" => "premium requests",
        "chat" => "chat",
        _ => return None,
    };
    let limited = !q.flag("isUnlimitedEntitlement");
    Some(Quota {
        name: name.to_owned(),
        used: q.num("usedRequests"),
        limit: if limited {
            q.num("entitlementRequests")
        } else {
            0
        },
        left: q
            .at("remainingPercentage")
            .as_f64()
            .unwrap_or_default()
            .clamp(0.0, 100.0) as u64,
        resets: q.text("resetDate").chars().take(10).collect(),
    })
}

/// Whether a model can't be used since there is none of that name, or none any more.
fn is_gone(why: &str) -> bool {
    let why = why.to_lowercase();
    why.contains("model")
        && [
            "not found",
            "not available",
            "unavailable",
            "unknown",
            "not supported",
            "no such",
            "does not exist",
            "invalid model",
        ]
        .iter()
        .any(|w| why.contains(w))
}

/// With a full stop behind it.
fn stopped(text: &str) -> String {
    if text.ends_with(['.', '!', '?']) {
        text.to_owned()
    } else {
        format!("{text}.")
    }
}

fn friendly(why: &str) -> String {
    // The runtime begins with which of its requests it was, which says nothing to a person.
    let why = { why.strip_prefix("Request ") }
        .and_then(|w| w.split_once(" failed with message: "))
        .map_or(why, |w| w.1);
    if why.starts_with("Not authenticated") {
        "You're not signed in yet. Sign in with /login.".to_owned()
    } else {
        out_of_record(why).unwrap_or_else(|| why.to_owned())
    }
}

/// What a request on the web failed with, which the runtime gives as a record of all it knows.
fn out_of_record(why: &str) -> Option<String> {
    let record: Value = serde_json::from_str(
        why.split_once(", {")
            .map(|r| format!("{{{}", r.1))?
            .as_str(),
    )
    .ok()?;
    match (record.num("status"), record.text("message")) {
        (0, "") => None,
        (0, message) => Some(first_line(message, 200)),
        (status, _) => {
            let text = format!("{status} {}", record.text("statusText"));
            Some(format!("GitHub answered with {}", text.trim_end()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_runtime_says_of_a_request_is_told_plainly() {
        let not = "Not authenticated. Please authenticate first";
        for why in [
            not,
            &format!("Request models.list failed with message: {not}"),
        ] {
            assert_eq!(
                friendly(why),
                "You're not signed in yet. Sign in with /login."
            );
        }
        let failed = |record: &str| friendly(&format!("GenericFailure, {record}"));
        assert_eq!(
            failed(
                r#"{"kind":"http","status":500,"statusText":"Internal Server Error","body":"{}"}"#
            ),
            "GitHub answered with 500 Internal Server Error"
        );
        assert_eq!(failed(r#"{"message":"no route to it"}"#), "no route to it");
        assert_eq!(friendly("One, {two}"), "One, {two}");
        assert_eq!(friendly("Request a.b failed with message: No."), "No.");
        assert_eq!(friendly("Request to stop."), "Request to stop.");
    }
}
