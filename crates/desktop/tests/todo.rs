//! The todo tree and the inbox, by hand and by keys.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_protocol::{
    Attachment, AttachmentKind, Choice, Event, Item, Proposal, Proposed, Review, Stage, Step,
    StepState, Todo, Waiting, Why, WhyKind,
};
use scene::{Scene, answer, clock, end, session, start, user};
use serde_json::{Value, json};

const MINUTE: u64 = 60_000;

fn steps(all: &[(&str, StepState)]) -> Vec<Step> {
    let step = |(text, state): &(&str, StepState)| Step {
        text: (*text).into(),
        state: *state,
    };
    all.iter().map(step).collect()
}

fn why(kind: WhyKind, text: &str, minutes: u64) -> Why {
    Why {
        kind,
        text: text.into(),
        at: clock() - minutes * MINUTE,
        ..Why::default()
    }
}

/// A shop that is being built, with something of every kind in it.
fn shop() -> Todo {
    use Stage::*;
    // id, parent, title, ready, stage
    let all = [
        (1, 0, "Open the shop", true, Open),
        (2, 1, "Checkout", true, Open),
        (3, 2, "Pay by card", true, Done),
        (4, 2, "Work out the shipping", true, Done),
        (5, 2, "Coupon codes", true, Working),
        (6, 2, "Refunds", true, NeedsYou),
        (7, 2, "Receipts by e-mail", true, Open),
        (8, 2, "Codes for one customer only", false, Open),
        (9, 1, "Customer accounts", false, Open),
        (10, 9, "Sign in with e-mail", true, Open),
        (11, 1, "Product photos", false, Open),
        (12, 1, "Loyalty points", true, Dropped),
        (13, 0, "Sell in other countries", false, Open),
    ];
    let mut items: Vec<_> = all
        .into_iter()
        .map(|(id, parent, title, ready, stage)| Item {
            id,
            parent,
            title: title.into(),
            outcome: if ready {
                "It works.".into()
            } else {
                String::new()
            },
            draft: !ready,
            stage,
            ..Item::default()
        })
        .collect();
    let coupons = &mut items[4];
    coupons.outcome = "- A customer types one code at checkout and sees what it takes off.\n- A code that ran out says so, and nothing is lost.\n- The tests cover both.".into();
    coupons.steps = steps(&[
        ("Find where the total is worked out", StepState::Done),
        ("Take the code off before shipping", StepState::Done),
        ("Say so when a code ran out", StepState::Doing),
        ("Tests for both", StepState::Open),
    ]);
    coupons.session = "work-5".into();
    let mut link = Attachment::read("acme/shop#318").unwrap();
    link.about = "Closed · The old try".into();
    link.id = 1;
    coupons.links = vec![link, review()];
    items[5].why = Some(why(
        WhyKind::Question,
        "How long can someone send things back?",
        20,
    ));
    items[5].session = "work-6".into();
    items[7].from = 5;
    Todo {
        items,
        run: true,
        at_once: 2,
        inbox: inbox(),
        ..Todo::default()
    }
}

fn review() -> Attachment {
    Attachment {
        id: 9,
        kind: AttachmentKind::Review,
        name: "Take coupon codes at checkout".into(),
        target: "/home/me/shop".into(),
        review: Some(Box::new(Review {
            number: 1,
            body: "**What**\n\nCustomers can type one code at checkout and see what it takes off.\n\n**Why**\n\nCodes from the newsletter only worked by phone so far.\n\n**Approach**\n\nThe code comes off in `total()`, before shipping, so receipts and refunds see the same number.".into(),
            branch: "coupon-codes".into(),
            base: "main".into(),
            files: 4,
            add: 61,
            del: 9,
            ..Review::default()
        })),
        ..Attachment::default()
    }
}

fn inbox() -> Vec<Waiting> {
    vec![
        Waiting {
            title: "Take coupon codes at checkout".into(),
            why: why(WhyKind::Review, "", 4),
            session: "work-5".into(),
            item: 5,
            review: Some(review()),
            ..Waiting::default()
        },
        Waiting {
            title: "How long can someone send things back?".into(),
            why: Why {
                id: "q1".into(),
                choices: vec![
                    Choice {
                        label: "14 days".into(),
                        about: "What the law asks for".into(),
                    },
                    Choice {
                        label: "30 days".into(),
                        about: String::new(),
                    },
                ],
                ..why(
                    WhyKind::Question,
                    "How long can someone send things back?",
                    20,
                )
            },
            session: "work-6".into(),
            item: 6,
            ..Waiting::default()
        },
        Waiting {
            title: "Words for the 2.0 release notes".into(),
            why: why(
                WhyKind::SaysDone,
                "The notes are in `NOTES.md`, one line for each change.",
                61,
            ),
            session: "blog".into(),
            chat: "Release notes".into(),
            ..Waiting::default()
        },
    ]
}

fn with_shop(theme: &str) -> Scene {
    let mut s = Scene::sized(1280., 800., theme).readied();
    s.set_todo(shop());
    s
}

/// Where the button for what is new is.
const PLUS: (f32, f32) = (233., 73.);
/// Where the inbox, the tree and what unfolds that stand at the left.
const INBOX: (f32, f32) = (60., 110.);
const TODO: (f32, f32) = (60., 138.);
const UNFOLD: (f32, f32) = (229., 138.);

fn click(s: &mut Scene, (x, y): (f32, f32)) {
    s.click(x, y);
}

/// Where the line of an item stands on the page, by its place from the top.
fn line(n: u8) -> (f32, f32) {
    (420., 125. + 34. * f32::from(n))
}

fn last(s: &Scene, method: &str) -> Value {
    s.asked(method).last().cloned().unwrap_or(Value::Null)
}

#[test]
fn nothing_shows_before_the_first_item() {
    let mut s = Scene::sized(1280., 800., "light").readied();
    s.check("todo-none");
    s.press("ctrl-shift-t");
    assert_eq!(s.keys_at(), "Message");
    // The box finds how to begin, and so does the menu of what is new.
    s.press("ctrl-k");
    s.write("new todo");
    s.press("escape");
    s.right_click(PLUS.0, PLUS.1);
    s.write("new todo");
    s.press("enter");
    assert_eq!(last(&s, "todo.add"), json!({"title": ""}));
    let open = last(&s, "session.open");
    assert_eq!(
        (&open["beside"], &open["side"]),
        (&json!("item-1"), &json!("intent"))
    );
    // It is a draft with its planning chat, and says why it can't be ready.
    assert_eq!(s.keys_at(), "Message");
    s.check("todo-new");
}

#[test]
fn the_tree_on_its_page() {
    let mut s = with_shop("light");
    click(&mut s, TODO);
    s.check("todo-tree");
    let mut s = with_shop("dark");
    s.press("ctrl-shift-t down down down");
    s.check("todo-tree-dark");
}

#[test]
fn the_tree_goes_by_keys() {
    let mut s = with_shop("light");
    s.press("ctrl-shift-t down");
    assert_eq!(s.item_at(), 1);
    s.press("down left");
    assert_eq!(s.items_shown(), 7, "what is in it is folded");
    s.press("right down");
    assert_eq!(s.item_at(), 3);
    // Two behind it, and the one after them comes next.
    s.press("down down down alt-up");
    let change = json!({"do": "move", "parent": 2, "before": 5});
    assert_eq!(last(&s, "todo.change"), json!({"id": 6, "change": change}));
    s.press("alt-left");
    let change = json!({"do": "move", "parent": 1, "before": 9});
    assert_eq!(last(&s, "todo.change"), json!({"id": 6, "change": change}));
    s.press("alt-right");
    let change = json!({"do": "move", "parent": 2, "before": 0});
    assert_eq!(last(&s, "todo.change"), json!({"id": 6, "change": change}));
    s.press("d");
    assert_eq!(last(&s, "todo.change")["change"], json!({"do": "draft"}));
    s.press("r");
    assert_eq!(last(&s, "todo.change")["change"]["do"], "ready");
    // It goes for good only after the box asked.
    let before = s.asked("todo.change").len();
    s.press("delete");
    assert!(s.has_palette());
    s.check("todo-menu");
    assert_eq!(s.asked("todo.change").len(), before);
    s.press("enter");
    assert_eq!(last(&s, "todo.change")["change"], json!({"do": "delete"}));
    s.press("n");
    assert_eq!(last(&s, "todo.add"), json!({"title": "", "parent": 9}));
}

#[test]
fn an_item_is_dragged_into_another_or_before_it() {
    let mut s = with_shop("light");
    s.press("ctrl-shift-t");
    let (_, photos) = line(10);
    let (x, accounts) = line(8);
    s.drag((x, photos), (x, accounts + 6.));
    let change = json!({"do": "move", "parent": 9, "before": 0});
    assert_eq!(last(&s, "todo.change"), json!({"id": 11, "change": change}));
    let (_, photos) = line(10);
    let (_, coupons) = line(4);
    s.drag_on((x, photos), (x, coupons - 16.), |s| s.check("todo-drag"));
    let change = json!({"do": "move", "parent": 2, "before": 5});
    assert_eq!(last(&s, "todo.change"), json!({"id": 11, "change": change}));
}

#[test]
fn the_tree_unfolds_over_the_sessions() {
    let mut s = with_shop("light");
    assert!(s.has_row("Search in titles"));
    click(&mut s, UNFOLD);
    s.check("todo-left");
    assert!(s.left().tree, "and it is so the next time");
    s.click(120., 278.);
    assert_eq!(last(&s, "session.open")["item"], 5);
}

/// The coupons with two reviews, one of them new, over a session with one of its own.
fn with_reviews(theme: &str) -> Scene {
    let mut s = Scene::sized(1280., 800., theme).readied();
    let named = |id: u64, name: &str, new: bool| {
        let mut a = review();
        (a.id, a.name) = (id, name.into());
        if let Some(r) = &mut a.review {
            (r.number, r.new, r.first) = (id, new, clock());
        }
        a
    };
    let reviews = vec![
        named(9, "Take coupon codes at checkout", true),
        named(8, "Tidy up the cart first", false),
    ];
    let mut todo = shop();
    todo.items[4].links = reviews.clone();
    let mut work = session("work-5", "shop", "Coupon codes", 0);
    work.item = 5;
    work.about.attachments = reviews;
    let mut blog = session("blog", "work", "Release notes", MINUTE);
    blog.about.attachments = vec![named(1, "Notes for 2.0", true)];
    s.set_sessions(vec![work, blog]);
    s.set_todo(todo);
    click(&mut s, UNFOLD);
    s
}

#[test]
fn the_reviews_of_an_item_stand_under_it_at_the_left() {
    let mut s = with_reviews("light");
    let shows = |s: &Scene| last(s, "review.read");
    s.check("todo-left-new");
    // What is new is one press away, also from elsewhere.
    s.click(120., 306.);
    assert_eq!(last(&s, "session.open")["item"], 5);
    s.on_all("work-5", [scene::ready()]);
    s.calm();
    assert_eq!(shows(&s), json!({"session": "work-5", "id": 9}));
    assert!(s.has_page());
    s.check("todo-left-review");
    // All of them have a line once the item is in view, and the keys go through both trees.
    s.press("ctrl-alt-down");
    assert_eq!(shows(&s), json!({"session": "work-5", "id": 8}));
    s.press("ctrl-alt-left");
    assert_eq!(shows(&s), json!({"session": "work-5", "id": 9}));
    s.press("ctrl-alt-up");
    assert!(!s.has_page(), "the item is over its first review");
    s.check("todo-left-talk");
    s.press("ctrl-alt-up");
    assert_eq!(s.item_at(), 4);
}

/// What the agent of the coupons did so far.
fn work(s: &mut Scene) {
    s.on_all(
        "work-5",
        [
            scene::ready(),
            user("Take the item on."),
            Event::Busy,
            start("1", "bash", "cat src/cart.rs src/total.rs"),
            end("1", true, "pub fn total() {}\nexit 0", 12),
            answer(
                "The code came off after shipping. I moved it before, and the total is right now.",
            ),
            user("Use the words from the help page for a code that ran out."),
            answer("Will do. I'll take the sentence from there."),
            start("2", "bash", "rg -n 'ran out' help/"),
        ],
    );
}

#[test]
fn an_item_beside_its_chat() {
    let mut s = with_shop("light");
    s.press("ctrl-shift-t");
    click(&mut s, line(4));
    work(&mut s);
    s.check("todo-item");
    // Its words are changed where they stand, and go to the server after a moment.
    s.click(400., 81.);
    s.press("ctrl-a");
    s.write("Coupons");
    std::thread::sleep(std::time::Duration::from_millis(450));
    s.calm();
    let change = json!({"do": "title", "text": "Coupons"});
    assert_eq!(last(&s, "todo.change"), json!({"id": 5, "change": change}));
    s.press("escape");
    assert_eq!(s.keys_at(), "Message");
    s.write("faster");
    s.press("enter");
    let said = last(&s, "session.prompt");
    assert_eq!(said["session"], "work-5", "{said}");
    s.click(1205., 25.);
    assert_eq!(last(&s, "todo.stop"), json!({"id": 5}));
}

fn proposed() -> Proposal {
    let one = |title: &str, outcome: &str, under| Proposed {
        title: title.into(),
        outcome: outcome.into(),
        under,
    };
    Proposal {
        items: vec![
            one("Order history", "Everything in it is.", None),
            one("List all orders", "Newest first, 20 to a page.", Some(0)),
            one(
                "Order the same again",
                "Fills the cart, and says what isn't sold any more.",
                Some(0),
            ),
            one("Keep addresses", "A saved one fills the checkout.", None),
            one(
                "Change the e-mail address",
                "The new one is checked by mail first.",
                None,
            ),
        ],
        ..Proposal::default()
    }
}

#[test]
fn a_proposal_is_ticked_changed_and_taken() {
    let mut s = with_shop("light");
    s.press("ctrl-shift-t");
    click(&mut s, line(8));
    s.on_all(
        "plan-item-9",
        [
            scene::ready(),
            user("Customers should have an account. What do we need first?"),
            answer("Orders would come first, and then the addresses."),
            Event::Idle { aborted: false },
        ],
    );
    // Nothing is proposed before its user says that they know enough.
    s.check("todo-found-out");
    s.click(842., 658.);
    let made = json!({"session": "plan-item-9", "name": "intent", "args": ""});
    assert_eq!(last(&s, "session.run"), made);
    let mut todo = shop();
    todo.items[8].proposal = Some(proposed());
    s.set_todo(todo);
    s.check("todo-proposed");
    s.click(303., 480.);
    s.click(718., 430.);
    s.press("ctrl-a");
    s.write("Keep one address");
    s.check("todo-proposal");
    s.press("enter");
    s.click(352., 549.);
    let change = last(&s, "todo.change")["change"].clone();
    assert_eq!(
        (&change["do"], &change["ready"]),
        (&json!("accept"), &json!(true))
    );
    let titles = change["items"].as_array().unwrap().iter();
    let titles: Vec<_> = titles.map(|i| i["title"].as_str().unwrap()).collect();
    assert_eq!(
        titles,
        [
            "Order history",
            "List all orders",
            "Order the same again",
            "Keep one address"
        ]
    );
}

#[test]
fn what_waits_is_answered_in_the_inbox() {
    let mut s = with_shop("light");
    click(&mut s, INBOX);
    s.check("inbox");
    s.press("down");
    s.check("inbox-question");
    s.press("2");
    let want = json!({"session": "work-6", "id": "q1", "text": "30 days"});
    assert_eq!(last(&s, "session.reply"), want);
    // The next one takes its place.
    s.check("inbox-done");
    s.click(700., 767.);
    let want = json!({"session": "blog", "change": {"do": "unread", "on": false}});
    assert_eq!(last(&s, "about.change"), want);
    s.press("escape");
    assert_eq!(s.keys_at(), "Message");
}

#[test]
fn a_review_is_opened_from_the_inbox_and_judged() {
    let mut s = with_shop("light");
    *s.outside.diff.lock().unwrap() = "diff --git a/src/total.rs b/src/total.rs
--- a/src/total.rs
+++ b/src/total.rs
@@ -41,3 +41,4 @@
 pub fn total(cart: &Cart, code: Option<&Code>) -> Money {
-    let sum = cart.sum() + shipping(cart);
+    let off = code.map_or(Money::ZERO, |c| c.off(cart.sum()));
+    let sum = cart.sum() - off + shipping(cart);
     sum.rounded()
"
    .into();
    click(&mut s, INBOX);
    s.click(730., 767.);
    assert_eq!(
        last(&s, "review.read"),
        json!({"session": "work-5", "id": 9})
    );
    s.frames();
    s.check("inbox-review");
    s.click(1210., 25.);
    assert_eq!(
        last(&s, "todo.change"),
        json!({"id": 5, "change": {"do": "agree"}})
    );
    assert!(!s.has_page());
}

#[test]
fn a_narrow_window_shows_one_at_a_time() {
    let mut s = with_shop("light");
    s.resize(560., 760.);
    s.press("ctrl-shift-t");
    s.check("todo-narrow");
    click(&mut s, line(4));
    work(&mut s);
    s.click(415., 25.);
    s.check("todo-narrow-item");
    s.send(cheaphand_desktop::desk::Action::Todo(
        cheaphand_desktop::todo::Deed::Inbox,
    ));
    s.check("inbox-narrow");
    s.click(300., 170.);
    s.check("inbox-narrow-open");
    // Escape goes back to the list first.
    s.press("escape");
    s.write("x");
    assert_eq!(s.drafts().0, "");
    s.press("escape");
    // What the item says is in view again, and the box for messages once its chat is.
    assert_eq!(s.keys_at(), "Nowhere");
    s.click(415., 25.);
    s.calm();
    assert_eq!(s.keys_at(), "Message");
}

#[test]
fn long_titles_give_way() {
    let mut s = Scene::sized(1000., 700., "dark").readied();
    let mut todo = shop();
    let long = "Let customers who come back from the newsletter use one code for everything in their cart, whatever it costs";
    todo.items[4].title = long.into();
    todo.items[8].title = long.into();
    todo.inbox[1].title = long.into();
    s.set_todo(todo);
    s.press("ctrl-shift-t");
    s.check("todo-long");
}
