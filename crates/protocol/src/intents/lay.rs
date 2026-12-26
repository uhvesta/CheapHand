//! What an agent lays out under its session because its user asked for that: a tree of drafts, from
//! the top down. What falls under one is only laid out once that says what done means and nothing in
//! it is open, unless the user told the agent to go on by itself. What they touched since stays as it
//! is, unless they said otherwise.

use serde::{Deserialize, Serialize};

use crate::OwnPrompt;

use super::{Intent, Intents, NewIntent, Stage, Unsettled, title_line, words};

/// How an agent names the session that it is in itself.
const THIS: &str = "this";

/// One of them as the agent gives it, with those under it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Laid {
    /// The beginning of the id of one that is there already, or its title; `this` for the session
    /// itself, or empty for a new one. What isn't given of it stays.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub intent: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub open: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub under: Vec<Laid>,
    /// The user agreed to a change of something that is theirs by now.
    #[serde(skip_serializing_if = "super::is_false")]
    pub agreed: bool,
    /// The user told the agent to go on by itself here and in all under it.
    #[serde(skip_serializing_if = "super::is_false")]
    pub by_yourself: bool,
    /// Instructions for its agent alone, which go behind cheaphand's own prompt, or with `prompt_alone`
    /// in place of it. An empty text takes out what there is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "super::is_false")]
    pub prompt_alone: bool,
}

/// What was laid out at once, to take it back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lot {
    pub added: Vec<String>,
    /// Those that were there already, as they were and as they are since.
    pub changed: Vec<(Intent, Intent)>,
    /// Those that got instructions of their own: the session, what it had, and what it has since.
    pub prompts: Vec<(String, OwnPrompt, OwnPrompt)>,
}

impl Lot {
    /// The session `was` goes on as another one.
    pub fn goes_on_as(&mut self, was: &str, now: &str) {
        let both = { self.changed.iter_mut() }.flat_map(|(a, b)| [a, b]);
        let ids = both.flat_map(|i| [&mut i.id, &mut i.parent]);
        let ids = ids.chain(&mut self.added);
        for id in ids.chain(self.prompts.iter_mut().map(|p| &mut p.0)) {
            if id == was {
                now.clone_into(id);
            }
        }
    }
}

/// These and all under them.
fn all_of(list: &[Laid]) -> Vec<&Laid> {
    let mut out: Vec<_> = list.iter().collect();
    let mut at = 0;
    while let Some(l) = out.get(at) {
        let under = &l.under;
        out.extend(under);
        at += 1;
    }
    out
}

impl Laid {
    /// Reads what an agent wrote, and says whether it can be laid out at all, as far as that shows
    /// without the tree.
    ///
    /// # Errors
    /// Says to the agent what is wrong.
    pub fn read(text: &str) -> Result<Vec<Self>, String> {
        let list: Vec<Self> = if text.trim_start().starts_with('[') {
            serde_json::from_str(text)
        } else {
            serde_json::from_str(text).map(|l| vec![l])
        }
        .map_err(|e| format!("It can't be read: {e}."))?;
        if list.is_empty() {
            return Err("There is nothing in it.".to_owned());
        }
        for l in all_of(&list) {
            let title = title_line(&l.title);
            if l.id == THIS && l.prompt.is_some() {
                return Err("The prompt of this session isn't yours to write. Only those under it get one from you.".to_owned());
            }
            if l.prompt_alone && l.prompt.as_ref().is_none_or(|p| p.trim().is_empty()) {
                return Err("\"prompt_alone\" goes with a \"prompt\".".to_owned());
            }
            if l.id.is_empty() && title.is_empty() {
                return Err("A new one needs a title.".to_owned());
            }
            let (intent, open) = (words(&l.intent)?, words(&l.open)?);
            if l.id.is_empty() && intent.is_empty() && open.is_empty() {
                return Err(format!(
                    "\"{title}\" says neither what done means (intent) nor what has to be found out first (open)."
                ));
            }
        }
        Ok(list)
    }
}

impl Intent {
    /// It is as the agent left it that laid it out.
    fn is_untouched(&self) -> bool {
        self.laid && self.draft && self.stage == Stage::Open
    }
}

impl Intents {
    /// Whether something that was laid out under a session is still as it was, so that it can be
    /// taken back.
    pub fn can_undo(&self, by: &str) -> bool {
        let below = self.family(by).into_iter().skip(1);
        below
            .filter_map(|i| self.of(&i))
            .any(|i| i.is_untouched() && !i.archived)
    }

    /// Lays out what the agent of the session `by` wants under that, all of it or nothing. A new one
    /// gets the session that `new` names.
    ///
    /// # Errors
    /// Says to the agent why it can't be.
    pub fn lay(
        &mut self,
        by: &str,
        list: &[Laid],
        mut new: impl FnMut() -> String,
        now: u64,
    ) -> Result<Lot, String> {
        let mut list = list.to_vec();
        let mut not = Vec::new();
        self.name_whole(by, &mut list, &mut not);
        if !not.is_empty() {
            return Err(format!("Nothing was laid out. {}", not.join("\n")));
        }
        let mut t = self.clone();
        let mut lot = Lot::default();
        for l in &list {
            // What stands under the session itself is what this is all about.
            t.lay_one(by, by, l, false, &mut new, now, &mut lot)
                .map_err(|e| format!("Nothing was laid out. {e}"))?;
        }
        t.settle(now);
        *self = t;
        Ok(lot)
    }

    /// Whether there may be new ones under `id` yet, as an agent goes through a tree with its user.
    fn may_split(&self, by: &str, id: &str, lot: &Lot) -> Result<(), String> {
        const FIRST: &str = "Settle that with the user first, and then what falls under it. Only if they told you to go on by yourself, give it with \"by_yourself\": true.";
        let Some(i) = self.get(id) else { return Ok(()) };
        let title = format!("\"{}\"", i.title);
        if lot.added.iter().any(|a| a == id) {
            return Err(format!("{title} is new itself. {FIRST}"));
        }
        let what = match i.unsettled() {
            None => return Ok(()),
            Some(Unsettled::Done) if id == by => {
                "The goal of this session isn't written down yet, with what done means. Its id is \"this\"."
                    .to_owned()
            }
            Some(Unsettled::Done) => format!("{title} doesn't say yet what done means."),
            Some(Unsettled::Open(open)) => {
                let title = if id == by { "The goal of this session" } else { &title };
                format!("{title} still has something open: {}.", open.trim_end_matches('.'))
            }
        };
        Err(format!("{what} {FIRST}"))
    }

    /// Gives those that are there already their whole ids, and says what can't be done with them.
    fn name_whole(&self, by: &str, list: &mut [Laid], not: &mut Vec<String>) {
        let known = self.family(by);
        for l in list {
            if l.id == THIS {
                by.clone_into(&mut l.id);
                not.extend(self.get(by).and_then(|i| keeps_goal(i, l).err()));
            } else if !l.id.is_empty() {
                let named = |k: &&String| self.get(k).is_some_and(|i| i.title == l.id);
                let fits = known[1..]
                    .iter()
                    .filter(|k| k.starts_with(&l.id) || named(k));
                let fits: Vec<_> = fits.collect();
                match (fits.as_slice(), fits.first().and_then(|id| self.of(id))) {
                    ([id], Some(i)) => {
                        l.id = (*id).clone();
                        not.extend(self.keeps(i, l).err());
                    }
                    ([], _) => not.push(format!("{} isn't one of those under this session.", l.id)),
                    (many, _) => {
                        let ids: Vec<_> = many.iter().map(|id| short(id)).collect();
                        not.push(format!(
                            "{} can be any of {}. Give the id of the one that you mean.",
                            l.id,
                            ids.join(", ")
                        ));
                    }
                }
            }
            self.name_whole(by, &mut l.under, not);
        }
    }

    /// Whether one that is there takes what is wanted of it.
    fn keeps(&self, i: &Intent, l: &Laid) -> Result<(), String> {
        let title = format!("\"{}\" ({})", i.title, short(&i.id));
        if i.is_over() {
            return Err(format!(
                "{title} is over. What is still to be done is a new one."
            ));
        }
        if matches!(i.stage, Stage::Working | Stage::NeedsYou) {
            return Err(format!(
                "An agent works on {title}. Add a new one beside it, or leave it to the user."
            ));
        }
        let new = |now: &str, new: &str| !new.trim().is_empty() && now != new.trim();
        let says = new(&i.title, &l.title)
            || new(&i.text, &l.intent)
            || new(&i.open, &l.open)
            || l.prompt.is_some();
        let splits = l.under.iter().any(|n| n.id.is_empty()) && !i.draft;
        if (says || splits) && !i.is_untouched() && !l.agreed {
            let how = if i.draft {
                "had to do with"
            } else {
                "marked as ready"
            };
            return Err(format!(
                "The user {how} {title}. Tell them what you would change there, and once they agree give it again with \"agreed\": true."
            ));
        }
        Ok(())
    }

    #[expect(clippy::too_many_arguments, reason = "it calls itself with them")]
    fn lay_one(
        &mut self,
        by: &str,
        parent: &str,
        l: &Laid,
        alone: bool,
        new: &mut impl FnMut() -> String,
        now: u64,
        lot: &mut Lot,
    ) -> Result<(), String> {
        let alone = alone || l.by_yourself;
        let id = if l.id.is_empty() {
            if !alone {
                self.may_split(by, parent, lot)?;
            }
            // As when the agent runs the same command again.
            let same = |i: &&Intent| {
                (&*i.title, &*i.text, &*i.open)
                    == (&*title_line(&l.title), l.intent.trim(), l.open.trim())
            };
            if let Some(i) = self.under(parent).find(same) {
                return Err(format!(
                    "\"{}\" ({}) is there already, word for word. Give only what is new, or name that one by its id.",
                    i.title,
                    short(&i.id)
                ));
            }
            let id = new();
            let n = NewIntent {
                title: l.title.clone(),
                text: l.intent.clone(),
                open: l.open.clone(),
                parent: parent.to_owned(),
                ..NewIntent::default()
            };
            self.add(&id, n, now)?;
            if let Some(i) = self.get_mut(&id) {
                i.laid = true;
            }
            lot.added.push(id.clone());
            id
        } else {
            let splits = l.under.iter().any(|n| n.id.is_empty());
            if let Some(i) = self.get_mut(&l.id) {
                let was = i.clone();
                let new = |at: &mut String, text: String| {
                    if !text.is_empty() {
                        *at = text;
                    }
                };
                new(&mut i.title, title_line(&l.title));
                new(&mut i.text, l.intent.trim().to_owned());
                new(&mut i.open, l.open.trim().to_owned());
                if l.id == by {
                    let says = (&i.text, &i.open) != (&was.text, &was.open);
                    if says && std::mem::take(&mut i.plain) {
                        (i.draft, i.made) = (true, now);
                    }
                } else if *i != was || splits && !i.draft {
                    // Its user says anew that it is ready.
                    i.draft = true;
                }
                if *i != was {
                    lot.changed.push((was, i.clone()));
                }
            }
            l.id.clone()
        };
        if let Some(text) = &l.prompt {
            let new = OwnPrompt::new(text, l.prompt_alone, false)?;
            lot.prompts.push((id.clone(), OwnPrompt::default(), new));
        }
        for n in &l.under {
            self.lay_one(by, &id, n, alone, new, now, lot)?;
        }
        Ok(())
    }

    /// Takes back what was laid out at once, but for what its user touched since. Gives those that are
    /// gone, those that are as they were before, and how many stay.
    pub fn undo(&mut self, lot: &Lot, now: u64) -> (Vec<String>, Vec<Intent>, usize) {
        let (mut gone, mut back, mut stay) = (Vec::new(), Vec::new(), 0);
        // Those under one were added after it.
        for id in lot.added.iter().rev() {
            let Some(i) = self.get(id) else { continue };
            if i.is_untouched() && self.under(id).next().is_none() {
                self.intents.retain(|i| i.id != *id);
                gone.push(id.clone());
            } else {
                stay += 1;
            }
        }
        for (was, after) in lot.changed.iter().rev() {
            match self.get_mut(&was.id) {
                Some(i) if i == after => {
                    i.clone_from(was);
                    back.push(was.clone());
                }
                Some(_) => stay += 1,
                None => {}
            }
        }
        self.settle(now);
        (gone, back, stay)
    }

    /// The tree under a session, as its agent reads it.
    pub fn words_under(&self, by: &str) -> String {
        let next = self.to_settle();
        let one = |i: &Intent, deep: usize| {
            let indent = "  ".repeat(deep);
            let how = match i.stage {
                _ if i.archived => "put away",
                Stage::Done => "done",
                Stage::Working => "an agent is at it",
                Stage::NeedsYou => "waits for the user",
                Stage::Open if i.plain => "a chat without an intent",
                Stage::Open if next.contains(&i.id.as_str()) => "draft, next to settle",
                Stage::Open if i.needs_intent() => "draft, needs an intent",
                Stage::Open if i.draft => "draft",
                Stage::Open => "ready",
            };
            let mut out = format!("{indent}- {} {} ({how})", short(&i.id), i.title);
            let (name, text) = match i.text.is_empty() {
                true => ("open", &i.open),
                false => ("intent", &i.text),
            };
            if !text.is_empty() {
                let text = text.replace('\n', &format!("\n{indent}    "));
                out.push_str(&format!("\n{indent}  {name}: {text}"));
            }
            out
        };
        let rows = self.rows();
        let from = rows.iter().position(|r| r.0.id == by);
        let Some((from, base)) = from.map(|f| (f + 1, rows[f].1)) else {
            return String::new();
        };
        let under = rows[from..].iter().take_while(|r| r.1 > base);
        let all: Vec<_> = under.map(|(i, d)| one(i, d - base - 1)).collect();
        all.join("\n")
    }
}

/// Whether the session itself takes what its agent wants of its intent.
fn keeps_goal(i: &Intent, l: &Laid) -> Result<(), String> {
    let new = |now: &str, new: &str| !new.trim().is_empty() && now != new.trim();
    if i.is_over() {
        return Err("What this session is for is done already.".to_owned());
    }
    // While it is a draft, it is worked out with the user in this very chat.
    if !i.plain && !i.draft && !l.agreed && (new(&i.text, &l.intent) || new(&i.open, &l.open)) {
        return Err("The user marked the intent of this session as ready. Tell them what you would change there, and once they agree give it again with \"agreed\": true.".to_owned());
    }
    Ok(())
}

/// As much of an id as an agent needs.
fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

#[cfg(test)]
mod tests {
    use super::super::IntentChange;
    use super::*;

    const SHOP: &str = r#"[
        {"title": "Pay", "open": "Which provider?", "by_yourself": true, "under": [{"title": "Look at two", "intent": "A table"}]},
        {"title": "Imprint", "intent": "There is a page", "by_yourself": true}
    ]"#;

    fn read(text: &str) -> Vec<Laid> {
        Laid::read(text).unwrap()
    }

    /// A session `s` without an intent, under which others may stand.
    fn session() -> Intents {
        let s = Intent {
            id: "s".into(),
            title: "Shop".into(),
            plain: true,
            ..Intent::default()
        };
        Intents {
            intents: vec![s],
            ..Intents::default()
        }
    }

    fn lay(t: &mut Intents, text: &str) -> Result<Lot, String> {
        let mut n = t.intents.len();
        let new = || {
            n += 1;
            format!("{n}-id")
        };
        t.lay("s", &read(text), new, 1)
    }

    fn change(t: &mut Intents, id: &str, c: IntentChange) {
        t.change(id, c, 2).unwrap();
    }

    #[test]
    fn a_goal_is_laid_out_as_drafts_and_taken_back() {
        let mut t = session();
        let lot = lay(&mut t, SHOP).unwrap();
        assert_eq!(lot.added, ["2-id", "3-id", "4-id"]);
        assert_eq!(t.next(), None);
        assert_eq!(
            t.words_under("s"),
            "- 2-id Pay (draft, next to settle)\n  open: Which provider?\n  - 3-id Look at two (draft)\n    intent: A table\n- 4-id Imprint (draft)\n  intent: There is a page"
        );
        let mut back = t.clone();
        assert_eq!(back.undo(&lot, 2).2, 0);
        assert_eq!(back, session());
        // What its user touched stays, with those over it.
        change(&mut t, "3-id", IntentChange::Ready { under: false });
        assert_eq!(t.undo(&lot, 3), (vec!["4-id".to_owned()], vec![], 2));
    }

    #[test]
    fn a_tree_grows_from_the_top_one_level_at_a_time() {
        let mut t = session();
        let no = |t: &mut Intents, text: &str, why: &str| {
            let was = t.clone();
            let e = lay(t, text).unwrap_err();
            assert!(
                e.starts_with("Nothing was laid out. ") && e.contains(why),
                "{e}"
            );
            assert_eq!(*t, was, "nothing of it");
        };
        const PAY: &str = r#"[{"title": "Pay", "open": "Which bank?"}, {"title": "Imprint", "open": "Whose name?"}]"#;
        no(
            &mut t,
            PAY,
            "The goal of this session isn't written down yet",
        );
        no(
            &mut t,
            r#"[{"id": "this", "intent": "What: A shop\nDone when: It sells\nOpen: To whom?"}, {"title": "Pay", "open": "x"}]"#,
            "The goal of this session still has something open: To whom?.",
        );
        // The goal makes an intent of the session, which is a draft as any other.
        let goal = r#"{"id": "this", "intent": "What: A shop\nDone when: It sells\nOpen: none"}"#;
        let lot = lay(&mut t, goal).unwrap();
        let s = t.of("s").unwrap();
        assert!(s.draft && !s.plain);
        assert_eq!(t.to_settle(), Vec::<&str>::new());
        let mut back = t.clone();
        back.undo(&lot, 2);
        assert_eq!(back, session());

        lay(&mut t, PAY).unwrap();
        assert_eq!(t.to_settle(), ["2-id"]);
        no(
            &mut t,
            r#"{"id": "2", "under": [{"title": "Look at two", "open": "x"}]}"#,
            "\"Pay\" doesn't say yet what done means.",
        );
        no(
            &mut t,
            r#"{"title": "Ship", "open": "x", "under": [{"title": "Look at two", "open": "x"}]}"#,
            "\"Ship\" is new itself.",
        );
        // Once it is settled the next one of its level comes before those under it.
        lay(
            &mut t,
            r#"{"id": "Pay", "intent": "Done when: Cards work"}"#,
        )
        .unwrap();
        assert_eq!(t.to_settle(), ["3-id"]);
        lay(
            &mut t,
            r#"{"id": "2", "under": [{"title": "Look at two", "open": "x"}]}"#,
        )
        .unwrap();
        assert_eq!(t.to_settle(), ["3-id"]);
        change(
            &mut t,
            "3-id",
            IntentChange::Text {
                text: "A page".into(),
            },
        );
        assert_eq!(t.to_settle(), ["4-id"]);
        // What was said once for all holds for all under it.
        let all = r#"{"id": "4", "by_yourself": true, "under": [{"title": "A", "open": "x", "under": [{"title": "B", "open": "x"}]}]}"#;
        assert_eq!(lay(&mut t, all).unwrap().added.len(), 2);

        // A goal that is ready is the user's.
        change(&mut t, "s", IntentChange::Ready { under: false });
        let other = r#"{"id": "this", "intent": "Done when: It sells more"}"#;
        no(
            &mut t.clone(),
            other,
            "marked the intent of this session as ready",
        );
        lay(&mut t, r#"{"title": "Ship", "open": "Where to?"}"#).unwrap();
        assert!(
            !t.get("s").unwrap().draft,
            "more under it changes nothing of it"
        );
    }

    #[test]
    fn what_was_laid_out_is_taken_back_wherever_it_is_by_then() {
        // A title alone makes no intent of a session.
        let mut t = session();
        lay(&mut t, r#"{"id": "this", "title": "Store"}"#).unwrap();
        assert!(t.get("s").unwrap().plain && t.get("s").unwrap().title == "Store");
        // One that is named twice goes back to what it was at first.
        lay(&mut t, SHOP).unwrap();
        let before = t.clone();
        let twice = r#"[{"id": "3-id", "intent": "a"}, {"id": "3-id", "intent": "b"}]"#;
        let lot = lay(&mut t, twice).unwrap();
        t.undo(&lot, 1);
        assert_eq!(t, before);
        // And so does a goal whose session goes on as another one.
        let mut t = session();
        let goal = r#"{"id": "this", "intent": "Done when: It sells"}"#;
        let mut lot = lay(&mut t, goal).unwrap();
        t.get_mut("s").unwrap().id = "z".into();
        lot.goes_on_as("s", "z");
        assert_eq!(t.undo(&lot, 1).1.len(), 1);
        assert!(t.get("z").unwrap().plain);
    }

    #[test]
    fn it_goes_on_with_what_is_there_and_leaves_what_is_the_users() {
        let mut t = session();
        lay(&mut t, SHOP).unwrap();
        let before = t.clone();
        let more = r#"[{"id": "2", "intent": "Cards work"}, {"title": "Ship", "open": "Where to?", "by_yourself": true}]"#;
        let lot = lay(&mut t, more).unwrap();
        assert_eq!((lot.added.len(), lot.changed.len()), (1, 1));
        assert!(!t.get("2-id").unwrap().needs_intent());
        let (gone, back, stay) = t.undo(&lot, 3);
        assert_eq!((gone.len(), back.len(), stay), (1, 1, 0));
        assert_eq!(t, before);

        let text = "There is a page, and a link to it".to_owned();
        change(&mut t, "4-id", IntentChange::Text { text });
        let before = t.clone();
        let no = lay(&mut t, r#"{"id": "4", "intent": "Else"}"#).unwrap_err();
        assert!(no.contains("The user had to do with \"Imprint\""), "{no}");
        assert_eq!(t, before, "nothing of it");
        // What stands under it is no change of it.
        lay(
            &mut t.clone(),
            r#"{"id": "4", "under": [{"title": "A", "open": "b"}]}"#,
        )
        .unwrap();
        lay(&mut t, r#"{"id": "4", "intent": "Else", "agreed": true}"#).unwrap();
        assert_eq!(t.get("4-id").unwrap().text, "Else");

        change(&mut t, "4-id", IntentChange::Agree);
        let no = lay(&mut t, r#"{"id": "4", "intent": "x", "agreed": true}"#);
        assert!(no.unwrap_err().contains("is over"));
        let no = lay(&mut t, r#"{"id": "s", "intent": "x"}"#).unwrap_err();
        assert!(no.contains("isn't one of those"), "{no}");
    }

    #[test]
    fn the_same_isnt_laid_out_twice() {
        let mut t = session();
        lay(&mut t, SHOP).unwrap();
        let was = t.clone();
        let no = lay(&mut t, SHOP).unwrap_err();
        assert!(no.contains("\"Pay\" (2-id) is there already"), "{no}");
        assert_eq!(t, was);
        // Another one may have the same title, and then only its id names it.
        let other = r#"{"title": "Pay", "open": "In cash?", "by_yourself": true}"#;
        lay(&mut t, other).unwrap();
        let no = lay(&mut t, r#"{"id": "Pay", "open": "How?"}"#).unwrap_err();
        assert!(no.contains("Pay can be any of 2-id, 5-id."), "{no}");
    }

    #[test]
    fn what_says_nothing_is_refused() {
        let no = |text: &str| Laid::read(text).unwrap_err();
        assert!(no(r#"{"intent": "x"}"#).contains("needs a title"));
        let without = no(r#"{"title": "a", "intent": "x", "under": [{"title": "b"}]}"#);
        assert!(without.contains("\"b\" says neither"), "{without}");
        assert!(no(r#"{"name": "a"}"#).contains("unknown field"));
        assert!(no("[]").contains("nothing in it"));
    }
}
