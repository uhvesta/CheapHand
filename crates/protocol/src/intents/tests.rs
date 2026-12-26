use super::*;

/// Intents by lines such as `a`, `  b*` under it, with `*` for a draft and `~` for a session without
/// one. Each is the session of its title.
fn tree(text: &str) -> Intents {
    let mut t = Intents::default();
    let mut above: Vec<String> = Vec::new();
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        let deep = (l.len() - l.trim_start().len()) / 2;
        above.truncate(deep);
        let id = l.trim().trim_end_matches(['*', '~']);
        let n = NewIntent {
            title: id.to_owned(),
            text: format!("{id} works"),
            parent: above.last().cloned().unwrap_or_default(),
            ..NewIntent::default()
        };
        t.add(id, n, 1).unwrap();
        let i = t.get_mut(id).unwrap();
        (i.draft, i.plain) = (l.ends_with('*'), l.ends_with('~'));
        above.push(id.to_owned());
    }
    t.settle(1);
    t
}

fn next(t: &Intents) -> Option<&str> {
    t.next().map(|i| i.id.as_str())
}

fn act(t: &mut Intents, id: &str, c: IntentChange) {
    t.change(id, c, 2).unwrap();
}

fn put(t: &mut Intents, id: &str, parent: &str, before: &str) -> Result<(), String> {
    let (parent, before) = (parent.to_owned(), before.to_owned());
    t.change(id, IntentChange::Move { parent, before }, 2)
}

fn shape(t: &Intents) -> String {
    let row = |(i, deep): (&Intent, usize)| format!("{}{}", "-".repeat(deep), i.id);
    t.rows().into_iter().map(row).collect::<Vec<_>>().join(" ")
}

const READY: IntentChange = IntentChange::Ready { under: false };

#[test]
fn nothing_starts_in_a_draft_however_deep() {
    let mut t = tree("shop*\n  pay\n    card\n  mail*\nsite\n");
    assert_eq!(next(&t), Some("site"));
    act(&mut t, "shop", READY);
    assert_eq!(next(&t), Some("card"), "what is ready in it joins");
    assert!(!t.may_start("mail"), "a draft in it stays one");
    act(&mut t, "pay", IntentChange::Draft);
    assert_eq!(next(&t), Some("site"));
    assert_eq!(t.held_by("card").unwrap().id, "pay");
    // What is put away takes no part.
    t.get_mut("site").unwrap().archived = true;
    assert_eq!(next(&t), None);
}

#[test]
fn nothing_goes_on_under_one_that_was_taken_back() {
    let mut t = tree("shop\n  pay\n    card\n  mail\nsite\n");
    for id in ["card", "mail", "site"] {
        t.get_mut(id).unwrap().stage = Stage::Working;
    }
    let stage = |t: &Intents, id: &str| t.get(id).unwrap().stage;
    act(&mut t, "pay", IntentChange::Draft);
    assert_eq!(stage(&t, "card"), Stage::Open);
    assert_eq!((t.working(), stage(&t, "mail")), (2, Stage::Working));
    act(&mut t, "shop", IntentChange::Draft);
    assert_eq!(stage(&t, "mail"), Stage::Open);
    put(&mut t, "site", "shop", "").unwrap();
    assert_eq!((t.working(), next(&t)), (0, None));
}

#[test]
fn a_session_without_one_holds_nothing_back() {
    let t = tree("chat~\n  pay\nshop*\n  chat2~\n    mail\n");
    assert_eq!((next(&t), t.ready()), (Some("pay"), 1));
    assert_eq!(t.held_by("mail").unwrap().id, "shop");
    assert_eq!(t.of("chat"), None);
    assert_eq!(t.clone().change("chat", READY, 2).unwrap_err(), GONE);
    let mut t = tree("chat~\n  pay\n");
    act(&mut t, "pay", IntentChange::Agree);
    assert_eq!(t.get("chat").unwrap().why, None, "nor asks for anything");
}

#[test]
fn a_new_one_is_a_draft_until_it_says_what_done_means() {
    let mut t = Intents::default();
    let n = NewIntent {
        title: " a \n b ".into(),
        open: "Where?".into(),
        ..NewIntent::default()
    };
    t.add("a", n, 1).unwrap();
    let a = t.get("a").unwrap();
    assert_eq!(
        (a.title.as_str(), a.draft, a.needs_intent()),
        ("a b", true, true)
    );
    assert_eq!(a.in_a_line(), "Open: Where?");
    let no = t.change("a", READY, 2).unwrap_err();
    assert_eq!(no, "Say what done means first.");
    let text = |t: &str| IntentChange::Text { text: t.into() };
    act(&mut t, "a", text("it runs"));
    assert!(!t.may_start("a"), "its user says when");
    act(&mut t, "a", READY);
    assert!(t.may_start("a"));
    act(&mut t, "a", text(" "));
    assert!(t.get("a").unwrap().needs_intent());
}

#[test]
fn they_go_from_the_top_down_and_moving_always_works() {
    let mut t = tree("a\n  b\n  c\nd\n");
    assert_eq!(next(&t), Some("b"));
    put(&mut t, "c", "a", "b").unwrap();
    assert_eq!(shape(&t), "a -c -b d");
    put(&mut t, "d", "a", "").unwrap();
    assert_eq!(shape(&t), "a -c -b -d");
    act(&mut t, "d", IntentChange::Draft);
    put(&mut t, "a", "", "").unwrap();
    put(&mut t, "d", "", "a").unwrap();
    assert_eq!(shape(&t), "d a -c -b");
    put(&mut t, "a", "d", "").unwrap();
    assert_eq!((shape(&t).as_str(), next(&t)), ("d -a --c --b", None));
    assert!(put(&mut t, "d", "c", "").is_err() && put(&mut t, "d", "d", "").is_err());
}

#[test]
fn one_that_holds_others_asks_once_they_are_over() {
    let mut t = tree("a\n  b\n  c\n  d*\n");
    let stage = |t: &Intents| t.get("a").unwrap().stage;
    assert_eq!(t.count("a"), (0, 3));
    act(&mut t, "b", IntentChange::Agree);
    t.get_mut("c").unwrap().archived = true;
    t.settle(2);
    assert_eq!(t.count("a"), (1, 2));
    assert_eq!(stage(&t), Stage::Open, "a draft is left");
    act(&mut t, "d", IntentChange::Agree);
    let why = t.get("a").unwrap().why.as_ref().unwrap().kind;
    assert_eq!((stage(&t), why), (Stage::NeedsYou, WhyKind::AllDone));
    act(&mut t, "d", IntentChange::Reopen);
    assert_eq!(stage(&t), Stage::Open);
    act(&mut t, "d", IntentChange::Agree);
    act(&mut t, "a", IntentChange::Agree);
    assert_eq!(t.get("a").unwrap().ended, 2);
    act(&mut t, "b", IntentChange::Reopen);
    assert_eq!(stage(&t), Stage::Open, "it holds one again");
    assert_eq!(next(&t), Some("b"));
}

#[test]
fn a_goal_that_is_done_doesnt_begin_again_once_its_pieces_are_put_away() {
    let mut t = tree("a\n  b\n");
    act(&mut t, "b", IntentChange::Agree);
    let asked = |t: &Intents| t.get("a").unwrap().stage == Stage::NeedsYou;
    assert!(asked(&t));
    t.get_mut("b").unwrap().archived = true;
    t.settle(3);
    assert!(asked(&t) && next(&t).is_none());
}

#[test]
fn without_words_it_is_a_draft_that_nobody_works_on() {
    let mut t = tree("a\n");
    t.get_mut("a").unwrap().stage = Stage::Working;
    let text = String::new();
    act(&mut t, "a", IntentChange::Text { text });
    let a = t.get("a").unwrap();
    assert!(a.draft && a.stage == Stage::Open);
}

#[test]
fn what_is_noted_for_later_waits_as_a_draft_beside_it() {
    let mut t = tree("a\n  b\n  c\n");
    let n = |title: &str| NewIntent {
        title: title.into(),
        ..NewIntent::default()
    };
    t.add_later("b", "e", n("e"), 2).unwrap();
    t.add_later("b", "f", n("f"), 2).unwrap();
    assert_eq!(shape(&t), "a -b -e -f -c");
    let f = t.get("f").unwrap();
    assert_eq!((f.draft, f.from.as_str()), (true, "b"));
    assert!(t.add_later("b", "g", n(" "), 2).is_err());
}

#[test]
fn a_damaged_tree_has_an_end() {
    let mut t = tree("a\n  b\n");
    t.get_mut("a").unwrap().parent = "b".into();
    assert_eq!((t.above("a").len(), t.rows().len()), (2, 0));
    assert_eq!(t.family("a"), ["a", "b"]);
    t.settle(2);
    t.get_mut("a").unwrap().parent = "gone".into();
    assert_eq!(shape(&t), "a -b");
}

#[test]
fn an_intent_is_read_by_its_parts() {
    let text = "**What:** A coupon\ncomes off once\ndone when: 20 and 5 make 15\n- and 3 and 5 make 0\nOpen:\n";
    let done = "20 and 5 make 15\n- and 3 and 5 make 0";
    assert_eq!(
        parts_of(text),
        [
            ("What", "A coupon\ncomes off once".to_owned()),
            ("Done when", done.to_owned())
        ]
    );
    assert_eq!(parts_of("it runs"), [("Done when", "it runs".to_owned())]);
    let i = Intent {
        text: text.into(),
        ..Intent::default()
    };
    assert_eq!(i.in_a_line(), format!("Done when: {}", title_line(done)));
}
