//! What is said while the model works, with the real Copilot runtime and a scripted model.

use std::time::Duration;

use cheaphand_core::Start;
use cheaphand_protocol::{Command, Event, Permissions, Queued, Waits};
use cheaphand_testkit::{Script, Session, World, bash, call, says};
use serde_json::json;

macro_rules! world {
    ($script:expr) => {
        match World::new($script).await {
            Some(w) => w,
            None => return,
        }
    };
}

/// One pixel.
const DOT: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 8, 0, 0, 0, 8, 8, 2, 0,
    0, 0, 75, 109, 41, 220, 0, 0, 0, 18, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 128, 21, 97,
    23, 29, 180, 18, 0, 40, 255, 63, 193, 110, 236, 223, 97, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66,
    96, 130,
];

const BACK: Command = Command::TakeBack { id: 0, to: 1 };

fn compact(focus: &str) -> Command {
    Command::Compact {
        focus: focus.into(),
        with: String::new(),
        label: String::new(),
        from: String::new(),
        to: String::new(),
        show: false,
    }
}

fn model(id: &str) -> Command {
    Command::Model {
        id: id.into(),
        effort: String::new(),
    }
}

/// What the user is shown to have said, in order.
fn said(s: &Session) -> Vec<&str> {
    let all = s.seen.iter().filter_map(|h| match &h.event {
        Event::User { text } => Some(text.as_str()),
        _ => None,
    });
    all.collect()
}

async fn waits(s: &mut Session, texts: &[&str]) -> Vec<Queued> {
    let is = |e: &Event| match e {
        Event::Queue { list, .. } => list
            .iter()
            .map(|q| q.text.as_str())
            .eq(texts.iter().copied()),
        _ => false,
    };
    let Event::Queue { list, .. } = s.until(is).await.event else {
        unreachable!()
    };
    list
}

async fn back(s: &mut Session) -> String {
    let Event::TakenBack { text, .. } = s
        .until(|e| matches!(e, Event::TakenBack { .. }))
        .await
        .event
    else {
        unreachable!()
    };
    text
}

async fn works(s: &mut Session) {
    s.until(|e| matches!(e, Event::ToolStart { .. })).await;
}

/// The model reads the two as one message, with the pictures of both.
#[tokio::test]
async fn a_second_message_joins_the_first_and_both_go_in_at_the_next_step() {
    let w = world!(Script::new([bash("sleep 1"), says("ok"), says("again")]));
    std::fs::write(w.path("work/dot.png"), DOT).unwrap();
    let mut s = w.open().await;
    s.say("go");
    works(&mut s).await;
    s.say("look at @dot.png");
    s.say("and at @./dot.png too");
    let both = "look at @dot.png\nand at @./dot.png too";
    assert_eq!(waits(&mut s, &[both]).await[0].what, Waits::Step);
    // It isn't said before the model has it.
    assert_eq!(said(&s), ["go"]);
    s.idle().await;
    assert_eq!(said(&s), ["go", both]);
    let asked = w.model.asked();
    assert_eq!(asked.len(), 2);
    let now = asked[1].to_string();
    assert!(now.contains("look at @dot.png") && now.contains("and at @./dot.png too"));
    assert_eq!(now.matches("data:image/png;base64,").count(), 2, "{now}");
    // Nothing was kept back, and nothing is told again.
    s.turn("more").await;
    let now = w.model.asked()[2].to_string();
    assert_eq!(now.matches("and at @./dot.png too").count(), 1);
}

#[tokio::test]
async fn what_waits_is_taken_back_and_the_model_never_hears_of_it() {
    let w = world!(Script::new([bash("sleep 1"), says("ok"), says("late")]));
    let mut s = w.open().await;
    s.say("go");
    works(&mut s).await;
    s.say("paint it");
    s.say("red");
    waits(&mut s, &["paint it\nred"]).await;
    s.tell(BACK);
    assert_eq!(back(&mut s).await, "paint it\nred");
    s.idle().await;
    assert!(!w.model.asked()[1].to_string().contains("paint it"));
    // With nothing there it says so.
    s.tell(BACK);
    assert_eq!(back(&mut s).await, "");
}

/// However close it comes to the step, it is either with the model or back, once.
#[tokio::test]
async fn taking_back_while_it_goes_in_ends_one_way_or_the_other() {
    let mut tries = Vec::new();
    for wait in [
        0, 120, 240, 300, 330, 360, 380, 400, 420, 440, 460, 480, 500, 530, 560,
    ] {
        tries.push(tokio::spawn(async move {
            let w = World::new(Script::new([bash("sleep 0.3"), says("ok"), says("ok")])).await?;
            let mut s = w.open().await;
            s.say("go");
            works(&mut s).await;
            s.say("one");
            tokio::time::sleep(Duration::from_millis(wait)).await;
            s.say("two");
            s.tell(BACK);
            let back = back(&mut s).await;
            s.turn("the end").await;
            while !said(&s).last().is_some_and(|t| t.contains("the end")) {
                s.idle().await;
            }
            let all = w.model.asked().pop().unwrap().to_string();
            for word in ["one", "two"] {
                let there = all.matches(&format!("{word}\\n")).count()
                    + all.matches(&format!("{word}\"")).count();
                let had = back.lines().filter(|l| *l == word).count();
                assert_eq!(
                    there + had,
                    1,
                    "after {wait}: {word} of {back:?} in {}\n{:#?}",
                    s.told(),
                    w.model
                        .asked()
                        .iter()
                        .map(|q| q["messages"].as_array().unwrap()[1..]
                            .iter()
                            .map(|m| m["content"].to_string())
                            .collect::<Vec<_>>())
                        .collect::<Vec<_>>()
                );
            }
            Some(())
        }));
    }
    for t in tries {
        t.await.unwrap();
    }
}

#[tokio::test]
async fn forcing_stops_a_command_and_the_model_goes_on_with_what_was_said() {
    let w = world!(Script::new([
        bash("sleep 60"),
        says("yes"),
        bash("sleep 60"),
        says("now")
    ]));
    let mut s = w.open().await;
    s.say("go");
    works(&mut s).await;
    s.say("faster");
    s.tell(Command::Force);
    s.until(|e| matches!(e, Event::Answer { text } if text == "yes"))
        .await;
    assert_eq!(said(&s), ["go", "faster"]);
    s.idle().await;
    // It says what it does right now, too.
    s.say("again");
    works(&mut s).await;
    s.say("stop that");
    s.say("and do this");
    waits(&mut s, &["stop that\nand do this"]).await;
    s.tell(Command::Force);
    s.until(|e| matches!(e, Event::Answer { text } if text == "now"))
        .await;
    assert_eq!(said(&s).last(), Some(&"stop that\nand do this"));
    s.idle().await;
}

/// As when the agent only waits for a sub-agent, for minutes.
#[tokio::test]
async fn forcing_leaves_a_sub_agent_at_work() {
    let agent = call("agent", json!({"task": "play the game"}));
    let script = Script::new([agent, says("a while"), says("a while")])
        .when(
            "You are a sub-agent",
            [bash("sleep 2; echo 7 > score"), says("7 points")],
        )
        .when("7 points", [says("it won")]);
    let w = world!(script);
    let mut s = w.open().await;
    s.say("have the game played");
    s.until(|e| matches!(e, Event::ToolStart { args, .. } if args.contains("score")))
        .await;
    s.say("how long does it take?");
    s.say("ok");
    waits(&mut s, &["how long does it take?\nok"]).await;
    s.tell(Command::Force);
    s.until(|e| matches!(e, Event::Answer { text } if text == "a while"))
        .await;
    assert!(!w.path("work/score").exists());
    // The agent hears of it once it is done.
    s.until(|e| matches!(e, Event::Answer { text } if text == "it won"))
        .await;
    s.idle().await;
    assert!(w.path("work/score").exists());
    let all = w.model.asked().pop().unwrap().to_string();
    let told = all.find("goes on in the background").unwrap();
    assert!(told < all.find("7 points").unwrap());
    let said = said(&s).join("\n");
    assert!(said.ends_with("\nhow long does it take?\nok"), "{said}");
}

#[tokio::test]
async fn forcing_at_a_question_doesnt_answer_it() {
    let mut w = world!(Script::new([bash("touch asked"), says("fine")]));
    w.set("permissions", "ask".into());
    let mut s = w.open().await;
    s.tell(Command::Permissions {
        mode: Permissions::Ask,
    });
    s.say("go");
    s.until(|e| matches!(e, Event::Permission { .. })).await;
    s.say("rather not");
    s.tell(Command::Force);
    s.until(|e| matches!(e, Event::Answer { text } if text == "fine"))
        .await;
    s.idle().await;
    assert!(!w.path("work/asked").exists());
    assert_eq!(said(&s), ["go", "rather not"]);
}

/// Each sees what those before it left: the summary, and the other model.
#[tokio::test]
async fn commands_and_messages_are_done_in_the_order_they_came_in() {
    let script = Script::new([bash("sleep 1"), says("one"), says("two"), says("three")]);
    let w = world!(script.when("summary", [says("The gist of it.")]));
    let mut s = w.open().await;
    s.say("count the birds");
    works(&mut s).await;
    s.say("and the fish");
    s.tell(compact("the numbers"));
    s.say("what do you know?");
    s.tell(model("other"));
    s.say("who are you?");
    waits(
        &mut s,
        &[
            "and the fish",
            "/compact the numbers",
            "what do you know?",
            "/model other",
            "who are you?",
        ],
    )
    .await;
    s.until(|e| matches!(e, Event::Answer { text } if text == "three"))
        .await;
    s.idle().await;
    let asked = w.model.asked();
    let of = |text: &str| {
        let n = (0..asked.len()).rfind(|n| w.model.last("user", Some(*n)).contains(text));
        &asked[n.unwrap()]
    };
    let after = of("what do you know?");
    assert!(after.to_string().contains("The gist of it."), "{after}");
    assert!(!after.to_string().contains("sleep 1"));
    assert_eq!(after["model"], "scripted");
    assert_eq!(of("who are you?")["model"], "other");
    let changed =
        |e: &Event| matches!(e, Event::ModelChanged { id, waited: true, .. } if id == "other");
    assert!(s.seen.iter().any(|h| changed(&h.event)));
}

#[tokio::test]
async fn forcing_gives_a_summary_up_and_the_conversation_stays() {
    let late = says("The gist of it.").after(Duration::from_secs(60));
    let w = world!(Script::new([says("two birds"), says("still two")]).when("summary", [late]));
    let mut s = w.open().await;
    s.turn("count the birds").await;
    s.tell(compact(""));
    s.until(|e| matches!(e, Event::Compacting)).await;
    s.say("how many?");
    waits(&mut s, &["how many?"]).await;
    s.tell(Command::Force);
    s.until(|e| matches!(e, Event::Uncompacted)).await;
    s.until(|e| matches!(e, Event::Answer { text } if text == "still two"))
        .await;
    s.idle().await;
    let last = w.model.asked().pop().unwrap().to_string();
    assert!(
        last.contains("count the birds") && last.contains("two birds"),
        "{last}"
    );
}

/// A summary that fails, or that the user stops, leaves what waits.
#[tokio::test]
async fn what_was_said_during_a_summary_isnt_lost_with_it() {
    let fails = cheaphand_testkit::Say::fails(400, "Too much");
    let w =
        world!(Script::new([says("two birds"), says("still two")]).when("summary", vec![fails; 8]));
    let mut s = w.open().await;
    s.turn("count the birds").await;
    s.tell(compact(""));
    s.say("how many?");
    s.until(|e| matches!(e, Event::Answer { text } if text == "still two"))
        .await;
    assert_eq!(said(&s), ["count the birds", "how many?"]);
    s.idle().await;
}

#[tokio::test]
async fn what_waits_when_the_model_fails_goes_with_the_next_try() {
    let fails = cheaphand_testkit::Say::fails(400, "No");
    let w = world!(Script::new([bash("sleep 1"), fails, says("done")]));
    let mut s = w.open().await;
    s.say("go");
    works(&mut s).await;
    s.tell(Command::Prompt {
        text: "then this".into(),
        queue: true,
    });
    s.until(|e| matches!(e, Event::Queue { held: true, list } if list.len() == 1))
        .await;
    s.say("and that");
    s.idle().await;
    let all = w.model.asked().pop().unwrap().to_string();
    assert!(
        all.contains("then this") && all.contains("and that"),
        "{all}"
    );
}

/// Only the user's own stop holds what waits. What was at work when the session ended, for whatever
/// other reason, goes on with that once it is open again.
#[tokio::test]
async fn what_waited_for_a_turn_that_nobody_stopped_goes_once_the_session_is_open_again() {
    let queue = |text: &str| Command::Prompt {
        text: text.into(),
        queue: true,
    };
    for stops in [false, true] {
        let w = world!(Script::new([bash("sleep 20"), says("and that too")]));
        let mut s = w.open().await;
        s.say("go");
        works(&mut s).await;
        s.tell(queue("then this"));
        s.until(|e| matches!(e, Event::Queue { list, .. } if list.len() == 1))
            .await;
        if stops {
            s.tell(Command::Abort);
        }
        let id = s.agent.id.clone();
        s.close().await;
        let asked = w.model.asked().len();
        let mut s = w
            .open_with(Start {
                resume: id,
                ..w.begin()
            })
            .await;
        if stops {
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert!(s.told().contains("\"held\":true"), "{}", s.told());
            assert_eq!(w.model.asked().len(), asked, "{}", s.told());
        } else {
            s.idle().await;
            assert_eq!(said(&s), ["go", "then this"]);
            assert!(!s.told().contains("/retry"), "{}", s.told());
            assert_eq!(w.model.asked().len(), asked + 1);
        }
        s.close().await;
    }
}

/// It doesn't wait for a goal to be met, which may be hours.
#[tokio::test]
async fn another_model_takes_over_between_two_turns_of_a_goal() {
    let script = Script::new([bash("sleep 1"), says("half of it"), says("all of it")]).when(
        "NOT MET",
        [says("NOT MET: half is missing"), says("MET: all there")],
    );
    let w = world!(script);
    let mut s = w.open().await;
    s.tell(Command::Goal {
        text: "write it".into(),
    });
    works(&mut s).await;
    s.tell(model("other"));
    waits(&mut s, &["/model other"]).await;
    s.idle().await;
    let models: Vec<_> = w.model.asked().iter().map(|q| q["model"].clone()).collect();
    assert_eq!(models[0], "scripted");
    assert!(models.contains(&"other".into()), "{models:?}\n{}", s.told());
}
