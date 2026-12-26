//! The todo tree and the inbox, with a stand-in for the server, compared with `screens.txt`.

use cheaphand_protocol::{
    AgentMode, AttachmentKind, Choice, OpenSession, Permissions, Proposal, Proposed, Review, Step,
    StepState,
};
use crossterm::event::KeyModifiers;
use serde_json::json;

use super::*;

struct T {
    p: Planner,
    main: Screen,
    /// What the server has.
    todo: Todo,
    asked: Vec<(String, Value)>,
    copied: Vec<String>,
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
    fn new(todo: Todo) -> Self {
        let mut c = Chat::new("/home/me/shop", "/home/me", OpenSession::default());
        c.now = 10_000;
        c.session = "main".into();
        let mut t = Self {
            p: Planner::new(BTreeMap::new()),
            main: Screen::new(c, Theme::dark(true)),
            todo,
            asked: Vec::new(),
            copied: Vec::new(),
            size: (72, 24),
        };
        t.p.set_now(10_000);
        t.serve();
        t
    }

    /// The tree in the pictures, opened.
    fn shop() -> Self {
        let mut t = Self::new(shop());
        t.p.open("");
        t.serve();
        t
    }

    fn serve(&mut self) {
        loop {
            let wishes = self.p.wishes(&mut self.main);
            if wishes.is_empty() {
                return;
            }
            for w in wishes {
                match w {
                    Wish::Copy(text) => self.copied.push(text),
                    Wish::Ask(to) => self.answer(to),
                }
            }
        }
    }

    fn answer(&mut self, to: To) {
        let (method, v) = match &to {
            To::Todo(a) => {
                let (m, v) = a.request();
                (m.to_owned(), v)
            }
            To::Talk(_, a) => a.request(),
        };
        let before = self.todo.clone();
        let mut opened = None;
        let answer = match method.as_str() {
            "todo.get" => Ok(json!(self.todo)),
            "todo.add" => {
                let n: NewItem = serde_json::from_value(v.clone()).unwrap();
                self.todo.add(n, 1).map(|id| json!({"id": id}))
            }
            "todo.change" => {
                let c: ItemChange = serde_json::from_value(v["change"].clone()).unwrap();
                let id = v["id"].as_u64().unwrap();
                self.todo.change(id, c, 1).map(|()| json!({}))
            }
            "todo.run" => {
                self.todo.run = v["on"].as_bool().unwrap_or(self.todo.run);
                self.todo.at_once = v["at_once"].as_u64().unwrap_or(self.todo.at_once);
                Ok(json!({}))
            }
            "session.open" => {
                let name = match (&v["beside"], &v["item"], &v["resume"]) {
                    (Value::String(b), ..) => format!("plan-{b}"),
                    (_, Value::Number(i), _) => format!("work-{i}"),
                    (.., r) => r.as_str().unwrap_or_else(|| panic!("{v}")).to_owned(),
                };
                opened = Some(name.clone());
                Ok(json!({"session": name}))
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
        if self.todo != before {
            self.changed();
        }
    }

    /// The server has something new to tell.
    fn changed(&mut self) {
        self.p.happened("", &Event::Todo.into());
    }

    fn press(&mut self, code: KeyCode) {
        self.key(code, KeyModifiers::NONE);
    }

    fn key(&mut self, code: KeyCode, m: KeyModifiers) {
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
        let at = self.p.draw(&mut b, &self.main.theme);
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
        crate::kept::check("todo/screens.txt", kept, name, &now);
    }

    fn id(&self, title: &str) -> u64 {
        let i = self.todo.items.iter().find(|i| i.title == title);
        i.unwrap_or_else(|| panic!("no {title}")).id
    }

    fn go_to(&mut self, title: &str) {
        let id = self.id(title);
        self.p.tree.choose(id);
        self.draw();
    }

    fn item(&mut self, title: &str) -> &mut Item {
        let id = self.id(title);
        self.todo.item_mut(id).unwrap()
    }

    /// The last thing that was asked by this name.
    fn last(&self, method: &str) -> &Value {
        let all = self.asked.iter().rev();
        { all }
            .find(|a| a.0 == method)
            .map_or(&Value::Null, |a| &a.1)
    }
}

fn shop() -> Todo {
    let mut t = Todo {
        run: true,
        at_once: 1,
        ..Todo::default()
    };
    let mut above: Vec<u64> = Vec::new();
    for l in [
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
        "    *Wish lists",
        "  *Product photos",
    ] {
        let title = l.trim_start();
        let deep = (l.len() - title.len()) / 2;
        above.truncate(deep);
        let n = NewItem {
            title: title.trim_start_matches('*').into(),
            outcome: "Someone can do it".into(),
            parent: above.last().copied().unwrap_or(0),
            ..NewItem::default()
        };
        let id = t.add(n, 1).unwrap();
        if !title.starts_with('*') {
            t.change(id, ItemChange::Ready { under: false }, 1).unwrap();
        }
        above.push(id);
    }
    for id in [3, 4] {
        t.change(id, ItemChange::Agree, 1).unwrap();
    }
    let step = |text: &str, state| Step {
        text: text.into(),
        state,
    };
    let i = t.item_mut(5).unwrap();
    i.stage = Stage::Working;
    i.session = "work-5".into();
    i.outcome = "One code at checkout takes off what it says, once, and a check shows it.".into();
    i.steps = vec![
        step("Look at how the total is made", StepState::Done),
        step("Keep the codes", StepState::Done),
        step("Take one off at checkout", StepState::Doing),
        step("Test it", StepState::Open),
    ];
    i.links = vec![
        Attachment {
            id: 1,
            kind: AttachmentKind::Web,
            name: "shop.dev/coupons".into(),
            target: "https://shop.dev/coupons".into(),
            ..Attachment::default()
        },
        review(),
    ];
    let i = t.item_mut(6).unwrap();
    i.stage = Stage::NeedsYou;
    i.session = "work-6".into();
    i.why = Some(asks(
        "How long can someone send things back?",
        &["14 days", "30 days"],
    ));
    t
}

fn asks(text: &str, choices: &[&str]) -> Why {
    let choice = |c: &&str| Choice {
        label: (*c).to_owned(),
        about: String::new(),
    };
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
            session: "work-5".into(),
            item: 5,
            review: Some(review()),
            ..Waiting::default()
        },
        Waiting {
            title: "Refunds".into(),
            why: asks(
                "How long can someone send things back?",
                &["14 days", "30 days"],
            ),
            session: "work-6".into(),
            item: 6,
            ..Waiting::default()
        },
        Waiting {
            title: "Words for the 2.0 release notes".into(),
            why: Why {
                kind: WhyKind::SaysDone,
                text: "They are in NOTES.md, a page long.".into(),
                ..Why::default()
            },
            session: "notes".into(),
            chat: "Words for the 2.0 release notes".into(),
            ..Waiting::default()
        },
    ]
}

const SHIFT: KeyModifiers = KeyModifiers::SHIFT;

#[test]
fn the_tree_as_it_is_drawn() {
    let mut t = T::shop();
    t.go_to("Refunds");
    t.check("the tree");
    t.press(KeyCode::Char('?'));
    t.check("the tree with all its keys");
    t.size = (40, 18);
    t.check("the tree in a small window");
    t.size = (12, 6);
    t.rows();
}

#[test]
fn nothing_is_in_it_at_first() {
    let mut t = T::new(Todo::default());
    assert!(!t.p.is_open() && t.p.waiting() == 0);
    t.p.open("");
    t.serve();
    t.check("an empty tree");
    t.press(KeyCode::Char('p'));
    assert!(!t.todo.run, "there is nothing to run yet");
    t.press(KeyCode::Esc);
    assert!(!t.p.is_open());
}

#[test]
fn a_new_item_is_typed_where_it_goes_and_opens_with_its_planning_chat() {
    let mut t = T::shop();
    t.go_to("Coupon codes");
    t.press(KeyCode::Char('a'));
    t.write("Gift cards");
    t.check("a new item");
    t.press(KeyCode::Tab);
    assert!(t.has("      · Gift cards") && t.has("shift-tab beside it"));
    t.press(KeyCode::BackTab);
    t.press(KeyCode::Enter);
    let n = t.last("todo.add");
    assert_eq!((&n["parent"], &n["before"]), (&json!(2), &json!(6)));
    let open = t.last("session.open");
    assert_eq!(
        (&open["beside"], &open["side"]),
        (&json!("item-13"), &json!("intent"))
    );
    t.check("a new item with its chat");
    t.write("a card of 20");
    t.press(KeyCode::Enter);
    assert_eq!(t.last("session.prompt")["session"], "plan-item-13");
    // It goes back to the tree, and the chat isn't ended by that.
    t.press(KeyCode::Esc);
    assert_eq!(t.p.view, View::Tree);
    assert_eq!(t.last("session.leave")["session"], "plan-item-13");
    assert_eq!(t.p.tree.at, 13);
    assert!(t.asked.iter().all(|a| a.0 != "session.close"));
    // One that holds others gets the new one under it.
    t.go_to("Checkout");
    t.press(KeyCode::Char('a'));
    t.press(KeyCode::Enter);
    assert!(t.p.entry.is_none(), "without a title nothing is added");
    t.press(KeyCode::Char('a'));
    t.write("Taxes");
    t.press(KeyCode::Enter);
    let n = t.last("todo.add");
    assert_eq!((&n["parent"], &n["before"]), (&json!(2), &Value::Null));
}

#[test]
fn a_title_after_the_command_makes_an_item() {
    let mut t = T::new(Todo::default());
    t.p.open("Take coupon codes");
    t.serve();
    assert_eq!(t.todo.items[0].title, "Take coupon codes");
    assert_eq!(t.p.view, View::Item(1));
    assert!(t.has("Not said yet") && t.has("Planning chat"));
}

#[test]
fn keys_change_the_chosen_item() {
    let mut t = T::shop();
    t.go_to("Wish lists");
    t.press(KeyCode::Char('r'));
    assert!(!t.item("Wish lists").draft);
    t.press(KeyCode::Char('d'));
    assert!(t.item("Wish lists").draft);
    // One that doesn't say what done means is asked for that first.
    t.item("Wish lists").outcome.clear();
    t.changed();
    t.serve();
    t.press(KeyCode::Char('r'));
    assert!(t.has("Say what done means first"));
    t.write("lists are kept");
    t.press(KeyCode::Enter);
    let i = t.item("Wish lists");
    assert_eq!((i.outcome.as_str(), i.draft), ("lists are kept", false));
    t.press(KeyCode::Char('e'));
    t.key(KeyCode::Enter, SHIFT);
    t.write("and shared");
    t.check("what done means");
    t.press(KeyCode::Enter);
    assert_eq!(t.item("Wish lists").outcome, "lists are kept\nand shared");
    t.press(KeyCode::Char('t'));
    t.write("!");
    t.press(KeyCode::Enter);
    t.item("Wish lists!");
    t.press(KeyCode::Char('p'));
    assert!(!t.todo.run && t.has("Todo  paused"));
    t.press(KeyCode::Char('+'));
    t.press(KeyCode::Char('+'));
    t.press(KeyCode::Char('-'));
    assert_eq!(t.todo.at_once, 2);
    t.press(KeyCode::Char('-'));
    t.press(KeyCode::Char('-'));
    assert_eq!(t.todo.at_once, 1);
}

#[test]
fn items_move_with_shift() {
    let mut t = T::shop();
    let under = |t: &T, id| t.todo.under(id).map(|i| i.id).collect::<Vec<_>>();
    t.go_to("Receipts by e-mail");
    t.key(KeyCode::Up, SHIFT);
    assert_eq!(under(&t, 2), [3, 4, 5, 7, 6, 8]);
    t.key(KeyCode::Down, SHIFT);
    t.key(KeyCode::Down, SHIFT);
    assert_eq!(under(&t, 2), [3, 4, 5, 6, 8, 7]);
    t.key(KeyCode::Down, SHIFT);
    assert_eq!(under(&t, 2), [3, 4, 5, 6, 8, 7], "it is the last one");
    t.key(KeyCode::Right, SHIFT);
    assert_eq!(under(&t, 8), [7]);
    t.key(KeyCode::Left, SHIFT);
    t.key(KeyCode::Left, SHIFT);
    assert_eq!(
        under(&t, 1),
        [2, 7, 9, 12],
        "it stands behind the one it was in"
    );
    assert_eq!(t.p.tree.at, 7);
}

#[test]
fn what_is_at_work_is_only_dropped_when_that_is_meant() {
    let mut t = T::shop();
    t.go_to("Coupon codes");
    t.press(KeyCode::Char('x'));
    assert_eq!(t.item("Coupon codes").stage, Stage::Working);
    assert!(t.has("x again drops it"));
    t.press(KeyCode::Up);
    t.press(KeyCode::Down);
    t.press(KeyCode::Char('x'));
    assert_eq!(t.item("Coupon codes").stage, Stage::Working, "asked anew");
    t.press(KeyCode::Char('x'));
    assert_eq!(t.item("Coupon codes").stage, Stage::Dropped);
    t.press(KeyCode::Char('r'));
    assert_eq!(t.item("Coupon codes").stage, Stage::Open);
    t.go_to("Product photos");
    t.press(KeyCode::Char('x'));
    assert_eq!(t.item("Product photos").stage, Stage::Dropped);
    t.press(KeyCode::Char('x'));
    t.press(KeyCode::Char('x'));
    assert!(t.todo.item(12).is_none());
}

#[test]
fn a_question_is_answered_by_its_number_or_in_words() {
    let mut t = T::shop();
    t.go_to("Refunds");
    t.press(KeyCode::Char('2'));
    let answer = json!({"session": "work-6", "id": "q1", "text": "30 days"});
    assert_eq!(*t.last("session.reply"), answer);
    let mut t = T::shop();
    t.go_to("Refunds");
    t.press(KeyCode::Char('3'));
    t.write("a year");
    t.press(KeyCode::Enter);
    assert_eq!(t.last("session.reply")["text"], "a year");
    let mut t = T::shop();
    t.item("Refunds").why.as_mut().unwrap().kind = WhyKind::Permission;
    t.changed();
    t.serve();
    t.go_to("Refunds");
    t.click("2 no");
    assert_eq!(t.last("session.answer")["decision"], "deny");
}

#[test]
fn the_user_says_whether_it_is_done() {
    let mut t = T::shop();
    let done = Why {
        text: "Codes come off once. ".repeat(12),
        ..Why::default()
    };
    let i = t.item("Refunds");
    i.why = Some(done.clone());
    t.changed();
    t.serve();
    t.go_to("Refunds");
    t.check("says it's done");
    t.press(KeyCode::Char('n'));
    t.write("no tests");
    t.press(KeyCode::Enter);
    assert_eq!(t.last("todo.change")["change"]["text"], "no tests");
    assert_eq!(t.item("Refunds").stage, Stage::Open);
    let i = t.item("Refunds");
    (i.stage, i.why) = (Stage::NeedsYou, Some(done));
    t.changed();
    t.serve();
    t.press(KeyCode::Char('y'));
    assert_eq!(t.item("Refunds").stage, Stage::Done);
}

#[test]
fn an_item_shows_beside_its_agent() {
    let mut t = T::shop();
    t.size = (120, 26);
    t.go_to("Coupon codes");
    t.press(KeyCode::Enter);
    assert_eq!(t.last("session.open")["item"], 5);
    t.check("an item at work");
    t.size = (72, 30);
    t.check("an item at work in a narrow window");
    // Its agent is told from here, and leaving it stops nothing.
    t.p.happened("work-5", &Event::Busy.into());
    assert!(t.p.is_moving() && t.has("Ctrl-C stops"));
    t.write("no cents");
    t.press(KeyCode::Enter);
    assert_eq!(t.last("session.prompt")["text"], "no cents");
    t.key(KeyCode::Char('x'), KeyModifiers::CONTROL);
    t.press(KeyCode::Char('o'));
    t.check("what is known of an item");
    t.click("shop.dev");
    assert_eq!(t.copied, ["https://shop.dev/coupons"]);
    t.click("Take coupon codes");
    assert_eq!(t.last("review.read")["id"], 7);
    assert!(t.p.at_chat);
    t.p.happened("work-5", &Event::Idle { aborted: false }.into());
    t.press(KeyCode::Esc);
    assert_eq!(t.p.view, View::Tree);
    assert!(t.asked.iter().all(|a| a.0 != "session.abort"));
}

#[test]
fn the_chat_goes_from_planning_to_work() {
    let mut t = T::shop();
    t.go_to("Receipts by e-mail");
    t.press(KeyCode::Enter);
    assert!(t.has("Planning chat"));
    let i = t.item("Receipts by e-mail");
    (i.stage, i.session) = (Stage::Working, "work-7".into());
    t.changed();
    t.serve();
    assert!(t.has("Its agent"));
    assert_eq!(t.last("session.open")["item"], 7);
    // To break it up it is planned all the same, for as long as the user wants that.
    t.press(KeyCode::Esc);
    t.press(KeyCode::Char('i'));
    t.changed();
    t.serve();
    assert!(t.has("Planning chat"));
    // Once it is gone there is nothing to show.
    t.todo.change(7, ItemChange::Delete, 1).unwrap();
    t.changed();
    t.serve();
    assert_eq!(t.p.view, View::Tree);
    assert!(t.has("It is gone."));
}

fn proposal() -> Proposal {
    let one = |title: &str, outcome: &str, under| Proposed {
        title: title.into(),
        outcome: outcome.into(),
        under,
    };
    Proposal {
        outcome: "Someone can keep a list, and send it to others.".into(),
        items: vec![
            one("Keep a list", "It is there after signing in again.", None),
            one("Name it", "It shows its name.", Some(0)),
            one("Send it", "Others see it without signing in.", None),
        ],
        ..Proposal::default()
    }
}

#[test]
fn a_proposal_is_ticked_and_changed_before_it_goes_in() {
    let mut t = T::shop();
    t.go_to("Wish lists");
    t.press(KeyCode::Enter);
    t.item("Wish lists").proposal = Some(proposal());
    t.changed();
    t.serve();
    t.size = (120, 26);
    t.check("a proposal");
    t.size = (60, 26);
    t.check("a proposal in a narrow window");
    t.press(KeyCode::Tab);
    assert!(t.p.at_chat && t.has("Ask, or say what you're after"));
    t.key(KeyCode::Char('x'), KeyModifiers::CONTROL);
    t.press(KeyCode::Char('o'));
    t.press(KeyCode::Down);
    t.press(KeyCode::Down);
    t.press(KeyCode::Char(' '));
    assert!(t.has("[ ] Name it") && t.has("enter add 2 as ready"));
    t.press(KeyCode::Down);
    t.press(KeyCode::Char('e'));
    t.write(" Quickly.");
    t.press(KeyCode::Enter);
    t.click("[x] Done when");
    t.press(KeyCode::Enter);
    let c = &t.last("todo.change")["change"];
    assert_eq!((&c["do"], &c["ready"]), (&json!("accept"), &json!(true)));
    assert_eq!(c["outcome"], Value::Null);
    assert_eq!(
        c["items"][1]["outcome"],
        "Others see it without signing in. Quickly."
    );
    assert_eq!(t.todo.under(11).count(), 2);
    assert!(t.p.picks.is_none() && t.p.view == View::Item(11));
}

#[test]
fn a_proposal_takes_no_keys_from_what_is_being_typed() {
    let mut t = T::shop();
    t.go_to("Wish lists");
    t.press(KeyCode::Enter);
    t.write("also");
    t.item("Wish lists").proposal = Some(proposal());
    t.changed();
    t.serve();
    t.write(" n");
    assert_eq!(t.p.front().unwrap().editor.text(), "also n");
    t.key(KeyCode::Char('x'), KeyModifiers::CONTROL);
    t.press(KeyCode::Char('o'));
    t.press(KeyCode::Char('n'));
    assert_eq!(t.last("todo.change")["change"]["do"], "refuse");
    assert!(!t.has("Proposed"));
}

#[test]
fn the_inbox_as_it_is_drawn() {
    let mut todo = shop();
    todo.inbox = inbox();
    let mut t = T::new(todo);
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
    t.p.tree.todo.inbox[1].why = runs;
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
fn what_waits_is_dealt_with_from_the_inbox() {
    let mut todo = shop();
    todo.inbox = inbox();
    let mut t = T::new(todo);
    t.p.open_inbox();
    t.serve();
    // The review shows in the chat of its agent, and Esc comes back.
    t.press(KeyCode::Enter);
    assert_eq!(t.last("session.open")["resume"], "work-5");
    assert_eq!(t.last("review.read")["session"], "work-5");
    assert_eq!(t.p.view, View::Item(5));
    t.press(KeyCode::Esc);
    assert_eq!(t.p.view, View::Inbox);
    t.todo.inbox.remove(0);
    t.press(KeyCode::Char('y'));
    assert_eq!(t.item("Coupon codes").stage, Stage::Done);
    assert_eq!(t.p.waiting(), 2);
    t.press(KeyCode::Down);
    t.press(KeyCode::Enter);
    assert!(t.p.view == View::Chat && t.has(" Chat"));
    t.press(KeyCode::Esc);
    t.press(KeyCode::Down);
    t.todo.inbox.pop();
    t.press(KeyCode::Char('y'));
    let seen = t.last("about.change");
    assert_eq!(
        (&seen["session"], &seen["change"]["do"]),
        (&json!("notes"), &json!("unread"))
    );
    t.press(KeyCode::Esc);
    assert!(!t.p.is_open());
}

#[test]
fn what_waits_in_the_conversation_itself_shows_there() {
    let mut todo = shop();
    let mut w = inbox().remove(0);
    (w.session, w.item) = ("main".into(), 0);
    todo.inbox = vec![w];
    let mut t = T::new(todo);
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
    let asks = t.main.effects();
    let reads = |e: &Effect| matches!(e, Effect::Ask(Ask::ReviewRead { .. }));
    assert!(asks.iter().any(reads), "{asks:?}");
}

#[test]
fn the_mouse_chooses_folds_and_scrolls() {
    let mut t = T::shop();
    t.click("Refunds");
    assert_eq!(t.p.tree.at, 6);
    t.click("▾ Checkout");
    assert!(!t.has("Refunds") && t.has("▸ Checkout"));
    t.click("▸ Checkout");
    t.size.1 = 14;
    t.p.follow = false;
    t.p.from = 0;
    t.mouse(MouseEventKind::ScrollDown, 5, 5);
    assert!(!t.has("Open the shop"));
    t.mouse(MouseEventKind::ScrollUp, 5, 5);
    assert!(t.has("Open the shop"));
    t.click("Coupon codes");
    t.click("Coupon codes");
    assert_eq!(t.p.view, View::Item(5));
    t.p.at_chat = false;
    t.click("esc back");
    assert_eq!(t.p.view, View::Tree);
    t.click("a add");
    assert!(t.p.entry.is_some());
}

#[test]
fn long_and_wide_titles_fit() {
    let mut t = T::shop();
    t.item("Refunds").title =
        "返金はいつまでできますか、そして誰が払いますか、教えてください".into();
    t.item("Checkout").title = "Everything between the cart and the receipt that a customer sees, in every country we sell to".into();
    t.item("Codes for one customer only").title = "🧾".repeat(40);
    t.changed();
    t.serve();
    t.size = (50, 22);
    t.p.tree.at = 6;
    t.check("long and wide titles");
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
    let a = TodoAsk::Change {
        id: 12,
        change: ItemChange::Agree,
    };
    t.p.tree.todo.item_mut(12).unwrap().stage = Stage::Done;
    t.p.told(&a, Err("That can't be.".into()));
    t.serve();
    assert!(t.has("That can't be."));
    assert_eq!(t.p.tree.todo.item(12).unwrap().stage, Stage::Open);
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
    assert!(
        again.contains(&"todo.get") && again.contains(&"session.open"),
        "{again:?}"
    );
    // A chat that was left before it was there is left once it is.
    t.press(KeyCode::Esc);
    t.press(KeyCode::Enter);
    let open = To::Talk(1, Ask::Open(Box::default()));
    t.p.answered(open, Ok(json!({"session": "late"})));
    t.serve();
    assert_eq!(t.last("session.leave")["session"], "late");
}

#[test]
fn the_bottom_line_tells_only_when_something_waits() {
    let mut t = T::new(Todo::default());
    let line = |s: &mut Screen| s.facts(60).text();
    assert!(!line(&mut t.main).contains("wait"));
    t.main.waiting = 3;
    assert!(line(&mut t.main).starts_with("3 wait for you, /inbox"));
    t.main.waiting = 1;
    assert!(line(&mut t.main).starts_with("1 waits for you, /inbox"));
}
