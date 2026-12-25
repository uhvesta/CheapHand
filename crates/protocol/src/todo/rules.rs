//! Who may do what in the todo tree, and what stands where. All of it is here, and the server asks
//! here whatever an agent or a window wants.

use std::fmt;

use super::{Mark, Progress, TodoItem, TodoTree};

/// Nothing in a draft is begun either, ready as it may be.
pub const DRAFTS_HOLD_BACK: bool = true;

/// What an agent adds is this, whatever it says itself.
pub const FOLLOW_UPS_ARE: Mark = Mark::Draft;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Actor {
    Person,
    /// The agent at work on the item, and on no other.
    Agent,
    /// The server itself, by what happens.
    Harness,
}

/// What can be done to an item, or because of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Act {
    /// An agent begins it, or goes on.
    Begin,
    /// The agent keeps its steps, or adds a link.
    Keep,
    Ask,
    /// Something for later, that comes of the work.
    FollowUp,
    SayDone,
    /// The work ended without that, and what now is for the person to say.
    End,
    /// The work is put off, and goes on when its turn comes.
    PutOff,
    Add,
    Edit,
    Mark,
    Move,
    Block,
    Unblock,
    Agree,
    Drop,
    Reopen,
    Remove,
}

impl Act {
    pub const ALL: [Self; 17] = [
        Self::Begin,
        Self::Keep,
        Self::Ask,
        Self::FollowUp,
        Self::SayDone,
        Self::End,
        Self::PutOff,
        Self::Add,
        Self::Edit,
        Self::Mark,
        Self::Move,
        Self::Block,
        Self::Unblock,
        Self::Agree,
        Self::Drop,
        Self::Reopen,
        Self::Remove,
    ];
}

/// Whether it is theirs to do at all.
pub const fn allowed(by: Actor, act: Act) -> bool {
    match by {
        Actor::Agent => matches!(act, Act::Keep | Act::Ask | Act::FollowUp | Act::SayDone),
        Actor::Harness => matches!(
            act,
            Act::Begin | Act::Ask | Act::SayDone | Act::End | Act::PutOff | Act::Unblock
        ),
        Actor::Person => !matches!(
            act,
            Act::Keep | Act::Ask | Act::FollowUp | Act::SayDone | Act::End
        ),
    }
}

/// Where an item stands after that, or `None` if it can't be done to one that stands there.
pub const fn next_state(at: Progress, act: Act) -> Option<Progress> {
    use Progress::{Blocked, Done, Dropped, NeedsYou, Open, Working};
    Some(match (act, at) {
        // One that is over stays as it is until the person opens it again.
        (Act::Begin, Open | NeedsYou | Working) => Working,
        (Act::Keep | Act::FollowUp, Working | NeedsYou) => at,
        (Act::Ask | Act::SayDone, Working | NeedsYou) => NeedsYou,
        // Those in it are all over, which is the harness's to see.
        (Act::SayDone, Open) => NeedsYou,
        (Act::End, Working) => NeedsYou,
        (Act::PutOff, Working | NeedsYou) => Open,
        (Act::Add | Act::Edit | Act::Move | Act::Remove, _) => at,
        // Under the hands of an agent its scope stays what it was.
        (Act::Mark, Working) => return None,
        (Act::Mark, _) => at,
        (Act::Block, Open | Working | NeedsYou | Blocked) => Blocked,
        (Act::Unblock, Blocked) => Open,
        (Act::Agree, Open | Working | NeedsYou | Blocked) => Done,
        (Act::Drop, Open | Working | NeedsYou | Blocked) => Dropped,
        (Act::Reopen, Done | Dropped) => Open,
        _ => return None,
    })
}

/// Why something isn't done, for whoever wanted it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    NoSuch(u64),
    /// That isn't theirs to do.
    NotTheirs(Act),
    /// Not to one that stands there.
    NotNow(Act, Progress),
    /// An incomplete spec only stands at the top or in another one, and `parent` isn't one.
    InDefined {
        title: String,
        parent: String,
    },
    /// What is in it isn't all thought out, such as `child`.
    HoldsIncomplete {
        title: String,
        child: String,
    },
    InItself,
    /// Each would wait for the other.
    InCircles,
    Bad(String),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSuch(id) => write!(f, "There is no item {id}. It may be gone."),
            Self::NotTheirs(_) => f.write_str("That is for the user to do."),
            Self::NotNow(Act::Mark, Progress::Working) => {
                f.write_str("An agent is at work on it. Stop it first.")
            }
            Self::NotNow(_, at) => {
                write!(
                    f,
                    "It can't be done to an item that is {}.",
                    at.label().to_lowercase()
                )
            }
            Self::InDefined { title, parent } => write!(
                f,
                "\"{title}\" can't be an incomplete spec there: \"{parent}\" isn't one, so what is in it is thought out too."
            ),
            Self::HoldsIncomplete { title, child } => write!(
                f,
                "\"{title}\" stays an incomplete spec as long as \"{child}\" in it is one."
            ),
            Self::InItself => f.write_str("An item can't be moved into itself."),
            Self::InCircles => f.write_str("They would wait for each other."),
            Self::Bad(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Refused {}

impl TodoTree {
    fn find(&self, id: u64) -> Result<&TodoItem, Refused> {
        self.get(id).ok_or(Refused::NoSuch(id))
    }

    /// Whether `by` may do that to an item, and where it stands then.
    ///
    /// # Errors
    /// Says why not.
    pub fn may(&self, by: Actor, act: Act, id: u64) -> Result<Progress, Refused> {
        let at = self.find(id)?.progress;
        if !allowed(by, act) {
            return Err(Refused::NotTheirs(act));
        }
        next_state(at, act).ok_or(Refused::NotNow(act, at))
    }

    /// Whether one that is called `title` can stand in `parent` with this mark.
    ///
    /// # Errors
    /// Says why not.
    pub fn may_stand(&self, title: &str, mark: Mark, parent: u64) -> Result<(), Refused> {
        if parent == 0 {
            return Ok(());
        }
        let p = self.find(parent)?;
        if mark == Mark::Incomplete && p.mark != Mark::Incomplete {
            return Err(Refused::InDefined {
                title: title.to_owned(),
                parent: p.title.clone(),
            });
        }
        Ok(())
    }

    /// # Errors
    /// Says why it can't be marked so.
    pub fn may_mark(&self, id: u64, mark: Mark) -> Result<(), Refused> {
        self.may(Actor::Person, Act::Mark, id)?;
        let i = self.find(id)?;
        self.may_stand(&i.title, mark, i.parent)?;
        let open = self.children(id).find(|c| c.mark == Mark::Incomplete);
        match open.filter(|_| mark != Mark::Incomplete) {
            Some(c) => Err(Refused::HoldsIncomplete {
                title: i.title.clone(),
                child: c.title.clone(),
            }),
            None => Ok(()),
        }
    }

    /// # Errors
    /// Says why it can't be moved there.
    pub fn may_move(&self, id: u64, parent: u64) -> Result<(), Refused> {
        self.may(Actor::Person, Act::Move, id)?;
        let i = self.find(id)?;
        if parent == id || self.above(parent).any(|a| a.id == id) {
            return Err(Refused::InItself);
        }
        self.may_stand(&i.title, i.mark, parent)
    }

    /// # Errors
    /// Says why it can't wait for that one.
    pub fn may_wait(&self, id: u64, on: u64) -> Result<(), Refused> {
        self.find(on)?;
        let kin = |a: u64, b: u64| a == b || self.above(a).any(|x| x.id == b);
        if kin(id, on) || kin(on, id) {
            return Err(Refused::InCircles);
        }
        let mut at = on;
        for _ in 0..self.items.len() {
            match self.get(at).map_or(0, |i| i.waits) {
                0 => return Ok(()),
                next if next == id => return Err(Refused::InCircles),
                next => at = next,
            }
        }
        Err(Refused::InCircles)
    }

    /// Why no agent takes an item that is open, in a few words; or `None` for one that is taken when
    /// its turn comes.
    pub fn held_back(&self, id: u64) -> Option<&'static str> {
        let i = self.get(id)?;
        if i.progress != Progress::Open {
            return Some("");
        }
        match i.mark {
            Mark::Incomplete => return Some("incomplete spec"),
            Mark::Draft => return Some("draft"),
            Mark::Ready => {}
        }
        let above = |f: &dyn Fn(&TodoItem) -> bool| self.above(id).any(f);
        if DRAFTS_HOLD_BACK && above(&|a| a.mark == Mark::Draft) {
            return Some("in a draft");
        }
        if above(&|a| a.progress == Progress::Dropped || a.progress == Progress::Done) {
            return Some("what it is in is over");
        }
        if above(&|a| a.progress == Progress::Blocked) {
            return Some("what it is in is blocked");
        }
        if self.children(id).next().is_some() {
            return Some("what is in it comes first");
        }
        i.done_when
            .trim()
            .is_empty()
            .then_some("say when it's done")
    }

    /// The first that an agent can begin, from top to bottom.
    pub fn first(&self) -> Option<u64> {
        let ids = self.items.iter().map(|i| i.id);
        { ids }.find(|id| self.held_back(*id).is_none())
    }

    /// Whether what an agent thought of while it was at `id` can stand beside that as an item. In an
    /// incomplete spec agents add nothing.
    pub fn takes_follow_ups(&self, id: u64) -> bool {
        let parent = self.get(id).and_then(|i| self.get(i.parent));
        parent.is_none_or(|p| p.mark != Mark::Incomplete)
    }

    /// An item with nothing left to do in it, which only waits for the person to agree.
    pub fn all_over(&self, id: u64) -> bool {
        let is = |i: &TodoItem| i.progress == Progress::Open && i.mark == Mark::Ready;
        let mut within = self.children(id).peekable();
        self.get(id).is_some_and(is) && within.peek().is_some() && within.all(|c| c.progress.over())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACTORS: [Actor; 3] = [Actor::Person, Actor::Agent, Actor::Harness];

    /// Every step from one state to another, and who takes it. Whoever changes a rule changes this.
    const STEPS: &str = "\
        Begin    PH  open:working working:working needs_you:working\n\
        Keep     A   working:working needs_you:needs_you\n\
        Ask      AH  working:needs_you needs_you:needs_you\n\
        FollowUp A   working:working needs_you:needs_you\n\
        SayDone  AH  open:needs_you working:needs_you needs_you:needs_you\n\
        End      H   working:needs_you\n\
        PutOff   PH  working:open needs_you:open\n\
        Add      P   *\n\
        Edit     P   *\n\
        Mark     P   open:open needs_you:needs_you blocked:blocked done:done dropped:dropped\n\
        Move     P   *\n\
        Block    P   open:blocked working:blocked needs_you:blocked blocked:blocked\n\
        Unblock  PH  blocked:open\n\
        Agree    P   open:done working:done needs_you:done blocked:done\n\
        Drop     P   open:dropped working:dropped needs_you:dropped blocked:dropped\n\
        Reopen   P   done:open dropped:open\n\
        Remove   P   *\n";

    fn name(p: Progress) -> String {
        serde_json::to_value(p).unwrap().as_str().unwrap().into()
    }

    #[test]
    fn every_step_and_who_takes_it() {
        let mut got = String::new();
        for act in Act::ALL {
            let who: String = { ACTORS.iter() }
                .filter(|a| allowed(**a, act))
                .map(|a| format!("{a:?}").remove(0))
                .collect();
            let all = Progress::ALL.map(|p| next_state(p, act).map(|n| (p, n)));
            let steps = if all.iter().all(|s| s.is_some_and(|(a, b)| a == b)) {
                "*".to_owned()
            } else {
                let step = |(a, b): &(Progress, Progress)| format!("{}:{}", name(*a), name(*b));
                all.iter().flatten().map(step).collect::<Vec<_>>().join(" ")
            };
            got.push_str(&format!("{:<8} {who:<3} {steps}\n", format!("{act:?}")));
        }
        assert_eq!(got, STEPS, "\n{got}");
    }

    /// Items by `title mark progress`, two spaces for each level.
    fn tree(text: &str) -> TodoTree {
        let mut t = TodoTree::default();
        let mut over: Vec<u64> = Vec::new();
        for (n, l) in text.lines().enumerate() {
            let depth = (l.len() - l.trim_start().len()) / 2;
            over.truncate(depth);
            let mut w = l.split_whitespace();
            let id = n as u64 + 1;
            t.items.push(TodoItem {
                id,
                parent: over.last().copied().unwrap_or(0),
                title: w.next().unwrap().into(),
                done_when: "it works".into(),
                mark: match w.next().unwrap() {
                    "i" => Mark::Incomplete,
                    "d" => Mark::Draft,
                    _ => Mark::Ready,
                },
                progress: match w.next().unwrap_or("open") {
                    "open" => Progress::Open,
                    p => serde_json::from_value(p.into()).unwrap(),
                },
                ..TodoItem::default()
            });
            over.push(id);
        }
        t
    }

    fn id(t: &TodoTree, title: &str) -> u64 {
        t.items.iter().find(|i| i.title == title).unwrap().id
    }

    #[test]
    fn an_incomplete_spec_only_stands_in_another_one() {
        let t = tree("a i\n  b i\n    c r\n  d r\n    e d\nf r\n  g r");
        let mark = |n: &str, m| t.may_mark(id(&t, n), m).map_err(|e| e.to_string());
        for (n, m, ok) in [
            ("a", Mark::Ready, false),
            ("b", Mark::Ready, true),
            ("b", Mark::Draft, true),
            ("d", Mark::Incomplete, true),
            ("e", Mark::Incomplete, false),
            ("e", Mark::Ready, true),
            ("f", Mark::Incomplete, true),
            ("g", Mark::Incomplete, false),
            ("g", Mark::Draft, true),
        ] {
            assert_eq!(mark(n, m).is_ok(), ok, "{n} as {m:?}: {:?}", mark(n, m));
        }
        let to = |n: &str, p: &str| {
            let p = if p.is_empty() { 0 } else { id(&t, p) };
            t.may_move(id(&t, n), p)
        };
        for (n, p, ok) in [
            ("b", "", true),
            ("b", "f", false),
            ("c", "f", true),
            ("d", "g", true),
            ("a", "c", false),
            ("a", "a", false),
        ] {
            assert_eq!(to(n, p).is_ok(), ok, "{n} into {p}: {:?}", to(n, p));
        }
        assert_eq!(to("a", "c"), Err(Refused::InItself));
        assert!(t.may_mark(99, Mark::Draft).is_err());
        let t = tree("a r working");
        assert!(t.may_mark(1, Mark::Draft).is_err(), "somebody is at it");
    }

    #[test]
    fn what_is_begun_and_what_is_held_back() {
        let t = tree(
            "a i\n  b r done\n  c d\n    d r\n  e i\n  f r needs_you\n  g r\n    h r blocked\n    i r\n    j r\nk r\n",
        );
        let why = |n: &str| t.held_back(id(&t, n));
        assert_eq!(why("a"), Some("incomplete spec"));
        assert_eq!(why("c"), Some("draft"));
        assert_eq!(why("d"), Some("in a draft"));
        assert_eq!(why("g"), Some("what is in it comes first"));
        assert_eq!((why("i"), why("k")), (None, None));
        assert_eq!(t.first(), Some(id(&t, "i")));
        let mut t = tree("a r\n  b r dropped\n  c r done\nd r");
        t.items[3].done_when = " ".into();
        assert!(t.all_over(1) && !t.all_over(4));
        assert_eq!(t.first(), None);
        assert_eq!(t.held_back(4), Some("say when it's done"));
        assert_eq!((t.count(1), t.count(4)), ((1, 1), (0, 0)));
    }

    #[test]
    fn waiting_goes_in_no_circles() {
        let mut t = tree("a r\n  b r\nc r\nd r");
        t.items[2].waits = 4;
        assert!(t.may_wait(1, 3).is_ok());
        for (a, b) in [(4, 3), (1, 2), (2, 1), (1, 1), (4, 9)] {
            assert!(t.may_wait(a, b).is_err(), "{a} for {b}");
        }
    }

    #[test]
    fn agents_add_nothing_to_an_incomplete_spec() {
        let t = tree("a i\n  b r\n    c r\nd r");
        let takes = |n: &str| t.takes_follow_ups(id(&t, n));
        assert_eq!((takes("b"), takes("c"), takes("d")), (false, true, true));
    }
}
