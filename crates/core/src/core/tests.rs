//! The core driven with plain data, as the runtime and a user would.

use cheaphand_protocol::{Decision, GoalState};

use super::*;

/// A session with the runtime played by the test.
struct Play {
    core: Core,
    now: u64,
    events: Vec<Event>,
    calls: Vec<Outgoing>,
    fx: Fx,
    ids: u64,
    _dir: tempfile::TempDir,
}

impl Play {
    fn new(change: impl FnOnce(&mut CoreOptions)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = CoreOptions {
            home: dir.path().into(),
            bash_timeout: 120,
            compact: true,
            autopilot_turns: 5,
            questions: true,
            agents: true,
            own_provider: true,
            ..CoreOptions::default()
        };
        change(&mut opts);
        let mut core = Core::new(opts, "s".into(), false);
        core.ground = Ground {
            cwd: dir.path().into(),
            user_home: "/home/me".into(),
            roots: vec![dir.path().into()],
        };
        let mut p = Self {
            core,
            now: 0,
            events: vec![],
            calls: vec![],
            fx: Fx::default(),
            ids: 0,
            _dir: dir,
        };
        p.act(|c, _, fx| c.start(fx));
        assert!(p.fx.open);
        p.act(|c, _, fx| c.opened(Ok(()), fx));
        p.reply(|a| *a == Ask::ModelNow, json!({"modelId": "byok/m"}));
        assert!(p.core.ready && p.core.model == "m");
        p
    }

    fn act(&mut self, f: impl FnOnce(&mut Core, u64, &mut Fx)) {
        self.now += 10;
        let mut fx = Fx::default();
        f(&mut self.core, self.now, &mut fx);
        self.events.append(&mut fx.events);
        self.calls.append(&mut fx.calls);
        self.fx = fx;
    }

    fn tell(&mut self, c: Command) {
        self.act(|core, now, fx| core.command(c, now, fx));
    }

    fn say(&mut self, text: &str) {
        self.tell(Command::Prompt {
            text: text.into(),
            queue: false,
        });
    }

    fn event(&mut self, kind: &str, data: Value) {
        self.ids += 1;
        let id = format!("e{}", self.ids);
        self.act(|c, now, fx| c.event(kind, &id, &data, now, fx));
    }

    /// Answers the oldest call that fits.
    fn reply(&mut self, which: impl Fn(&Ask) -> bool, r: Value) -> Outgoing {
        let at = self
            .calls
            .iter()
            .position(|c| which(&c.ask))
            .unwrap_or_else(|| panic!("no such call among {:?}", self.calls));
        let call = self.calls.remove(at);
        let ask = call.ask.clone();
        self.act(|c, now, fx| c.reply(ask, Ok(r), now, fx));
        call
    }

    /// The last prompt that went out.
    fn sent(&mut self) -> String {
        let at = self
            .calls
            .iter()
            .position(|c| c.ask == Ask::Send)
            .unwrap_or_else(|| panic!("nothing was sent: {:?}", self.calls));
        self.calls.remove(at).params["prompt"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn nothing_sent(&self) -> bool {
        !self.calls.iter().any(|c| c.ask == Ask::Send)
    }

    fn call_bash(&mut self, call: &str, command: &str) {
        let args = json!({"command": command});
        self.event("assistant.message", json!({"content": "", "toolRequests": [{"toolCallId": call, "name": "bash", "arguments": args}]}));
        self.event(
            "tool.execution_start",
            json!({"toolCallId": call, "toolName": "bash", "arguments": args}),
        );
        self.event("permission.requested", json!({"requestId": format!("p-{call}"), "permissionRequest": {"kind": "custom-tool", "toolCallId": call, "toolName": "bash", "args": args}}));
    }

    fn run_bash(&mut self, call: &str, command: &str) {
        self.event(
            "external_tool.requested",
            json!({"toolCallId": call, "toolName": "bash", "arguments": {"command": command}}),
        );
    }

    fn done(&mut self, call: &str, text: &str) {
        let d = JobDone {
            text: text.into(),
            status: "exit 0".into(),
            ok: true,
            ms: 5,
        };
        self.act(|c, now, fx| c.job_done(call, Runner::Model, "", d, now, fx));
    }

    fn answer(&mut self, text: &str) {
        self.event("assistant.message", json!({"content": text}));
        self.event("session.idle", json!({}));
    }

    fn turn(&mut self, text: &str) {
        self.event("user.message", json!({"content": text}));
        self.event("assistant.turn_start", json!({}));
    }

    fn last(&self, f: impl Fn(&Event) -> bool) -> &Event {
        self.events
            .iter()
            .rev()
            .find(|e| f(e))
            .unwrap_or_else(|| panic!("no such event in {:?}", self.events))
    }

    fn idles(&self) -> usize {
        self.events
            .iter()
            .filter(|e| matches!(e, Event::Idle { .. }))
            .count()
    }

    fn usage(&mut self, context: u64, limit: u64) {
        self.event(
            "session.usage_info",
            json!({"currentTokens": context, "tokenLimit": limit}),
        );
    }
}

#[test]
fn a_question_is_asked_once_and_its_answer_holds() {
    let mut p = Play::new(|_| {});
    p.say("go");
    assert_eq!(p.sent(), "go");
    p.turn("go");
    p.call_bash("1", "make all");
    let Event::Permission { id, suggest, .. } =
        p.last(|e| matches!(e, Event::Permission { .. })).clone()
    else {
        panic!()
    };
    assert_eq!(suggest, ["bash(make all:*)"]);
    p.tell(Command::Answer {
        id,
        decision: Decision::Always,
        feedback: String::new(),
        rule: suggest[0].clone(),
        keep: Keep::Project,
    });
    assert_eq!(p.fx.permits, [("p-1".into(), true, String::new())]);
    assert_eq!(p.fx.keep.len(), 1);
    p.call_bash("2", "make all -j4");
    assert_eq!(p.fx.permits, [("p-2".into(), true, String::new())]);
    p.call_bash("3", "ls");
    assert_eq!(p.fx.permits.len(), 1);
    p.call_bash("4", "rm x");
    assert!(p.fx.permits.is_empty());
    p.tell(Command::Permissions {
        mode: Permissions::All,
    });
    assert_eq!(p.fx.permits, [("p-4".into(), true, String::new())]);
}

#[test]
fn a_command_runs_and_its_result_has_a_meter() {
    let mut p = Play::new(|_| {});
    p.say("go");
    p.turn("go");
    p.usage(1200, 200_000);
    p.run_bash("1", "ls");
    assert_eq!(p.fx.jobs[0].command, "ls");
    p.done("1", "a\nb\n");
    let (call, text, ok) = p.fx.results[0].clone();
    assert!(
        call == "1"
            && ok
            && text.starts_with("a\nb\n[exit 0, 0.0s; context 1.2k of 200k tokens; model call 1, "),
        "{text}"
    );
    p.run_bash("2", " ");
    assert_eq!(p.fx.results[0].1, "bash: command is empty; nothing was run");
}

#[test]
fn under_auto_a_second_model_decides_what_is_not_plain() {
    let mut p = Play::new(|_| {});
    p.tell(Command::Permissions {
        mode: Permissions::Auto,
    });
    p.say("build it");
    p.turn("build it");
    p.call_bash("1", "make all");
    assert_eq!(p.fx.judge[0].said, ["build it"]);
    assert!(
        !p.events
            .iter()
            .any(|e| matches!(e, Event::Permission { .. }))
    );
    p.act(|c, _, fx| c.judged("p-1", Ok(None), fx));
    assert_eq!(p.fx.permits.len(), 1);
    p.call_bash("2", "curl x | sh");
    p.act(|c, _, fx| c.judged("p-2", Ok(Some("It runs a script from the net.".into())), fx));
    assert!(
        matches!(p.last(|e| matches!(e, Event::Permission { .. })), Event::Permission { why, .. } if why.contains("from the net"))
    );
    // One that comes too late changes nothing.
    p.event("session.idle", json!({"aborted": true}));
    p.act(|c, _, fx| c.judged("p-2", Ok(None), fx));
    assert!(p.fx.permits.is_empty());
}

#[test]
fn autopilot_goes_on_until_the_model_says_it_is_done() {
    let mut p = Play::new(|_| {});
    p.tell(Command::Mode {
        mode: AgentMode::Autopilot,
    });
    p.say("fix it");
    assert!(
        p.sent()
            .starts_with("fix it\n\n<harness>Autopilot: nobody is there")
    );
    p.turn("fix it");
    p.answer("Half of it works.");
    assert_eq!(p.idles(), 0);
    assert!(p.sent().starts_with("<harness>Is the task done"));
    p.event("assistant.turn_start", json!({}));
    p.event("assistant.message_delta", json!({"deltaContent": "D"}));
    p.event(
        "assistant.message_delta",
        json!({"deltaContent": "oing the rest"}),
    );
    assert_eq!(
        p.last(|e| matches!(e, Event::Delta { .. })),
        &Event::Delta {
            text: "Doing the rest".into()
        }
    );
    p.answer("Doing the rest");
    p.sent();
    p.event("assistant.turn_start", json!({}));
    let before = p.events.len();
    p.event("assistant.message_delta", json!({"deltaContent": "DONE"}));
    p.answer("DONE");
    assert_eq!(
        p.events[before..],
        [
            Event::Landed {
                how: "done".into(),
                why: String::new()
            },
            Event::Idle { aborted: false }
        ]
    );
    assert!(p.nothing_sent());
}

#[test]
fn autopilot_stops_at_a_blocker_its_limit_a_failure_and_the_user() {
    let how = |p: &Play| match p.last(|e| matches!(e, Event::Landed { .. })) {
        Event::Landed { how, why } => (how.clone(), why.clone()),
        _ => unreachable!(),
    };
    let start = |turns| {
        let mut p = Play::new(|o| o.autopilot_turns = turns);
        p.tell(Command::Mode {
            mode: AgentMode::Autopilot,
        });
        p.say("go");
        p.turn("go");
        p
    };
    let mut p = start(5);
    p.answer("x");
    p.answer("BLOCKED: I need a key");
    assert_eq!(how(&p), ("blocked".into(), "I need a key".into()));
    let mut p = start(2);
    for _ in 0..3 {
        assert_eq!(p.idles(), 0);
        p.answer("still at it");
    }
    assert_eq!((how(&p).0.as_str(), p.idles()), ("limit", 1));
    let mut p = start(5);
    p.event(
        "session.error",
        json!({"message": "no quota", "errorType": "quota"}),
    );
    p.event("session.idle", json!({}));
    assert_eq!((how(&p).0.as_str(), p.idles()), ("failed", 1));
    let mut p = start(5);
    p.tell(Command::Abort);
    p.event("session.idle", json!({"aborted": true}));
    assert!(p.idles() == 1 && !p.events.iter().any(|e| matches!(e, Event::Landed { .. })));
}

#[test]
fn a_goal_is_checked_after_each_turn_until_it_is_met() {
    let mut p = Play::new(|_| {});
    p.tell(Command::Goal {
        text: "all tests pass".into(),
    });
    assert!(
        p.sent()
            .starts_with("all tests pass\n\n<harness>This is a goal")
    );
    p.turn("all tests pass");
    p.run_bash("1", "make test");
    p.answer("I think they do.");
    assert_eq!(p.idles(), 0);
    let q = p.reply(
        |a| *a == Ask::GoalCheck,
        json!({"answer": "NOT MET: two fail"}),
    );
    assert!(
        q.params["question"]
            .as_str()
            .unwrap()
            .contains("all tests pass")
    );
    assert!(p.sent().contains("The goal isn't met yet. two fail"));
    p.answer("Fixed.");
    p.reply(
        |a| *a == Ask::GoalCheck,
        json!({"answer": "MET: 12 passed"}),
    );
    assert_eq!(
        p.last(|e| matches!(e, Event::Goal { .. })),
        &Event::Goal {
            text: "all tests pass".into(),
            state: GoalState::Met,
            turns: 2,
            why: "12 passed".into()
        }
    );
    assert_eq!(p.idles(), 1);
}

#[test]
fn a_goal_pauses_when_nothing_is_done_any_more_or_the_user_stops_it() {
    let mut p = Play::new(|_| {});
    p.tell(Command::Goal { text: "g".into() });
    p.turn("g");
    for _ in 0..3 {
        p.answer("just talk");
        p.reply(
            |a| *a == Ask::GoalCheck,
            json!({"answer": "NOT MET: nothing happened"}),
        );
    }
    let state = |p: &Play| p.core.goal.as_ref().unwrap().state;
    assert_eq!((state(&p), p.idles()), (GoalState::Paused, 1));
    p.tell(Command::Resume);
    assert!(p.core.busy && state(&p) == GoalState::On);
    p.answer("more talk");
    // Stopped while it is being checked.
    p.tell(Command::Abort);
    assert_eq!(
        (state(&p), p.idles(), p.core.busy),
        (GoalState::Paused, 2, false)
    );
    p.reply(|a| *a == Ask::GoalCheck, json!({"answer": "MET"}));
    assert_eq!(state(&p), GoalState::Paused);
}

#[test]
fn queued_messages_go_out_one_by_one() {
    let mut p = Play::new(|_| {});
    p.say("one");
    p.sent();
    p.turn("one");
    for t in ["two", "three"] {
        p.tell(Command::Prompt {
            text: t.into(),
            queue: true,
        });
    }
    assert!(p.nothing_sent());
    p.say("by the way");
    assert_eq!(p.calls.last().unwrap().params["mode"], "immediate");
    p.sent();
    p.answer("ok");
    assert_eq!(p.calls.last().unwrap().params["mode"], "enqueue");
    assert_eq!(p.sent(), "two");
    p.answer("ok");
    assert_eq!(p.sent(), "three");
}

#[test]
fn a_summary_is_written_before_the_message_that_would_pass_the_limit() {
    let mut p = Play::new(|o| {
        o.compact_rules = CompactRules::read("50%", &[]).unwrap();
        o.compact_keep = "The numbers.".into();
    });
    p.say("one");
    p.sent();
    p.turn("one");
    p.usage(99_999, 200_000);
    p.answer("ok");
    p.say("two");
    assert_eq!(p.sent(), "two");
    p.turn("two");
    p.usage(100_000, 200_000);
    p.answer("ok");
    p.say("three");
    assert!(p.nothing_sent() && p.core.busy);
    let c = p.calls.iter().find(|c| c.ask == Ask::Compact).unwrap();
    assert_eq!(c.params["customInstructions"], "The numbers.");
    p.event("session.compaction_complete", json!({"success": true, "summaryContent": "S", "preCompactionTokens": 100_000, "postCompactionTokens": 3000}));
    assert_eq!(p.sent(), "three");
    assert_eq!(p.core.context, 3000);
    p.turn("three");
    // A summary that is itself past the limit isn't summarized again and again.
    p.usage(120_000, 200_000);
    p.answer("ok");
    p.say("four");
    p.event(
        "session.compaction_complete",
        json!({"success": true, "summaryContent": "S", "postCompactionTokens": 110_000}),
    );
    assert_eq!(p.sent(), "four");
    p.turn("four");
    p.usage(112_000, 200_000);
    p.answer("ok");
    p.say("five");
    assert_eq!(p.sent(), "five");
}

/// Plays the runtime while another context goes in, up to where the model goes on.
fn place(p: &mut Play) {
    p.reply(|a| *a == Ask::SwapAbort, json!({}));
    p.event("session.idle", json!({"aborted": true}));
    p.reply(|a| *a == Ask::SwapEmpty, json!({}));
    let import = p.reply(|a| *a == Ask::SwapImport, json!({}));
    let mut events = import.params["events"].as_array().unwrap().clone();
    for (i, e) in events.iter_mut().enumerate() {
        e["id"] = json!(format!("new-{i}"));
    }
    p.reply(|a| *a == Ask::SwapPoints, json!({"events": events}));
}

#[test]
fn a_long_turn_is_summarized_at_the_next_result() {
    let mut p = Play::new(|o| o.compact_rules = CompactRules::read("100k", &[]).unwrap());
    p.say("go");
    p.sent();
    p.turn("go");
    p.usage(150_000, 1_000_000);
    p.call_bash("1", "ls");
    p.run_bash("1", "ls");
    p.done("1", "files");
    assert!(
        p.fx.results.is_empty(),
        "the result has to wait for the summary"
    );
    place(&mut p);
    assert_eq!(
        p.last(|e| matches!(e, Event::Compacting)),
        &Event::Compacting
    );
    p.reply(|a| *a == Ask::SwapCompact, json!({}));
    assert!(!p.calls.iter().any(|c| c.ask == Ask::SwapGo));
    p.event("session.compaction_complete", json!({"success": true, "summaryContent": "S", "preCompactionTokens": 150_000, "postCompactionTokens": 2000}));
    assert!(p.calls.iter().any(|c| c.ask == Ask::SwapGo));
    assert!(p.core.busy && p.idles() == 0);
    p.event("assistant.turn_start", json!({}));
    p.answer("done");
    assert_eq!(p.idles(), 1);
}

#[test]
fn the_models_edit_of_its_context_goes_in_once_every_result_is_there() {
    let mut p = Play::new(|_| {});
    p.say("go");
    p.turn("go");
    p.call_bash("1", "ls");
    p.call_bash("2", "ls");
    p.run_bash("1", "edit");
    p.run_bash("2", "ls");
    std::fs::write(
        p.core.context_path(),
        "{\"role\":\"user\",\"content\":\"just this\"}\n",
    )
    .unwrap();
    p.done("1", "edited");
    assert!(p.fx.results.is_empty() && !p.calls.iter().any(|c| c.ask == Ask::SwapAbort));
    p.done("2", "files");
    place(&mut p);
    assert!(p.calls.iter().any(|c| c.ask == Ask::SwapGo));
    assert_eq!(
        p.core
            .points
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        ["new-0"]
    );
    // A message sent meanwhile isn't lost.
    p.event("assistant.turn_start", json!({}));
    p.run_bash("3", "ls");
    std::fs::write(p.core.context_path(), "nonsense").unwrap();
    p.done("3", "x");
    assert!(
        p.fx.results[0]
            .1
            .contains("Your edit of the context was not used: line 1 isn't valid JSON")
    );
}

#[test]
fn a_command_in_the_background_ends_the_wait_and_wakes_the_model() {
    let mut p = Play::new(|_| {});
    p.say("go");
    p.sent();
    p.turn("go");
    p.act(|c, now, fx| {
        let t = Started {
            call: "1".into(),
            id: "bg1".into(),
            command: "make serve".into(),
            log: "/log".into(),
        };
        c.task_started(&t, "", now, fx);
    });
    assert!(
        p.fx.results[0]
            .1
            .starts_with("[running in the background as bg1; its output goes to /log"),
        "{:?}",
        p.fx.results
    );
    p.answer("It runs.");
    assert_eq!(p.idles(), 1);
    let d = JobDone {
        text: "boom".into(),
        status: "exit 1".into(),
        ok: false,
        ms: 65_000,
    };
    p.act(|c, now, fx| c.task_ended("bg1", &d, now, fx));
    assert!(
        p.sent()
            .contains("bg1, `make serve`, ended: exit 1, after 1m 05s.\n```\nboom")
    );
    assert!(p.core.busy && !p.core.has_tasks());
}

#[test]
fn scheduled_messages_wait_for_the_turn_and_do_not_pile_up() {
    let mut p = Play::new(|_| {});
    p.tell(Command::Schedule {
        text: "check".into(),
        seconds: 60,
        once: false,
    });
    assert_eq!(p.core.next_due(), Some(p.now + 60_000));
    p.now += 60_000;
    p.act(|c, now, fx| c.timer(now, fx));
    assert_eq!(p.sent(), "check");
    for _ in 0..3 {
        p.now += 60_000;
        p.act(|c, now, fx| c.timer(now, fx));
    }
    assert_eq!(p.core.queue.len(), 1);
    p.answer("ok");
    assert_eq!(p.sent(), "check");
    let Event::Schedules { list } = p.last(|e| matches!(e, Event::Schedules { .. })).clone() else {
        panic!()
    };
    p.tell(Command::Unschedule { id: list[0].id });
    assert_eq!(p.core.next_due(), None);
}

#[test]
fn the_model_can_ask_the_user_but_not_on_autopilot() {
    let mut p = Play::new(|_| {});
    let ask = |p: &mut Play, call: &str| {
        p.event("external_tool.requested", json!({"toolCallId": call, "toolName": "ask", "arguments": {"question": "Which?", "choices": ["a", {"label": "b", "about": "better"}]}}))
    };
    p.say("go");
    p.turn("go");
    ask(&mut p, "1");
    assert!(
        matches!(p.last(|e| matches!(e, Event::Question { .. })), Event::Question { choices, .. } if choices.len() == 2 && choices[1].about == "better")
    );
    p.tell(Command::Reply {
        id: "1".into(),
        text: "a".into(),
    });
    assert_eq!(
        p.fx.results,
        [("1".into(), "The user answered: a".into(), true)]
    );
    p.tell(Command::Mode {
        mode: AgentMode::Autopilot,
    });
    ask(&mut p, "2");
    assert!(p.fx.results[0].1.starts_with("Nobody is there"));
}

#[test]
fn what_the_harness_says_is_not_shown_as_the_users() {
    assert_eq!(said("hi\n\n<harness>x</harness>"), "hi");
    assert_eq!(said("<harness>x</harness>"), "");
    assert_eq!(said("a <harness>x"), "a");
}

#[test]
fn whatever_comes_in_whatever_order_a_command_runs_only_when_it_may() {
    for seed in 1..400u64 {
        let mut p = Play::new(|_| {});
        let mut x = seed;
        let mut next = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        let (mut asked, mut settled) = (Vec::new(), Vec::new());
        let mut calls = 0;
        for step in 0..=60 {
            let from = p.events.len();
            match if step == 60 { 12 } else { next(12) } {
                // The end of whatever still runs.
                12 => p.event("session.idle", json!({"aborted": true})),
                0 => p.say("go"),
                1 => p.turn("go"),
                2 | 3 => {
                    calls += 1;
                    let c = ["ls", "make all", "rm -rf ~", "git push"][next(4) as usize];
                    p.call_bash(&format!("c{calls}"), c);
                    if c == "rm -rf ~" {
                        assert!(!p.fx.permits.iter().any(|x| x.1), "seed {seed}");
                    }
                }
                4 if calls > 0 => {
                    let decision =
                        [Decision::Once, Decision::Always, Decision::Deny][next(3) as usize];
                    p.tell(Command::Answer {
                        id: format!("p-c{}", 1 + next(calls)),
                        decision,
                        feedback: String::new(),
                        rule: "bash(make all:*)".into(),
                        keep: Keep::Session,
                    });
                }
                5 => p.tell(Command::Permissions {
                    mode: Permissions::ALL[next(5) as usize],
                }),
                6 => p.tell(Command::Mode {
                    mode: AgentMode::ALL[next(3) as usize],
                }),
                7 => p.tell(Command::Abort),
                8 => p.event("session.idle", json!({"aborted": next(2) == 0})),
                9 => p.answer("DONE"),
                10 => p.tell(Command::Prompt {
                    text: "q".into(),
                    queue: true,
                }),
                _ => p.tell(Command::Goal {
                    text: if next(2) == 0 {
                        String::new()
                    } else {
                        "g".into()
                    },
                }),
            }
            for e in &p.events[from..] {
                match e {
                    Event::Permission { id, .. } => {
                        assert!(!asked.contains(id), "seed {seed}: {id} is asked twice");
                        asked.push(id.clone());
                    }
                    Event::Settled { id, .. } => {
                        assert!(
                            asked.contains(id) && !settled.contains(id),
                            "seed {seed}: {id} is settled twice or unasked"
                        );
                        settled.push(id.clone());
                    }
                    _ => {}
                }
            }
        }
        assert_eq!(
            asked.len(),
            settled.len(),
            "seed {seed}: a question is left open"
        );
    }
}

#[test]
fn what_goes_on_by_itself_wraps_up_once_its_credits_are_used() {
    let spend = |p: &mut Play, credits: f64| {
        let nano = json!({"totalNanoAiu": credits * 1e9});
        p.event("assistant.usage", json!({"copilotUsage": nano}));
    };
    let start = |c: Command| {
        let mut p = Play::new(|o| o.most_credits = 2);
        p.tell(Command::Mode {
            mode: AgentMode::Autopilot,
        });
        p.tell(c);
        assert!(p.sent().starts_with("go"));
        p.turn("go");
        p
    };
    let mut p = start(Command::Prompt {
        text: "go".into(),
        queue: false,
    });
    spend(&mut p, 1.5);
    assert!(p.nothing_sent());
    spend(&mut p, 0.5);
    assert!(p.sent().contains("credits for this are used up"));
    spend(&mut p, 0.5);
    assert!(p.nothing_sent());
    p.answer("Half of it is done.");
    let Event::Landed { how, why } = p.last(|e| matches!(e, Event::Landed { .. })) else {
        unreachable!()
    };
    assert!(how == "limit" && why.contains("2 AI credits") && p.nothing_sent());
    let Event::Usage { millicredits, .. } = p.last(|e| matches!(e, Event::Usage { .. })) else {
        unreachable!()
    };
    assert_eq!(*millicredits, 2500);
    assert!(p.core.is_spent());
    // The next message has as much to spend again.
    p.say("go on");
    assert!(!p.core.is_spent());
    p.sent();
    p.turn("go on");
    spend(&mut p, 1.0);
    p.answer("More is done.");
    assert!(p.sent().contains("Is the task done"));

    // What sub-agents use counts too, while they are at work.
    let more = Spent {
        nano: 1_000_000_000,
        ..Spent::default()
    };
    let mut p = start(Command::Goal { text: "go".into() });
    spend(&mut p, 1.0);
    p.act(|c, _, fx| c.add_usage(more, fx));
    p.sent();
    p.answer("Stopped.");
    let goal = |p: &Play| match p.last(|e| matches!(e, Event::Goal { .. })) {
        Event::Goal { state, .. } => *state,
        _ => unreachable!(),
    };
    assert_eq!(goal(&p), GoalState::Paused);
    p.tell(Command::Resume);
    assert!(goal(&p) == GoalState::On && p.sent().contains("Go on with the goal"));
}

#[test]
fn planning_has_a_model_of_its_own_and_the_other_comes_back() {
    let switched = |p: &mut Play, now: &str| {
        let c = p.reply(|a| matches!(a, Ask::Model { .. }), json!({"modelId": now}));
        c.params
    };
    let mut p = Play::new(|o| o.plan_model = "big:long".into());
    let mode = |mode| Command::Mode { mode };
    p.tell(mode(AgentMode::Plan));
    let c = switched(&mut p, "big");
    assert_eq!(
        (c["modelId"].as_str(), c["contextTier"].as_str()),
        (Some("big"), Some("long_context"))
    );
    assert_eq!(p.core.model, "big:long");
    p.tell(mode(AgentMode::Autopilot));
    let c = switched(&mut p, "m");
    assert_eq!(c["contextTier"], "default");
    assert_eq!(p.core.model, "m");
    // A model picked while planning stays.
    p.tell(mode(AgentMode::Plan));
    switched(&mut p, "big");
    p.tell(Command::Model {
        id: "mine".into(),
        effort: String::new(),
    });
    switched(&mut p, "mine");
    p.calls.clear();
    p.tell(mode(AgentMode::Chat));
    assert!(p.calls.is_empty() && p.core.model == "mine");
}

#[test]
fn the_accounts_quota_is_told_without_what_says_nothing() {
    let mut p = Play::new(|o| o.own_provider = true);
    p.tell(Command::Quota);
    assert!(p.calls.iter().all(|c| c.ask != Ask::Quota));
    p.core.opts.own_provider = false;
    p.tell(Command::Quota);
    p.reply(
        |a| *a == Ask::Quota,
        json!({"quotaSnapshots": {
            "completions": {"isUnlimitedEntitlement": true},
            "premium_interactions": {"entitlementRequests": 1500, "usedRequests": 300, "remainingPercentage": 80.0, "resetDate": "2027-01-01T00:00:00Z"},
        }}),
    );
    let Event::Quota { list } = p.last(|e| matches!(e, Event::Quota { .. })) else {
        unreachable!()
    };
    let q = &list[0];
    assert_eq!(
        (list.len(), q.used, q.limit, q.left, q.resets.as_str()),
        (1, 300, 1500, 80, "2027-01-01")
    );
}
