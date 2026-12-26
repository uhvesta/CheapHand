//! A project and a scripted model to try a front end with, without an account. It prints the
//! environment to start cheaphand with, and stays until its input ends:
//!
//!     cargo run -p cheaphand-testkit --bin demo

use std::io::stdin;
use std::time::Duration;

use cheaphand_testkit::{Forge, Say, Script, World, bash, call, says};
use serde_json::json;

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
`total` took the coupon off **twice**, so two customers paid too little last week.

- The coupon comes off once
- One that is worth more than the cart makes it 0

```rust
assert_eq!(total(&[3], 5), 0);
```

Tested with `sh test.sh`.
EOF"#;

fn talk(s: Say) -> Say {
    s.paced(Duration::from_millis(20)).tokens(9_400).costs(340)
}

/// What a sub-agent says costs less.
fn helps(s: Say) -> Say {
    s.tokens(2_100).costs(45)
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
    // The items of the todo tree, each known by the title that its message begins with.
    .when("todo list:\\n\\nCoupon codes", [
        talk(call("todo", json!({"steps": ["Find where a coupon comes off", "Take it off once", "Test it"]}))),
        talk(bash("sleep 6; echo looked")),
        talk(call("todo", json!({"steps": [{"text": "Find where a coupon comes off", "done": true}, "Take it off once", "Test it"], "link": "https://github.com/acme/shop/pull/142"}))),
        talk(bash("sleep 8; echo 'one coupon, taken off once' > notes.txt")),
        talk(call("todo", json!({"follow_up": {"title": "Coupons that end on a day", "done_when": "One that is over isn't taken", "notes": "The table has a column for it that nothing reads."}}))),
        talk(call("todo", json!({"done": "A coupon comes off once, and one worth more than the cart makes it free. The tests for both pass."}))),
        talk(says("That is done.")),
    ])
    .when("todo list:\\n\\nRefunds", [
        talk(bash("sleep 1; echo looked")),
        talk(call("ask", json!({"question": "How long can someone send things back? The terms say 14 days, the help page says 30.", "choices": ["14 days", "30 days"]}))),
        talk(call("todo", json!({"done": "Refunds go back to the card for as long as you said."}))),
        talk(says("Refunds work.")),
    ])
    .when("todo list:\\n\\nReceipts", [
        talk(call("todo", json!({"steps": ["Write the mail", "Send it once a cart is paid"]}))),
        talk(bash("sleep 20; echo sent")),
        talk(call("todo", json!({"done": "A receipt is sent for each cart that is paid."}))),
        talk(says("Receipts go out.")),
    ])
    .when("chat of an item in the user's todo list", [
        talk(says("What should a customer be able to do with an account that they can't do now?")),
        talk(says("Then these are the parts:\n\n```todo\n- Sign in with e-mail\n  Done when: a link in a mail signs you in, and works once\n- Orders of the past\n  Done when: the last ten orders show, each with its receipt\n  - Order one again (draft)\n    Done when: the cart has what that order had\n```")),
    ])
    // The chats beside a session.
    .when("they really want of that session", [
        talk(bash("grep -rn coupon src | head -5")),
        talk(says("So a coupon may never come off twice. What should happen with one that is worth more than the cart?")),
        talk(says(&format!("Then this is it. Say what doesn't fit, or change it below.\n\n{INTENT}"))),
        talk(says(&format!("I put the test in.\n\n{}", INTENT.replace("a check shows it", "`test.sh` shows it for 20 and 5, and for 3 and 5")))),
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
