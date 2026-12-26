//! What the window takes to draw, in the longest of sessions. Each has a limit, which a build
//! for debugging can't keep, so there this isn't run.
//! `cargo test --release -p cheaphand-desktop --test speed -- --nocapture` tells the numbers. The
//! time that a graphics card takes comes on top, and is small.

extern crate gpui_kit as gpui;

mod scene;

use std::fmt::Write;
use std::time::{Duration, Instant};

use cheaphand_desktop::desk::Action;
use cheaphand_protocol::{Event, SessionEntry};
use scene::{HOUR, S, Scene, answer, end, file, session, start, usage, user};

#[derive(Default)]
struct Report {
    text: String,
    broken: usize,
}

impl Report {
    fn time(&mut self, name: &str, is: Duration, most: f64) {
        let most = Duration::from_secs_f64(most / 1000.);
        let fits = is <= most;
        self.broken += usize::from(!fits);
        let mark = if fits { "" } else { "   TOO MUCH" };
        let _ = writeln!(self.text, "{name:<44} {is:>10.1?}   at most {most:?}{mark}");
    }

    /// The one in the middle of `n` times that something is done and drawn.
    fn each(
        &mut self,
        name: &str,
        s: &mut Scene,
        n: usize,
        most: f64,
        mut act: impl FnMut(&mut Scene, usize),
    ) {
        let mut all: Vec<_> = (0..n)
            .map(|i| {
                let from = Instant::now();
                act(s, i);
                s.draw();
                from.elapsed()
            })
            .collect();
        all.sort_unstable();
        self.time(name, all[n / 2], most);
    }

    fn over(self) {
        println!("\n{}", self.text);
        assert_eq!(self.broken, 0, "\n{}", self.text);
    }
}

/// A turn as they are: some commands, one of them failed, and an answer with code.
fn turn(i: usize) -> Vec<Event> {
    let call = |n: usize| format!("{i}-{n}");
    let mut all = vec![
        user(&format!(
            "Please look at part {i} and say what is wrong with it."
        )),
        Event::Busy,
    ];
    for n in 0..6 {
        all.push(start(
            &call(n),
            "bash",
            &format!("cargo test -q part_{i}_{n} 2>&1 | tail -20"),
        ));
        all.push(end(
            &call(n),
            n != 3,
            "running 12 tests\ntest result: ok. 12 passed\nexit 0",
            1200,
        ));
    }
    all.push(answer(&format!(
        "Part {i} counts **twice**, in `sum` and at the end.\n\n```rust\npub fn total(items: &[u32]) -> u32 {{\n    items.iter().sum()\n}}\n```\n\n- It is {i}\n- The tests pass\n"
    )));
    all.push(Event::Idle { aborted: false });
    all
}

#[test]
#[cfg_attr(debug_assertions, ignore = "only a release build keeps the limits")]
fn a_long_session() {
    let mut r = Report::default();
    let mut s = Scene::sized(1280., 800., "light").readied();
    let from = Instant::now();
    // As from the server when the session is opened.
    s.pour(S, (0..1250).flat_map(turn).collect());
    s.draw();
    r.time("opening 10,000 entries", from.elapsed(), 1000.);
    r.each("a key", &mut s, 60, 16., |s, _| s.write("a"));
    r.each("a step of the wheel", &mut s, 100, 8., |s, _| s.scroll(3.));
    r.each("a step back", &mut s, 100, 8., |s, _| s.scroll(-3.));
    s.scroll(-10_000.);
    s.on(user("go on"));
    s.on(Event::Busy);
    r.each("a piece of an answer", &mut s, 200, 60., |s, i| {
        let end = if i % 8 == 7 { "\n\n" } else { " " };
        s.on(scene::delta(&format!("Word {i} and `more` of it.{end}")));
    });
    r.each("a moment that goes by", &mut s, 60, 60., |s, _| s.wait(100));
    s.press("shift-tab");
    r.each("the panel, open and shut", &mut s, 20, 100., |s, _| {
        s.send(Action::Panel)
    });
    r.over();
}

#[test]
#[cfg_attr(debug_assertions, ignore = "only a release build keeps the limits")]
fn a_long_answer() {
    let mut s = Scene::sized(1280., 800., "light").readied();
    s.on(user("write a lot"));
    s.on(Event::Busy);
    let mut r = Report::default();
    let piece =
        |i: usize| scene::delta(&format!("Paragraph {i} says **something** about `it`.\n\n"));
    // What came before is over and done with, however much it is.
    for (before, name) in [
        (0, "a piece at the beginning"),
        (500, "a piece after 500 paragraphs"),
        (2500, "a piece after 3,000 paragraphs"),
    ] {
        s.pour(S, (0..before).map(piece).collect());
        r.each(name, &mut s, 100, 32., |s, i| s.on(piece(i)));
    }
    let from = Instant::now();
    s.on(Event::Answer {
        text: (0..3300)
            .map(|i| format!("Paragraph {i} says **something** about `it`.\n\n"))
            .collect(),
    });
    s.draw();
    r.time("its end", from.elapsed(), 100.);
    r.over();
}

#[test]
#[cfg_attr(debug_assertions, ignore = "only a release build keeps the limits")]
fn many_sessions() {
    let mut r = Report::default();
    let mut s = Scene::sized(1280., 800., "light").readied();
    let all: Vec<SessionEntry> = (0..2000)
        .map(|i| {
            let mut e = session(
                &format!("x{i}"),
                "work",
                &format!("Session number {i}"),
                HOUR * i,
            );
            if i % 10 != 0 {
                e.about.parent = format!("x{}", i - i % 10);
            }
            e.working = i % 50 == 0;
            e
        })
        .collect();
    let from = Instant::now();
    s.set_sessions(all.clone());
    s.draw();
    r.time("showing 2,000 sessions", from.elapsed(), 60.);
    r.each("a key", &mut s, 40, 16., |s, _| s.write("a"));
    r.each("a piece of an answer", &mut s, 60, 16., |s, i| {
        s.on(scene::delta(&format!("word {i} ")))
    });
    r.each("looking for a session", &mut s, 20, 16., |s, i| {
        s.send(Action::Search(format!("number {}", i % 10)));
    });
    s.send(Action::Search(String::new()));
    r.each("folding one", &mut s, 20, 16., |s, _| {
        s.send(Action::Fold("x0".into()))
    });
    let mut all = all;
    r.each("a list that changed", &mut s, 10, 60., |s, i| {
        all[7].title = format!("Another title {i}");
        s.set_sessions(all.clone());
    });
    r.over();
}

#[test]
#[cfg_attr(debug_assertions, ignore = "only a release build keeps the limits")]
fn a_large_diff() {
    let mut r = Report::default();
    let mut text = String::new();
    for f in 0..100 {
        let _ = write!(
            text,
            "diff --git a/src/f{f}.rs b/src/f{f}.rs\n--- a/src/f{f}.rs\n+++ b/src/f{f}.rs\n@@ -1,400 +1,400 @@\n"
        );
        for l in 0..200 {
            let _ = writeln!(
                text,
                "     let a{l} = {l};\n-    let b{l} = \"was\";\n+    let b{l} = \"is now\";"
            );
        }
    }
    let mut s = Scene::sized(1280., 800., "light").readied();
    let changed = |t: &str| Event::Changed {
        turn: t.into(),
        files: vec![file("src/f1.rs", "modified", 200, 200)],
    };
    s.all([
        user("change it all"),
        Event::Busy,
        changed("t"),
        Event::Idle { aborted: false },
    ]);
    let key = s.last_changed();
    s.send(Action::Changes(key));
    let from = Instant::now();
    s.on(Event::Diff {
        turn: "t".into(),
        since: false,
        text,
    });
    s.draw();
    r.time("opening 60,000 lines", from.elapsed(), 400.);
    r.each("a step of the wheel", &mut s, 100, 32., |s, _| {
        s.scroll(-3.)
    });
    r.each("a key", &mut s, 20, 8., |s, _| s.write("j"));
    r.over();
}

/// Five megabytes: a day's log.
#[test]
#[cfg_attr(debug_assertions, ignore = "only a release build keeps the limits")]
fn a_huge_paste() {
    let mut r = Report::default();
    let mut s = Scene::sized(1280., 800., "light").readied();
    let text = "0123456789 abcdefgh\n".repeat(250_000);
    s.copy(&text);
    r.each("pasting it, and taking it out", &mut s, 10, 33., |s, i| {
        s.press(if i % 2 == 0 { "ctrl-v" } else { "backspace" });
    });
    s.press("ctrl-v");
    r.each("a letter beside it", &mut s, 20, 16., |s, _| s.write("a"));
    s.press("home");
    let from = Instant::now();
    s.press("tab");
    s.draw();
    r.time("opening it", from.elapsed(), 60.);
    s.press("escape");
    s.press("enter");
    let asked = s.asked("session.prompt");
    let whole = asked[0]["text"].as_str().unwrap().to_owned();
    assert!(whole.len() > text.len());
    s.on(user(&whole));
    r.each("a window with the message", &mut s, 20, 16., |s, i| {
        s.on(scene::delta(&format!("word {i} ")));
    });
    r.over();
}

#[test]
#[cfg_attr(debug_assertions, ignore = "only a release build keeps the limits")]
fn a_todo_tree_of_thousands() {
    use cheaphand_desktop::todo::{Shows, Todoing};
    use cheaphand_protocol::{TodoItem, TodoTree};
    let mut r = Report::default();
    let mut s = Scene::sized(1280., 800., "light").readied();
    let items = (1..=2000).map(|id| TodoItem {
        id,
        // Twenty at the top, ten in each, and nine in each of those.
        parent: match (id - 1) % 100 {
            0 => 0,
            n if n % 10 == 0 || n == 1 => id - n,
            n => id - n % 10 + u64::from(n < 10),
        },
        title: format!("Item {id}, with a title as long as they are"),
        done_when: "it works".into(),
        ..TodoItem::default()
    });
    let tree = TodoTree {
        at_once: 1,
        items: items.collect(),
        ..TodoTree::default()
    };
    let from = Instant::now();
    s.set_todo(tree.clone());
    r.time("reading it", from.elapsed(), 60.);
    r.each("opening it", &mut s, 10, 16., |s, i| {
        let shows = Todoing::Show(Shows::Tree);
        s.send(Action::Todo(if i % 2 == 0 {
            shows
        } else {
            Todoing::Close
        }));
    });
    s.send(Action::Todo(Todoing::Show(Shows::Tree)));
    r.each("a key in it", &mut s, 40, 16., |s, _| s.press("down"));
    r.each("folding", &mut s, 10, 16., |s, i| {
        s.press(if i % 2 == 0 { "left" } else { "right" });
    });
    r.each("scrolling", &mut s, 40, 16., |s, _| s.scroll(-12.));
    r.each("a change by somebody else", &mut s, 10, 33., |s, _| {
        s.set_todo(tree.clone());
    });
    r.each("an item with a hundred in it", &mut s, 6, 16., |s, i| {
        s.send(Action::Todo(Todoing::Open(if i % 2 == 0 {
            1
        } else {
            101
        })));
    });
    r.over();
}

#[test]
fn nothing_is_drawn_while_nothing_moves() {
    let mut s = Scene::sized(1280., 800., "light").readied();
    let moves = |s: &mut Scene| s.cx.update(|cx| s.shell.read(cx).moves());
    assert!(!moves(&mut s));
    s.all([
        user("go"),
        Event::Busy,
        usage(12_000),
        start("1", "bash", "git push"),
    ]);
    assert!(moves(&mut s));
    s.on(scene::permission("1", "git push", &[]));
    assert!(!moves(&mut s), "it waits for the user");
    // The caret rests after a while too, in either theme.
    for theme in ["dark", "light"] {
        s.send(cheaphand_desktop::desk::Action::SetSetting {
            key: "theme".into(),
            value: theme.into(),
        });
        let blinks = s.cx.update(|cx| gpui::base::Theme::global(cx).cursor_blink);
        assert!(blinks.idle_timeout().is_some());
    }
}

/// What the window holds for a session may not grow by more than what was said.
#[test]
#[cfg_attr(debug_assertions, ignore = "only a release build keeps the limits")]
#[cfg(target_os = "linux")]
fn a_long_run_takes_no_more_and_more() {
    let memory = || {
        let s = std::fs::read_to_string("/proc/self/statm").unwrap();
        s.split(' ').nth(1).unwrap().parse::<usize>().unwrap() * 4096
    };
    let mut s = Scene::sized(1280., 800., "light").readied();
    let mut at = Vec::new();
    for i in 0..600 {
        s.pour(S, turn(i));
        s.draw();
        if i % 200 == 199 {
            at.push(memory());
        }
    }
    let mb = |b: usize| b as f64 / f64::from(1 << 20);
    println!(
        "the memory after 200, 400 and 600 turns: {:.1?} MB",
        at.iter().map(|b| mb(*b)).collect::<Vec<_>>()
    );
    let more = mb(at[2].saturating_sub(at[1]));
    assert!(more < 12., "{more:.1} MB for 200 turns");
}
