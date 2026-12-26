use cheaphand_protocol::{
    AgentMode, AgentUse, Command, Decision, Event, Frame, Happened, Keep, Lines, ModelUse, Parts,
    Permissions, SessionUse, Spending, Tally, event_line, read_frame, request_line,
};
use serde_json::json;

fn over_the_wire(h: &Happened) -> Happened {
    match read_frame(&event_line("s1", h)) {
        Ok(Frame::Event { session, happened }) if session == "s1" => happened,
        other => panic!("not an event of s1: {other:?}"),
    }
}

#[test]
fn an_event_survives_the_wire() {
    let sent = Happened::from(Event::ToolEnd {
        id: "a".into(),
        ok: true,
        output: "two\nlines".into(),
        ms: 12,
    });
    assert_eq!(over_the_wire(&sent), sent);
}

#[test]
fn an_event_of_a_sub_agent_names_it() {
    let sent = Happened {
        agent: Some("call-1".into()),
        event: Event::Note { text: "hm".into() },
    };
    let line = event_line("s1", &sent);
    assert!(
        line.contains(r#""agent":"call-1","event":"note""#),
        "{line}"
    );
    assert_eq!(over_the_wire(&sent), sent);
}

#[test]
fn what_was_used_survives_the_wire() {
    let used = Tally {
        requests: 3,
        untold: 1,
        input: 1200,
        output: 30,
        cached: 600,
        nano: 1_250_000_000,
    };
    let part = Parts {
        talk: used,
        checks: used,
        ..Parts::default()
    };
    let sent = Happened::from(Event::Spending {
        spending: Box::new(Spending {
            turn: part,
            session: part,
            beside: vec![SessionUse {
                session: "s2".into(),
                title: "Why?".into(),
                how: "side".into(),
                used,
            }],
            models: vec![ModelUse {
                model: "big".into(),
                used,
            }],
            agents: vec![AgentUse {
                call: "c".into(),
                above: "b".into(),
                task: "look".into(),
                model: "small".into(),
                used,
            }],
            under: 1,
            below: used,
            own_provider: false,
            partly: true,
        }),
    });
    assert_eq!(over_the_wire(&sent), sent);
}

#[test]
fn an_event_is_one_flat_object_on_its_line() {
    let line = |agent: Option<&str>, event| {
        let agent = agent.map(str::to_owned);
        event_line("s\"1", &Happened { agent, event })
    };
    assert_eq!(
        line(
            Some("c"),
            Event::Note {
                text: "a\nb".into()
            }
        ),
        "{\"jsonrpc\":\"2.0\",\"method\":\"event\",\"params\":{\"session\":\"s\\\"1\",\"agent\":\"c\",\"event\":\"note\",\"text\":\"a\\nb\"}}\n"
    );
    assert_eq!(
        line(None, Event::Busy),
        "{\"jsonrpc\":\"2.0\",\"method\":\"event\",\"params\":{\"session\":\"s\\\"1\",\"event\":\"busy\"}}\n"
    );
}

#[test]
fn an_event_is_read_in_any_order_and_with_more_in_it() {
    let got = read_frame(
        r#"{"new":1,"params":{"text":"h\u0069","later":{"a":[1]},"event":"note","agent":"","session":"s"},"method":"event"}"#,
    );
    let happened = Event::Note { text: "hi".into() }.into();
    let session = "s".to_owned();
    assert_eq!(got, Ok(Frame::Event { session, happened }));
    for (text, code) in [("{", -32700), ("[]", -32600), ("3", -32600), ("{}", -32600)] {
        assert_eq!(read_frame(text).unwrap_err().code, code, "{text}");
    }
    let bare = r#"{"method":"event"}"#;
    assert_eq!(read_frame(bare), Ok(Frame::Other));
}

#[test]
fn an_event_of_a_later_version_is_passed_over() {
    let got = read_frame(
        r#"{"jsonrpc":"2.0","method":"event","params":{"session":"s","event":"hologram"}}"#,
    );
    assert_eq!(got, Ok(Frame::Other));
}

#[test]
fn a_command_survives_the_wire() {
    let all = [
        Command::Answer {
            id: "p".into(),
            decision: Decision::Always,
            feedback: String::new(),
            rule: "bash(git status:*)".into(),
            keep: Keep::Project,
        },
        Command::Mode {
            mode: AgentMode::Autopilot,
        },
        Command::Permissions {
            mode: Permissions::Edits,
        },
        Command::Abort,
        Command::Diff {
            turn: String::new(),
            since: true,
        },
    ];
    for sent in all {
        let (name, params) = sent.to_params();
        let Ok(Frame::Request { method, params, .. }) =
            read_frame(&request_line(7, &format!("session.{name}"), params))
        else {
            panic!("{name} is no request")
        };
        assert_eq!(method, format!("session.{name}"));
        assert_eq!(Command::from_params(&name, &params), Ok(sent));
    }
}

#[test]
fn a_bad_command_says_what_is_wrong() {
    let why = |name: &str, v: serde_json::Value| {
        Command::from_params(name, &v).map_err(|e| e.to_string())
    };
    assert_eq!(
        why("dance", json!({})),
        Err("There is no method session.dance.".into())
    );
    assert_eq!(
        why("prompt", json!({"text": "  "})),
        Err("\"text\" is missing.".into())
    );
    assert_eq!(
        why("diff", json!({"turn": ""})),
        Err("\"turn\" is missing.".into())
    );
    assert_eq!(
        why("rewind", json!({"at": "m"})),
        Err("\"talk\", \"files\" or both have to be true.".into())
    );
    assert!(
        why("answer", json!({"id": "x", "decision": "maybe"}))
            .is_err_and(|e| e.contains("`once`, `always`, `deny`"))
    );
    // The command is known, and what it is to do later isn't.
    let later = json!({"line": "/dance", "then": [{"method": "dance"}]});
    assert!(why("later", later).is_err_and(|e| e.contains("unknown variant `dance`")));
}

#[test]
fn lines_come_out_whole() {
    let mut l = Lines::default();
    l.feed(b"one\ntw");
    assert_eq!(l.take(), ["one"]);
    assert_eq!((l.take().len(), l.len()), (0, 2));
    l.feed(b"o\n\nthree\n");
    assert_eq!(l.take(), ["two", "three"]);
    assert!(l.is_empty());
}
