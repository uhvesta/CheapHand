//! The model that a sub-agent is asked for by name, the way people call it.

use serde_json::{Value, json};

use super::{Engine, Inbox, ask};
use crate::core::AgentSpec;
use crate::json::Json;

/// A model's id, and what people call it.
pub(super) type Known = (String, String);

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
    if let Some((id, _)) = all
        .iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(name.trim()))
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
        format!("There is no model \"{name}\". Nothing was started. There are: {all}")
    } else {
        let fit = named(fit.into_iter().map(|f| f.1).collect());
        format!("Several models are called \"{name}\". Nothing was started. Take one of: {fit}")
    })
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
            self.known_models = own.into_iter().map(|m| (m.clone(), m)).collect();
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
        match find_model(&self.known_models, &spec.model) {
            Ok(id) => {
                (spec.model, spec.named) = (id, true);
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
        let known = |m: &Value| (m.text("id").to_owned(), m.text("name").to_owned());
        match list {
            Ok(l) => {
                let all = l.list("models").iter().filter(on).map(known);
                self.known_models = all.collect();
                if self.known_models.is_empty() {
                    let why = "No models can be picked. Nothing was started.".to_owned();
                    return self.refuse_sub(who, &spec, why).await;
                }
                self.start_named(who, spec).await;
            }
            Err(why) => {
                let why = format!("The models can't be listed: {why}. Nothing was started.");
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
        let all = all.map(|(a, b)| (a.to_owned(), b.to_owned()));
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
        assert!(why.starts_with("There is no model"), "{why}");
        let two = [
            ("x-1".to_owned(), "X 1".into()),
            ("x-2".into(), "X 2".into()),
        ];
        let why = find_model(&two, "x").unwrap_err();
        assert!(why.ends_with("Take one of: x-1, x-2"), "{why}");
    }
}
