//! A project and a scripted model to try a front end with, without an account. It prints the
//! environment to start cheaphand with, and stays until its input ends:
//!
//!     cargo run -p cheaphand-testkit --bin demo

use std::io::stdin;
use std::time::Duration;

use cheaphand_testkit::{Say, Script, World, bash, call, says};
use serde_json::json;

const CART: &str = "/// What the customer pays.\npub fn total(items: &[u32], coupon: u32) -> u32 {\n    let sum: u32 = items.iter().sum();\n    let sum = sum - coupon;\n    sum - coupon\n}\n";

/// Goes well once the coupon can't make the total wrap around.
const TESTS: &str = "for i in $(seq 1 24); do echo \"test cart::case_$i ... ok\"; done; echo\nif grep -q saturating src/cart.rs; then echo 'test result: ok. 24 passed'; else echo 'test result: FAILED. 23 passed; 1 failed'; exit 101; fi\n";

const FIXED: &str = "The coupon was taken off **twice**: once when `sum` was made again, and once more in the last line. It is fixed in `src/cart.rs`:\n\n```rust\n/// What the customer pays.\npub fn total(items: &[u32], coupon: u32) -> u32 {\n    let sum: u32 = items.iter().sum();\n    sum.saturating_sub(coupon)\n}\n```\n\n- A coupon worth more than the cart now makes it **0** and no longer wraps around\n- The check passes with and without a coupon\n\n| Cart | Coupon | Before | Now |\n|---|--:|--:|--:|\n| 20 | 5 | 10 | 15 |\n| 3 | 5 | overflow | 0 |";

fn talk(s: Say) -> Say {
    s.paced(Duration::from_millis(20))
}

fn script() -> Script {
    let edit = json!({
        "path": "src/cart.rs",
        "old": "    let sum = sum - coupon;\n    sum - coupon\n",
        "new": "    sum.saturating_sub(coupon)\n",
    });
    let tests = "sh test.sh";
    Script::new([
        talk(
            says("I'll look at the code first.")
                .and("read", json!({"path": "src/cart.rs"}))
                .and("read", json!({"path": "README.md"})),
        ),
        talk(bash("cat src/coupon.rs")),
        talk(bash(tests)),
        talk(call("edit", edit)),
        talk(bash(tests)),
        talk(says(FIXED)),
    ])
    .when("Write a name for this conversation", [says("Coupon taken off twice")])
    .when("Find every place that uses the cart", [bash("grep -rn cart ."), bash("ls src"), says("Only src/cart.rs.")])
    .when("look around", [
        call("agent", json!({"task": "Find every place that uses the cart"})),
        talk(says("The cart is used in two places.")),
    ])
    .when("which database", [
        call("ask", json!({"question": "Which database should the shop use?", "choices": [{"label": "SQLite", "about": "one file, nothing to run"}, {"label": "Postgres", "about": "for more than one server"}]})),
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
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "begin"]);
    println!("cd '{}'", work.display());
    for (k, v) in w.env() {
        println!("export {k}='{v}'");
    }
    println!();
    let mut line = String::new();
    while stdin().read_line(&mut line).is_ok_and(|n| n > 0) {}
}
