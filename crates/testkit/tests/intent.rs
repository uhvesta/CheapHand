//! What the user wants of a session, as the model gets it: the real runtime and a scripted model.

use std::time::Duration;

use cheaphand_core::Start;
use cheaphand_protocol::{Command, Event, IntentState, IntentTo};
use cheaphand_testkit::{Say, Script, Session, World, bash, call, says};
use serde_json::{Value, json};

macro_rules! world {
    ($script:expr) => {
        match World::new($script).await {
            Some(w) => w,
            None => return,
        }
    };
}

const WANT: &str = "What: the shop \"prints\" bills\nDone when: 3 < 4 & all pay";

fn intent(to: IntentTo, text: &str) -> Command {
    Command::Intent {
        to,
        text: text.into(),
    }
}

async fn change(s: &mut Session, to: IntentTo, text: &str) -> (String, IntentState, String) {
    s.tell(intent(to, text));
    let e = s.until(|e| matches!(e, Event::Intent { .. })).await.event;
    let Event::Intent { text, state, draft } = e else {
        unreachable!()
    };
    (text, state, draft)
}

/// All that the model got in its last request, as plain text.
fn got(w: &World) -> String {
    let last = w.model.asked().pop().unwrap_or_default();
    let texts = |m: &Value| match &m["content"] {
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        c => c.as_str().unwrap_or_default().to_owned(),
    };
    let messages = last["messages"].as_array().cloned().unwrap_or_default();
    messages
        .iter()
        .map(texts)
        .collect::<Vec<_>>()
        .join("\n--\n")
}

fn times(w: &World, text: &str) -> usize {
    got(w).matches(text).count()
}

fn summarizing(rest: Vec<Say>) -> Script {
    Script::new(rest).when("KEEP-THIS", [says("<summary>KEPT</summary>")])
}

#[tokio::test]
async fn it_is_said_once_and_changed_and_taken_back() {
    let w = world!(Script::new((0..12).map(|n| says(&format!("Answer {n}.")))));
    let mut s = w.open().await;
    s.turn("hello").await;
    let plain = w.model.asked().pop().unwrap().to_string().len();
    assert_eq!(times(&w, "ntent"), 0, "nothing of it before there is one");

    let now = change(&mut s, IntentTo::Pin, WANT).await;
    assert_eq!(now, (WANT.to_owned(), IntentState::Pinned, String::new()));
    s.turn("one").await;
    assert_eq!(times(&w, WANT), 1);
    let with = w.model.asked().pop().unwrap().to_string().len();
    assert!(with < plain + 700, "{plain} and then {with}");
    s.turn("two").await;
    assert_eq!(times(&w, WANT), 1, "it isn't said again");

    // A new one takes its place.
    change(&mut s, IntentTo::Pin, "What: only the total").await;
    s.turn("three").await;
    assert_eq!(times(&w, "in place of the earlier one"), 1);
    assert_eq!(times(&w, "What: only the total"), 1);

    // Unpinned it stays where it stands, and the agent hears nothing.
    let (_, state, _) = change(&mut s, IntentTo::Unpin, "").await;
    assert_eq!(state, IntentState::Held);
    s.turn("four").await;
    assert_eq!(times(&w, "<harness>"), 2);
    change(&mut s, IntentTo::Pin, "").await;
    s.turn("five").await;
    assert_eq!(
        times(&w, "<harness>"),
        2,
        "pinned again, it is there already"
    );

    let (_, state, _) = change(&mut s, IntentTo::Clear, "").await;
    assert_eq!(state, IntentState::Cleared);
    s.turn("six").await;
    assert_eq!(times(&w, "no longer holds"), 1);
    let (text, state, _) = change(&mut s, IntentTo::Back, "").await;
    assert_eq!(
        (text.as_str(), state),
        ("What: only the total", IntentState::Pinned)
    );
    s.turn("seven").await;
    assert_eq!(times(&w, "What: only the total"), 2);

    // Cleared and taken back before a word was said: the agent never hears of it.
    change(&mut s, IntentTo::Clear, "").await;
    change(&mut s, IntentTo::Back, "").await;
    s.turn("eight").await;
    assert_eq!(times(&w, "<harness>"), 4);
}

#[tokio::test]
async fn a_draft_costs_nothing_and_nothing_can_be_pinned_out_of_nothing() {
    let w = world!(Script::new([says("1"), says("2")]));
    let mut s = w.open().await;
    s.tell(intent(IntentTo::Pin, "  "));
    let e = s.until(|e| matches!(e, Event::Note { .. })).await.event;
    assert!(matches!(e, Event::Note { text } if text.contains("no intent to pin")));
    let now = change(&mut s, IntentTo::Draft, WANT).await;
    assert_eq!(now, (String::new(), IntentState::None, WANT.to_owned()));
    s.turn("hello").await;
    assert_eq!(times(&w, "shop"), 0);
    // Without words the draft is what is pinned.
    let now = change(&mut s, IntentTo::Pin, "").await;
    assert_eq!(now, (WANT.to_owned(), IntentState::Pinned, String::new()));
    s.turn("go").await;
    assert_eq!(times(&w, WANT), 1);
}

#[tokio::test]
async fn the_agent_hears_of_it_while_it_works() {
    let w = world!(Script::new([
        bash("sleep 1.5"),
        says("Done."),
        says("More.")
    ]));
    let mut s = w.open().await;
    s.say("work");
    s.until(|e| matches!(e, Event::ToolStart { .. })).await;
    change(&mut s, IntentTo::Pin, WANT).await;
    s.idle().await;
    assert_eq!(times(&w, WANT), 1, "{}", got(&w));
    assert_eq!(w.model.asked().len(), 2, "it cost no request of its own");
    s.turn("and?").await;
    assert_eq!(times(&w, WANT), 1);
}

#[tokio::test]
async fn it_survives_every_summary_word_for_word() {
    let mut w = world!(summarizing(vec![
        bash("seq 1 6000"),
        bash("echo after"),
        says("Done."),
        says("Two."),
        says("Three."),
        says("Four."),
    ]));
    w.set("compact_at", json!("10k"));
    w.set("compact_keep", json!("KEEP-THIS: the count"));
    let mut s = w.open().await;
    change(&mut s, IntentTo::Pin, WANT).await;
    // In the middle of a turn.
    s.turn("count").await;
    let all = got(&w);
    assert!(all.contains("KEPT") && !all.contains("2999"), "{all}");
    assert_eq!(times(&w, WANT), 1, "{all}");
    s.turn("again").await;
    assert_eq!(times(&w, WANT), 1);
    // By hand, between turns.
    let pill = || Command::Compact {
        focus: String::new(),
        with: "We counted.".into(),
        label: String::new(),
        from: String::new(),
        to: String::new(),
        show: false,
    };
    s.tell(pill());
    s.until(|e| matches!(e, Event::Pill { .. })).await;
    s.turn("go on").await;
    let all = got(&w);
    assert!(all.contains("We counted."), "{all}");
    assert_eq!(times(&w, WANT), 1, "{all}");
    // Unpinned it goes with the rest.
    change(&mut s, IntentTo::Unpin, "").await;
    s.tell(pill());
    s.until(|e| matches!(e, Event::Pill { .. })).await;
    s.turn("and on").await;
    assert_eq!(times(&w, WANT), 0, "{}", got(&w));
}

#[tokio::test]
async fn sub_agents_have_it_while_it_is_pinned() {
    let sub = || call("agent", json!({"task": "look"}));
    let w = world!(
        Script::new([sub(), says("Fine."), sub(), says("Fine.")])
            .when("You are a sub-agent", [says("a report")])
    );
    let mut s = w.open().await;
    let theirs = |w: &World| {
        let of = |r: &Value| r.to_string().contains("You are a sub-agent");
        w.model.asked().into_iter().rfind(of).unwrap().to_string()
    };
    change(&mut s, IntentTo::Pin, "What: bills").await;
    s.turn("split it").await;
    assert_eq!(
        theirs(&w).matches("What: bills").count(),
        1,
        "{}",
        theirs(&w)
    );
    change(&mut s, IntentTo::Unpin, "").await;
    s.turn("once more").await;
    assert_eq!(theirs(&w).matches("What: bills").count(), 0);
}

#[tokio::test]
async fn it_is_there_after_a_restart() {
    let w = world!(Script::new((0..6).map(|n| says(&format!("Answer {n}.")))));
    let mut s = w.open().await;
    change(&mut s, IntentTo::Pin, WANT).await;
    s.turn("one").await;
    let id = s.close().await;
    let again = |resume: &str| Start {
        resume: resume.into(),
        ..w.begin()
    };
    let mut s = w.open_with(again(&id)).await;
    let e = s.until(|e| matches!(e, Event::Intent { .. })).await.event;
    assert!(matches!(e, Event::Intent { text, state: IntentState::Pinned, .. } if text == WANT));
    s.turn("two").await;
    assert_eq!(times(&w, WANT), 1, "it is in the conversation already");
    // Changed and closed before the agent heard of it.
    change(&mut s, IntentTo::Clear, "").await;
    let id = s.close().await;
    let mut s = w.open_with(again(&id)).await;
    s.turn("three").await;
    assert_eq!(times(&w, "no longer holds"), 1);
    // What can't be read is as good as none.
    let id = s.close().await;
    let file = w.path("home/sessions").join(&id).join("intent.json");
    std::fs::write(&file, "{\"text\": ").unwrap();
    let mut s = w.open_with(again(&id)).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    s.turn("four").await;
}

/// Until the user starts the skill it is a chat like any other, and then the skill's text goes along
/// as they have it.
#[tokio::test]
async fn a_spec_is_made_when_the_user_starts_the_skill() {
    let block = |t: &str| says(&format!("Two things are open.\n\n```intent\n{t}\n```"));
    let first = "What: bills for shops\nDone when:\n- they print\nFound: `src/a.rs:3` adds up\nOpen: Not decided whether they are mailed";
    let w = world!(Script::new([
        bash("echo 42"),
        says("It adds up in one place.\n\nWhat: bills\nDone when: they print"),
        block(first),
        block("What: bills for all\nDone when: they print"),
    ]));
    let begin = Start {
        maker: "main".into(),
        side: "intent".into(),
        ..w.begin()
    };
    let mut s = w.open_with(begin).await;
    let drafts = |s: &Session| {
        let of = |e: &Event| match e {
            Event::Intent { draft, .. } => Some(draft.clone()),
            _ => None,
        };
        s.seen
            .iter()
            .filter_map(|h| of(&h.event))
            .collect::<Vec<_>>()
    };
    s.turn("how do bills add up?").await;
    assert_eq!(drafts(&s), Vec::<String>::new());
    assert!(!got(&w).contains("```intent"), "{}", got(&w));
    assert_eq!(times(&w, "Write no spec or plan"), 1);
    assert_eq!(
        times(&w, "Leave alone"),
        0,
        "it isn't told what comes later"
    );

    let run = |args: &str| Command::Run {
        name: "intent".into(),
        args: args.into(),
    };
    s.tell(run("for shops"));
    s.idle().await;
    assert_eq!(drafts(&s), [first]);
    let all = got(&w);
    assert!(
        all.contains("/intent for shops") && all.contains("Leave alone: What mustn't change"),
        "{all}"
    );
    assert!(all.contains("begins with ```intent"), "{all}");
    let typed = |e: &Event| matches!(e, Event::User { text } if text == "/intent for shops");
    assert!(s.seen.iter().any(|h| typed(&h.event)), "{}", s.told());

    // One of the user's own by the same name takes its place.
    let id = s.close().await;
    let mine = "---\nname: intent\ndisable-model-invocation: true\n---\nMINE NOW";
    w.write("home/skills/intent/SKILL.md", mine);
    let again = Start {
        resume: id,
        ..w.begin()
    };
    let mut s = w.open_with(again).await;
    s.tell(run(""));
    s.idle().await;
    assert_eq!(times(&w, "MINE NOW"), 1);
    assert_eq!(times(&w, "begins with ```intent"), 2);
    assert_eq!(
        drafts(&s).last().unwrap(),
        "What: bills for all\nDone when: they print"
    );
}
