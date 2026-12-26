//! What was compacted away, and the sessions that were put away.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_protocol::{Event, Tally};
use scene::{answer, end, forest, start, user, wide};

#[test]
fn a_pill() {
    let mut s = wide();
    let title = "Take the coupon off once";
    s.on(Event::Title { text: title.into() });
    s.all([
        Event::Pill {
            id: "a3f9c2".into(),
            label: "Found why the coupon comes off twice, and fixed it".into(),
            before: 48_300,
            after: 420,
            text: "<overview>\nThe coupon came off in `sum` and again in the last line of `total`. The first one is out, and all 12 tests pass.\n</overview>\n\n<next_steps>\n- Still open: the invoice shows the price before the coupon\n- Leave `src/legacy` alone\n</next_steps>\n\n<checkpoint_title>Coupon comes off once</checkpoint_title>".into(),
            n: 1,
            used: Tally {
                requests: 1,
                nano: 1_230_000_000,
                ..Tally::default()
            },
            place: None,
        },
        user("Now fix the invoice too."),
        answer("The invoice adds the cart up by itself. I'll have it call `total`, so there is one place left that knows about coupons."),
        start("9", "bash", "cat src/invoice.rs"),
        end("9", true, "pub fn lines() {}\nexit 0", 11),
        start("10", "bash", "cargo test -q invoice 2>&1 | tail -20"),
        end("10", true, "test result: ok. 7 passed; 0 failed\nexit 0", 3100),
        answer("The invoice shows the price after the coupon now, and its 7 tests pass."),
    ]);
    s.check("pill-closed");
    // The note opens to the summary, and closes again.
    s.click(520., 150.);
    s.check("summary-open");
    s.click(520., 150.);
    // Scrolling up to the line brings what was said before.
    assert!(s.asked("session.read_pill").is_empty());
    s.scroll(1.);
    assert_eq!(s.asked("session.read_pill").len(), 1);
    s.on(Event::PillRead {
        id: "a3f9c2".into(),
        events: vec![
            Event::Pill {
                id: "77b01e".into(),
                label: "Set the project up and looked around".into(),
                before: 21_900,
                after: 60,
                text: String::new(),
                n: 1,
                used: Tally::default(),
                place: None,
            },
            user("The coupon is taken off twice, can you fix that?"),
            answer("I'll look at the code and run its tests first."),
            start("1", "bash", "cat src/cart.rs"),
            end("1", true, "pub fn total() {}\nexit 0", 12),
            start("2", "bash", "cargo test -q cart 2>&1 | tail -20"),
            end("2", false, "test result: FAILED. 11 passed; 1 failed\nexit 101", 4200),
            start("4", "edit", "src/cart.rs"),
            end("4", true, "@@ -1,6 +1,5 @@\n fn\n-    let sum = sum - coupon;\n-    sum - coupon\n+    sum.saturating_sub(coupon)\n }\n", 3),
            answer("It came off in `sum` and again in the last line. All 12 tests pass now."),
        ],
    });
    s.check("pill-read");
    s.scroll(20.);
    s.check("pill-open");
}

#[test]
fn the_archive() {
    use cheaphand_protocol::Standing;
    use scene::{HOUR, session};
    let mut s = wide();
    let mut all = forest();
    for (i, (id, parent, title, host)) in [
        ("o1", "ship", "Try the new payment provider", ""),
        ("o2", "", "Move the shop to the new servers", ""),
        ("o3", "o2", "Copy the pictures over", ""),
        ("o4", "o2", "Switch the domain", ""),
        ("o5", "", "Which chart library?", ""),
        ("o6", "train", "Compare the two compilers", "buildbox"),
        ("o7", "", "Clean up the old branches", ""),
    ]
    .into_iter()
    .enumerate()
    {
        let mut e = session(id, "work", title, 40 * HOUR * (i as u64 + 1));
        e.about.parent = parent.into();
        e.about.standing = Standing::Archived;
        e.host = host.into();
        all.push(e);
    }
    s.set_sessions(all);
    s.send(cheaphand_desktop::desk::Action::Archive);
    s.point(600., 200.);
    s.check("archive");
}
