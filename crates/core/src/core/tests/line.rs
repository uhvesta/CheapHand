//! What waits, against a stand-in for the runtime that takes messages as the real one does, answers
//! in any order and may be anywhere in its turn.

use std::collections::VecDeque;

use cheaphand_protocol::{Event, Queued, Waits};
use serde_json::{Value, json};

use super::*;

/// What the runtime does with what the core asks of it.
#[derive(Default)]
struct Rt {
    running: bool,
    steer: Vec<(String, String)>,
    /// What came for a turn of its own while another one ran.
    next: VecDeque<(String, String)>,
    /// What the model was told, and the commands that were done, in order.
    had: Vec<String>,
    events: VecDeque<(String, Value)>,
    answers: Vec<(Ask, Result<Value, String>)>,
    names: u64,
    /// The message that began the turn, and how much was had before it, until the model answers.
    began: Option<(String, String, usize)>,
    /// The user stopped something.
    stops: bool,
    /// A turn was stopped to take back the message that began it.
    pulled: bool,
    /// The summaries that were given up.
    given_up: u64,
}

impl Rt {
    fn begins(&mut self, name: &str, prompt: &str) {
        self.running = true;
        self.began = Some((name.into(), prompt.into(), self.had.len()));
        self.reads(name, prompt);
        self.events
            .push_back(("assistant.turn_start".into(), json!({})));
    }

    fn reads(&mut self, name: &str, prompt: &str) {
        self.had.extend(
            said(prompt)
                .lines()
                .filter(|l| !l.is_empty())
                .map(str::to_owned),
        );
        let data = json!({"content": prompt, "messageId": name});
        self.events.push_back(("user.message".into(), data));
    }

    fn take(&mut self, c: &Outgoing) {
        let text = |k: &str| c.params[k].as_str().unwrap_or_default().to_owned();
        let at = self.steer.iter().position(|s| s.0 == text("messageId"));
        let same = at.filter(|at| self.steer[*at].1 == text("expectedPrompt"));
        let r = match c.method {
            "session.send" => {
                self.names += 1;
                let name = format!("m{}", self.names);
                if self.running && text("mode") == "enqueue" {
                    self.next.push_back((name.clone(), text("prompt")));
                } else if self.running {
                    self.steer.push((name.clone(), text("prompt")));
                } else {
                    self.begins(&name, &text("prompt"));
                }
                Ok(json!({"messageId": name}))
            }
            "session.queue.appendSteering" => {
                if let Some(at) = same {
                    let more = format!("\n\n{}", text("prompt"));
                    self.steer[at].1.push_str(&more);
                }
                Ok(json!({"updated": same.is_some()}))
            }
            "session.queue.withdrawMessage" => {
                let is = |b: &mut (String, String, usize)| {
                    b.0 == text("messageId") && b.1 == text("expectedPrompt")
                };
                let began = self.began.take_if(is).filter(|_| self.running);
                if let Some(at) = same {
                    self.steer.remove(at);
                } else if let Some((_, _, had)) = &began {
                    self.had.truncate(*had);
                    self.pulled = true;
                    self.running = false;
                    self.steer.clear();
                    self.is_over(json!({"aborted": true}));
                }
                let removed = same.is_some() || began.is_some();
                Ok(json!({"removed": removed, "interrupted": began.is_some()}))
            }
            "session.queue.pendingItems" => {
                let all: Vec<_> = self.steer.iter().map(|s| s.1.clone()).collect();
                Ok(json!({"steeringMessages": all, "items": []}))
            }
            "session.abort" => {
                self.stops = true;
                if std::mem::take(&mut self.running) {
                    self.steer.clear();
                    self.is_over(json!({"aborted": true}));
                }
                Ok(json!({}))
            }
            "session.sendMessages" => {
                self.running = true;
                self.events
                    .push_back(("assistant.turn_start".into(), json!({})));
                Ok(json!({}))
            }
            "session.history.abortManualCompaction" => {
                self.given_up += 1;
                Ok(json!({}))
            }
            "session.model.switchTo" => {
                assert!(!self.running, "the model is changed in a turn");
                self.had.push(format!("/model {}", text("modelId")));
                Ok(json!({"modelId": text("modelId")}))
            }
            "session.getMessages" => {
                // Where stops cross with what goes in, a turn may be taken for over that isn't, and
                // the runtime refuses.
                assert!(
                    !self.running || self.stops || self.pulled,
                    "it is summarized in a turn"
                );
                if let Ask::PillKeep(w) = &c.ask {
                    self.had.push(format!("/compact {}", w.focus));
                }
                Err("no".to_owned())
            }
            _ => Ok(json!({})),
        };
        self.answers.push((c.ask.clone(), r));
    }

    /// The turn comes to a step, or to its end.
    fn goes_on(&mut self, ends: bool, fails: bool) {
        if !self.running {
            return;
        }
        self.began = None;
        if ends && fails {
            self.running = false;
            self.steer.clear();
            self.events
                .push_back(("session.error".into(), json!({"message": "x"})));
            return self.is_over(json!({}));
        }
        self.events
            .push_back(("assistant.message".into(), json!({"content": "ok"})));
        if ends && !self.steer.is_empty() {
            // One that no step was left for begins a turn, and the others go into that.
            let (name, prompt) = self.steer.remove(0);
            return self.begins(&name, &prompt);
        }
        for (name, prompt) in std::mem::take(&mut self.steer) {
            self.reads(&name, &prompt);
        }
        if ends {
            self.is_over(json!({}));
        }
    }

    /// A turn is over, and another one may begin.
    fn is_over(&mut self, how: Value) {
        self.running = false;
        if let Some((name, prompt)) = self.next.pop_front() {
            return self.begins(&name, &prompt);
        }
        self.events.push_back(("session.idle".into(), how));
    }
}

struct Both {
    p: Play,
    rt: Rt,
}

impl Both {
    fn new(change: impl FnOnce(&mut CoreOptions)) -> Self {
        let p = Play::new(change);
        let mut b = Self {
            p,
            rt: Rt::default(),
        };
        b.pass();
        b
    }

    /// The runtime gets what the core asks of it.
    fn pass(&mut self) {
        for c in std::mem::take(&mut self.p.calls) {
            self.rt.take(&c);
        }
    }

    fn tell(&mut self, c: Command) {
        self.p.tell(c);
        self.pass();
    }

    fn hear(&mut self) -> bool {
        let Some((kind, data)) = self.rt.events.pop_front() else {
            return false;
        };
        self.p.event(&kind, data);
        self.pass();
        true
    }

    fn answer(&mut self, at: usize) -> bool {
        if self.rt.answers.is_empty() {
            return false;
        }
        let at = at % self.rt.answers.len();
        // What still waits is told after what was read before.
        if matches!(self.rt.answers[at].0, Ask::Pending(_)) {
            while self.hear() {}
        }
        let (ask, r) = self.rt.answers.remove(at);
        self.p.act(|c, now, fx| c.reply(ask, r, now, fx));
        self.pass();
        true
    }

    fn settle(&mut self) {
        while self.answer(0) || self.hear() {}
    }

    /// Until nothing is left to do.
    fn finish(&mut self) {
        for _ in 0..200 {
            self.settle();
            self.rt.goes_on(true, false);
        }
        self.settle();
    }

    fn say(&mut self, text: &str) {
        self.tell(Command::Prompt {
            text: text.into(),
            queue: false,
        });
    }

    fn say_later(&mut self, text: &str) {
        self.tell(Command::Prompt {
            text: text.into(),
            queue: true,
        });
    }

    fn compact(&mut self, focus: &str) {
        let c = json!({"focus": focus});
        self.tell(Command::from_params("compact", &c).unwrap());
    }

    fn model(&mut self, id: &str) {
        self.tell(Command::Model {
            id: id.into(),
            effort: String::new(),
        });
    }

    fn take_back(&mut self) {
        self.tell(Command::TakeBack { id: 0, to: 7 });
    }

    fn waits(&self) -> Vec<Queued> {
        let mut all = self.p.events.iter().rev();
        all.find_map(|e| match e {
            Event::Queue { list, .. } => Some(list.clone()),
            _ => None,
        })
        .unwrap_or_default()
    }

    fn texts(&self) -> Vec<String> {
        self.waits().into_iter().map(|q| q.text).collect()
    }

    /// What was taken back.
    fn back(&self) -> Vec<String> {
        let all = self.p.events.iter();
        all.filter_map(|e| match e {
            Event::TakenBack { to: 7, text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
    }

    /// What shows in the conversation as said.
    fn shown(&self) -> Vec<String> {
        let mut all: Vec<String> = Vec::new();
        for e in &self.p.events {
            match e {
                Event::User { text } => all.push(text.clone()),
                Event::Unsaid { text } => {
                    let at = all.iter().rposition(|t| t == text).unwrap();
                    all.remove(at);
                }
                _ => {}
            }
        }
        all
    }
}

#[test]
fn a_second_message_joins_the_one_that_waits_and_both_come_back() {
    let mut b = Both::new(|_| {});
    b.say("go");
    b.settle();
    b.say("one");
    assert_eq!(b.waits()[0].what, Waits::Step);
    // Before the runtime has said that it has the first.
    b.say("two");
    b.settle();
    b.say("three");
    b.settle();
    assert_eq!(b.texts(), ["one\ntwo\nthree"]);
    assert_eq!(b.rt.steer[0].1, "one\n\ntwo\n\nthree");
    // Not in the conversation, since the model doesn't know of it.
    assert_eq!(b.shown(), ["go"]);
    b.take_back();
    b.settle();
    assert_eq!(b.back(), ["one\ntwo\nthree"]);
    assert!(b.texts().is_empty() && b.rt.steer.is_empty());
    b.say("one, two");
    b.settle();
    b.rt.goes_on(false, false);
    b.settle();
    assert_eq!(b.shown(), ["go", "one, two"]);
    assert!(b.texts().is_empty());
}

#[test]
fn what_is_just_going_in_is_neither_added_to_nor_taken_back() {
    let mut b = Both::new(|_| {});
    b.say("go");
    b.settle();
    b.say("one");
    b.settle();
    // The model reads it, and nobody here has heard of that.
    b.rt.goes_on(false, false);
    b.say("two");
    b.take_back();
    while b.answer(0) {}
    b.settle();
    // The first is gone, and what wasn't in it comes back.
    assert_eq!(b.back(), ["two"]);
    assert_eq!(b.shown(), ["go", "one"]);
    b.say("three");
    b.settle();
    b.rt.goes_on(false, false);
    b.take_back();
    b.settle();
    assert_eq!(b.back(), ["two", ""]);
    assert_eq!(b.shown(), ["go", "one", "three"]);
}

#[test]
fn one_that_the_runtime_doesnt_take_goes_back_to_whoever_wants_it() {
    let mut p = Play::new(|_| {});
    p.say("go");
    p.sent();
    p.turn("go");
    p.say("one");
    p.tell(Command::TakeBack { id: 0, to: 7 });
    p.say("two");
    p.refuse(|a| matches!(a, Ask::Give { .. }), "no");
    let back = |e: &Event| matches!(e, Event::TakenBack { to: 7, text, .. } if text == "one");
    assert!(p.events.iter().any(back));
    p.reply(
        |a| matches!(a, Ask::Give { .. }),
        json!({"messageId": "m2"}),
    );
    p.event("user.message", json!({"content": "two", "messageId": "m2"}));
    let said = |t: &str| p.events.contains(&Event::User { text: t.into() });
    assert!(said("two") && !said("one"));
    assert!(!p.core.has_line());
}

#[test]
fn messages_and_commands_are_done_in_the_order_they_were_said_in() {
    let mut b = Both::new(|_| {});
    b.say("go");
    b.settle();
    b.say("a");
    b.compact("x");
    b.say("b");
    b.say_later("c");
    b.model("other");
    b.say("d");
    b.settle();
    let kinds: Vec<_> = b.waits().into_iter().map(|q| q.what).collect();
    let other = Waits::Model {
        model: "other".into(),
        effort: String::new(),
    };
    assert_eq!(
        kinds,
        [Waits::Step, Waits::Command, Waits::Step, other, Waits::Step]
    );
    assert_eq!(b.texts(), ["a", "/compact x", "b\nc", "/model other", "d"]);
    b.finish();
    let all = ["go", "a", "/compact x", "b", "c", "/model other", "d"];
    assert_eq!(b.rt.had, all);
}

#[test]
fn a_command_is_taken_back_like_a_message() {
    let mut b = Both::new(|_| {});
    b.say("go");
    b.settle();
    b.compact("the numbers");
    b.say("b");
    b.take_back();
    b.take_back();
    b.settle();
    assert_eq!(b.back(), ["b", "/compact the numbers"]);
    b.finish();
    assert_eq!(b.rt.had, ["go"]);
}

#[test]
fn another_model_waits_and_only_the_last_one_that_was_picked() {
    let mut b = Both::new(|_| {});
    b.say("go");
    b.settle();
    b.model("one");
    b.say("then");
    b.model("two");
    assert_eq!(b.texts(), ["/model two", "then"]);
    // The one in use takes it away.
    b.model("m");
    assert_eq!(b.texts(), ["then"]);
    b.model("two");
    b.finish();
    assert_eq!(b.rt.had, ["go", "then", "/model two"]);
    let changed = b.p.last(|e| matches!(e, Event::ModelChanged { .. }));
    assert!(matches!(changed, Event::ModelChanged { waited: true, .. }));
    // With nothing at work it changes at once, and nobody has to be told that it did at last.
    b.model("three");
    b.finish();
    let changed = b.p.last(|e| matches!(e, Event::ModelChanged { .. }));
    assert!(matches!(changed, Event::ModelChanged { waited: false, .. }));
}

/// The next turn of its own begins with the other model, and it goes on after a summary.
#[test]
fn an_agent_that_goes_on_by_itself_takes_another_model_between_two_turns() {
    let mut b = Both::new(|_| {});
    b.tell(Command::Mode {
        mode: AgentMode::Autopilot,
    });
    b.say("go");
    b.settle();
    b.model("two");
    b.compact("x");
    b.settle();
    b.rt.goes_on(true, false);
    b.settle();
    assert_eq!(b.rt.had, ["go", "/model two", "/compact x"]);
    assert!(b.p.core.busy && b.rt.running && b.p.idles() == 0);
}

#[test]
fn a_stop_leaves_what_waits_and_it_goes_with_the_next_message() {
    let mut b = Both::new(|_| {});
    b.say("go");
    b.settle();
    b.say("one");
    b.compact("x");
    b.model("two");
    b.settle();
    b.tell(Command::Abort);
    b.settle();
    // Another model has nothing to wait for any more.
    assert_eq!(b.texts(), ["one", "/compact x"]);
    assert_eq!(b.rt.had, ["go", "/model two"]);
    let held = b.p.last(|e| matches!(e, Event::Queue { .. }));
    assert!(matches!(held, Event::Queue { held: true, .. }));
    // What is asked for now doesn't send it.
    b.compact("y");
    b.settle();
    assert_eq!(b.rt.had.last().unwrap(), "/compact y");
    assert_eq!(b.texts().len(), 2);
    b.say("two");
    b.finish();
    assert_eq!(b.rt.had[3..], ["one", "/compact x", "two"]);
}

#[test]
fn forcing_stops_the_step_and_goes_on_with_what_waits() {
    let mut b = Both::new(|_| {});
    b.say("go");
    b.settle();
    b.say("one");
    b.settle();
    b.tell(Command::Force);
    b.settle();
    assert_eq!(b.shown(), ["go", "one"]);
    assert!(b.rt.running && b.p.core.busy && b.texts().is_empty());
    // The model had just read it.
    b.say("two");
    b.settle();
    b.rt.goes_on(false, false);
    b.tell(Command::Force);
    b.settle();
    assert_eq!(b.shown(), ["go", "one", "two"]);
    assert!(b.rt.running && b.p.core.busy);
    // With nothing at work and nothing that waits it does nothing.
    b.finish();
    b.tell(Command::Force);
    assert!(!b.p.core.busy);
}

#[test]
fn forcing_keeps_a_goal_and_a_stop_pauses_it() {
    let mut b = Both::new(|_| {});
    b.tell(Command::Goal { text: "g".into() });
    b.settle();
    b.say("one");
    b.settle();
    b.tell(Command::Force);
    b.settle();
    let state = |b: &Both| b.p.core.goal.as_ref().unwrap().state;
    assert_eq!(state(&b), GoalState::On);
    b.tell(Command::Abort);
    b.settle();
    assert_eq!(state(&b), GoalState::Paused);
}

#[test]
fn a_message_during_a_summary_waits_and_forcing_gives_the_summary_up() {
    let mut p = Play::new(|_| {});
    p.say("go");
    p.sent();
    p.turn("go");
    p.answer("ok");
    p.tell(Command::from_params("compact", &json!({})).unwrap());
    p.say("one");
    assert!(p.nothing_sent());
    let waits = p.last(|e| matches!(e, Event::Queue { .. }));
    assert!(matches!(waits, Event::Queue { list, held: false } if list[0].text == "one"));
    p.tell(Command::Force);
    let stops = |c: &Outgoing| c.method == "session.history.abortManualCompaction";
    assert!(p.calls.iter().any(stops) && p.nothing_sent());
    p.reply(
        |a| matches!(a, Ask::PillKeep(_)),
        json!({"events": [{"type": "user.message", "id": "e1", "data": {"content": "go"}}]}),
    );
    assert!(p.events.contains(&Event::Uncompacted));
    assert_eq!(p.sent(), "one");
    p.turn("one");
    p.answer("ok");
    // One that the user stops leaves it where it is.
    p.tell(Command::from_params("compact", &json!({})).unwrap());
    p.say("two");
    p.tell(Command::Abort);
    p.reply(|a| matches!(a, Ask::PillKeep(_)), json!({"events": []}));
    assert!(p.nothing_sent());
    let waits = p.last(|e| matches!(e, Event::Queue { .. }));
    assert!(matches!(waits, Event::Queue { list, held: true } if list[0].text == "two"));
}

/// The runtime may not have begun with it yet, and a part is asked for as a question.
#[test]
fn a_summary_is_given_up_however_early() {
    let said = |id: &str, kind: &str| json!({"type": kind, "id": id, "data": {"content": id}});
    let all = json!({"events": [
        said("e1", "user.message"),
        said("e2", "assistant.message"),
        said("e3", "user.message"),
        said("e4", "assistant.message"),
    ]});
    let asked = |p: &Play| p.calls.iter().filter(|c| c.ask == Ask::GiveUp).count();
    let begun = |to: &str| {
        let mut p = Play::new(|_| {});
        p.say("go");
        p.sent();
        p.turn("go");
        p.answer("ok");
        p.tell(Command::from_params("compact", &json!({"to": to})).unwrap());
        p.say("one");
        p.reply(|a| matches!(a, Ask::PillKeep(_)), all.clone());
        p.tell(Command::Force);
        assert_eq!(asked(&p), 1);
        p
    };
    let mut p = begun("");
    p.reply(|a| *a == Ask::GiveUp, json!({"aborted": false}));
    assert_eq!(asked(&p), 1, "it is asked again");
    p.reply(|a| *a == Ask::GiveUp, json!({"aborted": true}));
    assert!(asked(&p) == 0 && p.nothing_sent());
    p.refuse(|a| *a == Ask::Compact, "Compaction was cancelled");
    assert_eq!(p.sent(), "one");

    let mut p = begun("e3");
    p.reply(|a| *a == Ask::GiveUp, json!({"aborted": false}));
    assert!(p.events.contains(&Event::Uncompacted));
    assert_eq!(p.sent(), "one");
    // What is answered later goes nowhere.
    p.reply(
        |a| matches!(a, Ask::PillWords(_)),
        json!({"answer": "The gist"}),
    );
    assert!(!p.events.iter().any(|e| matches!(e, Event::Pill { .. })));
}

#[test]
fn what_the_front_end_does_holds_the_rest_up_until_it_is_done() {
    let mut b = Both::new(|_| {});
    b.say("go");
    b.settle();
    let rewind = || Command::Later {
        line: "/rewind".into(),
        then: vec![],
        to: 3,
    };
    b.tell(rewind());
    b.say("one");
    b.rt.goes_on(true, false);
    b.settle();
    let Event::Due { to: 3, id, line } = b.p.last(|e| matches!(e, Event::Due { .. })).clone()
    else {
        panic!()
    };
    assert_eq!((line.as_str(), b.rt.had.len()), ("/rewind", 1));
    b.tell(Command::Done { id });
    b.settle();
    assert_eq!(b.rt.had, ["go", "one"]);
    // One whose window is gone is nobody's any more.
    b.tell(rewind());
    b.say("two");
    b.tell(Command::Gone { to: 3 });
    b.finish();
    assert_eq!(b.rt.had, ["go", "one", "two"]);
}

#[test]
fn what_a_command_says_comes_before_what_was_said_after_it() {
    let mut b = Both::new(|_| {});
    b.say("go");
    b.settle();
    let task = Command::Prompt {
        text: "task".into(),
        queue: false,
    };
    b.tell(Command::Later {
        line: "/plan task".into(),
        then: vec![
            Command::Mode {
                mode: AgentMode::Plan,
            },
            task,
        ],
        to: 0,
    });
    b.say("one");
    b.settle();
    assert_eq!(b.p.core.mode, AgentMode::Chat);
    b.finish();
    assert_eq!(b.rt.had, ["go", "task", "one"]);
    assert_eq!(b.p.core.mode, AgentMode::Plan);
}

/// Nobody has to answer first, and what was asked isn't done.
#[test]
fn forcing_takes_the_question_away_that_the_turn_stands_at() {
    let mut b = Both::new(|_| {});
    b.say("go");
    b.settle();
    b.p.call_bash("c", "rm -rf x");
    b.pass();
    b.p.last(|e| matches!(e, Event::Permission { .. }));
    b.say("one");
    b.settle();
    b.tell(Command::Force);
    b.settle();
    assert_eq!(b.shown(), ["go", "one"]);
    b.p.last(|e| matches!(e, Event::Settled { allowed: false, .. }));
}

/// Whatever happens when, each message comes to the model once or back to the user once, and what
/// was said first is done first.
#[test]
fn nothing_is_lost_or_said_twice_whatever_happens_when() {
    for seed in 1..1500u64 {
        let mut b = Both::new(|_| {});
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut next = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        // In half of them nothing is stopped, so that the order holds for all.
        let calm = seed % 2 == 0;
        let (mut all, mut n) = (Vec::new(), 0);
        for _ in 0..60 {
            match next(if calm { 12 } else { 15 }) {
                0 | 1 => {
                    n += 1;
                    b.say(&format!("s{n}"));
                    all.push(format!("s{n}"));
                }
                2 => {
                    n += 1;
                    b.say_later(&format!("l{n}"));
                    all.push(format!("l{n}"));
                }
                3 if next(2) == 0 => {
                    n += 1;
                    b.compact(&format!("c{n}"));
                    all.push(format!("/compact c{n}"));
                }
                4 => b.take_back(),
                5 => b.rt.goes_on(next(2) == 0, false),
                6..=8 => drop(b.hear()),
                12 => b.tell(Command::Abort),
                13 => b.tell(Command::Force),
                14 => b.rt.goes_on(true, true),
                _ => drop(b.answer(next(50) as usize)),
            }
        }
        b.finish();
        b.say("end");
        b.finish();
        b.say("end");
        b.finish();
        assert!(b.texts().is_empty(), "seed {seed}: {:?}", b.texts());
        let back: Vec<_> = b.back().join("\n").lines().map(str::to_owned).collect();
        let had = &b.rt.had;
        for m in &all {
            let is = |o: &&String| *o == m;
            // A command that there was nothing to do for isn't done.
            let early = m.starts_with('/') && b.p.events.contains(&nothing_yet());
            let times = had.iter().filter(is).count() + back.iter().filter(is).count();
            assert!(
                times == 1 || times == 0 && early,
                "seed {seed}: {m} {times} times\n{had:?}\nback {back:?}"
            );
        }
        let mut shown: Vec<_> = b.shown().join("\n").lines().map(str::to_owned).collect();
        let mut told: Vec<_> = had
            .iter()
            .filter(|h| !h.starts_with('/'))
            .cloned()
            .collect();
        if b.rt.pulled {
            shown.sort();
            told.sort();
        }
        assert_eq!(shown, told, "seed {seed}");
        // What the runtime drops with a turn like that comes after what was only on its way then.
        if calm && !b.rt.pulled {
            let at = |m: &String| had.iter().position(|h| h == m);
            for (i, a) in all.iter().enumerate() {
                for c in &all[i + 1..] {
                    // One for the next step may overtake one for the end of the turn.
                    let same = !(a.starts_with('l') && c.starts_with('s'));
                    if let (Some(a), Some(c)) = (at(a), at(c))
                        && same
                    {
                        assert!(a < c, "seed {seed}: {had:?} of {all:?}");
                    }
                }
            }
        }
    }
}

fn nothing_yet() -> Event {
    Event::Note {
        text: "There is nothing to compact yet.".into(),
    }
}
