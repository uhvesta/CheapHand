//! What waits, and what becomes of it here.

use cheaphand_protocol::{Queued, TaskInfo, Waits};

use super::*;

fn waits(id: u64, text: &str, what: Waits) -> Queued {
    Queued {
        id,
        text: text.into(),
        what,
        comes: false,
    }
}

fn command(id: u64, text: &str) -> Queued {
    waits(id, text, Waits::Command)
}

impl T {
    fn line_is(&mut self, list: Vec<Queued>) {
        self.on(Event::Queue { list, held: false });
    }

    /// What the session was told, but for what a front end asks for by itself.
    fn told(&mut self) -> Vec<(String, Value)> {
        let mut all = self.asks();
        all.retain(|a| a.0.starts_with("session."));
        all
    }

    fn texts(&self) -> Vec<String> {
        self.0.line().into_iter().map(|w| w.text).collect()
    }
}

#[test]
fn up_takes_back_what_waits_and_says_when_it_was_too_late() {
    let mut t = T::new();
    t.on(Event::Busy);
    t.say("one");
    t.line_is(vec![waits(1, "one", Waits::Step)]);
    assert_eq!(t.0.line()[0].when, When::Step);
    assert!(t.0.recall(true));
    assert_eq!(method(&t.asks()), ["session.take_back"]);
    // Nothing is in the box before the session gave it away.
    assert_eq!(t.0.draft(), "");
    t.on(Event::TakenBack {
        to: 1,
        id: 1,
        text: String::new(),
    });
    assert_eq!(t.0.draft(), "");
    assert!(t.0.flashed().unwrap().starts_with("Too late"));
    // What was typed meanwhile stays.
    t.0.typed("more", 4);
    t.on(Event::TakenBack {
        to: 1,
        id: 2,
        text: "two".into(),
    });
    assert_eq!(t.0.draft(), "two\n\nmore");
    // With nothing that waits Up brings back what was sent.
    t.line_is(vec![]);
    t.0.typed("", 0);
    assert!(t.0.recall(true));
    assert_eq!(t.0.draft(), "one");
}

#[test]
fn what_came_by_itself_is_only_taken_away() {
    let mut t = T::new();
    t.on(Event::Busy);
    let comes = Queued {
        comes: true,
        ..waits(3, "look again", Waits::Message)
    };
    t.line_is(vec![comes]);
    assert!(!t.0.recall(true));
    t.0.take_away(Which::There(3));
    assert_eq!(method(&t.asks()), ["session.unqueue"]);
}

#[test]
fn another_model_that_waits_shows_beside_the_one_there_is() {
    let mut t = T::new();
    t.on(Event::Busy);
    let picked = |model: &str, effort: &str| Waits::Model {
        model: model.into(),
        effort: effort.into(),
    };
    t.line_is(vec![waits(1, "/model m2 high", picked("m2", "high"))]);
    assert_eq!(t.0.next.model.as_deref(), Some("m2"));
    assert_eq!(t.0.next.effort.as_deref(), Some("high"));
    assert_eq!(t.texts(), ["the model m2 with high effort"]);
    t.line_is(vec![waits(1, "/model m1 low", picked("m1", "low"))]);
    assert_eq!(
        (&t.0.next.model, t.0.next.effort.as_deref()),
        (&None, Some("low"))
    );
    // Taken back it leaves nothing to type.
    t.0.recall(true);
    t.line_is(vec![]);
    t.on(Event::TakenBack {
        to: 1,
        id: 1,
        text: "/model m1 low".into(),
    });
    assert_eq!((t.0.draft(), &t.0.next), ("", &Next::default()));
    assert_eq!(t.0.flashed(), Some("The model stays m1."));
    // The conversation says from where on another one holds.
    let changed = |waited| Event::ModelChanged {
        id: "m2".into(),
        effort: String::new(),
        waited,
    };
    let n = t.0.entries.len();
    t.on(changed(false));
    assert_eq!(t.0.entries.len(), n);
    t.on(changed(true));
    assert_eq!(t.noted(), "The model is m2 now.");
}

#[test]
fn what_a_command_asks_of_the_model_waits_for_the_turn() {
    let mut t = T::new();
    assert_eq!(method(&t.say("/review")), ["session.prompt"]);
    t.on(Event::Busy);
    for line in ["/review", "/init", "/plan make it", "/autopilot do it"] {
        let told = t.say(line);
        assert_eq!(method(&told), ["session.later"], "{line}");
        assert_eq!(told[0].1["line"], line);
        assert!(!told[0].1["then"].as_array().unwrap().is_empty());
    }
    // These are the session's own to put off, or need no turn.
    assert_eq!(method(&t.say("/compact x")), ["session.compact"]);
    assert_eq!(method(&t.say("/usage")), ["session.usage", "session.quota"]);
    assert_eq!(method(&t.say("/goal all green")), ["session.goal"]);
    t.line_is(vec![command(1, "/compact x")]);
    assert_eq!(method(&t.say("/goal all green")), ["session.later"]);
}

#[test]
fn a_new_session_waits_for_the_turn_and_gets_what_was_said_after_it() {
    let mut t = T::new();
    t.say("go");
    t.on(Event::User { text: "go".into() });
    t.on(Event::Busy);
    let told = t.say("/clear");
    assert_eq!(method(&told), ["session.later"]);
    assert_eq!(told[0].1["then"], json!([]));
    t.line_is(vec![command(4, "/clear")]);
    assert!(t.say("first here").is_empty());
    assert!(t.say("/compact it").is_empty());
    // What only shows something doesn't wait.
    assert_eq!(method(&t.say("/usage")).len(), 2);
    assert_eq!(t.texts(), ["/clear", "first here", "/compact it"]);
    // Up brings back the last of them.
    assert!(t.0.recall(true));
    assert_eq!(t.0.draft(), "/compact it");
    t.0.typed("", 0);
    t.on(Event::Idle { aborted: false });
    t.on(Event::Due {
        to: 1,
        id: 4,
        line: "/clear".into(),
    });
    t.line_is(vec![]);
    let asks = t.asks();
    let asks = method(&asks);
    assert!(asks.contains(&"session.leave") && asks.contains(&"session.open"));
    assert!(!asks.contains(&"session.prompt"));
    assert_eq!(t.texts(), ["first here"]);
    t.on(Event::Ready {
        model: "m1".into(),
        effort: String::new(),
        cwd: "/home/me/shop".into(),
        resumed: false,
        mode: AgentMode::Chat,
        permissions: Permissions::Ask,
        lent: Vec::new(),
    });
    let told = t.told();
    assert_eq!(method(&told), ["session.prompt"]);
    assert_eq!(told[0].1["text"], "first here");
    assert!(t.texts().is_empty());
}

#[test]
fn a_command_that_is_taken_back_leaves_what_was_said_after_it() {
    let mut t = T::new();
    t.on(Event::User { text: "go".into() });
    t.on(Event::Busy);
    t.say("/rewind");
    t.line_is(vec![command(4, "/rewind")]);
    t.say("and then");
    t.0.take_away(Which::There(4));
    t.asks();
    t.line_is(vec![]);
    let told = t.told();
    assert_eq!(
        (method(&told), &told[0].1["text"]),
        (vec!["session.prompt"], &json!("and then"))
    );
}

/// The list is there to pick from first, and leaving it is an answer too.
#[test]
fn a_rewind_that_was_due_is_over_once_its_list_is_left() {
    let mut t = T::new();
    t.on(Event::User { text: "go".into() });
    t.on(Event::Busy);
    t.say("/rewind");
    t.line_is(vec![command(4, "/rewind")]);
    t.say("and then");
    t.on(Event::Due {
        to: 1,
        id: 4,
        line: "/rewind".into(),
    });
    t.line_is(vec![]);
    t.on(Event::Idle { aborted: false });
    assert_eq!(method(&t.told()), ["session.points"]);
    t.on(Event::Points {
        list: vec![Point {
            id: "p".into(),
            text: "go".into(),
            files: vec![],
        }],
        back: String::new(),
        why: String::new(),
    });
    assert!(t.0.menu.is_some() && t.told().is_empty());
    t.0.escape();
    let told = t.told();
    assert_eq!(method(&told), ["session.done", "session.prompt"]);
    assert_eq!(told[0].1["id"], 4);
}

#[test]
fn forcing_sends_what_is_typed_and_all_that_waits() {
    let mut t = T::new();
    t.0.force();
    assert!(t.asks().is_empty());
    assert_eq!(t.0.flashed(), Some("Nothing waits to be sent."));
    t.on(Event::Busy);
    t.0.typed("now", 3);
    t.0.force();
    assert_eq!(method(&t.asks()), ["session.prompt", "session.force"]);
    t.line_is(vec![waits(1, "now", Waits::Step)]);
    t.0.force();
    assert_eq!(method(&t.asks()), ["session.force"]);
}

#[test]
fn escape_stops_a_summary() {
    let mut t = T::new();
    t.on(Event::Compacting);
    t.0.escape();
    assert_eq!(method(&t.asks()), ["session.abort"]);
    t.on(Event::Uncompacted);
    assert!(!t.0.compacting);
}

#[test]
fn it_says_what_is_waited_for_and_what_sending_now_stops() {
    let mut t = T::new();
    let start = |id: &str, tool: &str| Event::ToolStart {
        id: id.into(),
        tool: tool.into(),
        args: "play".into(),
    };
    let end = |id: &str| Event::ToolEnd {
        id: id.into(),
        ok: true,
        output: String::new(),
        ms: 1,
    };
    t.on(Event::Busy);
    t.line_is(vec![waits(1, "one", Waits::Step)]);
    let says = |t: &T| {
        let (why, now) = t.0.waits_for();
        format!("{why}, {now}")
    };
    assert_eq!(says(&t), "Waits for the model's next step, sends now");
    t.on(start("a", "agent"));
    let one = "Waits for the agent to finish, sends now, the agent goes on";
    assert_eq!(says(&t), one);
    // The user's own command isn't in the way.
    t.on(start("own", "!"));
    assert_eq!(says(&t), one);
    t.on(start("b", "agent"));
    t.on(start("c", "bash"));
    assert_eq!(
        says(&t),
        "Waits for the 2 agents and the command to finish, \
         sends now and stops the command, but the 2 agents go on"
    );
    t.on(end("a"));
    t.on(end("b"));
    assert_eq!(
        says(&t),
        "Waits for the command to finish, sends now and stops the command"
    );
    t.line_is(vec![waits(1, "one", Waits::Message)]);
    assert!(says(&t).starts_with("Waits for the turn to end, "));
    t.on(Event::Compacting);
    assert_eq!(
        says(&t),
        "Waits for the summary, sends now, without the summary"
    );
}

#[test]
fn nobody_waits_for_an_agent_in_the_background() {
    let mut t = T::new();
    t.on(Event::Busy);
    t.line_is(vec![waits(1, "one", Waits::Step)]);
    for id in ["a", "b"] {
        t.on(Event::ToolStart {
            id: id.into(),
            tool: "agent".into(),
            args: "play".into(),
        });
    }
    t.on(Event::Tasks {
        list: vec![TaskInfo {
            id: "agent-1".into(),
            call: "a".into(),
            ..TaskInfo::default()
        }],
    });
    let mut end = |id: &str, output: &str| {
        t.on(Event::ToolEnd {
            id: id.into(),
            ok: true,
            output: output.into(),
            ms: 1,
        });
        t.0.waits_for()
    };
    let (why, now) = end("a", "at work as agent-1; you are told when it is done");
    assert_eq!(why, "Waits for the agent to finish");
    assert_eq!(now, "sends now, the 2 agents go on");
    let (why, now) = end("b", "agent done, 0 commands");
    assert_eq!(why, "Waits for the model's next step");
    assert_eq!(now, "sends now, the agent goes on");
}

#[test]
fn what_is_held_says_why() {
    let mut t = T::new();
    let list = vec![command(1, "/compact x")];
    let held = |t: &mut T| {
        t.on(Event::Queue {
            list: list.clone(),
            held: true,
        });
        t.0.waits_for().0
    };
    assert!(held(&mut t).contains("since you stopped it"));
    t.on(Event::error("The model can't be reached."));
    t.on(Event::Idle { aborted: false });
    let why = held(&mut t);
    assert!(
        why.contains("since the error") && why.contains("/retry"),
        "{why}"
    );
}
