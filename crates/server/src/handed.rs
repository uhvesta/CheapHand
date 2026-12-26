//! Sessions that agents handed something off to. While one works for another it has no engine of its
//! own: what happens in it comes from that one's, and what is said to it goes there. Once it has given
//! its result it is a session like any other for whoever opens it.

use std::time::Duration;

use cheaphand_core::{
    Errand, HANDED, Start, Word, conversation_path, load_about, load_session, rules_above,
    sends_of, take_away, why_kept, with_handed,
};
use cheaphand_protocol::{Command, Event, Happened, RpcError, Verdict};
use tokio::sync::mpsc;

use crate::hub::{Hub, Note};
use crate::live::{Live, is_theirs, says};
use crate::tree;

/// How long it isn't tidied up again.
const TIDY: Duration = Duration::from_secs(1);

/// Whose engine such a session is on.
pub(crate) struct Handed {
    /// The session with the engine, and the call there that this one began with.
    pub main: String,
    pub call: String,
    /// The one that handed it off: that same one, or another that was handed off itself.
    pub by: String,
    /// That engine is letting go of it.
    pub leaves: bool,
}

/// How much of the end of a conversation an agent gets that asks what was said last.
const END: usize = 3000;

/// The end of a conversation, from the beginning of what somebody said.
fn end_of(text: &str) -> &str {
    if text.len() <= END {
        return text;
    }
    let from = text.ceil_char_boundary(text.len() - END);
    let end = &text[from..];
    end.find("\n\n").map_or(end, |at| &end[at + 2..])
}

impl Hub {
    fn handed(&self, id: &str) -> Option<&Handed> {
        self.live.get(id)?.handed.as_ref()
    }

    /// The session that the call `call` of an agent began, while it is on the engine of `main`.
    fn handed_by(&self, main: &str, call: &str) -> Option<String> {
        let is = |h: &Handed| h.main == main && h.call == call;
        let mut all = self.live.iter();
        all.find_map(|(id, l)| l.handed.as_ref().filter(|h| is(h)).map(|_| id.clone()))
    }

    /// Those that handed this one off, the nearest first and the one with the engine last.
    pub(crate) fn above(&self, id: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let Some(main) = self.handed(id).map(|h| h.main.clone()) else {
            return out;
        };
        let mut at = id;
        while let Some(h) = self.handed(at) {
            at = &h.by;
            out.push(h.by.clone());
        }
        // One between them may be on an engine of its own by now.
        if at != main {
            out.push(main);
        }
        out
    }

    /// Which session something happened in that came from the engine of `session`, and what as it is
    /// seen there. Those above it that show it have it by then.
    pub(crate) fn sort_out(&mut self, session: String, h: Happened) -> (String, Happened) {
        let of = h.agent.as_ref().and_then(|c| self.handed_by(&session, c));
        let within = of.clone().unwrap_or_else(|| session.clone());
        if let Event::Child {
            call,
            child,
            title,
            handed: true,
        } = &h.event
        {
            self.is_handed_off(&session, &within, call, child, title);
        }
        let Some(own) = of else { return (session, h) };
        // It goes back to where they asked for it.
        if let Event::TakenBack { to, .. } = &h.event
            && let Some(l) = self.live.get_mut(&own)
            && let Some(at) = l.from_above.iter().position(|(who, _)| who == to)
        {
            return (l.from_above.remove(at).1, h);
        }
        if h.event.shows_above() {
            for up in self.above(&own) {
                if let Some(l) = self.live.get_mut(&up) {
                    l.remember(&h);
                }
                self.publish(&up, &h);
            }
        }
        let h = Happened {
            agent: None,
            event: h.event,
        };
        (own, h)
    }

    fn is_handed_off(&mut self, main: &str, by: &str, call: &str, child: &str, title: &str) {
        let Some(l) = self.live.get(main) else { return };
        // Both ways to it lead through that engine.
        let mut l = Live::new(
            l.cwd.clone(),
            mpsc::unbounded_channel().0,
            mpsc::unbounded_channel().0,
            l.env.clone(),
        );
        (l.commands, l.made) = (None, true);
        l.handed = Some(Handed {
            main: main.to_owned(),
            call: call.to_owned(),
            by: by.to_owned(),
            leaves: false,
        });
        l.told();
        let text = title.to_owned();
        l.remember(&Event::Title { text }.into());
        self.live.insert(child.to_owned(), l);
        self.announce();
    }

    /// The engines that have to stay for what was handed off there, though nobody looks at them.
    pub(crate) fn needed(&self) -> Vec<String> {
        let needs = |id: &str, l: &Live| l.working() || self.is_watched(id) || !l.open();
        let all = self.live.iter();
        let all = all.filter_map(|(id, l)| l.handed.as_ref().filter(|_| needs(id, l)));
        all.map(|h| h.main.clone()).collect()
    }

    /// Whether this one or another that it handed something off to is in `ids`.
    pub(crate) fn has_under<'a>(
        &self,
        id: &str,
        mut ids: impl Iterator<Item = &'a String>,
    ) -> bool {
        ids.any(|i| i == id || self.above(i).iter().any(|up| up == id))
    }

    /// Whoever opens one that has given its result goes on with it by an engine of its own. Where
    /// somebody watched it work, others join them.
    pub(crate) fn opens_handed(&mut self, id: &str) {
        let idle = self.live.get(id).is_some_and(|l| !l.working());
        if idle && !self.is_watched(id) {
            self.release(id);
        }
    }

    /// Has the engine let go of a session that works there no more.
    pub(crate) fn release(&mut self, id: &str) {
        let h = self.live.get_mut(id).and_then(|l| l.handed.as_mut());
        let Some(h) = h.filter(|h| !h.leaves) else {
            return;
        };
        h.leaves = true;
        let main = h.main.clone();
        let session = id.to_owned();
        self.tell(&main, Word::Release { session });
    }

    /// Lets a session end, or go to an engine of its own.
    pub(crate) fn shut(&mut self, id: &str) {
        if self.handed(id).is_some() {
            return self.release(id);
        }
        if let Some(l) = self.live.get_mut(id) {
            l.commands = None;
        }
    }

    /// The engine has let go of a session, or is over itself.
    pub(crate) fn is_let_go(&mut self, id: &str) {
        let Some(l) = self.live.get(id).filter(|l| l.handed.is_some()) else {
            return;
        };
        let (working, open) = (l.working(), l.open());
        let mut says = |event: Event| {
            self.take(Note::Happened {
                session: id.to_owned(),
                h: event.into(),
            });
        };
        if working {
            says(Event::Idle { aborted: true });
        }
        if open {
            says(Event::Stopped);
        }
        self.take(Note::Ended {
            session: id.to_owned(),
        });
    }

    /// The engine of `main` is over, and with it all that worked there.
    pub(crate) fn all_let_go(&mut self, main: &str) {
        let all = self.live.iter();
        let on = all.filter(|(_, l)| l.handed.as_ref().is_some_and(|h| h.main == main));
        let on: Vec<_> = on.map(|(id, _)| id.clone()).collect();
        for id in on {
            self.is_let_go(&id);
        }
    }

    /// Passes on what a client says to a session, wherever that one's engine is.
    pub(crate) fn give(&mut self, peer: u64, id: &str, c: Command) -> Result<(), RpcError> {
        if is_theirs(&c) && self.live.get(id).is_some_and(|l| l.made) {
            tree::wrote(&self.s.home, id);
        }
        if let Command::Say { agent, .. } = &c
            && let Some(child) = self.handed_by(id, agent)
        {
            tree::wrote(&self.s.home, &child);
        }
        if let Command::Within { agent, command } = &c
            && matches!(**command, Command::TakeBack { .. })
            && let Some(child) = self.handed_by(id, agent)
            && let Some(l) = self.live.get_mut(&child)
        {
            l.from_above.push((peer, id.to_owned()));
        }
        let Some(l) = self.live.get_mut(id) else {
            return Err(RpcError::failed(format!("The session {id} isn't open.")));
        };
        let working = l.working();
        let Some(h) = &l.handed else {
            l.give(peer, c);
            return Ok(());
        };
        let (main, agent) = (h.main.clone(), h.call.clone());
        let c = match c {
            Command::Prompt { text, .. } if working => Command::Say { agent, text },
            Command::Abort if working => Command::Halt { agent },
            Command::TakeBack { .. } | Command::Unqueue { .. } | Command::Force if working => {
                Command::Within {
                    agent,
                    command: Box::new(c),
                }
            }
            Command::Abort => return Ok(()),
            Command::Answer { .. }
            | Command::Reply { .. }
            | Command::Say { .. }
            | Command::Within { .. }
            | Command::Report { .. }
            | Command::Halt { .. } => c,
            _ if working => {
                let why = format!(
                    "It works for \"{}\". Stop it there or wait until it is done.",
                    self.title_of(&main)
                );
                return Err(RpcError::failed(why));
            }
            c if says(&c) => {
                // The client opens it again and says it to the engine that it has then.
                l.late.push((peer, c));
                self.take(Note::Happened {
                    session: id.to_owned(),
                    h: Event::Stopped.into(),
                });
                self.release(id);
                return Ok(());
            }
            _ => {
                let why = "It has given its result. Your next message goes on with it by itself.";
                return Err(RpcError::failed(why));
            }
        };
        if let Some(l) = self.live.get_mut(&main) {
            l.give(peer, c);
        }
        Ok(())
    }

    /// Whether a turn that is over leaves something for the user to read: not in a session where
    /// nobody but another agent ever wrote.
    pub(crate) fn is_for_user(&self, id: &str) -> bool {
        self.handed(id).is_none() || load_about(&self.s.home, id).wrote
    }

    /// What `session.report` does for a session that isn't on the engine of the one that handed it
    /// off any more: the agent there hears what was said last. `None` where that engine does it.
    pub(crate) fn report(&mut self, session: &str, call: &str) -> Option<Result<(), RpcError>> {
        let child = if call.is_empty() {
            session.to_owned()
        } else if self.handed_by(session, call).is_some() || self.handed(session).is_some() {
            return None;
        } else {
            let mut all = cheaphand_core::list_sessions(&self.s.home).into_iter();
            all.find(|s| s.origin.how == HANDED && s.origin.call == call)?
                .id
        };
        Some(self.report_of(&child))
    }

    fn report_of(&mut self, child: &str) -> Result<(), RpcError> {
        let known = load_session(&self.s.home, child).filter(|s| s.origin.how == HANDED);
        let Some(s) = known else {
            return Err(RpcError::failed("No agent handed anything off to it."));
        };
        if let Some(h) = self.handed(child) {
            let (main, agent) = (h.main.clone(), h.call.clone());
            return self.give(0, &main, Command::Report { agent });
        }
        let last = self.last_words(child).ok_or_else(|| {
            RpcError::failed("What was said there can only be read once it has been opened again.")
        })?;
        let up = self.above(&s.origin.from);
        let to = up.last().unwrap_or(&s.origin.from).clone();
        self.wake(&to, None, None)?;
        if let Some(l) = self.live.get_mut(&to) {
            l.told();
        }
        let text = format!(
            "What you handed off as `{}` was gone on with, and now says:\n\n{last}",
            s.title
        );
        self.tell(&to, Word::Says { text });
        Ok(())
    }

    /// What was said last in a session, or the end of what was.
    fn last_words(&self, id: &str) -> Option<String> {
        let answer = |h: &Happened| match &h.event {
            Event::Answer { text } if h.agent.is_none() => Some(text.clone()),
            _ => None,
        };
        let log = self.live.get(id).map(Live::log);
        let last = log.and_then(|l| l.iter().rev().find_map(answer));
        last.or_else(|| {
            let all = std::fs::read_to_string(conversation_path(&self.s.home, id)).ok()?;
            Some(end_of(&all).trim().to_owned())
        })
    }

    /// Has a session open that somebody has something to say to.
    pub(crate) fn wake(
        &mut self,
        id: &str,
        env: Option<cheaphand_core::Env>,
        by: Option<&Errand>,
    ) -> Result<(), RpcError> {
        match self.live.get(id) {
            Some(l) if l.open() => return Ok(()),
            Some(_) => return Err(RpcError::failed("That session is closing. Try again.")),
            None => {}
        }
        let known = load_session(&self.s.home, id);
        let known = known.ok_or_else(|| RpcError::failed("That session is gone."))?;
        // One that an agent made and nobody took over may do no more than whoever wants something
        // of it now.
        let made = matches!(known.origin.how.as_str(), HANDED | "agent");
        let by = by.filter(|_| made && !load_about(&self.s.home, id).wrote);
        self.launch(Start {
            env: env.unwrap_or_else(|| self.env.clone()),
            cwd: known.cwd,
            resume: id.to_owned(),
            sessions: true,
            at_most: by.map(|e| e.permissions),
            ask: by.map(|e| e.rules_that(Verdict::Ask)).unwrap_or_default(),
            deny: by.map(|e| e.rules_that(Verdict::Deny)).unwrap_or_default(),
            ..Start::default()
        })?;
        Ok(())
    }

    /// Tells open sessions that others handed off what those forbid or ask about by now: all of
    /// them, or only this one.
    pub(crate) fn hold_handed(&self, only: Option<&str>) {
        let home = &self.s.home;
        let own = |l: &Live| l.made && l.beside.is_none() && l.handed.is_none();
        let all = self.live.iter();
        let all = all.filter(|(id, l)| own(l) && only.is_none_or(|o| o == *id));
        let all = all.filter_map(|(id, l)| Some((l, load_session(home, id)?.origin)));
        let all: Vec<_> = all.filter(|(_, o)| o.how == HANDED).collect();
        if all.is_empty() {
            return;
        }
        // After a rewind the one that handed it off is another session.
        let on = tree::goes_on(home);
        let now = |id: &str| {
            let to = on.get(id);
            let b = self.bounds_of(to.map_or(id, String::as_str));
            b.map(|b| b.rules.clone())
                .or_else(|| Some(load_session(home, to?)?.rules))
        };
        for (l, origin) in all {
            // One that has ended does nothing.
            let _ = l.words.send(Word::Above(rules_above(home, &origin, now)));
        }
    }

    /// Which open sessions can't be put away now.
    fn in_use(&self) -> Vec<String> {
        let all = self.live.iter().filter(|(id, l)| {
            let h = self.here(id, l);
            h.working || h.asks || self.is_watched(id)
        });
        all.map(|(id, _)| id.clone()).collect()
    }

    /// A turn is over in a session. If its user began it, they are done with what was handed off
    /// before that, so what they never touched goes to the archive.
    pub(crate) fn tidy(&mut self, session: &str) {
        let l = self.live.get_mut(session);
        let Some(began) = l.and_then(|l| l.began.take()) else {
            return;
        };
        self.untidy.push((session.to_owned(), began));
        self.tidy_up();
    }

    /// Does so for all that wait for it. That reads the whole tree, so it is done now and then.
    pub(crate) fn tidy_up(&mut self) {
        if self.untidy.is_empty() || self.tidies {
            return;
        }
        self.tidies = true;
        let (home, used) = (self.s.home.clone(), self.in_use());
        let (over, notes) = (std::mem::take(&mut self.untidy), self.notes.clone());
        tokio::spawn(async move {
            let tidy = move || tree::tidy(&home, &over, &used);
            if matches!(tokio::task::spawn_blocking(tidy).await, Ok(true)) {
                let _ = notes.send(Note::Changed);
            }
            tokio::time::sleep(TIDY).await;
            let _ = notes.send(Note::Tidied);
        });
    }

    /// Puts away what a session's agent asked for with a command.
    pub(crate) fn mind_away(&mut self, session: &str, h: &Happened) {
        if h.agent.is_some() || !matches!(h.event, Event::ToolEnd { .. } | Event::Idle { .. }) {
            return;
        }
        for id in take_away(&sends_of(&self.s.home, session)) {
            let done = match why_kept(&self.s.home, session, &id) {
                Some(why) => Err(why),
                None => match tree::archive(&self.s.home, &id, true, false, &self.in_use()) {
                    Ok(a) if a.busy.is_empty() => Ok(()),
                    Ok(_) => Err("it is at work, waits for the user or is open".to_owned()),
                    Err(e) => Err(e.message),
                },
            };
            match done {
                Ok(()) => self.announce(),
                Err(why) => {
                    let title = self.title_of(&id);
                    let text = format!("\"{title}\" wasn't put away: {why}.");
                    self.tell_agent(session, text);
                }
            }
        }
    }

    /// The agent of a session hears something with the next message.
    fn tell_agent(&mut self, session: &str, text: String) {
        let up = self.above(session);
        let to = up.last().map_or(session, String::as_str);
        self.tell(to, Word::Heard { text });
    }

    /// Those, with what was handed off from them and never touched, and the chats beside each.
    pub(crate) fn with_all(&self, ids: Vec<String>) -> Vec<String> {
        self.with_beside(with_handed(&self.s.home, ids))
    }
}
