//! The todo tree: what its user wants done, item by item, and what agents work through. The rules
//! that say what may start stand here, so that the server and every front end go by the same ones.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::{Attachment, Choice};

/// Longest title, and longest text of what done means.
const MOST_TITLE: usize = 200;
const MOST_OUTCOME: usize = 20_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    #[default]
    Open,
    Doing,
    Done,
}

/// What an agent goes through to get its item done. It is its own list, and no item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub text: String,
    pub state: StepState,
}

/// How far an item is.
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
    Dropped,
}

impl Stage {
    /// Nothing is left to do for it.
    pub const fn is_over(self) -> bool {
        matches!(self, Self::Done | Self::Dropped)
    }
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
    /// Everything under it is done or dropped.
    AllDone,
    /// The agent stopped, and didn't say that it is done.
    Stopped,
    Failed,
    /// A change that the agent sent for review. Only in the inbox.
    Review,
}

/// What an item, or a session, waits for its user with.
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

/// An item that the agent of a planning chat would add.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Proposed {
    pub title: String,
    pub outcome: String,
    /// Which one of the list before it this one is to stand under. Without it that is the item that
    /// is planned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub under: Option<usize>,
}

/// What a planning chat came to. Nothing of it is in the tree until the user takes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Proposal {
    /// Empty where that is to stay as it is.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub outcome: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Proposed>,
}

impl Proposal {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: u64,
    pub title: String,
    /// What done means.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub outcome: String,
    /// Nothing starts here or anywhere under it.
    #[serde(skip_serializing_if = "is_false")]
    pub draft: bool,
    /// The item it stands under, or 0. Those under the same one stand in the order of the list.
    #[serde(skip_serializing_if = "is_zero")]
    pub parent: u64,
    pub stage: Stage,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<Why>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Attachment>,
    /// The item whose agent noted this one for later, or 0.
    #[serde(skip_serializing_if = "is_zero")]
    pub from: u64,
    /// The session it was made from.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub chat: String,
    /// The session that works on it, once there is one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub session: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal: Option<Proposal>,
    /// When it was made and when it was over, in milliseconds of Unix time.
    pub made: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub ended: u64,
}

/// Something that waits for the user, from the tree or from any session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Waiting {
    pub title: String,
    pub why: Why,
    pub session: String,
    /// The title of the session.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub chat: String,
    /// The item it is about, or 0.
    #[serde(skip_serializing_if = "is_zero")]
    pub item: u64,
    /// The review, which is this attachment of the session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<Attachment>,
}

/// All of it, as `todo.get` gives it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Todo {
    pub items: Vec<Item>,
    /// The highest id that was ever given.
    pub last: u64,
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

/// A new item, as `todo.add` takes it. It is a draft.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewItem {
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub outcome: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub parent: u64,
    /// The one it is to stand before, or 0 for the end.
    #[serde(skip_serializing_if = "is_zero")]
    pub before: u64,
    /// The session that it comes from. Its planning chat can read what was said there.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub chat: String,
}

/// What the user does with an item: the `change` of `todo.change`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum ItemChange {
    Title {
        text: String,
    },
    /// Without any text it is a draft again.
    Outcome {
        text: String,
    },
    /// An agent may take it. It has to say what done means. With `under`, all under it that say so
    /// are ready as well.
    Ready {
        #[serde(default)]
        under: bool,
    },
    Draft,
    Move {
        #[serde(default)]
        parent: u64,
        #[serde(default)]
        before: u64,
    },
    /// A page, a pull request or a file, by its address or full path.
    Attach {
        target: String,
    },
    Detach {
        id: u64,
    },
    /// Yes, it is done.
    Agree,
    /// No, and what is missing. The agent goes on.
    NotYet {
        text: String,
    },
    Drop,
    /// One that was done or dropped is open again.
    Reopen,
    /// It goes for good, with all under it.
    Delete,
    /// Takes what a planning chat proposed, as the user left it.
    Accept {
        #[serde(flatten)]
        proposal: Proposal,
        /// The items are ready, and not drafts.
        #[serde(default)]
        ready: bool,
    },
    /// Puts the proposal away.
    Refuse,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde wants it so")]
fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// The name that the planning chat of an item is opened beside.
pub fn item_name(id: u64) -> String {
    format!("item-{id}")
}

/// The item that such a name stands for.
pub fn item_named(name: &str) -> Option<u64> {
    name.strip_prefix("item-")?.parse().ok()
}

fn line(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    text.chars().take(MOST_TITLE).collect()
}

fn words(text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.len() > MOST_OUTCOME {
        return Err("That is too long. Put it into a file and attach that.".to_owned());
    }
    Ok(text.to_owned())
}

impl Todo {
    pub fn item(&self, id: u64) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id && id != 0)
    }

    pub fn item_mut(&mut self, id: u64) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.id == id && id != 0)
    }

    /// The item that a session works on.
    pub fn of_session(&self, session: &str) -> Option<&Item> {
        let mut all = self.items.iter();
        all.find(|i| !session.is_empty() && i.session == session)
    }

    /// Those that stand right under one, or with 0 at the top, in their order.
    pub fn under(&self, id: u64) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(move |i| i.parent == id)
    }

    /// Those it stands under, the nearest first.
    pub fn above(&self, id: u64) -> Vec<&Item> {
        let mut out: Vec<&Item> = Vec::new();
        let mut at = self.item(id).map_or(0, |i| i.parent);
        while let Some(i) = self.item(at).filter(|i| out.iter().all(|o| o.id != i.id)) {
            out.push(i);
            at = i.parent;
        }
        out
    }

    /// All items as they stand below each other, with how deep each is.
    pub fn rows(&self) -> Vec<(&Item, usize)> {
        let mut under: HashMap<u64, Vec<&Item>> = HashMap::new();
        for i in self.items.iter().rev() {
            under.entry(i.parent).or_default().push(i);
        }
        let mut out = Vec::with_capacity(self.items.len());
        let top = under.remove(&0).unwrap_or_default();
        let mut left: Vec<(&Item, usize)> = top.into_iter().map(|i| (i, 0)).collect();
        while let Some((i, deep)) = left.pop() {
            out.push((i, deep));
            let kids = under.remove(&i.id).unwrap_or_default();
            left.extend(kids.into_iter().map(|c| (c, deep + 1)));
        }
        out
    }

    /// It and all under it.
    pub fn family(&self, id: u64) -> Vec<u64> {
        let mut out = vec![id];
        let mut at = 0;
        while let Some(&next) = out.get(at) {
            out.extend(self.under(next).map(|i| i.id));
            at += 1;
        }
        out
    }

    /// The item above it that keeps it from starting: the topmost draft, or one that is over.
    pub fn held_by(&self, id: u64) -> Option<&Item> {
        let above = self.above(id);
        above
            .into_iter()
            .rev()
            .find(|i| i.draft || i.stage.is_over())
    }

    /// Whether an agent may begin it. This is the only place that says so.
    pub fn may_start(&self, id: u64) -> bool {
        self.item(id).is_some_and(|i| {
            !i.draft
                && i.stage == Stage::Open
                && !i.outcome.is_empty()
                // What has others under it is done by doing those.
                && self.under(id).next().is_none()
                && self.held_by(id).is_none()
        })
    }

    /// What an agent takes next: the first from the top that may start.
    pub fn next(&self) -> Option<&Item> {
        let rows = self.rows().into_iter();
        rows.map(|r| r.0).find(|i| self.may_start(i.id))
    }

    /// How many are at work.
    pub fn working(&self) -> usize {
        let on = |i: &&Item| i.stage == Stage::Working;
        self.items.iter().filter(on).count()
    }

    pub fn needing_you(&self) -> usize {
        let on = |i: &&Item| i.stage == Stage::NeedsYou;
        self.items.iter().filter(on).count()
    }

    /// Of what is under it, how many are done and how many there are, without those that only hold
    /// others and those that were dropped.
    pub fn count(&self, id: u64) -> (usize, usize) {
        let leaf = |i: &&Item| i.stage != Stage::Dropped && self.under(i.id).next().is_none();
        let all: Vec<_> = self.family(id)[1..]
            .iter()
            .filter_map(|&i| self.item(i))
            .filter(leaf)
            .collect();
        let done = all.iter().filter(|i| i.stage == Stage::Done).count();
        (done, all.len())
    }

    /// An id that no item has or had.
    fn free(&mut self) -> u64 {
        let most = self.items.iter().map(|i| i.id).max().unwrap_or(0);
        self.last = self.last.max(most) + 1;
        self.last
    }

    fn place(&mut self, i: Item, before: u64) {
        let at = self
            .items
            .iter()
            .position(|o| o.id == before && o.parent == i.parent);
        self.items.insert(at.unwrap_or(self.items.len()), i);
    }

    /// Adds an item, which is a draft, and gives its id.
    ///
    /// # Errors
    /// Says why it can't be, to whoever adds it.
    pub fn add(&mut self, n: NewItem, now: u64) -> Result<u64, String> {
        if n.parent != 0 && self.item(n.parent).is_none() {
            return Err("The item it is to stand under is gone.".to_owned());
        }
        let id = self.free();
        let i = Item {
            id,
            title: line(&n.title),
            outcome: words(&n.outcome)?,
            draft: true,
            parent: n.parent,
            chat: n.chat,
            made: now,
            ..Item::default()
        };
        self.place(i, n.before);
        self.settle(now);
        Ok(id)
    }

    /// What an agent noted for later: a draft right behind its own item.
    ///
    /// # Errors
    /// Says why it can't be, to the agent.
    pub fn add_later(
        &mut self,
        by: u64,
        title: &str,
        outcome: &str,
        now: u64,
    ) -> Result<u64, String> {
        let own = self.item(by).ok_or("The item is gone.")?;
        let parent = own.parent;
        if line(title).is_empty() {
            return Err("It has no title.".to_owned());
        }
        // Behind those that were noted before it.
        let before = {
            let mut after = self.under(parent).skip_while(|i| i.id != by).skip(1);
            after.find(|i| i.from != by).map_or(0, |i| i.id)
        };
        let n = NewItem {
            title: title.to_owned(),
            outcome: outcome.to_owned(),
            parent,
            before,
            ..NewItem::default()
        };
        let id = self.add(n, now)?;
        if let Some(i) = self.item_mut(id) {
            i.from = by;
        }
        Ok(id)
    }

    /// Makes a change of the user's.
    ///
    /// # Errors
    /// Says why it can't be, to the user.
    pub fn change(&mut self, id: u64, c: ItemChange, now: u64) -> Result<(), String> {
        let gone = "The item is gone.";
        let i = self.item(id).ok_or(gone)?;
        match c {
            ItemChange::Title { text } => {
                let text = line(&text);
                if text.is_empty() {
                    return Err("An item needs a title.".to_owned());
                }
                self.item_mut(id).ok_or(gone)?.title = text;
            }
            ItemChange::Outcome { text } => {
                let text = words(&text)?;
                let i = self.item_mut(id).ok_or(gone)?;
                i.draft |= text.is_empty();
                i.outcome = text;
            }
            ItemChange::Ready { under } => {
                if i.outcome.is_empty() {
                    return Err("Say what done means first.".to_owned());
                }
                let all = if under { self.family(id) } else { vec![id] };
                for i in self.items.iter_mut().filter(|i| all.contains(&i.id)) {
                    i.draft &= i.outcome.is_empty();
                }
            }
            ItemChange::Draft => {
                let i = self.item_mut(id).ok_or(gone)?;
                i.draft = true;
                if !i.stage.is_over() {
                    (i.stage, i.why) = (Stage::Open, None);
                }
            }
            ItemChange::Move { parent, before } => {
                if parent != 0 && self.item(parent).is_none() {
                    return Err(gone.to_owned());
                }
                if self.family(id).contains(&parent) {
                    return Err("An item can't stand under itself.".to_owned());
                }
                if before == id {
                    return Ok(());
                }
                let at = self.items.iter().position(|i| i.id == id).ok_or(gone)?;
                let mut i = self.items.remove(at);
                i.parent = parent;
                self.place(i, before);
            }
            ItemChange::Attach { target } => return self.attach(id, &target),
            ItemChange::Detach { id: link } => {
                self.item_mut(id)
                    .ok_or(gone)?
                    .links
                    .retain(|l| l.id != link);
            }
            ItemChange::Agree => self.end(id, Stage::Done, now),
            ItemChange::Drop => {
                for one in self.family(id) {
                    if self.item(one).is_some_and(|i| !i.stage.is_over()) {
                        self.end(one, Stage::Dropped, now);
                    }
                }
            }
            ItemChange::NotYet { .. } => {
                let i = self.item_mut(id).ok_or(gone)?;
                (i.stage, i.why, i.ended) = (Stage::Open, None, 0);
            }
            ItemChange::Reopen => {
                let above: Vec<_> = self.above(id).iter().map(|i| i.id).collect();
                for i in self.items.iter_mut() {
                    if i.id == id || above.contains(&i.id) && i.stage.is_over() {
                        (i.stage, i.why, i.ended) = (Stage::Open, None, 0);
                    }
                }
            }
            ItemChange::Delete => {
                let all = self.family(id);
                self.items.retain(|i| !all.contains(&i.id));
            }
            ItemChange::Accept { proposal, ready } => self.accept(id, proposal, ready, now)?,
            ItemChange::Refuse => self.item_mut(id).ok_or(gone)?.proposal = None,
        }
        self.settle(now);
        Ok(())
    }

    /// Attaches a link or a file. One that is there already stays one.
    ///
    /// # Errors
    /// Says why it can't be.
    pub fn attach(&mut self, id: u64, target: &str) -> Result<(), String> {
        let i = self.item_mut(id).ok_or("The item is gone.")?;
        let mut a = Attachment::read(target)
            .ok_or("Only a link or the full path of a file can be attached.")?;
        if i.links.iter().all(|l| l.target != a.target) {
            a.id = i.links.iter().map(|l| l.id).max().unwrap_or(0) + 1;
            i.links.push(a);
        }
        Ok(())
    }

    fn end(&mut self, id: u64, stage: Stage, now: u64) {
        if let Some(i) = self.item_mut(id) {
            (i.stage, i.why, i.ended) = (stage, None, now);
        }
    }

    fn accept(&mut self, id: u64, p: Proposal, ready: bool, now: u64) -> Result<(), String> {
        let new: Vec<_> = p
            .items
            .iter()
            .map(|n| words(&n.outcome))
            .collect::<Result<_, _>>()?;
        let outcome = words(&p.outcome)?;
        let gone = "The item is gone.";
        let i = self.item_mut(id).ok_or(gone)?;
        i.proposal = None;
        if !line(&p.title).is_empty() {
            i.title = line(&p.title);
        }
        if !outcome.is_empty() {
            i.outcome = outcome;
        }
        let mut ids: Vec<u64> = Vec::new();
        for (n, outcome) in p.items.iter().zip(new) {
            // One that points nowhere stands under the item itself.
            let above = n.under.and_then(|u| ids.get(u));
            let parent = above.copied().unwrap_or(id);
            let one = self.free();
            self.items.push(Item {
                id: one,
                title: line(&n.title),
                draft: !ready || outcome.is_empty(),
                outcome,
                parent,
                made: now,
                ..Item::default()
            });
            ids.push(one);
        }
        Ok(())
    }

    /// Brings those that only hold others in line with them: once all under one are over it needs its
    /// user, who says whether it is done too.
    pub fn settle(&mut self, now: u64) {
        let all: Vec<_> = self.items.iter().map(|i| i.id).collect();
        for id in all {
            let over = self.under(id).next().is_some() && self.under(id).all(|i| i.stage.is_over());
            let Some(i) = self.item_mut(id) else { continue };
            let asked = i.why.as_ref().is_some_and(|w| w.kind == WhyKind::AllDone);
            if over && i.stage == Stage::Open && !i.draft {
                i.stage = Stage::NeedsYou;
                i.why = Some(Why {
                    kind: WhyKind::AllDone,
                    at: now,
                    ..Why::default()
                });
            } else if asked && !over {
                (i.stage, i.why) = (Stage::Open, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Items by lines such as `a`, `  b*` under it, with `*` for a draft.
    fn tree(text: &str) -> Todo {
        let mut t = Todo::default();
        let mut above: Vec<u64> = Vec::new();
        for l in text.lines().filter(|l| !l.trim().is_empty()) {
            let deep = (l.len() - l.trim_start().len()) / 2;
            above.truncate(deep);
            let title = l.trim().trim_end_matches('*');
            let id = t
                .add(
                    NewItem {
                        title: title.to_owned(),
                        outcome: format!("{title} works"),
                        parent: above.last().copied().unwrap_or(0),
                        ..NewItem::default()
                    },
                    1,
                )
                .unwrap();
            if !l.ends_with('*') {
                t.change(id, ItemChange::Ready { under: false }, 1).unwrap();
            }
            above.push(id);
        }
        t
    }

    fn id(t: &Todo, title: &str) -> u64 {
        t.items.iter().find(|i| i.title == title).unwrap().id
    }

    fn next(t: &Todo) -> Option<&str> {
        t.next().map(|i| i.title.as_str())
    }

    fn act(t: &mut Todo, title: &str, c: ItemChange) {
        let id = id(t, title);
        t.change(id, c, 2).unwrap();
    }

    fn shape(t: &Todo) -> String {
        let row = |(i, deep): (&Item, usize)| format!("{}{}", "-".repeat(deep), i.title);
        t.rows().into_iter().map(row).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn nothing_starts_in_a_draft_however_deep() {
        let mut t = tree("shop*\n  pay\n    card\n  mail*\nsite\n");
        assert_eq!(next(&t), Some("site"));
        act(&mut t, "shop", ItemChange::Ready { under: false });
        assert_eq!(next(&t), Some("card"), "what is ready in it joins");
        let mail = id(&t, "mail");
        assert!(!t.may_start(mail), "a draft in it stays one");
        act(&mut t, "pay", ItemChange::Draft);
        assert_eq!(next(&t), Some("site"));
        assert_eq!(t.held_by(id(&t, "card")).unwrap().title, "pay");
    }

    #[test]
    fn a_new_item_is_a_draft_until_it_says_what_done_means() {
        let mut t = Todo::default();
        let n = NewItem {
            title: " a \n b ".into(),
            ..NewItem::default()
        };
        let a = t.add(n, 1).unwrap();
        assert_eq!(
            (t.item(a).unwrap().title.as_str(), t.item(a).unwrap().draft),
            ("a b", true)
        );
        let ready = ItemChange::Ready { under: false };
        assert_eq!(
            t.change(a, ready.clone(), 2).unwrap_err(),
            "Say what done means first."
        );
        t.change(
            a,
            ItemChange::Outcome {
                text: "it runs".into(),
            },
            2,
        )
        .unwrap();
        assert!(!t.may_start(a), "its user says when");
        t.change(a, ready, 2).unwrap();
        assert!(t.may_start(a));
        t.change(a, ItemChange::Outcome { text: " ".into() }, 2)
            .unwrap();
        assert!(t.item(a).unwrap().draft);
    }

    #[test]
    fn they_go_from_the_top_down_and_moving_always_works() {
        let mut t = tree("a\n  b\n  c\nd\n");
        let (a, b, c, d) = (id(&t, "a"), id(&t, "b"), id(&t, "c"), id(&t, "d"));
        assert_eq!(next(&t), Some("b"));
        t.change(
            c,
            ItemChange::Move {
                parent: a,
                before: b,
            },
            2,
        )
        .unwrap();
        assert_eq!(shape(&t), "a -c -b d");
        t.change(
            d,
            ItemChange::Move {
                parent: a,
                before: 0,
            },
            2,
        )
        .unwrap();
        assert_eq!(shape(&t), "a -c -b -d");
        t.change(d, ItemChange::Draft, 2).unwrap();
        t.change(
            a,
            ItemChange::Move {
                parent: 0,
                before: 0,
            },
            2,
        )
        .unwrap();
        t.change(
            d,
            ItemChange::Move {
                parent: 0,
                before: a,
            },
            2,
        )
        .unwrap();
        assert_eq!(shape(&t), "d a -c -b");
        t.change(
            a,
            ItemChange::Move {
                parent: d,
                before: 0,
            },
            2,
        )
        .unwrap();
        assert_eq!((shape(&t).as_str(), next(&t)), ("d -a --c --b", None));
        assert!(
            t.change(
                d,
                ItemChange::Move {
                    parent: c,
                    before: 0
                },
                2
            )
            .is_err()
        );
        assert!(
            t.change(
                d,
                ItemChange::Move {
                    parent: d,
                    before: 0
                },
                2
            )
            .is_err()
        );
    }

    #[test]
    fn one_that_holds_others_asks_once_they_are_over() {
        let mut t = tree("a\n  b\n  c\n  d*\n");
        assert_eq!(t.count(id(&t, "a")), (0, 3));
        act(&mut t, "b", ItemChange::Agree);
        act(&mut t, "c", ItemChange::Drop);
        assert_eq!(t.count(id(&t, "a")), (1, 2));
        assert_eq!(
            t.item(id(&t, "a")).unwrap().stage,
            Stage::Open,
            "a draft is left"
        );
        act(&mut t, "d", ItemChange::Drop);
        let a = t.item(id(&t, "a")).unwrap();
        assert_eq!(
            (a.stage, a.why.as_ref().unwrap().kind),
            (Stage::NeedsYou, WhyKind::AllDone)
        );
        act(&mut t, "d", ItemChange::Reopen);
        assert_eq!(t.item(id(&t, "a")).unwrap().stage, Stage::Open);
        act(&mut t, "d", ItemChange::Agree);
        act(&mut t, "a", ItemChange::Agree);
        assert_eq!(t.item(id(&t, "a")).unwrap().ended, 2);
        act(&mut t, "b", ItemChange::Reopen);
        assert_eq!(
            t.item(id(&t, "a")).unwrap().stage,
            Stage::Open,
            "it holds one again"
        );
        assert_eq!(next(&t), Some("b"));
    }

    #[test]
    fn what_is_noted_for_later_waits_as_a_draft_beside_it() {
        let mut t = tree("a\n  b\n  c\n");
        let b = id(&t, "b");
        t.add_later(b, "e", "", 2).unwrap();
        t.add_later(b, "f", "f works", 2).unwrap();
        assert_eq!(shape(&t), "a -b -e -f -c");
        let f = t.item(id(&t, "f")).unwrap();
        assert_eq!((f.draft, f.from), (true, b));
        assert!(t.add_later(b, " ", "", 2).is_err());
    }

    #[test]
    fn a_proposal_goes_in_as_its_user_left_it() {
        let one = |title: &str, outcome: &str, under| Proposed {
            title: title.into(),
            outcome: outcome.into(),
            under,
        };
        let mut t = tree("a*\n");
        let a = id(&t, "a");
        let p = Proposal {
            outcome: "all pay".into(),
            items: vec![
                one("b", "b works", None),
                one("c", "c works", Some(0)),
                one("d", "", Some(9)),
            ],
            ..Proposal::default()
        };
        t.item_mut(a).unwrap().proposal = Some(p.clone());
        let c = ItemChange::Accept {
            proposal: p,
            ready: true,
        };
        let sent = serde_json::to_value(&c).unwrap();
        assert_eq!(
            (sent["do"].as_str(), sent["items"][1]["under"].as_u64()),
            (Some("accept"), Some(0))
        );
        t.change(a, serde_json::from_value(sent).unwrap(), 2)
            .unwrap();
        assert_eq!(shape(&t), "a -b --c -d");
        let i = t.item(a).unwrap();
        assert_eq!(
            (i.outcome.as_str(), i.title.as_str(), i.draft, &i.proposal),
            ("all pay", "a", true, &None)
        );
        assert!(
            t.item(id(&t, "d")).unwrap().draft,
            "it doesn't say what done means"
        );
        assert_eq!(next(&t), None);
        t.change(a, ItemChange::Ready { under: true }, 2).unwrap();
        assert_eq!(next(&t), Some("c"));
        t.change(a, ItemChange::Delete, 2).unwrap();
        assert!(t.items.is_empty());
    }

    #[test]
    fn a_damaged_tree_has_an_end() {
        let mut t = tree("a\n  b\n");
        let (a, b) = (id(&t, "a"), id(&t, "b"));
        t.item_mut(a).unwrap().parent = b;
        assert_eq!(t.above(b).len(), 2);
        assert!(t.rows().is_empty());
    }
}
