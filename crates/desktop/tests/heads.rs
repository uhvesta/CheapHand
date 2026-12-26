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
            n: 1,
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

fn copied(s: &mut Scene) -> String {
    s.copy("");
    let mac = cfg!(target_os = "macos");
    s.press(if mac { "cmd-c" } else { "ctrl-c" });
    s.copied()
}

#[test]
fn a_click_anywhere_in_it_closes_it() {
    let mut s = Scene::ready();
    within(&mut s);
    s.front();
    let key = head(&mut s).0.unwrap();
    // Not before the button is up, and a hand that shakes a little doesn't matter.
    s.drag_on((600., 300.), (601., 301.), |s| assert_eq!(head(s).1, 1));
    assert_eq!(head(&mut s), (None, 0));
    let top = s.top_of(key).unwrap();
    assert!((50. ..700.).contains(&top), "{top}");
    // Two clicks take a word, and it is open as before.
    open(&mut s);
    let before = s.top_of(key);
    s.clicks(475., 297., 2);
    s.calm();
    assert_eq!((head(&mut s).1, s.top_of(key)), (1, before));
    let word = copied(&mut s);
    assert!(word.starts_with("row_"), "{word}");
    // The next click only takes that away, and the one after it closes.
    s.click(600., 400.);
    assert_eq!((head(&mut s).1, copied(&mut s)), (1, String::new()));
    s.click(600., 400.);
    assert_eq!(head(&mut s), (None, 0));
    // Three take the line.
    open(&mut s);
    s.clicks(475., 297., 3);
    s.calm();
    let line = copied(&mut s);
    assert!(
        line.starts_with("+pub fn row_") && line.contains(&word),
        "{line}"
    );
    assert_eq!(head(&mut s).1, 1);
    s.click(600., 400.);
    // A drag marks and closes nothing, also one that ends where it began.
    s.drag((475., 297.), (520., 340.));
    assert!(copied(&mut s).contains('\n'));
    s.click(600., 400.);
    s.drag_on((475., 297.), (520., 340.), |s| s.pull(475., 297.));
    assert_eq!(head(&mut s).1, 1);
    // Nor does one that was scrolled away while the button was down.
    s.click(600., 400.);
    open(&mut s);
    s.drag_on((600., 400.), (600., 400.), |s| s.scroll(-2.));
    assert_eq!(head(&mut s).1, 1);
    // With its first line in view that stays where it is.
    s.scroll(200.);
    s.calm();
    let first = s.top_of(key).unwrap();
    s.click(600., 400.);
    s.calm();
    assert_eq!((head(&mut s).1, s.top_of(key)), (0, Some(first)));
}

#[test]
fn what_is_in_it_keeps_its_own_click() {
    let mut s = Scene::ready();
    s.all([
        Event::Pill {
            id: "p".into(),
            label: "Wrote the rows".into(),
            before: 48_300,
            after: 420,
            text: "They are in.".into(),
            n: 1,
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
            end("1", true, "+one\n+two\nexit 0", 9),
            answer("[The page](https://example.com/a)\n\n```rust\nlet a = 1;\n```"),
        ],
    });
    s.calm();
    // A line in it opens, and what that shows closes alone.
    let all = |s: &mut Scene| {
        s.click(700., 560.);
        s.press(if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        });
        let all = copied(s);
        s.click(700., 560.);
        all
    };
    s.click(500., 181.);
    s.calm();
    assert!(all(&mut s).contains("+two"));
    s.click(700., 250.);
    s.calm();
    assert!(!all(&mut s).contains("+two"));
    assert_eq!(head(&mut s).1, 1);
    // What copies the code does only that.
    s.copy("");
    s.click(1063., 252.);
    assert_eq!((s.copied().trim(), head(&mut s).1), ("let a = 1;", 1));
    // Nor does a link close it.
    s.click(410., 207.);
    assert_eq!(head(&mut s).1, 1);
    s.click(700., 207.);
    assert_eq!(head(&mut s).1, 0);
}
