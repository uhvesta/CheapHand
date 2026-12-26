//! A chat beside a session: its model, the earlier ones, another one, and what it has no use for.

use cheaphand_protocol::SessionEntry;

use super::*;
use crate::intent::Side;

/// A side chat of the session, once it is open, with the asks since.
fn side(t: &T) -> T {
    let mut c = T(t.0.beside(Side::Chat, false));
    c.serve();
    c.on(ready(&c.0.model.clone()));
    // What the folder brings was looked at a moment ago.
    c.0.folder_since = Some(c.0.now);
    c
}

fn ready(model: &str) -> Event {
    Event::Ready {
        model: model.into(),
        effort: String::new(),
        cwd: "/home/me/shop".into(),
        resumed: false,
        mode: AgentMode::Chat,
        permissions: Permissions::Ask,
    }
}

fn entry(id: &str, title: &str, how: &str) -> SessionEntry {
    SessionEntry {
        id: id.into(),
        title: title.into(),
        how: how.into(),
        model: "m2".into(),
        ago: 60_000,
        ..SessionEntry::default()
    }
}

fn know(t: &mut T, list: &[SessionEntry], show: bool) {
    let ask = Ask::Beside {
        session: S.into(),
        show,
    };
    t.0.answered(ask, Ok(json!({"sessions": list})));
}

#[test]
fn a_side_chat_has_a_model_of_its_own() {
    let main = T::new();
    let mut t = side(&main);
    t.0.models = vec![ModelInfo {
        id: "m2".into(),
        ..ModelInfo::default()
    }];
    t.0.command("model");
    let title = |t: &T| t.0.menu.clone().unwrap().title;
    assert_eq!(title(&t), "Model of this chat");
    assert_eq!(t.labels(), ["m2"], "nothing about sessions");
    t.0.choose();
    let asks = t.asks();
    assert!(!asks.iter().any(|a| a.0 == "settings.set"), "{asks:?}");
    // What all new ones begin with is a setting.
    let mut main = T::new();
    main.0.models = vec![ModelInfo {
        id: "m2".into(),
        efforts: vec!["low".into(), "high".into()],
        ..ModelInfo::default()
    }];
    main.0.settings.settings.push(setting("side_model", ""));
    main.0.command("settings side_model");
    assert_eq!(title(&main), "Model of new side chats");
    assert_eq!(main.labels(), ["The session's own", "m2"]);
    let m = main.0.menu.as_mut().unwrap();
    m.step(false);
    assert!(m.turn(false) && m.turn(false));
    main.asks();
    main.0.choose();
    let set = json!({"key": "side_model", "value": "m2 high"});
    assert_eq!(main.asks(), [("settings.set".to_owned(), set)]);
    // The next one has it from there.
    let mut main = T::new();
    main.0
        .settings
        .settings
        .push(setting("side_model", "m2 high"));
    let next = main.0.beside(Side::Chat, false);
    assert_eq!((next.model.as_str(), next.effort.as_str()), ("m2", "high"));
    let intent = main.0.beside(Side::Intent, false);
    assert_eq!(intent.model, "m1");
}

#[test]
fn another_side_chat_keeps_the_model_and_the_one_before() {
    let mut t = side(&T::new());
    t.on(Event::ModelChanged {
        id: "m2".into(),
        effort: String::new(),
        waited: false,
    });
    t.on(Event::User {
        text: "why?".into(),
    });
    t.asks();
    let asks = t.say("/clear");
    let open = asks.iter().find(|a| a.0 == "session.open").unwrap();
    assert_eq!(open.1["model"], "m2");
    assert_eq!(
        (&open.1["beside"], &open.1["anew"]),
        (&json!(S), &json!(true))
    );
    assert!(t.0.entries.is_empty());
    // Which there are is asked for each time, and those for something else don't count.
    assert!(asks.contains(&("session.list".to_owned(), json!({"beside": S}))));
    let all = [
        entry("a", "why?", "side"),
        entry("b", "bills", "intent"),
        entry("c", "older", "side"),
    ];
    know(&mut t, &all, false);
    assert!(t.0.menu.is_none());
    assert_eq!(t.0.earlier().count(), 2);
    t.asks();
    let asks = t.say("/side");
    assert_eq!(asks, [("session.list".to_owned(), json!({"beside": S}))]);
    know(&mut t, &all, true);
    assert_eq!(t.labels(), ["why?", "older"]);
    // An earlier one opens with the model that it had.
    t.0.choose();
    let asks = t.asks();
    let open = asks.iter().find(|a| a.0 == "session.open").unwrap();
    assert_eq!(
        (&open.1["resume"], &open.1["model"]),
        (&json!("a"), &json!(null))
    );
}

#[test]
fn a_side_chat_is_deleted_by_itself() {
    let mut t = side(&T::new());
    t.on(Event::User {
        text: "why?".into(),
    });
    know(
        &mut t,
        &[entry(S, "why?", "side"), entry("c", "older", "side")],
        false,
    );
    t.asks();
    // Nothing of the session is looked at for it, and the first choice keeps it.
    assert!(t.say("/delete").is_empty());
    t.0.choose();
    assert!(t.asks().is_empty());
    t.say("/delete");
    t.0.menu.as_mut().unwrap().step(false);
    t.0.choose();
    let ask = Ask::Delete { session: S.into() };
    assert!(t.0.effects().contains(&Effect::Ask(ask.clone())));
    t.0.answered(ask, Ok(json!({})));
    let asks = t.asks();
    let open = asks.iter().find(|a| a.0 == "session.open").unwrap();
    assert_eq!(open.1["resume"], "c");
    // It is gone, so there is nothing to close.
    assert!(!asks.iter().any(|a| a.0 == "session.close"), "{asks:?}");
}

/// It would be asked about there what the user lets run here.
#[test]
fn as_much_runs_beside_a_session_as_in_it() {
    let mut main = T::new();
    main.on(Event::Mode {
        mode: AgentMode::Chat,
        permissions: Permissions::All,
    });
    let opens = |t: &mut T| {
        let open = t.asks().into_iter().find(|a| a.0 == "session.open");
        open.unwrap().1["permissions"].clone()
    };
    for kind in [Side::Chat, Side::Intent] {
        let mut t = T(main.0.beside(kind, false));
        assert_eq!(opens(&mut t), "all", "{kind:?}");
    }
    // What was picked there holds for the next one.
    let mut t = side(&main);
    t.on(Event::Mode {
        mode: AgentMode::Chat,
        permissions: Permissions::Edits,
    });
    t.asks();
    t.0.submit(false);
    t.0.typed("/clear", 6);
    t.0.submit(false);
    assert_eq!(opens(&mut t), "edits");
}

#[test]
fn a_chat_beside_a_session_has_the_skills() {
    for kind in [Side::Chat, Side::Intent] {
        // It was opened before the session knew them.
        let mut t = T(T::new().0.beside(kind, false));
        t.serve();
        t.on(ready("m1"));
        t.asks();
        t.0.typed("/", 1);
        let ask = Ask::Folder {
            cwd: t.0.cwd.clone(),
            says: None,
        };
        assert!(
            t.0.effects().contains(&Effect::Ask(ask.clone())),
            "{kind:?}"
        );
        let now = json!({"skills": [{"name": "tidy", "path": "/s/tidy/SKILL.md"}]});
        t.0.answered(ask, Ok(now));
        assert!(
            t.labels()[..2].contains(&"/tidy".to_owned()),
            "{:?}",
            t.labels()
        );
        let asks = t.say("/tidy the shop");
        assert_eq!(
            asks[0].1["text"], "Use the tidy skill (/s/tidy/SKILL.md). the shop",
            "{kind:?}: {asks:?}"
        );
    }
}

#[test]
fn a_side_chat_offers_only_what_it_can_do() {
    let mut t = side(&T::new());
    let offers = |t: &mut T, line: &str| {
        t.0.typed(line, line.len());
        t.0.menu.as_ref().map_or(Vec::new(), |_| t.labels())
    };
    assert_eq!(offers(&mut t, "/cl"), ["/clear"]);
    assert_eq!(offers(&mut t, "/clear"), ["/clear"]);
    assert_eq!(offers(&mut t, "/new"), ["/clear"]);
    let all = offers(&mut t, "/");
    for gone in ["/sub", "/cd", "/archive", "/goal", "/pr", "/btw"] {
        assert!(!all.contains(&gone.to_owned()), "{gone}");
    }
    for there in ["/compact", "/rewind", "/undo", "/fork"] {
        assert!(all.contains(&there.to_owned()), "{there}");
    }
    // Its context is its own.
    let asks = t.say("/compact with it was twice");
    assert_eq!(asks[0].0, "session.compact");
    // In the session all of them are there.
    let mut main = T::new();
    assert!(offers(&mut main, "/").contains(&"/sub".to_owned()));
}

#[test]
fn an_intent_in_the_tree_is_found_out_in_its_own_session() {
    let mut t = T::new();
    t.0.in_tree = true;
    let asks = t.say("/intent and be brief");
    assert_eq!(asks[0].0, "session.run");
    assert_eq!(asks[0].1["args"], "and be brief");
    assert!(t.0.effects().is_empty());
    // Its own words go there as well.
    let asks = t.say("/intent pin It works");
    assert_eq!(
        (asks[0].0.as_str(), &asks[0].1["text"]),
        ("session.intent", &json!("It works"))
    );
}

#[test]
fn the_tree_is_asked_for_by_what_it_is_called_now_or_was() {
    let mut t = T::new();
    for (line, wish) in [
        ("/intents", Wish::Show),
        ("/todo Gift cards", Wish::New("Gift cards".into())),
        ("/intents undo", Wish::Undo),
    ] {
        t.0.typed(line, line.len());
        t.0.submit(false);
        assert!(t.0.effects().contains(&Effect::Intents(wish)), "{line}");
    }
}

/// All of it may be put aside, and it is still the conversation that is taken up again.
#[test]
fn a_conversation_that_is_only_a_pill_is_one() {
    let mut t = T::new();
    assert!(!t.0.has_talk());
    t.on(Event::Pill {
        id: "p".into(),
        label: "before".into(),
        before: 10,
        after: 1,
        text: "short".into(),
        n: 1,
        used: Tally::default(),
        place: None,
    });
    assert!(t.0.has_talk());
    t.0.reconnect();
    let asks = t.asks();
    let open = asks.iter().find(|a| a.0 == "session.open").unwrap();
    assert_eq!(open.1["resume"], S);
}

#[test]
fn an_intent_is_made_where_it_is_worked_out() {
    let mut t = T(T::new().0.beside(Side::Intent, false));
    t.serve();
    t.on(ready("m1"));
    t.0.folder_since = Some(t.0.now);
    // The skill comes with the program, and shows as the command that starts it.
    let skill = json!({"name": "intent", "path": "/s/intent/SKILL.md", "description": "x"});
    t.0.folder = serde_json::from_value(json!({ "skills": [skill] })).unwrap();
    t.0.typed("/int", 4);
    let all = t.labels();
    assert_eq!(all.iter().filter(|l| *l == "/intent").count(), 1, "{all:?}");
    t.asks();
    let asks = t.say("/intent");
    assert_eq!(asks[0].0, "session.run");
    assert_eq!(
        (&asks[0].1["name"], &asks[0].1["args"]),
        (&json!("intent"), &json!(""))
    );
    let asks = t.say("/intent only for shops");
    assert_eq!(asks[0].1["args"], "only for shops");
    let asks = t.say("/intent pin");
    assert_eq!(asks[0].0, "session.intent");
    // In a session it opens that chat.
    let mut t = T::new();
    t.0.typed("/intent", 7);
    t.0.submit(false);
    assert!(t.0.effects().iter().any(|e| matches!(e, Effect::Beside(_))));
}
