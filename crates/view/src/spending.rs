//! What was used, as a table that every front end draws in its own way. A cost that Copilot told
//! nothing of is said to be untold, and is never a zero.

use cheaphand_protocol::{AgentUse, SessionUse, Spending, Tally};
use cheaphand_text::{count, credits, first_line, plural};

/// How many rows of a kind show one by one.
const MOST: usize = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spent {
    pub name: String,
    /// How far it stands in: it is a part of what is above it.
    pub depth: usize,
    /// It is a sum of others.
    pub sum: bool,
    pub cost: String,
    pub input: String,
    pub output: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    /// Nothing had its cost told, so there is no column for it.
    pub free: bool,
    /// What each part is about, and its rows.
    pub parts: Vec<(String, Vec<Spent>)>,
    /// What has to be known to read it.
    pub remarks: Vec<String>,
}

/// Billionths of a credit in words. What rounds to nothing isn't nothing.
pub(crate) fn cost(nano: u64) -> String {
    match (nano, credits(nano.saturating_add(500_000) / 1_000_000)) {
        (0, _) => "0".to_owned(),
        (_, c) if c == "0.00" => "<0.01".to_owned(),
        (_, c) => c,
    }
}

fn row(name: impl Into<String>, depth: usize, t: &Tally) -> Spent {
    // Where nothing at all was told, no tokens are known either.
    let tokens = |n: u64| {
        if t.input + t.output == 0 && t.untold > 0 {
            "?".to_owned()
        } else {
            count(n)
        }
    };
    Spent {
        name: name.into(),
        depth,
        sum: false,
        cost: match t.credits() {
            Some(n) if t.untold > 0 => format!("{}+", cost(n)),
            Some(n) => cost(n),
            None if t.requests == 0 => cost(0),
            None => "untold".to_owned(),
        },
        input: tokens(t.input),
        output: tokens(t.output),
    }
}

fn sum(name: &str, t: &Tally) -> Spent {
    Spent {
        sum: true,
        ..row(name, 0, t)
    }
}

/// The sub-agents, each under the one that started it.
fn agents(all: &[AgentUse], rows: &mut Vec<Spent>) {
    let mut above: Vec<&str> = Vec::new();
    for a in all.iter().take(MOST) {
        while above.last().is_some_and(|c| *c != a.above) {
            above.pop();
        }
        let name = match (first_line(&a.task, 60), a.model.as_str()) {
            (t, "") => t,
            (t, m) => format!("{t} ({m})"),
        };
        rows.push(row(name, 1 + above.len(), &a.used));
        above.push(&a.call);
    }
    if let Some(rest) = all.get(MOST..).filter(|r| !r.is_empty()) {
        let mut t = Tally::default();
        for a in rest {
            t += a.used;
        }
        rows.push(row(format!("{} more", rest.len()), 1, &t));
    }
}

fn chats(all: &[SessionUse], rows: &mut Vec<Spent>) {
    let mut kinds: Vec<&str> = vec!["side", "intent"];
    for c in all {
        if !kinds.contains(&c.how.as_str()) {
            kinds.push(&c.how);
        }
    }
    for how in kinds {
        let (one, many) = match how {
            "side" => ("Side chat".to_owned(), "Side chats".to_owned()),
            "intent" => ("Intent chat".to_owned(), "Intent chats".to_owned()),
            how => (format!("@{how}"), format!("@{how}")),
        };
        let mut t = Tally::default();
        let of: Vec<_> = all.iter().filter(|c| c.how == how).collect();
        for c in &of {
            t += c.used;
        }
        if t.requests == 0 {
            continue;
        }
        rows.push(row(if of.len() == 1 { one } else { many }, 0, &t));
        if of.len() > 1 {
            for c in of.iter().take(MOST) {
                let name = match c.title.as_str() {
                    "" => "Untitled".to_owned(),
                    t => first_line(t, 60),
                };
                rows.push(row(name, 1, &c.used));
            }
        }
    }
}

impl Table {
    pub fn of(s: &Spending) -> Self {
        let total = s.total();
        let mut parts = Vec::new();
        let turn = s.turn.total();
        if turn.requests > 0 {
            let mut rows = Vec::new();
            let kinds = [
                ("Conversation", s.turn.talk),
                ("Sub-agents", s.turn.agents),
                ("Compacting", s.turn.compacting),
                ("Checks", s.turn.checks),
                ("Keeping the cache warm", s.turn.warming),
            ];
            rows.extend(
                kinds
                    .iter()
                    .filter(|k| k.1.requests > 0)
                    .map(|k| row(k.0, 0, &k.1)),
            );
            if rows.len() > 1 {
                rows.push(sum("Together", &turn));
            }
            parts.push(("Since your last message".to_owned(), rows));
        }
        let mut rows = vec![row("Conversation", 0, &s.session.talk)];
        if s.session.agents.requests > 0 {
            rows.push(row("Sub-agents", 0, &s.session.agents));
            agents(&s.agents, &mut rows);
        }
        for (name, t) in [
            ("Compacting", &s.session.compacting),
            ("Checks", &s.session.checks),
            ("Keeping the cache warm", &s.session.warming),
        ] {
            if t.requests > 0 {
                rows.push(row(name, 0, t));
            }
        }
        chats(&s.beside, &mut rows);
        if rows.len() > 1 {
            rows.push(sum("Together", &total));
        }
        parts.push(("This session".to_owned(), rows));
        if s.models.len() > 1 {
            let named = |m: &str| {
                if m.is_empty() {
                    "Copilot's pick".to_owned()
                } else {
                    m.to_owned()
                }
            };
            let rows = s.models.iter().map(|m| row(named(&m.model), 0, &m.used));
            parts.push(("By model".to_owned(), rows.collect()));
        }
        if s.under > 0 {
            let name = plural(s.under as usize, "session");
            parts.push((
                "Under it in the tree, not counted above".to_owned(),
                vec![row(name, 0, &s.below)],
            ));
        }
        let free = total.credits().is_none() && s.below.credits().is_none();
        Self {
            free,
            parts,
            remarks: remarks(s, &total, free),
        }
    }

    /// The rows as text, to be copied.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (name, rows) in &self.parts {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(name);
            out.push('\n');
            for r in rows {
                out.push_str(&"  ".repeat(r.depth + 1));
                out.push_str(&r.name);
                if !self.free {
                    out.push_str(&format!(": {} credits", r.cost));
                }
                out.push_str(&format!(", {} in, {} out\n", r.input, r.output));
            }
        }
        for r in &self.remarks {
            out.push('\n');
            out.push_str(r);
        }
        out.trim_end().to_owned()
    }
}

fn remarks(s: &Spending, total: &Tally, free: bool) -> Vec<String> {
    let mut out = Vec::new();
    let all = |n: u64| if n == 1 { "request" } else { "requests" };
    if free && s.own_provider {
        out.push(
            "The models come from your own provider, which tells of no AI credits.".to_owned(),
        );
    } else if total.untold > 0 && free {
        out.push("Copilot told nothing of what this cost.".to_owned());
    } else if total.untold > 0 {
        out.push(format!(
            "Copilot told nothing of what {} of {} {} cost, so a sum with a + is less than it took.",
            total.untold,
            total.requests,
            all(total.requests)
        ));
    }
    if s.partly {
        out.push("What this session used before cheaphand kept count isn't in it.".to_owned());
    }
    out
}

/// What something took in a few letters: the credits, or the tokens where none were told.
pub(crate) fn figure(nano: Option<u64>, more: bool, input: u64, output: u64) -> String {
    match nano {
        None => format!("{} in, {} out", count(input), count(output)),
        Some(n) => format!("{}{} credits", cost(n), if more { "+" } else { "" }),
    }
}

/// What a turn took, in a line.
pub fn turn_line(t: &Tally) -> String {
    let tokens = format!("{} tokens in, {} out", count(t.input), count(t.output));
    match t.credits() {
        None => tokens,
        Some(n) if t.untold > 0 => format!("At least {} AI credits \u{b7} {tokens}", cost(n)),
        Some(n) => format!("{} AI credits \u{b7} {tokens}", cost(n)),
    }
}

#[cfg(test)]
mod tests {
    use cheaphand_protocol::{ModelUse, Parts};

    use super::*;

    fn told(milli: u64) -> Tally {
        Tally {
            requests: 1,
            input: 1200,
            output: 30,
            nano: milli * 1_000_000,
            ..Tally::default()
        }
    }

    fn untold() -> Tally {
        Tally {
            untold: 1,
            nano: 0,
            ..told(0)
        }
    }

    fn agent(call: &str, above: &str, task: &str) -> AgentUse {
        AgentUse {
            call: call.into(),
            above: above.into(),
            task: task.into(),
            model: "small".into(),
            used: told(100),
        }
    }

    #[test]
    fn the_whole_of_it() {
        let mut agents = told(200);
        agents += told(100);
        let session = Parts {
            talk: told(2500),
            agents,
            compacting: told(3),
            checks: untold(),
            ..Parts::default()
        };
        let s = Spending {
            turn: Parts {
                talk: told(0),
                ..Parts::default()
            },
            session,
            beside: vec![SessionUse {
                how: "side".into(),
                used: told(1000),
                ..SessionUse::default()
            }],
            models: ["big", "small"]
                .map(|m| ModelUse {
                    model: m.into(),
                    used: told(1),
                })
                .into(),
            agents: vec![
                agent("a", "", "look\nthere"),
                agent("b", "a", "deeper"),
                agent("c", "", "elsewhere"),
            ],
            under: 2,
            below: told(150_000),
            ..Spending::default()
        };
        let t = Table::of(&s);
        assert_eq!(
            t.text(),
            "Since your last message
  Conversation: 0 credits, 1.2k in, 30 out

This session
  Conversation: 2.50 credits, 1.2k in, 30 out
  Sub-agents: 0.30 credits, 2.4k in, 60 out
    look … (small): 0.10 credits, 1.2k in, 30 out
      deeper (small): 0.10 credits, 1.2k in, 30 out
    elsewhere (small): 0.10 credits, 1.2k in, 30 out
  Compacting: <0.01 credits, 1.2k in, 30 out
  Checks: untold credits, 1.2k in, 30 out
  Side chat: 1.00 credits, 1.2k in, 30 out
  Together: 3.80+ credits, 7.2k in, 180 out

By model
  big: <0.01 credits, 1.2k in, 30 out
  small: <0.01 credits, 1.2k in, 30 out

Under it in the tree, not counted above
  2 sessions: 150 credits, 1.2k in, 30 out

Copilot told nothing of what 1 of 6 requests cost, so a sum with a + is less than it took."
        );
    }

    #[test]
    fn where_no_cost_is_told_there_are_only_tokens() {
        let mut s = Spending {
            own_provider: true,
            partly: true,
            ..Spending::default()
        };
        s.session.talk = untold();
        let t = Table::of(&s);
        assert!(t.free);
        assert_eq!(
            t.text(),
            "This session\n  Conversation, 1.2k in, 30 out\n\nThe models come from your own provider, which tells of no AI credits.\nWhat this session used before cheaphand kept count isn't in it."
        );
        s.own_provider = false;
        assert!(
            Table::of(&s)
                .text()
                .contains("Copilot told nothing of what this cost.")
        );
        assert_eq!(turn_line(&untold()), "1.2k tokens in, 30 out");
        assert_eq!(figure(None, true, 1200, 30), "1.2k in, 30 out");
        assert_eq!(figure(Some(1_500_000_000), true, 1, 1), "1.50+ credits");
        assert_eq!(figure(Some(1), false, 1, 1), "<0.01 credits");
        assert_eq!(
            turn_line(&told(1500)),
            "1.50 AI credits \u{b7} 1.2k tokens in, 30 out"
        );
        // The runtime says nothing at all of a question on the side.
        s.session.checks = Tally {
            requests: 1,
            untold: 1,
            ..Tally::default()
        };
        assert!(Table::of(&s).text().contains("Checks, ? in, ? out"));
    }
}
