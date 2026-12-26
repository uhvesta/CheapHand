//! What was said and hasn't happened yet, in the order in which it is done: messages for the model's
//! next step, messages for the end of the turn, and slash commands.
//!
//! A message for the next step is given to the runtime at once, which puts it into the turn as soon
//! as the model can take it. Until then it can be added to or taken back, and whether that came in
//! time only the runtime knows. So each of the two is asked of it, and holds once it says so.
//!
//! Nothing overtakes a command. A message for the next step does overtake those for the end of the
//! turn, which is what the two are for.

use cheaphand_protocol::{Command, Event, Queued, Waits};
use serde_json::{Value, json};

use super::pills::Want;
use super::swap::Stage;
use super::{Ask, Core, Fx, aside, said};
use crate::between::read_from_other;
use crate::json::Json;
use crate::text::{first_line, images_in, without_pastes};
use crate::transcript::Item;

/// Who takes something back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Taker {
    to: u64,
    /// It only goes away, and nobody wants its text.
    quiet: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Line {
    all: Vec<Waiting>,
    /// After a stop or a failure what the user said stays, until they say something again.
    held: bool,
    /// A command of it is being done, and nothing goes on before that is over: its number, and the
    /// front end that does it, or 0.
    doing: Option<(u64, u64)>,
    /// Where what that command says goes.
    place: usize,
    /// As the front ends know it.
    told: (Vec<Queued>, bool),
    /// Counts what is said, to know what was last.
    count: u64,
    /// Those that went in while the runtime was asked to give them back, and may be out again.
    pulled: Vec<Pulled>,
    /// The user wants what waits to go now, and the runtime is still being told of some of it.
    forcing: bool,
    /// How much was said when the user stopped the turn. What came after that isn't held.
    stop: Option<u64>,
    /// One that the runtime had no name for yet was not looked for, so that is still to do.
    unsure: bool,
}

#[derive(Debug, Clone)]
struct Waiting {
    id: u64,
    /// When it was said, or added to.
    last: u64,
    /// It is done though the rest is held.
    free: bool,
    what: What,
}

#[derive(Debug, Clone)]
enum What {
    Say(Say),
    Do {
        line: String,
        /// Without any the front end `to` does it.
        then: Vec<Command>,
        to: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Part {
    text: String,
    /// What the user sees of it.
    shown: String,
}

/// A message.
#[derive(Debug, Clone, Default)]
pub(super) struct Say {
    parts: Vec<Part>,
    /// It is for the next step.
    soon: bool,
    /// The session whose agent sent it, and its title.
    from: Option<(String, String)>,
    /// Nobody typed it just now, such as one on a schedule.
    comes: bool,
    /// It stays by itself.
    alone: bool,
    /// Its first part waited already when the session was closed.
    waited: bool,
    given: Option<Given>,
    back: Option<Taker>,
}

/// A message that shows as said, though the runtime may still take it out of the conversation.
#[derive(Debug, Clone)]
struct Pulled {
    id: u64,
    to: Taker,
    /// Something that was added to it came back already.
    some: bool,
    text: String,
    shown: String,
}

/// A message that the runtime has and the model not yet.
#[derive(Debug, Clone, Default)]
struct Given {
    /// Its place among all that were given.
    no: u64,
    /// The runtime's name for it, once that is known.
    id: String,
    /// The runtime said that it has it.
    there: bool,
    prompt: String,
    /// How many parts are in it.
    parts: usize,
    /// So many are, and it reads like that, if the runtime takes what was added.
    adding: Option<(usize, String)>,
    taking: bool,
    /// What the harness said along with it.
    notices: Vec<String>,
}

impl Say {
    pub fn new(text: String) -> Self {
        // As in what a command writes.
        let text = text.replace('\0', "\u{FFFD}");
        let shown = text.clone();
        Self {
            parts: vec![Part { text, shown }],
            soon: true,
            ..Self::default()
        }
    }

    /// For the end of the turn.
    pub fn later(mut self) -> Self {
        self.soon = false;
        self
    }

    /// The agent gets this along with it.
    pub fn with(mut self, more: &str) -> Self {
        self.parts[0].text.push_str(more);
        self
    }

    /// The user sees this of it.
    pub fn shown(mut self, shown: String) -> Self {
        self.parts[0].shown = shown;
        self.alone = true;
        self
    }

    pub fn alone(mut self) -> Self {
        self.alone = true;
        self
    }

    pub fn by_itself(mut self) -> Self {
        self.comes = true;
        self
    }

    pub fn from(mut self, session: String, title: String) -> Self {
        self.from = Some((session, title));
        self
    }

    fn whole(&self, of: impl Fn(&Part) -> &str) -> String {
        joined(&self.parts, of)
    }

    /// Whether the user said it, who can take it back.
    fn is_own(&self) -> bool {
        !self.comes && self.from.is_none()
    }
}

fn joined(parts: &[Part], of: impl Fn(&Part) -> &str) -> String {
    parts.iter().map(of).collect::<Vec<_>>().join("\n")
}

impl Waiting {
    fn say(&self) -> Option<&Say> {
        match &self.what {
            What::Say(s) => Some(s),
            What::Do { .. } => None,
        }
    }

    fn say_mut(&mut self) -> Option<&mut Say> {
        match &mut self.what {
            What::Say(s) => Some(s),
            What::Do { .. } => None,
        }
    }

    /// The model or effort that is picked with it.
    fn model(&self) -> Option<(&String, &String)> {
        match &self.what {
            What::Do { then, .. } => match &then[..] {
                [Command::Model { id, effort }] => Some((id, effort)),
                _ => None,
            },
            What::Say(_) => None,
        }
    }

    /// Whether it can be done between two turns of an agent that goes on by itself.
    fn between(&self) -> bool {
        let What::Do { then, .. } = &self.what else {
            return false;
        };
        matches!(
            &then[..],
            [Command::Model { .. } | Command::Compact { show: false, .. }]
        )
    }

    fn shown(&self) -> String {
        match &self.what {
            What::Say(s) => s.whole(|p| &p.shown),
            What::Do { line, .. } => line.clone(),
        }
    }

    fn told(&self) -> Queued {
        let what = match (&self.what, self.model()) {
            (_, Some((model, effort))) => Waits::Model {
                model: model.clone(),
                effort: effort.clone(),
            },
            (What::Do { .. }, _) => Waits::Command,
            (What::Say(s), _) if s.soon => Waits::Step,
            (What::Say(_), _) => Waits::Message,
        };
        Queued {
            id: self.id,
            text: match self.say().and_then(|s| s.from.as_ref()) {
                Some((_, title)) => format!("From the session {title:?}: {}", self.shown()),
                None => self.shown(),
            },
            what,
            comes: self.say().is_some_and(|s| !s.is_own()),
        }
    }
}

/// How a command reads as the user would write it.
pub(super) fn written(c: &Command) -> String {
    let with = |name: &str, more: &str| format!("/{name} {more}").trim_end().to_owned();
    match c {
        Command::Model { id, effort } => with("model", &format!("{id} {effort}")),
        Command::Compact { with: w, .. } if !w.is_empty() => with("compact with", w),
        Command::Compact { from, to, .. } if !(from.is_empty() && to.is_empty()) => {
            "/compact part".to_owned()
        }
        Command::Compact { focus, .. } => with("compact", focus),
        Command::Uncompact { .. } => with("uncompact", ""),
        c => with(&c.to_params().0, ""),
    }
}

/// Whether `text` is `had`, or that with something added to it.
fn grew(text: &str, had: &str) -> bool {
    let more = text.strip_prefix(had);
    more.is_some_and(|m| m.is_empty() || m.starts_with("\n\n"))
}

impl Core {
    /// Whether something keeps a command that is about the conversation from being done now.
    fn is_held_up(&self) -> bool {
        self.busy
            || self.compacting
            || self.stage != Stage::None
            || self.model_asked > 0
            || self.has_given()
            || (!self.line.held && !self.line.all.is_empty())
    }

    /// What waits is done next by itself, so a turn that is over isn't the last one.
    pub fn goes_on_with_line(&self) -> bool {
        self.busy || (self.has_line() && !self.line.held)
    }

    /// Something that waits stands before what comes now, whatever that is.
    pub(super) fn has_line(&self) -> bool {
        !self.line.all.is_empty()
    }

    /// Something waits that comes next, and isn't held.
    pub(super) fn has_next(&self) -> bool {
        self.has_line() && !self.line.held
    }

    /// What the user or another session said and the model hasn't read, for whoever opens the session
    /// next. One that the user is just taking back is only theirs once they have it.
    pub(super) fn own_words(&self) -> Vec<String> {
        let own = self.line.all.iter().filter_map(Waiting::say);
        let own = own.filter(|s| !s.comes && s.back.is_none_or(|b| !b.quiet));
        own.map(|s| s.whole(|p| &p.text)).collect()
    }

    /// What the harness said along with those that the model hasn't read.
    pub(super) fn notices_given(&self) -> impl Iterator<Item = &String> {
        let given = self.line.all.iter().filter_map(Waiting::say);
        given
            .filter_map(|s| s.given.as_ref())
            .flat_map(|g| &g.notices)
    }

    /// Takes up what waited when the session was closed. After a stop it is `held` until the user says
    /// something.
    pub(super) fn waits_again(&mut self, words: Vec<String>, held: bool) {
        for text in words {
            let from = read_from_other(&text).map(|(title, t)| (title.to_owned(), t.to_owned()));
            let mut say = match from {
                Some((title, t)) => Say::new(text).shown(t).from(String::new(), title),
                None => {
                    let mut say = Say::new(text);
                    say.parts[0].shown = said(&say.parts[0].text);
                    say
                }
            };
            say.waited = true;
            self.stand(usize::MAX, What::Say(say));
            self.line.held = held;
        }
    }

    /// Leaves of each message that waited when the session was closed what `rest` says.
    pub(super) fn waits_less(&mut self, rest: impl Fn(&str) -> Option<String>) {
        self.line.all.retain_mut(|w| {
            let Some(s) = w.say_mut().filter(|s| s.waited) else {
                return true;
            };
            match rest(&s.parts[0].text) {
                None => {
                    s.parts.remove(0);
                    s.waited = false;
                }
                Some(left) if left != s.parts[0].text => {
                    s.parts[0].shown.clone_from(&left);
                    s.parts[0].text = left;
                }
                Some(_) => {}
            }
            !s.parts.is_empty()
        });
        self.line.held &= !self.line.all.is_empty();
    }

    pub(super) fn waits_already(&self, text: &str) -> bool {
        self.line.all.iter().any(|w| w.shown() == text)
    }

    /// A command that was given is being done, so what it does isn't put off again.
    pub(super) fn does_one(&self) -> bool {
        self.line.doing.is_some()
    }

    fn stand(&mut self, at: usize, what: What) -> usize {
        let at = at.min(self.line.all.len());
        self.line.count += 1;
        let w = Waiting {
            id: self.next_id(),
            last: self.line.count,
            free: false,
            what,
        };
        self.line.all.insert(at, w);
        at
    }

    /// Puts it before what is held, to be done in spite of that.
    fn put_free(&mut self, what: What) -> usize {
        let at = self.line.all.iter().take_while(|w| w.free).count();
        let at = self.stand(at, what);
        self.line.all[at].free = true;
        at
    }

    /// The first place behind all commands.
    fn behind_commands(&self) -> usize {
        let all = &self.line.all;
        all.iter()
            .rposition(|w| w.say().is_none())
            .map_or(0, |at| at + 1)
    }

    /// Tells the front ends what waits, if that is news.
    pub(super) fn tell_line(&mut self, fx: &mut Fx) {
        let list: Vec<_> = self.line.all.iter().map(Waiting::told).collect();
        let now = (list, self.line.held && !self.line.all.is_empty());
        if now != self.line.told {
            fx.events.push(Event::Queue {
                list: now.0.clone(),
                held: now.1,
            });
            self.line.told = now;
        }
    }

    // ------------------------------------------------------------ what comes in

    /// A message comes in: it goes to the model, or waits until it can.
    pub(super) fn say(&mut self, s: Say, now: u64, fx: &mut Fx) {
        if s.parts[0].text.trim().is_empty() {
            return;
        }
        let own = s.is_own();
        self.goes_by_itself &= !own;
        if self.line.doing.is_some_and(|d| d.1 == 0) {
            // The command that is being done says it.
            let mut s = s;
            s.alone = true;
            let at = self.stand(self.line.place, What::Say(s));
            self.line.all[at].free = self.line.held;
            self.line.place = at + 1;
        } else if let Some(at) = self.to_join(&s) {
            self.line.count += 1;
            let w = &mut self.line.all[at];
            w.last = self.line.count;
            if let Some(had) = w.say_mut() {
                had.parts.extend(s.parts);
            }
            self.line.held = false;
            self.bring_up(at, fx);
        } else if own {
            self.line.held = false;
            self.stand(usize::MAX, What::Say(s));
        } else if self.line.held {
            self.put_free(What::Say(s));
        } else {
            self.stand(usize::MAX, What::Say(s));
        }
        self.serve(now, fx);
    }

    /// The message that waits and that this one is added to.
    fn to_join(&self, s: &Say) -> Option<usize> {
        if s.alone || !s.is_own() {
            return None;
        }
        let from = self.behind_commands();
        // Behind a command they all wait for the same.
        let same = |o: &Say| o.soon == s.soon || from > 0 || !(self.busy || self.has_given());
        let all = &self.line.all[from..];
        let joins = |o: &Say| o.is_own() && !o.alone && same(o);
        let at = all.iter().rposition(|w| w.say().is_some_and(joins))?;
        // One that is being taken back may go in all the same, so this comes after it.
        let stays = all[at].say().is_some_and(|o| o.back.is_none());
        stays.then_some(from + at)
    }

    /// A slash command that is done once what was said before it is.
    pub(super) fn do_later(
        &mut self,
        line: String,
        then: Vec<Command>,
        to: u64,
        now: u64,
        fx: &mut Fx,
    ) {
        let what = What::Do { line, then, to };
        if self.line.held {
            // It doesn't wake what the user stopped.
            self.put_free(what);
        } else {
            self.stand(usize::MAX, what);
        }
        self.serve(now, fx);
    }

    /// Puts off a command about the conversation while something else has to come first. `false`
    /// where nothing does.
    pub(super) fn put_off(&mut self, c: &Command, now: u64, fx: &mut Fx) -> bool {
        if self.does_one() || !self.is_held_up() || self.opts.child {
            return false;
        }
        self.do_later(written(c), vec![c.clone()], 0, now, fx);
        true
    }

    /// Another model is picked. While a turn runs that waits, in place of one that was picked
    /// before; the one in use only takes that away. `false` where it can be changed now.
    pub(super) fn put_off_model(&mut self, id: &str, effort: &str, fx: &mut Fx) -> bool {
        if self.does_one() || self.opts.child {
            return false;
        }
        let at = self.line.all.iter().position(|w| w.model().is_some());
        let at = at.inspect(|at| drop(self.line.all.remove(*at)));
        let same = self.model == id && self.effort == effort;
        if same && self.model_asked == 0 && (at.is_some() || self.is_held_up()) {
            self.tell_line(fx);
            if at.is_none() {
                // It is told as it is, so that something comes of it.
                fx.events.push(Event::ModelChanged {
                    id: self.model.clone(),
                    effort: self.effort.clone(),
                    waited: false,
                });
            }
            return true;
        }
        if !self.is_held_up() {
            self.tell_line(fx);
            return false;
        }
        let c = Command::Model {
            id: id.to_owned(),
            effort: effort.to_owned(),
        };
        let what = What::Do {
            line: written(&c),
            then: vec![c],
            to: 0,
        };
        self.stand(at.unwrap_or(usize::MAX), what);
        self.tell_line(fx);
        true
    }

    // ------------------------------------------------------------ going on

    /// Goes on with what waits, as far as that can be now.
    pub(super) fn serve(&mut self, now: u64, fx: &mut Fx) {
        if self.turning {
            if self.compacting || self.does_one() || self.model_asked > 0 || self.sizing {
                return self.tell_line(fx);
            }
            self.turning = false;
            if self.does_between(fx) {
                return;
            }
            return self.turn_ends(false, false, now, fx);
        }
        while self.next_one(now, fx) {}
        self.tell_line(fx);
    }

    /// Does what comes next. `false` where that has to wait, or nothing is left.
    fn next_one(&mut self, now: u64, fx: &mut Fx) -> bool {
        if !self.ready
            || self.stage != Stage::None
            || self.compacting
            || self.login.looking
            || self.does_one()
        {
            return false;
        }
        if self.busy {
            if self.stopping {
                return false;
            }
            let end = { self.line.all.iter() }
                .position(|w| w.say().is_none())
                .unwrap_or(self.line.all.len());
            let free = |s: &Say| s.soon && s.given.is_none() && s.back.is_none();
            let all = &self.line.all[..end];
            let Some(at) = all.iter().position(|w| w.say().is_some_and(free)) else {
                return false;
            };
            if self.running {
                self.give(at, fx);
            } else if let What::Say(s) = self.line.all.remove(at).what {
                self.enter(&s, now, fx);
            }
            return true;
        }
        if self.sizing || self.model_asked > 0 {
            return false;
        }
        // The runtime is about to begin with one that it has already.
        if self.has_given() {
            return false;
        }
        let Some(first) = self.line.all.first() else {
            return false;
        };
        if self.line.held && !first.free {
            return false;
        }
        match &first.what {
            What::Do { .. } => {
                self.do_first(fx);
                false
            }
            What::Say(_) if self.login.signed_out && !self.login.looked => {
                // `gh auth login` in another shell is enough.
                self.login.looking = true;
                fx.call("auth.getStatus", json!({}), Ask::AuthAgain);
                false
            }
            What::Say(_) if self.wants_summary() => {
                self.begin_pill(Want::default(), fx);
                false
            }
            What::Say(_) => {
                self.login.looked = false;
                // One for the next step comes before those for the end of the turn.
                let mut all = self.line.all.iter().map_while(Waiting::say);
                let at = all.position(|s| s.soon).filter(|_| !first.free);
                if let What::Say(s) = self.line.all.remove(at.unwrap_or(0)).what {
                    self.enter(&s, now, fx);
                }
                true
            }
        }
    }

    /// Begins with the command that is first.
    fn do_first(&mut self, fx: &mut Fx) {
        let w = self.line.all.remove(0);
        let What::Do { line, then, to } = w.what else {
            return;
        };
        self.line.place = 0;
        if then.is_empty() {
            self.line.doing = Some((w.id, to));
            fx.events.push(Event::Due { to, id: w.id, line });
        } else {
            self.line.doing = Some((w.id, 0));
            fx.commands.extend(then);
            fx.commands.push(Command::Done { id: w.id });
        }
        self.tell_line(fx);
    }

    /// What was due is done.
    pub(super) fn done(&mut self, id: u64, now: u64, fx: &mut Fx) {
        if self.line.doing.take_if(|d| d.0 == id).is_some() {
            self.serve(now, fx);
        }
    }

    /// The front end `to` does nothing any more.
    pub(super) fn gone(&mut self, to: u64, now: u64, fx: &mut Fx) {
        let theirs = |w: &Waiting| matches!(&w.what, What::Do { then, to: t, .. } if then.is_empty() && *t == to);
        self.line.all.retain(|w| !theirs(w));
        self.line.doing.take_if(|d| d.1 == to && to > 0);
        self.serve(now, fx);
    }

    /// An agent that goes on by itself is between two turns: what can be done there goes first.
    pub(super) fn does_between(&mut self, fx: &mut Fx) -> bool {
        if self.goes_alone() && self.line.all.first().is_some_and(Waiting::between) {
            self.turning = true;
            self.do_first(fx);
            return true;
        }
        false
    }

    /// The turn was stopped, or the model failed. What the user said stays, but for another model,
    /// which has nothing to wait for now.
    pub(super) fn hold(&mut self) {
        let stop = self.line.stop.take();
        let all = &mut self.line.all;
        let after =
            |w: &Waiting| stop.is_some_and(|n| w.last > n) && w.say().is_some_and(Say::is_own);
        self.line.held = !all.is_empty() && !all.iter().any(after);
        if let Some(at) = all.iter().position(|w| w.model().is_some()) {
            let mut w = all.remove(at);
            w.free = true;
            all.insert(0, w);
        }
    }

    /// The user stops the turn.
    pub(super) fn stops(&mut self) {
        self.line.stop = Some(self.line.count);
    }

    /// The user stopped the turn, which may take a moment to end.
    pub(super) fn was_stopped(&self) -> bool {
        self.line.stop.is_some()
    }

    pub(super) fn stops_no_more(&mut self) {
        self.line.stop = None;
    }

    pub(super) fn go_on(&mut self) {
        self.line.held = false;
    }

    /// The user's message, or one that came by itself, begins a turn or goes along with one.
    fn enter(&mut self, s: &Say, now: u64, fx: &mut Fx) {
        let mut text = s.whole(|p| &p.text);
        self.is_said(s, fx);
        if !self.busy && self.place_gone(fx) {
            let unsent = self.unsent.take().map(|t| t + "\n\n").unwrap_or_default();
            self.unsent = Some(unsent + &text);
            return;
        }
        // What didn't get to the model before goes along, if it is the user who says something.
        if !self.busy
            && s.is_own()
            && let Some(before) = self.unsent.take()
        {
            text = format!("{before}\n\n{text}");
        }
        self.land_anew();
        if let Some(g) = &mut self.goal {
            g.idle_rounds = 0;
        }
        let (prompt, _) = self.prompt_of(&text);
        if self.title.is_empty() {
            let shown = s.parts.first().map_or("", |p| p.text.as_str());
            self.title = match &s.from {
                Some(_) => first_line(&s.whole(|p| &p.shown), 60),
                None => first_line(shown, 60),
            };
        }
        self.begin(now, fx);
        self.deliver(prompt, fx);
    }

    /// The model gets this message now, so it shows in the conversation.
    fn is_said(&mut self, s: &Say, fx: &mut Fx) {
        self.guest = s.from.is_some() || std::mem::take(&mut self.opts.guest);
        let text = s.whole(|p| &p.text);
        self.heard(&text);
        let shown = s.whole(|p| &p.shown);
        fx.events.push(match &s.from {
            Some((from, title)) => Event::Told {
                from: from.clone(),
                title: title.clone(),
                text: shown,
            },
            None => Event::User { text: shown },
        });
    }

    /// A message as the model gets it, with what the harness has to say, and that alone.
    fn prompt_of(&mut self, text: &str) -> (String, Vec<String>) {
        let text = self.put_down(text);
        let mut notices = std::mem::take(&mut self.notices);
        notices.append(&mut self.left);
        if !self.hears.is_empty() {
            notices.insert(0, std::mem::take(&mut self.hears));
        }
        if !self.came.is_empty() {
            notices.insert(0, std::mem::take(&mut self.came));
        }
        let prompt = if notices.is_empty() {
            text.into_owned()
        } else {
            format!("{text}\n\n{}", aside(&notices.join("\n\n")))
        };
        (prompt, notices)
    }

    /// The pictures that a message names, as the runtime takes them.
    pub(super) fn pictures(&self, prompt: &str) -> Vec<Value> {
        let named = images_in(&without_pastes(&said(prompt)));
        named
            .iter()
            .filter_map(|n| self.images.get(n))
            .map(|p| json!({"type": "file", "path": p}))
            .collect()
    }

    // ------------------------------------------------------------ in the runtime's hands

    /// Gives the message `at` to the runtime, for the next step of the turn that runs.
    fn give(&mut self, at: usize, fx: &mut Fx) {
        let Some(s) = self.line.all[at].say() else {
            return;
        };
        let (text, parts) = (s.whole(|p| &p.text), s.parts.len());
        let (mut prompt, notices) = self.prompt_of(&text);
        if let Some(word) = self.intent_word() {
            prompt = format!("{prompt}\n\n{}", aside(&word));
        }
        let mut params = json!({"prompt": prompt, "mode": "immediate"});
        let files = self.pictures(&prompt);
        if !files.is_empty() {
            params["attachments"] = files.into();
        }
        self.line.count += 1;
        let no = self.line.count;
        let w = &mut self.line.all[at];
        let id = w.id;
        if let Some(s) = w.say_mut() {
            s.given = Some(Given {
                no,
                prompt,
                parts,
                notices,
                ..Given::default()
            });
        }
        fx.call("session.send", self.of(params), Ask::Give { id });
    }

    /// Whether the runtime has one that the model hasn't read.
    fn has_given(&self) -> bool {
        let given = |w: &Waiting| w.say().is_some_and(|s| s.given.is_some());
        self.line.all.iter().any(given)
    }

    fn with_id(&mut self, id: u64) -> Option<usize> {
        self.line.all.iter().position(|w| w.id == id)
    }

    /// Has the runtime do what became of the message `at` since it was given to it.
    fn bring_up(&mut self, at: usize, fx: &mut Fx) {
        let id = self.line.all[at].id;
        let Some(s) = self.line.all[at].say() else {
            return;
        };
        let Some(g) = &s.given else { return };
        if g.id.is_empty() || g.adding.is_some() || g.taking {
            return;
        }
        let (name, had, all) = (g.id.clone(), g.prompt.clone(), s.parts.len());
        if s.back.is_some() {
            let params = json!({"messageId": name, "expectedPrompt": had});
            let ask = Ask::Withdraw { id };
            fx.call("session.queue.withdrawMessage", self.of(params), ask);
            if let Some(g) = self.given_mut(at) {
                g.taking = true;
            }
        } else if all > g.parts {
            let more = joined(&s.parts[g.parts..], |p| &p.text);
            let more = self.put_down(&more);
            // Here the runtime wants a name for each, and takes the message for wrong without.
            let mut files = self.pictures(&more);
            for f in &mut files {
                let name = f
                    .text("path")
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                f["displayName"] = name.into();
            }
            let params = json!({
                "messageId": name,
                "expectedPrompt": had,
                "prompt": more,
                "displayPrompt": more,
                "attachments": files,
                "agentMode": "interactive",
            });
            let ask = Ask::Append { id };
            fx.call("session.queue.appendSteering", self.of(params), ask);
            if let Some(g) = self.given_mut(at) {
                g.adding = Some((all, format!("{had}\n\n{more}")));
            }
        }
    }

    fn given_mut(&mut self, at: usize) -> Option<&mut Given> {
        self.line.all[at].say_mut()?.given.as_mut()
    }

    /// The runtime has it, under this name, or `Err` says why it hasn't.
    pub(super) fn is_given(&mut self, id: u64, r: Result<&str, &str>, now: u64, fx: &mut Fx) {
        let Some(at) = self.with_id(id) else { return };
        match r {
            Ok(name) => {
                if let Some(g) = self.given_mut(at) {
                    name.clone_into(&mut g.id);
                    g.there = true;
                }
                self.bring_up(at, fx);
                if std::mem::take(&mut self.line.unsure) {
                    self.look_for_given(fx);
                }
            }
            Err(_) => {
                // The turn that runs can't take it. As one of its own it is told what is wrong.
                self.take_from(at);
                if let Some(s) = self.line.all[at].say_mut() {
                    s.soon = false;
                }
                self.give_back_free(fx);
                self.serve(now, fx);
            }
        }
    }

    /// Whether what was added got there in time.
    pub(super) fn is_added(&mut self, id: u64, in_time: bool, now: u64, fx: &mut Fx) {
        let Some(at) = self.with_id(id) else { return };
        let Some(g) = self.given_mut(at) else { return };
        let Some((parts, prompt)) = g.adding.take() else {
            return;
        };
        if in_time {
            (g.parts, g.prompt) = (parts, prompt);
            return self.bring_up(at, fx);
        }
        // It is just going in, and the rest is the next one that waits once it has; or it was
        // dropped with a turn that is stopped, and then all of it stays together.
        if self.line.all[at].say().is_some_and(|s| s.back.is_some()) {
            self.bring_up(at, fx);
        }
        self.serve(now, fx);
    }

    /// Makes a message of its own of what the runtime has no part of.
    fn split(&mut self, at: usize) {
        let w = &mut self.line.all[at];
        let last = w.last;
        let Some(s) = w.say_mut() else { return };
        let had = s.given.as_ref().map_or(0, |g| g.parts);
        if had >= s.parts.len() {
            return;
        }
        let rest = Say {
            parts: s.parts.split_off(had),
            soon: s.soon,
            back: s.back.take(),
            ..Say::default()
        };
        let next = self.stand(at + 1, What::Say(rest));
        self.line.all[next].last = last;
    }

    /// The runtime has it no more.
    fn take_from(&mut self, at: usize) {
        let given = self.line.all[at].say_mut().and_then(|s| s.given.take());
        if let Some(mut g) = given {
            // The harness says that with the next one.
            g.notices.append(&mut self.notices);
            self.notices = g.notices;
        }
    }

    /// The runtime dropped all that was given to it, with the turn that was stopped.
    pub(super) fn take_all_from(&mut self, fx: &mut Fx) {
        for at in (0..self.line.all.len()).rev() {
            self.take_from(at);
        }
        self.give_back_free(fx);
    }

    /// What is to be taken back and isn't in the runtime's hands goes back.
    fn give_back_free(&mut self, fx: &mut Fx) {
        let free = |w: &Waiting| {
            w.say()
                .is_some_and(|s| s.back.is_some() && s.given.is_none())
        };
        while let Some(at) = self.line.all.iter().position(free) {
            self.hand_over(at, fx);
        }
    }

    /// The turn is over, and the runtime still has something: it may be about to begin with it, or
    /// have dropped it.
    pub(super) fn look_for_given(&mut self, fx: &mut Fx) {
        if self.has_given() {
            let ask = Ask::Pending(self.line.count);
            fx.call("session.queue.pendingItems", self.of(json!({})), ask);
        }
    }

    /// The runtime says what it still has, of all that was given to it until `no`.
    pub(super) fn pending(&mut self, no: u64, r: &Value, now: u64, fx: &mut Fx) {
        let texts = r.texts("steeringMessages");
        let mut has = r
            .list("items")
            .iter()
            .map(Value::to_string)
            .collect::<String>();
        has.push_str(r.text("withdrawableTurnMessageId"));
        let going_in = r.num("inFlightSteeringCount") > 0;
        for at in 0..self.line.all.len() {
            let Some(g) = self.given_mut(at).filter(|g| g.no <= no) else {
                continue;
            };
            if g.id.is_empty() {
                self.line.unsure = true;
            } else if !has.contains(&g.id)
                && !texts
                    .iter()
                    .any(|t| grew(t, &g.prompt) || grew(&g.prompt, t))
            {
                if going_in {
                    return self.look_for_given(fx);
                }
                self.take_from(at);
            }
        }
        self.give_back_free(fx);
        self.serve(now, fx);
    }

    /// The model reads a message now. It is one that waited, or none of those.
    pub(super) fn reads(&mut self, data: &Value, now: u64, fx: &mut Fx) {
        let (name, text) = (data.text("messageId"), data.text("content"));
        let at = |is: &dyn Fn(&Given) -> bool| {
            let given = |w: &Waiting| w.say().and_then(|s| s.given.as_ref()).is_some_and(is);
            self.line.all.iter().position(given)
        };
        // The runtime may not have said yet by which name it goes.
        let same = |g: &Given| {
            (name.is_empty() || g.id.is_empty())
                && (g.prompt == text || g.adding.as_ref().is_some_and(|a| a.1 == text))
        };
        let Some(at) = at(&|g| !name.is_empty() && g.id == name).or_else(|| at(&same)) else {
            return;
        };
        if let Some(g) = self.given_mut(at)
            && let Some((parts, _)) = g.adding.take_if(|a| a.1 == text)
        {
            g.parts = parts;
        }
        let to = self.line.all[at].say().and_then(|s| s.back);
        self.split(at);
        let some = self.line.all[at].say().is_some_and(|s| s.back != to);
        let w = self.line.all.remove(at);
        self.give_back_free(fx);
        let What::Say(s) = w.what else {
            return;
        };
        let taking = s.given.as_ref().is_some_and(|g| g.taking);
        let pulled = to.map(|to| Pulled {
            id: w.id,
            to,
            some,
            text: s.whole(|p| &p.text),
            shown: s.whole(|p| &p.shown),
        });
        self.is_said(&s, fx);
        self.unanswered = true;
        match pulled {
            // Where it began a turn, the runtime stops that and takes it out again.
            Some(p) if taking => {
                (self.unanswered, self.forced) = (false, true);
                self.line.pulled.push(p);
            }
            Some(p) if !some => self.too_late(p.to, fx),
            _ => {}
        }
        if !self.busy {
            // The runtime had it still when the turn was over, and begins one with it.
            self.begin(now, fx);
            self.running = true;
        }
        if !self.stopping && !self.left.is_empty() {
            let left = std::mem::take(&mut self.left).join("\n\n");
            self.deliver(aside(&left), fx);
        }
        self.serve(now, fx);
    }

    // ------------------------------------------------------------ taking back

    /// Takes back the thing `id`, or with 0 what the user said last.
    pub(super) fn take_back(&mut self, id: u64, to: u64, quiet: bool, now: u64, fx: &mut Fx) {
        let t = Taker { to, quiet };
        let theirs = |w: &&Waiting| match w.say() {
            Some(s) => s.back.is_none() && (id > 0 || s.is_own()),
            None => true,
        };
        let all = self.line.all.iter().filter(theirs);
        let found = if id > 0 {
            all.filter(|w| w.id == id).map(|w| w.id).next()
        } else {
            all.max_by_key(|w| w.last).map(|w| w.id)
        };
        let Some(at) = found.and_then(|id| self.with_id(id)) else {
            return self.too_late(t, fx);
        };
        let given = match self.line.all[at].say_mut() {
            Some(s) if s.given.is_some() => {
                s.back = Some(t);
                true
            }
            _ => false,
        };
        if given {
            return self.bring_up(at, fx);
        }
        let w = self.line.all.remove(at);
        Self::give_back(&w, t, fx);
        self.serve(now, fx);
    }

    fn give_back(w: &Waiting, t: Taker, fx: &mut Fx) {
        if !t.quiet {
            fx.events.push(Event::TakenBack {
                to: t.to,
                id: w.id,
                text: w.shown(),
            });
        }
    }

    fn hand_over(&mut self, at: usize, fx: &mut Fx) {
        self.take_from(at);
        let mut w = self.line.all.remove(at);
        if let Some(t) = w.say_mut().and_then(|s| s.back.take()) {
            Self::give_back(&w, t, fx);
        }
    }

    fn too_late(&mut self, t: Taker, fx: &mut Fx) {
        if !t.quiet {
            fx.events.push(Event::TakenBack {
                to: t.to,
                id: 0,
                text: String::new(),
            });
        }
    }

    /// It was said, and isn't any more.
    fn unsay(&mut self, p: Pulled, fx: &mut Fx) {
        let is = |t: &str| said(t).trim() == p.text.trim();
        if matches!(self.items.last(), Some(Item::User { text, .. }) if is(text)) {
            self.items.pop();
        }
        if self.points.last().is_some_and(|l| is(&l.text)) {
            self.points.pop();
        }
        fx.events.push(Event::Unsaid { text: p.shown });
        if !p.to.quiet {
            fx.events.push(Event::TakenBack {
                to: p.to.to,
                id: p.id,
                text: p.text,
            });
        }
    }

    /// Whether the runtime let go of it.
    pub(super) fn is_withdrawn(&mut self, id: u64, r: &Value, now: u64, fx: &mut Fx) {
        if let Some(at) = self.line.pulled.iter().position(|p| p.id == id) {
            let p = self.line.pulled.remove(at);
            self.forced &= r.flag("interrupted");
            if r.flag("removed") {
                self.unsay(p, fx);
            } else if !p.some {
                self.too_late(p.to, fx);
            }
            return self.serve(now, fx);
        }
        let Some(at) = self.with_id(id) else { return };
        if r.flag("removed") {
            self.hand_over(at, fx);
        } else {
            if let Some(g) = self.given_mut(at) {
                g.taking = false;
            }
            // Only what isn't in it yet can come back.
            self.split(at);
            self.give_back_free(fx);
            let back = self
                .with_id(id)
                .and_then(|at| self.line.all[at].say_mut()?.back.take());
            if let Some(t) = back {
                self.too_late(t, fx);
            }
        }
        self.serve(now, fx);
    }

    // ------------------------------------------------------------ forcing

    /// Goes on with what waits now, whatever is at work.
    pub(super) fn force(&mut self, now: u64, fx: &mut Fx) {
        if self.line.all.is_empty() || self.does_one() {
            return;
        }
        self.line.held = false;
        if self.busy && !self.turning {
            // Stopped in between, the runtime could begin with half of a message.
            let on_its_way = |g: &Given| g.adding.is_some() || !g.there;
            let mut given = self.line.all.iter().filter_map(|w| w.say()?.given.as_ref());
            self.line.forcing = given.any(on_its_way);
            if self.line.forcing {
                return;
            }
            self.forced = true;
            // What sub-agents did so far would be lost with them.
            fx.leave = true;
            self.abort(fx);
        } else if self.compacting {
            self.give_up_summary(fx);
        }
        self.serve(now, fx);
    }

    /// The runtime has answered about a message, so what was to be sent now may be.
    pub(super) fn force_after(&mut self, now: u64, fx: &mut Fx) {
        if std::mem::take(&mut self.line.forcing) {
            self.force(now, fx);
        }
    }

    /// The user or the turn was faster.
    pub(super) fn force_no_more(&mut self) {
        self.line.forcing = false;
    }

    /// Whether the message that comes next is there already, after a turn that was stopped for it.
    pub(super) fn begins_with_message(&self) -> bool {
        self.line.all.first().is_some_and(|w| w.say().is_some())
    }
}
