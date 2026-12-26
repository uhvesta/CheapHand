//! What is read from the end of the runtime's records is what the runtime tells of them later.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::*;

/// The records of so many turns, each with a long output.
fn records(turns: usize) -> Vec<Value> {
    let mut all = vec![json!({"type": "session.start", "data": {"sessionId": "s"}})];
    for i in 0..turns {
        let call = format!("c{i}");
        let request = json!({"toolCallId": call, "name": "bash", "arguments": {"command": "ls"}});
        let within = json!({"toolCallId": "x", "toolName": "bash", "arguments": {}, "parentToolCallId": call});
        for (kind, data) in [
            ("user.message", json!({"content": format!("ask {i}")})),
            ("assistant.turn_start", json!({"turnId": "0"})),
            (
                "assistant.message",
                json!({"content": "I look.", "toolRequests": [request]}),
            ),
            (
                "tool.execution_start",
                json!({"toolCallId": call, "toolName": "bash", "arguments": {"command": "ls"}}),
            ),
            ("tool.execution_start", within),
            (
                "tool.execution_complete",
                json!({"toolCallId": call, "success": i % 3 > 0, "result": {"content": "one more line\n".repeat(400)}}),
            ),
            (
                "assistant.message",
                json!({"content": format!("answer {i}"), "toolRequests": []}),
            ),
            ("assistant.turn_end", json!({"turnId": "0"})),
        ] {
            all.push(json!({"type": kind, "data": data}));
        }
    }
    for (i, e) in all.iter_mut().enumerate() {
        e["id"] = json!(format!("e{i}"));
    }
    all
}

/// What is seen at a glance in these, and what the runtime has the session tell.
fn both(all: &[Value], end: &str, turns: usize) -> (Vec<Event>, Vec<Event>) {
    let mut p = Play::new(|_| {});
    let path: PathBuf = p.core.opts.home.join("events.jsonl");
    // The runtime writes the kind first.
    let line = |e: &Value| {
        let rest = json!({"data": e["data"], "id": e["id"]}).to_string();
        format!("{{\"type\":{},{}\n", e["type"], &rest[1..])
    };
    let text: String = all.iter().map(line).collect();
    std::fs::write(&path, text + end).unwrap();
    let mut core = Core::new(p.core.opts.clone(), "s".into(), true);
    core.ground = p.core.ground.clone();
    assert!(core.resumes());
    let glance = core.glance(&path, turns);
    p.core = core;
    p.calls.clear();
    p.act(|c, _, fx| c.start(fx));
    opened(&mut p, "byok/m");
    p.events.clear();
    p.reply(|a| *a == Ask::History, json!({"events": all}));
    let told = p.events.split_off(0);
    (glance, told)
}

fn is_end(told: &[Event], glance: &[Event]) -> bool {
    let past = told.iter().rposition(|e| matches!(e, Event::Answer { .. }));
    told[..=past.unwrap()].ends_with(glance)
}

fn first(all: &[Event]) -> &str {
    match &all[0] {
        Event::User { text } => text,
        e => panic!("{e:?}"),
    }
}

#[test]
fn the_end_is_what_is_told_later() {
    let all = records(500);
    // A record that is just being written is left alone.
    let (glance, told) = both(&all, "{\"type\":\"user.message\",\"da", 0);
    assert!(is_end(&told, &glance));
    let users = |l: &[Event]| l.iter().filter(|e| matches!(e, Event::User { .. })).count();
    assert!((10..150).contains(&users(&glance)), "{}", users(&glance));
    // As many as somebody hasn't read yet.
    let (glance, told) = both(&all, "", 300);
    assert!(is_end(&told, &glance) && users(&glance) >= 300);
    let (glance, told) = both(&records(3), "", 0);
    assert!(is_end(&told, &glance));
    assert_eq!((first(&glance), users(&glance)), ("ask 0", 3));
}

/// What the runtime has compacted is told by it alone, and only what came after is shown before.
#[test]
fn nothing_from_before_a_summary_is_shown() {
    let mut all = records(20);
    let sum = json!({"type": "session.compaction_complete", "id": "sum", "data": {"success": true, "summaryContent": "All of it."}});
    // After the tenth turn.
    all.insert(81, sum);
    let (glance, told) = both(&all, "", 0);
    assert!(is_end(&told, &glance));
    assert_eq!(first(&glance), "ask 10");
}

#[test]
fn what_cant_be_read_shows_nothing() {
    let (glance, _) = both(&records(2), "{\"type\":\"user.message\",\"data\":{\n", 0);
    assert_eq!(glance, []);
    let p = Play::new(|_| {});
    assert_eq!(p.core.glance(&p.core.opts.home.join("none"), 0), []);
}
