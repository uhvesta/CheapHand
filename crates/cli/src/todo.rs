//! `cheaphand todo`: the list of work that agents go through, without a window.

use cheaphand_client::reach;
use cheaphand_core::{make_home, open_log};
use cheaphand_protocol::{Mark, Progress, TodoChange, TodoItem, TodoNew, TodoTree};
use serde_json::{Value, json};

use crate::args::TodoDoes;
use crate::server::program;
use crate::{Here, Stop, say};

/// How an item stands, in a few words.
fn facts(t: &TodoTree, i: &TodoItem) -> String {
    let word = match (i.progress, i.mark) {
        (Progress::Open, Mark::Ready) => match t.held_back(i.id) {
            None if t.next == i.id => "next",
            None => "ready",
            Some(why) => why,
        },
        (Progress::Open, m) => m.label(),
        (p, _) => p.label(),
    };
    let word = word.to_lowercase();
    match (&i.ask, i.why.lines().next()) {
        (Some(a), _) => format!("{word}: {}", a.text.lines().next().unwrap_or_default()),
        (None, Some(why)) if !why.is_empty() => format!("{word}: {why}"),
        _ => word,
    }
}

/// The items with their numbers, each under the one it is in.
fn lines(t: &TodoTree) -> Vec<String> {
    let line = |i: &TodoItem| {
        let deep = "  ".repeat(t.depth(i.id));
        format!("{deep}{}  {} ({})", i.id, i.title, facts(t, i))
    };
    t.items.iter().map(line).collect()
}

fn show(t: &TodoTree, whole: bool) {
    if whole {
        println!("{}", serde_json::to_string_pretty(t).unwrap_or_default());
        return;
    }
    for l in lines(t) {
        println!("{l}");
    }
    say(match (t.items.is_empty(), t.running, t.why.as_str()) {
        (true, ..) => {
            "Nothing is on the list. cheaphand todo add TITLE puts something on it.".into()
        }
        (_, true, _) => "It is running.".to_owned(),
        (_, _, "") => "It is paused. cheaphand todo run lets agents work on it.".to_owned(),
        (_, _, why) => format!("It is paused: {why}"),
    });
}

fn request(does: Option<TodoDoes>, env: &cheaphand_core::Env) -> (&'static str, Value) {
    match does {
        None => ("todo.read", json!({})),
        Some(TodoDoes::Add {
            title,
            done_when,
            notes,
            within,
            draft,
        }) => {
            let new = TodoNew {
                title: title.join(" "),
                done_when,
                notes,
                mark: if draft { Mark::Draft } else { Mark::Ready },
                items: Vec::new(),
            };
            let c = TodoChange::Add {
                parent: within,
                before: 0,
                items: vec![new],
                session: String::new(),
            };
            ("todo.change", json!({"change": c}))
        }
        Some(TodoDoes::Run { id }) => {
            let mut p = json!({"on": true, "env": env});
            if let Some(id) = id {
                p["item"] = json!(id);
            }
            ("todo.run", p)
        }
        Some(TodoDoes::Pause { now }) => ("todo.run", json!({"on": false, "now": now})),
    }
}

pub(crate) async fn run(h: &Here, does: Option<TodoDoes>, whole: bool) -> Result<(), Stop> {
    make_home(&h.config.home);
    let log = open_log(&h.config.home, "server").ok();
    let (client, _events) = reach(&h.config.home, &program(), log).await?;
    let (method, params) = request(does, &h.env);
    let t = client.call(method, params).await?;
    client.end().await;
    show(&serde_json::from_value(t)?, whole);
    Ok(())
}
