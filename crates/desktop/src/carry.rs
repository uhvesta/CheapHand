//! Sessions that go to another machine: picked from the menu, let go of on a machine, or by `/move`.
//! What goes is shown in the conversation in view, and how far it is as well.

use cheaphand_client::{Arrived, NotMoved};
use cheaphand_protocol::{AboutChange, Haul, Leg, Take};
use cheaphand_view::{CarryPick, CarryWish, Pick, Target};
use tca::Effect;

use crate::desk::{Action, Desk, Desking};
use crate::machines::short;
use crate::tree::Reach;

/// What there is to do about one.
#[derive(Debug, Clone, PartialEq)]
pub enum Carrying {
    /// The user picks where to.
    Where(String),
    /// To this machine, and there under that session if one is named.
    To {
        session: String,
        machine: String,
        under: String,
    },
    /// It went, and this is what stayed.
    Gone(String),
    Weighed(u64, Box<Result<Haul, String>>),
    Leg(u64, Leg),
    Done(u64, Box<Haul>, Result<Arrived, NotMoved>),
}

impl Desk {
    /// Where a session of the machine `on` can go.
    fn targets(&self, on: &str) -> Vec<Target> {
        let all = self.machines.iter().filter(|m| m.name != on);
        let all = all.map(|m| Target {
            name: m.name.clone(),
            short: short(&m.name),
            why: (m.state != Reach::Up).then(|| m.why.clone()),
        });
        let own = (!on.is_empty()).then(Target::default);
        all.chain(own).collect()
    }

    /// Whether there is another machine, and the user has turned moving on.
    pub fn can_move(&self) -> bool {
        !self.machines.is_empty() && self.looks("move_sessions") == "true"
    }

    /// The names of all machines, for what is let go of on one.
    pub fn landings(&self) -> Vec<String> {
        if !self.can_move() {
            return Vec::new();
        }
        let all = self.machines.iter().map(|m| m.name.clone());
        std::iter::once(String::new()).chain(all).collect()
    }

    /// The conversation, where the user sees what is asked.
    fn show_talk(&mut self) {
        self.palette = None;
        (self.archive, self.settings) = (None, None);
        self.plan.inbox = false;
    }

    /// The sessions are on that machine now, which its list says only later.
    fn arrived(&mut self, h: &Haul, cwd: &str) {
        let ids = h.going.sessions.iter().map(|s| s.id.as_str());
        let ids: Vec<&str> = ids.collect();
        let twice =
            |s: &cheaphand_protocol::SessionEntry| s.host == h.to && ids.contains(&s.id.as_str());
        self.sessions.retain(|s| !twice(s));
        for s in self
            .sessions
            .iter_mut()
            .filter(|s| ids.contains(&s.id.as_str()))
        {
            h.to.clone_into(&mut s.host);
            s.open = false;
            if s.id == h.take.session {
                cwd.clone_into(&mut s.cwd);
            }
        }
        self.listed += 1;
    }
}

impl Desking {
    pub(crate) fn with_carry(&self, d: &mut Desk, it: Carrying) -> Effect<Action> {
        match it {
            Carrying::Where(session) => {
                d.show_talk();
                let all = d.targets(&d.host_of(&session));
                d.in_view_mut().chat.targets_are(&session, "", &all);
            }
            Carrying::To {
                session,
                machine,
                under,
            } => {
                let to = if machine.is_empty() {
                    "This computer".to_owned()
                } else {
                    short(&machine)
                };
                if d.host_of(&session) == machine {
                    d.in_view_mut().chat.flash(format!(
                        "The session is on {} already.",
                        to.replace("This", "this")
                    ));
                } else if !d.is_up(&machine) {
                    d.in_view_mut().chat.flash(format!("{to} isn't there now."));
                } else {
                    d.show_talk();
                    d.lands_under = (!under.is_empty()).then(|| (session.clone(), under));
                    let take = Take {
                        session,
                        ..Take::default()
                    };
                    d.in_view_mut().chat.weigh(take, &machine);
                }
            }
            Carrying::Gone(session) => {
                d.show_talk();
                let went = d.about(&session).went.clone().unwrap_or_default();
                let pick = CarryPick::Gone {
                    title: d.title_of(&session),
                    session,
                    to: went.to,
                };
                d.in_view_mut().chat.pick(Pick::Carry(pick));
            }
            Carrying::Weighed(talk, h) => {
                let id = d.talk(talk).map_or(d.front, |t| t.id);
                if let Some(t) = d.talk_mut(id) {
                    t.chat.weighed(*h);
                }
            }
            Carrying::Leg(talk, l) => {
                if let Some(t) = d.talk_mut(talk) {
                    t.chat.leg(&l);
                }
            }
            Carrying::Done(talk, h, r) => return self.carried(d, talk, &h, r),
        }
        Effect::none()
    }

    /// Does what a conversation wants for it.
    pub(crate) fn wants_carry(&self, d: &mut Desk, talk: u64, w: CarryWish) -> Effect<Action> {
        let server = self.world.server.clone();
        match w {
            CarryWish::Where { session, words } => {
                let all = d.targets(&d.host_of(&session));
                if let Some(t) = d.talk_mut(talk) {
                    t.chat.targets_are(&session, &words, &all);
                }
                Effect::none()
            }
            CarryWish::Weigh { take, to } => {
                let answer = server.weigh(&d.host_of(&take.session), &to, take);
                Effect::future(async move {
                    Action::Carry(Carrying::Weighed(talk, Box::new(answer.await)))
                })
            }
            CarryWish::Go(h) => Effect::run(move |tell| server.carry(talk, *h, tell)),
            CarryWish::Stop => {
                server.stop_carry();
                Effect::none()
            }
        }
    }

    fn carried(
        &self,
        d: &mut Desk,
        talk: u64,
        h: &Haul,
        r: Result<Arrived, NotMoved>,
    ) -> Effect<Action> {
        let under = d.lands_under.take().filter(|u| u.0 == h.take.session);
        let (r, cwd) = match r {
            Ok(a) => (Ok(a.notes), a.cwd),
            Err(NotMoved::Stopped) => (Err(None), String::new()),
            Err(NotMoved::Failed(why)) => (Err(Some(why)), String::new()),
        };
        let there = r.is_ok();
        if there {
            d.arrived(h, &cwd);
        }
        let said = d.talk_mut(talk).and_then(|t| t.chat.carried(r));
        if !there {
            return Effect::none();
        }
        // Whoever has one of them open goes along; what was written there stays in the box.
        let went = |t: &crate::desk::Talk| {
            t.chat.host == h.from && { h.going.sessions.iter() }.any(|s| s.id == t.chat.session)
        };
        let open: Vec<_> = { d.talks.iter() }
            .filter(|t| went(t))
            .map(|t| (t.id, t.chat.session.clone(), t.chat.message().into_owned()))
            .collect();
        let front = d.front;
        for (id, session, draft) in open {
            let shows = id == front;
            if let Some(t) = d.talk_mut(id) {
                // It is closed there, so there is nothing to leave.
                t.chat.session.clear();
            }
            self.shut(d, id);
            if shows || !draft.is_empty() {
                let own = if session == h.take.session {
                    cwd.as_str()
                } else {
                    ""
                };
                self.go(d, &session, own);
                if let Some(said) = said.clone().filter(|_| session == h.take.session) {
                    d.in_view_mut().chat.say_later(said);
                }
                if !draft.is_empty() {
                    d.in_view_mut().chat.fill(&draft);
                }
            }
        }
        let mut all = vec![self.list_all(d)];
        if let Some((session, parent)) = under {
            let change = AboutChange::Move { parent };
            all.push(self.act(d, Action::Change { session, change }));
        }
        Effect::merge(all)
    }
}
