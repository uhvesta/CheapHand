//! The tree of sessions and the inbox, with a stand-in for the server, compared with `screens.txt`.

use std::time::Instant;

use cheaphand_protocol::{
    About, AgentMode, AttachmentKind, Choice, OpenSession, Permissions, Review, Step, StepState,
};
use crossterm::event::KeyModifiers;
use serde_json::json;

use super::*;

struct T {
    p: Planner,
    both: Both,
    /// What the server has.
    all: Intents,
    sessions: Vec<SessionEntry>,
    /// Sessions that it says are at work when they are to be put away.
    busy: Vec<String>,
    asked: Vec<(String, Value)>,
    copied: Vec<String>,
    /// What there was to say in the conversation.
    said: Vec<String>,
    size: (u16, u16),
}

fn ready() -> Event {
    Event::Ready {
        model: "gpt-x".into(),
        effort: String::new(),
        cwd: "/home/me/shop".into(),
        resumed: false,
        mode: AgentMode::Chat,
        permissions: Permissions::Ask,
    }
}

impl T {
    fn new(all: Intents) -> Self {
        let mut c = Chat::new("/home/me/shop", "/home/me", OpenSession::default());
        c.now = 10_000;
        c.session = "main".into();
        let mut t = Self {
            p: Planner::new(BTreeMap::new()),
            both: Both::new(Screen::new(c, Theme::dark(true))),
            all,
            sessions: Vec::new(),
            busy: Vec::new(),
            asked: Vec::new(),
            copied: Vec::new(),
            said: Vec::new(),
            size: (72, 24),
        };
        t.p.set_now(10_000);
        t.serve();
        t
    }

    /// The tree in the pictures, opened.
    fn shop() -> Self {
        let mut t = Self::new(shop());
        t.sessions = sessions();
        t.wish(Wish::Show);
        t
    }

    /// `/intents` in the conversation.
    fn wish(&mut self, w: Wish) {
        self.p.wish(w, "main");
        self.serve();
    }

    fn serve(&mut self) {
        loop {
            let mut wants = self.p.wants(&mut self.both);
            for e in self.both.main.effects() {
                if let Effect::Ask(Ask::Close(s)) = &e
                    && self.p.goes_on(s)
                {
                    self.asked.push(("left".into(), json!(s)));
                } else if let Effect::Ask(a) = e {
                    self.of_main(a);
                    wants.push(Want::Say(String::new(), false));
                }
            }
            if wants.is_empty() {
                return;
            }
            for w in wants {
                match w {
                    Want::Copy(text) => self.copied.push(text),
                    Want::Say(text, _) => self.said.push(text),
                    Want::Ask(to) => self.answer(to),
                }
            }
        }
    }

    /// What the conversation asks for.
    fn of_main(&mut self, a: Ask) {
        let (method, v) = a.request();
        let answer = match &a {
            Ask::Open(o) => json!({"session": o.resume}),
            Ask::Settings { .. } => json!({"path": "", "settings": []}),
            _ => json!({}),
        };
        self.asked.push((format!("main {method}"), v));
        self.both.main.chat.answered(a, Ok(answer));
    }

    fn answer(&mut self, to: To) {
        let (method, v) = to.request();
        let before = self.all.clone();
        let mut opened = None;
        let id = v["session"].as_str().unwrap_or_default().to_owned();
        let answer = match method.as_str() {
            "intents.get" => Ok(json!(self.all)),
            "intents.add" => {
                let n: NewIntent = serde_json::from_value(v.clone()).unwrap();
                let id = format!("new-{}", self.all.intents.len());
                self.all.add(&id, n, 1).map(|()| json!({"session": id}))
            }
            "intents.change" => {
                let c: IntentChange = serde_json::from_value(v["change"].clone()).unwrap();
                self.all.change(&id, c, 1).map(|()| json!({}))
            }
            "intents.run" => {
                self.all.run = v["on"].as_bool().unwrap_or(self.all.run);
                self.all.at_once = v["at_once"].as_u64().unwrap_or(self.all.at_once);
                Ok(json!({}))
            }
            "intents.undo" => {
                if self.all.can_undo(&id) {
                    self.all.intents.retain(|i| !i.laid);
                    Ok(json!({"said": "Took back 2 drafts."}))
                } else {
                    Err("Nothing was laid out here that could be taken back.".to_owned())
                }
            }
            "session.list" => Ok(json!({"sessions": self.sessions})),
            "session.archive" if v["force"] != true && !self.busy.is_empty() => {
                Ok(json!({"sessions": [], "busy": self.busy}))
            }
            "session.archive" => {
                let away = self.all.family(&id);
                for i in &mut self.all.intents {
                    i.archived |= away.contains(&i.id);
                }
                self.sessions.retain(|s| !away.contains(&s.id));
                Ok(json!({"sessions": away}))
            }
            "session.open" => {
                let name = v["resume"].as_str().unwrap_or_else(|| panic!("{v}"));
                opened = Some(name.to_owned());
                Ok(json!({"session": name, "intent": true}))
            }
            "review.read" => Ok(json!({"branch": "codes", "base": "main",
                "diff": "diff --git a/a.rs b/a.rs\n@@ -1 +1 @@\n-one\n+two\n"})),
            "settings.get" => Ok(json!({"path": "", "settings": []})),
            _ => Ok(json!({})),
        };
        self.asked.push((method, v));
        self.p.answered(to, answer);
        if let Some(s) = opened {
            self.p.happened(&s, &ready().into());
        }
        if self.all != before {
            self.changed();
        }
    }

    /// The server has something new to tell.
    fn changed(&mut self) {
        self.p.happened("", &Event::Intents.into());
    }

    fn press(&mut self, code: KeyCode) {
        self.key(code, KeyModifiers::NONE);
    }

    /// Long enough after what was there before to be meant.
    fn key(&mut self, code: KeyCode, m: KeyModifiers) {
        self.later(700);
        self.strike(code, m);
    }

    fn later(&mut self, by: u64) {
        self.draw();
        self.p.set_now(self.p.now + by);
    }

    /// At once.
    fn strike(&mut self, code: KeyCode, m: KeyModifiers) {
        self.p.key(KeyEvent::new(code, m));
        self.serve();
        self.draw();
    }

    fn write(&mut self, text: &str) {
        for c in text.chars() {
            self.press(KeyCode::Char(c));
        }
    }

    fn mouse(&mut self, kind: MouseEventKind, column: u16, row: u16) {
        self.later(700);
        self.p.mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
        self.serve();
        self.draw();
    }

    fn click(&mut self, text: &str) {
        let rows = self.rows();
        let at = { rows.iter().enumerate() }.find_map(|(y, r)| {
            let col = r[..r.find(text)?].chars().count();
            Some((col as u16, y as u16))
        });
        let (x, y) = at.unwrap_or_else(|| panic!("no {text:?} in\n{}", rows.join("\n")));
        self.mouse(MouseEventKind::Down(MouseButton::Left), x, y);
    }

    fn draw(&mut self) -> (Buffer, Option<Position>) {
        let mut b = Buffer::empty(Rect::new(0, 0, self.size.0, self.size.1));
        let at = self.p.draw(&mut b, &self.both.main.theme);
        if let Some(p) = at {
            assert!(p.x < self.size.0 && p.y < self.size.1, "{p:?}");
        }
        (b, at)
    }

    fn rows(&mut self) -> Vec<String> {
        crate::kept::rows(&self.draw().0)
    }

    fn has(&mut self, text: &str) -> bool {
        self.rows().iter().any(|r| r.contains(text))
    }

    fn check(&mut self, name: &str) {
        let now = self.rows().join("\n");
        let kept = include_str!("screens.txt");
        crate::kept::check("tree/screens.txt", kept, name, &now);
    }

    fn id(&self, title: &str) -> String {
        let all = &self.p.tree.all.intents;
        let i = all.iter().find(|i| i.title == title);
        i.unwrap_or_else(|| panic!("no {title}")).id.clone()
    }

    fn go_to(&mut self, title: &str) {
        let id = self.id(title);
        self.p.choose(&id);
        self.draw();
    }

    fn intent(&mut self, title: &str) -> &mut Intent {
        let id = self.id(title);
        self.all.get_mut(&id).unwrap()
    }

    /// The server changes one, and tells of it.
    fn turns(&mut self, title: &str, to: impl FnOnce(&mut Intent)) {
        to(self.intent(title));
        self.changed();
        self.serve();
    }

    /// The last thing that was asked by this name.
    fn last(&self, method: &str) -> &Value {
        let all = self.asked.iter().rev();
        { all }
            .find(|a| a.0 == method)
            .map_or(&Value::Null, |a| &a.1)
    }
}

/// Lines with a tree in them, each with its title as its id. One with a `*` is a draft, and one with a
/// `?` a draft that nobody can describe yet.
fn tree_of(lines: &[&str]) -> Intents {
    let mut t = Intents {
        run: true,
        at_once: 2,
        ..Intents::default()
    };
    let mut above: Vec<String> = Vec::new();
    for l in lines {
        let title = l.trim_start();
        let deep = (l.len() - title.len()) / 2;
        above.truncate(deep);
        let name = title.trim_start_matches(['*', '?']);
        let open = title.starts_with('?');
        let n = NewIntent {
            title: name.into(),
            text: if open { "" } else { "Someone can do it" }.into(),
            open: if open { "Who is it for?" } else { "" }.into(),
            parent: above.last().cloned().unwrap_or_default(),
            ..NewIntent::default()
        };
        t.add(name, n, 1).unwrap();
        if title == name {
            t.change(name, IntentChange::Ready { under: false }, 1)
                .unwrap();
        }
        above.push(name.into());
    }
    t
}

fn shop() -> Intents {
    let mut t = tree_of(&[
        "Open the shop",
        "  Checkout",
        "    Pay by card",
        "    Work out the shipping",
        "    Coupon codes",
        "    Refunds",
        "    Receipts by e-mail",
        "    *Codes for one customer only",
        "  *Customer accounts",
        "    Sign in with e-mail",
        "    ?Wish lists",
        "  *Product photos",
    ]);
    for id in ["Pay by card", "Work out the shipping"] {
        t.change(id, IntentChange::Agree, 1).unwrap();
    }
    let step = |text: &str, state| Step {
        text: text.into(),
        state,
    };
    let i = t.get_mut("Coupon codes").unwrap();
    i.stage = Stage::Working;
    i.text = "What: Codes at checkout\nWhy: The newsletter gives them away\nDone when: One code takes off what it says, once, and a check shows it.".into();
    i.steps = vec![
        step("Look at how the total is made", StepState::Done),
        step("Keep the codes", StepState::Done),
        step("Take one off at checkout", StepState::Doing),
        step("Test it", StepState::Open),
    ];
    let i = t.get_mut("Refunds").unwrap();
    i.stage = Stage::NeedsYou;
    i.why = Some(asks(
        "How long can someone send things back?",
        &["14 days", "30 days"],
    ));
    t
}

/// All sessions beside that tree: ordinary ones, and what was handed off.
fn sessions() -> Vec<SessionEntry> {
    let one = |title: &str, used: u64| SessionEntry {
        id: title.to_lowercase(),
        title: title.into(),
        used,
        ..SessionEntry::default()
    };
    let handed = |title: &str, working| SessionEntry {
        from: "Coupon codes".into(),
        how: "handed".into(),
        working,
        ..one(title, 1)
    };
    vec![
        SessionEntry {
            about: About {
                attachments: vec![
                    Attachment {
                        id: 1,
                        kind: AttachmentKind::Web,
                        name: "shop.dev/coupons".into(),
                        target: "https://shop.dev/coupons".into(),
                        ..Attachment::default()
                    },
                    review(),
                ],
                ..About::default()
            },
            id: "Coupon codes".into(),
            ..one("Coupon codes", 9)
        },
        handed("Read the bank's API", true),
        handed("Find the totals", false),
        handed("Look at the tests", false),
        SessionEntry {
            working: true,
            ..one("Fix the build", 8)
        },
        SessionEntry {
            id: "main".into(),
            ..one("Why the build takes long", 7)
        },
        SessionEntry {
            about: About {
                unread: 5,
                ..About::default()
            },
            ..one("Release notes", 6)
        },
    ]
}

fn asks(text: &str, choices: &[&str]) -> Why {
    let choice = |c: &&str| Choice::new(*c, "");
    Why {
        kind: WhyKind::Question,
        text: text.into(),
        id: "q1".into(),
        choices: choices.iter().map(choice).collect(),
        at: 1,
    }
}

fn review() -> Attachment {
    Attachment {
        id: 7,
        kind: AttachmentKind::Review,
        name: "Take coupon codes at checkout".into(),
        review: Some(Box::new(Review {
            number: 1,
            body: "What: One code at checkout, and what it takes off.\nWhy: Newsletter codes only worked by phone.\nApproach: Comes off in `total()`, before shipping.\nTested: 14 tests, also a code that ran out.\nGotchas: Old orders have no code: read as none.".into(),
            add: 61,
            del: 9,
            ..Review::default()
        })),
        ..Attachment::default()
    }
}

fn inbox() -> Vec<Waiting> {
    vec![
        Waiting {
            title: "Take coupon codes at checkout".into(),
            why: Why {
                kind: WhyKind::Review,
                ..Why::default()
            },
            session: "Coupon codes".into(),
            review: Some(review()),
            ..Waiting::default()
        },
        Waiting {
            title: "Refunds".into(),
            why: asks(
                "How long can someone send things back?",
                &["14 days", "30 days"],
            ),
            session: "Refunds".into(),
            ..Waiting::default()
        },
        Waiting {
            title: "Words for the 2.0 release notes".into(),
            why: Why {
                kind: WhyKind::SaysDone,
                text: "They are in NOTES.md, a page long.".into(),
                ..Why::default()
            },
            session: "release notes".into(),
            chat: "Words for the 2.0 release notes".into(),
            ..Waiting::default()
        },
    ]
}

const SHIFT: KeyModifiers = KeyModifiers::SHIFT;
const CTRL: KeyModifiers = KeyModifiers::CONTROL;

#[test]
fn the_tree_as_it_is_drawn() {
    let mut t = T::shop();
    t.size = (100, 34);
    assert_eq!(t.p.tree.at, "main", "it begins where its user is");
    t.go_to("Coupon codes");
    t.check("the tree");
    t.press(KeyCode::Char('?'));
    t.check("the tree with all its keys");
    t.press(KeyCode::Char('?'));
    t.size = (72, 30);
    t.go_to("Refunds");
    t.check("a question in the tree");
    t.size = (40, 18);
    t.check("the tree in a small window");
    t.size = (12, 6);
    t.rows();
}

#[test]
fn ordinary_sessions_stand_in_it_before_there_is_any_intent() {
    let mut t = T::new(Intents::default());
    assert!(!t.p.is_open() && t.p.waiting() == 0);
    t.wish(Wish::Show);
    t.check("an empty tree");
    t.press(KeyCode::Char('p'));
    assert!(!t.all.run, "there is nothing to run yet");
    t.press(KeyCode::Esc);
    assert!(!t.p.is_open());
    t.sessions = sessions().split_off(4);
    t.wish(Wish::Show);
    t.check("a tree without intents");
}

#[test]
fn a_new_one_is_typed_where_it_goes_and_opens_with_its_chat() {
    let mut t = T::shop();
    t.size.1 = 34;
    t.go_to("Refunds");
    t.press(KeyCode::Char('a'));
    t.write("Gift cards");
    t.check("a new one");
    t.press(KeyCode::Tab);
    assert!(t.has("›         · Gift cards") && t.has("Shift-Tab beside it"));
    t.press(KeyCode::BackTab);
    t.press(KeyCode::Enter);
    let n = t.last("intents.add");
    assert_eq!(
        (&n["parent"], &n["before"]),
        (&json!("Checkout"), &json!("Receipts by e-mail"))
    );
    assert_eq!(t.last("session.open")["resume"], "new-12");
    t.check("a new one with its chat");
    t.write("a card of 20");
    t.press(KeyCode::Enter);
    assert_eq!(t.last("session.prompt")["session"], "new-12");
    // It goes back to the tree, and the chat isn't ended by that.
    t.press(KeyCode::Esc);
    assert_eq!(t.p.view, View::Tree);
    assert_eq!(t.last("session.leave")["session"], "new-12");
    assert_eq!(t.p.tree.at, "new-12");
    assert!(t.asked.iter().all(|a| a.0 != "session.close"));
    // One that holds others gets the new one under it, and so does an ordinary session.
    for title in ["Checkout", "Fix the build"] {
        let id = t.id(title);
        t.go_to(title);
        t.press(KeyCode::Char('a'));
        t.press(KeyCode::Enter);
        assert!(t.p.entry.is_none(), "without a title nothing is added");
        t.press(KeyCode::Char('a'));
        t.write("Taxes");
        t.press(KeyCode::Enter);
        let n = t.last("intents.add");
        assert_eq!((&n["parent"], &n["before"]), (&json!(id), &Value::Null));
        t.press(KeyCode::Esc);
    }
}

#[test]
fn the_words_after_the_command_do_what_they_say_from_the_conversation() {
    let mut t = T::new(Intents::default());
    t.wish(Wish::New("Take coupon codes".into()));
    assert_eq!(t.all.intents[0].title, "Take coupon codes");
    assert_eq!(t.p.view, View::Intent);
    assert!(t.has("What done means isn't said yet.") && t.has("Nothing starts"));
    t.press(KeyCode::Esc);
    t.press(KeyCode::Esc);
    assert!(!t.p.is_open());
    t.wish(Wish::Run(true));
    t.wish(Wish::AtOnce(4));
    assert_eq!((t.all.run, t.all.at_once), (true, 4));
    t.wish(Wish::Run(false));
    t.wish(Wish::Undo);
    // What is done to an intent makes none where there is none.
    t.wish(Wish::New("done".into()));
    assert_eq!(t.all.intents.len(), 1);
    assert_eq!(
        t.said.iter().filter(|s| !s.is_empty()).collect::<Vec<_>>(),
        [
            "Agents take the ready intents now, 1 at once.",
            "4 at once: how many intents agents work on at the same time.",
            "No agent takes another intent. Those at work finish.",
            "Nothing was laid out here that could be taken back.",
            "This session has no intent. /intents shows those that have one.",
        ]
    );
    assert!(!t.p.is_open(), "the conversation stays in view");
}

#[test]
fn drafts_that_were_laid_out_are_taken_back() {
    let mut t = T::shop();
    for title in ["Product photos", "Customer accounts"] {
        t.intent(title).laid = true;
    }
    t.changed();
    t.serve();
    t.go_to("Open the shop");
    t.click("u take back the drafts");
    assert_eq!(t.last("intents.undo")["session"], "Open the shop");
    assert!(t.has("Took back 2 drafts.") && !t.has("Product photos"));
    assert!(!t.has("take back"), "there is nothing left to take back");
}

#[test]
fn keys_change_the_chosen_intent() {
    let mut t = T::shop();
    t.go_to("Codes for one customer only");
    t.press(KeyCode::Char('r'));
    assert!(!t.intent("Codes for one customer only").draft);
    t.press(KeyCode::Char('d'));
    assert!(t.intent("Codes for one customer only").draft);
    // One that doesn't say what done means is asked for that first.
    t.go_to("Wish lists");
    t.press(KeyCode::Char('r'));
    assert!(t.has("Say what done means first"));
    t.write("lists are kept");
    t.press(KeyCode::Enter);
    let i = t.intent("Wish lists");
    assert_eq!((i.text.as_str(), i.draft), ("lists are kept", false));
    t.press(KeyCode::Char('e'));
    t.key(KeyCode::Enter, SHIFT);
    t.write("and shared");
    t.size.1 = 32;
    t.check("editing an intent");
    t.press(KeyCode::Enter);
    assert_eq!(t.intent("Wish lists").text, "lists are kept\nand shared");
    t.press(KeyCode::Char('t'));
    t.write("!");
    t.press(KeyCode::Enter);
    t.intent("Wish lists!");
    // The keys of an intent are not for an ordinary session.
    t.go_to("Fix the build");
    let had = t.asked.len();
    for c in "redsytn".chars() {
        t.press(KeyCode::Char(c));
    }
    assert_eq!(t.asked.len(), had, "{:?}", t.asked.last());
}

#[test]
fn how_many_work_at_once_is_changed_in_the_tree() {
    let mut t = T::shop();
    t.size = (100, 34);
    assert!(t.has("[−] 2 at once [+]") && t.has(AT_ONCE));
    t.press(KeyCode::Char('+'));
    t.click("[+]");
    assert_eq!(t.all.at_once, 4);
    t.press(KeyCode::Char('-'));
    t.click("[−]");
    t.click("[−]");
    assert!(t.has("1 at once"));
    let had = t.asked.len();
    t.press(KeyCode::Char('-'));
    t.click("[−]");
    assert_eq!((t.all.at_once, t.asked.len()), (1, had), "never below 1");
    t.click("Pause");
    assert!(!t.all.run && t.has("  Run "));
    t.press(KeyCode::Char('p'));
    assert!(t.all.run);
    t.all.run = false;
    t.all.paused = "You are signed out.".into();
    t.changed();
    t.serve();
    assert!(t.has("Paused: You are signed out."));
    // What the number means has a line of its own where there is little room.
    t.size.0 = 60;
    assert!(t.rows().contains(&format!("  {AT_ONCE}")));
}

#[test]
fn intents_move_with_shift() {
    let mut t = T::shop();
    let under =
        |t: &T, id| -> Vec<String> { t.all.under(id).map(|i| i.id[..4].to_owned()).collect() };
    t.go_to("Receipts by e-mail");
    t.key(KeyCode::Up, SHIFT);
    assert_eq!(
        under(&t, "Checkout"),
        ["Pay ", "Work", "Coup", "Rece", "Refu", "Code"]
    );
    t.key(KeyCode::Down, SHIFT);
    t.key(KeyCode::Down, SHIFT);
    let last = ["Pay ", "Work", "Coup", "Refu", "Code", "Rece"];
    assert_eq!(under(&t, "Checkout"), last);
    t.key(KeyCode::Down, SHIFT);
    assert_eq!(under(&t, "Checkout"), last, "it is the last one");
    t.key(KeyCode::Right, SHIFT);
    assert_eq!(under(&t, "Codes for one customer only"), ["Rece"]);
    t.key(KeyCode::Left, SHIFT);
    t.key(KeyCode::Left, SHIFT);
    assert_eq!(
        under(&t, "Open the shop"),
        ["Chec", "Rece", "Cust", "Prod"],
        "it stands behind the one it was in"
    );
    assert_eq!(t.p.tree.at, "Receipts by e-mail");
}

#[test]
fn what_is_at_work_is_only_put_away_when_that_is_meant() {
    let mut t = T::shop();
    t.busy = vec!["Coupon codes".into()];
    t.go_to("Coupon codes");
    let x = KeyCode::Char('x');
    t.press(x);
    let asks = t.asked.len();
    assert!(t.has("x again puts it away, with 1 session under it."));
    t.press(x);
    assert!(t.has("x again puts it away, though") && t.asked.len() > asks);
    t.press(KeyCode::Up);
    t.press(KeyCode::Down);
    t.press(x);
    t.press(x);
    assert!(!t.intent("Coupon codes").archived, "asked anew");
    t.press(KeyCode::Char('x'));
    assert!(t.intent("Coupon codes").archived);
    assert!(!t.has("Coupon codes") && t.has("/archived has"));
    assert!(t.p.chosen_row().is_some(), "something is chosen again");
    // One that is open goes too, and the one that the user is in only from there.
    t.busy.clear();
    t.go_to("Product photos");
    t.press(KeyCode::Enter);
    t.key(KeyCode::Char('x'), CTRL);
    t.press(KeyCode::Char('o'));
    t.press(KeyCode::Char('x'));
    assert_eq!(t.p.view, View::Tree);
    assert!(!t.has("Product photos"));
    t.go_to("Why the build takes long");
    let had = t.asked.len();
    t.press(KeyCode::Char('x'));
    assert!(t.has("You are in this session") && t.asked.len() == had);
}

#[test]
fn a_question_is_answered_by_its_number_or_in_words() {
    let mut t = T::shop();
    t.go_to("Refunds");
    t.press(KeyCode::Char('2'));
    let answer = json!({"session": "Refunds", "id": "q1", "text": "30 days"});
    assert_eq!(*t.last("session.reply"), answer);
    let mut t = T::shop();
    t.go_to("Refunds");
    t.press(KeyCode::Char('3'));
    t.write("a year");
    t.press(KeyCode::Enter);
    assert_eq!(t.last("session.reply")["text"], "a year");
    let mut t = T::shop();
    t.turns("Refunds", |i| {
        i.why.as_mut().unwrap().kind = WhyKind::Permission;
    });
    t.go_to("Refunds");
    t.click("2 No");
    assert_eq!(t.last("session.answer")["decision"], "deny");
}

#[test]
fn a_command_is_only_allowed_where_all_of_it_shows() {
    let long: Vec<_> = (0..40).map(|n| format!("rm old/{n}")).collect();
    let mut t = T::shop();
    t.go_to("Refunds");
    t.turns("Refunds", |i| {
        let why = i.why.as_mut().unwrap();
        (why.kind, why.text) = (WhyKind::Permission, long.join("\n"));
    });
    assert!(t.has("Enter shows all of it") && !t.has("Allow it once"));
    t.press(KeyCode::Char('1'));
    assert!(t.asked.iter().all(|a| a.0 != "session.answer"));
    assert_eq!(t.last("session.open")["resume"], "Refunds");
    // The chat has the question, with nothing of it left out, so it doesn't stand beside that too.
    let asked = Event::Permission {
        id: "q1".into(),
        call: "c1".into(),
        tool: "bash".into(),
        detail: long.join("\n"),
        why: String::new(),
        suggest: Vec::new(),
        edits: false,
    };
    t.p.happened("Refunds", &asked.into());
    t.size = (130, 60);
    assert!(t.has("rm old/39") && !t.has("wants to run"));
}

#[test]
fn the_user_says_whether_it_is_done() {
    let mut t = T::shop();
    t.size.1 = 34;
    let done = Why {
        text: "Codes come off once. ".repeat(12),
        ..Why::default()
    };
    t.turns("Refunds", |i| i.why = Some(done.clone()));
    t.go_to("Refunds");
    t.check("says it's done");
    t.press(KeyCode::Char('n'));
    t.write("no tests");
    t.press(KeyCode::Enter);
    assert_eq!(t.last("intents.change")["change"]["text"], "no tests");
    assert_eq!(t.intent("Refunds").stage, Stage::Open);
    t.turns("Refunds", |i| {
        (i.stage, i.why) = (Stage::NeedsYou, Some(done));
    });
    t.press(KeyCode::Char('y'));
    assert_eq!(t.intent("Refunds").stage, Stage::Done);
    t.press(KeyCode::Char('r'));
    assert_eq!(t.intent("Refunds").stage, Stage::Open);
}

#[test]
fn an_intent_shows_beside_its_chat() {
    let mut t = T::shop();
    t.size = (130, 30);
    t.go_to("Coupon codes");
    t.press(KeyCode::Enter);
    assert_eq!(t.last("session.open")["resume"], "Coupon codes");
    t.check("an intent at work");
    t.size = (72, 34);
    t.check("an intent at work in a narrow window");
    // Its agent is told from here, and leaving it stops nothing.
    t.p.happened("Coupon codes", &Event::Busy.into());
    assert!(t.p.is_moving() && t.has("Ctrl-C stops"));
    t.write("no cents");
    t.press(KeyCode::Enter);
    assert_eq!(t.last("session.prompt")["text"], "no cents");
    t.key(KeyCode::Char('x'), CTRL);
    t.press(KeyCode::Char('o'));
    t.check("what is known of an intent");
    t.click("shop.dev");
    assert_eq!(t.copied, ["https://shop.dev/coupons"]);
    t.click("Take coupon codes");
    assert_eq!(t.last("review.read")["id"], 7);
    assert!(t.p.at_chat);
    let idle = Event::Idle { aborted: false };
    t.p.happened("Coupon codes", &idle.into());
    t.press(KeyCode::Esc);
    assert_eq!(t.p.view, View::Tree);
    assert!(t.asked.iter().all(|a| a.0 != "session.abort"));
}

#[test]
fn a_draft_is_marked_as_ready_from_its_chat() {
    let mut t = T::shop();
    t.size = (130, 30);
    t.go_to("Wish lists");
    t.press(KeyCode::Enter);
    t.check("a draft that needs an intent");
    t.write("lists that others see");
    // The agent writes it down, and the chat goes on.
    t.turns("Wish lists", |i| {
        i.text = "What: Lists\nDone when: Others see them".into()
    });
    t.check("a draft");
    t.click("[Ready]");
    assert!(!t.intent("Wish lists").draft);
    assert!(t.p.at_chat, "the keys still go to the chat");
    assert_eq!(t.p.front().unwrap().editor.text(), "lists that others see");
    // The same in words.
    t.p.wish(Wish::New("draft".into()), "Wish lists");
    t.serve();
    assert!(t.intent("Wish lists").draft && t.all.intents.len() == 12);
    t.p.wish(Wish::New("stop".into()), "Wish lists");
    assert!(t.has("There is nothing to stop here now."));
    // One under it is made from here too.
    t.click("Wish lists");
    assert!(!t.p.at_chat);
    t.click("new one under it");
    t.write("Share a list");
    t.press(KeyCode::Enter);
    assert_eq!(t.last("intents.add")["parent"], "Wish lists");
}

#[test]
fn an_ordinary_session_takes_the_place_of_the_conversation() {
    let mut t = T::shop();
    t.go_to("Release notes");
    t.press(KeyCode::Enter);
    assert!(!t.p.is_open());
    assert_eq!(t.both.main.chat.session, "release notes");
    assert_eq!(*t.last("left"), "main", "the one before it goes on");
    // The one that is here already is only gone back to.
    t.p.wish(Wish::Show, "release notes");
    t.serve();
    let had = t.asked.len();
    t.press(KeyCode::Enter);
    assert!(!t.p.is_open() && t.asked.len() == had);
}

#[test]
fn a_hand_off_is_talked_to_and_stopped_from_the_tree() {
    let mut t = T::shop();
    t.go_to("Read the bank's API");
    assert!(t.has("x stops it"));
    t.press(KeyCode::Enter);
    assert_eq!(t.last("session.open")["resume"], "read the bank's api");
    assert!(t.p.view == View::Chat && t.both.main.chat.session == "main");
    assert!(t.has("Say something to it"));
    // Esc goes back from here, so it isn't what stops.
    t.p.happened("read the bank's api", &Event::Busy.into());
    assert!(t.has("Ctrl-C stops") && !t.has("Esc stops"));
    t.p.happened("read the bank's api", &permission("q"));
    t.press(KeyCode::Null);
    assert!(t.has("Ctrl-C stops") && !t.has("Esc stops"));
    let over = Event::Settled {
        id: "q".into(),
        allowed: false,
    };
    t.p.happened("read the bank's api", &over.into());
    t.p.happened(
        "read the bank's api",
        &Event::Idle { aborted: false }.into(),
    );
    t.write("only the new one");
    t.press(KeyCode::Enter);
    assert_eq!(t.last("session.prompt")["text"], "only the new one");
    t.press(KeyCode::Esc);
    assert_eq!(t.p.view, View::Tree);
    t.press(KeyCode::Char('x'));
    assert_eq!(
        *t.last("session.abort"),
        json!({"session": "read the bank's api"})
    );
    // Once it is through it is put away like any other.
    t.sessions[1].working = false;
    t.sessions[1].about.unread = 1;
    t.p.happened("", &Event::Sessions.into());
    t.serve();
    assert!(!t.has("x stops it"));
    t.press(KeyCode::Char('x'));
    assert_eq!(t.last("session.archive")["session"], "read the bank's api");
}

#[test]
fn hand_offs_that_are_done_are_one_line_that_unfolds() {
    let mut t = T::shop();
    t.size = (100, 34);
    assert!(t.has("▸ ✓ 2 hand-offs done") && t.has("● Read the bank's API"));
    assert!(!t.has("Find the totals"));
    t.go_to("Read the bank's API");
    t.press(KeyCode::Down);
    assert!(t.p.through);
    t.press(KeyCode::Enter);
    assert!(t.has("▾ ✓ 2 hand-offs done") && t.has("Find the totals"));
    t.press(KeyCode::Right);
    assert!(!t.has("Find the totals"));
    t.click("2 hand-offs done");
    t.click("▾ ✓ 2");
    assert!(!t.has("Find the totals"));
    // One that works no more joins them.
    t.sessions[1].working = false;
    t.p.happened("", &Event::Sessions.into());
    t.serve();
    assert!(t.has("3 hand-offs done") && !t.has("bank's API"));
}

#[test]
fn a_session_is_found_by_its_title_also_where_it_is_folded_away() {
    let mut t = T::shop();
    t.go_to("Open the shop");
    t.press(KeyCode::Left);
    assert!(!t.has("Wish lists"));
    t.press(KeyCode::Char('/'));
    t.write("LIST");
    t.check("looking for a session");
    t.press(KeyCode::Esc);
    assert_eq!(t.p.tree.at, "Wish lists");
    assert!(t.has("› ") && t.has("Wish lists"));
    // Also a hand-off, and something that isn't there.
    t.press(KeyCode::Char('/'));
    t.write("find the");
    assert!(t.has("Coupon codes") && t.has("Find the totals") && !t.has("Refunds"));
    t.write(" zebra");
    assert!(t.has("No session has these words"));
    t.press(KeyCode::Enter);
    assert!(t.p.is_open());
}

#[test]
fn the_inbox_as_it_is_drawn() {
    let mut all = shop();
    all.inbox = inbox();
    let mut t = T::new(all);
    assert_eq!(t.p.waiting(), 3);
    t.p.open_inbox();
    t.serve();
    t.check("the inbox");
    t.press(KeyCode::Down);
    t.check("a question in the inbox");
    t.press(KeyCode::Char('1'));
    assert_eq!(t.last("session.reply")["text"], "14 days");
    t.press(KeyCode::Down);
    t.check("a chat in the inbox");
    let mut runs = asks("cargo publish\n  --dry-run", &[]);
    runs.kind = WhyKind::Permission;
    t.p.tree.all.inbox[1].why = runs;
    t.check("a permission in the inbox");
    t.press(KeyCode::Char('1'));
    assert_eq!(t.last("session.answer")["decision"], "once");
    t.changed();
    t.serve();
    t.size = (34, 20);
    t.p.at = 0;
    t.check("the inbox in a small window");
}

#[test]
fn what_was_said_when_the_server_died_is_said_to_the_next_one() {
    let mut t = T::shop();
    // The server takes it, and is gone before it answers.
    let dies = |t: &mut T| {
        t.p.wants(&mut t.both);
        t.p.renew();
        t.serve();
    };
    t.go_to("Refunds");
    t.strike(KeyCode::Char('t'), KeyModifiers::NONE);
    t.p.paste(" and returns");
    t.p.key(KeyCode::Enter.into());
    dies(&mut t);
    t.intent("Refunds and returns");
    // What was answered isn't said again.
    let said = t.asked.len();
    dies(&mut t);
    assert!(t.asked[said..].iter().all(|a| a.0 != "intents.change"));
    // An agent isn't told twice, and the words aren't lost.
    t.turns("Refunds and returns", |i| {
        i.why.as_mut().unwrap().kind = WhyKind::SaysDone;
    });
    t.later(700);
    t.strike(KeyCode::Char('n'), KeyModifiers::NONE);
    t.p.paste("no tests");
    t.p.key(KeyCode::Enter.into());
    dies(&mut t);
    assert!(t.asked[said..].iter().all(|a| a.0 != "intents.change"));
    assert!(t.has("They wait in the chat"));
    t.press(KeyCode::Enter);
    assert!(t.has("no tests"));
    // What isn't done again is said.
    t.press(KeyCode::Esc);
    t.press(KeyCode::Esc);
    t.wish(Wish::Show);
    t.go_to("Coupon codes");
    t.later(700);
    t.p.key(KeyCode::Char('s').into());
    dies(&mut t);
    assert!(t.asked.iter().all(|a| a.0 != "intents.stop"));
    assert!(t.has("The server ended before that was done."));
}

#[test]
fn what_was_written_for_what_is_over_waits_in_the_chat() {
    let mut t = T::shop();
    let id = t.id("Refunds");
    t.go_to("Refunds");
    t.press(KeyCode::Char('3'));
    t.write("a year");
    // Another window answered it.
    let to = To::Intents(IntentAsk::Reply {
        session: id.clone(),
        question: "q1".into(),
        text: "a year".into(),
    });
    t.p.key(KeyCode::Enter.into());
    t.p.wants(&mut t.both);
    t.p.answered(to, Err("Nobody asks that any more.".into()));
    t.serve();
    assert!(t.has("What you wrote waits in the chat"));
    t.press(KeyCode::Enter);
    assert!(t.has("a year"));
    // It goes away while its intent is written.
    t.key(KeyCode::Char('x'), CTRL);
    t.press(KeyCode::Char('o'));
    t.press(KeyCode::Char('e'));
    t.write("Money goes back");
    let had = t.all.clone();
    t.all.intents.retain(|i| i.id != id);
    t.changed();
    t.serve();
    assert!(t.has("It is gone"));
    t.all = had;
    t.changed();
    t.serve();
    t.go_to("Refunds");
    t.press(KeyCode::Enter);
    assert!(t.has("Money goes back"));
}

/// The inbox with these commands that wait to be allowed.
fn commands(all: &[&str]) -> T {
    let mut t = T::new(shop());
    t.all.inbox = { all.iter().enumerate() }
        .map(|(n, text)| Waiting {
            session: format!("s{n}"),
            why: Why {
                kind: WhyKind::Permission,
                id: format!("q{n}"),
                text: (*text).into(),
                ..Why::default()
            },
            ..Waiting::default()
        })
        .collect();
    t.p.open_inbox();
    t.changed();
    t.serve();
    t.draw();
    t.later(700);
    t
}

#[test]
fn a_command_in_the_inbox_hides_nothing() {
    let mut t = commands(&["rm -r out\r\u{1b}[2Kls \u{202e}x"]);
    assert!(t.has("May it run rm -r out\\r\\e[2Kls \\u{202e}x"));
    assert!(t.has("│ rm -r out\\r\\e[2Kls \\u{202e}x"));
    t.turns("Refunds", |i| {
        let why = i.why.as_mut().unwrap();
        (why.kind, why.text) = (WhyKind::Permission, "rm a\u{a0}b\rls".into());
    });
    t.p.go_back();
    t.wish(Wish::Show);
    t.go_to("Refunds");
    assert!(t.has("wants to run  rm a\\u{a0}b\\rls"));
}

#[test]
fn a_long_command_in_the_inbox_is_seen_from_its_begin_to_its_end() {
    let long: Vec<_> = (0..30).map(|n| format!("rm old/{n}.")).collect();
    let long = long.join("\n");
    let mut t = commands(&[&long, &long]);
    let answers = |t: &T| t.asked.iter().filter(|a| a.0 == "session.answer").count();
    let mut seen = 0;
    while t.has("PgDn shows the rest") {
        // Not a line is passed over.
        while t.has(&format!("rm old/{seen}.")) {
            seen += 1;
        }
        t.press(KeyCode::PageDown);
        assert!(seen > 29 || t.has(&format!("rm old/{seen}.")), "{seen}");
    }
    t.press(KeyCode::Char('1'));
    assert_eq!(answers(&t), 1);
    // The next one begins at its beginning, and isn't allowed before it was seen.
    t.serve();
    assert!(t.has("rm old/0.") && t.has("PgDn shows the rest"));
    t.later(700);
    t.press(KeyCode::Char('1'));
    assert_eq!(answers(&t), 1);
    assert_eq!(t.last("session.open")["resume"], "s1");
}

#[test]
fn a_question_in_a_low_inbox_is_answered_where_it_shows() {
    let mut all = shop();
    all.inbox = inbox();
    all.inbox.remove(0);
    let mut t = T::new(all);
    t.p.open_inbox();
    t.serve();
    t.size.1 = 9;
    t.draw();
    t.later(700);
    assert!(!t.has("14 days"));
    t.press(KeyCode::Char('1'));
    assert!(t.asked.iter().all(|a| a.0 != "session.reply"));
}

#[test]
fn what_waits_is_dealt_with_from_the_inbox() {
    let mut all = shop();
    all.inbox = inbox();
    let mut t = T::new(all);
    t.sessions = sessions();
    t.wish(Wish::Show);
    t.click("3 wait for you");
    assert_eq!(t.p.view, View::Inbox);
    // The review shows in the chat of its agent, and Esc comes back.
    t.press(KeyCode::Enter);
    assert_eq!(t.last("session.open")["resume"], "Coupon codes");
    assert_eq!(t.last("review.read")["session"], "Coupon codes");
    assert_eq!(t.p.view, View::Intent);
    while t.p.view == View::Intent {
        t.press(KeyCode::Esc);
    }
    assert_eq!(t.p.view, View::Inbox);
    t.all.inbox.remove(0);
    t.press(KeyCode::Char('y'));
    assert_eq!(t.intent("Coupon codes").stage, Stage::Done);
    assert_eq!(t.p.waiting(), 2);
    t.press(KeyCode::Down);
    t.press(KeyCode::Enter);
    assert!(t.p.view == View::Chat && t.has("  Chat"));
    t.press(KeyCode::Esc);
    t.press(KeyCode::Down);
    t.all.inbox.pop();
    t.press(KeyCode::Char('y'));
    let seen = t.last("about.change");
    assert_eq!(
        (&seen["session"], &seen["change"]["do"]),
        (&json!("release notes"), &json!("unread"))
    );
    t.press(KeyCode::Esc);
    assert_eq!(t.p.view, View::Tree);
    t.press(KeyCode::Esc);
    assert!(!t.p.is_open());
}

#[test]
fn what_waits_in_the_conversation_itself_shows_there() {
    let mut all = shop();
    let mut w = inbox().remove(0);
    w.session = "main".into();
    all.inbox = vec![w];
    let mut t = T::new(all);
    t.p.open_inbox();
    t.serve();
    t.press(KeyCode::Char('y'));
    assert_eq!(
        t.last("about.change")["change"],
        json!({"do": "dealt", "id": 7})
    );
    t.changed();
    t.serve();
    t.press(KeyCode::Enter);
    assert!(!t.p.is_open());
    assert_eq!(t.last("main review.read")["id"], 7);
}

#[test]
fn the_intent_of_the_conversation_itself_shows_beside_it() {
    let mut t = T::shop();
    t.both.main.chat.session = "Refunds".into();
    t.p.wish(Wish::Show, "Refunds");
    t.serve();
    assert_eq!(t.p.tree.at, "Refunds");
    t.press(KeyCode::Enter);
    assert_eq!(t.p.view, View::Intent);
    t.press(KeyCode::Esc);
    // The conversation would hear nothing any more if it was left.
    assert_eq!(*t.last("session.leave"), Value::Null);
}

#[test]
fn the_mouse_chooses_folds_and_scrolls() {
    let mut t = T::shop();
    t.size.1 = 34;
    t.click("Refunds");
    assert_eq!(t.p.tree.at, "Refunds");
    t.click("▾ ○ Checkout");
    assert!(!t.has("Refunds") && t.has("▸ ○ Checkout"));
    t.click("▸ ○ Checkout");
    t.size.1 = 13;
    t.p.follow = false;
    t.p.from = 0;
    t.mouse(MouseEventKind::ScrollDown, 5, 5);
    assert!(!t.has("Open the shop"));
    t.mouse(MouseEventKind::ScrollUp, 5, 5);
    assert!(t.has("Open the shop"));
    t.size.1 = 34;
    t.click("Coupon codes");
    t.click("Coupon codes");
    assert_eq!(t.p.view, View::Intent);
    t.click("Esc back");
    assert_eq!(t.p.view, View::Tree);
    t.click("a new");
    assert!(t.p.entry.is_some());
}

#[test]
fn long_wide_and_deep_ones_fit() {
    let mut lines: Vec<String> = (0..40)
        .map(|n| format!("{}Level {n}", "  ".repeat(n)))
        .collect();
    lines.push("返金はいつまでできますか、そして誰が払いますか、教えてください".into());
    lines.push("Everything between the cart and the receipt that a customer sees, in every country we sell to".into());
    lines.push("🧾".repeat(40));
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut t = T::new(tree_of(&lines));
    t.wish(Wish::Show);
    t.size = (50, 24);
    t.press(KeyCode::End);
    t.check("long, wide and deep ones");
    t.press(KeyCode::Char('a'));
    t.write("長い名前".repeat(12).as_str());
    let (_, at) = t.draw();
    assert!(at.is_some());
    t.press(KeyCode::Esc);
    for w in 1..60 {
        t.size = (w, 16);
        t.rows();
        t.press(KeyCode::Enter);
        t.rows();
        t.p.at_chat = false;
        t.rows();
        t.p.show(View::Tree);
    }
}

#[test]
fn what_the_server_refuses_shows_as_it_was() {
    let mut t = T::shop();
    let a = IntentAsk::Change {
        session: "Product photos".into(),
        change: IntentChange::Agree,
    };
    t.p.tree.all.get_mut("Product photos").unwrap().stage = Stage::Done;
    t.p.told(&a, Err("That can't be.".into()));
    t.serve();
    assert!(t.has("That can't be."));
    let now = t.p.tree.all.get("Product photos").unwrap();
    assert_eq!(now.stage, Stage::Open);
}

#[test]
fn it_goes_on_after_the_connection_was_lost() {
    let mut t = T::shop();
    t.go_to("Coupon codes");
    t.press(KeyCode::Enter);
    let had = t.asked.len();
    t.p.renew();
    t.serve();
    let again: Vec<_> = t.asked[had..].iter().map(|a| a.0.as_str()).collect();
    for method in ["intents.get", "session.list", "session.open"] {
        assert!(again.contains(&method), "{again:?}");
    }
    // As long as there is none, nothing looks as if it was done.
    t.both.main.chat.cut = Some("The server can't be started.".into());
    t.serve();
    assert!(t.has("The server can't be started"), "{:?}", t.rows());
    t.press(KeyCode::Esc);
    assert!(t.has("The server can't be started"), "{:?}", t.rows());
    t.both.main.chat.cut = None;
    t.serve();
    assert!(!t.has("The server can't be started"));
    // A chat that was left before it was there is left once it is.
    t.press(KeyCode::Enter);
    let open = To::Talk(1, Ask::Open(Box::default()));
    t.p.answered(open, Ok(json!({"session": "late"})));
    t.serve();
    assert_eq!(t.last("session.leave")["session"], "late");
}

#[test]
fn the_line_over_the_message_box_tells_only_when_something_waits() {
    let mut t = T::new(Intents::default());
    let line = |s: &mut Screen| s.over(60).text();
    assert!(!line(&mut t.both.main).contains("wait"));
    t.both.main.waiting = 3;
    assert!(line(&mut t.both.main).ends_with("3 wait for you, /inbox"));
    t.both.main.waiting = 1;
    assert!(line(&mut t.both.main).ends_with("1 waits for you, /inbox"));
}

#[test]
fn thousands_of_sessions_are_drawn_and_gone_through_at_once() {
    let mut t = T::shop();
    t.sessions = (0..5000)
        .map(|n| SessionEntry {
            id: format!("s{n}"),
            title: format!("Session {n}"),
            from: if n % 7 > 0 {
                format!("s{}", n / 7 * 7)
            } else {
                String::new()
            },
            how: if n % 7 > 3 { "handed" } else { "" }.into(),
            ..SessionEntry::default()
        })
        .collect();
    t.p.happened("", &Event::Sessions.into());
    t.serve();
    t.press(KeyCode::Home);
    t.size = (120, 50);
    let from = Instant::now();
    for _ in 0..100 {
        t.press(KeyCode::Down);
    }
    let took = from.elapsed() / 100;
    println!("a key in a tree of 5,000 sessions: {took:?}");
    let from = Instant::now();
    t.press(KeyCode::Char('/'));
    t.write("n 4999");
    println!("6 letters looked for in it: {:?}", from.elapsed());
    assert!(t.has("Session 4999"));
    if !cfg!(debug_assertions) {
        assert!(took.as_millis() < 5, "{took:?}");
    }
}

#[test]
fn one_that_stopped_too_early_goes_on() {
    let mut t = T::shop();
    t.turns("Refunds", |i| {
        i.why.as_mut().unwrap().kind = WhyKind::Stopped;
    });
    t.go_to("Refunds");
    assert!(t.has("s go on") && !t.has("n not yet"));
    t.press(KeyCode::Enter);
    t.click("[Go on]");
    assert_eq!(t.last("intents.start")["session"], "Refunds");
}

fn permission(id: &str) -> Happened {
    Event::Permission {
        id: id.into(),
        call: "c".into(),
        tool: "bash".into(),
        detail: "rm -r out".into(),
        why: String::new(),
        suggest: Vec::new(),
        edits: false,
    }
    .into()
}

#[test]
fn what_is_asked_behind_the_tree_takes_no_answer_unseen() {
    let mut t = T::shop();
    let enter = || KeyEvent::from(KeyCode::Enter);
    t.both.happened("main", permission("q"));
    t.serve();
    t.press(KeyCode::Esc);
    assert!(!t.p.is_open());
    // The Enter that comes right after the one that led there.
    let mut b = Buffer::empty(Rect::new(0, 0, 72, 24));
    let now = t.p.now;
    for later in [0, 250, 280] {
        t.both.set_now(now + later);
        t.both.draw(&mut b);
        t.both.key(enter());
    }
    t.serve();
    assert!(!t.asked.iter().any(|a| a.0 == "main session.answer"));
    t.both.set_now(now + 1600);
    t.both.key(enter());
    t.serve();
    assert_eq!(t.last("main session.answer")["decision"], "once");
}

#[test]
fn a_conversation_behind_the_tree_is_not_looked_at() {
    let mut t = T::new(shop());
    t.both.happened("main", ready().into());
    let draw = |t: &mut T| {
        let mut b = Buffer::empty(Rect::new(0, 0, 72, 24));
        t.both.draw(&mut b);
        t.serve();
    };
    draw(&mut t);
    assert_eq!(t.last("main session.look")["on"], true);
    // What it asks is in the inbox now, and so it is as long as another one is in view.
    t.p.open_inbox();
    t.serve();
    assert_eq!(t.last("main session.look")["on"], false);
    t.press(KeyCode::Esc);
    draw(&mut t);
    assert_eq!(t.last("main session.look")["on"], true);
}

#[test]
fn a_question_takes_no_number_before_it_shows() {
    let mut t = T::new(shop());
    t.p.open_inbox();
    t.serve();
    t.later(700);
    t.all.inbox = vec![Waiting {
        session: "refunds".into(),
        why: Why {
            kind: WhyKind::Permission,
            id: "q1".into(),
            text: "rm -r out".into(),
            ..Why::default()
        },
        ..Waiting::default()
    }];
    t.changed();
    t.serve();
    let one = KeyCode::Char('1');
    t.strike(one, KeyModifiers::NONE);
    t.later(300);
    t.strike(one, KeyModifiers::NONE);
    assert!(!t.asked.iter().any(|a| a.0 == "session.answer"));
    // Nor where there is no room for it.
    for (size, shows) in [((72, 24), true), ((40, 5), false), ((10, 2), false)] {
        t.size = size;
        t.later(700);
        assert_eq!(t.has("Too small"), !shows);
        if !shows {
            t.press(one);
            assert!(!t.asked.iter().any(|a| a.0 == "session.answer"));
        }
    }
    t.size = (72, 24);
    t.press(one);
    assert_eq!(t.last("session.answer")["decision"], "once");
}

#[test]
fn what_holds_for_one_session_alone_is_changed_beside_its_intent() {
    let mut t = T::shop();
    t.size = (150, 40);
    let id = t.intent("Wish lists").id.clone();
    let mut s = SessionEntry {
        id: id.clone(),
        title: "Wish lists".into(),
        ..SessionEntry::default()
    };
    s.about.prompt.text = "Ask before you make a table.".into();
    t.sessions.retain(|s| s.id != id);
    t.sessions.push(s);
    t.p.tree.with(&t.sessions.clone());
    t.go_to("Wish lists");
    t.press(KeyCode::Enter);
    assert!(
        t.has("Ask before you make") && t.has("From the agent above"),
        "{:?}",
        t.rows()
    );
    t.key(KeyCode::Char('x'), KeyModifiers::CONTROL);
    t.press(KeyCode::Char('o'));
    t.press(KeyCode::Char('o'));
    t.write(" Twice.");
    t.press(KeyCode::Enter);
    let change =
        json!({"do": "prompt", "text": "Ask before you make a table. Twice.", "alone": false});
    assert_eq!(
        *t.last("about.change"),
        json!({"session": id, "change": change})
    );
}

#[test]
fn a_key_does_nothing_to_what_only_just_came_under_it() {
    let mut t = T::shop();
    // Held, `x` puts one away and not all that come up after it.
    for title in ["Release notes", "Old", "Older"] {
        t.sessions.push(SessionEntry {
            id: title.to_lowercase(),
            title: title.into(),
            ..SessionEntry::default()
        });
    }
    let sessions = t.sessions.clone();
    t.p.tree.with(&sessions);
    t.p.lay();
    t.go_to("Old");
    t.press(KeyCode::Char('x'));
    t.p.tree.with(&t.sessions.clone());
    let left = t.sessions.len();
    t.later(500);
    for _ in 0..30 {
        t.strike(KeyCode::Char('x'), KeyModifiers::NONE);
        t.later(30);
    }
    assert_eq!(t.sessions.len(), left, "{:?}", t.rows());
    assert!(t.has("Press the key again if you mean it."));
    t.press(KeyCode::Char('x'));
    assert_eq!(t.sessions.len(), left - 1);
}

#[test]
fn the_chat_of_an_intent_stays_with_it() {
    let mut t = T::shop();
    t.go_to("Coupon codes");
    t.press(KeyCode::Enter);
    let of = t.p.of.clone();
    let c = &mut t.p.talk.as_mut().unwrap().screen.chat;
    c.happened(&of, Event::Busy.into());
    c.happened(&of, Event::Idle { aborted: false }.into());
    // What would begin another session there would have it stand beside the wrong intent.
    t.write("/clear");
    t.press(KeyCode::Enter);
    assert_eq!(t.last("session.open")["resume"], json!(of));
    assert!(t.has("This chat stays with its session."), "{:?}", t.rows());
    // After a rewind it is another session with the same intent.
    t.write("/fork");
    t.press(KeyCode::Enter);
    let points = Event::Points {
        list: vec![cheaphand_protocol::Point {
            id: "m1".into(),
            text: "hello".into(),
            files: Vec::new(),
        }],
        back: String::new(),
        why: String::new(),
    };
    t.p.happened(&of, &points.into());
    t.press(KeyCode::Enter);
    let to = Event::Moved {
        to: "again".into(),
        how: "rewind".into(),
        text: String::new(),
    };
    t.intent("Coupon codes").id = "again".into();
    t.p.happened(&of, &to.into());
    t.changed();
    t.serve();
    assert_eq!(t.last("session.open")["resume"], "again");
    assert!(t.p.view == View::Intent && t.p.of == "again");
    assert!(!t.has("It is gone"));
    // One that is picked from the list is opened as what it is.
    let c = &mut t.p.talk.as_mut().unwrap().screen.chat;
    c.open("release notes");
    t.serve();
    assert!(!t.p.is_open());
    assert_eq!(t.both.main.chat.session, "release notes");
}

#[test]
fn nothing_that_was_written_is_lost_by_one_key() {
    let mut t = T::shop();
    t.go_to("Coupon codes");
    t.press(KeyCode::Char('e'));
    // What is as it was is left at once.
    t.press(KeyCode::Esc);
    assert!(t.p.entry.is_none());
    t.press(KeyCode::Char('e'));
    t.write(" and more");
    t.press(KeyCode::Esc);
    assert!(t.has("Esc again leaves it") && t.has("and more"));
    t.write("!");
    t.press(KeyCode::Esc);
    assert!(t.p.entry.is_some(), "it is another text by now");
    t.press(KeyCode::Esc);
    assert!(t.p.entry.is_none() && t.p.view == View::Tree);
    // What was begun in a chat is there again when that is.
    t.press(KeyCode::Enter);
    t.write("not sent yet");
    t.key(KeyCode::Char('x'), CTRL);
    t.press(KeyCode::Char('o'));
    t.press(KeyCode::Esc);
    assert_eq!(t.p.view, View::Tree);
    t.press(KeyCode::Enter);
    assert!(t.has("not sent yet"));
}

#[test]
fn what_went_wrong_keeps_its_lines_in_the_inbox() {
    let mut t = T::new(shop());
    t.all.inbox = vec![Waiting {
        session: "refunds".into(),
        why: Why {
            kind: WhyKind::Failed,
            text: "The provider refused: no credits\nGo on with /retry.".into(),
            ..Why::default()
        },
        ..Waiting::default()
    }];
    t.changed();
    t.serve();
    t.p.open_inbox();
    t.serve();
    let rows = t.rows();
    assert!(
        rows.iter().any(|r| r.trim() == "Go on with /retry."),
        "{rows:?}"
    );
}

#[test]
fn what_is_written_when_a_chat_goes_away_is_no_key_of_the_tree() {
    let mut t = T::shop();
    t.go_to("Product photos");
    t.press(KeyCode::Enter);
    t.write("drop");
    let id = t.id("Product photos");
    t.all.intents.retain(|i| i.id != id);
    t.changed();
    t.serve();
    assert!(t.p.view == View::Tree && t.has("It is gone"));
    let had = t.asked.len();
    for c in "s dry".chars() {
        t.later(100);
        t.strike(KeyCode::Char(c), KeyModifiers::NONE);
    }
    t.strike(KeyCode::Char('p'), KeyModifiers::NONE);
    assert_eq!(t.asked.len(), had, "{:?}", &t.asked[had..]);
    t.press(KeyCode::Char('p'));
    assert!(t.asked.len() > had);
}
