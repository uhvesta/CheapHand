//! Keeps what a provider has cached of a conversation while the session waits for its tools. The
//! cache goes away some minutes after the last request, and the next one then pays for the whole
//! conversation again. A tiny request reads it once more, which costs a tenth or less of that, and
//! has it stay.
//!
//! It goes out from a copy of the session that ends before the model's last answer, so it begins with
//! the very words of the last request. The session itself never hears of it.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use copilot_sdk::Client;
use copilot_sdk::types::MessageOptions;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::config::{Env, Stamp, stamp_of};
use crate::glob::fits;
use crate::json::Json;
use crate::leftover::name_of_copy;
use crate::runtime::{SessionSetup, plain};
use crate::unlisted::keep_out;

/// What the copy is asked. Whatever is said to it is paid for in full, so it is short.
const ASKS: &str = "Reply with OK and nothing else.";
const PATIENCE: Duration = Duration::from_secs(60);
/// Below this there is little to lose, and an answer costs as much.
const FEWEST: u64 = 4096;
/// How many requests cost as much as losing the cache, where nobody says what either does. It is what
/// the dearest of the usual prices give: a tenth for what is read, against one and a quarter.
const USUAL: u32 = 10;
/// Most of the time that is left for a request to get there.
const LONGEST_LEAD: u64 = 120;
/// How long a command in the background counts as work that ends, in seconds. Most builds are over by
/// then, and what still runs is more likely a server, which nobody waits for.
const ENDS_BY: u64 = 15 * 60;
/// How often a session finds nothing in the cache before it stops trying.
const MISSES: u8 = 2;

/// Where the user says how long what is cached.
pub fn times_path(home: &Path) -> PathBuf {
    home.join("cache.toml")
}

/// Seconds, as `300` or as `90s`, `5m` or `1h`.
fn seconds<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Told {
        Number(u64),
        Text(String),
    }
    let read = |t: &str| {
        let t = t.trim();
        let (n, unit) = match t.strip_suffix(['s', 'm', 'h']) {
            Some(n) => (n, &t[n.len()..]),
            None => (t, "s"),
        };
        let unit = match unit {
            "h" => 3600,
            "m" => 60,
            _ => 1,
        };
        n.trim().parse::<u64>().ok()?.checked_mul(unit)
    };
    let n = match Told::deserialize(d) {
        Ok(Told::Number(n)) => Some(n),
        Ok(Told::Text(t)) => read(&t),
        Err(_) => None,
    };
    // A day is longer than any provider keeps it.
    n.filter(|n| (1..=86_400).contains(n))
        .map(Some)
        .ok_or_else(|| {
            serde::de::Error::custom("a time is written like \"90s\", \"5m\" or \"1h\", up to 24h")
        })
}

/// What the file says of all models, or of some by their names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Rule {
    on: Option<bool>,
    #[serde(deserialize_with = "seconds")]
    lasts: Option<u64>,
    #[serde(deserialize_with = "seconds")]
    before: Option<u64>,
    most: Option<u32>,
    min_tokens: Option<u64>,
    #[serde(deserialize_with = "seconds")]
    background: Option<u64>,
}

impl Rule {
    fn or(&self, other: &Self) -> Self {
        Self {
            on: self.on.or(other.on),
            lasts: self.lasts.or(other.lasts),
            before: self.before.or(other.before),
            most: self.most.or(other.most),
            min_tokens: self.min_tokens.or(other.min_tokens),
            background: self.background.or(other.background),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct File {
    on: Option<bool>,
    #[serde(deserialize_with = "seconds")]
    before: Option<u64>,
    most: Option<u32>,
    min_tokens: Option<u64>,
    #[serde(deserialize_with = "seconds")]
    background: Option<u64>,
    models: BTreeMap<String, Rule>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Times {
    all: Rule,
    models: BTreeMap<String, Rule>,
}

impl Times {
    pub fn read(text: &str) -> Result<Self, String> {
        let said = |e: toml::de::Error| {
            let line = e.span().map(|s| text[..s.start].matches('\n').count() + 1);
            let line = line.map(|l| format!("line {l}: ")).unwrap_or_default();
            format!("{line}{}", e.message().trim_end())
        };
        let f: File = toml::from_str(text).map_err(said)?;
        Ok(Self {
            all: Rule {
                on: f.on,
                lasts: None,
                before: f.before,
                most: f.most,
                min_tokens: f.min_tokens,
                background: f.background,
            },
            models: f.models,
        })
    }

    /// Those of the user, or none where there is no file.
    pub fn load(home: &Path) -> Result<Self, String> {
        let at = times_path(home);
        let text = match fs::read_to_string(&at) {
            Ok(t) => t,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("{}: {e}", at.display())),
        };
        Self::read(&text).map_err(|e| format!("{}: {e}", at.display()))
    }

    /// What holds for a model: of the names that fit, the one that says most of it.
    fn of(&self, model: &str) -> Rule {
        let fit = self.models.iter().filter(|(name, _)| fits(name, model));
        let best = fit.max_by_key(|(name, _)| name.chars().filter(|c| *c != '*').count());
        best.map_or_else(|| self.all.clone(), |(_, r)| r.or(&self.all))
    }
}

/// How long a model is known to be cached through Copilot, where the runtime doesn't say it with the
/// answer. Of others nothing is known, and nothing is sent. docs/performance.md says from where.
fn known(model: &str) -> Option<u64> {
    if model.starts_with("claude-") {
        return Some(300);
    }
    if model.to_lowercase().starts_with("mai-") {
        return Some(1800);
    }
    let v = model.strip_prefix("gpt-")?.split('-').next()?;
    let (major, minor) = v.split_once('.').unwrap_or((v, "0"));
    let v = (major.parse::<u32>().ok()?, minor.parse::<u32>().ok()?);
    (v >= (5, 6)).then_some(1800)
}

/// What a token costs that is read from the cache, and one that isn't there any more, in billionths
/// of an AI credit.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Prices {
    read: Option<f64>,
    anew: Option<f64>,
}

impl Prices {
    /// Copilot tells the prices with what a request cost.
    fn learn(&mut self, usage: &Value) {
        for d in usage.at("copilotUsage").list("tokenDetails") {
            let per = d.at("costPerBatch").as_f64().unwrap_or_default();
            let of = d.at("batchSize").as_f64().unwrap_or_default();
            if per <= 0.0 || of <= 0.0 {
                continue;
            }
            let one = per / of;
            match d.text("tokenType") {
                "cache_read" => self.read = Some(one),
                // To write it costs more than to read it plainly, where there is a price for that.
                "cache_write" | "input" => self.anew = Some(self.anew.map_or(one, |a| a.max(one))),
                _ => {}
            }
        }
    }

    /// After how many requests they have cost as much as the cache is worth.
    fn even(&self) -> u32 {
        match (self.read, self.anew) {
            // The prices are no round numbers in binary.
            (Some(r), Some(a)) => ((a - r) / r + 1e-6).clamp(0.0, 1000.0) as u32,
            _ => USUAL,
        }
    }
}

/// What the provider has of the conversation since the last request.
#[derive(Debug, Clone, Default)]
struct Held {
    model: String,
    /// The last answer of the model, before which the copy ends.
    answer: String,
    tokens: u64,
    /// When the last request that read it began: by the clock that times are counted on here, and by
    /// the one that goes on while the machine sleeps.
    from: u64,
    wall: u64,
    /// How long it stays, as far as the runtime said.
    told: Option<u64>,
    /// Copilot counts tokens for it, or a provider of the user's own does.
    by_token: bool,
}

/// Whether and when the session's cache is to be read again.
#[derive(Debug, Default)]
pub(crate) struct Warmth {
    pub on: bool,
    times: Times,
    stamp: Option<Stamp>,
    held: Option<Held>,
    prices: Prices,
    /// The model that the prices are of.
    priced: String,
    /// How many requests went out since the session's own last one.
    sent: u32,
    /// One is on its way.
    pub under_way: bool,
    /// It waits for the session to be opened again.
    pub waits: bool,
    misses: u8,
    /// How the session was opened, which the copy has to be too.
    pub setup: Option<SessionSetup>,
}

/// What a request on the side is to be made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ping {
    pub answer: String,
    pub model: String,
}

impl Warmth {
    /// Reads the times again if the file changed, and gives what is wrong with it.
    pub fn look(&mut self, home: &Path) -> Option<String> {
        let now = stamp_of(&times_path(home));
        if now == self.stamp {
            return None;
        }
        self.stamp = now;
        match Times::load(home) {
            Ok(t) => {
                self.times = t;
                None
            }
            Err(why) => {
                self.times = Times::default();
                Some(format!("{why}. Until that is right, the usual times hold."))
            }
        }
    }

    /// Something happened in the session. `now` and `wall` are in milliseconds.
    pub fn heard(&mut self, kind: &str, id: &str, data: &Value, own: bool, now: u64, wall: u64) {
        match kind {
            "assistant.usage" => {
                let model = crate::core::plain_model(data.text("model"));
                self.learn(&model, data);
                let took = data.num("duration");
                let tokens = data.num("cacheReadTokens") + data.num("cacheWriteTokens");
                self.sent = 0;
                self.waits = false;
                self.held = Some(Held {
                    model,
                    answer: String::new(),
                    tokens,
                    from: now.saturating_sub(took),
                    wall: wall.saturating_sub(took),
                    told: lasts(data),
                    by_token: own || data.at("copilotUsage").num("totalNanoAiu") > 0,
                });
            }
            "assistant.message" => {
                if let Some(h) = self.held.as_mut().filter(|h| h.answer.is_empty()) {
                    id.clone_into(&mut h.answer);
                }
            }
            // The next request reads it by itself, or it isn't the same conversation any more.
            "assistant.turn_start"
            | "session.model_change"
            | "session.compaction_start"
            | "session.compaction_complete"
            | "session.context_cleared"
            | "session.truncation"
            | "session.snapshot_rewind" => self.held = None,
            _ => {}
        }
    }

    pub fn forget(&mut self) {
        self.held = None;
    }

    fn learn(&mut self, model: &str, usage: &Value) {
        if self.priced != model {
            self.prices = Prices::default();
            model.clone_into(&mut self.priced);
            self.misses = 0;
        }
        self.prices.learn(usage);
    }

    /// When the next request is due, if there is to be one while the session's tools work.
    pub fn due(&self) -> Option<u64> {
        let h = self.held.as_ref().filter(|h| !h.answer.is_empty())?;
        if !self.on || self.under_way || self.waits || !h.by_token || self.misses >= MISSES {
            return None;
        }
        let r = self.times.of(&h.model);
        let most = r.most.unwrap_or_else(|| self.prices.even());
        if r.on == Some(false)
            || h.tokens < r.min_tokens.unwrap_or(FEWEST).max(1)
            || self.sent >= most
        {
            return None;
        }
        let lasts = self.lasts(h, &r)?;
        let before = r.before.unwrap_or((lasts / 5).min(LONGEST_LEAD));
        // One that is as long as all of it leaves half.
        let before = if before < lasts { before } else { lasts / 2 };
        Some(h.from + (lasts - before) * 1000)
    }

    /// How long a command in the background is worth it. Where the cache stays longer than most of them
    /// run, that is long enough for one request.
    pub fn background(&self) -> Duration {
        let r = |h: &Held| {
            let r = self.times.of(&h.model);
            let usual = || self.lasts(h, &r).unwrap_or_default().max(ENDS_BY);
            r.background.unwrap_or_else(usual)
        };
        Duration::from_secs(self.held.as_ref().map(r).unwrap_or_default())
    }

    fn lasts(&self, h: &Held, r: &Rule) -> Option<u64> {
        r.lasts.or(h.told).or_else(|| known(&h.model))
    }

    /// The request that is due by now. There is none once the cache is gone, as after a question that
    /// waited for long, or a night with the machine asleep.
    pub fn take(&mut self, now: u64, wall: u64) -> Option<Ping> {
        if self.due()? > now {
            return None;
        }
        let h = self.held.as_ref()?;
        let lasts = self.lasts(h, &self.times.of(&h.model))? * 1000;
        if now.saturating_sub(h.from) >= lasts || wall.saturating_sub(h.wall) >= lasts {
            self.held = None;
            return None;
        }
        self.under_way = true;
        Some(Ping {
            answer: h.answer.clone(),
            model: h.model.clone(),
        })
    }

    /// The request for `answer` is over, which began at that time.
    pub fn read(&mut self, answer: &str, usage: Option<&Value>, from: u64, wall: u64) {
        self.under_way = false;
        self.sent += 1;
        let hit = usage.map(|u| {
            self.prices.learn(u);
            u.num("cacheReadTokens")
        });
        // The session may have gone on meanwhile, and then this says nothing of what it has now.
        let Some(h) = self.held.as_mut().filter(|h| h.answer == answer) else {
            return;
        };
        // Where it wasn't read, it was gone before its time, or isn't what was sent. Each further one
        // would cost what they are to save.
        if hit.is_some_and(|n| n * 2 >= h.tokens) {
            h.from = from;
            h.wall = wall;
            h.told = usage.and_then(lasts).or(h.told);
        } else {
            self.misses += u8::from(hit.is_some());
            self.held = None;
        }
    }
}

/// How long the runtime says that it stays, in seconds.
fn lasts(usage: &Value) -> Option<u64> {
    ["cacheTtlSeconds", "cachePolicyTtlSeconds"]
        .iter()
        .map(|k| usage.num(k))
        .find(|n| *n > 0)
}

/// Sends the request from a copy of the session `of`, and gives what the runtime says it used.
pub(crate) async fn read_again(
    client: &Client,
    of: &str,
    ping: &Ping,
    mut setup: SessionSetup,
    env: Env,
) -> Result<Value, String> {
    if !setup.mcp.is_empty() {
        // Its servers aren't started a second time, only their tools are named.
        let r = client
            .call(
                "session.tools.getCurrentMetadata",
                Some(json!({"sessionId": of})),
            )
            .await
            .map_err(|e| plain(&e))?;
        setup.stands_in(r.list("tools").to_vec());
    }
    let copy = client
        .call(
            "sessions.fork",
            Some(json!({"sessionId": of, "toEventId": ping.answer, "name": name_of_copy()})),
        )
        .await
        .map_err(|e| plain(&e))?;
    let id = copy.text("sessionId").to_owned();
    if id.is_empty() {
        return Err("the session can't be copied".to_owned());
    }
    let name = id.clone();
    let _ = tokio::task::spawn_blocking(move || keep_out(&env, &name)).await;
    setup.id.clone_from(&id);
    // They are for what the user says and the agent does.
    setup.hook_dirs.clear();
    let used = ask(client, setup).await;
    let _ = client
        .call("session.delete", Some(json!({"sessionId": id})))
        .await;
    used
}

async fn ask(client: &Client, setup: SessionSetup) -> Result<Value, String> {
    // It is asked for nothing that would need a tool, and gets a no if it calls one.
    let (to, none) = mpsc::unbounded_channel();
    drop(none);
    let (session, mut events) = setup
        .open(client, true, to)
        .await
        .map_err(|e| e.to_string())?;
    session
        .send(MessageOptions::new(ASKS).with_max_tool_turns(1))
        .await
        .map_err(|e| plain(&e))?;
    let used = async {
        let mut used = None;
        while let Ok(e) = events.recv().await {
            match e.event_type.as_str() {
                "assistant.usage" if used.is_none() => used = Some(e.data),
                "session.error" if used.is_none() => {
                    return Err(e.data.text("message").to_owned());
                }
                "session.idle" | "session.shutdown" => break,
                _ => {}
            }
        }
        used.ok_or_else(|| "it gave no answer".to_owned())
    };
    let r = timeout(PATIENCE, used).await;
    if r.is_err() {
        let _ = session.abort().await;
    }
    r.unwrap_or_else(|_| Err("no answer".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: u64 = 60_000;

    fn times(text: &str) -> Times {
        Times::read(text).unwrap()
    }

    /// What Copilot tells of a request to Opus with 100,000 tokens.
    fn usage(model: &str, more: Value) -> Value {
        let price = |of: &str, n: u64| json!({"tokenType": of, "batchSize": 1_000_000, "costPerBatch": n, "tokenCount": 1});
        let mut u = json!({"model": model, "duration": 5000, "cacheReadTokens": 90_000, "cacheWriteTokens": 10_000,
            "copilotUsage": {"totalNanoAiu": 7_000_000_000u64, "tokenDetails": [
                price("input", 400_000), price("cache_read", 20_000), price("cache_write", 500_000), price("output", 2_000_000)]}});
        let all = u.as_object_mut().unwrap();
        for (k, v) in more.as_object().unwrap() {
            all.insert(k.clone(), v.clone());
        }
        u
    }

    /// One whose last request to `model` began at minute 1, and whose tools work since.
    fn after(model: &str, more: Value, text: &str) -> Warmth {
        let mut w = Warmth {
            on: true,
            times: times(text),
            ..Warmth::default()
        };
        let u = usage(model, more);
        w.heard("assistant.usage", "", &u, false, M + 5000, M + 5000);
        w.heard(
            "assistant.message",
            "a1",
            &json!({}),
            false,
            M + 5000,
            M + 5000,
        );
        w
    }

    #[test]
    fn times_are_read_as_people_write_them() {
        let t = times(
            "before = 30\nmost = 7\n[models.\"claude-*\"]\nlasts = \"5m\"\n\
             [models.\"claude-opus-*\"]\nlasts = \"1h\"\nbefore = \"90s\"\n[models.grok]\non = false\n",
        );
        let of = |m: &str| {
            let r = t.of(m);
            (r.on, r.lasts, r.before, r.most)
        };
        assert_eq!(of("claude-haiku-5.5"), (None, Some(300), Some(30), Some(7)));
        assert_eq!(of("claude-opus-5.5"), (None, Some(3600), Some(90), Some(7)));
        assert_eq!(of("grok"), (Some(false), None, Some(30), Some(7)));
        assert_eq!(of("other"), (None, None, Some(30), Some(7)));
        assert_eq!(times(""), Times::default());
        for (text, says) in [
            (
                "most = 1\n[models.x]\nlast = \"5m\"",
                "line 3: unknown field `last`",
            ),
            ("before = \"soon\"", "line 1: a time is written like"),
            ("before = \"3d\"", "line 1: a time is written like"),
            ("[models.x]\nlasts = 0", "line 2: a time is written like"),
            ("most = ", "line 1: "),
        ] {
            let e = Times::read(text).unwrap_err();
            assert!(e.starts_with(says), "{text}: {e}");
        }
    }

    #[test]
    fn each_model_has_its_time() {
        for (model, lasts) in [
            ("claude-opus-5.5", Some(300)),
            ("gpt-5.6-sol", Some(1800)),
            ("gpt-6-luna", Some(1800)),
            ("gpt-6.2-sol", Some(1800)),
            ("mai-code-2", Some(1800)),
            ("gpt-5.4-nano", None),
            ("gpt-5.3-codex", None),
            ("gpt-4o", None),
            ("gemini-4-neon", None),
            ("grok-4.7", None),
        ] {
            assert_eq!(known(model), lasts, "{model}");
        }
        let due = |model: &str, more: Value, text: &str| after(model, more, text).due();
        // A minute before the end of five, and two before that of thirty, from the begin of the request.
        assert_eq!(due("claude-x", json!({}), ""), Some(5 * M));
        assert_eq!(due("gpt-6-sol", json!({}), ""), Some(29 * M));
        // What the runtime says of the request comes first, and what the user says before that.
        let hour = || json!({"cacheTtlSeconds": 3600, "cachePolicyTtlSeconds": 300});
        assert_eq!(due("claude-x", hour(), ""), Some(59 * M));
        let own = "[models.\"claude-*\"]\nlasts = \"10m\"";
        assert_eq!(due("claude-x", hour(), own), Some(9 * M));
        assert_eq!(due("grok-4.7", json!({}), ""), None);
        let grok = "[models.\"grok-*\"]\nlasts = \"10m\"\nbefore = \"20m\"";
        assert_eq!(due("grok-4.7", json!({}), grok), Some(6 * M));
    }

    #[test]
    fn nothing_is_sent_that_would_save_nothing() {
        // A plan that counts requests and not tokens, or a cost that isn't told.
        for u in [json!({}), json!({"totalNanoAiu": 0})] {
            assert_eq!(
                after("claude-x", json!({"copilotUsage": u}), "").due(),
                None
            );
        }
        let few = json!({"cacheReadTokens": 0, "cacheWriteTokens": 3000});
        assert_eq!(after("claude-x", few, "").due(), None);
        let mut w = after("claude-x", json!({}), "");
        w.on = false;
        assert_eq!(w.due(), None);
        w.on = true;
        for kind in [
            "assistant.turn_start",
            "session.model_change",
            "session.compaction_start",
        ] {
            let mut w = after("claude-x", json!({}), "");
            w.heard(kind, "", &json!({}), false, 2 * M, 2 * M);
            assert_eq!(w.due(), None, "{kind}");
        }
    }

    #[test]
    fn a_command_in_the_background_counts_for_a_while() {
        let of = |model, text| after(model, json!({}), text).background().as_secs() / 60;
        assert_eq!(of("claude-opus-5.5", ""), 15);
        assert_eq!(of("gpt-6.2-sol", ""), 30);
        let own = "background = \"40m\"\n[models.\"gpt-*\"]\nbackground = \"2m\"";
        assert_eq!(of("claude-opus-5.5", own), 40);
        assert_eq!(of("gpt-6.2-sol", own), 2);
    }

    #[test]
    fn they_stop_once_they_cost_what_the_cache_is_worth() {
        let went = |w: &mut Warmth, hit: u64| {
            let mut n = 0;
            while let Some(at) = w.due() {
                let p = w.take(at, at).unwrap();
                assert_eq!((w.take(at, at), w.due()), (None, None));
                let u = usage("claude-x", json!({"cacheReadTokens": hit}));
                w.read(&p.answer, Some(&u), at, at);
                n += 1;
            }
            n
        };
        // To read costs 2 where to write it again costs 50.
        assert_eq!(went(&mut after("claude-x", json!({}), ""), 100_000), 24);
        assert_eq!(
            went(&mut after("claude-x", json!({}), "most = 3"), 100_000),
            3
        );
        // Without prices, a tenth is taken for what is usual.
        let bare = json!({"copilotUsage": {"totalNanoAiu": 5}});
        let mut w = after("claude-x", bare, "");
        assert_eq!(w.prices.even(), USUAL);
        // One that found nothing is the last until the session asks again, and after two of them none is
        // sent any more.
        assert_eq!(went(&mut w, 20), 1);
        let again = |w: &mut Warmth| {
            w.heard(
                "assistant.usage",
                "",
                &usage("claude-x", json!({})),
                false,
                M,
                M,
            );
            w.heard("assistant.message", "a2", &json!({}), false, M, M);
        };
        again(&mut w);
        assert_eq!(went(&mut w, 20), 1);
        again(&mut w);
        assert_eq!(went(&mut w, 20), 0);
    }

    #[test]
    fn one_that_comes_too_late_isnt_sent() {
        // A question waited for long, or the machine slept, which only one of the clocks knows.
        let mut w = after("claude-x", json!({}), "");
        assert_eq!(w.take(4 * M, 4 * M), None);
        assert!(w.due().is_some());
        assert_eq!(w.take(6 * M, 6 * M), None);
        assert_eq!(w.due(), None);
        let mut w = after("claude-x", json!({}), "");
        assert_eq!(w.take(5 * M, 500 * M), None);
        assert_eq!(w.due(), None);
        // The session went on before the answer came, which says nothing of what it has now.
        let mut w = after("claude-x", json!({}), "");
        let p = w.take(5 * M, 5 * M).unwrap();
        w.heard("assistant.turn_start", "", &json!({}), false, 5 * M, 5 * M);
        w.heard(
            "assistant.usage",
            "",
            &usage("claude-x", json!({})),
            false,
            6 * M,
            6 * M,
        );
        w.heard("assistant.message", "a2", &json!({}), false, 6 * M, 6 * M);
        w.read(&p.answer, None, 5 * M, 5 * M);
        assert_eq!(w.due(), Some(10 * M - 5000));
    }
}
