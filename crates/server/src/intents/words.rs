//! An intent as the agent of its session reads it.

use std::path::Path;

use cheaphand_core::{BEGUN, DRAFT, WRITTEN, above_path, aim_path, load_session, write_whole};
use cheaphand_protocol::{Intent, Intents, Stage};

fn title(i: &Intent) -> &str {
    if i.title.is_empty() {
        "(no title yet)"
    } else {
        &i.title
    }
}

/// How an intent stands, with those above it and under it. `works` is where the session above works,
/// and `said` the file with what was said there.
fn words_of(t: &Intents, i: &Intent, works: &str, said: &str) -> String {
    let state = match i.stage {
        _ if i.needs_intent() => DRAFT,
        _ if i.draft => WRITTEN,
        Stage::Done => "State: done",
        _ => BEGUN,
    };
    let text = match (i.text.as_str(), i.open.as_str()) {
        ("", "") => "Nobody has said yet what is wanted.".to_owned(),
        ("", open) => format!("To be found out first: {open}"),
        (text, _) => text.to_owned(),
    };
    let mut out = format!("{state}\nTitle: {}\n\n{text}", title(i));
    let above: Vec<_> = t.above(&i.id);
    if above.iter().any(|a| !a.plain) {
        out.push_str("\n\nIt is a part of these, the nearest first:");
        for a in above.iter().filter(|a| !a.plain) {
            let text = if a.text.is_empty() { &a.open } else { &a.text };
            out.push_str(&format!("\n- {}: {}", title(a), text.replace('\n', "\n  ")));
        }
    }
    if !works.is_empty() {
        out.push_str(&format!("\n\nThe session above it works in {works}."));
    }
    if !said.is_empty() {
        out.push_str(&format!(
            "\n\nWhat was said in the session above it is in {said}. Read what you need of it."
        ));
    }
    let under = t.words_under(&i.id);
    if !under.is_empty() {
        out.push_str(&format!("\n\nThese stand under it:\n{under}"));
    }
    out
}

/// Writes it where the agent finds it.
pub(super) fn write_words(home: &Path, t: &Intents, i: &Intent) {
    let works = load_session(home, &i.parent).map(|s| s.cwd.display().to_string());
    let said = above_path(home, &i.id);
    let said = said.exists().then(|| said.display().to_string());
    let text = words_of(t, i, &works.unwrap_or_default(), &said.unwrap_or_default());
    // Without it the agent only knows less.
    let _ = write_whole(&aim_path(home, &i.id), &text);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(id: &str, parent: &str, text: &str) -> Intent {
        Intent {
            id: id.into(),
            title: id.to_uppercase(),
            text: text.into(),
            parent: parent.into(),
            ..Intent::default()
        }
    }

    #[test]
    fn an_agent_hears_what_is_above_and_what_is_under() {
        let chat = Intent {
            plain: true,
            ..one("chat", "", "")
        };
        let t = Intents {
            intents: vec![
                chat,
                one("shop", "chat", "It sells"),
                one("pay", "shop", "Cards work\nand vouchers"),
                Intent {
                    draft: true,
                    open: "Which?".into(),
                    ..one("bank", "pay", "")
                },
            ],
            ..Intents::default()
        };
        let of = |id: &str| words_of(&t, t.get(id).unwrap(), "", "");
        assert_eq!(
            of("pay"),
            "State: ready\nTitle: PAY\n\nCards work\nand vouchers\n\nIt is a part of these, the nearest first:\n- SHOP: It sells\n\nThese stand under it:\n- bank BANK (draft, needs an intent)\n  open: Which?"
        );
        assert!(of("bank").starts_with("State: draft\nTitle: BANK\n\nTo be found out first: Which?\n\nIt is a part of these, the nearest first:\n- PAY: Cards work\n  and vouchers\n- SHOP"));
        let with = words_of(&t, t.get("shop").unwrap(), "/w", "/s/above.md");
        assert!(with.contains("It sells\n\nThe session above it works in /w.\n\nWhat was said in the session above it is in /s/above.md."), "{with}");
    }
}
