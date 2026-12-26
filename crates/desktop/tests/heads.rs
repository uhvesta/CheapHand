//! Closing what was opened, from wherever one is in it.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_protocol::Event;
use scene::{Scene, answer, end, start, user};

fn head(s: &mut Scene) -> (Option<u64>, usize) {
    s.frames();
    let shell = s.shell.clone();
    s.cx.update(|cx| shell.read(cx).head_of())
}

fn long() -> String {
    let rows: String = (1..=90)
        .map(|n| format!("+pub fn row_{n}() -> u32 {{ {n} }}\n"))
        .collect();
    format!(
        "diff --git a/src/rows.rs b/src/rows.rs\nnew file mode 100644\n@@ -0,0 +1,90 @@\n{rows}exit 0"
    )
}

/// A session with a long diff in it that a click opened, scrolled into the middle of that.
fn within(s: &mut Scene) {
    s.all([
        user("Write the rows"),
        answer("Here is what changed."),
        start("1", "bash", "git diff"),
        end("1", true, &long(), 9),
        answer("Ninety rows are in."),
        user("Thanks"),
        answer("Any time."),
        Event::Idle { aborted: false },
    ]);
    open(s);
}

fn open(s: &mut Scene) {
    s.scroll(200.);
    s.click(500., 175.);
    assert_eq!(head(s), (None, 1), "it is at its first line");
    s.scroll(-20.);
}

#[test]
fn what_is_open_closes_from_anywhere_in_it() {
    let mut s = Scene::ready();
    within(&mut s);
    let (key, _) = head(&mut s);
    assert!(key.is_some());
    s.check("head");
    // A click on the line folds it, and it is in view then.
    s.click(700., 65.);
    assert_eq!(head(&mut s), (None, 0));
    let top = s.top_of(key.unwrap()).unwrap();
    assert!((50. ..700.).contains(&top), "{top}");
    s.check("head-closed");
    // Escape does the same, before anything else that it does.
    open(&mut s);
    s.press("escape");
    assert_eq!(head(&mut s), (None, 0));
    assert!(!s.hints());
    s.press("escape");
    assert!(s.hints());
    // While a turn runs it is that which Escape stops.
    open(&mut s);
    s.on(Event::Busy);
    s.press("escape");
    assert_eq!(head(&mut s).1, 1);
    assert_eq!(s.asked("session.abort").len(), 1);
    // Marking words in it folds nothing.
    s.on(Event::Idle { aborted: true });
    s.drag((500., 200.), (620., 300.));
    assert_eq!(head(&mut s).1, 1);
}

#[test]
fn the_innermost_closes_first() {
    let mut s = Scene::ready();
    s.all([
        Event::Pill {
            id: "p".into(),
            label: "Wrote the rows".into(),
            before: 48_300,
            after: 420,
            text: "They are in.".into(),
            place: None,
        },
        user("Go on"),
        answer("Gladly."),
        Event::Idle { aborted: false },
    ]);
    s.click(480., 92.);
    s.on(Event::PillRead {
        id: "p".into(),
        events: vec![
            user("Write the rows"),
            start("1", "bash", "git diff"),
            end("1", true, &long(), 9),
        ],
    });
    // What it holds is a level in: its diff opens there, and closes before the pill does.
    s.click(500., 180.);
    s.scroll(-20.);
    let (inner, _) = head(&mut s);
    s.check("head-pill");
    s.press("escape");
    let (outer, open) = head(&mut s);
    assert!(inner.is_some() && outer != inner, "{inner:?} {outer:?}");
    assert_eq!(open, 1);
    s.press("escape");
    assert_eq!(head(&mut s), (None, 0));
}
