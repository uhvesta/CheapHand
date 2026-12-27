//! Shell mode: a `!` in front of what is written is the mode of the box and not text.

use super::*;

/// The row of the message box and the last one.
fn at_box(t: &mut T) -> (String, String) {
    let rows = t.rows();
    let n = rows.len();
    let line = rows[n - 3].trim_start_matches('┃').trim().to_owned();
    (line, rows[n - 1].trim().to_owned())
}

fn vim(t: &mut T) {
    let settings = SettingsView {
        path: String::new(),
        settings: vec![setting("editor_mode", "vim", "")],
    };
    let ask = Ask::Settings { show: false };
    let settings = serde_json::to_value(settings).unwrap();
    t.s.chat.answered(ask, Ok(settings));
}

fn ran(t: &T) -> Option<(String, bool)> {
    let (_, v) = t.asked.iter().rev().find(|(m, _)| m == "session.shell")?;
    Some((v["command"].as_str()?.to_owned(), v["share"].as_bool()?))
}

#[test]
fn a_mark_at_the_begin_is_a_mode_and_no_text() {
    let mut t = T::new();
    t.write("!");
    t.check("shell mode");
    let (said, under) = at_box(&mut t);
    assert!(
        said.starts_with("Run a shell command, or type ! again"),
        "{said}"
    );
    assert!(under.starts_with("Shell · "), "{under}");
    assert!(under.contains("Esc leaves shell mode"), "{under}");
    // Another one keeps it from the model.
    t.write("!");
    t.check("shell mode, kept from the model");
    let (said, under) = at_box(&mut t);
    assert!(said.contains("the model doesn't see"), "{said}");
    assert!(
        under.starts_with("Shell, kept from the model · "),
        "{under}"
    );
    // And Backspace goes back by one.
    t.press(KeyCode::Backspace);
    assert!(at_box(&mut t).1.starts_with("Shell · "));
    t.write("make test");
    assert_eq!(at_box(&mut t).0, "make test");
    assert_eq!(t.s.editor.text(), "!make test");
    t.press(KeyCode::Enter);
    assert_eq!(ran(&t), Some(("make test".into(), true)));
    assert!(at_box(&mut t).1.starts_with("Chat · "));
    // From the history it comes back as it was.
    t.press(KeyCode::Up);
    assert_eq!(at_box(&mut t).0, "make test");
    assert!(at_box(&mut t).1.starts_with("Shell · "));
    t.key(KeyCode::Home, KeyModifiers::NONE);
    t.write("!");
    assert_eq!(at_box(&mut t).0, "make test");
    t.press(KeyCode::Enter);
    assert_eq!(ran(&t), Some(("make test".into(), false)));
}

#[test]
fn escape_leaves_the_mode_and_keeps_the_text() {
    let mut t = T::new();
    t.write("!");
    t.press(KeyCode::Enter);
    assert!(
        at_box(&mut t).1.starts_with("Shell · "),
        "nothing to run yet"
    );
    t.press(KeyCode::Esc);
    assert_eq!((t.s.editor.text(), t.s.chat.hints()), ("", false));
    t.write("!!cargo test");
    t.press(KeyCode::Esc);
    assert_eq!(at_box(&mut t).0, "cargo test");
    assert!(at_box(&mut t).1.starts_with("Chat · "));
    // From here on it is a message like others.
    t.press(KeyCode::Esc);
    assert!(t.s.chat.hints());
    t.press(KeyCode::Esc);
    assert_eq!(t.s.editor.text(), "");
    // While the model works Escape leaves the mode first, and only then stops it.
    t.on(Event::Busy);
    t.write("!ls");
    assert!(!at_box(&mut t).1.contains("Esc stops"));
    t.press(KeyCode::Esc);
    let stops = |t: &T| t.asked.iter().any(|(_, v)| v["command"] == json!("abort"));
    assert_eq!((t.s.editor.text(), stops(&t)), ("ls", false));
    assert!(at_box(&mut t).1.contains("Esc stops"));
    // Ctrl-C keeps the command for Up, and nothing of an empty box.
    t.ctrl('c');
    t.write("!");
    t.ctrl('c');
    assert_eq!(t.s.editor.text(), "");
    t.press(KeyCode::Up);
    assert_eq!(t.s.editor.text(), "ls");
}

#[test]
fn the_caret_stays_behind_the_mode() {
    let mut t = T::new();
    t.s.paste("!git log\n--oneline");
    assert!(at_box(&mut t).1.starts_with("Shell · "));
    assert_eq!(at_box(&mut t).0, "--oneline");
    t.press(KeyCode::Up);
    for key in [KeyCode::Home, KeyCode::Left] {
        t.press(key);
        assert_eq!(t.s.editor.caret(), 1, "{key:?}");
    }
    for key in [KeyCode::Left, KeyCode::Right, KeyCode::Left] {
        t.key(key, KeyModifiers::CONTROL);
    }
    assert_eq!(t.s.editor.caret(), 1);
    t.draw();
    // A click on the first letter goes in front of it, and one on the third there.
    let (row, col) = (t.s.input.row as u16, t.s.input.col as u16);
    t.click(col, row);
    assert_eq!(t.s.editor.caret(), 1);
    t.click(col + 4, row);
    assert_eq!(t.s.editor.caret(), 5);
    t.ctrl('u');
    assert_eq!(t.s.editor.text(), "!log\n--oneline");
    t.ctrl('u');
    assert_eq!(t.s.editor.text(), "log\n--oneline");
    t.ctrl('y');
    assert_eq!(t.s.editor.text(), "git log\n--oneline");
    t.press(KeyCode::Home);
    t.write("!");
    t.ctrl('w');
    assert_eq!(t.s.editor.text(), "git log\n--oneline");
    // What brought it back to that brings the mode back too.
    t.ctrl('_');
    assert!(at_box(&mut t).1.starts_with("Shell · "));
}

#[test]
fn setting_a_command_aside_keeps_its_mode() {
    let mut t = T::new();
    t.write("!!make");
    t.ctrl('s');
    assert!(at_box(&mut t).1.starts_with("Chat · ") || t.s.editor.is_empty());
    t.ctrl('s');
    t.s.chat.now += 10_000;
    assert_eq!(at_box(&mut t).0, "make");
    assert!(at_box(&mut t).1.starts_with("Shell, kept from the model"));
    // A message that an editor had goes the same way.
    t.s.chat.fill_edited("!make test");
    t.s.take_draft();
    assert_eq!(at_box(&mut t).0, "make test");
    assert!(at_box(&mut t).1.starts_with("Shell · "));
}

/// The file goes into the command as the shell takes it.
#[test]
fn files_are_completed_in_a_command() {
    let mut t = T::new();
    t.write("!wc @cart");
    t.serve();
    t.write(".");
    assert!(at_box(&mut t).1.starts_with("Shell · "));
    t.press(KeyCode::Tab);
    assert_eq!(t.s.editor.text(), "!wc src/cart.rs ");
    assert_eq!(at_box(&mut t).0, "wc src/cart.rs");
}

#[test]
fn vims_keys_leave_the_mode_alone() {
    let mut t = T::new();
    vim(&mut t);
    t.write("!make test");
    t.press(KeyCode::Esc);
    assert_eq!((t.s.vim.normal, t.s.editor.text()), (true, "!make test"));
    t.write("0db");
    assert_eq!(t.s.editor.text(), "!make test");
    t.write("dd");
    assert_eq!(t.s.editor.text(), "!");
    t.write("cc");
    assert_eq!(t.s.editor.text(), "!");
    t.write("ls");
    t.press(KeyCode::Esc);
    t.press(KeyCode::Esc);
    assert_eq!(t.s.editor.text(), "ls");
    // An empty box has nothing to leave first.
    t.write("ddi!");
    t.press(KeyCode::Esc);
    assert_eq!(t.s.editor.text(), "");
}

/// A question sets the command aside, and lets one be written all the same.
#[test]
fn a_command_and_a_question() {
    let mut t = T::new();
    t.write("!ls");
    t.all([
        Event::Busy,
        Event::question("q", "Which?", [Choice::new("A", ""), Choice::new("B", "")]),
    ]);
    t.serve();
    t.s.chat.now += 5000;
    t.write("!");
    let under = at_box(&mut t).1;
    assert!(
        under.starts_with("Shell · Asks first · A question waits"),
        "{under}"
    );
    t.press(KeyCode::Esc);
    assert_eq!((t.s.editor.text(), t.s.chat.questions.len()), ("", 1));
    // What goes with an answer may begin with a blank and a mark, and shows as it is.
    t.s.chat.now += 5000;
    t.write("x");
    t.press(KeyCode::Home);
    t.write(" !");
    assert!(t.rows().iter().any(|r| r.contains("›  !x")));
    // Once the question is gone the command is there again.
    t.press(KeyCode::Esc);
    t.serve();
    t.press(KeyCode::Esc);
    t.serve();
    let (said, under) = at_box(&mut t);
    assert!(
        said == "ls" && under.starts_with("Shell · "),
        "{said} {under}"
    );
}

#[test]
fn the_mode_of_the_model_can_be_changed_meanwhile() {
    let mut t = T::new();
    t.write("!ls");
    t.press(KeyCode::BackTab);
    assert!(
        t.rows()
            .iter()
            .any(|r| r.contains("The model's mode: plan"))
    );
    assert_eq!(t.s.editor.text(), "!ls");
}
