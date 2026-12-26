use cheaphand_protocol::{Schedule, Tally, TaskInfo};

use super::*;

fn start(id: &str, tool: &str, args: &str) -> Event {
    Event::ToolStart {
        id: id.into(),
        tool: tool.into(),
        args: args.into(),
    }
}

fn end(id: &str, ok: bool, output: &str) -> Event {
    Event::ToolEnd {
        id: id.into(),
        ok,
        output: output.into(),
        ms: 1,
    }
}

fn about(call: &str, title: &str, name: &str) -> Event {
    Event::Agent {
        call: call.into(),
        title: title.into(),
        name: name.into(),
        model: "m2".into(),
        used: Tally {
            requests: 1,
            nano: 400_000_000,
            input: 10,
            ..Tally::default()
        },
    }
}

fn tasks(ids: &[(&str, &str, &str)]) -> Event {
    let list = ids.iter().map(|(id, call, log)| TaskInfo {
        id: (*id).into(),
        call: (*call).into(),
        command: "npm run dev".into(),
        status: "running".into(),
        log: (*log).into(),
        ..TaskInfo::default()
    });
    Event::Tasks {
        list: list.collect(),
    }
}

/// The list as it stands, a line each.
fn listed(t: &T) -> Vec<String> {
    let m = t.0.menu.as_ref().expect("a list");
    let line = |i: &&Item| format!("{} | {} | {}", i.group, i.label, i.hint);
    m.shown().iter().map(line).collect()
}

fn told(t: &mut T) -> Vec<Command> {
    let asks = t.0.effects().into_iter().filter_map(|e| match e {
        Effect::Ask(Ask::Command { command, .. }) => Some(command),
        _ => None,
    });
    asks.collect()
}

/// Two sub-agents, a command in the background, a tool call and a message for later.
fn busy() -> T {
    let mut t = T::new();
    t.on(Event::Busy);
    t.on(start("dev", "bash", "cd /home/me/shop && npm run dev"));
    t.on(tasks(&[("task-1", "dev", "/tmp/1.log")]));
    t.on(end("dev", true, "running in the background as task-1"));
    t.on(start(
        "a",
        "agent",
        "Play the game to its end\nand say how it went",
    ));
    t.on(about("a", "Play the game", "rewind"));
    t.on(start("b", "agent", "Read the rules"));
    t.by("a", start("s", "bash", "cargo test"));
    t.on(start("p", "pair-start", r#"{"cwd":"/home/me/shop"}"#));
    t.on(Event::Schedules {
        list: vec![Schedule {
            id: 3,
            text: "how far is it?".into(),
            seconds: 600,
            once: false,
            due: 0,
        }],
    });
    t.0.now += 22_400;
    t.0.command("tasks");
    t
}

#[test]
fn all_that_is_at_work_is_listed_and_kept_fresh() {
    let mut t = busy();
    assert_eq!(
        listed(&t),
        [
            "Agents | Play the game (rewind) | 22s · m2 · 0.40 credits · cargo test",
            "Agents | Read the rules | 22s · starts",
            "Running now | pair-start | 22s",
            "Commands in the background | npm run dev | 22s",
            "Scheduled | how far is it? | every 10m",
        ]
    );
    assert_eq!(t.0.work_line(), "2 agents and 1 command");
    t.by("a", end("s", true, "ok"));
    t.0.now += 1000;
    t.0.mind_work();
    assert!(listed(&t)[0].ends_with("23s · m2 · 0.40 credits · thinks, after 1 step"));
    t.on(end("p", true, ""));
    t.on(end("b", true, "agent done, 0 commands"));
    let now = listed(&t);
    assert!(
        now[1].ends_with("| done") && now[2].ends_with("| done"),
        "{now:?}"
    );
    assert_eq!(t.0.work_line(), "1 agent and 1 command");
    // Once the turn is over it stands alone, for what the session does.
    t.0.busy = true;
    assert_eq!(t.0.still_at_work(), None);
    t.0.busy = false;
    assert_eq!(
        t.0.still_at_work().unwrap(),
        "1 agent and 1 command still at work"
    );
}

#[test]
fn x_stops_one_and_leaves_the_rest() {
    let mut t = busy();
    t.0.menu.as_mut().unwrap().step(false);
    t.0.effects();
    assert!(t.0.stop_chosen());
    let halt = Command::Halt { agent: "b".into() };
    assert_eq!(told(&mut t), [halt]);
    assert!(listed(&t)[1].ends_with("| stops"));
    t.on(end("b", false, "stopped by the user"));
    assert!(listed(&t)[1].ends_with("| stopped by you"));
    // The rest goes on, and what is over isn't stopped twice.
    assert!(listed(&t)[0].contains("cargo test"));
    assert!(t.0.stop_chosen() && told(&mut t).is_empty());
    // A call of a server's tool ends only with the turn.
    t.0.menu.as_mut().unwrap().step(false);
    assert!(t.0.stop_chosen() && told(&mut t).is_empty());
    assert!(t.0.flashed().unwrap().contains("with the turn"));
    t.0.menu.as_mut().unwrap().step(false);
    t.0.stop_chosen();
    assert_eq!(
        told(&mut t),
        [Command::Kill {
            id: "task-1".into()
        }]
    );
    t.on(tasks(&[]));
    assert!(listed(&t)[3].ends_with("| stopped by you"));
    // Elsewhere it is a letter.
    t.0.menu = None;
    assert!(!t.0.stop_chosen());
}

#[test]
fn enter_opens_what_is_chosen() {
    let mut t = busy();
    t.0.choose();
    assert!(t.0.effects().contains(&Effect::Agent {
        call: "a".into(),
        listed: true
    }));
    assert!(t.0.menu.is_none());
    // Back from there the list is as it was left.
    t.0.back_to_work("b");
    assert_eq!(t.0.menu.as_ref().unwrap().at, 1);
    for _ in 0..2 {
        t.0.menu.as_mut().unwrap().step(false);
    }
    t.0.choose();
    let shows = told(&mut t);
    assert!(
        matches!(&shows[..], [Command::Shell { command, share: false }] if command.contains("/tmp/1.log")),
        "{shows:?}"
    );
    t.0.command("tasks");
    t.0.menu.as_mut().unwrap().at = 2;
    t.0.choose();
    let at = t.0.reveal.unwrap();
    assert_eq!(t.0.entries[at].call().unwrap().id, "p");
}

#[test]
fn one_in_the_background_is_at_work_after_its_call() {
    let mut t = T::new();
    t.on(Event::Busy);
    t.on(start("a", "agent", "Look"));
    t.on(tasks(&[("agent-1", "a", "")]));
    let told = "at work as agent-1; you are told when it is done";
    t.on(end("a", true, told));
    t.on(Event::Idle { aborted: false });
    t.by("a", start("s", "bash", "ls"));
    // Its line says that it works, for how long and at what, and not what the model was told.
    t.0.tick(35_000);
    let line = |t: &T| {
        let c = t.0.entries.iter().find_map(Entry::call).unwrap();
        (c.state, c.brief().note)
    };
    assert_eq!(line(&t), (CallState::Running, "25s · ls".to_owned()));
    t.0.command("tasks");
    assert_eq!(listed(&t), ["Agents | Look | 25s · ls"]);
    t.by("a", end("s", true, "exit 0"));
    t.by(
        "a",
        Event::Answer {
            text: "All is well.".into(),
        },
    );
    t.by("a", Event::Idle { aborted: false });
    t.on(tasks(&[]));
    assert_eq!(
        line(&t),
        (CallState::Done, "agent done, 1 command · 25s".to_owned())
    );
    assert!(listed(&t)[0].ends_with("| done"));
    t.0.menu = None;
    t.0.command("tasks");
    assert!(t.0.menu.is_none());
}

#[test]
fn one_under_another_shows_where_it_stands_and_is_no_command() {
    let mut t = T::new();
    t.on(start("a", "agent", "Look"));
    t.by("a", start("b", "agent", "Read"));
    t.on(tasks(&[("agent-1", "a", "")]));
    t.on(end(
        "a",
        true,
        "at work as agent-1; you are told when it is done",
    ));
    t.0.command("tasks");
    let all = listed(&t);
    assert!(all[0].starts_with("Agents | Look |") && all[1].starts_with("Agents | ↳ Read |"));
    t.by("a", end("b", true, "agent done, 0 commands"));
    t.by("a", Event::Idle { aborted: false });
    let c = t.0.entries.iter().find_map(Entry::call).unwrap();
    assert!(c.brief().note.starts_with("agent done, 1 step"));
}

#[test]
fn a_sub_agent_is_talked_to_in_its_own_conversation() {
    let t = busy();
    let mut c = t.0.conversation_of(S, "a");
    c.is_agent(&about("a", "Play the game", ""));
    assert_eq!(
        (c.title.as_str(), c.model.as_str()),
        ("Play the game", "m2")
    );
    c.effects();
    c.typed("try the other door", 18);
    c.submit(false);
    let wants = |c: &mut Chat| -> Vec<_> {
        let all = c.effects().into_iter();
        all.filter_map(|e| crate::of_agent(S, "a", e)).collect()
    };
    let says = Effect::Ask(Ask::Command {
        session: S.into(),
        command: Command::Say {
            agent: "a".into(),
            text: "try the other door".into(),
        },
    });
    assert!(wants(&mut c).contains(&says));
    // It waits there until the next step, and can be taken back or sent now.
    let waits = Queued {
        id: 2,
        text: "try the other door".into(),
        ..Queued::default()
    };
    let list = vec![waits];
    c.agent_did_so(None, Event::Queue { list, held: false });
    assert_eq!(c.line().len(), 1);
    c.force();
    let within = |command| {
        Effect::Ask(Ask::Command {
            session: S.into(),
            command: Command::Within {
                agent: "a".into(),
                command: Box::new(command),
            },
        })
    };
    assert_eq!(wants(&mut c), [within(Command::Force)]);
    // What is for the session does nothing there.
    c.typed("/model m3", 9);
    c.submit(false);
    assert!(wants(&mut c).iter().all(|e| !matches!(e, Effect::Ask(_))));
    assert!(c.flashed().unwrap().contains("for the session"));
}

#[test]
fn a_session_that_is_opened_again_knows_which_go_on() {
    let told = |n: u8| {
        let told = format!("at work as agent-{n}; you are told when it is done");
        format!("[{told}, 0.0s; context 993 of 128k tokens; model call 1, 0.0s]")
    };
    let mut t = T::new();
    t.on(start("a", "agent", "Look"));
    t.on(end("a", true, &told(1)));
    t.on(start("b", "agent", "Read"));
    t.on(end("b", true, &told(2)));
    // What is at work may be told before the past or after it.
    t.on(tasks(&[("agent-2", "b", "")]));
    let notes: Vec<_> = t.0.entries.iter().filter_map(Entry::call).collect();
    let notes: Vec<_> = notes.iter().map(|c| c.brief().note).collect();
    assert_eq!(notes, ["no longer at work", "starts"]);
    assert_eq!(t.0.agents_at_work(), 1);
}

/// Nothing else says so once the session is opened again.
#[test]
fn a_session_that_was_made_is_known_by_what_the_call_gave() {
    let mut t = T::new();
    t.on(start("a", "agent", "Look"));
    let told = "Started the session \"Look (at \"it\")\" (s-7). It works by itself, and its answers don't come back here.";
    t.on(end("a", true, told));
    t.on(start("b", "agent", "Tell it"));
    let told = "Told the session \"Look\" (s-7). Its answer doesn't come back here.";
    t.on(end("b", true, told));
    let made: Vec<_> = t.0.entries.iter().filter_map(Entry::call).collect();
    let made: Vec<_> = made.iter().map(|c| c.session.clone().unwrap()).collect();
    assert_eq!((made[0].id.as_str(), made[0].new), ("s-7", true));
    assert_eq!(made[0].title, "Look (at \"it\")");
    assert_eq!((made[1].title.as_str(), made[1].new), ("Look", false));
}
