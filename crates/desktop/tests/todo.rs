//! The todo tree: its page, an item with its chat, what waits for the person, and what an agent
//! proposes.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::desk::Action;
use cheaphand_desktop::todo::{Shows, Todoing};
use cheaphand_protocol::{
    AskKind, Attachment, Event, Mark, Progress, Suggestion, TodoAsk, TodoItem, TodoNew, TodoStep,
    TodoTree,
};
use scene::{S, Scene, answer, ready, session, user, wide};
use serde_json::{Value, json};

/// Items by `title | mark | progress`, two spaces for each level.
fn tree(text: &str) -> TodoTree {
    let mut t = TodoTree {
        at_once: 1,
        ..TodoTree::default()
    };
    let mut over: Vec<u64> = Vec::new();
    for (n, l) in text.lines().filter(|l| !l.trim().is_empty()).enumerate() {
        let depth = (l.len() - l.trim_start().len()) / 2;
        over.truncate(depth);
        let mut w = l.split('|').map(str::trim);
        let id = n as u64 + 1;
        t.items.push(TodoItem {
            id,
            parent: over.last().copied().unwrap_or(0),
            title: w.next().unwrap().into(),
            done_when: "Everything in it is".into(),
            mark: match w.next().unwrap_or_default() {
                "i" => Mark::Incomplete,
                "d" => Mark::Draft,
                _ => Mark::Ready,
            },
            progress: match w.next() {
                Some(p) => serde_json::from_value(p.into()).unwrap(),
                None => Progress::Open,
            },
            ..TodoItem::default()
        });
        over.push(id);
    }
    t
}

const SHOP: &str = "\
Open the shop | i
  Checkout | r
    Pay by card | r | done
    Work out the shipping | r | done
    Coupon codes | r | working
    Refunds | r | needs_you
    Receipts by e-mail | r
    Codes for one customer only | d
  Customer accounts | i
    Sign in with e-mail | r
    Wish lists | i
  Product photos | d
  Loyalty points | r | dropped
Sell in other countries | i
Move the pictures to the new store | r | blocked";

fn shop() -> TodoTree {
    let mut t = tree(SHOP);
    (t.running, t.next) = (true, 7);
    let i = &mut t.items[4];
    i.done_when = "A customer types one code at checkout and sees what it takes off.\nA code that ran out says so, and nothing is lost.\nThe tests cover both.".into();
    let step = |text: &str, done| TodoStep {
        text: text.into(),
        done,
    };
    i.steps = vec![
        step("Find where the total is worked out", true),
        step("Take the code off before shipping", true),
        step("Say so when a code ran out", false),
        step("Tests for both", false),
    ];
    let link = |id, target: &str| Attachment {
        id,
        ..Attachment::read(target).unwrap()
    };
    i.links = vec![
        link(1, "https://acme.atlassian.net/browse/SHOP-142"),
        link(2, "acme/shop#318"),
    ];
    i.session = "coupon".into();
    i.folder = "/home/me/.cheaphand/todo/coupon-codes".into();
    t.items[5].ask = Some(TodoAsk {
        kind: AskKind::Question,
        id: "q1".into(),
        text: "A refund after 30 days: refuse it, or let the shop decide?".into(),
        choices: vec!["Refuse it".into(), "Let the shop decide".into()],
    });
    t.items[5].session = "refunds".into();
    t.items[7].from = 5;
    t.items[14].why = "the new store isn't paid for".into();
    t
}

/// A window with that tree in view.
fn on_tree() -> Scene {
    let mut s = wide();
    s.set_todo(shop());
    s.send(Action::Todo(Todoing::Show(Shows::Tree)));
    s
}

fn last(s: &Scene, method: &str) -> Value {
    s.asked(method).last().cloned().unwrap_or(Value::Null)
}

fn changed(s: &Scene) -> Value {
    last(s, "todo.change")["change"].clone()
}

#[test]
fn nothing_shows_until_there_is_an_item() {
    let mut s = wide();
    assert!(!s.has_row("Todo"));
    s.write("/todo");
    s.press("enter");
    assert_eq!(s.keys_at(), "Todo");
    s.check("todo-empty");
    s.press("n");
    s.write("Take coupons");
    s.press("tab");
    s.write("a code takes money off");
    s.check("todo-first");
    s.press("ctrl-enter");
    let want = json!({"do": "add", "parent": 0, "before": 0, "items": [
        {"title": "Take coupons", "done_when": "a code takes money off", "mark": "ready"},
    ]});
    assert_eq!(changed(&s), want);
    // The next ones come after it, in the order that they are written in.
    assert_eq!(s.keys_at(), "Todo");
    s.press("n");
    s.write("Two");
    s.press("enter");
    s.write("Three");
    s.press("enter escape");
    // Esc once for the next one that nothing was written in.
    let titles: Vec<_> = s.todo().items.into_iter().map(|i| i.title).collect();
    assert_eq!(titles, ["Take coupons", "Two", "Three"]);
    assert_eq!((s.keys_at(), s.todo_at()), ("Todo".into(), "Three".into()));
    s.press("escape");
    assert_eq!(s.keys_at(), "Message");
    assert!(s.has_row("Todo"), "there is one now");
}

#[test]
fn the_tree_goes_by_keys() {
    let mut s = on_tree();
    s.check("todo-tree");
    // Out of the first one, and down to those in it.
    s.press("left down");
    assert_eq!(s.todo_at(), "Sell in other countries");
    s.press("up right right right");
    assert_eq!(s.todo_at(), "Pay by card");
    s.press("end up up d");
    assert_eq!(s.todo_at(), "Loyalty points");
    s.press("up r");
    assert_eq!(
        changed(&s),
        json!({"do": "mark", "id": 12, "mark": "ready"})
    );
    s.press("alt-up");
    let up = json!({"do": "move", "id": 12, "parent": 1, "before": 9});
    assert_eq!(changed(&s), up);
    assert_eq!(s.todo_at(), "Product photos");
    s.press("space");
    s.check("todo-menu");
    s.write("attach");
    s.press("enter");
    s.write("SHOP-7");
    s.press("escape");
    assert_eq!(s.keys_at(), "Todo");
    s.press("delete down enter");
    assert_eq!(changed(&s), json!({"do": "remove", "id": 12}));
}

#[test]
fn what_cannot_stand_there_has_ways_on() {
    let mut s = on_tree();
    s.press("down down i");
    s.check("todo-refused");
    let before = s.asked("todo.change").len();
    s.press("down enter");
    // Its parent first, and then the item itself.
    let all = s.asked("todo.change");
    let all: Vec<_> = all[before..].iter().map(|c| &c["change"]).collect();
    assert_eq!(
        all[0],
        &json!({"do": "mark", "id": 2, "mark": "incomplete"})
    );
    assert_eq!(
        all[1],
        &json!({"do": "mark", "id": 3, "mark": "incomplete"})
    );
    assert_eq!(s.keys_at(), "Todo");
}

#[test]
fn an_item_is_dragged_into_another_or_between_two() {
    let mut s = on_tree();
    let from = s.middle_of("todo-line-7");
    let to = s.middle_of("todo-line-10");
    s.drag(from, (from.0, to.1));
    let into = json!({"do": "move", "id": 7, "parent": 10, "before": 0});
    assert_eq!(changed(&s), into);
    let from = s.middle_of("todo-line-7");
    let to = s.middle_of("todo-line-3");
    s.drag(from, (to.0, to.1 - 17.));
    let between = json!({"do": "move", "id": 7, "parent": 2, "before": 3});
    assert_eq!(changed(&s), between);
}

#[test]
fn it_runs_until_it_is_paused() {
    let mut s = on_tree();
    let (x, y) = s.middle_of("todo-more");
    s.click(x, y);
    assert_eq!(last(&s, "todo.run"), json!({"on": true, "at_once": 2}));
    let (x, y) = s.middle_of("todo-run");
    s.click(x, y);
    assert_eq!(last(&s, "todo.run"), json!({"on": false}));
    assert_eq!(s.keys_at(), "Todo", "or Enter would press it again");
    assert!(s.todo().pausing);
    s.check("todo-pausing");
    let (x, y) = s.middle_of("todo-needs");
    s.click(x, y);
    s.check("todo-needs");
    let (x, y) = s.middle_of("todo-choice-6-1");
    s.click(x, y);
    let said = json!({"id": 6, "text": "Let the shop decide"});
    assert_eq!(last(&s, "todo.say"), said);
    s.press("escape");
    assert_eq!(s.keys_at(), "Todo");
}

#[test]
fn whoever_says_it_is_done_waits_for_a_yes() {
    let mut s = wide();
    let mut t = shop();
    let i = &mut t.items[5];
    i.ask = Some(TodoAsk {
        kind: AskKind::Done,
        text: "Refunds work, also for part of an order. The tests are green.".into(),
        ..TodoAsk::default()
    });
    t.items[4].progress = Progress::NeedsYou;
    t.items[4].ask = Some(TodoAsk {
        kind: AskKind::Permission,
        id: "p1".into(),
        text: "npm publish --dry-run".into(),
        ..TodoAsk::default()
    });
    s.set_todo(t);
    s.send(Action::Todo(Todoing::Show(Shows::Needs)));
    s.check("todo-done");
    let (x, y) = s.middle_of("todo-allow-5");
    s.click(x, y);
    let allowed = json!({"session": "coupon", "id": "p1", "decision": "once"});
    assert_eq!(last(&s, "session.answer"), allowed);
    let (x, y) = s.middle_of("todo-not-yet-6");
    s.click(x, y);
    s.write("and by voucher");
    s.press("enter");
    assert_eq!(
        last(&s, "todo.say"),
        json!({"id": 6, "text": "and by voucher"})
    );
}

#[test]
fn an_item_stands_beside_its_chat() {
    let mut s = on_tree();
    s.press("down down down down enter");
    assert_eq!(last(&s, "session.open")["resume"], "coupon");
    s.on_all(
        "coupon",
        [
            ready(),
            user("Use the words from the help page for a code that ran out."),
            answer("Will do. I'll take the sentence from there."),
        ],
    );
    s.check("todo-item");
    assert!(!s.has_row("Coupon codes"), "it isn't among the sessions");
    // The box under the conversation has the keys, as with any session.
    assert_eq!(s.keys_at(), "Message");
    let (x, y) = s.middle_of("todo-back");
    s.click(x, y);
    assert_eq!(
        (s.keys_at(), s.todo_at()),
        ("Todo".into(), "Coupon codes".into())
    );
    // Narrow, there is only room for one of the two.
    s.press("enter");
    s.resize(620., 700.);
    s.check("todo-narrow");
}

#[test]
fn an_item_without_a_chat_gets_one() {
    let mut s = wide();
    let mut t = shop();
    t.items[8].suggestions = vec![Suggestion {
        id: 1,
        title: "Delete an account".into(),
        done_when: "nothing of it is left after 30 days".into(),
        ..Suggestion::default()
    }];
    s.set_todo(t);
    s.send(Action::Todo(Todoing::Open(9)));
    s.check("todo-alone");
    let (x, y) = s.middle_of("todo-chat");
    s.click(x, y);
    assert_eq!(last(&s, "session.open")["todo"], 9);
    // What its folder and its words are, the server knows.
    s.send(Action::New(None));
    assert_eq!(last(&s, "session.open")["todo"], Value::Null);
}

#[test]
fn what_an_agent_proposes_is_added_by_hand() {
    let new = |title: &str, done_when: &str, items| TodoNew {
        title: title.into(),
        done_when: done_when.into(),
        items,
        ..TodoNew::default()
    };
    let items = vec![
        new(
            "Order history",
            "everything in it is",
            vec![
                new("List all orders", "newest first, 20 to a page", vec![]),
                new("Order the same again", "it fills the cart", vec![]),
            ],
        ),
        new("Keep addresses", "a saved one fills the checkout", vec![]),
        new(
            "Change the e-mail address",
            "the new one is checked by mail",
            vec![],
        ),
    ];
    let mut s = wide();
    s.set_todo(shop());
    s.all([
        user("Customers should have an account. What do we need first?"),
        answer("Orders would come next, and then the addresses."),
        Event::Proposed { parent: 9, items },
    ]);
    s.check("todo-proposed");
    let press = |s: &mut Scene, id: &str| {
        let (x, y) = s.middle_of(id);
        s.click(x, y);
    };
    press(&mut s, "plan-pick-4");
    press(&mut s, "plan-edit-3");
    s.press("ctrl-a");
    s.write("Keep all addresses");
    s.press("enter");
    press(&mut s, "plan-down-1");
    press(&mut s, "plan-pick-0");
    press(&mut s, "plan-pick-1");
    s.check("todo-proposed-changed");
    press(&mut s, "plan-drafts");
    let c = changed(&s);
    assert_eq!((&c["parent"], &c["session"]), (&json!(9), &json!(S)));
    let titles: Vec<_> = c["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| &i["title"])
        .collect();
    assert_eq!(titles, ["Order the same again", "Keep all addresses"]);
    assert_eq!(c["items"][0]["mark"], "draft");
}

#[test]
fn a_session_becomes_an_item() {
    let mut s = wide();
    s.set_todo(shop());
    s.set_sessions(vec![session("blog", "blog", "Release notes", 1)]);
    let (x, y) = s.row("Release notes");
    s.right_click(x, y);
    s.write("todo");
    s.press("enter");
    s.write("other");
    s.check("todo-adopt");
    s.press("enter");
    let c = changed(&s);
    assert_eq!(
        (&c["do"], &c["session"], &c["parent"]),
        (&json!("adopt"), &json!("blog"), &json!(14))
    );
}
