//! The one tree of sessions with their intents, and the inbox, by hand and by keys.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_protocol::{
    Attachment, AttachmentKind, Choice, Event, Intent, Intents, Review, Stage, Step, StepState,
    Waiting, Why, WhyKind,
};
use scene::{Scene, answer, clock, end, session, start, user};
use serde_json::{Value, json};

const MINUTE: u64 = 60_000;

fn why(kind: WhyKind, text: &str, minutes: u64) -> Why {
    Why {
        kind,
        text: text.into(),
        at: clock() - minutes * MINUTE,
        ..Why::default()
    }
}

/// What the agent of the session `shop` laid out, some way on.
fn shop() -> Intents {
    use Stage::*;
    // id, parent, title, what it says, stage
    let all = [
        (
            "setup",
            "shop",
            "Set up the project",
            "Done when: The tests run on every push",
            Done,
        ),
        (
            "pay",
            "shop",
            "Take payments",
            "What: Customers pay by card\nWhy: Nobody can buy anything yet\nDone when: A test card pays, and an order is charged only once\nLeave alone: The cart",
            Working,
        ),
        (
            "list",
            "shop",
            "Show the products",
            "Done when: The shop lists what is in products.json, with its price",
            NeedsYou,
        ),
        (
            "mail",
            "shop",
            "Send receipts by e-mail",
            "Done when: Each order sends one mail with what was paid",
            Open,
        ),
        (
            "terms",
            "shop",
            "Imprint and terms",
            "Done when: Both pages are there and linked on every page",
            Open,
        ),
        ("abroad", "shop", "Ship abroad", "", Open),
        (
            "weight",
            "abroad",
            "A weight for each product",
            "Done when: Each has one",
            Open,
        ),
        ("refunds", "shop", "Refunds", "", Open),
    ];
    let mut intents = vec![Intent {
        id: "shop".into(),
        title: "Open the shop".into(),
        plain: true,
        ..Intent::default()
    }];
    intents.extend(all.map(|(id, parent, title, text, stage)| Intent {
        id: id.into(),
        parent: parent.into(),
        title: title.into(),
        text: text.into(),
        open: match id {
            "abroad" => {
                "Which countries first? The carrier decides how the price is worked out".into()
            }
            "refunds" => "Who may do it, and until when?".into(),
            _ => String::new(),
        },
        draft: matches!(id, "abroad" | "weight" | "refunds"),
        laid: true,
        stage,
        ..Intent::default()
    }));
    let step = |text: &str, state| Step {
        text: text.into(),
        state,
    };
    intents[2].steps = vec![
        step("Read what the bank wants", StepState::Done),
        step("Charge a card", StepState::Doing),
        step("Test paying twice", StepState::Open),
    ];
    intents[3].why = Some(why(WhyKind::Question, "In which order?", 20));
    Intents {
        intents,
        at_once: 2,
        inbox: inbox(),
        ..Intents::default()
    }
}

fn review() -> Attachment {
    Attachment {
        id: 9,
        kind: AttachmentKind::Review,
        name: "Charge a card once".into(),
        target: "/home/me/shop".into(),
        review: Some(Box::new(Review {
            number: 1,
            body: "**What**\n\nA card is charged once for an order.\n\n**Why**\n\nWho pressed twice paid twice.\n\n**Approach**\n\nThe order keeps the charge, and the second press finds it.".into(),
            branch: "charge-once".into(),
            base: "main".into(),
            files: 4,
            add: 61,
            del: 9,
            new: true,
            first: clock(),
            ..Review::default()
        })),
        ..Attachment::default()
    }
}

fn inbox() -> Vec<Waiting> {
    vec![
        Waiting {
            title: "Charge a card once".into(),
            why: why(WhyKind::Review, "", 4),
            session: "pay".into(),
            chat: "Take payments".into(),
            review: Some(review()),
        },
        Waiting {
            title: "In which order?".into(),
            why: Why {
                id: "q1".into(),
                choices: vec![
                    Choice {
                        label: "By name".into(),
                        about: "As in products.json".into(),
                    },
                    Choice {
                        label: "The cheapest first".into(),
                        about: String::new(),
                    },
                ],
                ..why(WhyKind::Question, "In which order?", 20)
            },
            session: "list".into(),
            chat: "Show the products".into(),
            ..Waiting::default()
        },
        Waiting {
            title: "Words for the 2.0 release notes".into(),
            why: why(
                WhyKind::SaysDone,
                "The notes are in `NOTES.md`, one line for each change.",
                61,
            ),
            session: "notes".into(),
            chat: "Release notes".into(),
            ..Waiting::default()
        },
    ]
}

/// The other sessions, among them what the agent of `pay` handed off.
fn others() -> Vec<cheaphand_protocol::SessionEntry> {
    let handed = |id: &str, title: &str, working: bool| {
        let mut s = session(id, "work", title, 9 * MINUTE);
        s.working = working;
        (s.how, s.from) = ("handed".into(), "pay".into());
        s
    };
    let mut coupon = session("coupon", "shop", "Fix the coupon", MINUTE);
    coupon.working = true;
    let mut pay = session("pay", "work", "Take payments", MINUTE);
    pay.about.parent = "shop".into();
    pay.about.attachments = vec![review()];
    vec![
        coupon,
        pay,
        session("shop", "shop", "Open the shop", 2 * MINUTE),
        handed("api", "Read the bank's API", true),
        handed("run", "Run the payment tests", true),
        handed("one", "Find where orders are kept", false),
        handed("two", "Look for other payments", false),
        handed("three", "Compare two banks", false),
        session("build", "shop", "Why the build takes long", 60 * MINUTE),
        session("notes", "blog", "Release notes", 90 * MINUTE),
    ]
}

fn with_shop(theme: &str) -> Scene {
    let mut s = Scene::sized(1280., 800., theme).readied();
    s.set_intents(shop(), others());
    s
}

/// The button for what is new, the inbox, `Run`, and how many at once.
const PLUS: (f32, f32) = (233., 73.);
const INBOX: (f32, f32) = (60., 108.);
const RUN: (f32, f32) = (45., 136.);
const AT_ONCE: (f32, f32) = (90., 136.);

fn click(s: &mut Scene, (x, y): (f32, f32)) {
    s.click(x, y);
}

fn open(s: &mut Scene, title: &str) {
    let at = s.row(title);
    click(s, at);
}

fn last(s: &Scene, method: &str) -> Value {
    s.asked(method).last().cloned().unwrap_or(Value::Null)
}

fn change(s: &Scene, id: &str) -> Value {
    let v = last(s, "intents.change");
    assert_eq!(v["session"], id, "{v}");
    v["change"].clone()
}

#[test]
fn nothing_shows_before_the_first_intent() {
    let mut s = Scene::sized(1280., 800., "light").readied();
    s.check("intents-none");
    // The box finds how to begin, and so does the menu of what is new.
    s.press("ctrl-k");
    s.write("new intent");
    s.press("escape");
    s.right_click(PLUS.0, PLUS.1);
    s.write("new intent");
    s.press("enter");
    assert_eq!(last(&s, "intents.add"), json!({}));
    assert_eq!(last(&s, "session.open")["resume"], "new-0");
    // It is a draft, and says why it can't be ready.
    assert_eq!(s.keys_at(), "Message");
    s.check("intents-new");
}

/// The conversation in which the shop was laid out.
fn laid_out(s: &mut Scene) {
    let list = json!([
        {"title": "Set up the project", "intent": "Done when: The tests run on every push"},
        {"title": "Take payments", "intent": "Done when: A test card pays, and an order is charged only once"},
        {"title": "Show the products", "intent": "Done when: The shop lists what is in products.json, with its price"},
        {"title": "Send receipts by e-mail", "intent": "Done when: Each order sends one mail with what was paid"},
        {"title": "Imprint and terms", "intent": "Done when: Both pages are there and linked on every page"},
        {"title": "Ship abroad", "open": "Which countries first? The carrier decides how the price is worked out"},
        {"title": "Refunds", "open": "Who may do it, and until when?"},
    ]);
    let run = format!("cheaphand intents lay - <<'EOF'\n{list}\nEOF");
    s.on_all(
        "shop",
        [
            scene::ready(),
            user("I want people to be able to buy something. Make a tree of intents to get there."),
            Event::Busy,
            start("1", "bash", &run),
            end("1", true, "Laid out. What came of it is told to you next.\nexit 0", 12),
            answer(
                "Five are clear, so they only wait for you to mark them as ready. Ship abroad and Refunds depend on things that only you know. Open them and we find that out there.",
            ),
            Event::Idle { aborted: false },
        ],
    );
}

#[test]
fn a_goal_is_laid_out_under_its_session() {
    for (theme, name) in [("light", "intents-tree"), ("dark", "intents-tree-dark")] {
        let mut s = with_shop(theme);
        open(&mut s, "Open the shop");
        laid_out(&mut s);
        s.check(name);
        if theme == "dark" {
            continue;
        }
        // Those that are through with what they were handed stand in one line.
        assert!(!s.has_row("Compare two banks"));
        let (x, y) = s.row("Run the payment tests");
        s.click(x, y + 28.);
        assert!(s.has_row("Compare two banks"));
        s.check("intents-through");
        s.send(cheaphand_desktop::desk::Action::Intents(
            cheaphand_desktop::intents::Deed::Ask(cheaphand_view::intents::IntentAsk::Undo {
                session: "shop".into(),
            }),
        ));
        assert_eq!(last(&s, "intents.undo"), json!({"session": "shop"}));
    }
}

#[test]
fn agents_begin_and_how_many_at_once_is_changed_there() {
    let mut s = with_shop("light");
    click(&mut s, AT_ONCE);
    s.check("intents-at-once");
    s.click(216., 192.);
    assert_eq!(last(&s, "intents.run"), json!({"at_once": 3}));
    s.click(172., 192.);
    assert_eq!(last(&s, "intents.run"), json!({"at_once": 2}));
    click(&mut s, AT_ONCE);
    click(&mut s, RUN);
    assert_eq!(last(&s, "intents.run")["on"], true);
    s.check("intents-runs");
}

#[test]
fn an_intent_goes_by_keys() {
    let mut s = with_shop("light");
    open(&mut s, "Send receipts by e-mail");
    s.press("ctrl-0 alt-up");
    let to = json!({"do": "move", "parent": "shop", "before": "list"});
    assert_eq!(change(&s, "mail"), to);
    s.press("alt-right");
    let to = json!({"do": "move", "parent": "pay", "before": ""});
    assert_eq!(change(&s, "mail"), to);
    s.press("alt-left");
    let to = json!({"do": "move", "parent": "shop", "before": "list"});
    assert_eq!(change(&s, "mail"), to);
    s.press("d");
    assert_eq!(change(&s, "mail"), json!({"do": "draft"}));
    s.press("r");
    assert_eq!(change(&s, "mail")["do"], "ready");
    s.press("space");
    assert!(s.has_palette());
    s.check("intents-menu");
    s.press("escape");
    s.press("ctrl-0 n");
    assert_eq!(last(&s, "intents.add"), json!({"parent": "mail"}));
    assert_eq!(s.keys_at(), "Message");
}

#[test]
fn a_draft_is_found_out_and_filled_in_beside_its_chat() {
    let mut s = with_shop("light");
    open(&mut s, "Ship abroad");
    s.on_all("abroad", [scene::ready()]);
    s.check("intents-draft-empty");
    s.on_all(
        "abroad",
        [
            user("Start with Austria and Switzerland. What does the carrier want from us?"),
            answer("It works the price out from the country and the weight. Products have no weight yet, so each would need one. Should an order without it be refused, or take the highest price?"),
            Event::Idle { aborted: false },
        ],
    );
    s.write("/intent");
    s.press("enter");
    let run = last(&s, "session.run");
    assert_eq!(
        (&run["session"], &run["name"]),
        (&json!("abroad"), &json!("intent"))
    );
    let mut all = shop();
    all.get_mut("abroad").unwrap().text = "What: Orders can go to Austria and Switzerland, with the right price for shipping\nWhy: A third of the visitors come from there, and none can buy\nDone when: An order to Vienna and one to Zurich show their price before paying, and a test checks both\nFound: src/order.rs:31 keeps no country\nProducts have no weight: the highest price holds then\nOpen: Who sends the customs form?".into();
    s.set_intents(all, others());
    s.check("intents-draft");
    // It is ready with one press.
    s.click(1172., 25.);
    assert_eq!(change(&s, "abroad")["do"], "ready");
}

#[test]
fn the_words_of_an_intent_are_changed_where_they_stand() {
    let mut s = with_shop("light");
    open(&mut s, "Refunds");
    // What isn't said yet is written there.
    s.click(1254., 70.);
    assert_eq!(s.keys_at(), "Intent");
    s.write("Done when: Money goes back");
    s.check("intents-edit");
    std::thread::sleep(std::time::Duration::from_millis(450));
    s.calm();
    let to = json!({"do": "text", "text": "Done when: Money goes back"});
    assert_eq!(change(&s, "refunds"), to);
    s.press("escape");
    assert_eq!(s.keys_at(), "Message");
}

#[test]
fn one_that_is_worked_on_shows_its_steps() {
    let mut s = with_shop("light");
    open(&mut s, "Take payments");
    s.on_all(
        "pay",
        [
            scene::ready(),
            user("It is ready. Work on it."),
            Event::Busy,
            start("1", "bash", "cat src/order.rs"),
            end("1", true, "pub struct Order;\nexit 0", 12),
            answer("An order doesn't know yet whether it was paid. I'll have it keep the charge."),
            start("2", "bash", "cargo test"),
        ],
    );
    s.check("intents-works");
    s.write("faster");
    s.press("enter");
    assert_eq!(last(&s, "session.prompt")["session"], "pay");
    s.click(1172., 25.);
    assert_eq!(last(&s, "intents.stop"), json!({"session": "pay"}));
}

#[test]
fn what_waits_is_answered_in_the_inbox() {
    let mut s = with_shop("light");
    click(&mut s, INBOX);
    s.check("inbox");
    s.press("down");
    s.check("inbox-question");
    s.press("2");
    let want = json!({"session": "list", "id": "q1", "text": "The cheapest first"});
    assert_eq!(last(&s, "session.reply"), want);
    // The next one takes its place.
    s.check("inbox-done");
    s.click(700., 767.);
    let want = json!({"session": "notes", "change": {"do": "unread", "on": false}});
    assert_eq!(last(&s, "about.change"), want);
    s.press("escape");
    assert_eq!(s.keys_at(), "Message");
}

#[test]
fn a_review_is_opened_from_the_inbox_and_judged() {
    let mut s = with_shop("light");
    *s.outside.diff.lock().unwrap() = "diff --git a/src/order.rs b/src/order.rs
--- a/src/order.rs
+++ b/src/order.rs
@@ -41,3 +41,4 @@
 pub fn pay(order: &mut Order, card: &Card) -> Result<Charge> {
-    let charge = bank.charge(card, order.total())?;
+    if let Some(had) = &order.charge { return Ok(had.clone()); }
+    let charge = bank.charge(card, order.total())?;
     Ok(charge)
"
    .into();
    click(&mut s, INBOX);
    s.click(730., 767.);
    assert_eq!(last(&s, "review.read"), json!({"session": "pay", "id": 9}));
    s.frames();
    s.check("inbox-review");
    s.click(1210., 25.);
    assert_eq!(change(&s, "pay"), json!({"do": "agree"}));
    assert!(!s.has_page());
}

#[test]
fn a_narrow_window_shows_one_at_a_time() {
    let mut s = with_shop("light");
    open(&mut s, "Ship abroad");
    s.on_all("abroad", [scene::ready()]);
    s.resize(560., 760.);
    s.check("intents-narrow");
    s.press("ctrl-shift-i");
    s.check("intents-narrow-open");
    s.press("escape");
    s.send(cheaphand_desktop::desk::Action::Intents(
        cheaphand_desktop::intents::Deed::Inbox,
    ));
    s.check("inbox-narrow");
    s.click(300., 170.);
    s.check("inbox-narrow-open");
    // Escape goes back to the list first.
    s.press("escape");
    s.write("x");
    assert_eq!(s.drafts().0, "");
    s.press("escape");
    assert_eq!(s.keys_at(), "Message");
}

#[test]
fn long_titles_give_way() {
    let mut s = Scene::sized(1000., 700., "dark").readied();
    let mut all = shop();
    let long = "Let customers who come back from the newsletter use one code for everything in their cart, whatever it costs";
    all.intents[2].title = long.into();
    all.intents[6].title = long.into();
    all.inbox[1].title = long.into();
    s.set_intents(all, others());
    let at = s.row(long);
    click(&mut s, at);
    s.check("intents-long");
}
