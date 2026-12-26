//! What a session used, request by request, in `usage.json` of its folder. Copilot says with each
//! answer what it cost, and the runtime hands that on; what it says nothing of is counted as
//! untold and never guessed.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use cheaphand_protocol::{AgentUse, ModelUse, Parts, SessionUse, Spending, Tally};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::write_whole;
use crate::json::Json;
use crate::store::{
    HANDED, SessionInfo, left_for, list_sessions, load_about, session_dir, sessions_beside,
};
use crate::text::first_line;

/// How many turns and sub-agents are kept one by one. The sums have the others too.
const MOST: usize = 1000;

/// What a request was for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum For {
    Talk,
    Compacting,
    Checks,
    /// Keeping the conversation in the provider's cache.
    Warming,
    /// The sub-agent that this call started, and the call of the one above it.
    Agent {
        call: String,
        above: String,
        task: String,
    },
}

/// One request, or a few that were told of together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Charge {
    pub what: For,
    pub model: String,
    pub used: Tally,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct TurnUse {
    /// The user's message that began it.
    pub id: String,
    pub used: Parts,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Ledger {
    pub session: Parts,
    pub models: BTreeMap<String, Tally>,
    pub agents: Vec<AgentUse>,
    pub turns: Vec<TurnUse>,
    /// The session is older than this file.
    pub partly: bool,
}

/// What a request took, from what the runtime says of it.
pub(crate) fn tally_of(v: &Value) -> Tally {
    let nano = v.at("copilotUsage").at("totalNanoAiu").as_f64();
    let requests = v.num("requestCount").max(1);
    // Of several, some may have had no cost told, but not how many.
    let untold = match (nano, v.text("aiCreditsStatus")) {
        (None, _) | (_, "unavailable") => requests,
        (_, "partial") => 1,
        _ => 0,
    };
    Tally {
        requests,
        untold,
        input: v.num("inputTokens"),
        output: v.num("outputTokens"),
        cached: v.num("cacheReadTokens"),
        nano: nano.unwrap_or_default().max(0.0).round() as u64,
    }
}

/// A request that the runtime makes for a question on the side, and says nothing of.
pub(crate) fn unheard() -> Tally {
    Tally {
        requests: 1,
        untold: 1,
        ..Tally::default()
    }
}

fn path(home: &Path, id: &str) -> PathBuf {
    session_dir(home, id).join("usage.json")
}

/// What a session used in all so far, in thousandths of an AI credit.
pub fn millicredits_of(home: &Path, id: &str) -> u64 {
    Ledger::load(home, id).map_or(0, |l| l.total().nano / 1_000_000)
}

impl Ledger {
    /// That of an earlier session, or `None` where nothing was counted yet.
    pub fn load(home: &Path, id: &str) -> Option<Self> {
        let text = fs::read_to_string(path(home, id)).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Without it only the count is lost, and everything else goes on.
    pub fn save(&self, home: &Path, id: &str) {
        let _ = fs::create_dir_all(session_dir(home, id));
        let text = serde_json::to_string(self).unwrap_or_default();
        let _ = write_whole(&path(home, id), &text);
    }

    pub fn total(&self) -> Tally {
        self.session.total()
    }

    pub fn begin_turn(&mut self, id: &str) {
        if self.turns.len() == MOST {
            self.turns.remove(0);
        }
        self.turns.push(TurnUse {
            id: id.to_owned(),
            ..TurnUse::default()
        });
    }

    pub fn turn(&self, id: &str) -> Option<&TurnUse> {
        self.turns.iter().rev().find(|t| t.id == id)
    }

    /// A message has another id now.
    pub fn rename(&mut self, was: &str, now: &str) {
        for t in self.turns.iter_mut().filter(|t| t.id == was) {
            now.clone_into(&mut t.id);
        }
    }

    pub fn add(&mut self, c: &Charge) {
        *self.models.entry(c.model.clone()).or_default() += c.used;
        let turn = self.turns.last_mut().map(|t| &mut t.used);
        for p in [Some(&mut self.session), turn].into_iter().flatten() {
            *match c.what {
                For::Talk => &mut p.talk,
                For::Compacting => &mut p.compacting,
                For::Checks => &mut p.checks,
                For::Warming => &mut p.warming,
                For::Agent { .. } => &mut p.agents,
            } += c.used;
        }
        let For::Agent { call, above, task } = &c.what else {
            return;
        };
        if let Some(a) = self.agents.iter_mut().rev().find(|a| a.call == *call) {
            a.used += c.used;
            a.model.clone_from(&c.model);
            return;
        }
        if self.agents.len() < MOST {
            self.agents.push(AgentUse {
                call: call.clone(),
                above: above.clone(),
                task: first_line(task, 80),
                model: c.model.clone(),
                used: c.used,
            });
        }
    }

    /// Each sub-agent followed by those that it started.
    fn agents_in_order(&self) -> Vec<AgentUse> {
        let known: HashSet<_> = self.agents.iter().map(|a| a.call.as_str()).collect();
        let mut out = Vec::new();
        let mut next: Vec<&AgentUse> = self.agents.iter().rev().collect();
        next.retain(|a| !known.contains(a.above.as_str()));
        while let Some(a) = next.pop() {
            let own = self.agents.iter().rev();
            next.extend(own.filter(|k| k.above == a.call && k.call != a.call));
            out.push(a.clone());
        }
        out
    }

    /// All there is to say of what the session `id` used.
    pub fn told(&self, home: &Path, id: &str, own_provider: bool) -> Spending {
        let all = list_sessions(home);
        let ids = was_too(&all, id);
        let mut models = self.models.clone();
        let mut beside = Vec::new();
        let chats = sessions_beside(home);
        let left = left_by(&chats);
        for s in chats {
            // One that goes on elsewhere since a rewind counts there.
            if !ids.contains(&s.origin.from) || left.contains(&s.id) {
                continue;
            }
            let Some(l) = Self::load(home, &s.id) else {
                continue;
            };
            for (m, t) in &l.models {
                *models.entry(m.clone()).or_default() += *t;
            }
            beside.push(SessionUse {
                title: s.title,
                how: s.origin.how,
                used: l.total(),
                session: s.id,
            });
        }
        let mut models: Vec<_> = models
            .into_iter()
            .map(|(model, used)| ModelUse { model, used })
            .collect();
        models.sort_by_key(|m| std::cmp::Reverse((m.used.nano, m.used.input + m.used.output)));
        let (under, below) = under(home, &all, &ids);
        Spending {
            turn: self.turns.last().map(|t| t.used).unwrap_or_default(),
            session: self.session,
            beside,
            models,
            agents: self.agents_in_order(),
            under,
            below,
            own_provider,
            partly: self.partly,
        }
    }
}

/// The session and those that it goes on from since a rewind.
fn was_too(all: &[SessionInfo], id: &str) -> Vec<String> {
    let mut ids = vec![id.to_owned()];
    while let Some(s) = all.iter().find(|s| Some(&s.id) == ids.last())
        && s.origin.how == "rewind"
        && !ids.contains(&s.origin.from)
    {
        ids.push(s.origin.from.clone());
    }
    ids
}

/// Those that were left with a rewind.
fn left_by(all: &[SessionInfo]) -> HashSet<String> {
    left_for(all).into_keys().map(str::to_owned).collect()
}

/// How many sessions stand under the one with these ids in the tree, and what they and the chats
/// beside them used.
fn under(home: &Path, all: &[SessionInfo], ids: &[String]) -> (u64, Tally) {
    let mut kids: HashMap<String, Vec<&str>> = HashMap::new();
    for s in all {
        let above = match load_about(home, &s.id).parent {
            p if p == "-" => continue,
            p if p.is_empty() => s.origin.from.clone(),
            p => p,
        };
        kids.entry(above).or_default().push(&s.id);
    }
    let mut found = HashSet::new();
    let mut next: Vec<_> = ids
        .iter()
        .filter_map(|i| kids.remove(i))
        .flatten()
        .collect();
    while let Some(k) = next.pop() {
        next.extend(kids.remove(k).unwrap_or_default());
        found.insert(k);
    }
    // One that was rewound goes on in another, which has what it used too.
    let left = left_by(all);
    let chats = sessions_beside(home);
    let over = left_by(&chats);
    let chats = chats.iter().filter(|c| !over.contains(&c.id));
    let chats = chats.filter(|c| found.contains(&*c.origin.from));
    let chats: Vec<_> = chats.map(|c| c.id.as_str()).collect();
    found.retain(|k| !left.contains(*k) && !ids.iter().any(|i| i == k));
    // What was handed off counts where that was done, until the user goes on with it by itself.
    let handed = |k: &str| all.iter().any(|s| s.id == k && s.origin.how == HANDED);
    found.retain(|k| !handed(k) || path(home, k).exists());
    let mut sum = Tally::default();
    for l in found.iter().chain(&chats) {
        sum += Ledger::load(home, l).map(|l| l.total()).unwrap_or_default();
    }
    (found.len() as u64, sum)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::store::{Origin, save_session};

    fn told(milli: u64) -> Tally {
        tally_of(
            &json!({"inputTokens": 100, "outputTokens": 10, "aiCreditsStatus": "complete",
            "copilotUsage": {"totalNanoAiu": milli * 1_000_000}}),
        )
    }

    fn charge(what: For, model: &str, used: Tally) -> Charge {
        Charge {
            what,
            model: model.into(),
            used,
        }
    }

    fn agent(call: &str, above: &str) -> For {
        For::Agent {
            call: call.into(),
            above: above.into(),
            task: format!("task of {call}"),
        }
    }

    #[test]
    fn what_no_cost_is_told_of_is_no_zero() {
        let free = told(0);
        assert_eq!((free.untold, free.credits()), (0, Some(0)));
        for v in [
            json!({"inputTokens": 5}),
            json!({"inputTokens": 5, "copilotUsage": {"totalNanoAiu": 0}, "aiCreditsStatus": "unavailable"}),
        ] {
            let t = tally_of(&v);
            assert_eq!((t.input, t.untold, t.credits()), (5, 1, None));
        }
        let mut some = told(1500);
        some += tally_of(&json!({}));
        assert_eq!((some.requests, some.untold), (2, 1));
        assert_eq!(some.credits(), Some(1_500_000_000));
        // A summary can take several requests, told of together.
        let t = tally_of(
            &json!({"requestCount": 3, "copilotUsage": {"totalNanoAiu": 9.0}, "aiCreditsStatus": "partial"}),
        );
        assert_eq!((t.requests, t.untold, t.nano), (3, 1, 9));
    }

    #[test]
    fn the_parts_are_the_whole_whichever_way_it_is_cut() {
        let mut l = Ledger::default();
        // A chat that is resumed may use something before anybody says anything.
        l.add(&charge(For::Compacting, "big", told(100)));
        l.begin_turn("one");
        l.add(&charge(For::Talk, "big", told(2000)));
        l.add(&charge(agent("a", ""), "small", told(300)));
        l.add(&charge(agent("b", "a"), "small", told(40)));
        l.begin_turn("two");
        l.add(&charge(For::Checks, "small", told(5)));
        l.add(&charge(agent("c", ""), "big", told(7)));
        l.add(&charge(agent("a", ""), "small", told(1)));
        let t = tempfile::tempdir().unwrap();
        l.save(t.path(), "s");
        assert_eq!(Ledger::load(t.path(), "s").as_ref(), Some(&l));
        let s = l.told(t.path(), "s", false);
        assert_eq!(s.total().nano, 2_453_000_000);
        let by_model: u64 = s.models.iter().map(|m| m.used.nano).sum();
        assert_eq!(by_model, s.total().nano);
        assert_eq!(s.models[0].model, "big");
        assert_eq!(s.turn.total().nano, 13_000_000);
        let agents: Vec<_> = s.agents.iter().map(|a| (&*a.call, a.used.nano)).collect();
        assert_eq!(
            agents,
            [("a", 301_000_000), ("b", 40_000_000), ("c", 7_000_000)]
        );
        l.rename("one", "first");
        assert_eq!(l.turn("first").unwrap().used.talk.nano, 2_000_000_000);
        assert!(l.turn("one").is_none());
    }

    #[test]
    fn chats_beside_count_and_sessions_under_stand_apart() {
        let t = tempfile::tempdir().unwrap();
        let put = |id: &str, from: &str, how: &str, milli: u64| {
            let info = SessionInfo {
                id: id.into(),
                used: 1,
                origin: Origin {
                    from: from.into(),
                    how: how.into(),
                    ..Origin::default()
                },
                ..SessionInfo::default()
            };
            save_session(t.path(), &info).unwrap();
            let mut l = Ledger::default();
            l.add(&charge(For::Talk, "m", told(milli)));
            l.save(t.path(), id);
            l
        };
        let main = put("main", "", "", 1);
        put("side", "main", "side", 10);
        put("intent", "main", "intent", 100);
        put("kid", "main", "agent", 1000);
        put("kids-side", "kid", "side", 10_000);
        put("grandkid", "kid", "agent", 100_000);
        // It was rewound: the new one has what the old one used.
        put("again", "grandkid", "rewind", 100_000);
        put("a fork", "main", "fork", 1_000_000);
        let s = main.told(t.path(), "main", false);
        assert_eq!(s.total().nano, 111_000_000);
        assert_eq!(s.beside.len(), 2);
        assert_eq!((s.under, s.below.nano), (3, 1_111_000_000_000));
        // What a rewound one had under and beside it is that of the new one.
        let on = put("on", "main", "rewind", 1);
        let s = on.told(t.path(), "on", false);
        assert_eq!((s.beside.len(), s.under), (2, 3));
        let all = put("top", "-", "", 0);
        let about = cheaphand_protocol::About {
            parent: "top".into(),
            ..Default::default()
        };
        crate::store::save_about(t.path(), "main", &about).unwrap();
        // "main" was rewound into "on", which is counted in its place.
        assert_eq!(all.told(t.path(), "top", false).under, 4);
        // What was handed off is in the sum of "on", until it goes on by itself.
        let info = SessionInfo {
            id: "errand".into(),
            origin: Origin {
                from: "on".into(),
                how: HANDED.into(),
                ..Origin::default()
            },
            ..SessionInfo::default()
        };
        save_session(t.path(), &info).unwrap();
        assert_eq!(all.told(t.path(), "top", false).under, 4);
        Ledger::default().save(t.path(), "errand");
        assert_eq!(all.told(t.path(), "top", false).under, 5);
    }
}
