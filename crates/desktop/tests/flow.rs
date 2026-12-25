//! A day's work in the window, picture by picture.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_protocol::{Event, LinkTo, SessionEntry, Standing};
use scene::{HOUR, NOW, S, Scene, answer, end, file, permission, session, start, usage, user};

const PULL: &str = include_str!("pull.diff");

fn sessions() -> Vec<SessionEntry> {
    let mut all = vec![
        session("r", "shop", "Redesign the checkout", HOUR / 5),
        session("a", "shop", "Round prices to cents", HOUR / 6),
        session("t", "shop", "Fix the tax table", HOUR / 30),
        session("m", "shop", "Order e-mails in German", 26 * HOUR),
        session("b", "shop", "Move the tests to Bazel", 5 * HOUR),
        session("l", "shop", "Why is the build so slow?", 60 * HOUR),
        session("n", "notes", "Search in titles", 50 * HOUR),
        session("x", "notes", "Export to Markdown", 3 * HOUR),
    ];
    for s in &mut all {
        match s.id.as_str() {
            "a" => (s.asks, s.open) = (true, true),
            "t" => (s.working, s.open) = (true, true),
            "x" => (s.asks, s.open) = (true, true),
            "b" => s.failed = true,
            "l" => s.about.standing = Standing::Shelved,
            "m" | "n" => s.about.standing = Standing::Done,
            _ => {}
        }
        if ["a", "t", "m"].contains(&s.id.as_str()) {
            s.about.parent = "r".into();
        }
    }
    all
}

/// Adds the session that the story is about, as the server lists it once it is saved.
fn saved(title: &str) -> Vec<SessionEntry> {
    let mut all = sessions();
    let mut s = session(S, "shop", title, 0);
    s.about.links = vec![LinkTo {
        session: "r".into(),
        label: String::new(),
    }];
    all.insert(0, s);
    all
}

#[test]
fn a_day_of_work() {
    let mut s = Scene::sized(1280., 800., "light").readied();
    *s.outside.diff.lock().unwrap() = PULL.to_owned();
    s.set_sessions(sessions());
    s.check("flow-1-open");

    s.write("The coupon is taken off twice. Fix it, and check who else uses the total.");
    s.check("flow-2-ask");
    s.press("enter");
    s.set_sessions(saved("Coupon is taken off twice"));
    s.all([
        Event::Title {
            text: "Coupon is taken off twice".into(),
        },
        user("The coupon is taken off twice. Fix it, and check who else uses the total."),
        Event::Busy,
        Event::Thinking {
            text: "I have to find where the total is made.".into(),
        },
        answer("I'll look at the code and run its tests first."),
        start("1", "read", "src/cart.rs"),
        end("1", true, "pub fn total() {}\n", 2),
        start("2", "bash", "cat src/coupon.rs tests/cart.rs"),
        end("2", true, "pub struct Coupon;\nexit 0", 12),
        start("3", "bash", "cargo test -q cart 2>&1 | tail -20"),
        end(
            "3",
            false,
            "test result: FAILED. 11 passed; 1 failed\nexit 101",
            4200,
        ),
        answer("The coupon comes off in `sum` and again in the last line. I'll take the first one out."),
        start("4", "edit", "src/cart.rs"),
        end(
            "4",
            true,
            "@@ -1,6 +1,5 @@\n pub fn total() {\n-    let sum = sum - coupon;\n-    sum - coupon\n+    sum.saturating_sub(coupon)\n }\n",
            3,
        ),
        start("5", "bash", "cargo test -q cart 2>&1 | tail -20"),
        usage(14_800),
    ]);
    s.wait(6_000);
    s.check("flow-3-works");

    s.all([
        end(
            "5",
            true,
            "running 12 tests\ntest result: ok. 12 passed; 0 failed\nexit 0",
            3900,
        ),
        start("6", "bash", "git push origin coupon-once"),
        permission("6", "git push origin coupon-once", &["bash(git push:*)"]),
    ]);
    s.check("flow-4-asks");
    s.press("enter");
    s.on(Event::Settled {
        id: "q-6".into(),
        allowed: true,
    });

    s.all([
        end("6", true, "Everything up-to-date\nexit 0", 1800),
        start(
            "7",
            "agent",
            "Find every place that uses the total of the cart",
        ),
    ]);
    s.by("7", start("8", "bash", "rg -n 'total\\(' src"));
    s.by("7", end("8", true, "src/invoice.rs:40\nexit 0", 9));
    s.by("7", start("9", "read", "src/invoice.rs"));
    s.by("7", end("9", true, "fn invoice() {}\n", 2));
    s.by("7", start("10", "bash", "rg -n 'invoice::' src tests"));
    s.wait(3_000);
    s.check("flow-5-sub-agent");

    s.by("7", end("10", true, "src/main.rs:12\nexit 0", 9));
    s.all([
        end(
            "7",
            true,
            "src/invoice.rs, line 40, takes the total as it is.\nagent done, 3 commands",
            9_000,
        ),
        answer(
            "The coupon now comes off **once**, and one that is worth more than the cart makes it 0. All 12 tests pass.\n\n- `src/invoice.rs` is the only other place that uses the total, and it was right already\n- The change is pushed as https://github.com/acme/shop/pull/142",
        ),
        Event::Changed {
            turn: "t".into(),
            files: vec![
                file("src/cart.rs", "modified", 1, 2),
                file("tests/cart.rs", "modified", 9, 0),
            ],
        },
        usage(18_200),
        Event::Idle { aborted: false },
    ]);
    s.check("flow-6-done");

    // The panel: the pull request that came up is one click away, and any link can be pasted.
    s.send_attach("https://github.com/acme/shop/pull/142");
    s.open_attach();
    s.write("https://acme.example.com/tickets/881");
    s.check("flow-7-attach");
    s.press("enter");
    s.open_pull();
    s.check("flow-8-pull");
    s.press("escape");

    // A fork, to try something else from here.
    s.write("/fork");
    s.press("enter");
    let mut all = s.outside.sessions.lock().unwrap().clone();
    let mut fork = session("s9", "shop", "Coupon is taken off twice (fork)", 0);
    (fork.from, fork.how) = (S.into(), "fork".into());
    all.insert(0, fork);
    s.set_sessions(all);
    let (x, y) = s.row("Coupon is taken off twice");
    s.click(x, y + 28.);
    s.happened("s9", scene::ready().into());
    s.happened("s9", usage(18_200).into());
    s.happened(
        "s9",
        user("The coupon is taken off twice. Fix it, and check who else uses the total.").into(),
    );
    s.happened("s9", answer("The coupon now comes off **once**, and one that is worth more than the cart makes it 0. All 12 tests pass.").into());
    s.write("Try it with a Coupon type that knows its own limit");
    s.check("flow-9-fork");

    // Done with it, and on to the next one that waits.
    let _ = NOW;
    s.press("ctrl-a backspace");
    let (x, y) = s.row("Coupon is taken off twice");
    s.click(x, y);
    s.stand(Standing::Done);
    let (x, y) = s.row("Round prices to cents");
    s.click(x, y);
    s.happened("a", scene::ready().into());
    s.happened("a", usage(9_100).into());
    s.happened(
        "a",
        user("Prices show three digits after the point in some places. Round them.").into(),
    );
    s.happened(
        "a",
        answer("There are two ways to round half a cent, and the shop uses both.").into(),
    );
    s.happened(
        "a",
        Event::Question {
            id: "q".into(),
            text: "How should half a cent be rounded?".into(),
            choices: vec![
                cheaphand_protocol::Choice {
                    label: "Up".into(),
                    about: "as the receipts do now".into(),
                },
                cheaphand_protocol::Choice {
                    label: "To the even cent".into(),
                    about: "as the bank does".into(),
                },
            ],
        }
        .into(),
    );
    s.check("flow-10-next");
}
