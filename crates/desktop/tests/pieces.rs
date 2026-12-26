//! review-base's own pieces on the page with a diff: a comment is written on a line, sent, and
//! answered in its thread.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::desk::Action;
use cheaphand_protocol::{Event, Said, Spot, Stands, Thread, note_message};
use scene::{Scene, answer, file, user, wide};

const PULL: &str = include_str!("pull.diff");

/// A session that changed two files, in view.
fn changed(mut s: Scene) -> Scene {
    s.send(Action::Go {
        session: "api".into(),
        cwd: "/home/me/work".into(),
    });
    s.on_all(
        "api",
        [
            scene::ready(),
            user("The coupon is taken off twice. Fix it."),
            Event::Busy,
            answer("The coupon now comes off **once**. All tests pass."),
            Event::Changed {
                turn: "t".into(),
                files: vec![
                    file("src/cart.rs", "modified", 4, 3),
                    file("tests/cart.rs", "modified", 9, 0),
                ],
            },
            Event::Idle { aborted: false },
            Event::Diff {
                turn: "t".into(),
                since: false,
                text: PULL.into(),
            },
        ],
    );
    s
}

fn press(s: &mut Scene, id: &str) {
    let (x, y) = s.middle_of(id);
    s.click(x, y);
    s.calm();
}

/// Begins a comment as a person does: points at the line, and presses the + that shows.
fn comment(s: &mut Scene, file: &str, line: u32) {
    let (x, y) = s.middle_of(&format!("line-{file}-head-{line}"));
    s.point(x, y);
    s.calm();
    s.image();
    press(s, &format!("add-comment-{file}-head-{line}"));
}

#[test]
fn a_comment_is_answered_in_its_thread() {
    let mut s = changed(wide());
    s.check("pieces-1-conversation");
    let key = s.last_changed();
    s.send(Action::Changes(key));
    s.calm();
    s.check("pieces-2-open");

    comment(&mut s, "src/cart.rs", 8);
    s.write("Say why it is only taken off here, not that it is.");
    s.calm();
    s.check("pieces-3-writing");
    press(&mut s, "composer-send");
    assert_eq!(s.notes(), [(1, Stands::Unsent)]);

    s.scroll(-12.);
    comment(&mut s, "tests/cart.rs", 13);
    s.write("Also test a coupon of 0?");
    s.press("ctrl-enter");
    s.calm();
    s.check("pieces-4-unsent");

    s.send(Action::SendNotes);
    s.calm();
    assert_eq!(s.notes(), [(1, Stands::Sent), (2, Stands::Sent)]);
    assert_eq!(s.asked("notes.send").len(), 1);
    let added = s.asked("notes.change");
    let code = added[0]["change"]["code"].as_str().unwrap();
    assert!(code.contains("// Taken off here"), "{code}");
    s.answered(
        1,
        Stands::Answered,
        "Done: it now says that the invoice takes off nothing itself.",
        Some(8),
    );
    s.calm();
    s.check("pieces-5-answered");

    // An answer in the thread goes off by itself.
    press(&mut s, "reply-button-1");
    s.write("Good. Shorter, please.");
    s.calm();
    s.press("ctrl-enter");
    s.calm();
    assert_eq!(s.asked("notes.send")[1]["only"], 1);
    assert_eq!(s.notes()[0], (1, Stands::Sent));
    s.check("pieces-6-replied");

    // Escape is ours once nothing in the pieces is open.
    comment(&mut s, "src/cart.rs", 9);
    s.press("escape");
    s.calm();
    assert!(s.has_page());
    s.press("escape");
    s.calm();
    assert!(!s.has_page());
    s.check("pieces-7-back");
}

#[test]
fn the_pieces_in_the_dark() {
    let mut s = changed(Scene::sized(1280., 800., "dark").readied());
    let key = s.last_changed();
    s.send(Action::Changes(key));
    s.calm();
    comment(&mut s, "src/cart.rs", 8);
    s.write("Why here?");
    press(&mut s, "composer-send");
    s.check("pieces-dark");
}

/// What the agent said to the comment `id`, as the server tells it.
trait Answers {
    fn answered(&mut self, id: u64, stands: Stands, text: &str, changed: Option<u32>);
}

impl Answers for Scene {
    fn answered(&mut self, id: u64, stands: Stands, text: &str, changed: Option<u32>) {
        let mut all = self.outside.notes.lock().unwrap();
        let t = all.iter_mut().find(|t| t.id == id).unwrap();
        t.stands = stands;
        if !text.is_empty() {
            let file = t.at.file.clone();
            t.said.push(Said {
                agent: true,
                by: t.with.clone(),
                text: text.into(),
                changed: changed.map(|line| Spot {
                    file,
                    line,
                    ..Spot::default()
                }),
                ..Said::default()
            });
        }
        let threads = all.clone();
        drop(all);
        self.on_all("api", [Event::Notes { threads }]);
    }
}

#[test]
fn a_comment_that_cant_be_kept_is_not_lost() {
    let mut s = changed(wide());
    let key = s.last_changed();
    s.send(Action::Changes(key));
    s.calm();
    "The disk is full.".clone_into(&mut s.outside.refuses.lock().unwrap());
    comment(&mut s, "src/cart.rs", 8);
    s.write("Why here?");
    s.calm();
    press(&mut s, "composer-send");
    s.check("pieces-refused");
    assert!(s.notes().is_empty());
    s.outside.refuses.lock().unwrap().clear();
    press(&mut s, "composer-send");
    assert_eq!(s.notes(), [(1, Stands::Unsent)]);
    "The session isn't open.".clone_into(&mut s.outside.refuses.lock().unwrap());
    s.send(Action::SendNotes);
    s.calm();
    assert_eq!(s.notes(), [(1, Stands::Unsent)]);
    s.check("pieces-unsent-why");
}

#[test]
fn all_changes_of_a_checkout_stay_in_step() {
    let mut s = changed(wide());
    *s.outside.checkouts.lock().unwrap() = vec!["/home/me/work".into(), "/home/me/work/b".into()];
    s.write("/diff");
    s.press("enter");
    s.check("pieces-checkouts");
    PULL.clone_into(&mut s.outside.diff.lock().unwrap());
    s.press("enter");
    s.calm();
    s.check("pieces-checkout");
    comment(&mut s, "src/cart.rs", 8);
    s.write("Why here?");
    s.calm();
    press(&mut s, "composer-send");
    assert_eq!(s.notes(), [(1, Stands::Unsent)]);
    s.outside.diff.lock().unwrap().clear();
    s.on_all(
        "api",
        [
            user("Undo it."),
            Event::Busy,
            answer("Undone."),
            Event::Idle { aborted: false },
        ],
    );
    s.calm();
    assert_eq!(s.asked("review.diff").len(), 2);
    s.check("pieces-checkout-clean");
}

/// How long a diff of 20,000 lines takes to open and to scroll. For a person to run, with
/// `--release -- --ignored --nocapture`.
#[test]
#[ignore = "it measures"]
fn a_large_diff() {
    use std::fmt::Write as _;
    use std::time::Instant;
    let mut text = String::new();
    for f in 0..20 {
        let _ = write!(
            text,
            "diff --git a/src/f{f}.rs b/src/f{f}.rs\n--- a/src/f{f}.rs\n+++ b/src/f{f}.rs\n@@ -1,500 +1,750 @@\n"
        );
        for i in 0..250 {
            let _ = write!(
                text,
                "     let kept_{i} = total(&[{i}, 2]);\n-    let was_{i} = old({i});\n+    let is_{i} = new({i}, \"text\");\n+    check(is_{i});\n"
            );
        }
    }
    let mut s = changed(wide());
    *s.outside.checkouts.lock().unwrap() = vec!["/home/me/work".into()];
    *s.outside.diff.lock().unwrap() = text;
    let t = Instant::now();
    s.send(Action::AllChanges);
    s.calm();
    println!("opens in {:?}", t.elapsed());
    let mut worst = std::time::Duration::ZERO;
    let all = Instant::now();
    for _ in 0..60 {
        let t = Instant::now();
        s.scroll(-40.);
        worst = worst.max(t.elapsed());
    }
    println!(
        "60 pages of scrolling in {:?}, the slowest {worst:?}",
        all.elapsed()
    );
    s.image().save("/tmp/large.png").unwrap();
    let t = Instant::now();
    s.on_all("api", [Event::Notes { threads: vec![] }]);
    s.calm();
    println!("a change of the comments takes {:?}", t.elapsed());
}

/// What answers a comment is read beside the changes, and nothing else that is said meanwhile.
#[test]
fn answers_beside_the_changes_are_read() {
    let mut s = changed(wide());
    s.image();
    s.settle();
    let looks = |s: &Scene| s.asked("session.look").last().unwrap()["on"].clone();
    assert_eq!(looks(&s), true);
    let key = s.last_changed();
    s.send(Action::Changes(key));
    s.settle();
    assert_eq!(looks(&s), false);
    let t = Thread {
        id: 1,
        ..Thread::default()
    };
    s.on_all("api", [user(&note_message(&[&t]))]);
    s.settle();
    assert_eq!(looks(&s), true);
    s.on_all("api", [user("And now the invoice")]);
    s.settle();
    assert_eq!(looks(&s), false);
}

#[test]
fn a_question_is_answered_without_the_agent() {
    let mut s = changed(wide());
    let key = s.last_changed();
    s.send(Action::Changes(key));
    s.calm();
    comment(&mut s, "src/cart.rs", 8);
    s.write("@ask Why is it only taken off here?");
    s.calm();
    press(&mut s, "composer-send");
    // It is on its way, and no Send waits for it.
    assert_eq!(s.notes(), [(1, Stands::Sent)]);
    s.check("ask-1-asked");
    s.answered(
        1,
        Stands::Answered,
        "Because `invoice()` gets the total from here, so the coupon is off by then (`src/invoice.rs:21`). I ran `cargo test cart` in a copy with both, and the coupon came off twice.",
        None,
    );
    s.calm();
    s.check("ask-2-answered");
    // In the message box another name opens a chat beside the session.
    s.press("escape");
    s.calm();
    s.write("@side Who else calls total()?");
    s.press("enter");
    s.calm();
    let open = s.asked("session.open");
    let open = open.last().unwrap();
    assert_eq!(
        (&open["side"], &open["beside"]),
        (&"side".into(), &"api".into())
    );
}
