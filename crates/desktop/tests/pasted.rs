//! Long texts that are pasted into a message box.

extern crate gpui_kit as gpui;

mod scene;

use std::path::PathBuf;

use cheaphand_desktop::desk::{Action, Do};
use cheaphand_text::paste_block;
use gpui::ImageFormat;
use scene::{Scene, answer, user};

/// Where the pill is in a message of one line, and what is pressed under a text that is open.
const SAID: (f32, f32) = (938., 98.);
const PUT: (f32, f32) = (437., 635.);
const REMOVE: (f32, f32) = (554., 635.);

fn log(n: usize) -> String {
    (1..=n)
        .map(|i| format!("12:00:{i:02} GET /cart/{i} 200 in {} ms\n", i * 7 % 90))
        .collect()
}

fn paste(s: &mut Scene, text: &str) {
    s.copy(text);
    s.press("ctrl-v");
}

/// What the message box stands for.
fn sent(s: &mut Scene) -> String {
    s.press("enter");
    let all = s.asked("session.prompt");
    all.last().unwrap()["text"].as_str().unwrap().to_owned()
}

#[test]
fn a_long_paste_is_a_pill_from_the_box_to_the_conversation() {
    let mut s = Scene::ready();
    s.write("Why is the last one slow?  Only look.");
    for _ in 0.." Only look.".len() {
        s.press("left");
    }
    paste(&mut s, &log(60).replace('\n', "\r\n"));
    let word = "[Pasted\u{a0}60\u{a0}lines]";
    let boxed = format!("Why is the last one slow? {word} Only look.");
    assert_eq!(s.drafts().0, boxed);
    s.check("pasted");
    // It goes at once and comes back at once, and the caret steps over it.
    let without = "Why is the last one slow?  Only look.";
    s.press("backspace");
    assert_eq!(s.drafts().0, without);
    s.press("ctrl-z");
    assert_eq!(s.drafts().0, boxed);
    s.press("left");
    s.press("delete");
    assert_eq!(s.drafts().0, without);
    s.press("ctrl-z");
    // Tab opens it where the caret is beside it.
    s.press("tab");
    s.check("pasted-open");
    s.press("escape");
    let whole = format!(
        "Why is the last one slow? {} Only look.",
        paste_block(&log(60))
    );
    assert_eq!(sent(&mut s), whole);
    s.all([user(&whole), answer("The last one waits for a lock.")]);
    s.check("pasted-said");
    let (x, y) = SAID;
    s.click(x, y);
    s.press("home");
    s.check("pasted-said-open");
}

/// A pill stands for a picture, which is named in the message and sent along by that.
#[test]
fn a_picture_goes_into_a_file() {
    let mut s = Scene::ready();
    // It says why nothing came.
    for (kind, data) in [(ImageFormat::Tiff, &b"shot"[..]), (ImageFormat::Png, b"")] {
        s.copy_picture(kind, data);
        assert!(!s.moves());
        s.press("ctrl-v");
        assert_eq!(s.drafts().0, "");
        assert!(s.moves());
        s.pass(10_000);
        s.send(Action::Tick);
    }
    s.copy_picture(ImageFormat::Png, b"shot");
    s.write("What is ");
    s.press("ctrl-v");
    s.write("here?");
    assert_eq!(s.drafts().0, "What is [Picture\u{a0}shot.png] here?");
    assert_eq!(sent(&mut s), "What is @/tmp/shot.png here?");
}

/// The pill of a picture may touch the words around it, which are no part of its name.
#[test]
fn a_picture_between_words_is_sent_along() {
    let mut s = Scene::ready();
    s.copy_picture(ImageFormat::Png, b"shot");
    s.write("What is this:");
    s.press("ctrl-v");
    s.press("backspace");
    s.write("and why?");
    let boxed = "What is this:[Picture\u{a0}shot.png]and why?";
    assert_eq!(s.drafts().0, boxed);
    assert_eq!(sent(&mut s), "What is this: @/tmp/shot.png and why?");
}

/// No mouse moves in the window while files are dragged out of another program.
#[test]
fn files_are_let_go_after_typing() {
    let mut s = Scene::ready();
    let notes = PathBuf::from("/tmp/notes.txt");
    let (over_talk, over_box) = ((700., 300.), (700., 740.));
    s.write("See ");
    for ((x, y), draft) in [
        (over_talk, "See /tmp/notes.txt "),
        (over_box, "See /tmp/notes.txt /tmp/notes.txt "),
    ] {
        s.press("end");
        s.drop_files(std::slice::from_ref(&notes), x, y);
        assert_eq!(s.drafts().0, draft);
    }
}

/// It can be looked at and taken out before it is sent.
#[test]
fn a_picture_is_looked_at_and_taken_out() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("two.png");
    let two = |x: u32, y: u32| image::Rgba([(x * 2) as u8, (y * 4) as u8, 160, 255]);
    image::RgbaImage::from_fn(120, 60, two).save(&file).unwrap();
    let notes = dir.path().join("notes.txt");
    let mut s = Scene::ready();
    s.write("Look at ");
    s.copy_files(&[file.clone(), notes.clone()]);
    s.press("ctrl-v");
    let put = format!("Look at [Picture\u{a0}two.png] {} ", notes.display());
    assert_eq!(s.drafts().0, put);
    for _ in 0..notes.display().to_string().len() + 2 {
        s.press("left");
    }
    s.press("tab");
    s.calm();
    // The path in it is another one each time.
    let seen = s.image();
    let blue = seen.pixels().filter(|p| p.0[2] == 160 && p.0[3] == 255);
    assert!(blue.count() > 5_000, "the picture shows");
    let y = REMOVE.1;
    let x = 507.;
    s.click(x, y);
    s.settle();
    assert_eq!(s.drafts().0, format!("Look at  {} ", notes.display()));
}

#[test]
fn it_is_put_in_or_taken_out() {
    let mut s = Scene::ready();
    paste(&mut s, &log(60));
    s.write(" x");
    let whole = s.drafts().0;
    s.press("left");
    s.press("left");
    s.press("tab");
    let (x, y) = PUT;
    s.click(x, y);
    s.settle();
    assert_eq!(s.drafts().0, format!("{} x", log(60)));
    s.press("ctrl-z");
    assert_eq!(s.drafts().0, whole);
    s.press("tab");
    let (x, y) = REMOVE;
    s.click(x, y);
    s.settle();
    assert_eq!(s.drafts().0, " x");
    s.press("ctrl-z");
    assert_eq!(s.drafts().0, whole);
    // Cut and pasted again it is the same, and elsewhere it is the text.
    s.press("ctrl-a");
    s.press("ctrl-x");
    s.settle();
    assert_eq!(s.copied(), format!("{} x", log(60)));
    assert_eq!(s.drafts().0, "");
    s.press("ctrl-z");
    assert_eq!(sent(&mut s), format!("{} x", paste_block(&log(60))));
    // Up has it with its pill.
    s.press("up");
    assert_eq!(s.drafts().0, whole);
    s.press("end");
    s.press("backspace");
    s.press("backspace");
    s.press("backspace");
    assert_eq!(s.drafts().0, "");
}

#[test]
fn a_click_on_it_opens_it() {
    let mut s = Scene::ready();
    paste(&mut s, &log(60));
    let (x, y) = (420., 688.);
    s.click(x, y);
    s.settle();
    s.check("pasted-clicked");
    s.click(x, y);
    s.settle();
    // A second click closes it, so that nothing is where its button was.
    let (x, y) = REMOVE;
    s.click(x, y);
    s.settle();
    assert_ne!(s.drafts().0, "");
    s.click(420., 688.);
    // One line that is long is counted in characters.
    s.press("ctrl-a");
    paste(&mut s, &"word ".repeat(400));
    assert_eq!(s.drafts().0, "[Pasted\u{a0}2k\u{a0}characters]");
    s.press("ctrl-a");
    paste(&mut s, "a\nb");
    assert_eq!(s.drafts().0, "a\nb");
}

#[test]
fn it_is_there_the_next_time_and_beside() {
    let mut s = Scene::ready();
    s.send(Action::Do(Do::Slash("side".into())));
    s.settle();
    paste(&mut s, &log(60));
    s.write(" why?");
    let (_, beside) = s.drafts();
    assert_eq!(beside, "[Pasted\u{a0}60\u{a0}lines] why?");
    for _ in 0..5 {
        s.press("left");
    }
    s.press("tab");
    s.check("pasted-beside");
    // Escape closes what is open there, and then the side chat.
    s.press("escape");
    assert!(s.stands().0);
    s.press("escape");
    assert!(!s.stands().0);
    paste(&mut s, &log(30));
    assert_eq!(s.drafts().0, "[Pasted\u{a0}30\u{a0}lines]");
    s.on(user("hello"));
    let left = s.left();
    let all: Vec<_> = left
        .messages
        .iter()
        .map(|m| left.message(&m.session))
        .collect();
    assert!(all.contains(&paste_block(&log(30))), "{all:?}");
}

#[test]
fn five_megabytes_show_at_once() {
    let mut s = Scene::ready();
    let text = "0123456789 abcdefgh\n".repeat(250_000);
    s.copy(&text);
    let from = std::time::Instant::now();
    s.press("ctrl-v");
    s.draw();
    println!("pasting 5 MB: {:?}", from.elapsed());
    let from = std::time::Instant::now();
    s.press("a");
    s.draw();
    println!("a letter beside it: {:?}", from.elapsed());
    s.press("left");
    let from = std::time::Instant::now();
    s.press("tab");
    s.draw();
    println!("opening it: {:?}", from.elapsed());
    s.press("escape");
    let whole = sent(&mut s);
    assert_eq!(whole, format!("{}a", paste_block(&text)));
    s.on(user(&whole));
    let from = std::time::Instant::now();
    s.draw();
    println!("the message: {:?}", from.elapsed());
    let (x, y) = SAID;
    let from = std::time::Instant::now();
    s.click(x, y);
    s.draw();
    println!("opening that: {:?}", from.elapsed());
}
