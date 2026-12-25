//! Whole windows, driven by plain events and keys, and compared with `screens.txt`. After a change
//! that is meant, `UPDATE_SCREENS=1 cargo test -p cheaphand-tui` writes that file anew; read its
//! diff before you commit it.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Mutex;

use cheaphand_protocol::{
    AgentMode, Choice, ContextPart, Event, FileChange, GoalState, Happened, ModelInfo, OpenSession,
    Permissions, Queued, SettingKind, SettingView, SettingsView,
};
use cheaphand_view::{Ask, Chat, Effect};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use serde_json::json;

use crate::screen::Screen;
use crate::theme::Theme;

const S: &str = "s1";

struct T {
    s: Screen,
    size: (u16, u16),
    copied: Vec<String>,
    asked: Vec<(String, serde_json::Value)>,
}

fn setting(key: &str, value: &str, about: &str) -> SettingView {
    SettingView {
        key: key.into(),
        kind: SettingKind::Text,
        value: value.into(),
        default: String::new(),
        set: !value.is_empty(),
        choices: Vec::new(),
        about: about.into(),
    }
}

impl T {
    /// A setting as the server gives it.
    fn set(&mut self, key: &str, value: &str) {
        let settings = vec![setting(key, value, "")];
        let v = SettingsView {
            path: "/c.json".into(),
            settings,
        };
        let v = serde_json::to_value(v).unwrap();
        self.s.chat.answered(Ask::Settings { show: false }, Ok(v));
    }

    fn new() -> Self {
        let mut c = Chat::new("/home/me/shop", "/home/me", OpenSession::default());
        c.now = 10_000;
        c.keys_help = "The keys.";
        c.open("");
        let mut t = Self {
            s: Screen::new(c, Theme::dark(true)),
            size: (72, 24),
            copied: Vec::new(),
            asked: Vec::new(),
        };
        t.on(Event::Ready {
            model: "gpt-x".into(),
            effort: "high".into(),
            cwd: "/home/me/shop".into(),
            resumed: false,
            mode: AgentMode::Chat,
            permissions: Permissions::Ask,
        });
        t.serve();
        t.on(Event::Usage {
            millicredits: 0,
            context: 12_300,
            limit: 200_000,
            compact_at: 160_000,
            input: 0,
            output: 0,
            cached: 0,
        });
        t
    }

    fn serve(&mut self) {
        for e in self.s.effects() {
            match e {
                Effect::Copy(t) => self.copied.push(t),
                Effect::Ask(a) => {
                    let v = match &a {
                        Ask::Open(_) => json!({"session": S}),
                        Ask::Folder { .. } => json!({"trusted": true}),
                        Ask::Files { .. } => {
                            json!({"files": ["src/cart.rs", "src/card.rs", "README.md"]})
                        }
                        Ask::Settings { .. } | Ask::Set { .. } => {
                            serde_json::to_value(SettingsView {
                                path: "/c.json".into(),
                                settings: vec![
                                    setting("model", "", "The model new sessions use."),
                                    setting("compact_at", "60%", "How full the context may get before it is summarized: a share such as 60%, or tokens such as 400k."),
                                    setting("theme", "auto", "The colors."),
                                ],
                            })
                            .unwrap()
                        }
                        _ => json!({}),
                    };
                    self.asked.push(a.request());
                    self.s.chat.answered(a, Ok(v));
                }
                _ => {}
            }
        }
    }

    fn on(&mut self, e: Event) {
        self.s.chat.happened(S, e.into());
    }

    fn by(&mut self, agent: &str, event: Event) {
        let agent = Some(agent.to_owned());
        self.s.chat.happened(S, Happened { agent, event });
    }

    fn all(&mut self, es: impl IntoIterator<Item = Event>) {
        for e in es {
            self.on(e);
        }
    }

    fn press(&mut self, code: KeyCode) {
        self.key(code, KeyModifiers::NONE);
    }

    fn key(&mut self, code: KeyCode, m: KeyModifiers) {
        self.s.key(KeyEvent::new(code, m));
        self.serve();
        self.draw();
    }

    fn ctrl(&mut self, c: char) {
        self.key(KeyCode::Char(c), KeyModifiers::CONTROL);
    }

    fn write(&mut self, text: &str) {
        for c in text.chars() {
            self.press(KeyCode::Char(c));
        }
    }

    fn say(&mut self, text: &str) {
        self.write(text);
        self.press(KeyCode::Enter);
    }

    fn mouse(&mut self, kind: MouseEventKind, column: u16, row: u16) {
        self.s.mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
        self.serve();
        self.draw();
    }

    fn click(&mut self, column: u16, row: u16) {
        self.mouse(MouseEventKind::Down(MouseButton::Left), column, row);
        self.mouse(MouseEventKind::Up(MouseButton::Left), column, row);
    }

    fn draw(&mut self) -> Buffer {
        let mut b = Buffer::empty(Rect::new(0, 0, self.size.0, self.size.1));
        if let Some(p) = self.s.draw(&mut b) {
            assert!(p.x < self.size.0 && p.y < self.size.1, "{p:?}");
        }
        b
    }

    fn rows(&mut self) -> Vec<String> {
        let b = self.draw();
        (0..self.size.1)
            .map(|y| {
                let mut row = String::new();
                let mut skip = 0;
                for x in 0..self.size.0 {
                    let c = b[(x, y)].symbol();
                    if skip > 0 {
                        skip -= 1;
                        continue;
                    }
                    skip = crate::line::width_of(c).saturating_sub(1);
                    row.push_str(c);
                }
                row.trim_end().to_owned()
            })
            .collect()
    }

    fn row_with(&mut self, text: &str) -> u16 {
        let rows = self.rows();
        let at = rows.iter().position(|r| r.contains(text));
        at.unwrap_or_else(|| panic!("{text:?} isn't in\n{}", rows.join("\n"))) as u16
    }

    /// Compares the window with the one kept under this name.
    fn check(&mut self, name: &str) {
        let now = self.rows().join("\n");
        let kept = screens();
        if std::env::var_os("UPDATE_SCREENS").is_some() {
            return update(name, &now);
        }
        let was = kept.get(name).map_or("", String::as_str);
        assert!(
            was == now,
            "the window {name:?} is another one now.\n--- it was\n{was}\n--- it is\n{now}"
        );
    }
}

const MARK: &str = "=== ";

fn screens() -> BTreeMap<String, String> {
    let all = include_str!("screens.txt");
    let parts = all.split(MARK).filter_map(|p| p.split_once('\n'));
    parts
        .map(|(n, t)| (n.to_owned(), t.trim_end_matches('\n').to_owned()))
        .collect()
}

fn update(name: &str, now: &str) {
    static ALL: Mutex<Option<BTreeMap<String, String>>> = Mutex::new(None);
    let mut held = ALL.lock().unwrap();
    let all = held.get_or_insert_default();
    all.insert(name.to_owned(), now.trim_end_matches('\n').to_owned());
    let mut out = String::new();
    for (n, t) in &*all {
        let _ = writeln!(out, "{MARK}{n}\n{t}\n");
    }
    std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/src/screens.txt"), out).unwrap();
}

fn bash(id: &str, args: &str) -> Event {
    Event::ToolStart {
        id: id.into(),
        tool: "bash".into(),
        args: args.into(),
    }
}

fn end(id: &str, ok: bool, output: &str, ms: u64) -> Event {
    Event::ToolEnd {
        id: id.into(),
        ok,
        output: output.into(),
        ms,
    }
}

fn a_task(t: &mut T) {
    let output: Vec<_> = (1..=30)
        .map(|i| format!("test cart::case_{i} ... ok"))
        .collect();
    t.all([
        Event::Title { text: "Fix the cart total".into() },
        Event::Busy,
        Event::User { text: "The cart total is wrong when a coupon is used. Fix it and run the tests.".into() },
        Event::Thinking { text: "**Looking at the cart**\n\nThe total is computed in cart.rs.".into() },
        bash("a", "rg -n total src"),
        end("a", true, "src/cart.rs:12:    let total = sum - coupon;\nexit 0", 40),
        bash("b", "cargo test"),
        end("b", true, &format!("{}\nexit 0", output.join("\n")), 4200),
        Event::Answer { text: "The coupon was taken off **twice**. It is fixed in `src/cart.rs`:\n\n```rust\n// Once is enough.\nlet total = sum - coupon;\n```\n\n- 30 tests pass\n- the rounding stays as it was".into() },
        Event::Changed { turn: "t1".into(), files: vec![FileChange { path: "src/cart.rs".into(), kind: "changed".into(), add: 1, del: 2, mine: false }] },
        Event::Idle { aborted: false },
    ]);
}

#[test]
fn a_new_session() {
    let mut t = T::new();
    t.check("new session");
    t.write("/co");
    t.check("commands");
    t.press(KeyCode::Esc);
    t.press(KeyCode::Backspace);
    t.press(KeyCode::Backspace);
    t.press(KeyCode::Backspace);
    t.write("look at @ca");
    t.check("files");
    t.press(KeyCode::Tab);
    assert_eq!(t.s.editor.text(), "look at @src/cart.rs ");
}

#[test]
fn a_task_from_begin_to_end() {
    let mut t = T::new();
    t.size.1 = 32;
    a_task(&mut t);
    t.check("a task");
    let row = t.row_with("cargo test");
    t.click(6, row);
    t.row_with("case_1 ... ok");
    t.click(6, row);
    t.press(KeyCode::Tab);
    assert_eq!(t.s.cursor, Some(6));
    t.press(KeyCode::Enter);
    assert_eq!(t.asked.last().unwrap().0, "session.diff");
    t.on(Event::Diff {
        turn: "t1".into(),
        text: "diff --git a/src/cart.rs b/src/cart.rs\nindex 1..2 100644\n--- a/src/cart.rs\n+++ b/src/cart.rs\n@@ -10,4 +10,3 @@\n fn total() {\n-    let sum = sum - coupon;\n-    let total = sum - coupon;\n+    let total = sum - coupon;\n".into(),
    });
    t.check("a diff");
    t.size = (44, 20);
    t.check("a diff in a narrow window");
}

#[test]
fn a_command_that_waits() {
    let mut t = T::new();
    t.all([
        Event::Busy,
        Event::User {
            text: "Clean up".into(),
        },
        bash("a", "rm -rf build && git push origin main"),
        Event::Permission {
            id: "q".into(),
            call: "a".into(),
            tool: "bash".into(),
            detail: "rm -rf build && git push origin main".into(),
            why: "It pushes to a remote.".into(),
            suggest: vec!["bash(rm:*)".into(), "bash(git push:*)".into()],
        },
    ]);
    t.check("a permission");
    t.s.chat.now += 1000;
    t.press(KeyCode::Down);
    t.check("a permission, the second answer");
    // What is typed doesn't answer it once there is a word in the box.
    t.write("Do not");
    assert_eq!(t.s.chat.questions.len(), 1);
    t.press(KeyCode::Enter);
    assert_eq!(t.asked.last().unwrap().1["feedback"], "Do not");
    t.check("a refusal");
}

#[test]
fn every_answer_is_in_view_in_a_small_window() {
    let mut t = T::new();
    let long: Vec<_> = (0..40).map(|i| format!("echo {i}")).collect();
    t.all([
        bash("a", &long.join("\n")),
        Event::Permission {
            id: "q".into(),
            call: "a".into(),
            tool: "bash".into(),
            detail: long.join("\n"),
            why: String::new(),
            suggest: vec!["bash(echo:*)".into()],
        },
    ]);
    t.size = (40, 16);
    t.check("a long command in a small window");
    t.s.chat.now += 1000;
    let row = t.row_with("n No");
    t.click(4, row);
    assert_eq!(t.asked.last().unwrap().1["decision"], "deny");
}

#[test]
fn a_question_of_the_models() {
    let mut t = T::new();
    let choice = |label: &str, about: &str| Choice {
        label: label.into(),
        about: about.into(),
    };
    t.all([
        Event::Busy,
        Event::Question {
            id: "q".into(),
            text: "Which database should the shop use?".into(),
            choices: vec![
                choice("SQLite", "one file, nothing to run"),
                choice("Postgres", "for more than one server"),
            ],
        },
    ]);
    t.check("a question");
    t.s.chat.now += 1000;
    t.press(KeyCode::Char('2'));
    assert_eq!(t.asked.last().unwrap().1["text"], "Postgres");
}

#[test]
fn modes_goals_and_the_queue_are_in_view() {
    let mut t = T::new();
    t.all([
        Event::Mode {
            mode: AgentMode::Autopilot,
            permissions: Permissions::All,
        },
        Event::Goal {
            text: "all tests pass".into(),
            state: GoalState::On,
            turns: 2,
            why: String::new(),
        },
        Event::Busy,
        Event::Queue {
            list: vec![Queued {
                id: 1,
                text: "then write the changelog".into(),
            }],
        },
    ]);
    t.s.chat.now += 65_000;
    t.check("autopilot with a goal");
    t.press(KeyCode::Up);
    assert_eq!(t.s.editor.text(), "then write the changelog");
}

#[test]
fn a_sub_agent_at_work() {
    let mut t = T::new();
    t.all([
        Event::Busy,
        Event::ToolStart {
            id: "a".into(),
            tool: "agent".into(),
            args: "Find where the total is computed".into(),
        },
    ]);
    for i in 0..6 {
        let id = format!("s{i}");
        t.by("a", bash(&id, &format!("rg -n 'total {i}' src")));
        t.by("a", end(&id, i != 4, "x", 1));
    }
    t.check("a sub-agent");
    t.on(end(
        "a",
        true,
        "In src/cart.rs, line 12.\nagent done, 6 commands",
        12_000,
    ));
    t.check("a sub-agent that is done");
}

#[test]
fn a_sub_agent_with_one_of_its_own() {
    let mut t = T::new();
    let agent = |id: &str, task: &str| Event::ToolStart {
        id: id.into(),
        tool: "agent".into(),
        args: task.into(),
    };
    t.all([Event::Busy, agent("a", "Check every price")]);
    t.by("a", bash("s1", "ls src"));
    t.by("a", end("s1", true, "cart.rs", 1));
    t.by("a", agent("b", "Check the prices in src/cart.rs"));
    t.by("b", bash("s2", "sed -i s/1/2/ src/cart.rs"));
    t.by(
        "b",
        Event::Permission {
            id: "q".into(),
            call: "s2".into(),
            tool: "bash".into(),
            detail: "sed -i s/1/2/ src/cart.rs".into(),
            why: String::new(),
            suggest: Vec::new(),
        },
    );
    t.check("a sub-agent of a sub-agent asks");
}

#[test]
fn files_that_are_read_and_changed() {
    let mut t = T::new();
    let start = |id: &str, tool: &str, args: &str| Event::ToolStart {
        id: id.into(),
        tool: tool.into(),
        args: args.into(),
    };
    let change = "@@ -10,4 +10,3 @@\n fn total() {\n-    let sum = sum - coupon;\n-    let total = sum - coupon;\n+    let total = sum - coupon;\n }\n";
    t.all([
        Event::Busy,
        start("1", "read", "src/cart.rs, lines 1 to 40"),
        end("1", true, "fn a() {}\nfn b() {}\n", 1),
        start("2", "edit", "src/cart.rs"),
    ]);
    t.on(Event::Permission {
        id: "q".into(),
        call: "2".into(),
        tool: "edit".into(),
        detail: format!("src/cart.rs\n{change}"),
        why: String::new(),
        suggest: vec!["edit".into()],
    });
    t.check("a change to a file is asked about");
    t.on(Event::Settled {
        id: "q".into(),
        allowed: true,
    });
    let long: String = (1..30).map(|n| format!("+line {n}\n")).collect();
    t.all([
        end("2", true, change, 1),
        start("3", "write", "notes.md"),
        end("3", true, &format!("@@ -0,0 +1,29 @@\n{long}"), 1),
        start("4", "edit", "src/none.rs"),
        end("4", false, "edit: there is no file src/none.rs", 1),
    ]);
    t.check("files that were read and changed");
}

#[test]
fn what_was_done_is_folded() {
    let mut t = T::new();
    let read = |id: &str, tool: &str, args: &str| {
        let start = Event::ToolStart {
            id: id.into(),
            tool: tool.into(),
            args: args.into(),
        };
        [start, end(id, true, "fn a() {}\nfn b() {}\nexit 0", 3)]
    };
    t.on(Event::Busy);
    t.all(read("1", "read", "src/cart.rs, lines 1 to 40"));
    t.all(read("2", "bash", "cat src/coupon.rs"));
    t.all(read("3", "read", "src/cart.rs, from line 40"));
    t.all([
        bash("4", "cat src/none.rs"),
        end(
            "4",
            false,
            "cat: src/none.rs: No such file or directory\nexit 1",
            2,
        ),
        bash("5", "sed -i 's/a/b/' src/cart.rs"),
        end("5", true, "exit 0", 2),
        bash("6", "cargo test -q 2>&1 | tail -30"),
        end("6", true, "one\ntwo\nthree\nexit 0", 61_000),
        bash("7", "git rev-parse --short HEAD"),
        end("7", true, "0139b5f\nexit 0", 4),
        bash("8", "npm run build"),
    ]);
    t.check("what was done, folded");

    // The line that three share comes apart, and then one of them opens. What is above stays.
    let y = t.row_with("Read src/cart.rs");
    t.click(4, y);
    assert_eq!(t.row_with("Read src/cart.rs, lines 1 to 40"), y);
    let y = t.row_with("Read src/coupon.rs");
    t.click(4, y);
    assert_eq!(t.row_with("cat src/coupon.rs"), y);
    t.check("a file that was read, opened");
    t.click(4, y);
    assert_eq!(t.row_with("Read src/coupon.rs"), y);

    // Ctrl-O opens everything, and the second one folds it all again.
    t.ctrl('o');
    t.row_with("three");
    t.ctrl('o');
    t.row_with("Read src/cart.rs, src/coupon.rs  2 files");
}

#[test]
fn how_much_shows_is_a_setting() {
    let mut t = T::new();
    a_task(&mut t);
    let shows = |t: &mut T, text: &str| t.rows().iter().any(|r| r.contains(text));
    assert!(!shows(&mut t, "case_30"));
    t.set("details", "some");
    assert!(shows(&mut t, "case_30") && !shows(&mut t, "case_2 "));
    t.set("details", "all");
    t.draw();
    t.s.scroll(12, true);
    assert!(shows(&mut t, "case_25 "));
}

#[test]
fn settings_and_models() {
    let mut t = T::new();
    t.say("/settings");
    t.press(KeyCode::Down);
    t.check("settings");
    t.write("the");
    t.check("settings, looked through");
    t.press(KeyCode::Esc);
    t.on(Event::Models {
        list: vec![
            ModelInfo {
                id: "gpt-x".into(),
                name: "GPT X".into(),
                context: 200_000,
                cost: "1x".into(),
                long: 1_000_000,
                ..ModelInfo::default()
            },
            ModelInfo {
                id: "tiny".into(),
                name: "Tiny".into(),
                context: 64_000,
                cost: "0.33x".into(),
                off: true,
                ..ModelInfo::default()
            },
        ],
    });
    t.check("models");
}

#[test]
fn what_fills_the_context() {
    let mut t = T::new();
    let part = |name: &str, tokens| ContextPart {
        name: name.into(),
        tokens,
    };
    t.on(Event::Context {
        parts: vec![
            part("System prompt", 900),
            part("Tools", 1_200),
            part("Messages", 10_200),
        ],
        limit: 200_000,
        compact_at: 160_000,
        profile: "full".into(),
    });
    t.check("context");
}

#[test]
fn text_is_selected_with_its_wrapped_lines_whole() {
    let mut t = T::new();
    t.size = (30, 20);
    t.all([
        Event::User { text: "go".into() },
        Event::Answer {
            text: "one two three four five six seven eight nine ten\n\n    code  here".into(),
        },
    ]);
    let (a, b) = (t.row_with("one two"), t.row_with("code  here"));
    t.mouse(MouseEventKind::Down(MouseButton::Left), 0, a);
    t.mouse(MouseEventKind::Drag(MouseButton::Left), 29, b);
    t.check("a selection");
    t.mouse(MouseEventKind::Up(MouseButton::Left), 29, b);
    assert_eq!(
        t.copied,
        ["one two three four five six seven eight nine ten\n\ncode  here"]
    );
    // A plain click copies nothing.
    t.click(3, a);
    assert_eq!(t.copied.len(), 1);
    t.ctrl('y');
    assert!(t.copied[1].starts_with("one two"));
}

#[test]
fn what_is_read_stays_in_view_while_more_comes() {
    let mut t = T::new();
    let text: Vec<_> = (0..60).map(|i| format!("Line {i} of it.\n")).collect();
    t.on(Event::Answer {
        text: text.join("\n"),
    });
    t.draw();
    t.mouse(MouseEventKind::ScrollUp, 3, 3);
    let before = t.rows()[..10].to_vec();
    for i in 0..5 {
        t.on(Event::Delta {
            text: format!("More {i}\n\n"),
        });
        assert_eq!(t.rows()[..10], before);
    }
    t.row_with("new text below");
    t.press(KeyCode::End);
    t.row_with("More 4");
    assert_eq!(t.s.up, 0);
    // Folding keeps the first line of what is folded in place.
    t.on(bash("a", "seq 40"));
    let out: Vec<_> = (1..=40).map(|i| i.to_string()).collect();
    t.on(end("a", true, &format!("{}\nexit 0", out.join("\n")), 1));
    let row = t.row_with("$ seq 40");
    t.click(4, row);
    assert_eq!(t.row_with("$ seq 40"), row);
    t.click(4, row);
    assert_eq!(t.row_with("$ seq 40"), row);
}

#[test]
fn a_search_marks_what_it_finds() {
    let mut t = T::new();
    a_task(&mut t);
    t.say("/find case_3");
    // It is in the folded part of the output, which opens.
    let row = t.row_with("case_30");
    let marked = |t: &mut T, row| {
        let b = t.draw();
        (0..72)
            .filter(|x| {
                b[(*x, row)]
                    .modifier
                    .contains(ratatui_core::style::Modifier::REVERSED)
            })
            .count()
    };
    assert_eq!(marked(&mut t, row), 6);
    t.ctrl('f');
    let row = t.row_with("case_3 ");
    assert_eq!(marked(&mut t, row), 6);
}

#[test]
fn long_texts_are_written_in_the_box() {
    let mut t = T::new();
    t.write("one");
    t.key(KeyCode::Enter, KeyModifiers::SHIFT);
    t.write("two\\");
    t.press(KeyCode::Enter);
    t.s.paste(
        "three\r\nfour five six seven eight nine ten eleven twelve thirteen fourteen fifteen",
    );
    t.check("a long message");
    t.press(KeyCode::Enter);
    let text = t.asked.last().unwrap().1["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(text.starts_with("one\ntwo\nthree\nfour five") && t.s.editor.is_empty());
}

/// Presses keys, clicks and lets things happen at random, and only asks that nothing breaks.
#[test]
fn nothing_breaks_it() {
    let mut seed = 42_u64;
    let mut next = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let keys = [
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::Enter,
        KeyCode::Tab,
        KeyCode::Esc,
        KeyCode::Backspace,
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::End,
        KeyCode::Home,
        KeyCode::BackTab,
        KeyCode::Delete,
    ];
    let texts = [
        "/",
        "@",
        "y",
        "a",
        "日本",
        "/find a",
        "/settings",
        "/help",
        "x\ny",
        " ",
        "👩‍💻",
        "/copy code",
        "/fork",
    ];
    for round in 0..12 {
        let mut t = T::new();
        for step in 0..500_u64 {
            t.s.chat.now += next(400);
            match next(24) {
                0..6 => t.press(keys[next(keys.len() as u64) as usize]),
                6 | 7 => t.s.paste(texts[next(texts.len() as u64) as usize]),
                8 | 9 => {
                    let all = "oyfrkuwpqb";
                    let c = all.as_bytes()[next(all.len() as u64) as usize] as char;
                    t.ctrl(c);
                }
                10 | 11 => {
                    let (x, y) = (next(80) as u16, next(30) as u16);
                    let kind = match next(5) {
                        0 => MouseEventKind::Down(MouseButton::Left),
                        1 => MouseEventKind::Drag(MouseButton::Left),
                        2 => MouseEventKind::Up(MouseButton::Left),
                        3 => MouseEventKind::ScrollUp,
                        _ => MouseEventKind::ScrollDown,
                    };
                    t.mouse(kind, x, y);
                }
                12 => t.size = (1 + next(100) as u16, 1 + next(40) as u16),
                13 => t.on(Event::Busy),
                14 => t.on(Event::Idle {
                    aborted: next(2) == 0,
                }),
                15 | 16 => t.on(Event::Delta {
                    text: "some **bold\n\n```\nx\n- a | b\n".into(),
                }),
                17 => t.on(Event::User {
                    text: "do it".into(),
                }),
                18 => t.on(bash(&format!("c{step}"), "ls\n\tx\u{1b}[31m")),
                19 => t.on(end(
                    &format!("c{}", step.saturating_sub(next(9))),
                    next(2) == 0,
                    "a\nb\nexit 0",
                    5000,
                )),
                20 => t.on(Event::Permission {
                    id: format!("q{step}"),
                    call: format!("c{}", step.saturating_sub(1)),
                    tool: "bash".into(),
                    detail: "ls 日本語 ".repeat(next(90) as usize),
                    why: "why".into(),
                    suggest: vec!["bash(ls:*)".into()],
                }),
                21 => t.on(Event::Settled {
                    id: format!("q{}", step.saturating_sub(next(9))),
                    allowed: true,
                }),
                22 => t.on(Event::Models {
                    list: vec![ModelInfo {
                        id: "m".into(),
                        ..ModelInfo::default()
                    }],
                }),
                _ => t.on(Event::Compacted {
                    before: 9,
                    after: 1,
                    summary: "# s".into(),
                }),
            }
            t.serve();
            t.draw();
            assert!(
                t.size.0 < 10 || t.size.1 < 6 || t.s.up <= t.s.total,
                "round {round} step {step}"
            );
        }
    }
}

#[test]
fn the_message_box_takes_vims_keys_where_they_are_wanted() {
    let mut t = T::new();
    let settings = SettingsView {
        path: String::new(),
        settings: vec![setting("editor_mode", "vim", "")],
    };
    let ask = Ask::Settings { show: false };
    t.s.chat
        .answered(ask, Ok(serde_json::to_value(settings).unwrap()));
    t.write("one two");
    t.press(KeyCode::Esc);
    t.s.status = Some("on main, 2 changed".into());
    t.check("vim's normal mode, and a status line of the user's own");
    t.write("0dw");
    assert_eq!(t.s.editor.text(), "two");
    // What is sent leaves it ready for the next message.
    t.press(KeyCode::Enter);
    t.write("next");
    assert_eq!(t.s.editor.text(), "next");
    // An empty box in normal mode still answers a question.
    t.press(KeyCode::Esc);
    t.write("dd");
    t.on(Event::Permission {
        id: "p".into(),
        call: String::new(),
        tool: "bash".into(),
        detail: "rm x".into(),
        why: String::new(),
        suggest: vec![],
    });
    t.draw();
    t.s.chat.now += 5000;
    t.press(KeyCode::Char('y'));
    assert!(
        t.asked.iter().any(|(m, _)| m == "session.answer"),
        "{:?}",
        t.asked
    );
}

/// The best of several tries, since other programs run here too.
fn fastest(mut f: impl FnMut()) -> std::time::Duration {
    let tries = (0..30).map(|_| {
        let from = std::time::Instant::now();
        f();
        from.elapsed()
    });
    tries.min().unwrap()
}

#[test]
fn a_piece_of_a_long_answer_costs_no_more_than_one_of_a_short() {
    let answer = |paragraphs: usize| {
        let mut t = T::new();
        let text = "Some **words** about `it`, and then a few more of them.\n\n";
        t.on(Event::Delta {
            text: text.repeat(paragraphs),
        });
        t.draw();
        t
    };
    let piece = |t: &mut T| {
        fastest(|| {
            t.on(Event::Delta {
                text: "more ".into(),
            });
            t.draw();
        })
    };
    let (short, long) = (piece(&mut answer(20)), piece(&mut answer(4000)));
    assert!(long < short * 6, "{short:?} and {long:?}");
}

/// How long the window takes in a long session: `cargo test --release -p cheaphand-tui -- --ignored
/// --nocapture how_long`.
#[test]
#[ignore = "measures"]
fn how_long_it_takes() {
    let mut t = T::new();
    t.size = (120, 50);
    let timed = |name: &str, n: u32, f: &mut dyn FnMut(u32)| {
        let from = std::time::Instant::now();
        for i in 0..n {
            f(i);
        }
        println!("{name}: {:?}", from.elapsed() / n);
    };
    timed("add a turn and draw", 1000, &mut |i| {
        t.s.chat.now += 10;
        t.on(Event::User {
            text: format!("Turn {i}: fix the cart"),
        });
        t.on(bash(&format!("c{i}"), "cargo test --workspace"));
        t.on(end(
            &format!("c{i}"),
            true,
            &"a line of output\n".repeat(60),
            900,
        ));
        t.on(Event::Answer {
            text: "Fixed **it** in `cart.rs`.\n\n- one\n- two\n\n```rust\nlet x = 1;\n```\n"
                .repeat(4),
        });
        t.draw();
    });
    timed("draw with nothing new, 3,000 entries", 500, &mut |_| {
        t.draw();
    });
    timed("a piece of a long answer", 5000, &mut |i| {
        t.on(Event::Delta {
            text: if i % 40 == 0 {
                ".\n\nAnd ".into()
            } else {
                "more `words` ".into()
            },
        });
        t.draw();
    });
    timed("a line of output", 2000, &mut |i| {
        if i == 0 {
            t.on(bash("long", "make"));
        }
        t.on(Event::ToolOutput {
            id: "long".into(),
            text: format!("{i} compiling something\n"),
        });
        t.draw();
    });
    timed("a key", 1000, &mut |_| t.press(KeyCode::Char('x')));
    timed("scroll", 1000, &mut |i| {
        t.mouse(
            if i < 500 {
                MouseEventKind::ScrollUp
            } else {
                MouseEventKind::ScrollDown
            },
            3,
            3,
        )
    });
    timed("open everything", 2, &mut |_| t.ctrl('o'));
    timed("another width", 4, &mut |i| {
        t.size.0 = 100 + i as u16;
        t.draw();
    });
}
