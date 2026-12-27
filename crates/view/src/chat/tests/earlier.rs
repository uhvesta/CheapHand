//! A chat of which only the end is here at first.

use super::*;

fn said(text: &str) -> Event {
    Event::User { text: text.into() }
}

fn answer(text: &str) -> Event {
    Event::Answer { text: text.into() }
}

fn turn(n: usize) -> [Event; 2] {
    [said(&format!("ask {n}")), answer(&format!("answer {n}"))]
}

fn page(before: u64, events: impl IntoIterator<Item = Event>) -> Value {
    let events: Vec<_> = events.into_iter().map(Happened::from).collect();
    serde_json::from_str(&cheaphand_protocol::Earlier::text(&events, before)).unwrap()
}

fn pill(id: &str, place: Option<(usize, usize)>) -> Event {
    Event::Pill {
        id: id.into(),
        label: "it".into(),
        before: 9,
        after: 1,
        text: format!("summary {id}"),
        n: 1,
        used: Tally::default(),
        place,
    }
}

/// What a page asked for, and what it was answered with.
fn asked(c: &mut Chat) -> Option<Ask> {
    let mut all = c.effects().into_iter().filter_map(|e| match e {
        Effect::Ask(a @ Ask::Earlier { .. }) => Some(a),
        _ => None,
    });
    let one = all.next();
    assert!(all.next().is_none());
    one
}

/// Turns 8 and 9 of ten, each with an answer.
fn part() -> T {
    let mut t = T(Chat::new("/w", "/h", OpenSession::default()));
    t.0.now = 10_000;
    t.0.open(S);
    let open = t.0.effects().into_iter().find_map(|e| match e {
        Effect::Ask(a @ Ask::Open(_)) => Some(a),
        _ => None,
    });
    let open = open.unwrap();
    let Ask::Open(o) = &open else { unreachable!() };
    assert_eq!(o.last, Some(0));
    t.0.answered(open, Ok(json!({"session": S, "before": 16})));
    t.0.effects();
    [8, 9].into_iter().flat_map(turn).for_each(|e| t.on(e));
    t.on(Event::Ready {
        model: "m1".into(),
        effort: String::new(),
        cwd: "/w".into(),
        resumed: true,
        mode: AgentMode::Chat,
        permissions: Permissions::Ask,
        lent: Vec::new(),
    });
    t.0.effects();
    t
}

/// What the user sees of each entry, with what it was put aside for.
fn shows(c: &Chat) -> Vec<String> {
    let all = c.entries.iter().filter_map(|e| {
        let text = match &e.body {
            Body::User(t) | Body::Answer(t) => t.clone(),
            Body::Compacted(s) => format!("[{}]", s.id),
            Body::Pill(p) => format!("({})", p.id),
            _ => return None,
        };
        let aside = e.aside.as_deref().map(|a| format!("{a}: "));
        Some(aside.unwrap_or_default() + &text)
    });
    all.collect()
}

fn turns(all: impl IntoIterator<Item = usize>, aside: &str) -> Vec<String> {
    let all = all
        .into_iter()
        .flat_map(|n| ["ask", "answer"].map(|w| format!("{aside}{w} {n}")));
    all.collect()
}

#[test]
fn what_was_said_before_comes_as_it_is_neared() {
    let mut t = part();
    let c = &mut t.0;
    assert!(c.is_part() && c.lacks_earlier());
    let here: Vec<_> = c.entries.iter().map(|e| (e.key, e.rev)).collect();
    c.nears_begin();
    let a = asked(c).unwrap();
    assert_eq!(
        a.request(),
        (
            "session.earlier".into(),
            json!({"session": S, "before": 16, "size": 0})
        )
    );
    // One at a time.
    c.nears_begin();
    assert!(asked(c).is_none() && !c.lacks_earlier());
    c.answered(a, Ok(page(10, (5..8).flat_map(turn))));
    assert_eq!(shows(c), turns(5..10, ""));
    // What was here is the same as it was, and nothing of what came grows.
    let n = c.entries.len();
    let now: Vec<_> = c.entries.iter().map(|e| (e.key, e.rev)).collect();
    assert!(here.iter().all(|h| now.contains(h)) && now.is_sorted() && n == here.len() + 6);
    assert!(c.entries.iter().all(|e| !e.live));
    c.nears_begin();
    let a = asked(c).unwrap();
    c.answered(a, Ok(page(0, (0..5).flat_map(turn))));
    assert_eq!(shows(c), turns(0..10, ""));
    assert!(!c.is_part());
    c.nears_begin();
    assert!(asked(c).is_none());
}

/// The rest can't be had, so nothing asks for it again and again, and what is here is looked through.
#[test]
fn a_page_that_cant_be_read_isnt_asked_for_again() {
    let mut t = part();
    let c = &mut t.0;
    c.find("ask 8");
    let a = asked(c).unwrap();
    c.answered(a, Err("No.".into()));
    let found = c.found.map(|f| c.entries[f.entry].body.clone());
    assert_eq!(found, Some(Body::User("ask 8".into())));
    assert!(!c.lacks_earlier() && !c.is_part());
    c.nears_begin();
    assert!(asked(c).is_none());
    // One of another session changes nothing here.
    let a = Ask::Earlier {
        session: "other".into(),
        before: 16,
        size: 0,
    };
    c.answered(a, Ok(page(0, turn(0))));
    assert_eq!(shows(c), turns(8..10, ""));
}

#[test]
fn nothing_more_comes_of_a_session_that_ended() {
    let mut t = part();
    t.0.typed("/copy 2", 7);
    t.0.submit(false);
    let a = asked(&mut t.0).unwrap();
    t.on(Event::Stopped);
    let copied = t.0.effects().into_iter().find_map(|e| match e {
        Effect::Copy(text, ..) => Some(text),
        _ => None,
    });
    assert_eq!(copied.as_deref(), Some("answer 8"));
    assert!(!t.0.lacks_earlier());
    t.0.answered(a, Err("It ended.".into()));
    t.0.nears_begin();
    assert!(asked(&mut t.0).is_none());
}

/// What is looked for, and an answer that is copied by its number, may be further up.
#[test]
fn everything_comes_before_it_is_looked_through() {
    let mut t = part();
    let c = &mut t.0;
    c.find("ask 2");
    let a = asked(c).unwrap();
    assert!(matches!(a, Ask::Earlier { size, .. } if size > 0));
    c.answered(a, Ok(page(8, (4..8).flat_map(turn))));
    let a = asked(c).unwrap();
    c.answered(a, Ok(page(0, (0..4).flat_map(turn))));
    let found = c.found.map(|f| c.entries[f.entry].body.clone());
    assert_eq!(found, Some(Body::User("ask 2".into())));

    let mut t = part();
    t.0.typed("/copy 9", 7);
    t.0.submit(false);
    let a = asked(&mut t.0).unwrap();
    t.0.answered(a, Ok(page(0, (0..8).flat_map(turn))));
    let copied = t.0.effects().into_iter().find_map(|e| match e {
        Effect::Copy(text, ..) => Some(text),
        _ => None,
    });
    assert_eq!(copied.as_deref(), Some("answer 1"));
}

/// Nothing was read from the file, or something else than what was said.
#[test]
fn the_session_says_what_was_said() {
    let mut t = T(Chat::new("/w", "/h", OpenSession::default()));
    t.0.open(S);
    let open = t.0.effects().into_iter().find_map(|e| match e {
        Effect::Ask(a @ Ask::Open(_)) => Some(a),
        _ => None,
    });
    let answer = json!({"session": S, "before": 0, "glance": true});
    t.0.answered(open.unwrap(), Ok(answer));
    t.0.effects();
    assert!(t.0.is_part());
    t.0.nears_begin();
    assert!(asked(&mut t.0).is_none());
    t.on(Event::Earlier { before: 14 });
    // It was wanted already.
    let a = asked(&mut t.0).unwrap();
    turn(7).into_iter().for_each(|e| t.on(e));
    t.0.answered(a, Ok(page(12, turn(6))));
    assert_eq!(shows(&t.0), turns(6..8, ""));
}

/// The model can't be used, say, which is told before what was said is known.
#[test]
fn what_came_while_it_was_opened_stays_above() {
    let mut t = T(Chat::new("/w", "/h", OpenSession::default()));
    t.0.open(S);
    let open = t.0.effects().into_iter().find_map(|e| match e {
        Effect::Ask(a @ Ask::Open(_)) => Some(a),
        _ => None,
    });
    let answer = json!({"session": S, "before": 0, "glance": true});
    t.0.answered(open.unwrap(), Ok(answer));
    t.on(Event::Note {
        text: "Careful.".into(),
    });
    t.on(Event::Earlier { before: 14 });
    turn(7).into_iter().for_each(|e| t.on(e));
    t.0.nears_begin();
    let a = asked(&mut t.0).unwrap();
    t.0.answered(a, Ok(page(12, turn(6))));
    assert_eq!(shows(&t.0), turns(6..8, ""));
    let e = &t.0.entries;
    let note = e
        .iter()
        .position(|e| matches!(&e.body, Body::Note(t) if t == "Careful."));
    let first = e.iter().position(|e| matches!(&e.body, Body::User(_)));
    assert!(note.unwrap() < first.unwrap());
    // Each has a key of its own.
    assert!(e.is_sorted_by(|a, b| a.key < b.key));
}

/// The whole conversation was compacted while only its end was here.
#[test]
fn what_comes_later_is_in_the_pill_too() {
    let mut t = part();
    t.on(pill("a", Some((0, 1))));
    let end = ["[a]".to_owned()].into_iter().chain(turns([9], ""));
    let end: Vec<_> = end.collect();
    assert_eq!(shows(&t.0), [turns([8], "a: "), end.clone()].concat());
    t.0.nears_begin();
    let a = asked(&mut t.0).unwrap();
    t.0.answered(a, Ok(page(12, [6, 7].into_iter().flat_map(turn))));
    assert_eq!(shows(&t.0), [turns(6..9, "a: "), end].concat());
    // It is taken back.
    t.on(Event::PillGone { id: "a".into() });
    t.0.nears_begin();
    let a = asked(&mut t.0).unwrap();
    let older = turn(4).into_iter().chain([pill("a", Some((0, 0)))]);
    t.0.answered(a, Ok(page(8, older.chain(turn(5)))));
    assert_eq!(shows(&t.0), turns(4..10, ""));
}

/// One within what a page has stands for all that comes before it as well.
#[test]
fn a_pill_on_a_page_stands_for_all_before_it() {
    let mut t = part();
    t.0.nears_begin();
    let a = asked(&mut t.0).unwrap();
    let older = turn(6).into_iter().chain([pill("a", Some((0, 0)))]);
    t.0.answered(a, Ok(page(12, older.chain(turn(7)))));
    t.0.nears_begin();
    let a = asked(&mut t.0).unwrap();
    t.0.answered(a, Ok(page(0, (0..6).flat_map(turn))));
    let all = [turns(0..7, "a: "), vec!["[a]".into()], turns(7..10, "")];
    assert_eq!(shows(&t.0), all.concat());
}

/// Where a pill stands is counted from the begin, so all has to be here.
#[test]
fn a_part_further_up_is_put_aside_once_it_is_here() {
    let mut t = part();
    t.on(pill("a", Some((2, 6))));
    // Something is said meanwhile.
    turn(10).into_iter().for_each(|e| t.on(e));
    let a = asked(&mut t.0).unwrap();
    t.0.answered(a, Ok(page(0, (0..8).flat_map(turn))));
    let all = [
        turns(0..2, ""),
        turns(2..4, "a: "),
        vec!["[a]".into()],
        turns(4..11, ""),
    ];
    assert_eq!(shows(&t.0), all.concat());
}

/// Two are made while all of it is still on its way, and one is taken back.
#[test]
fn pills_wait_for_each_other() {
    let old = |t: &mut T| {
        let a = asked(&mut t.0).unwrap();
        t.0.answered(a, Ok(page(0, (0..8).flat_map(turn))));
    };
    let mut t = part();
    t.on(pill("a", Some((2, 6))));
    turn(10).into_iter().for_each(|e| t.on(e));
    // Its place is counted with the first one, which stands for a part.
    t.on(pill("b", Some((0, 1))));
    let mut u = part();
    u.on(pill("a", Some((2, 6))));
    u.on(Event::PillGone { id: "a".into() });
    old(&mut t);
    let all = [
        turns(0..2, "b: "),
        turns(2..4, "a: "),
        vec!["b: [a]".into()],
        turns(4..10, "b: "),
        vec!["[b]".into()],
        turns([10], ""),
    ];
    assert_eq!(shows(&t.0), all.concat());
    old(&mut u);
    assert_eq!(shows(&u.0), turns(0..10, ""));
}

/// What the client had when the connection was lost still shows, and doesn't count.
#[test]
fn a_pill_isnt_put_among_what_only_stands_in() {
    let mut t = part();
    t.0.lost();
    t.0.reconnect();
    let open = t.0.effects().into_iter().find_map(|e| match e {
        Effect::Ask(a @ Ask::Open(_)) => Some(a),
        _ => None,
    });
    let open = open.unwrap();
    // As much as was here is to be here again.
    assert!(matches!(&open, Ask::Open(o) if o.last.is_some_and(|n| n > 0)));
    t.0.answered(open, Ok(json!({"session": S, "before": 18})));
    assert_eq!(shows(&t.0), turns([8, 9], ""));
    t.on(pill("a", Some((0, 0))));
    assert_eq!(shows(&t.0), ["a: (a)", "[a]"]);
}
