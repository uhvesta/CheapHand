use super::*;

fn shells(t: &mut T) -> Vec<Value> {
    let asks = t.asks().into_iter();
    asks.filter(|(m, _)| m == "session.shell")
        .map(|a| a.1)
        .collect()
}

#[test]
fn marks_at_the_begin_are_a_mode() {
    let of = |s| Shell::of(s).map(|s| (s.kept, s.begins));
    assert_eq!(of("ls !"), None);
    assert_eq!(of("!ls"), Some((false, 1)));
    assert_eq!(of("  !!ls"), Some((true, 4)));
    assert_eq!(of("!!! grep x"), Some((true, 2)));
    assert_eq!(of("! !x"), Some((false, 1)));
}

/// What is sent, and what the history has, is as it is written.
#[test]
fn a_mode_changes_nothing_of_what_runs() {
    let mut t = T::new();
    for (line, command, share) in [("!make", "make", true), ("!!make x", "make x", false)] {
        t.0.typed(line, line.len());
        assert_eq!(t.0.shell().map(|s| s.kept), Some(!share));
        t.0.submit(false);
        assert_eq!(t.0.shell(), None);
        let ran = shells(&mut t);
        assert_eq!(
            (&ran[0]["command"], &ran[0]["share"]),
            (&json!(command), &json!(share))
        );
        assert!(t.0.recall(true));
        assert_eq!(t.0.draft(), line);
        t.0.typed("", 0);
    }
    // There is nothing to run yet.
    t.0.typed("!! ", 3);
    t.0.submit(false);
    assert_eq!((t.0.draft(), t.0.is_blank()), ("!! ", true));
    assert!(shells(&mut t).is_empty());
}

#[test]
fn escape_leaves_it_and_keeps_the_text() {
    let mut t = T::new();
    t.on(Event::Busy);
    for (line, left) in [("!ls", "ls"), ("!! ! grep x", "grep x"), ("!", "")] {
        t.0.typed(line, line.len());
        t.0.escape();
        assert_eq!((t.0.draft(), t.0.shell()), (left, None));
        assert!(t.0.effects().contains(&Effect::Draft(left.into())));
    }
    // It stopped nothing. The next one does.
    assert!(t.asks().is_empty());
    t.0.escape();
    assert_eq!(t.asks().len(), 1);
}

/// A sub-agent has no commands of the user's, and there it stays text.
#[test]
fn there_is_none_with_a_sub_agent() {
    let mut t = T::new();
    t.0.of_agent = true;
    t.0.typed("!ls", 3);
    assert_eq!((t.0.shell(), t.0.is_blank()), (None, false));
}

#[test]
fn a_path_goes_into_a_command_as_the_shell_takes_it() {
    let mut t = T::new();
    t.0.typed("!@", 2);
    t.asks();
    let files = json!({"files": ["src/a.rs", "my notes/it's.md"]});
    t.0.answered(
        Ask::Files {
            cwd: "/home/me/shop".into(),
        },
        Ok(files),
    );
    for (typed, want) in [
        ("!@a.rs", "!src/a.rs "),
        ("!!wc @notes", "!!wc 'my notes/it'\\''s.md' "),
        ("@a.rs", "@src/a.rs "),
    ] {
        t.0.typed(typed, typed.len());
        t.0.complete();
        assert_eq!(t.0.draft(), want);
    }
    // No skill is offered for a path.
    t.0.folder.skills = vec![Kept {
        name: "usr".into(),
        ..Kept::default()
    }];
    t.0.typed("!ls /us", 7);
    assert!(t.0.menu.is_none());
    t.0.typed("ls /us", 6);
    assert!(t.0.menu.is_some());
}
