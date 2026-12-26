//! What the window looks like, compared with the pictures beside this file.

extern crate gpui_kit as gpui;

mod scene;

use cheaphand_protocol::{AgentUse, Event, ModelUse, Parts, SessionUse, Spending, Tally, Way};
use scene::{Scene, answer, delta, done, end, permission, start, user, wide};

const DIFF: &str = "diff --git a/src/cart.rs b/src/cart.rs
index 1..2 100644
--- a/src/cart.rs
+++ b/src/cart.rs
@@ -1,6 +1,5 @@
 /// What the customer pays.
 pub fn total(items: &[u32], coupon: u32) -> u32 {
     let sum: u32 = items.iter().sum();
-    let sum = sum - coupon;
-    sum - coupon
+    sum.saturating_sub(coupon) // never below 0
 }
diff --git a/tests/cart.rs b/tests/cart.rs
new file mode 100644
--- /dev/null
+++ b/tests/cart.rs
@@ -0,0 +1,3 @@
+#[test]
+fn a_big_coupon() {
+}
";

#[test]
fn a_new_session() {
    let mut s = Scene::ready();
    s.check("new");
}

#[test]
fn a_task_that_is_done() {
    let mut s = Scene::ready();
    done(&mut s);
    s.check("done");
}

#[test]
fn an_error_offers_a_way_on() {
    let mut s = Scene::ready();
    let fails = |text: &str, way| Event::Error {
        text: text.into(),
        way,
    };
    s.all([
        user("run the checks and fix what fails"),
        Event::Busy,
        fails(
            "The connection to the model broke off.\nCheck the network, then go on with /retry.",
            Way::Retry,
        ),
        Event::Idle { aborted: false },
        Event::Busy,
        start("1", "bash", "cargo test -q"),
        end("1", true, "ok. 24 passed", 900),
        fails(
            "The model's provider wants more credits: none are left.\nPick another model with /model, or look at your Copilot plan's allowance. Then go on with /retry.",
            Way::Model,
        ),
    ]);
    // Where the button comes to stand; there is none while the turn may go on.
    let again = |s: &mut Scene| {
        s.draw();
        s.click(522., 289.);
        s.settle();
        s.asked("session.retry").len()
    };
    assert_eq!(again(&mut s), 0);
    s.on(Event::Idle { aborted: false });
    s.point(10., 500.);
    s.check("failed");
    assert_eq!(again(&mut s), 1);
    s.on(Event::Busy);
    assert_eq!(again(&mut s), 1);
}

#[test]
fn a_question_waits() {
    let mut s = Scene::ready();
    s.all([
        user("run the checks and fix what fails"),
        Event::Busy,
        delta("I'll run the tests"),
        delta(" of the cart first."),
        answer("I'll run the tests of the cart first."),
        start("1", "bash", "cargo test -q cart 2>&1 | tail -20"),
        permission(
            "1",
            "cargo test -q cart 2>&1 | tail -20",
            &["bash(cargo test:*)"],
        ),
    ]);
    s.check("question");
}

#[test]
fn a_diff_in_the_light() {
    let mut s = Scene::sized(1180., 760., "light").readied();
    done(&mut s);
    s.on(Event::Diff {
        turn: "t".into(),
        since: false,
        text: DIFF.into(),
    });
    s.check("diff-light");
}

#[test]
fn commands_are_offered() {
    let mut s = Scene::ready();
    s.write("/re");
    s.check("commands");
}

#[test]
fn the_tree() {
    use cheaphand_desktop::desk::Action;
    let mut s = wide();
    s.send(Action::Go {
        session: "api".into(),
        cwd: scene::OWN.into(),
    });
    let api = |e: Event| (String::from("api"), e);
    for (id, e) in [
        api(scene::ready()),
        api(user(
            "Rework the payment API so that a card can be charged twice only on purpose. Make a session for moving the callers and one for the docs.",
        )),
        api(Event::Busy),
        api(answer(
            "I'll make the two sessions, and have who calls it looked up here.",
        )),
        api(start("1", "agent", "Find who calls the old API")),
        api(start("2", "agent", "Move the callers over")),
        api(made("2", "move", "Move the callers over")),
        api(start("3", "agent", "Update the API docs")),
        api(made("3", "docs", "Update the API docs")),
    ] {
        s.happened(&id, e.into());
    }
    s.check("tree");
    s.on_all(
        "api",
        [
            end("1", true, "Three places call the old API: the cart, the invoice and the admin page. None of them handles a card that is refused.", 74_000),
            answer("Only three places call it. The two sessions are in the tree, and go their own way."),
        ],
    );
    s.check("children");
}

fn made(call: &str, session: &str, title: &str) -> Event {
    Event::Child {
        call: call.into(),
        child: session.into(),
        title: title.into(),
        handed: false,
    }
}

#[test]
fn what_fills_the_context() {
    let mut s = wide();
    let part = |name: &str, tokens| cheaphand_protocol::ContextPart {
        name: name.into(),
        tokens,
    };
    s.on(scene::ready());
    s.on(user("How is the cart paid for?"));
    s.on(answer("By card, in `src/cart.rs`."));
    s.on(Event::Context {
        parts: vec![
            part("system prompt", 1_980),
            part("tools", 540),
            part("MCP tools", 260),
            part("conversation", 9_400),
        ],
        loaded: vec![
            part("the prompt of profile \"full\"", 180),
            part("folder, system and date", 40),
            part("6 skills", 310),
            part("AGENTS.md", 1_450),
            part("the tool bash", 210),
            part("the tool agent", 170),
            part("the tool ask", 90),
            part("the tools of MCP servers", 260),
            part("the pinned intent", 60),
        ],
        limit: 200_000,
        compact_at: 160_000,
        profile: "full".into(),
    });
    s.check("context");
}

fn took(requests: u64, milli: u64, input: u64, output: u64) -> Tally {
    Tally {
        requests,
        input,
        output,
        nano: milli * 1_000_000,
        ..Tally::default()
    }
}

#[test]
fn what_was_used() {
    let mut s = wide();
    s.on(scene::ready());
    s.on(user("Find out why the coupon is off twice"));
    s.on(answer("It comes off in two lines of `src/cart.rs`."));
    let agent = |call: &str, above: &str, task: &str, milli| AgentUse {
        call: call.into(),
        above: above.into(),
        task: task.into(),
        model: "gpt-x-mini".into(),
        used: took(3, milli, 21_000, 900),
    };
    let of = |model: &str, used| ModelUse {
        model: model.into(),
        used,
    };
    let part = Tally {
        untold: 1,
        ..took(8, 450, 44_100, 1_812)
    };
    s.on(Event::Spending {
        spending: Box::new(Spending {
            turn: Parts {
                talk: took(4, 1_840, 61_000, 2_100),
                agents: took(3, 210, 21_000, 900),
                ..Parts::default()
            },
            session: Parts {
                talk: took(31, 14_300, 612_000, 18_400),
                agents: took(6, 430, 42_000, 1_800),
                compacting: took(1, 900, 88_000, 1_300),
                checks: Tally {
                    untold: 1,
                    ..took(2, 20, 2_100, 12)
                },
                ..Parts::default()
            },
            beside: vec![SessionUse {
                how: "side".into(),
                used: took(2, 610, 24_000, 700),
                ..SessionUse::default()
            }],
            models: vec![
                of("gpt-x", took(34, 15_810, 724_000, 20_400)),
                of("gpt-x-mini", part),
            ],
            agents: vec![
                agent("a", "", "Find every caller of total()", 210),
                agent("b", "a", "Read the tests", 220),
            ],
            under: 2,
            below: took(12, 4_200, 160_000, 5_000),
            ..Spending::default()
        }),
    });
    s.check("usage");
}

#[test]
fn what_a_turn_took_shows_when_you_point_at_its_end() {
    let mut s = Scene::ready();
    scene::done(&mut s);
    s.on(Event::Spent {
        turn: "t".into(),
        used: took(5, 1_840, 61_000, 2_100),
    });
    s.settle();
    // It is at the end of the turn, and the sum of the session in the line below.
    s.point(20., 700.);
    s.on(Event::Usage {
        context: 61_000,
        limit: 200_000,
        compact_at: 160_000,
        input: 140_000,
        output: 6_200,
        cached: 90_000,
        millicredits: 4_310,
        requests: 9,
        untold: 0,
    });
    s.check("turn-cost-always");
    let shown = s.image();
    // A click on the sum asks for all of it.
    s.click(1015., 718.);
    assert_eq!(s.asked("session.usage").len(), 1);
    s.point(20., 700.);
    // Without it, it shows to who points there.
    s.set("show_credits", "false");
    s.happened("", Event::Settings.into());
    let quiet = s.image();
    assert!(quiet != shown, "the setting does nothing");
    s.point(600., 500.);
    s.check("turn-cost");
    assert!(s.image() != quiet, "nothing showed");
}

#[test]
fn nothing_is_open_yet() {
    let mut s = wide();
    s.check("opening");
}

#[test]
fn a_session_under_another() {
    let mut s = wide();
    let (x, y) = s.row("Ship the new checkout");
    s.point(x, y);
    s.check("tree-add");
    s.click(238., y);
    s.check("tree-under");
    s.send(cheaphand_desktop::desk::Action::Add);
    s.check("tree-where");
}

const CART: &str = r#"//! What a customer has picked, and what it costs.

use crate::card::Card;
use crate::error::Refused;

/// A thing in the cart and how often it was put there.
#[derive(Debug, Clone)]
pub struct Item {
    pub name: String,
    pub price: u32,
    pub count: u32,
}

#[derive(Debug, Default)]
pub struct Cart {
    items: Vec<Item>,
    coupon: u32,
    paid: bool,
}

impl Cart {
    pub fn add(&mut self, item: Item) {
        self.items.push(item);
    }

    /// What the customer pays, in cents.
    pub fn total(&self) -> u32 {
        let sum: u32 = self.items.iter().map(|i| i.price * i.count).sum();
        sum - self.coupon
    }

    /// Charges the card.
    pub fn pay(&mut self, card: &Card) -> Result<(), Refused> {
        card.charge(self.total())?;
        self.paid = true;
        Ok(())
    }
}
"#;

#[test]
fn pairing() {
    use cheaphand_desktop::desk::Action;
    use cheaphand_desktop::pair::Pairing;
    let mut s = wide();
    s.send(Action::Go {
        session: "api".into(),
        cwd: scene::OWN.into(),
    });
    s.on_all(
        "api",
        [
            scene::ready(),
            user("A card must not be charged twice unless somebody means it."),
            Event::Busy,
            answer("`pay` never looks at whether the cart was paid. I'll have it refuse the second time, and add a way to charge again on purpose."),
            start("1", "bash", "rg -n 'charge\\(' src"),
            end("1", true, "src/cart.rs:34\nexit 0", 12),
            start("2", "read", "src/cart.rs"),
            end("2", true, CART, 3),
        ],
    );
    let file = |path: &str, text: &str| {
        Action::Pair(Pairing::File {
            path: path.into(),
            text: text.into(),
        })
    };
    s.send(Action::Pair(Pairing::Toggle));
    s.send(file("src/error.rs", "pub enum Refused {\n    Card,\n}\n"));
    s.send(file("src/cart.rs", CART));
    // As the agent's words come in, some letters at a time.
    let old = "    /// Charges the card.\n    pub fn pay(&mut self, card: &Card) -> Result<(), Refused> {\n        card.charge(self.total())?;\n";
    let new = "    /// Charges the card, once.\n    pub fn pay(&mut self, card: &Card) -> Result<(), Refused> {\n        if self.paid {\n            return Err(Refused::Paid);\n        }\n        card.cha";
    let edits = serde_json::json!({"path": "src/cart.rs", "edits": [{"old": old, "new": new}]});
    let args = edits.to_string();
    let args: Vec<char> = args.trim_end_matches("\"}]}").chars().collect();
    for piece in args.chunks(9) {
        s.send(Action::Pair(Pairing::Piece {
            call: "3".into(),
            tool: "edit".into(),
            piece: piece.iter().collect(),
        }));
    }
    s.check("pair");
    s.send(Action::Pair(Pairing::Follow(false)));
    s.check("pair-stays");
}
