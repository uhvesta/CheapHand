//! Where the window stands once something is opened, and closed again.

use super::*;

fn output(n: usize) -> String {
    (1..=n).map(|i| format!("row {i}.\n")).collect()
}

/// A chat with a command of `n` lines that the user ran, `under` lines over its end.
fn ran(n: usize, under: usize) -> T {
    let mut t = T::new();
    t.on(Event::Answer { text: numbered(30) });
    t.on(Event::ToolStart {
        id: "a".into(),
        tool: "!".into(),
        args: "ls".into(),
    });
    t.on(end("a", true, &output(n), 9));
    if under > 0 {
        t.on(Event::Answer {
            text: numbered(under),
        });
    }
    t.draw();
    t
}

fn entry(t: &T) -> usize {
    let all = &t.s.chat.entries;
    all.iter().position(|e| e.call().is_some()).unwrap()
}

/// The rows of the conversation that something is written in.
fn seen(t: &mut T) -> Vec<String> {
    let rows = t.rows();
    rows[..t.s.page].to_vec()
}

fn has(rows: &[String], text: &str) -> bool {
    rows.iter().any(|r| r.trim() == text)
}

#[test]
fn what_fits_shows_whole_and_no_more_is_scrolled() {
    // At the end, by key and by mouse.
    for mouse in [false, true] {
        let mut t = ran(12, 0);
        let before = seen(&mut t);
        assert!(has(&before, "row 12.") && !has(&before, "row 1."));
        let turn = |t: &mut T| {
            if mouse {
                let row = t.row_with("! ls");
                t.s.chat.now += 1000;
                t.click(4, row);
            } else {
                if t.s.cursor.is_none() {
                    t.press(KeyCode::Tab);
                }
                t.press(KeyCode::Enter);
            }
        };
        turn(&mut t);
        let now = seen(&mut t);
        assert!(has(&now, "! ls") && has(&now, "row 1.") && has(&now, "row 12."));
        assert_eq!(t.s.up, 0);
        turn(&mut t);
        assert_eq!(seen(&mut t), before);
    }
    // In the middle the last line comes to the bottom, or nothing moves where all of it shows.
    for (up, moves) in [(60, true), (50, false)] {
        let mut t = ran(8, 30);
        t.s.up = up;
        t.draw();
        let (before, top) = (seen(&mut t), t.s.top);
        let at = entry(&t);
        t.s.fold(at);
        let now = seen(&mut t);
        assert!(has(&now, "! ls") && has(&now, "row 1.") && has(&now, "row 8."));
        assert_eq!(t.s.top > top, moves, "{now:#?}");
        if moves {
            assert_eq!(now.last().unwrap().trim(), "row 8.");
        }
        t.s.fold(at);
        assert_eq!(seen(&mut t), before);
    }
}

#[test]
fn what_is_too_long_begins_at_the_top() {
    for (n, under, height) in [(50, 0, 24), (50, 30, 24), (12, 0, 12), (12, 0, 9)] {
        let mut t = ran(n, under);
        t.size.1 = height;
        t.draw();
        if under > 0 {
            t.s.up = under - 5;
            t.draw();
        }
        let before = seen(&mut t);
        t.s.fold(entry(&t));
        let now = seen(&mut t);
        assert!(now[0].starts_with("! ls"), "{now:#?}");
        for (i, l) in now[1..].iter().enumerate() {
            assert_eq!(l.trim(), format!("row {}.", i + 1));
        }
        t.press(KeyCode::Esc);
        assert_eq!(seen(&mut t), before, "{height}");
        // Whoever scrolled it meanwhile wants to be there, and its line stays in view.
        t.s.fold(entry(&t));
        t.mouse(MouseEventKind::ScrollDown, 3, 3);
        t.press(KeyCode::Esc);
        t.row_with("! ls");
    }
}

#[test]
fn a_view_that_was_scrolled_past_its_line_goes_back_to_it() {
    let mut t = ran(9, 30);
    t.s.up = 46;
    t.draw();
    let now = seen(&mut t);
    assert!(!has(&now, "! ls") && has(&now, "row 9."), "{now:#?}");
    t.s.fold(entry(&t));
    let now = seen(&mut t);
    assert!(now[0].starts_with("! ls") && has(&now, "row 9."));
}

#[test]
fn new_text_leaves_what_was_opened_in_view() {
    for n in [12, 50] {
        let mut t = ran(n, 0);
        t.on(Event::Busy);
        let before = seen(&mut t);
        t.s.fold(entry(&t));
        for i in 0..40 {
            t.on(Event::Delta {
                text: format!("said {i}\n\n"),
            });
            let now = seen(&mut t);
            assert!(has(&now, "! ls") && has(&now, "row 1."), "{i}: {now:#?}");
            // As long as there is room it goes along.
            if n == 12 && i < 2 {
                assert!(has(&now, &format!("said {i}")), "{i}: {now:#?}");
            }
        }
        // Closed again it is where it was, as its line isn't at the end any more.
        let at = entry(&t);
        t.s.fold(at);
        let now = seen(&mut t);
        assert_eq!(now[..6], before[..6]);
        // The end is a key away, and followed then.
        t.s.fold(at);
        t.press(KeyCode::End);
        for i in 40..60 {
            t.on(Event::Delta {
                text: format!("said {i}\n\n"),
            });
            assert!(has(&seen(&mut t), &format!("said {i}")));
        }
    }
    // Closed while its line still shows at the end, that is followed again.
    let mut t = ran(12, 0);
    t.on(Event::Busy);
    let at = entry(&t);
    t.s.fold(at);
    t.on(Event::Delta {
        text: "said 0\n\n".into(),
    });
    t.draw();
    t.s.fold(at);
    assert_eq!(t.s.up, 0);
}

#[test]
fn a_diff_that_comes_later_moves_it_then() {
    let mut t = T::new();
    t.on(Event::Answer { text: numbered(30) });
    t.on(Event::Changed {
        turn: "t1".into(),
        files: vec![FileChange {
            path: "src/cart.rs".into(),
            kind: "added".into(),
            add: 40,
            del: 0,
            mine: false,
        }],
    });
    t.draw();
    t.press(KeyCode::Tab);
    t.press(KeyCode::Enter);
    let rows: String = (0..40).map(|i| format!("+line {i}\n")).collect();
    t.on(Event::Diff {
        turn: "t1".into(),
        since: false,
        text: format!("diff --git a/src/cart.rs b/src/cart.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/cart.rs\n@@ -0,0 +1,40 @@\n{rows}"),
    });
    let now = seen(&mut t);
    assert!(now[0].starts_with('±'), "{now:#?}");
}

#[test]
fn a_line_that_comes_apart_shows_all_that_was_on_it() {
    let mut t = T::new();
    t.on(Event::Answer { text: numbered(30) });
    for i in 0..9 {
        t.on(Event::ToolStart {
            id: format!("r{i}"),
            tool: "read".into(),
            args: format!("src/f{i}.rs"),
        });
        t.on(end(&format!("r{i}"), true, &output(40), 9));
    }
    t.draw();
    let at = entry(&t);
    t.s.fold(at);
    let now = seen(&mut t);
    for i in 0..9 {
        assert!(now.iter().any(|r| r.contains(&format!("f{i}.rs"))));
    }
    // One of them then stands at the top, and goes back to where it was.
    let before = seen(&mut t);
    t.s.fold(at + 3);
    assert!(seen(&mut t)[0].contains("f3.rs"));
    t.s.fold(at + 3);
    assert_eq!(seen(&mut t), before);
}

#[test]
fn opening_all_at_once_leaves_the_window_where_it_is() {
    let mut t = ran(50, 30);
    t.s.up = 34;
    t.draw();
    let first = seen(&mut t)[0].clone();
    t.ctrl('o');
    assert_eq!(seen(&mut t)[0], first);
}
