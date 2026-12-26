//! The model that a sub-agent is asked for by name, the way people call it.

use serde_json::{Value, json};

use super::{Engine, Inbox, ask};
use crate::core::AgentSpec;
use crate::json::Json;

/// A model's id, what people call it, and how hard it can think, if anybody says.
pub(super) type Known = (String, String, Vec<String>);

/// What people say behind a model's name of how hard it is to think.
const EFFORTS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

/// How many models are named to pick from.
const FEW: usize = 40;

/// The words of a name in small letters, with numbers apart from what they stand behind.
fn words(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut last = ' ';
    for c in name.to_lowercase().chars() {
        let same = last.is_alphanumeric() && last.is_ascii_digit() == c.is_ascii_digit();
        match out.last_mut() {
            Some(w) if c.is_alphanumeric() && same => w.push(c),
            _ if c.is_alphanumeric() => out.push(c.to_string()),
            _ => {}
        }
        last = c;
    }
    out
}

/// The model that is meant by `name`: the one with all of its words, in any order, and the fewest
/// others.
///
/// # Errors
/// Says which there are, where none or several fit.
fn find_model(all: &[Known], name: &str) -> Result<String, String> {
    if let Some((id, ..)) = all
        .iter()
        .find(|(id, ..)| id.eq_ignore_ascii_case(name.trim()))
    {
        return Ok(id.clone());
    }
    let want = words(name);
    let extra = |of: &str| {
        let has = words(of);
        let all = !want.is_empty() && want.iter().all(|w| has.contains(w));
        all.then(|| has.len().saturating_sub(want.len()))
    };
    let of = |m: &Known| [extra(&m.0), extra(&m.1)].into_iter().flatten().min();
    let fit: Vec<_> = all.iter().filter_map(|m| Some((of(m)?, m))).collect();
    let least = fit.iter().map(|f| f.0).min();
    let fit: Vec<_> = fit.into_iter().filter(|f| Some(f.0) == least).collect();
    if let [(_, one)] = fit[..] {
        return Ok(one.0.clone());
    }
    let named = |l: Vec<&Known>| {
        let ids: Vec<_> = l.iter().take(FEW).map(|m| m.0.as_str()).collect();
        ids.join(", ")
    };
    Err(if fit.is_empty() {
        let all = named(all.iter().collect());
        format!("There are: {all}\nThere is no model \"{name}\".")
    } else {
        let fit = named(fit.into_iter().map(|f| f.1).collect());
        format!("Take one of: {fit}\nSeveral models are called \"{name}\".")
    })
}

/// The same for a name that may have how hard to think with it, as in "Big 5 high", which comes
/// second then.
fn find_with_effort(all: &[Known], name: &str) -> Result<(String, String), String> {
    let whole = match find_model(all, name) {
        Ok(id) => return Ok((id, String::new())),
        Err(why) => why,
    };
    let is = |w: &str| EFFORTS.into_iter().find(|e| w.eq_ignore_ascii_case(e));
    let split = |c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | ':');
    let said = name.split(split).filter(|w| !w.is_empty());
    let (efforts, rest): (Vec<_>, Vec<_>) = said.partition(|w| is(w).is_some());
    let ([effort], false) = (&efforts[..], rest.is_empty()) else {
        return Err(whole);
    };
    let effort = is(effort).unwrap_or_default();
    // Without it there may be such a model, or several.
    let id = find_model(all, &rest.join(" "))?;
    let takes = all.iter().find(|m| m.0 == id).map(|m| &m.2);
    match takes.filter(|t| !t.is_empty() && !t.iter().any(|e| e == effort)) {
        Some(t) => Err(format!(
            "{id} has no effort {effort}, only {}.",
            t.join(", ")
        )),
        None => Ok((id, effort.to_owned())),
    }
}

impl Engine {
    /// Starts what `parent` hands off to a model of its own once it is known which is meant.
    pub(super) async fn start_named(&mut self, parent: &str, mut spec: AgentSpec) {
        let own: Vec<_> = self.core.opts.models.clone();
        if self.core.opts.own_provider {
            // Without a list any name may be right.
            if own.is_empty() {
                spec.named = true;
                return self.start_sub(parent, spec).await;
            }
            self.known_models = own
                .into_iter()
                .map(|m| (m.clone(), m, Vec::new()))
                .collect();
        }
        if self.known_models.is_empty() {
            let Some(client) = self.client() else {
                return;
            };
            let inbox = self.inbox.clone();
            let who = parent.to_owned();
            tokio::spawn(async move {
                let list = ask(&client, "models.list", json!({})).await;
                let _ = inbox.send(Inbox::Models { who, spec, list });
            });
            return;
        }
        match find_with_effort(&self.known_models, &spec.model) {
            Ok((id, effort)) => {
                (spec.model, spec.effort, spec.named) = (id, effort, true);
                self.start_sub(parent, spec).await;
            }
            Err(why) => self.refuse_sub(parent, &spec, why).await,
        }
    }

    /// The models are there that a sub-agent waits for.
    pub(super) async fn models_came(
        &mut self,
        who: &str,
        spec: AgentSpec,
        list: Result<Value, String>,
    ) {
        // The turn may have been stopped meanwhile.
        let waits = self
            .core_of(who)
            .map(|c| c.open_calls().contains(&spec.call));
        if waits != Some(true) {
            return;
        }
        let on = |m: &&Value| m.at("policy").text("state") != "disabled";
        let known = |m: &Value| {
            let efforts = m.texts("supportedReasoningEfforts");
            (m.text("id").to_owned(), m.text("name").to_owned(), efforts)
        };
        match list {
            Ok(l) => {
                let all = l.list("models").iter().filter(on).map(known);
                self.known_models = all.collect();
                if self.known_models.is_empty() {
                    let why = "No models can be picked.".to_owned();
                    return self.refuse_sub(who, &spec, why).await;
                }
                self.start_named(who, spec).await;
            }
            Err(why) => {
                let why = format!("The models can't be listed: {why}.");
                self.refuse_sub(who, &spec, why).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_found_by_what_people_call_it() {
        let all = [
            ("mai-code-2-flash", "MAI Code 2 Flash"),
            ("mai-code-2", "MAI Code 2"),
            ("small-4.5", "Small 4.5"),
            ("small-4", "Small 4"),
            ("big-5", "Big 5"),
            ("big-5-mini", "Big 5 mini"),
        ];
        let all = all.map(|(a, b)| {
            (
                a.to_owned(),
                b.to_owned(),
                vec!["low".to_owned(), "high".to_owned()],
            )
        });
        for (name, id) in [
            ("mai flash code 2", "mai-code-2-flash"),
            ("MAI Code 2", "mai-code-2"),
            ("small 4", "small-4"),
            ("Small-4.5", "small-4.5"),
            ("big5", "big-5"),
            ("mini", "big-5-mini"),
            ("BIG-5-MINI", "big-5-mini"),
        ] {
            assert_eq!(find_model(&all, name).as_deref(), Ok(id), "{name}");
        }
        let why = find_model(&all, "haste").unwrap_err();
        assert!(why.contains("no model \"haste\"") && why.contains("big-5-mini"));
        let why = find_model(&all[2..5], "4").unwrap();
        assert_eq!(why, "small-4");
        let two = [&all[1..2], &all[4..5]].concat();
        let why = find_model(&two, "").unwrap_err();
        assert!(why.contains("There is no model"), "{why}");
        let two = [
            ("x-1".to_owned(), "X 1".into(), Vec::new()),
            ("x-2".into(), "X 2".into(), Vec::new()),
        ];
        let why = find_model(&two, "x").unwrap_err();
        assert!(why.starts_with("Take one of: x-1, x-2\n"), "{why}");
    }

    #[test]
    fn how_hard_it_thinks_can_stand_with_the_name() {
        let takes = |l: &[&str]| l.iter().map(|e| (*e).to_owned()).collect::<Vec<_>>();
        let all = [
            (
                "mai-code-2".to_owned(),
                "MAI Code 2".to_owned(),
                takes(&["low", "high"]),
            ),
            ("small-max".into(), "Small Max".into(), Vec::new()),
            ("small".into(), "Small".into(), Vec::new()),
        ];
        for (name, id, effort) in [
            ("MAI Code 2 High", "mai-code-2", "high"),
            ("mai code 2 (low)", "mai-code-2", "low"),
            ("mai code 2", "mai-code-2", ""),
            // It is a part of the name where there is such a one.
            ("small max", "small-max", ""),
            ("small high", "small", "high"),
        ] {
            let found = find_with_effort(&all, name);
            assert_eq!(found, Ok((id.to_owned(), effort.to_owned())), "{name}");
        }
        let why = |name: &str| find_with_effort(&all, name).unwrap_err();
        assert_eq!(
            why("MAI Code 2 max"),
            "mai-code-2 has no effort max, only low, high."
        );
        assert!(why("MAI Code 2 Flash High").ends_with("no model \"MAI Code 2 Flash\"."));
        assert!(why("high").ends_with("no model \"high\"."));
    }
}
