//! What a planning chat proposes, as its user ticks and changes it before it goes into the tree.

use cheaphand_protocol::{ItemChange, Proposal, Proposed};

/// A proposal with what its user made of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picks {
    /// As the agent made it, by which one is told from another.
    pub of: Proposal,
    pub now: Proposal,
    /// Whether the title and the outcome of the item itself are to change.
    pub own: bool,
    pub on: Vec<bool>,
}

impl Picks {
    /// All of it is ticked to begin with.
    pub fn new(of: &Proposal) -> Self {
        Self {
            of: of.clone(),
            now: of.clone(),
            own: Self::changes_own(of),
            on: vec![true; of.items.len()],
        }
    }

    fn changes_own(p: &Proposal) -> bool {
        !p.title.is_empty() || !p.outcome.is_empty()
    }

    /// Whether it says something of the item itself, and not only what is to go under it.
    pub fn has_own(&self) -> bool {
        Self::changes_own(&self.of)
    }

    /// How deep one stands below the item that is planned, from 0.
    pub fn deep(&self, at: usize) -> usize {
        let above = |i: usize| self.now.items.get(i)?.under.filter(|u| *u < i);
        std::iter::successors(above(at), |i| above(*i)).count()
    }

    /// Ticks one or takes the tick away, with all that stand under it.
    pub fn turn(&mut self, at: usize) {
        let Some(on) = self.on.get(at).map(|on| !on) else {
            return;
        };
        self.on[at] = on;
        let deep = self.deep(at);
        for i in at + 1..self.on.len() {
            if self.deep(i) <= deep {
                break;
            }
            self.on[i] = on;
        }
    }

    /// How many are ticked.
    pub fn count(&self) -> usize {
        self.on.iter().filter(|on| **on).count()
    }

    /// What is ticked. One whose place was under another that isn't goes to where that was.
    pub fn taken(&self) -> Proposal {
        let mut out = Proposal::default();
        if self.own {
            out.title.clone_from(&self.now.title);
            out.outcome.clone_from(&self.now.outcome);
        }
        let mut places: Vec<Option<usize>> = Vec::new();
        for (i, on) in self.now.items.iter().zip(&self.on) {
            let under = i.under.and_then(|u| places.get(u).copied().flatten());
            if *on {
                out.items.push(Proposed { under, ..i.clone() });
                places.push(Some(out.items.len() - 1));
            } else {
                places.push(under);
            }
        }
        out
    }

    /// The change that takes it.
    pub fn accept(&self, ready: bool) -> ItemChange {
        ItemChange::Accept {
            proposal: self.taken(),
            ready,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picks() -> Picks {
        let one = |title: &str, under| Proposed {
            title: title.into(),
            outcome: format!("{title} works"),
            under,
        };
        Picks::new(&Proposal {
            outcome: "all pay".into(),
            items: vec![
                one("a", None),
                one("b", Some(0)),
                one("c", Some(1)),
                one("d", Some(0)),
                one("e", None),
            ],
            ..Proposal::default()
        })
    }

    fn shape(p: &Proposal) -> Vec<(&str, Option<usize>)> {
        { p.items.iter() }
            .map(|i| (i.title.as_str(), i.under))
            .collect()
    }

    #[test]
    fn what_is_ticked_keeps_its_place() {
        let mut p = picks();
        assert_eq!((p.has_own(), p.own, p.count()), (true, true, 5));
        assert_eq!(
            (0..5).map(|i| p.deep(i)).collect::<Vec<_>>(),
            [0, 1, 2, 1, 0]
        );
        assert_eq!(p.taken(), p.of);
        p.turn(1);
        assert_eq!(p.on, [true, false, false, true, true]);
        p.turn(2);
        assert_eq!(
            shape(&p.taken()),
            [("a", None), ("c", Some(0)), ("d", Some(0)), ("e", None)]
        );
        p.turn(0);
        assert_eq!(shape(&p.taken()), [("e", None)], "with all under it");
        p.own = false;
        assert_eq!(p.taken().outcome, "");
    }
}
