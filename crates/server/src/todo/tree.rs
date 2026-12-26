//! What is done to the tree by the person, by an agent and by what happens. Whether it may be is
//! for the rules in the protocol to say.

use cheaphand_core::TodoCall;
use cheaphand_protocol::{
    Act, Actor, AskKind, Attachment, FOLLOW_UPS_ARE, Mark, Progress, Refused, Suggestion, TodoAsk,
    TodoChange, TodoItem, TodoNew, TodoTree,
};
use serde::{Deserialize, Serialize};

/// How much an agent may add to an item before something has gone wrong with it.
const PLENTY: usize = 50;

/// The tree, as it is kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Kept {
    /// The highest number that an item ever had.
    pub last: u64,
    #[serde(flatten)]
    pub tree: TodoTree,
}

fn some(text: &str, what: &str) -> Result<String, Refused> {
    match text.trim() {
        "" => Err(Refused::Bad(format!("{what} is missing."))),
        t => Ok(t.to_owned()),
    }
}

fn count(n: usize) -> u64 {
    n as u64
}

impl Kept {
    pub fn item(&mut self, id: u64) -> Result<&mut TodoItem, Refused> {
        let mut all = self.tree.items.iter_mut();
        all.find(|i| i.id == id).ok_or(Refused::NoSuch(id))
    }

    /// Lets one stand where `act` brings it, if `by` may do that.
    pub fn step(&mut self, by: Actor, act: Act, id: u64, now: u64) -> Result<Progress, Refused> {
        let to = self.tree.may(by, act, id)?;
        let i = self.item(id)?;
        i.changed = now;
        if i.progress != to {
            i.progress = to;
            i.why.clear();
            i.waits = 0;
        }
        if to != Progress::NeedsYou {
            i.ask = None;
        }
        Ok(to)
    }

    /// It waits for the person, for this.
    pub fn ask(&mut self, id: u64, by: Actor, ask: TodoAsk, now: u64) -> Result<(), Refused> {
        let act = match ask.kind {
            AskKind::Done => Act::SayDone,
            AskKind::Stopped => Act::End,
            AskKind::Question | AskKind::Permission => Act::Ask,
        };
        self.step(by, act, id, now)?;
        self.item(id)?.ask = Some(ask);
        Ok(())
    }

    /// Where something new goes: before that one, or behind all that is in `parent`.
    fn place(&self, parent: u64, before: u64) -> Result<usize, Refused> {
        let t = &self.tree;
        if before != 0 {
            let at = t.span(before).ok_or(Refused::NoSuch(before))?;
            if t.get(before).is_some_and(|b| b.parent != parent) {
                return Err(Refused::Bad("That one stands somewhere else now.".into()));
            }
            return Ok(at.start);
        }
        if parent == 0 {
            return Ok(t.items.len());
        }
        t.span(parent).map(|s| s.end).ok_or(Refused::NoSuch(parent))
    }

    /// Makes items of these, in their order, and gives the first one's number.
    pub fn add(
        &mut self,
        parent: u64,
        at: usize,
        new: Vec<TodoNew>,
        from: u64,
        now: u64,
    ) -> Result<u64, Refused> {
        let mut rows = Vec::new();
        let mut last = self.last;
        flatten(&mut rows, &mut last, parent, new, from, now)?;
        // It is tried on a copy, so that nothing of it stays if one of them can't stand there.
        let mut t = self.tree.clone();
        t.items.splice(at..at, rows.iter().cloned());
        for r in &rows {
            t.may_stand(&r.title, r.mark, r.parent)?;
        }
        (self.tree, self.last) = (t, last);
        self.open_above(rows.first().map_or(0, |r| r.id), now);
        Ok(rows.first().map_or(0, |r| r.id))
    }

    /// There is something to do again in what an item is in.
    fn open_above(&mut self, id: u64, now: u64) {
        let over = self.tree.above(id).filter(|a| a.progress.over());
        for id in over.map(|a| a.id).collect::<Vec<_>>() {
            let _ = self.step(Actor::Person, Act::Reopen, id, now);
        }
    }

    /// Does what the person wants.
    pub fn change(&mut self, c: TodoChange, now: u64) -> Result<(), Refused> {
        let me = Actor::Person;
        match c {
            TodoChange::Add {
                parent,
                before,
                items,
                ..
            } => {
                let at = self.place(parent, before)?;
                self.add(parent, at, items, 0, now)?;
            }
            // The hub knows the session, and adds it.
            TodoChange::Adopt { .. } => {}
            TodoChange::Edit {
                id,
                title,
                done_when,
                notes,
            } => {
                let title = title.map(|t| some(&t, "The title")).transpose()?;
                self.step(me, Act::Edit, id, now)?;
                let i = self.item(id)?;
                let text = |t: String| t.trim().to_owned();
                i.title = title.unwrap_or_else(|| i.title.clone());
                i.done_when = done_when.map_or_else(|| i.done_when.clone(), text);
                i.notes = notes.map_or_else(|| i.notes.clone(), text);
            }
            TodoChange::Mark { id, mark, within } => self.mark(id, mark, within, now)?,
            TodoChange::Move { id, parent, before } => self.shift(id, parent, before, now)?,
            TodoChange::Attach { id, target } => {
                self.tree.may(me, Act::Edit, id)?;
                let a = Attachment::read(&target);
                let a = a.ok_or_else(|| Refused::Bad("There is nothing to attach.".into()))?;
                self.attach(id, a, now)?;
            }
            TodoChange::Detach { id, link } => {
                self.step(me, Act::Edit, id, now)?;
                self.item(id)?.links.retain(|l| l.id != link);
            }
            TodoChange::Block { id, on, why } => {
                if on == 0 {
                    some(&why, "What it waits for")?;
                } else {
                    self.tree.may_wait(id, on)?;
                }
                self.step(me, Act::Block, id, now)?;
                let i = self.item(id)?;
                (i.waits, i.why) = (on, why.trim().to_owned());
            }
            TodoChange::Unblock { id } => drop(self.step(me, Act::Unblock, id, now)?),
            TodoChange::Agree { id } => {
                let i = self.tree.get(id).ok_or(Refused::NoSuch(id))?;
                let done = i.ask.clone().filter(|a| a.kind == AskKind::Done);
                self.step(me, Act::Agree, id, now)?;
                self.item(id)?.why = done.map(|a| a.text).unwrap_or_default();
            }
            TodoChange::Drop { id } => drop(self.step(me, Act::Drop, id, now)?),
            TodoChange::Reopen { id } => {
                self.step(me, Act::Reopen, id, now)?;
                self.open_above(id, now);
            }
            TodoChange::Remove { id } => {
                self.tree.may(me, Act::Remove, id)?;
                let span = self.tree.span(id).ok_or(Refused::NoSuch(id))?;
                self.tree.items.drain(span);
            }
            TodoChange::Accept {
                id,
                suggestion,
                mark,
            } => {
                let i = self.tree.get(id).ok_or(Refused::NoSuch(id))?;
                let s = i.suggestions.iter().find(|s| s.id == suggestion).cloned();
                let s = s.ok_or_else(|| Refused::Bad("That suggestion is gone.".into()))?;
                let parent = i.parent;
                let at = self.tree.span(id).map_or(0, |s| s.end);
                let new = TodoNew {
                    title: s.title,
                    done_when: s.done_when,
                    notes: s.notes,
                    mark: mark.unwrap_or(FOLLOW_UPS_ARE),
                    items: Vec::new(),
                };
                self.add(parent, at, vec![new], id, now)?;
                self.item(id)?.suggestions.retain(|s| s.id != suggestion);
            }
            TodoChange::Dismiss { id, suggestion } => {
                self.item(id)?.suggestions.retain(|s| s.id != suggestion);
            }
            TodoChange::Show { id, on } => self.item(id)?.shown = on,
        }
        Ok(())
    }

    fn mark(&mut self, id: u64, mark: Mark, within: bool, now: u64) -> Result<(), Refused> {
        let mut all = vec![id];
        if within {
            let span = self.tree.span(id).ok_or(Refused::NoSuch(id))?;
            let inner = self.tree.items[span].iter().skip(1).map(|i| i.id);
            all.extend(inner);
            // What is in it first, since it can't be thought out before they are.
            if mark != Mark::Incomplete {
                all.reverse();
            }
        }
        for i in all {
            let r = self.tree.may_mark(i, mark);
            match r {
                Ok(()) => {
                    let it = self.item(i)?;
                    (it.mark, it.changed) = (mark, now);
                }
                Err(e) if i == id => return Err(e),
                Err(_) => {}
            }
        }
        Ok(())
    }

    fn shift(&mut self, id: u64, parent: u64, before: u64, now: u64) -> Result<(), Refused> {
        self.tree.may_move(id, parent)?;
        if before == id {
            return Ok(());
        }
        self.place(parent, before)?;
        let span = self.tree.span(id).ok_or(Refused::NoSuch(id))?;
        let mut rows: Vec<_> = self.tree.items.drain(span).collect();
        if let Some(i) = rows.first_mut() {
            (i.parent, i.changed) = (parent, now);
        }
        let at = self.place(parent, before)?;
        self.tree.items.splice(at..at, rows);
        if self.tree.get(id).is_some_and(|i| !i.progress.over()) {
            self.open_above(id, now);
        }
        Ok(())
    }

    /// One that is there already stays as it is.
    fn attach(&mut self, id: u64, mut a: Attachment, now: u64) -> Result<(), Refused> {
        let i = self.item(id)?;
        if !i.links.iter().any(|l| l.target == a.target) {
            a.id = i.links.iter().map(|l| l.id).max().unwrap_or(0) + 1;
            i.links.push(a);
            i.changed = now;
        }
        Ok(())
    }

    /// Does what the agent at `id` says, and gives the words that it hears back.
    pub fn call(&mut self, id: u64, c: TodoCall, now: u64) -> Result<String, Refused> {
        let me = Actor::Agent;
        let here = |e| {
            match e {
            Refused::NotNow(..) => Refused::Bad(
                "You aren't at work on this item now, the user only talks with you about it. They say when it is begun.".into(),
            ),
            e => e,
        }
        };
        self.tree.may(me, Act::Keep, id).map_err(here)?;
        let mut said = Vec::new();
        if let Some(steps) = c.steps {
            let i = self.item(id)?;
            if steps.len() > PLENTY {
                return Err(Refused::Bad(format!(
                    "Those are too many steps. Keep to the {PLENTY} that say most."
                )));
            }
            (i.steps, i.changed) = (steps, now);
            said.push("Your steps are kept.".to_owned());
        }
        for l in c.links {
            match Attachment::read(&l).filter(|_| l.contains("://")) {
                Some(a) => {
                    let name = a.name.clone();
                    self.attach(id, a, now)?;
                    said.push(format!("{name} is attached."));
                }
                None => return Err(Refused::Bad(format!("{l} isn't an address."))),
            }
        }
        if let Some(f) = c.follow_up {
            said.push(self.follow_up(id, f, now)?);
        }
        if let Some(done) = c.done {
            let ask = TodoAsk {
                kind: AskKind::Done,
                text: done,
                ..TodoAsk::default()
            };
            self.ask(id, me, ask, now)?;
            said.push("The user looks at it, and says whether it is done. End your turn now, in a sentence or two.".to_owned());
        }
        Ok(said.join(" "))
    }

    fn follow_up(&mut self, id: u64, f: TodoNew, now: u64) -> Result<String, Refused> {
        self.tree.may(Actor::Agent, Act::FollowUp, id)?;
        let i = self.tree.get(id).ok_or(Refused::NoSuch(id))?;
        let (parent, end) = (i.parent, self.tree.span(id).map_or(0, |s| s.end));
        let mine = || self.tree.items.iter().filter(|o| o.from == id);
        let same = |t: &str| t.eq_ignore_ascii_case(&f.title);
        if mine().any(|o| same(&o.title)) || i.suggestions.iter().any(|s| same(&s.title)) {
            return Ok("That is written down already.".into());
        }
        if mine().count() + i.suggestions.len() >= PLENTY {
            return Err(Refused::Bad(
                "That is enough for later. Tell the user in your answer.".into(),
            ));
        }
        if !self.tree.takes_follow_ups(id) {
            let i = self.item(id)?;
            let last = i.suggestions.iter().map(|s| s.id).max().unwrap_or(0);
            i.suggestions.push(Suggestion {
                id: last + 1,
                title: f.title,
                done_when: f.done_when,
                notes: f.notes,
            });
            i.changed = now;
            return Ok("It is suggested to the user, who decides. Go on with your item.".into());
        }
        // Behind those that it thought of before.
        let after = { mine() }
            .filter(|o| o.parent == parent)
            .filter_map(|o| self.tree.span(o.id))
            .map(|s| s.end)
            .max();
        let new = TodoNew {
            mark: FOLLOW_UPS_ARE,
            items: Vec::new(),
            ..f
        };
        let at = after.unwrap_or(end).max(end);
        self.add(parent, at, vec![new], id, now)?;
        Ok("It is written down for later. Don't do it now, and go on with your item.".into())
    }

    /// Lets everything stand as it has to after a change: what waited for something that is done
    /// goes on, and an item with nothing left in it wants to be looked at.
    pub fn settle(&mut self, now: u64) {
        // Each round can only settle those a level higher.
        for _ in 0..=self.tree.items.len() {
            let before = self.tree.clone();
            let ids: Vec<_> = self.tree.items.iter().map(|i| i.id).collect();
            for id in ids {
                self.settle_one(id, now);
            }
            if self.tree == before {
                return;
            }
        }
    }

    fn settle_one(&mut self, id: u64, now: u64) {
        let h = Actor::Harness;
        let t = &self.tree;
        let Some(i) = t.get(id) else { return };
        let gone = |id: u64| id != 0 && t.get(id).is_none();
        let (no_parent, no_source) = (gone(i.parent), gone(i.from));
        let waits_for = t.get(i.waits).map(|w| (w.progress, w.title.clone()));
        let waits = i.progress == Progress::Blocked && i.waits != 0;
        let stands_in = |a: &TodoItem| a.progress.over() || a.progress == Progress::Blocked;
        let off = matches!(i.progress, Progress::Working | Progress::NeedsYou)
            && t.above(id).any(stands_in);
        let all_over = t.all_over(id);
        let within = t.children(id).count();
        let looks = i.ask.as_ref().is_some_and(|a| a.kind == AskKind::Done);
        let again = i.progress == Progress::NeedsYou
            && looks
            && within > 0
            && t.children(id).any(|c| !c.progress.over());
        if let Ok(i) = self.item(id) {
            if no_parent {
                i.parent = 0;
            }
            if no_source {
                i.from = 0;
            }
        }
        match waits_for {
            None | Some((Progress::Done, _)) if waits => {
                let _ = self.step(h, Act::Unblock, id, now);
            }
            Some((Progress::Dropped, title)) if waits => {
                let why = format!("\"{title}\" was dropped");
                if let Ok(i) = self.item(id) {
                    i.why = why;
                }
            }
            _ => {}
        }
        if off || again {
            let _ = self.step(h, Act::PutOff, id, now);
        } else if all_over {
            let ask = TodoAsk {
                kind: AskKind::Done,
                text: format!("All {} in it are done.", count(within)),
                ..TodoAsk::default()
            };
            let _ = self.ask(id, h, ask, now);
        }
    }
}

fn flatten(
    rows: &mut Vec<TodoItem>,
    last: &mut u64,
    parent: u64,
    new: Vec<TodoNew>,
    from: u64,
    now: u64,
) -> Result<(), Refused> {
    for n in new {
        *last += 1;
        let id = *last;
        rows.push(TodoItem {
            id,
            parent,
            title: some(&n.title, "The title")?,
            done_when: n.done_when.trim().to_owned(),
            notes: n.notes.trim().to_owned(),
            mark: n.mark,
            from,
            created: now,
            changed: now,
            ..TodoItem::default()
        });
        flatten(rows, last, id, n.items, 0, now)?;
    }
    Ok(())
}
