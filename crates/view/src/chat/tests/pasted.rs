//! Long texts that are pasted into the message box.

use cheaphand_text::{paste_block, paste_label};

use super::*;

/// Pastes `text` where the caret is, as a front end does.
fn paste(c: &mut Chat, text: &str) {
    let put = c.pasted(text);
    let (at, mut all) = (c.caret, c.draft().to_owned());
    all.insert_str(at, &put);
    assert_eq!(c.typed(&all, at + put.len()), None);
}

fn lines(n: usize) -> String {
    (1..=n).map(|i| format!("line {i}\n")).collect()
}

fn sent(a: &[(String, Value)]) -> &str {
    assert_eq!(method(a), ["session.prompt"]);
    a[0].1["text"].as_str().unwrap()
}

#[test]
fn a_long_text_is_one_word_in_the_box_and_whole_in_the_message() {
    let mut t = T::new();
    t.0.typed("see  please", 4);
    let text = lines(60);
    paste(&mut t.0, &text.replace('\n', "\r\n"));
    assert_eq!(t.0.draft(), "see [Pasted\u{a0}60\u{a0}lines] please");
    let whole = format!("see {} please", paste_block(&text));
    assert_eq!(t.0.message(), whole);
    // Down to one letter it goes at once, and taking that back is no change to it.
    let had = t.0.draft().to_owned();
    let end = "see [Pasted\u{a0}60\u{a0}lines]".len();
    let mut cut = had.clone();
    cut.remove(end - 1);
    assert_eq!(t.0.typed(&cut, end - 1), Some(("see  please".into(), 4)));
    assert_eq!(t.0.message(), "see  please");
    assert_eq!(t.0.typed(&had, end), None);
    assert_eq!(t.0.message(), whole);
    // The caret steps over it.
    assert_eq!(t.0.typed(&had, end - 1), Some((had.clone(), 4)));
    assert_eq!(t.0.typed(&had, 5), Some((had, end)));

    t.0.submit(false);
    let fx = t.serve();
    assert!(fx.contains(&Effect::Remember(whole.clone())), "{fx:?}");
    t.on(Event::User {
        text: whole.clone(),
    });
    let at = t.0.entries.len() - 1;
    assert!(t.0.entries[at].folds());
    assert_eq!(t.0.shown(at, false), Shown::Line);
    assert_eq!(t.0.entries[at].source().0, format!("see {text} please"));
    // What is looked for in it opens it.
    t.0.find("line 59");
    assert_eq!(t.0.shown(at, false), Shown::All);
    // Up brings back all of it.
    t.0.typed("", 0);
    t.0.recall(true);
    assert!(t.0.draft().contains("[Pasted\u{a0}60\u{a0}lines]"));
    assert_eq!(t.0.message(), whole);
    t.on(Event::User { text: "ok".into() });
    assert!(!t.0.entries.last().unwrap().folds());
}

#[test]
fn how_long_is_long() {
    let mut t = T::new();
    for (text, long) in [
        (lines(10), false),
        (lines(11), true),
        ("x".repeat(1000), false),
        ("é".repeat(1001), true),
    ] {
        assert_eq!(t.0.pasted(&text) != text, long, "{}", paste_label(&text));
    }
    t.0.settings.settings.push(setting("paste_pill", "2"));
    assert_ne!(t.0.pasted("1\n2\n3"), "1\n2\n3");
    t.0.settings.settings.pop();
    t.0.settings.settings.push(setting("paste_pill", "0"));
    assert_eq!(t.0.pasted(&lines(500)), lines(500));
}

#[test]
fn two_texts_and_one_with_the_end_of_a_block_in_it() {
    let mut t = T::new();
    let (a, b) = (lines(12), lines(12).replace("line 3", "</pasted>"));
    paste(&mut t.0, &a);
    paste(&mut t.0, &b);
    let word = "[Pasted\u{a0}12\u{a0}lines";
    assert_eq!(t.0.draft(), format!("{word}]{word},\u{a0}no.\u{a0}2]"));
    let whole = format!("{}{}", paste_block(&a), paste_block(&b));
    assert_eq!(
        sent(&{
            t.0.submit(false);
            t.asks()
        }),
        whole
    );
    // It waits, and comes back out of the queue.
    t.0.queue.push(Queued {
        id: 7,
        text: whole.clone(),
        ..Queued::default()
    });
    t.0.recall(true);
    t.on(Event::TakenBack {
        to: 1,
        id: 7,
        text: whole.clone(),
    });
    assert_eq!(t.0.message(), whole);
}

#[test]
fn a_command_gets_the_text_as_it_is() {
    let mut t = T::new();
    t.0.typed("!cat <<E\n", 9);
    paste(&mut t.0, &lines(20));
    t.0.submit(false);
    let a = t.asks();
    assert_eq!(a[0].1["command"], format!("cat <<E\n{}", lines(20)).trim());
}

#[test]
fn a_text_is_set_aside_and_put_away_whole() {
    let mut t = T::new();
    paste(&mut t.0, &lines(20));
    let whole = t.0.message().into_owned();
    t.0.find("");
    assert_eq!(t.0.draft(), "/find ");
    t.0.escape();
    assert_eq!(t.0.message(), whole);
    // Twice Escape empties the box, and Up has it.
    t.0.escape();
    t.0.escape();
    assert_eq!(t.0.message(), "");
    t.0.recall(true);
    assert_eq!(t.0.message(), whole);
}

#[test]
fn one_is_opened_and_put_in_or_taken_out() {
    let mut t = T::new();
    t.0.typed("a  b", 2);
    assert!(!t.0.open_paste_here());
    paste(&mut t.0, &lines(20));
    let word = t.0.draft()[2..t.0.draft().len() - 2].to_owned();
    assert!(t.0.open_paste_here());
    assert_eq!(*t.0.opened_paste().unwrap().text, lines(20));
    t.0.escape();
    assert!(t.0.opened_paste().is_none());
    assert!(t.0.draft().contains(&word), "{:?}", t.0.draft());
    t.0.effects();
    for (put_in, text) in [(true, lines(20)), (false, String::new())] {
        t.0.open_paste(&word, 2);
        if put_in {
            t.0.put_in()
        } else {
            t.0.take_out()
        }
        let at = 2..2 + word.len();
        assert_eq!(t.0.effects(), [Effect::Put { at, text }]);
        assert!(t.0.opened_paste().is_none());
    }
    // One that is gone from the box can't be open.
    t.0.open_paste(&word, 2);
    t.0.typed("a", 1);
    assert!(t.0.opened_paste().is_none());
}

#[test]
fn an_editor_may_change_what_was_pasted() {
    let mut t = T::new();
    t.0.typed("a ", 2);
    paste(&mut t.0, &lines(20));
    let m = t.0.message().into_owned();
    t.0.fill_edited(&m.replace("line 3\n", "line 3\nmore\n"));
    assert_eq!(t.0.draft(), "a [Pasted\u{a0}21\u{a0}lines]");
    assert!(t.0.message().contains("line 3\nmore\nline 4\n"));
    // What is short now is text.
    let from = m.find("line 2\n").unwrap();
    let to = m.find("line 20").unwrap();
    t.0.fill_edited(&format!("{}{}", &m[..from], &m[to..]));
    assert_eq!(t.0.draft(), "a line 1\nline 20\n");
}

#[test]
fn an_answer_in_ones_own_words_has_it_too() {
    let mut t = T::new();
    t.permission("p1");
    t.0.now += 5000;
    paste(&mut t.0, &lines(20));
    t.0.submit(false);
    let a = t.asks();
    assert_eq!(a[0].1["feedback"], paste_block(&lines(20)));
}

#[test]
fn five_megabytes_are_quick() {
    let mut t = T::new();
    let text = "0123456789 abcdefgh\n".repeat(250_000);
    let from = std::time::Instant::now();
    paste(&mut t.0, &text);
    t.0.typed(&format!("{} and more", t.0.draft().to_owned()), 40);
    let took = from.elapsed();
    // A build for tests is much slower, and other tests run beside this one.
    let most = if cfg!(debug_assertions) { 3000 } else { 500 };
    assert!(took.as_millis() < most, "{took:?}");
    assert_eq!(t.0.message().len(), paste_block(&text).len() + 9);
}
