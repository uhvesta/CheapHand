//! Long texts that are pasted.

use cheaphand_text::paste_block;

use super::*;

fn log(n: usize) -> String {
    (1..=n)
        .map(|i| format!("12:00:{i:02} GET /cart/{i} 200\n"))
        .collect()
}

/// Where `what` stands in the window.
fn find(t: &mut T, what: &str) -> (u16, u16) {
    let rows = t.rows();
    let at = rows
        .iter()
        .enumerate()
        .find_map(|(y, r)| Some((r[..r.find(what)?].chars().count() as u16, y as u16)));
    at.unwrap_or_else(|| panic!("no {what:?} in\n{}", rows.join("\n")))
}

fn pill() -> &'static str {
    "[Pasted\u{a0}60\u{a0}lines]"
}

#[test]
fn a_long_paste_is_a_pill_from_the_box_to_the_conversation() {
    let mut t = T::new();
    t.write("Why is the last one slow? ");
    t.s.paste(&log(60).replace('\n', "\r\n"));
    t.write(" Only look.");
    t.check("a long paste in the message box");
    // The caret goes over it, and Backspace takes all of it.
    for _ in 0..12 {
        t.press(KeyCode::Left);
    }
    assert_eq!(t.s.editor.caret(), "Why is the last one slow? ".len());
    t.press(KeyCode::Right);
    t.press(KeyCode::Backspace);
    let without = "Why is the last one slow?  Only look.";
    assert_eq!(t.s.editor.text(), without);
    assert_eq!(t.s.chat.message(), without);
    t.ctrl('_');
    let whole = format!(
        "Why is the last one slow? {} Only look.",
        paste_block(&log(60))
    );
    assert_eq!(t.s.chat.message(), whole);
    // Cut as a word it comes back with Ctrl-Y.
    t.press(KeyCode::Right);
    t.ctrl('w');
    assert!(
        !t.s.editor.text().contains("asted"),
        "{}",
        t.s.editor.text()
    );
    t.ctrl('y');
    assert_eq!(t.s.chat.message(), whole);

    t.press(KeyCode::Left);
    t.press(KeyCode::Tab);
    t.press(KeyCode::Down);
    t.press(KeyCode::PageDown);
    t.check("a paste that is looked at");
    t.press(KeyCode::Esc);
    t.press(KeyCode::Enter);
    let (_, asked) = t.asked.last().unwrap();
    assert_eq!(asked["text"], whole);
    t.on(Event::User { text: whole });
    t.on(Event::Answer {
        text: "The last one waits for a lock.".into(),
    });
    t.check("a message with a paste");
    let (x, y) = find(&mut t, pill());
    t.click(x + 3, y);
    t.s.key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
    t.s.key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
    t.s.key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
    t.check("a paste that is opened in the conversation");
    let (x, y) = find(&mut t, pill());
    t.click(x + 3, y);
    assert!(!t.rows().iter().any(|r| r.contains("GET")));
}

#[test]
fn a_click_opens_it_and_what_stands_below_does_the_rest() {
    let mut t = T::new();
    t.s.paste(&log(60));
    t.draw();
    let (x, y) = find(&mut t, pill());
    t.click(x + 3, y);
    assert!(t.s.chat.opened_paste().is_some());
    let (x2, y2) = find(&mut t, "puts it in");
    t.click(x, y);
    assert!(t.s.chat.opened_paste().is_none());
    t.click(x, y);
    t.click(x2, y2);
    assert_eq!(t.s.editor.text(), log(60));
    assert_eq!(t.s.chat.message(), log(60));
    t.ctrl('_');
    assert_eq!(t.s.chat.message(), paste_block(&log(60)));
    let (x, y) = find(&mut t, pill());
    t.click(x, y);
    let (x, y) = find(&mut t, "takes it out");
    t.click(x, y);
    assert_eq!(t.s.editor.text(), "");
    t.ctrl('_');
    // Typing closes it and goes on in the message.
    t.press(KeyCode::Tab);
    t.press(KeyCode::Char('x'));
    assert!(t.s.chat.opened_paste().is_none());
    assert_eq!(t.s.chat.message(), format!("{}x", paste_block(&log(60))));
}

#[test]
fn it_is_set_aside_and_goes_with_vims_keys() {
    let mut t = T::new();
    t.s.paste(&log(60));
    t.ctrl('s');
    assert_eq!(t.s.chat.message(), "");
    t.ctrl('s');
    assert_eq!(t.s.chat.message(), paste_block(&log(60)));

    t.set("editor_mode", "vim");
    t.press(KeyCode::Esc);
    t.press(KeyCode::Char('x'));
    assert_eq!(t.s.editor.text(), "");
    t.press(KeyCode::Char('u'));
    assert_eq!(t.s.chat.message(), paste_block(&log(60)));
    t.press(KeyCode::Char('p'));
    assert_eq!(t.s.chat.message().matches("</pasted>").count(), 2);
    t.write("0dw");
    let left = t.s.chat.message().into_owned();
    assert!(left.is_empty() || left == paste_block(&log(60)), "{left}");
}

#[test]
fn a_paste_goes_where_it_can_be_seen() {
    let mut t = T::new();
    t.write("/mode");
    t.press(KeyCode::Enter);
    assert!(t.s.chat.menu.is_some());
    t.s.paste("a word");
    assert!(t.s.chat.menu.is_none());
    assert_eq!(t.s.editor.text(), "a word");
    t.s.editor.set("");
    t.set("compact_keep", "");
    t.write("/settings compact_keep");
    t.press(KeyCode::Enter);
    t.s.paste("one\r\ntwo\rthree\n");
    let menu = t.s.chat.menu.as_ref();
    let sought = menu.and_then(|m| m.sought.as_deref());
    assert_eq!(sought, Some("one two three"));
}

#[test]
fn five_megabytes_show_at_once() {
    let mut t = T::new();
    let text = "0123456789 abcdefgh\n".repeat(250_000);
    let took = fastest(|| {
        t.s.paste(&text);
        t.draw();
        t.press(KeyCode::Backspace);
    });
    assert!(took.as_millis() < 400, "{took:?}");
    println!("pasting 5 MB took {took:?}");
    t.s.paste(&text);
    let took = fastest(|| {
        t.press(KeyCode::Char('a'));
    });
    println!("a letter beside it took {took:?}");
    t.press(KeyCode::Left);
    t.press(KeyCode::Tab);
    let message = t.s.chat.message().into_owned();
    t.on(Event::User { text: message });
    let took = fastest(|| {
        t.draw();
    });
    println!("a window with it took {took:?}");
    assert!(took.as_millis() < 50, "{took:?}");
    t.s.show_all();
    t.draw();
    assert!(t.s.total < 2100, "{}", t.s.total);
}

#[test]
fn a_key_in_a_message_of_a_megabyte_is_quick() {
    let mut t = T::new();
    t.s.editor.insert(&"0123456789 abcdefgh\n".repeat(50_000));
    let took = fastest(|| {
        t.press(KeyCode::Char('a'));
        t.draw();
    });
    println!("a letter took {took:?}");
    assert!(took.as_millis() < 150, "{took:?}");
}

/// A picture that was copied or dropped is a pill too, and its path is what is sent.
#[test]
fn a_picture_is_a_pill_that_can_be_taken_out() {
    let mut t = T::new();
    t.write("Compare ");
    t.s.paste_files(&["/tmp/cheaphand-17.png".into(), "/tmp/a list.txt".into()]);
    t.s.paste("/tmp/my\\ shot.png ");
    let two = "Compare [Picture] \"/tmp/a list.txt\" [Picture\u{a0}my\u{a0}shot.png] ";
    assert_eq!(t.s.editor.text(), two);
    t.check("pictures in the message box");
    let whole = "Compare @/tmp/cheaphand-17.png \"/tmp/a list.txt\" @\"/tmp/my shot.png\" ";
    assert_eq!(t.s.chat.message(), whole);
    // One Backspace takes the blank and the next all of the picture.
    t.press(KeyCode::Backspace);
    t.press(KeyCode::Backspace);
    let one = "Compare [Picture] \"/tmp/a list.txt\" ";
    assert_eq!(t.s.editor.text(), one);
    // Several can be dropped at once, and one twice is the same.
    t.s.paste("/tmp/b.png '/tmp/my shot.png' /tmp/cheaphand-18.png");
    let all = "[Picture\u{a0}b.png] [Picture\u{a0}my\u{a0}shot.png] [Picture,\u{a0}no.\u{a0}2] ";
    assert_eq!(t.s.editor.text(), format!("{one}{all}"));
    // Sent, it is read as in the box, and Up has it as it was.
    t.press(KeyCode::Enter);
    t.on(Event::User {
        text: "See @/tmp/cheaphand-18.png and @\"/tmp/my shot.png\"".into(),
    });
    let rows = t.rows().join("\n");
    assert!(
        rows.contains("See [Picture] and [Picture my shot.png]"),
        "{rows}"
    );
}
