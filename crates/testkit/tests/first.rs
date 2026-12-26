//! What a first request holds, for each kind of chat, with the real Copilot runtime and a scripted
//! model. It is paid for with every request after it too, and what isn't needed each time distracts.
//! `FIRST=FOLDER` writes down the requests, to read them.

use std::path::absolute;

use cheaphand_core::Start;
use cheaphand_protocol::{Command, Event};
use cheaphand_testkit::{Script, World, says};
use serde_json::{Value, json};

macro_rules! world {
    ($script:expr) => {
        match World::new($script).await {
            Some(w) => w,
            None => return,
        }
    };
}

/// Opens a session and says something. Answers with the tokens in the runtime's own count, and with
/// the request.
async fn first(w: &World, start: Start) -> (u64, Value) {
    let had = w.model.asked().len();
    let mut s = w.open_with(start).await;
    s.turn("hello").await;
    let tokens = s.seen.iter().find_map(|h| match h.event {
        Event::Usage { context, .. } if context > 0 => Some(context),
        _ => None,
    });
    s.close().await;
    (tokens.unwrap_or_default(), w.model.asked()[had].clone())
}

/// The most tokens for each kind of chat. New features don't get to add to it: they are told of once
/// they are used, by a skill that the user starts or in the answer to a call.
#[tokio::test]
async fn it_stays_small() {
    // The folders of a test have long names on a Mac.
    let mac = if cfg!(target_os = "macos") { 80 } else { 0 };
    let mut over = Vec::new();
    for (model, limits) in [
        ("large", [615, 780, 765, 850, 755]),
        ("wee-mini", [755, 920, 765, 850, 755]),
    ] {
        let mut w = world!(Script::new([]));
        let config: Value = serde_json::from_str(&w.read("home/config.json")).unwrap();
        let mut provider = config["provider"].clone();
        provider["models"] = json!([model]);
        w.set("provider", provider);
        w.set("model", json!(model));
        let mut s = w.open().await;
        s.turn("x").await;
        let main = s.close().await;
        let mut plain = Vec::new();
        for more in [false, true] {
            if more {
                // What the user adds costs what it says and no more.
                for n in ["deploy", "database"] {
                    let text =
                        format!("---\nname: {n}\ndescription: How the {n} is done here.\n---\nx");
                    w.write(&format!("home/skills/{n}/SKILL.md"), &text);
                }
                let sums = absolute(env!("CARGO_BIN_EXE_sums")).unwrap();
                w.set("mcp_servers", json!({"sums": {"command": sums}}));
            }
            let own = || Start {
                sessions: true,
                ..w.begin()
            };
            let beside = |side: &str| Start {
                side: side.into(),
                maker: main.clone(),
                ..w.begin()
            };
            let intent = Start {
                intent: true,
                ..own()
            };
            let ask = Start {
                about: w.path("work"),
                ..beside("ask")
            };
            let all = [
                ("session", own()),
                ("intent", intent),
                ("side chat", beside("side")),
                ("intent chat", beside("intent")),
                ("ask", ask),
            ];
            for (i, (what, start)) in all.into_iter().enumerate() {
                let (tokens, r) = first(&w, start).await;
                if let Ok(d) = std::env::var("FIRST") {
                    std::fs::create_dir_all(&d).unwrap();
                    let text = serde_json::to_string_pretty(&r).unwrap();
                    std::fs::write(format!("{d}/{model} {what} {more}.json"), text).unwrap();
                }
                println!("{model}, {what}, more {more}: {tokens} tokens");
                let most = match more {
                    false => limits[i] + mac,
                    // The first session has to say that it knows nothing of the server yet.
                    true => plain[i] + 100 + mac + if i == 0 { 20 } else { 0 },
                };
                if !more {
                    plain.push(tokens);
                }
                if tokens == 0 || tokens > most {
                    over.push(format!(
                        "{model}, {what}, more {more}: {tokens} of {most} tokens"
                    ));
                }
                let text = r.to_string();
                assert_eq!(
                    text.matches("- search-sessions: ").count(),
                    1,
                    "{model}, {what}"
                );
                for own in [
                    "send-review",
                    "lay-out",
                    "cheaphand review",
                    "cheaphand intents",
                ] {
                    assert!(!text.contains(own), "{model}, {what} is told of {own}");
                }
            }
        }
    }
    assert!(over.is_empty(), "too much: {over:#?}");
}

/// The text of one goes to the agent when the user starts it, in whatever session that is, and the
/// agent can do what it says without it.
#[tokio::test]
async fn a_skill_of_cheaphands_comes_when_it_is_started() {
    let w = world!(Script::new([
        says("Laid out."),
        says("Sent."),
        says("Yes.")
    ]));
    let mut s = w.open().await;
    let run = |name: &str, args: &str| Command::Run {
        name: name.into(),
        args: args.into(),
    };
    s.tell(run("lay-out", "the shop"));
    s.idle().await;
    let said = w.model.last("user", None);
    assert!(said.contains("/lay-out the shop") && said.contains("cheaphand intents lay -"));
    // It shows as what the user typed.
    let user = |e: &Event| matches!(e, Event::User { text } if text == "/lay-out the shop");
    assert!(s.seen.iter().any(|h| user(&h.event)), "{}", s.told());
    s.tell(run("send-review", ""));
    s.idle().await;
    assert!(
        w.model
            .last("user", None)
            .contains("cheaphand review --title")
    );
    assert!(!w.path("home/own/skills/send-review").exists());
    s.tell(run("nothing", ""));
    s.until(|e| matches!(e, Event::Error { .. })).await;
}
