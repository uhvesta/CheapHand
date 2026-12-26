//! The intents of sessions: what their user wants done in each, and what agents work through. They
//! stand in the tree that the sessions stand in. The rules that say what may start are here, so that
//! the server and every front end go by the same ones.

mod lay;

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

pub use self::lay::{Laid, Lot};
use crate::{Attachment, Choice};

/// Longest title, and longest text.
const MOST_TITLE: usize = 200;
const MOST_TEXT: usize = 20_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    #[default]
    #[serde(alias = "pending", alias = "todo")]
    Open,
    #[serde(alias = "in_progress")]
    Doing,
    #[serde(alias = "completed")]
    Done,
}

/// What an agent goes through to get there. It is its own list, and none of it is an intent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub text: String,
    pub state: StepState,
}

/// How far it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    #[default]
    Open,
    Working,
    /// It goes no further without its user, and `why` says what for.
    NeedsYou,
    /// Its user agreed that it is.
    Done,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhyKind {
    /// The agent asks something.
    Question,
    /// The agent wants to do something that has to be asked about.
    Permission,
    /// The agent says that it is done.
    #[default]
    SaysDone,
    /// Everything under it is done.
    AllDone,
    /// The agent stopped, and didn't say that it is done.
    Stopped,
    Failed,
    /// A change that the agent sent for review. Only in the inbox.
    Review,
}

/// What a session waits for its user with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Why {
    pub kind: WhyKind,
    /// The question, what the agent did, or what went wrong.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Of a question: what it is answered by, and what there is to choose.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// Since when, in milliseconds of Unix time.
    pub at: u64,
}

/// The intent of a session, which stands in the tree with it. A session that has none is only in the
/// list where others with one stand under it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Intent {
    /// The session.
    pub id: String,
    /// The title of the session.
    pub title: String,
    /// The intent itself, with a line for each of What, Why, Done when and so on. One without such
    /// lines says what done means.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// What has to be found out before anybody can write that. It only counts as long as nobody did.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub open: String,
    /// Nothing starts here or anywhere under it.
    #[serde(skip_serializing_if = "is_false")]
    pub draft: bool,
    /// An agent laid it out, and its user has had nothing to do with it since.
    #[serde(skip_serializing_if = "is_false")]
    pub laid: bool,
    /// The session has none, and only holds others.
    #[serde(skip_serializing_if = "is_false")]
    pub plain: bool,
    /// The session is put away, so that there is nothing to do for it.
    #[serde(skip_serializing_if = "is_false")]
    pub archived: bool,
    /// The session that it stands under, or empty. Those under the same one stand in the order of
    /// the list.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub parent: String,
    pub stage: Stage,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<Why>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
    /// The session whose agent noted this one for later, or empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from: String,
    /// When it was made and when it was over, in milliseconds of Unix time.
    pub made: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub ended: u64,
}

impl Intent {
    /// Nothing is left to do for it.
    pub fn is_over(&self) -> bool {
        self.archived || self.stage == Stage::Done
    }

    /// Whether its agent is at something, be it that it waits for an answer.
    pub fn at_work(&self) -> bool {
        let asks = |w: &Why| matches!(w.kind, WhyKind::Question | WhyKind::Permission);
        self.stage == Stage::Working
            || self.stage == Stage::NeedsYou && self.why.as_ref().is_some_and(asks)
    }

    /// Nobody can say yet what done means, so that has to be found out first, in its chat.
    pub fn needs_intent(&self) -> bool {
        self.draft && self.text.is_empty() && !self.is_over()
    }

    /// What keeps it from being settled, if anything does.
    pub fn unsettled(&self) -> Option<Unsettled> {
        let parts = parts_of(&self.text);
        let part = |name: &str| parts.iter().find(|p| p.0 == name).map(|p| title_line(&p.1));
        let none = |t: &String| {
            let t = t
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase();
            !matches!(t.as_str(), "" | "none" | "nothing" | "n/a")
        };
        match part("Open").filter(none) {
            _ if part("Done when").is_none() => Some(Unsettled::Done),
            Some(open) => Some(Unsettled::Open(open)),
            None => None,
        }
    }

    /// What there is to say of it in a line: what done means, or else what is to be found out.
    pub fn in_a_line(&self) -> String {
        let parts = parts_of(&self.text);
        let part = |name: &str| parts.iter().find(|p| p.0 == name).map(|p| title_line(&p.1));
        let done = part("Done when").map(|t| format!("Done when: {t}"));
        let open = || (!self.open.is_empty()).then(|| format!("Open: {}", title_line(&self.open)));
        done.or_else(|| part("What"))
            .or_else(open)
            .unwrap_or_default()
    }
}

/// Why nothing is laid out under an intent yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unsettled {
    /// It doesn't say what done means.
    Done,
    /// This is still open.
    Open(String),
}

/// The lines that an intent may have, in their order.
const PARTS: [&str; 6] = ["What", "Why", "Done when", "Leave alone", "Found", "Open"];

/// The parts of an intent by their names. What stands before the first of them says what done means.
pub fn parts_of(text: &str) -> Vec<(&'static str, String)> {
    let named = |l: &str| {
        let (name, rest) = l.split_once(':')?;
        let name = name.trim_matches(|c: char| !c.is_alphanumeric());
        let name = PARTS.into_iter().find(|p| p.eq_ignore_ascii_case(name))?;
        let rest = rest.trim_start_matches(['*', '_']).trim();
        Some((name, rest.to_owned()))
    };
    let mut out: Vec<(&str, String)> = Vec::new();
    for l in text.trim().lines() {
        match (named(l), out.last_mut()) {
            (Some(p), _) => out.push(p),
            (None, Some((_, had))) => {
                if !had.is_empty() {
                    had.push('\n');
                }
                had.push_str(l.trim_end());
            }
            (None, None) => out.push(("Done when", l.trim_end().to_owned())),
        }
    }
    out.retain(|p| !p.1.trim().is_empty());
    out
}

/// Something that waits for the user in a session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Waiting {
    pub title: String,
    pub why: Why,
    pub session: String,
    /// The title of the session.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub chat: String,
    /// The review, which is this attachment of the session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<Attachment>,
}

/// All of them, as `intents.get` gives them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Intents {
    pub intents: Vec<Intent>,
    /// Agents take what is next, until it is paused.
    pub run: bool,
    /// How many may be at work at the same time.
    pub at_once: u64,
    /// Why it was paused, if not by its user.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub paused: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inbox: Vec<Waiting>,
}

/// A new session with an intent, as `intents.add` takes it. It is a draft.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewIntent {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub open: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub parent: String,
    /// The one it is to stand before, or empty for the end.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub before: String,
}

/// What the user does with an intent: the `change` of `intents.change`. What there is to do with its
/// session is done as with any other: archiving it, deleting it, attaching something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum IntentChange {
    Title {
        text: String,
    },
    /// Without any text it is a draft again.
    Text {
        text: String,
    },
    /// An agent may begin. It has to say what done means. With `under`, all under it that say so are
    /// ready as well.
    Ready {
        #[serde(default)]
        under: bool,
    },
    Draft,
    /// Under another session, or to the top without `parent`; before another one there, or to the end.
    Move {
        #[serde(default)]
        parent: String,
        #[serde(default)]
        before: String,
    },
    /// Yes, it is done.
    Agree,
    /// No, and what is missing. The agent goes on.
    NotYet {
        text: String,
    },
    /// One that was done is open again.
    Reopen,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde wants it so")]
fn is_false(b: &bool) -> bool {
    !*b
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde wants it so")]
fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// `text` in one line, as long as a title may be.
pub fn title_line(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    text.chars().take(MOST_TITLE).collect()
}

fn words(text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.len() > MOST_TEXT {
        return Err("That is too long. Put it into a file and name that.".to_owned());
    }
    Ok(text.to_owned())
}

const GONE: &str = "The session is gone.";

impl NewIntent {
    /// As it is kept: with a title of one line, and nothing around its texts.
    ///
    /// # Errors
    /// Says what is too long.
    pub fn trimmed(self) -> Result<Self, String> {
        Ok(Self {
            title: title_line(&self.title),
            text: words(&self.text)?,
            open: words(&self.open)?,
            ..self
        })
    }
}

impl Intents {
    pub fn get(&self, id: &str) -> Option<&Intent> {
        self.intents.iter().find(|i| i.id == id && !id.is_empty())
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Intent> {
        let mut all = self.intents.iter_mut();
        all.find(|i| i.id == id && !id.is_empty())
    }

    /// The one of a session that has an intent.
    pub fn of(&self, session: &str) -> Option<&Intent> {
        self.get(session).filter(|i| !i.plain)
    }

    /// Those that stand right under one, in their order.
    pub fn under(&self, id: &str) -> impl Iterator<Item = &Intent> {
        self.intents.iter().filter(move |i| i.parent == id)
    }

    /// Those it stands under, the nearest first.
    pub fn above(&self, id: &str) -> Vec<&Intent> {
        let mut out: Vec<&Intent> = Vec::new();
        let mut at = self.get(id).map_or("", |i| &i.parent);
        while let Some(i) = self.get(at).filter(|i| out.iter().all(|o| o.id != i.id)) {
            out.push(i);
            at = &i.parent;
        }
        out
    }

    /// All as they stand below each other, with how deep each is.
    pub fn rows(&self) -> Vec<(&Intent, usize)> {
        let known: HashSet<&str> = self.intents.iter().map(|i| i.id.as_str()).collect();
        let mut under: HashMap<&str, Vec<&Intent>> = HashMap::new();
        for i in self.intents.iter().rev() {
            let parent = known.get(i.parent.as_str()).copied().unwrap_or("");
            under.entry(parent).or_default().push(i);
        }
        let mut out = Vec::with_capacity(self.intents.len());
        let top = under.remove("").unwrap_or_default();
        let mut left: Vec<(&Intent, usize)> = top.into_iter().map(|i| (i, 0)).collect();
        while let Some((i, deep)) = left.pop() {
            out.push((i, deep));
            let kids = under.remove(i.id.as_str()).unwrap_or_default();
            left.extend(kids.into_iter().map(|c| (c, deep + 1)));
        }
        out
    }

    /// It and all under it.
    pub fn family(&self, id: &str) -> Vec<String> {
        let mut out = vec![id.to_owned()];
        let mut at = 0;
        while let Some(next) = out.get(at).cloned() {
            let kids = self.under(&next).map(|i| i.id.clone());
            let new: Vec<_> = kids.filter(|k| !out.contains(k)).collect();
            out.extend(new);
            at += 1;
        }
        out
    }

    /// The one above it that keeps it from starting: the topmost draft, or one that is over.
    pub fn held_by(&self, id: &str) -> Option<&Intent> {
        let above = self.above(id);
        above.into_iter().rev().find(|i| i.draft || i.is_over())
    }

    /// Whether an intent stands under it that isn't put away, however deep below ordinary sessions.
    pub fn holds_others(&self, id: &str) -> bool {
        let counts = |i: &Intent| !i.archived && !i.plain;
        self.under(id).any(|i| {
            let below = || self.family(&i.id).into_iter().skip(1);
            counts(i) || i.plain && !i.archived && below().any(|b| self.get(&b).is_some_and(counts))
        })
    }

    /// Whether an agent may begin it. This is the only place that says so.
    pub fn may_start(&self, id: &str) -> bool {
        self.of(id).is_some_and(|i| {
            !i.draft
                && !i.is_over()
                && i.stage == Stage::Open
                && !i.text.is_empty()
                // What has others under it is done by doing those.
                && !self.holds_others(id)
                && self.held_by(id).is_none()
        })
    }

    /// What an agent takes next: the first from the top that may start.
    pub fn next(&self) -> Option<&Intent> {
        let rows = self.rows().into_iter();
        let mut open = rows
            .map(|r| r.0)
            .filter(|i| i.stage == Stage::Open && !i.draft && !i.plain && !i.archived);
        open.find(|i| self.may_start(&i.id))
    }

    /// The drafts that are to be settled next with their user: in each tree the first of those nearest
    /// to its top. What stands alone has no next one.
    pub fn to_settle(&self) -> Vec<&str> {
        let mut out = Vec::new();
        let (mut best, mut many): (Option<(usize, &str)>, usize) = (None, 0);
        for (i, deep) in self.rows() {
            if deep == 0 {
                out.extend(best.take().filter(|_| many > 1).map(|b| b.1));
                many = 0;
            }
            if i.plain || i.archived {
                continue;
            }
            many += 1;
            let open = i.draft && !i.is_over() && i.unsettled().is_some();
            if open && best.is_none_or(|b| deep < b.0) {
                best = Some((deep, &i.id));
            }
        }
        out.extend(best.filter(|_| many > 1).map(|b| b.1));
        out
    }

    /// How many may start.
    pub fn ready(&self) -> usize {
        let open = |i: &&Intent| i.stage == Stage::Open && !i.draft && !i.plain && !i.archived;
        let on = |i: &&Intent| open(i) && self.may_start(&i.id);
        self.intents.iter().filter(on).count()
    }

    /// How many are at work.
    pub fn working(&self) -> usize {
        let on = |i: &&Intent| i.stage == Stage::Working;
        self.intents.iter().filter(on).count()
    }

    /// Of what is under it, how many are done and how many there are, without those that only hold
    /// others and those that were put away.
    pub fn count(&self, id: &str) -> (usize, usize) {
        let leaf = |i: &&Intent| !i.archived && !self.holds_others(&i.id);
        let all: Vec<_> = self.family(id)[1..]
            .iter()
            .filter_map(|i| self.of(i))
            .filter(leaf)
            .collect();
        let done = all.iter().filter(|i| i.stage == Stage::Done).count();
        (done, all.len())
    }

    fn place(&mut self, i: Intent, before: &str) {
        let at = self
            .intents
            .iter()
            .position(|o| o.id == before && o.parent == i.parent);
        self.intents.insert(at.unwrap_or(self.intents.len()), i);
    }

    /// Adds one for the session `id`, which is a draft.
    ///
    /// # Errors
    /// Says why it can't be, to whoever adds it.
    pub fn add(&mut self, id: &str, n: NewIntent, now: u64) -> Result<(), String> {
        let n = n.trimmed()?;
        let i = Intent {
            id: id.to_owned(),
            title: n.title,
            text: n.text,
            open: n.open,
            draft: true,
            parent: n.parent,
            made: now,
            ..Intent::default()
        };
        self.place(i, &n.before);
        self.settle(now);
        Ok(())
    }

    /// What the agent of session `by` noted for later: a draft right behind its own, as the session
    /// `id`.
    ///
    /// # Errors
    /// Says why it can't be, to the agent.
    pub fn add_later(&mut self, by: &str, id: &str, n: NewIntent, now: u64) -> Result<(), String> {
        let own = self.get(by).ok_or(GONE)?;
        let parent = own.parent.clone();
        if title_line(&n.title).is_empty() {
            return Err("It has no title.".to_owned());
        }
        // Behind those that were noted before it.
        let before = {
            let mut after = self.under(&parent).skip_while(|i| i.id != by).skip(1);
            let next = after.find(|i| i.from != by);
            next.map(|i| i.id.clone()).unwrap_or_default()
        };
        self.add(
            id,
            NewIntent {
                parent,
                before,
                ..n
            },
            now,
        )?;
        if let Some(i) = self.get_mut(id) {
            by.clone_into(&mut i.from);
        }
        Ok(())
    }

    /// Makes a change of the user's.
    ///
    /// # Errors
    /// Says why it can't be, to the user.
    pub fn change(&mut self, id: &str, c: IntentChange, now: u64) -> Result<(), String> {
        let i = self.of(id).ok_or(GONE)?;
        match c {
            IntentChange::Title { text } => {
                let text = title_line(&text);
                if text.is_empty() {
                    return Err("It needs a title.".to_owned());
                }
                self.get_mut(id).ok_or(GONE)?.title = text;
            }
            IntentChange::Text { text } => {
                let text = words(&text)?;
                let i = self.get_mut(id).ok_or(GONE)?;
                if text.is_empty() {
                    i.draft = true;
                    if !i.is_over() {
                        (i.stage, i.why) = (Stage::Open, None);
                    }
                }
                i.text = text;
            }
            IntentChange::Ready { under } => {
                if i.text.is_empty() {
                    return Err("Say what done means first.".to_owned());
                }
                let all = if under {
                    self.family(id)
                } else {
                    vec![id.to_owned()]
                };
                for i in self.intents.iter_mut().filter(|i| all.contains(&i.id)) {
                    i.laid &= i.text.is_empty();
                    i.draft &= i.text.is_empty();
                }
            }
            IntentChange::Draft => {
                let i = self.get_mut(id).ok_or(GONE)?;
                i.draft = true;
                if !i.is_over() {
                    (i.stage, i.why) = (Stage::Open, None);
                }
            }
            IntentChange::Move { parent, before } => {
                if self.family(id).contains(&parent) {
                    return Err("It can't stand under itself.".to_owned());
                }
                if before == id {
                    return Ok(());
                }
                let at = self.intents.iter().position(|i| i.id == id).ok_or(GONE)?;
                let mut i = self.intents.remove(at);
                i.parent = parent;
                self.place(i, &before);
            }
            IntentChange::Agree => {
                let i = self.get_mut(id).ok_or(GONE)?;
                (i.stage, i.why, i.ended) = (Stage::Done, None, now);
            }
            IntentChange::NotYet { .. } => {
                let i = self.get_mut(id).ok_or(GONE)?;
                (i.stage, i.why, i.ended) = (Stage::Open, None, 0);
            }
            IntentChange::Reopen => {
                let above: Vec<_> = self.above(id).iter().map(|i| i.id.clone()).collect();
                for i in &mut self.intents {
                    if i.id == id || above.contains(&i.id) && i.stage == Stage::Done {
                        (i.stage, i.why, i.ended) = (Stage::Open, None, 0);
                    }
                }
            }
        }
        if let Some(i) = self.get_mut(id) {
            i.laid = false;
        }
        // Nothing goes on under one that was taken back or is over.
        let on = self.intents.iter().filter(|i| i.at_work());
        let held = on.filter(|i| self.held_by(&i.id).is_some());
        let held: Vec<_> = held.map(|i| i.id.clone()).collect();
        for i in self.intents.iter_mut().filter(|i| held.contains(&i.id)) {
            (i.stage, i.why) = (Stage::Open, None);
        }
        self.settle(now);
        Ok(())
    }

    /// Brings those that hold others in line with them: once all under one are over it needs its user,
    /// who says whether it is done too.
    pub fn settle(&mut self, now: u64) {
        // Each that holds others, and whether all of those are over.
        let mut over: HashMap<String, bool> = HashMap::new();
        for i in self.intents.iter().filter(|i| !i.archived) {
            if let Some(o) = over.get_mut(&i.parent) {
                *o &= i.is_over();
            } else {
                over.insert(i.parent.clone(), i.is_over());
            }
        }
        for i in self.intents.iter_mut().filter(|i| !i.plain) {
            // With nothing left under it, it is still asked for: what was done there is done.
            let none = !over.contains_key(&i.id);
            let over = over.get(&i.id).copied().unwrap_or(false);
            let asked = i.why.as_ref().is_some_and(|w| w.kind == WhyKind::AllDone);
            if over && i.stage == Stage::Open && !i.draft && !i.archived {
                i.stage = Stage::NeedsYou;
                i.why = Some(Why {
                    kind: WhyKind::AllDone,
                    at: now,
                    ..Why::default()
                });
            } else if asked && !over && !none {
                (i.stage, i.why) = (Stage::Open, None);
            }
        }
    }
}

#[cfg(test)]
mod tests;
