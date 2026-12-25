//! review-base's own pieces on the page with a diff: a comment is written on a line, sent, and
//! answered in its thread.

#![cfg(feature = "review-base")]

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_desktop::desk::Action;
use cheaphand_desktop::notes::{Place, Side, Stands};
use cheaphand_protocol::Event;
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

    comment(&mut s, "tests/cart.rs", 13);
    s.write("Also test a coupon of 0?");
    s.press("ctrl-enter");
    s.calm();
    s.check("pieces-4-unsent");

    s.send(Action::SendNotes);
    s.calm();
    assert_eq!(s.notes(), [(1, Stands::Sent), (2, Stands::Sent)]);
    let sent = s.asked("notes.send");
    let text = sent[0]["text"].as_str().unwrap();
    assert!(
        text.contains("#1 src/cart.rs:8\n> // Taken off here"),
        "{text}"
    );
    s.send(Action::NoteSaid {
        id: 1,
        text: "Done: it now says that the invoice takes off nothing itself.".into(),
        changed: Some(Place {
            file: "src/cart.rs".into(),
            side: Side::New,
            line: 8,
        }),
    });
    s.calm();
    s.check("pieces-5-answered");

    // An answer in the thread goes off by itself.
    press(&mut s, "reply-button-1");
    s.write("Good. Shorter, please.");
    s.calm();
    s.press("ctrl-enter");
    s.calm();
    assert_eq!(s.asked("notes.send").len(), 2);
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
