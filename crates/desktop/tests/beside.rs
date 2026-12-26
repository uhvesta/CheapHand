//! What stands beside the conversation: an intent that is worked out, a sub-agent's own
//! conversation; and the lines over it.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::beside::What;
use cheaphand_desktop::desk::{Action, Do};
use cheaphand_protocol::{
    Event, Happened, IntentState, IntentTo, ModelInfo, PullOf, SessionEntry, Tally, TaskInfo,
};
use scene::{HOUR, S, Scene, answer, end, permission, session, start, usage, user};

/// One with all its lines.
const SPEC: &str = "What: A card is charged once for an order, unless an admin asks for more
Why: Three customers paid twice last week, after the bank was slow to answer
Done when: A test cuts the answer off, and the card is charged once
Leave alone: The refund flow
Found:
- src/pay/charge.rs:41 charges again after ten seconds
- src/admin/orders.rs:88 is the button that does it on purpose
Open: Whether the button should ask first";
const INTENT: &str = "What: A card can be charged twice only on purpose
Why: Three customers paid twice last week after a slow answer
Done when: The same order never charges again by itself, and a test shows it
Leave alone: The refund flow, and how invoices look";

/// The first chat beside the session.
const SIDE: &str = "s2";

fn intent(text: &str, state: IntentState, draft: &str) -> Event {
    Event::Intent {
        text: text.into(),
        state,
        draft: draft.into(),
    }
}

fn scene(title: &str) -> Scene {
    let mut s = Scene::sized(1280., 800., "light").readied();
    let mut here = session(S, "work", title, 0);
    here.about.parent = "ship".into();
    here.open = true;
    let mut page = session("page", "work", "Checkout page", HOUR);
    page.about.parent = "ship".into();
    s.set_sessions(vec![
        session("ship", "work", "Ship the new checkout", HOUR / 2),
        here,
        page,
        session("blog", "work", "Release notes", 9 * HOUR),
    ]);
    s.on(Event::Title { text: title.into() });
    s
}

fn at_work(s: &mut Scene) {
    s.all([
        user("Look at how the payment API charges a card, and what happens when the answer is slow."),
        Event::Busy,
        start("1", "read", "src/payment.rs"),
        end("1", true, "pub fn charge() {}\n", 2),
        start("2", "bash", "rg -n 'charge\\(' src tests"),
        end("2", true, "src/cart.rs:88\nsrc/admin.rs:41\nexit 0", 11),
        answer("`charge` sends the card again when no answer came within ten seconds. Nothing tells the bank that it is the same order."),
        Event::Idle { aborted: false },
        usage(21_400),
    ]);
}

#[test]
fn an_intent() {
    let mut s = scene("Rework the payment API");
    at_work(&mut s);
    s.send(Action::Beside(Some(What::Intent)));
    let open = s.asked("session.open").pop().unwrap();
    assert_eq!(
        (&open["beside"], &open["side"]),
        (&S.into(), &"intent".into())
    );
    s.on_all(
        SIDE,
        [
            user("People got charged twice. I want that to be impossible unless somebody means it."),
            answer("So a retry must not charge again, but an admin may still do it by hand. Should refunds change too?"),
            user("No, leave refunds and the invoices as they are."),
            answer("Then this is it. Change what doesn't fit, or tell me."),
        ],
    );
    s.on(intent("", IntentState::None, INTENT));
    s.check("intent-split");

    // Closed before it is pinned, it leaves a way back.
    s.send(Action::Beside(None));
    s.check("intent-draft");
    s.click(600., 67.);
    s.check("intent-split");

    s.send(Action::PinIntent);
    let told = s.asked("session.intent").pop().unwrap();
    assert_eq!(
        (&told["to"], &told["text"]),
        (&"pin".into(), &INTENT.into())
    );
    s.on(intent(INTENT, IntentState::Pinned, ""));
    s.check("intent-line");
    s.click(600., 67.);
    s.check("intent-pinned");
    // Edit goes on in the same chat.
    s.click(300., 219.);
    s.check("intent-edit");
    s.send(Action::Beside(None));
    s.send(Action::Intent(IntentTo::Unpin));
    s.on(intent(INTENT, IntentState::Held, ""));
    s.send(Action::ShowIntent);
    s.check("intent-unpinned");
    s.write("/intent clear");
    s.press("enter");
    assert_eq!(s.asked("session.intent").pop().unwrap()["to"], "clear");
    s.on(intent(INTENT, IntentState::Cleared, ""));
    s.check("intent-cleared");
}

/// What is written by hand isn't lost to an answer, nor when the pane is closed.
#[test]
fn an_intent_written_by_hand() {
    let mut s = scene("Rework the payment API");
    s.send(Action::Beside(Some(What::Intent)));
    let mine = |text: &str| Action::Intend {
        text: text.into(),
        typed: true,
    };
    let sent = |s: &Scene| s.asked("session.intent");
    s.send(mine("What: mine"));
    s.on(intent("", IntentState::None, "What: the model's"));
    assert_eq!(s.intent(), "What: mine");
    assert!(sent(&s).is_empty());
    // The chat goes on from it.
    s.write("Look at it");
    s.press("enter");
    let told = sent(&s).pop().unwrap();
    assert_eq!(
        (&told["to"], &told["text"]),
        (&"draft".into(), &"What: mine".into())
    );
    s.on(intent("", IntentState::None, "What: mine"));
    s.on(intent("", IntentState::None, "What: both"));
    assert_eq!(s.intent(), "What: both");
    s.send(mine("What: both, and more"));
    s.send(Action::Beside(None));
    assert_eq!(sent(&s).pop().unwrap()["text"], "What: both, and more");
    // Nothing can't be pinned.
    s.send(Action::Beside(Some(What::Intent)));
    s.send(mine("  "));
    let n = sent(&s).len();
    s.send(Action::PinIntent);
    assert_eq!(sent(&s).len(), n);
}

#[test]
fn a_side_chat() {
    let mut s = scene("Rework the payment API");
    at_work(&mut s);
    s.write("/btw How do other shops tell orders apart when they charge a card?");
    s.press("enter");
    let open = s.asked("session.open").pop().unwrap();
    assert_eq!(
        (&open["beside"], &open["side"]),
        (&S.into(), &"side".into())
    );
    s.on_all(SIDE, [scene::ready()]);
    let said = s.asked("session.prompt").pop().unwrap();
    assert_eq!(said["session"], SIDE);
    s.on_all(
        SIDE,
        [
            user("How do other shops tell orders apart when they charge a card?"),
            Event::Busy,
            answer("They send a key with each charge, made from the order. The bank answers a second charge with the same key with what came of the first, so a retry is safe."),
            user("What would that look like here?"),
            answer("`charge` would take the order's id as the key, and `again` in the admin page a new one."),
            Event::Idle { aborted: false },
        ],
    );
    s.check("side");
}

/// Whoever writes while a list of the pane beside is open wants no more of it, in either box.
#[test]
fn writing_leaves_a_list_that_was_open_beside() {
    let mut s = scene("Rework the payment API");
    s.write("/btw");
    s.press("enter");
    s.on_all(SIDE, [scene::ready()]);
    let was = s.asked("session.mode").len();
    for (x, y, to) in [(1000., 739., SIDE), (450., 728., S)] {
        s.send(Action::DoBeside(Do::Slash("allow".into())));
        s.on_all(SIDE, [Event::Rules { list: Vec::new() }]);
        s.press("down");
        s.click(x, y);
        s.write("go on");
        s.press("enter");
        let said = s.asked("session.prompt").pop().unwrap();
        assert_eq!(
            (&said["session"], &said["text"]),
            (&to.into(), &"go on".into())
        );
    }
    assert_eq!(s.asked("session.mode").len(), was, "nothing is picked");
}

fn chat(id: &str, title: &str, ago: u64) -> SessionEntry {
    let mut c = session(id, "work", title, ago);
    c.how = "side".into();
    c.model = "quick".into();
    c
}

/// Each side chat stays, and is found again from the one that is open.
#[test]
fn earlier_side_chats() {
    let mut s = scene("Rework the payment API");
    at_work(&mut s);
    s.write("half a thought");
    s.send(Action::Beside(Some(What::Side)));
    s.on_all(
        SIDE,
        [
            scene::ready(),
            user("How do other shops tell orders apart?"),
            answer("They send a key with each charge."),
            Event::Idle { aborted: false },
        ],
    );
    s.set_chats(vec![
        chat(SIDE, "How do other shops tell orders apart?", 1_000),
        chat(
            "old",
            "What does a time-out of the bank look like?",
            26 * HOUR,
        ),
    ]);
    // Another one. What is typed there is there alone, the list of commands too.
    s.write("/cl");
    s.check("side-commands");
    s.press("enter");
    let open = s.asked("session.open").pop().unwrap();
    assert_eq!(
        (&open["beside"], &open["anew"]),
        (&S.into(), &true.into()),
        "{open}"
    );
    s.happened("s3", scene::ready().into());
    s.write("/resume");
    s.press("enter");
    s.check("side-earlier");
    // The keys are the list's, and not the session's.
    s.press("down enter");
    let open = s.asked("session.open").pop().unwrap();
    assert_eq!(
        (&open["resume"], &open["beside"]),
        (&"old".into(), &S.into())
    );
    s.on_all(
        "old",
        [
            scene::ready(),
            user("What does a time-out of the bank look like?"),
            answer("As a status of 504, and sometimes as no answer at all."),
            Event::Idle { aborted: false },
        ],
    );
    s.write("and then?");
    s.check("side-again");
    s.press("enter");
    assert_eq!(s.asked("session.prompt").pop().unwrap()["session"], "old");
    // It is summarized by itself, with what to keep.
    s.write("/compact keep the numbers");
    s.press("enter");
    let compact = s.asked("session.compact").pop().unwrap();
    assert_eq!(compact["session"], "old");
    assert!(compact.to_string().contains("keep the numbers"));
    s.happened("old", Event::Compacting.into());
    s.wait(2_000);
    s.check("side-compacting");
    // What was begun in the session's own box is still there.
    assert_eq!(s.drafts(), ("half a thought".into(), String::new()));
    assert_eq!(s.left().message(S), "half a thought");
}

/// A model that is picked in a side chat is that chat's.
#[test]
fn a_side_chat_has_its_own_model() {
    let mut s = scene("Rework the payment API");
    at_work(&mut s);
    s.send(Action::Beside(Some(What::Side)));
    s.happened(SIDE, scene::ready().into());
    s.write("/model");
    s.press("enter");
    let one = |id: &str, name: &str| ModelInfo {
        id: id.into(),
        name: name.into(),
        context: 400_000,
        long: 1_000_000,
        efforts: vec!["low".into(), "high".into()],
        effort: "low".into(),
        ..ModelInfo::default()
    };
    let list = vec![one("deep", "Deep"), one("quick", "Quick")];
    let failed = String::new();
    s.happened(
        SIDE,
        Event::Models {
            list,
            failed,
            more: false,
        }
        .into(),
    );
    s.press("down right tab");
    s.check("side-model");
    s.press("enter");
    let set = s.asked("session.model").pop().unwrap();
    assert_eq!(
        (&set["session"], &set["id"]),
        (&SIDE.into(), &"quick:long".into())
    );
    s.happened(
        SIDE,
        Event::ModelChanged {
            id: "quick:long".into(),
            effort: "high".into(),
            waited: false,
        }
        .into(),
    );
    assert!(
        s.asked("settings.set").is_empty(),
        "new ones have a setting"
    );
    // One that is refused leaves the chat as it was, and says so in it.
    let refused =
        Event::error("There is no model nope for your account. This session stays with quick.");
    s.happened(SIDE, refused.into());
    s.check("side-model-picked");
}

#[test]
fn sub_agents() {
    let mut s = scene("Rework the payment API");
    s.all([
        user("Rework the payment API so that a card can be charged twice only on purpose."),
        Event::Busy,
        answer("Three things to look up first."),
        start("a", "agent", "Find every place that charges a card"),
        start("b", "agent", "Read how the bank tells orders apart"),
        start("c", "agent", "Check whether a retry is ever wanted"),
    ]);
    for e in [
        user("Find every place that charges a card"),
        Event::Thinking {
            text: "The name of the function is the best place to start.".into(),
        },
        start("a1", "bash", "rg -n 'charge\\(' src tests"),
        end(
            "a1",
            true,
            "src/cart.rs:88\nsrc/admin.rs:41\ntests/pay.rs:12\nexit 0",
            11,
        ),
        answer(
            "Two callers and a test. The admin page may do it on purpose, so somebody reads that one.",
        ),
        start("a2", "agent", "Read what the admin page charges for"),
        start("a3", "bash", "cargo test -q pay 2>&1 | tail -20"),
    ] {
        s.by("a", e);
    }
    for e in [
        user("Read what the admin page charges for"),
        start("n1", "read", "src/admin.rs"),
        end("n1", true, "fn again() {}\n", 2),
        answer("`again` charges a second time, and only an admin can press it. It is on purpose."),
        Event::Idle { aborted: false },
    ] {
        s.by("a2", e);
    }
    s.by("a", end("a2", true, "It is on purpose.", 6_000));
    for e in [
        user("Read how the bank tells orders apart"),
        start(
            "b1",
            "bash",
            "curl -s https://bank.example/docs/charges | head -80",
        ),
        permission(
            "b1",
            "curl -s https://bank.example/docs/charges | head -80",
            &["bash(curl:*)"],
        ),
    ] {
        s.by("b", e);
    }
    for e in [
        user("Check whether a retry is ever wanted"),
        start("c1", "bash", "rg -n retry src"),
        end("c1", true, "src/payment.rs:52\nexit 0", 9),
        answer("Only after a time-out, and then for the same order."),
        Event::Idle { aborted: false },
    ] {
        s.by("c", e);
    }
    s.on(end(
        "c",
        true,
        "Only after a time-out, and then for the same order.",
        5_000,
    ));
    s.wait(8_000);
    s.check("agents-line");
    s.point(420., 182.);
    s.check("agents-point");
    s.click(420., 182.);
    s.check("agents-open");
    // The one that waits for a word, and it can have it here.
    s.press("ctrl-]");
    s.check("agents-asks");
    // What is said, stopped and answered here goes through the session that it works for.
    s.wait(1_000);
    s.write("Take the page of last year too");
    s.press("enter");
    s.send(Action::DoBeside(Do::Stop));
    let said = s.asked("session.say");
    assert_eq!(said.len(), 0, "words while it asks are the answer");
    assert_eq!(s.asked("session.halt")[0]["agent"], "b");
    let answers = s.asked("session.answer");
    assert_eq!((answers.len(), &answers[0]["session"]), (1, &S.into()));
    s.press("ctrl-]");
    s.check("agents-done");
    s.write("And after a refusal?");
    s.press("enter");
    let said = &s.asked("session.say")[0];
    assert_eq!((&said["agent"], &said["session"]), (&"c".into(), &S.into()));
    s.press("ctrl-shift-a");
    s.check("agents-all");
    s.press("down enter");
    s.check("agents-inner");
    s.press("escape");
    s.press("escape");
    s.check("agents-line");
}

/// What is at work is listed with a button and a key that stop one, and stays as it is meanwhile.
#[test]
fn all_that_is_at_work() {
    let mut s = scene("Try the shop out");
    let about = |call: &str, title: &str, name: &str| Event::Agent {
        call: call.into(),
        title: title.into(),
        name: name.into(),
        model: "quick".into(),
        used: Tally {
            requests: 1,
            nano: 400_000_000,
            ..Tally::default()
        },
    };
    s.all([
        user("Try the shop out, with two agents."),
        Event::Busy,
        start("dev", "bash", "npm run dev"),
        Event::Tasks {
            list: vec![TaskInfo {
                id: "task-1".into(),
                call: "dev".into(),
                command: "npm run dev".into(),
                status: "running".into(),
                log: "/tmp/1.log".into(),
                ..TaskInfo::default()
            }],
        },
        end("dev", true, "running in the background as task-1", 5),
        start(
            "a",
            "agent",
            "Buy three things with a coupon\nand say what it cost",
        ),
        about("a", "Buy with a coupon", "tester"),
        start("b", "agent", "Read src/cart.rs and say what is odd"),
        about("b", "Read the cart's code", ""),
    ]);
    s.by("a", user("Buy three things with a coupon"));
    s.by("a", start("a1", "bash", "sh test.sh"));
    s.wait(22_000);
    s.write("/tasks");
    s.press("enter");
    s.press("down");
    s.check("tasks");
    s.press("x");
    assert_eq!(s.asked("session.halt")[0]["agent"], "b");
    s.on(end("b", false, "stopped by the user", 22_000));
    s.check("tasks-stopped");
    s.press("up enter");
    s.check("tasks-open");
}

#[test]
fn a_pull_request() {
    let mut s = scene("Take the coupon off once");
    let pull = PullOf {
        name: "acme/shop#142".into(),
        title: "Take the coupon off once".into(),
        state: "Open".into(),
        newer: 2,
        ..PullOf::default()
    };
    s.on(Event::Pull { pull });
    s.all([
        user("What does this change, and is it safe to take?"),
        Event::Busy,
        start("1", "bash", "gh pr view 142 --comments"),
        end("1", true, "Take the coupon off once\nexit 0", 640),
        start("2", "bash", "gh pr diff 142"),
        end("2", true, "diff --git a/src/cart.rs\nexit 0", 510),
        start("3", "read", "src/cart.rs"),
        end("3", true, "pub fn total() {}\n", 2),
        start("4", "bash", "cargo test -q cart 2>&1 | tail -20"),
        end("4", true, "test result: ok. 12 passed; 0 failed\nexit 0", 3900),
        answer("It takes the coupon off once instead of twice, in `src/cart.rs`. I'd take it, with one question for the author:\n\n- A coupon worth more than the cart now makes the total **0**. The invoice still prints the old difference, which `src/invoice.rs` works out by itself.\n\nThe tests pass here. The checks on GitHub are green too, for the commit that is checked out."),
        Event::Idle { aborted: false },
        user("Write that question down for me, don't post it."),
        answer("> `total` stops at 0 now, but `invoice.rs` subtracts the coupon on its own. Should it call `total` instead?"),
        usage(16_900),
    ]);
    s.check("pull-session");
}

/// The sub-agents of a chat beside the session open there too, and lead back to it.
#[test]
fn a_sub_agent_of_a_side_chat() {
    let mut s = scene("Rework the payment API");
    at_work(&mut s);
    s.write("/side");
    s.press("enter");
    let task = "Find every place that charges a card";
    s.on_all(
        SIDE,
        [
            scene::ready(),
            user("Who else charges?"),
            Event::Busy,
            start("a", "agent", task),
        ],
    );
    let by = |event| Happened {
        agent: Some("a".into()),
        event,
    };
    s.happened(SIDE, by(user(task)));
    s.happened(SIDE, by(answer("Two callers and a test.")));
    s.click(1000., 170.);
    s.check("side-agent");
    s.write("And the tests?");
    s.press("enter");
    let said = &s.asked("session.say")[0];
    assert_eq!(
        (&said["agent"], &said["session"]),
        (&"a".into(), &SIDE.into())
    );
    s.press("escape");
    s.write("Good");
    s.press("enter");
    assert_eq!(s.asked("session.prompt").pop().unwrap()["session"], SIDE);
}

/// What was said last stays in view, however much of a draft comes with it.
#[test]
fn a_draft_leaves_the_conversation_in_view() {
    let mut s = Scene::sized(1100., 700., "dark").readied();
    s.send(Action::Beside(Some(What::Intent)));
    s.on_all(
        SIDE,
        [
            scene::ready(),
            user("let's work on understanding our problem."),
            Event::Busy,
        ],
    );
    let said = "The checkout charges a card again when no answer came within ten seconds, and nothing tells the bank that it is the same order. An admin has a button that does it on purpose.";
    s.on_all(
        SIDE,
        [
            answer(said),
            Event::Idle { aborted: false },
            user("/intent"),
            Event::Busy,
        ],
    );
    let said = "Whether the admin's button should ask first is still open.";
    let whole = format!("{said}\n\n```intent\n{SPEC}\n```");
    for w in whole.split_inclusive(' ') {
        s.on_all(SIDE, [Event::Delta { text: w.into() }]);
    }
    s.check("intent-asks-live");
    s.on(intent("", IntentState::None, SPEC));
    s.on_all(SIDE, [answer(&whole), Event::Idle { aborted: false }]);
    s.check("intent-asks");
}

/// While there is no draft, the room is for the conversation, and one can still be written by hand.
#[test]
fn an_intent_that_nobody_wrote_yet() {
    let mut s = Scene::sized(1100., 700., "dark").readied();
    s.send(Action::Beside(Some(What::Intent)));
    s.on_all(
        SIDE,
        [
            scene::ready(),
            user("let's work on understanding our problem."),
            Event::Busy,
            answer("Sure. What goes wrong, or what is missing?"),
            Event::Idle { aborted: false },
        ],
    );
    s.check("intent-none");
    // The chat makes one only when its owner says so.
    s.press("shift-tab");
    s.press("shift-tab");
    s.press("enter");
    let run = s.asked("session.run").pop().unwrap();
    assert_eq!(
        (&run["session"], &run["name"], &run["args"]),
        (&SIDE.into(), &"intent".into(), &"".into())
    );
    s.send(Action::WriteIntent);
    s.check("intent-by-hand");
}
