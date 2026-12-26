use cheaphand_core::TodoCall;
use cheaphand_protocol::{AskKind, Refused, TodoStep};

use super::*;

/// Items by their titles, two spaces for each level, with `!` before a draft and `?` before an
/// incomplete spec.
fn kept(text: &str) -> Kept {
    let mut k = Kept::default();
    let mut over: Vec<u64> = Vec::new();
    for l in text.lines() {
        over.truncate((l.len() - l.trim_start().len()) / 2);
        let (mark, title) = match l.trim().split_at(1) {
            ("!", t) => (Mark::Draft, t),
            ("?", t) => (Mark::Incomplete, t),
            _ => (Mark::Ready, l.trim()),
        };
        let new = TodoNew {
            title: title.into(),
            done_when: "it works".into(),
            mark,
            ..TodoNew::default()
        };
        let parent = over.last().copied().unwrap_or(0);
        k.change(add(parent, 0, vec![new]), 1).unwrap();
        over.push(k.last);
    }
    k
}

fn add(parent: u64, before: u64, items: Vec<TodoNew>) -> TodoChange {
    TodoChange::Add {
        parent,
        before,
        items,
        session: String::new(),
    }
}

fn id(k: &Kept, title: &str) -> u64 {
    let all = &k.tree.items;
    all.iter().find(|i| i.title == title).expect(title).id
}

/// The tree in the same way, with how each stands where that isn't open.
fn drawn(k: &Kept) -> String {
    let one = |i: &TodoItem| {
        let mark = match i.mark {
            Mark::Ready => "",
            Mark::Draft => "!",
            Mark::Incomplete => "?",
        };
        let at = match i.progress {
            Progress::Open => String::new(),
            p => format!(" ({})", p.label().to_lowercase()),
        };
        let deep = "  ".repeat(k.tree.depth(i.id));
        format!("{deep}{mark}{}{at}", i.title)
    };
    k.tree.items.iter().map(one).collect::<Vec<_>>().join("\n")
}

fn at_work(k: &mut Kept, title: &str) -> u64 {
    let n = id(k, title);
    k.step(
        cheaphand_protocol::Actor::Harness,
        cheaphand_protocol::Act::Begin,
        n,
        2,
    )
    .unwrap();
    n
}

fn follow_up(title: &str) -> TodoCall {
    TodoCall {
        follow_up: Some(TodoNew {
            title: title.into(),
            mark: Mark::Ready,
            ..TodoNew::default()
        }),
        ..TodoCall::default()
    }
}

#[test]
fn the_order_is_the_persons() {
    let mut k = kept("a\n  b\n  c\nd\n?e\n  ?f");
    let n = |k: &Kept, t: &str| if t.is_empty() { 0 } else { id(k, t) };
    let shift = |k: &mut Kept, what: &str, parent: &str, before: &str| {
        let c = TodoChange::Move {
            id: n(k, what),
            parent: n(k, parent),
            before: n(k, before),
        };
        k.change(c, 2)
    };
    shift(&mut k, "a", "", "e").unwrap();
    assert_eq!(drawn(&k), "d\na\n  b\n  c\n?e\n  ?f");
    shift(&mut k, "c", "a", "b").unwrap();
    shift(&mut k, "d", "a", "").unwrap();
    assert_eq!(drawn(&k), "a\n  c\n  b\n  d\n?e\n  ?f");
    let was = k.clone();
    for (what, parent, before) in [("f", "a", ""), ("a", "b", ""), ("d", "", "b")] {
        assert!(shift(&mut k, what, parent, before).is_err());
        assert_eq!(k, was, "{what} into {parent}");
    }
    let c = add(id(&k, "a"), id(&k, "b"), vec![TodoNew::default()]);
    assert!(k.change(c, 2).is_err(), "it has no title");
    assert_eq!(k, was);
}

#[test]
fn a_whole_branch_is_marked_as_far_as_it_can_be() {
    let mut k = kept("?a\n  ?b\n    c\n  !d");
    let mark = |k: &mut Kept, t: &str, mark, within| {
        let id = id(k, t);
        k.change(TodoChange::Mark { id, mark, within }, 2)
    };
    let why = mark(&mut k, "a", Mark::Ready, false).unwrap_err();
    assert_eq!(
        why.to_string(),
        "\"a\" stays an incomplete spec as long as \"b\" in it is one."
    );
    at_work(&mut k, "c");
    mark(&mut k, "a", Mark::Ready, true).unwrap();
    assert_eq!(drawn(&k), "a\n  b\n    c (working)\n  d");
    mark(&mut k, "a", Mark::Incomplete, true).unwrap();
    assert_eq!(drawn(&k), "?a\n  ?b\n    c (working)\n  ?d");
}

#[test]
fn an_agent_only_says_how_its_own_item_stands() {
    let mut k = kept("a\n  b\n  c\n?e\n  f\n  g");
    let b = id(&k, "b");
    let off = k.call(b, follow_up("later"), 2).unwrap_err();
    assert!(off.to_string().contains("aren't at work"), "{off}");
    at_work(&mut k, "b");
    for t in ["one", "two", "One"] {
        k.call(b, follow_up(t), 2).unwrap();
    }
    assert_eq!(
        drawn(&k),
        "a\n  b (working)\n  !one\n  !two\n  c\n?e\n  f\n  g",
        "they are drafts, whatever it says"
    );
    assert_eq!(k.tree.get(id(&k, "one")).unwrap().from, b);
    // In an incomplete spec it can only suggest.
    let f = at_work(&mut k, "f");
    let was = drawn(&k);
    let said = k.call(f, follow_up("more"), 2).unwrap();
    assert!(said.contains("suggested"), "{said}");
    assert_eq!(drawn(&k), was);
    let accept = TodoChange::Accept {
        id: f,
        suggestion: 1,
        mark: Some(Mark::Ready),
    };
    k.change(accept.clone(), 3).unwrap();
    assert!(drawn(&k).ends_with("?e\n  f (working)\n  more\n  g"));
    assert!(k.change(accept, 3).is_err());

    let call = TodoCall {
        steps: Some(vec![TodoStep {
            text: "look".into(),
            done: true,
        }]),
        links: vec!["https://github.com/a/b/pull/7".into()],
        done: Some("It works, I tried it.".into()),
        ..TodoCall::default()
    };
    let said = k.call(b, call, 4).unwrap();
    assert!(said.contains("a/b #7 is attached."), "{said}");
    let i = k.tree.get(b).unwrap();
    assert_eq!((i.progress, i.steps.len()), (Progress::NeedsYou, 1));
    let ask = i.ask.as_ref().unwrap();
    assert_eq!(
        (ask.kind, ask.text.as_str()),
        (AskKind::Done, "It works, I tried it.")
    );
    // Only the person agrees.
    k.change(TodoChange::Agree { id: b }, 5).unwrap();
    assert_eq!(k.tree.get(b).unwrap().why, "It works, I tried it.");
    let link = TodoCall {
        links: vec!["not an address".into()],
        ..TodoCall::default()
    };
    assert!(k.call(f, link, 5).is_err());
}

#[test]
fn what_waits_goes_on_and_what_is_over_is_shown() {
    let mut k = kept("a\n  b\n  c\nd\ne");
    let [a, b, c, d, e] = ["a", "b", "c", "d", "e"].map(|t| id(&k, t));
    let block = |id, on, why: &str| TodoChange::Block {
        id,
        on,
        why: why.into(),
    };
    assert!(matches!(
        k.change(block(e, 0, " "), 2),
        Err(Refused::Bad(_))
    ));
    k.change(block(e, 0, "Mia sends the logo"), 2).unwrap();
    k.change(block(d, b, ""), 2).unwrap();
    assert_eq!(k.change(block(b, d, ""), 2), Err(Refused::InCircles));
    at_work(&mut k, "b");
    k.change(TodoChange::Agree { id: b }, 3).unwrap();
    k.settle(3);
    assert_eq!(drawn(&k), "a\n  b (done)\n  c\nd\ne (blocked)");
    k.change(TodoChange::Drop { id: c }, 4).unwrap();
    k.settle(4);
    let ask = k.tree.get(a).unwrap().ask.clone().unwrap();
    assert_eq!(ask.text, "All 2 in it are done.");
    // Something more to do in it, so it isn't that any more.
    k.change(TodoChange::Reopen { id: c }, 5).unwrap();
    k.settle(5);
    assert_eq!(drawn(&k), "a\n  b (done)\n  c\nd\ne (blocked)");
    for t in ["b", "c"] {
        let _ = k.change(TodoChange::Agree { id: id(&k, t) }, 6);
    }
    k.settle(6);
    k.change(TodoChange::Agree { id: a }, 7).unwrap();
    let new = TodoNew {
        title: "x".into(),
        ..TodoNew::default()
    };
    k.change(add(b, 0, vec![new]), 8).unwrap();
    k.settle(8);
    assert!(
        drawn(&k).starts_with("a\n  b\n    x\n  c (done)"),
        "{}",
        drawn(&k)
    );
    k.change(TodoChange::Remove { id: a }, 9).unwrap();
    k.settle(9);
    assert_eq!(drawn(&k), "d\ne (blocked)");
    let n = TodoNew {
        title: "y".into(),
        ..TodoNew::default()
    };
    k.change(add(0, 0, vec![n]), 9).unwrap();
    assert_eq!(k.last, 7, "a number is never given twice");
}

#[test]
fn nobody_works_on_what_was_dropped_around_them() {
    let mut k = kept("a\n  b\n  c");
    at_work(&mut k, "b");
    k.change(TodoChange::Drop { id: id(&k, "a") }, 2).unwrap();
    k.settle(2);
    assert_eq!(drawn(&k), "a (dropped)\n  b\n  c");
}

#[test]
fn the_tree_is_a_file_that_a_person_can_read() {
    let dir = tempfile::tempdir().unwrap();
    let mut t = Todos::new(dir.path());
    assert_eq!((t.tree().at_once, t.broken.as_str()), (1, ""));
    t.kept = kept("a\n  b\nc");
    at_work(&mut t.kept, "b");
    let c = id(&t.kept, "c");
    t.kept
        .step(
            cheaphand_protocol::Actor::Harness,
            cheaphand_protocol::Act::Begin,
            c,
            2,
        )
        .unwrap();
    let asks = cheaphand_protocol::TodoAsk {
        id: "q1".into(),
        text: "Which?".into(),
        ..Default::default()
    };
    t.kept
        .ask(c, cheaphand_protocol::Actor::Harness, asks, 2)
        .unwrap();
    t.kept.tree.running = true;
    t.write().unwrap();
    let text = fs::read_to_string(&t.at).unwrap();
    assert!(text.contains("\n  \"running\": true,\n"), "{text}");
    // The server went away, and is there again.
    let t = Todos::new(dir.path());
    assert_eq!(drawn(&t.kept), "a\n  b\nc (needs you)");
    let ask = t.tree().get(c).unwrap().ask.clone().unwrap();
    assert_eq!((ask.id.as_str(), ask.text.as_str()), ("", "Which?"));
    assert!(t.tree().running);

    fs::write(&t.at, "{\"items\": [").unwrap();
    let t = Todos::new(dir.path());
    let why = t.fine().unwrap_err().message;
    assert!(why.contains("tree.json"), "{why}");
}

#[test]
fn an_intent_gives_the_words() {
    let (done, notes) = from_intent(
        "What: a shop\nWhy: to sell\n**Done when:** it sells\nand pays\nLeave alone: x",
    );
    assert_eq!(done, "it sells\nand pays");
    assert_eq!(notes, "What: a shop\nWhy: to sell\nLeave alone: x");
    assert_eq!(
        from_intent("just this"),
        (String::new(), "just this".into())
    );
}

#[test]
fn an_agent_hears_what_its_item_is_for() {
    let mut k = kept("Open the shop\n  Pay\n    Coupons\n    Cards\n  Ship");
    let edit = |id, notes: &str| TodoChange::Edit {
        id,
        title: None,
        done_when: None,
        notes: Some(notes.into()),
    };
    let (shop, cards) = (id(&k, "Open the shop"), id(&k, "Cards"));
    k.change(edit(shop, "The code is at a.b/shop"), 2).unwrap();
    let c = at_work(&mut k, "Coupons");
    let done = TodoCall {
        done: Some("They are taken off once.".into()),
        ..TodoCall::default()
    };
    k.call(c, done, 2).unwrap();
    k.change(TodoChange::Agree { id: c }, 2).unwrap();
    let text = brief::brief(&k.tree, cards);
    let at = |t: &str| text.find(t).unwrap_or_else(|| panic!("no {t}: {text}"));
    let order = [
        "Cards\nDone when: it works",
        "1. Open the shop",
        "The code is at a.b/shop",
        "2. Pay",
        "- Coupons: They are taken off once.",
    ];
    assert!(order.map(at).is_sorted());
    assert!(!text.contains("Ship"), "that is somebody else's");
    let was = k.tree.clone();
    k.change(edit(shop, "It moved to c.d/shop"), 3).unwrap();
    let news = brief::news(&was, &k.tree, cards).unwrap();
    assert!(news.contains("c.d/shop") && !news.contains("your item. It says"));
    assert_eq!(brief::news(&k.tree, &k.tree, cards), None);
}
