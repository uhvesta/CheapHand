//! What stands beside the conversation: an intent that is worked out, a sub-agent's own
//! conversation; and the lines over it.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::beside::{Pulled, What};
use cheaphand_desktop::desk::Action;
use cheaphand_protocol::Event;
use scene::{HOUR, S, Scene, answer, end, session, start, usage, user};

const INTENT: &str = "What: A card can be charged twice only on purpose
Why: Three customers paid twice last week after a slow answer
Done when: The same order never charges again by itself, and a test shows it
Leave alone: The refund flow, and how invoices look";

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
    let beside = format!("{S}/beside");
    s.on_all(
        &beside,
        [
            user("People got charged twice. I want that to be impossible unless somebody means it."),
            answer("So a retry must not charge again, but an admin may still do it by hand. Should refunds change too?"),
            user("No, leave refunds and the invoices as they are."),
            answer("Then this is it. Change what doesn't fit, or tell me."),
        ],
    );
    s.send(Action::Intend {
        text: INTENT.into(),
        typed: false,
    });
    s.check("intent-split");

    s.send(Action::PinIntent);
    s.check("intent-line");
    s.send(Action::ShowIntent);
    s.check("intent-pinned");
}

#[test]
fn a_sub_agent() {
    let mut s = scene("Rework the payment API");
    s.all([
        user("Rework the payment API so that a card can be charged twice only on purpose."),
        Event::Busy,
        answer("Two things to look up first."),
        start("a", "agent", "Find every place that charges a card"),
        start("b", "agent", "Read how the bank tells orders apart"),
    ]);
    // A click on its line.
    s.click(500., 182.);
    for e in [
        Event::Thinking {
            text: "The name of the function is the best place to start.".into(),
        },
        start("c", "bash", "rg -n 'charge\\(' src tests"),
        end(
            "c",
            true,
            "src/cart.rs:88\nsrc/admin.rs:41\ntests/pay.rs:12\nexit 0",
            11,
        ),
        answer(
            "Two callers and a test. The admin page may do it on purpose, so I'll read that one.",
        ),
        start("d", "read", "src/admin.rs"),
        end("d", true, "fn again() {}\n", 2),
        start("e", "bash", "cargo test -q pay 2>&1 | tail -20"),
    ] {
        s.by("a", e);
    }
    s.wait(8_000);
    s.check("sub-agent");
    s.press("escape");
    s.on(end("a", true, "Two callers and a test.", 9_000));
    s.check("sub-agent-closed");
}

#[test]
fn a_pull_request() {
    let mut s = scene("Take the coupon off once");
    s.send(Action::About(Pulled {
        name: "acme/shop#142".into(),
        title: "Take the coupon off once".into(),
        newer: 2,
    }));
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
