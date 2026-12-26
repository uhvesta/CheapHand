//! A project and a scripted model to try a front end with, without an account. It prints the
//! environment to start cheaphand with, and stays until its input ends:
//!
//!     cargo run -p cheaphand-testkit --bin demo

use std::cmp::Ordering;
use std::io::stdin;
use std::time::Duration;

use cheaphand_testkit::{Forge, Say, Script, World, bash, call, says};
use serde_json::{Value, json};

const CART: &str = "/// What the customer pays.\npub fn total(items: &[u32], coupon: u32) -> u32 {\n    let sum: u32 = items.iter().sum();\n    let sum = sum - coupon;\n    sum - coupon\n}\n";

/// Goes well once the coupon can't make the total wrap around.
const TESTS: &str = "for i in $(seq 1 24); do echo \"test cart::case_$i ... ok\"; done; echo\nif grep -q saturating src/cart.rs; then echo 'test result: ok. 24 passed'; else echo 'test result: FAILED. 23 passed; 1 failed'; exit 101; fi\n";

const FIXED: &str = "The coupon was taken off **twice**: once when `sum` was made again, and once more in the last line. It is fixed in `src/cart.rs`:\n\n```rust\n/// What the customer pays.\npub fn total(items: &[u32], coupon: u32) -> u32 {\n    let sum: u32 = items.iter().sum();\n    sum.saturating_sub(coupon)\n}\n```\n\n- A coupon worth more than the cart now makes it **0** and no longer wraps around\n- The check passes with and without a coupon\n\n| Cart | Coupon | Before | Now |\n|---|--:|--:|--:|\n| 20 | 5 | 10 | 15 |\n| 3 | 5 | overflow | 0 |";

const INTENT: &str = "```intent\nWhat: A coupon comes off exactly once\nWhy: Two customers paid too little last week\nDone when: 20 and 5 make 15, 3 and 5 make 0, and a check shows it\nLeave alone: How coupons are kept\n```";

/// Makes a change on a branch of its own, in two commits, and leaves a file that isn't committed.
const CHANGE: &str = r#"git switch -qc coupon-once
sed -i -e '/let sum = sum - coupon;/d' -e 's/sum - coupon$/sum.saturating_sub(coupon)/' src/cart.rs
git -c user.name=demo -c user.email=demo@localhost commit -qam 'Take the coupon off once'
printf '\n#[test]\nfn a_big_coupon_makes_it_free() {\n    assert_eq!(total(&[3], 5), 0);\n    assert_eq!(total(&[20], 5), 15);\n}\n' >> src/cart.rs
sed -i 's/pub struct/\/\/\/ What a customer brings along, in cents.\n&/' src/coupon.rs
git -c user.name=demo -c user.email=demo@localhost commit -qam 'Test a coupon that is worth more than the cart'
printf '# Shop\n\nA coupon comes off once, and never below 0.\n' > README.md
git log --oneline"#;

const SEND: &str = r#"cheaphand review --title "Take the coupon off once" --body - <<'EOF'
**What:** The coupon comes off once, and one that is worth more than the cart makes it 0.

**Why:** `total` took it off **twice**, so two customers paid too little last week.

**Approach:** The second subtraction is gone, and the first can't go below 0.

**Tested:** `sh test.sh`, with a new test for a coupon that is worth more than the cart.
EOF"#;

fn talk(s: Say) -> Say {
    s.paced(Duration::from_millis(20)).tokens(9_400).costs(340)
}

/// What a sub-agent says costs less.
fn helps(s: Say) -> Say {
    s.tokens(2_100).costs(45)
}

/// The goal of the session that codes for customers are laid out in, as its agent writes it down.
const GOAL: &str = r#"cheaphand intents lay - <<'EOF'
{"id": "this", "title": "Codes for customers", "intent": "What: Customers who bought once get a code by e-mail that takes 5 off their next order\nWhy: Few of them come back\nDone when: Somebody who paid has one mail with a code, and it takes 5 off one order within a year"}
EOF"#;

/// The first level under it.
const LEVEL: &str = r#"cheaphand intents lay - <<'EOF'
[
  {"title": "Take a code at checkout", "open": "A field for it. Can a code be used more than once?", "prompt": "Work out every price by hand before you change how it is added up, and show me the sum.\nLeave `coupon.rs` alone."},
  {"title": "Say when a code ran out", "open": "It holds for a year. What does the customer read after that?"},
  {"title": "Send codes by e-mail", "open": "The shop sends no mail yet. What sends it, and when?"}
]
EOF"#;

fn lays(list: &Value) -> Say {
    bash(&format!("cheaphand intents lay - <<'EOF'\n{list:#}\nEOF"))
}

/// What a session with a draft comes to.
const FOUND: &str = "That is all I need to know.\n\n```intent\nWhat: Each customer gets one code by e-mail\nWhy: They come back sooner with one\nDone when: A customer who paid has one mail with a code, and paying again sends no other\nFound: The shop knows the address since `src/coupon.rs`\n```";

/// The steps of an agent that works on an intent, of which it is at one.
fn steps(at: usize) -> Say {
    let all = ["Read the cart", "Take the code off once", "Test it"];
    let state = |n: usize| match n.cmp(&at) {
        Ordering::Less => "done",
        Ordering::Equal => "doing",
        Ordering::Greater => "open",
    };
    let step = |(n, text): (usize, &&str)| json!({"text": text, "state": state(n)});
    let all: Vec<_> = all.iter().enumerate().map(step).collect();
    call("progress", json!({"steps": all}))
}

fn script() -> Script {
    // What every profile has: the default one has no tools for files.
    let edit = "sed -i -e '/let sum = sum - coupon;/d' -e 's/sum - coupon$/sum.saturating_sub(coupon)/' src/cart.rs";
    let tests = "sh test.sh";
    Script::new([
        talk(
            says("I'll look at the code first.")
                .and("bash", json!({"command": "cat src/cart.rs"}))
                .and("bash", json!({"command": "cat README.md"})),
        ),
        talk(bash("cat src/coupon.rs")),
        talk(bash(tests)),
        talk(bash(edit)),
        talk(bash(tests)),
        talk(says(FIXED)),
    ])
    // The tree of intents: one that lays it out, one that is found out first, and those worked on.
    .when("lay out", [
        talk(bash("cat src/coupon.rs src/cart.rs")),
        talk(says("The cart takes one coupon off, as a number that somebody typed in. Nothing knows of codes or customers yet, and the shop sends no mail.\n\nFirst the goal, before I break anything up. **Who should get a code**: everybody, or only customers who bought something?")),
        talk(says("Then I'd write the goal down like this:\n\n- **What:** Customers who bought once get a code by e-mail that takes 5 off their next order\n- **Why:** Few of them come back\n- **Done when:** Somebody who paid has one mail with a code, and it takes 5 off one order within a year\n\nIs that it?")),
        talk(bash(GOAL)),
        talk(says("The goal is written down. It falls into three, in this order:\n\n1. **Take a code at checkout:** a field for it, and what it takes off\n2. **Say when a code ran out:** they hold for a year\n3. **Send codes by e-mail:** one to each who paid\n\nShould I make these drafts?")),
        talk(bash(LEVEL)),
        talk(says("Three drafts are there. **Take a code at checkout** is next. Can a code be used more than once?")),
        talk(says("Then I'd write it down like this:\n\n- **What:** A field for a code at checkout\n- **Done when:** 20 with a code for 5 makes 15, the same code does nothing the second time, and `test.sh` shows both\n\nIs that it?")),
        talk(lays(&json!({"id": "Take a code at checkout", "intent": "What: A field for a code at checkout\nDone when: 20 with a code for 5 makes 15, the same code does nothing the second time, and `test.sh` shows both\nFound: `src/cart.rs:4` takes the coupon off"}))),
        talk(says("The first of three is settled, and one agent can do it. **Say when a code ran out** is next. What should the customer read then?")),
        talk(lays(&json!([
            {"id": "Say when a code ran out", "intent": "What: Codes that end after a year\nDone when: An older code takes nothing off, and the customer reads that it ran out"},
            {"id": "Send codes by e-mail", "intent": "What: Each customer gets one code by e-mail once they paid\nDone when: One mail with a code for one paid order, and paying again sends no other"}
        ]))),
        talk(says("All three are settled. The first two are for one agent each. **Send codes by e-mail** is more than that, and falls into two:\n\n1. **Pick who sends the mail:** the shop has no provider yet\n2. **Write the mail:** what it says, and when it goes out\n\nShould I make these drafts under it?")),
        talk(lays(&json!({"id": "Send codes by e-mail", "under": [
            {"title": "Pick who sends the mail", "open": "Is there an account with a provider?"},
            {"title": "Write the mail", "open": "What does it say?"}
        ]}))),
        talk(says("They are there. **Pick who sends the mail** is next. Is there an account with a provider already?")),
    ])
    .when("Title: Say when a code ran out", [
        talk(steps(0)),
        talk(bash("cat src/coupon.rs")).after(Duration::from_secs(4)),
        talk(call("ask", json!({"question": "How long should a code be good for?", "choices": [{"label": "30 days"}, {"label": "A year"}]}))),
        talk(steps(2)).after(Duration::from_secs(4)),
        talk(call("progress", json!({"done": "A code is good for as long as you said, and the customer reads why it isn't any more."}))),
        talk(says("It is done.")),
    ])
    .when("Title: Take a code at checkout", [
        talk(steps(1)),
        // It has a folder of its own, in which there is nothing yet.
        talk(bash(&format!("git clone -q ~/work shop && cd shop && {CHANGE}"))).after(Duration::from_secs(4)),
        talk(bash(&format!("cd shop && {SEND}"))),
        talk(call("progress", json!({"later": {"title": "Codes for one customer only"}}))),
        talk(call("progress", json!({"done": "20 with a code for 5 makes 15."}))),
        talk(says("It is there for you to review.")),
    ])
    .when("Title: Send codes by e-mail", [
        talk(says("`src/coupon.rs` has nothing that says who a code is for, and the shop has no e-mail yet. Should everybody get a code who paid once, or only new customers?")),
        talk(says(FOUND)),
        talk(steps(1)),
        talk(bash("ls")).after(Duration::from_secs(20)),
        talk(call("progress", json!({"done": "Each customer gets one code."}))),
        talk(says("It is done.")),
    ])
    // The chats beside a session.
    .when("The user started the skill intent", [
        talk(says(&format!("A coupon that is worth more than the cart is still open.\n\n{INTENT}"))),
        talk(says(&format!("I put the test in.\n\n{}", INTENT.replace("a check shows it", "`test.sh` shows it for 20 and 5, and for 3 and 5")))),
    ])
    .when("Here the user finds out with you", [
        talk(bash("grep -rn coupon src | head -5")),
        talk(says("`total` takes the coupon off twice: once in `sum` and again in the last line, `src/cart.rs:9`. A coupon that is worth more than the cart would make it negative.")),
        talk(says("`test.sh` only tries a cart of 20 with a coupon of 5, so nothing would have caught it.")),
    ])
    .when("This is a chat beside", [
        talk(says("It took the coupon off once when `sum` was made again, and once more in the last line.")),
        talk(call("agent", json!({"task": "Find every place that uses the cart"}))),
        talk(says("Only `src/cart.rs` uses it, so nothing else had to change.")),
        Say::fails(500, "The model is overloaded"),
    ])
    .when("Write a name for this conversation", [says("Coupon taken off twice")])
    .when("Find every place that uses the cart", [helps(bash("grep -rn cart .")), helps(bash("ls src")), helps(says("Only src/cart.rs."))])
    .when("this change safe", [
        talk(bash("git diff origin/main...HEAD")),
        talk(says("Yes. It takes the coupon off once instead of twice, and a coupon worth more than the cart makes it 0.")),
    ])
    // Sub-agents that go on once the turn is over.
    .when("spawn a few", [
        talk(call("agent", json!({"title": "Buy with a coupon", "agent": "tester", "background": true, "task": "Buy three things with a coupon, in /shop."})))
            .and("agent", json!({"title": "Read the cart's code", "background": true, "task": "Read src/cart.rs and say what is odd."})),
        talk(says("Two agents are at it now.")),
        talk(says("Buying works. The cart takes the coupon off twice.")),
    ])
    // Two sub-agents and a command at work at once.
    .when("try the shop out", [
        talk(call("bash", json!({"command": "echo 'listening on :8080'; while :; do date +%T; sleep 1; done", "background": true})))
            .and("agent", json!({"title": "Buy with a coupon", "agent": "tester", "model": "quick", "task": "Buy three things with a coupon, in /shop, and say what it cost.\nTry a coupon that is worth more than the cart as well."}))
            .and("agent", json!({"title": "Read the cart's code", "model": "quick", "task": "Read src/cart.rs and say what is odd."})),
        talk(says("Buying works, and the coupon was taken off twice.")),
    ])
    .when("Buy three things", [
        helps(bash("sh test.sh | tail -3; sleep 25")).after(Duration::from_secs(3)),
        helps(says("It cost 10 in place of 15.")).after(Duration::from_secs(20)),
        helps(says("With no coupon it costs 20.")),
    ])
    .when("say what is odd", [
        helps(call("read", json!({"path": "src/cart.rs"}))).after(Duration::from_secs(6)),
        helps(bash("sleep 12")),
        helps(says("The coupon is taken off twice.")).after(Duration::from_secs(4)),
        helps(says("The second subtraction is one too many.")),
    ])
    .when("look around", [
        talk(call("agent", json!({"task": "Find every place that uses the cart"}))),
        talk(says("The cart is used in two places.")),
    ])
    .when("send it again", [
        talk(bash("sed -i 's/, in cents//' src/coupon.rs && cheaphand review")),
        talk(says("The review is up to date.")),
    ])
    .when("[Comments on the changes", [
        bash("sed -i 's|^    sum.saturating|    // A coupon worth more than the cart makes it free.\\n&|' src/cart.rs").after(Duration::from_secs(4)),
        talk(says("[#1] Added a line above it that says why.\n\n[#2] The coupon is taken off once now, so it isn't needed.")),
        talk(says("**#1**: It never goes below 0, and the comment says so in one line.")).after(Duration::from_secs(4)),
        talk(says("I looked at the code again.")),
    ])
    .when("send me a review", [
        talk(bash(CHANGE)),
        talk(bash(SEND)),
        talk(says("It is there for you to review: `total` takes the coupon off once, with a test for it.")),
    ])
    .when("which database", [
        talk(call("ask", json!({"question": "Which database should the shop use?", "choices": [{"label": "SQLite", "about": "one file, nothing to run"}, {"label": "Postgres", "about": "for more than one server"}]}))),
        talk(says("Good, I'll use that.")),
    ])
    .when("ask me about the shop", [
        talk(call("ask", json!({"question": "Three things about the shop before I begin.", "questions": [
            {"title": "Database", "question": "Where are the orders kept?", "choices": [{"label": "SQLite", "about": "one file, nothing to run"}, {"label": "Postgres", "about": "for more than one server"}]},
            {"title": "Payments", "question": "Which ways to pay does it take?", "choices": ["Card", "Invoice", "Cash"], "pickMany": true},
            {"title": "Name", "question": "What do customers call it?"},
        ]}))),
        talk(says("Good, I'll begin with that.")),
    ])
    .when("a number from 1", [
        talk(call("ask", json!({"question": "Pick a number from 1 to 5.", "choices": ["1", "2", "3", "4", "5"]}))),
        talk(says("Good, I'll go by that.")),
    ])
    .when("plan the", [talk(says("1. Keep the coupon in one place, `src/cart.rs`\n2. Give `total` a test for a coupon that is worth more than the cart\n3. Run the tests\n\nShould the coupon also have a date after which it isn't taken?"))])
}

#[tokio::main]
async fn main() {
    let Some(mut w) = World::new(script()).await else {
        return;
    };
    w.set("permissions", json!("ask"));
    w.set("trusted", json!([w.path("work")]));
    w.write("work/src/cart.rs", CART);
    w.write("work/src/coupon.rs", "pub struct Coupon(pub u32);\n");
    w.write("work/test.sh", TESTS);
    w.write("work/README.md", "# Shop\n");
    let tester = "---\nname: tester\ndescription: Tries a program out the way a customer does\n---\nUse the program, and say what happens.\n";
    w.write("home/agents/tester.md", tester);
    let provider = json!({"type": "openai", "base_url": w.model.url, "wire_api": "completions", "api_key_env": "SCRIPTED_KEY", "models": ["scripted", "quick-2"]});
    w.set("provider", provider);
    let work = w.path("work");
    let git = |args: &[&str]| {
        let mut c = std::process::Command::new("git");
        let _ = c
            .args(["-c", "user.name=demo", "-c", "user.email=demo@localhost"])
            .args(args)
            .current_dir(&work)
            .output();
    };
    let _ = std::fs::remove_dir_all(work.join(".git"));
    git(&["init", "-qb", "main"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "begin"]);
    println!("cd '{}'", work.display());
    // With a GitHub that has the pull request acme/shop#142.
    let hub = Forge::new(&w);
    for (k, v) in hub.env(&w) {
        println!("export {k}='{v}'");
    }
    println!();
    let mut line = String::new();
    while stdin().read_line(&mut line).is_ok_and(|n| n > 0) {}
}
