//! What happens when a turn ends: autopilot goes on, a goal is checked, a queued message is sent.
//! Also what comes by itself: scheduled messages.

use cheaphand_protocol::{AgentMode, Event, GoalState};
use serde_json::json;

use super::line::Say;
use super::swap::Stage;
use super::{Ask, Core, Fx, Using, aside, schedule_of};
use crate::spending::Ledger;
use crate::text::{first_line, span};

/// What the session works toward.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Goal {
    pub text: String,
    pub state: GoalState,
    /// Turns it took so far.
    pub turns: u64,
    /// What the last check found missing.
    pub why: String,
    /// Turns in a row in which nothing was done.
    pub idle_rounds: u64,
}

/// How far autopilot is in finding out whether the task is done.
#[derive(Debug, Default)]
pub(super) struct Landing {
    /// The model was asked whether it is done, so its answer may be a word to the harness.
    asked: bool,
    /// How often it has gone on by itself since the user's last message.
    turns: u64,
    /// The credits spent before that message, in billionths, and whether the model was told that
    /// there are no more.
    from: u64,
    told: bool,
    /// How many requests came after that, and how many of them were its own.
    past: (u32, u32),
    /// The user was told that they are used up.
    ended: bool,
    /// They are, by what others used.
    over: bool,
    /// The goal is being checked: the session is at work, but no turn runs.
    pub checking: bool,
}

#[derive(Debug, Clone)]
pub(super) struct Timer {
    pub id: u64,
    pub text: String,
    pub seconds: u64,
    pub once: bool,
    pub due: u64,
}

/// So many turns without a single command, and a goal is given up on for now.
const MOST_IDLE_ROUNDS: u64 = 3;

const PLAN: &str = "Plan mode: look around as much as you need and change nothing. Answer with a plan: what you would do, where and in what order, and how you would check it. Ask what only the user can decide.";
const PLAN_OVER: &str = "Plan mode is over: you can change things now.";
const AUTOPILOT: &str = "Autopilot: nobody is there to answer. Decide open questions yourself and say what you assumed. Go on until the task is done and checked.";
const AUTOPILOT_OVER: &str = "Autopilot is off: the user is there again.";
const LANDED: &str = "Is the task done and checked? If not, go on with it. If it is, reply with only DONE. If you can't go on without the user, reply with only BLOCKED: and what you need.";
/// So many requests after that, of all and of its own, and it is stopped.
const MOST_PAST: (u32, u32) = (20, 5);
const SPENT: &str = "The credits for this are used up. Stop here and say where things stand.";
const FAILED: &str = "The model failed.";
pub(super) const AGAIN: &str = "You were cut off by an error that had nothing to do with the task. Go on from where the conversation stands. What was done is done: look before you do anything again.";
/// Whether this only says which mode the session is in.
pub(super) fn is_mode(notice: &str) -> bool {
    notice.contains(PLAN) || notice.contains(AUTOPILOT)
}

/// What the model says to the harness when it is asked whether it is done.
#[derive(Debug, PartialEq, Eq)]
enum Word {
    Done,
    Blocked(String),
}

fn word_of(answer: &str) -> Option<Word> {
    let t = answer.trim().trim_matches(['*', '`', '.']);
    if t == "DONE" {
        return Some(Word::Done);
    }
    let why = t.strip_prefix("BLOCKED")?;
    why.is_empty()
        .then(String::new)
        .or_else(|| why.strip_prefix(':').map(|w| w.trim().to_owned()))
        .map(Word::Blocked)
}

/// Whether what is written so far can still become such a word.
fn may_be_word(start: &str) -> bool {
    let t = start.trim_start().trim_start_matches(['*', '`']);
    ["DONE", "BLOCKED"]
        .iter()
        .any(|w| w.starts_with(t) || (t.starts_with(w) && (*w == "BLOCKED" || t.len() < 8)))
}

/// What a check found.
#[derive(Debug, PartialEq, Eq)]
enum Check {
    Met(String),
    NotMet(String),
    Impossible(String),
}

fn check_of(answer: &str) -> Check {
    let t = answer.trim().trim_start_matches(['*', '`', '#', ' ']);
    let says = |w: &str| {
        t.strip_prefix(w)
            .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
    };
    let after = |w: &str| {
        t[w.len()..]
            .trim_start_matches(['*', ':', '.', ',', ' ', '`'])
            .trim()
            .to_owned()
    };
    if says("MET") {
        Check::Met(after("MET"))
    } else if says("IMPOSSIBLE") {
        Check::Impossible(after("IMPOSSIBLE"))
    } else if says("NOT MET") {
        Check::NotMet(after("NOT MET"))
    } else {
        // Whatever else it says doesn't say that it is met.
        Check::NotMet(t.to_owned())
    }
}

impl Core {
    pub fn set_mode(&mut self, mode: AgentMode, fx: &mut Fx) {
        if mode == self.mode {
            return self.push_mode(fx);
        }
        let old = std::mem::replace(&mut self.mode, mode);
        // Only the last word counts.
        self.notices
            .retain(|n| ![PLAN, PLAN_OVER, AUTOPILOT, AUTOPILOT_OVER].contains(&n.as_str()));
        match (old, mode) {
            (AgentMode::Plan, AgentMode::Chat) => self.notices.push(PLAN_OVER.to_owned()),
            (AgentMode::Autopilot, AgentMode::Chat) => self.notices.push(AUTOPILOT_OVER.to_owned()),
            (_, AgentMode::Plan) => self.notices.push(PLAN.to_owned()),
            (AgentMode::Plan, AgentMode::Autopilot) => {
                self.notices.push(format!("{PLAN_OVER} {AUTOPILOT}"))
            }
            _ => self.notices.push(AUTOPILOT.to_owned()),
        }
        self.landing.turns = 0;
        self.push_mode(fx);
        self.judge_again(fx);
        self.plan_with(old, fx);
    }

    /// Changes to the model for planning, or back from it.
    fn plan_with(&mut self, old: AgentMode, fx: &mut Fx) {
        let to = match (old, self.mode) {
            (AgentMode::Plan, AgentMode::Plan) => None,
            (AgentMode::Plan, _) => self.after_plan.take(),
            (_, AgentMode::Plan) => self.leave_for_plan(),
            _ => None,
        };
        if let Some(Using { model, effort }) = to {
            self.switch_model(model, effort, fx);
        }
    }

    /// The session's own model, and not one that only plans.
    pub fn own_model(&self) -> Using {
        self.after_plan.clone().unwrap_or_else(|| Using {
            model: self.model.clone(),
            effort: self.effort.clone(),
        })
    }

    /// The model for planning, if there is one of its own, once the present one is remembered.
    fn leave_for_plan(&mut self) -> Option<Using> {
        let model = self.opts.plan_model.clone();
        if model.is_empty() || model == self.model {
            return None;
        }
        self.after_plan = Some(Using {
            model: self.model.clone(),
            effort: self.effort.clone(),
        });
        Some(Using {
            model,
            effort: String::new(),
        })
    }

    /// The mode that the session begins in.
    pub fn begin_in(&mut self, mode: AgentMode) {
        self.mode = mode;
        match mode {
            AgentMode::Chat => {}
            AgentMode::Plan => {
                self.notices.push(PLAN.to_owned());
                if let Some(u) = self.leave_for_plan() {
                    (self.model, self.effort) = (u.model, u.effort);
                }
            }
            AgentMode::Autopilot => self.notices.push(AUTOPILOT.to_owned()),
        }
    }

    pub fn push_mode(&self, fx: &mut Fx) {
        fx.events.push(Event::Mode {
            mode: self.mode,
            permissions: self.permissions,
        });
    }

    // ------------------------------------------------------------ the end of a turn

    /// A piece of the answer, or nothing while it may be a word to the harness.
    pub(super) fn delta(&mut self, text: &str, fx: &mut Fx) {
        if let Some(held) = &mut self.held {
            held.push_str(text);
            if may_be_word(held) {
                return;
            }
        }
        let text = self.held.take().unwrap_or_else(|| text.to_owned());
        self.writing = true;
        self.part.push_str(&text);
        fx.events.push(Event::Delta { text });
    }

    /// A whole message of the model's.
    pub(super) fn answered(&mut self, text: &str, fx: &mut Fx) {
        self.held = None;
        self.writing = false;
        self.part.clear();
        self.last_answer = text.to_owned();
        self.find_intent(text, fx);
        if !text.is_empty() && !(self.landing.asked && word_of(text).is_some()) {
            fx.events.push(Event::Answer {
                text: text.to_owned(),
            });
        }
    }

    pub(super) fn turn_over(&mut self, aborted: bool, now: u64, fx: &mut Fx) {
        self.stopping = false;
        self.edited = None;
        self.squeeze = false;
        self.withheld.clear();
        self.open_calls.clear();
        self.doomed.clear();
        self.weighed.clear();
        self.agreed.clear();
        self.running = false;
        self.landing.checking = false;
        self.settle_all(fx);
        if !self.busy {
            return;
        }
        if aborted {
            self.keep_part();
        }
        self.part.clear();
        if !aborted && !self.failed && !self.opts.child && self.does_between(fx) {
            return;
        }
        let forced = aborted && std::mem::take(&mut self.forced);
        self.turn_ends(aborted, forced, now, fx);
    }

    /// Whether it goes on without the user, until something is done.
    pub(super) fn goes_alone(&self) -> bool {
        let goal = self.goal.as_ref().is_some_and(|g| g.state == GoalState::On);
        goal || self.mode == AgentMode::Autopilot
    }

    /// `forced` is one that the user stopped only to go on with what waits.
    pub(super) fn turn_ends(&mut self, aborted: bool, forced: bool, now: u64, fx: &mut Fx) {
        self.turning = false;
        self.read.clear();
        self.forced = false;
        self.force_no_more();
        if !aborted && !self.opts.child && self.goes_on(fx) {
            return self.tell_line(fx);
        }
        self.held = None;
        self.landing.asked = false;
        if aborted
            && !forced
            && let Some(g) = self.goal.as_mut().filter(|g| g.state == GoalState::On)
        {
            g.state = GoalState::Paused;
            g.why = "You stopped it.".to_owned();
            self.push_goal(fx);
        }
        self.busy = false;
        self.goes_by_itself &= self.failed;
        self.rests = aborted && !forced;
        self.tell_cost(fx);
        fx.events.push(Event::Idle { aborted });
        if self.failed && std::mem::take(&mut self.again) && !aborted {
            return self.retry(now, fx);
        }
        if forced && std::mem::take(&mut self.unanswered) && !self.begins_with_message() {
            // It had the message just before it was stopped for it.
            self.begin(now, fx);
            self.running = true;
            let params = self.of(json!({"messages": []}));
            fx.call("session.sendMessages", params, Ask::SwapGo);
        } else if (aborted && !forced) || self.failed {
            // What waits is the next thing to do, but not after a stop: the user is there. And where
            // the model just failed it would only fail as well.
            self.hold();
        }
        self.serve(now, fx);
        self.look_for_given(fx);
    }

    /// Whether the session goes on by itself.
    fn goes_on(&mut self, fx: &mut Fx) -> bool {
        // A message that came in is the user's own way on.
        let next = self.has_line();
        if self.failed {
            if let Some(g) = self.goal.as_mut().filter(|g| g.state == GoalState::On) {
                g.state = GoalState::Paused;
                g.why = FAILED.to_owned();
                self.push_goal(fx);
            } else if self.mode == AgentMode::Autopilot {
                self.landed("failed", FAILED, fx);
            }
            return false;
        }
        let spent = self.over_credits();
        let goal = self.goal.as_ref().is_some_and(|g| g.state == GoalState::On);
        // The end of a background command wakes the model, while there are credits.
        if next || self.has_tasks() && !spent {
            return false;
        }
        if goal && spent {
            self.end_of_credits(fx);
            return false;
        }
        if let Some(g) = self.goal.as_mut().filter(|g| g.state == GoalState::On) {
            g.turns += 1;
            let question = format!(
                "A goal is set for this conversation: {}\n\nIs it met now? Go by what the commands showed, not by what was claimed; what wasn't checked isn't met. Reply in one line: MET, or NOT MET: and what is missing, or IMPOSSIBLE: and why.",
                g.text
            );
            self.landing.checking = true;
            fx.call(
                "session.ui.ephemeralQuery",
                self.of(json!({"question": question})),
                Ask::GoalCheck,
            );
            return true;
        }
        if self.mode != AgentMode::Autopilot {
            if spent && self.landing.told {
                self.end_of_credits(fx);
            }
            return false;
        }
        if self.landing.asked {
            match word_of(&self.last_answer) {
                Some(Word::Done) => {
                    self.landed("done", "", fx);
                    return false;
                }
                Some(Word::Blocked(why)) => {
                    self.landed("blocked", &why, fx);
                    return false;
                }
                None => {}
            }
        }
        if spent {
            self.end_of_credits(fx);
            return false;
        }
        if self.opts.autopilot_turns > 0 && self.landing.turns >= self.opts.autopilot_turns {
            let why = format!(
                "It went on by itself {} times. Send a message to go on.",
                self.landing.turns
            );
            self.landed("limit", &why, fx);
            return false;
        }
        self.landing.turns += 1;
        self.landing.asked = true;
        self.held = Some(String::new());
        self.deliver(aside(LANDED), fx);
        true
    }

    /// Tells the user once that it goes no further, and why.
    fn end_of_credits(&mut self, fx: &mut Fx) {
        if std::mem::replace(&mut self.landing.ended, true) {
            return;
        }
        let used = match self.opts.most_credits {
            _ if self.landing.over => {
                "The AI credits that you allow in the settings are used up.".to_owned()
            }
            most => format!("It used {most} AI credits, the most you allow in the settings."),
        };
        match self.goal.as_mut().filter(|g| g.state == GoalState::On) {
            Some(g) => {
                g.state = GoalState::Paused;
                g.why = format!("{used} /goal resume gives it as many again.");
                self.push_goal(fx);
            }
            None => self.landed("credits", &format!("{used} Send a message to go on."), fx),
        }
    }

    /// Whether what it may use after the user's last word is used up. What came to be heard then waits
    /// for the next one.
    pub(super) fn waits_for_credits(&mut self, fx: &mut Fx) -> bool {
        let waits = !self.busy && !self.opts.child && self.over_credits();
        if waits {
            self.end_of_credits(fx);
        }
        waits
    }

    fn over_credits(&self) -> bool {
        let most = self.opts.most_credits.saturating_mul(1_000_000_000);
        self.landing.over
            || most > 0 && self.ledger.total().nano.saturating_sub(self.landing.from) >= most
    }

    /// Whether the credits since the user's last word are used up.
    pub fn is_spent(&self) -> bool {
        self.over_credits()
    }

    /// What it shares its credits with has used them.
    pub(super) fn has_no_more(&mut self, fx: &mut Fx) {
        self.landing.over = true;
        self.wrap_up(fx);
    }

    /// Has the model wrap up once the credits are used, instead of cutting it off. One that goes on all
    /// the same is stopped, and so are its sub-agents.
    pub(super) fn mind_credits(&mut self, own: bool, fx: &mut Fx) {
        // The one above a sub-agent counts for it.
        if self.opts.child || !self.over_credits() {
            return;
        }
        if self.running && !self.landing.told {
            return self.wrap_up(fx);
        }
        let past = &mut self.landing.past;
        *past = (past.0 + 1, past.1 + u32::from(own));
        if (past.0 > MOST_PAST.0 || past.1 > MOST_PAST.1) && !self.stopping {
            self.landing.past = (0, 0);
            self.end_of_credits(fx);
            self.abort(fx);
        }
    }

    /// Says once that there are no more credits, also to a sub-agent, whose credits are those of the
    /// one above it.
    pub fn wrap_up(&mut self, fx: &mut Fx) {
        if self.running && !self.landing.told {
            self.landing.told = true;
            self.deliver(aside(SPENT), fx);
        }
    }

    /// What it used in earlier runs. What it may use by itself is counted from here.
    pub fn recall_usage(&mut self, l: Ledger) {
        self.ledger = l;
        self.land_anew();
    }

    /// The user is there, so what goes on by itself is counted from here.
    pub(crate) fn land_anew(&mut self) {
        self.landing = Landing {
            from: self.ledger.total().nano,
            ..Landing::default()
        };
    }

    fn landed(&self, how: &str, why: &str, fx: &mut Fx) {
        fx.events.push(Event::Landed {
            how: how.to_owned(),
            why: why.to_owned(),
        });
    }

    // ------------------------------------------------------------ goals

    pub(super) fn push_goal(&self, fx: &mut Fx) {
        fx.events.push(match &self.goal {
            Some(g) => Event::Goal {
                text: g.text.clone(),
                state: g.state,
                turns: g.turns,
                why: g.why.clone(),
            },
            None => Event::Goal {
                text: String::new(),
                state: GoalState::Off,
                turns: 0,
                why: String::new(),
            },
        });
    }

    pub(super) fn set_goal(&mut self, text: &str, now: u64, fx: &mut Fx) {
        let text = text.trim();
        if text.is_empty() {
            self.goal = None;
            return self.push_goal(fx);
        }
        self.goal = Some(Goal {
            text: text.to_owned(),
            state: GoalState::On,
            turns: 0,
            why: String::new(),
            idle_rounds: 0,
        });
        self.push_goal(fx);
        self.notices.push("This is a goal: after each turn it is checked whether it is met, and you go on until it is. Check your work as you go, since only what was shown counts.".to_owned());
        self.say(Say::new(text.to_owned()).alone(), now, fx);
    }

    /// The goal of a session that is resumed. It waits for the user's word to go on.
    pub fn recall_goal(&mut self, text: String) {
        let why = "The session was closed.".to_owned();
        self.goal = Some(Goal {
            text,
            state: GoalState::Paused,
            turns: 0,
            why,
            idle_rounds: 0,
        });
    }

    /// What is worked toward and not reached, or nothing.
    pub fn open_goal(&self) -> &str {
        self.goal
            .as_ref()
            .filter(|g| g.state != GoalState::Met)
            .map_or("", |g| &g.text)
    }

    pub(super) fn resume_goal(&mut self, now: u64, fx: &mut Fx) {
        let Some(g) = self.goal.as_mut().filter(|g| g.state != GoalState::Met) else {
            return fx.note("There is no goal to go on with. Set one with /goal.");
        };
        if g.state == GoalState::On && self.busy {
            return;
        }
        g.state = GoalState::On;
        g.idle_rounds = 0;
        // The limits count from here.
        g.turns = 0;
        let prompt = aside(&format!("Go on with the goal: {}", g.text));
        self.land_anew();
        self.push_goal(fx);
        if self.ready {
            self.begin(now, fx);
            self.deliver(prompt, fx);
        } else {
            fx.note("The session isn't open yet. Try again in a moment.");
        }
    }

    /// Goes on from where the model failed.
    pub(super) fn retry(&mut self, now: u64, fx: &mut Fx) {
        if self.busy && self.failed {
            // The error is there already, and the end of the turn on its way.
            self.again = true;
            return;
        }
        if self.busy {
            return fx.note("The model is at work.");
        }
        if !self.ready || self.stage != Stage::None {
            self.again = true;
            return;
        }
        if self.place_gone(fx) {
            return;
        }
        let paused = |g: &Goal| g.state == GoalState::Paused && g.why == FAILED;
        if self.unsent.is_none() && self.goal.as_ref().is_some_and(paused) {
            return self.resume_goal(now, fx);
        }
        let mut says = std::mem::take(&mut self.notices);
        let unsent = self.unsent.take().map(|t| t + "\n\n");
        if unsent.is_none() {
            says.insert(0, AGAIN.to_owned());
        }
        let mut prompt = unsent.unwrap_or_default();
        if !says.is_empty() {
            prompt.push_str(&aside(&says.join("\n\n")));
        }
        let prompt = prompt.trim_end().to_owned();
        self.land_anew();
        self.go_on();
        self.begin(now, fx);
        self.deliver(prompt, fx);
        self.serve(now, fx);
    }

    pub(super) fn goal_checked(&mut self, answer: Result<&str, &str>, now: u64, fx: &mut Fx) {
        if !std::mem::take(&mut self.landing.checking) {
            return;
        }
        let worked = self.tools_run > 0;
        let limit = self.opts.goal_turns;
        let Some(g) = &mut self.goal else {
            return self.rest(now, fx);
        };
        let check = match answer {
            Ok(a) => check_of(a),
            Err(why) => {
                g.state = GoalState::Paused;
                g.why = format!("It couldn't be checked: {why}");
                self.push_goal(fx);
                return self.rest(now, fx);
            }
        };
        g.idle_rounds = if worked { 0 } else { g.idle_rounds + 1 };
        let state = match &check {
            Check::Met(_) => GoalState::Met,
            Check::Impossible(_) => GoalState::Impossible,
            Check::NotMet(_) if limit > 0 && g.turns >= limit => GoalState::Paused,
            Check::NotMet(_) if g.idle_rounds >= MOST_IDLE_ROUNDS => GoalState::Paused,
            Check::NotMet(_) => GoalState::On,
        };
        let (Check::Met(why) | Check::NotMet(why) | Check::Impossible(why)) = check;
        g.state = state;
        g.why = why.clone();
        self.push_goal(fx);
        if state != GoalState::On {
            return self.rest(now, fx);
        }
        self.tools_run = 0;
        self.deliver(aside(&format!("The goal isn't met yet. {why}\nGo on.")), fx);
    }

    /// The turn is over after all.
    fn rest(&mut self, now: u64, fx: &mut Fx) {
        self.busy = false;
        fx.events.push(Event::Idle { aborted: false });
        self.serve(now, fx);
    }

    // ------------------------------------------------------------ messages on a schedule

    pub(super) fn add_timer(
        &mut self,
        text: String,
        seconds: u64,
        once: bool,
        now: u64,
        fx: &mut Fx,
    ) {
        // Every run costs, and one that takes longer than this would never end.
        let least = if once { 1 } else { 10 };
        let seconds = seconds.clamp(least, 30 * 86_400);
        let id = self.next_id();
        let when = span(seconds);
        fx.note(if once {
            format!("In {when} it is sent: {}", first_line(&text, 60))
        } else {
            format!(
                "Every {when} it is sent, while this session is open: {}",
                first_line(&text, 60)
            )
        });
        self.timers.push(Timer {
            id,
            text,
            seconds,
            once,
            due: now + seconds * 1000,
        });
        self.push_timers(now, fx);
    }

    pub(super) fn push_timers(&self, now: u64, fx: &mut Fx) {
        fx.events.push(Event::Schedules {
            list: self.timers.iter().map(|t| schedule_of(t, now)).collect(),
        });
    }

    /// When the next message is due.
    pub fn next_due(&self) -> Option<u64> {
        self.timers.iter().map(|t| t.due).min()
    }

    /// Sends what is due.
    pub fn timer(&mut self, now: u64, fx: &mut Fx) {
        let due: Vec<_> = self
            .timers
            .iter()
            .filter(|t| t.due <= now)
            .cloned()
            .collect();
        if due.is_empty() {
            return;
        }
        self.timers.retain(|t| !(t.once && t.due <= now));
        for t in self.timers.iter_mut().filter(|t| t.due <= now) {
            t.due = now + t.seconds * 1000;
        }
        for t in due {
            // One that is still waiting its turn needn't wait twice.
            if !self.waits_already(&t.text) {
                self.say(Say::new(t.text).later().by_itself(), now, fx);
            }
        }
        self.push_timers(now, fx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_to_the_harness_is_told_from_an_answer() {
        assert_eq!(word_of(" DONE.\n"), Some(Word::Done));
        assert_eq!(word_of("**DONE**"), Some(Word::Done));
        assert_eq!(
            word_of("BLOCKED: I need a key"),
            Some(Word::Blocked("I need a key".into()))
        );
        for s in [
            "Done",
            "DONE with the first part",
            "It is DONE",
            "BLOCKEDX",
            "",
        ] {
            assert_eq!(word_of(s), None, "{s}");
        }
        assert!(
            ["", "D", "DONE", "BLOCKED: any text", " *"]
                .iter()
                .all(|s| may_be_word(s))
        );
        assert!(
            !["Do", "DONE with the rest", "I"]
                .iter()
                .any(|s| may_be_word(s))
        );
    }

    #[test]
    fn a_check_that_says_something_else_is_not_met() {
        assert_eq!(check_of("MET"), Check::Met(String::new()));
        assert_eq!(
            check_of("**NOT MET**: two tests fail"),
            Check::NotMet("two tests fail".into())
        );
        assert_eq!(
            check_of("IMPOSSIBLE: no network"),
            Check::Impossible("no network".into())
        );
        assert_eq!(check_of("I think so"), Check::NotMet("I think so".into()));
    }
}
