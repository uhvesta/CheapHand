//! What goes from one open session to another. They are independent, and nothing passes between them
//! by itself: only what an agent does because its user asked for it. The server stands between them.

use std::path::{Path, PathBuf};

use cheaphand_protocol::{AgentMode, Permissions, Rule, TodoNew, TodoStep};
use serde_json::Value;

use crate::json::Json;
use crate::store::{SessionInfo, list_sessions, session_dir};
use crate::text::{cut, one_line};

/// What an agent wants of another session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Errand {
    pub call: String,
    /// The session, or empty for a new one.
    pub to: String,
    /// What it is told. Without it, it is what was said there that is wanted.
    pub text: String,
    /// What a new one starts with, besides the folder and the environment.
    pub agent: String,
    pub model: String,
    pub effort: String,
    pub mode: AgentMode,
    pub permissions: Permissions,
    /// The rules of the session that asks which let less happen.
    pub rules: Vec<Rule>,
    /// It is about the item of the todo tree that the session works on, and not about another
    /// session.
    pub todo: Option<TodoCall>,
}

/// What an agent says of the item that it works on. More than this it can't do to the todo tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TodoCall {
    /// All of its steps, as they are now.
    pub steps: Option<Vec<TodoStep>>,
    pub links: Vec<String>,
    pub follow_up: Option<TodoNew>,
    /// It says that the item is done, and how it knows.
    pub done: Option<String>,
}

impl TodoCall {
    pub(crate) fn read(args: &Value) -> Result<Self, String> {
        let step = |v: &Value| match v {
            Value::String(s) => TodoStep {
                text: s.clone(),
                done: false,
            },
            _ => TodoStep {
                text: v.text("text").to_owned(),
                done: v.flag("done"),
            },
        };
        let steps = args.get("steps").and_then(Value::as_array).map(|all| {
            let all = all.iter().map(step);
            all.filter(|s| !s.text.trim().is_empty()).collect()
        });
        let link = args.text("link").trim();
        let f = args.at("follow_up");
        let title = match f {
            Value::String(s) => s.as_str(),
            _ => f.text("title"),
        };
        let follow_up = (!title.trim().is_empty()).then(|| TodoNew {
            title: one_line(title),
            done_when: f.text("done_when").trim().to_owned(),
            notes: f.text("notes").trim().to_owned(),
            ..TodoNew::default()
        });
        let done = args.text("done").trim();
        let c = Self {
            steps,
            links: { link.split_whitespace() }.map(str::to_owned).collect(),
            follow_up,
            done: (!done.is_empty()).then(|| done.to_owned()),
        };
        if c == Self::default() {
            return Err("todo: say one of steps, link, follow_up or done".to_owned());
        }
        Ok(c)
    }
}

/// What a session hears from others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Word {
    /// What came of an errand, and the new session with its title, if one was started.
    Back {
        call: String,
        text: String,
        ok: bool,
        new: Option<(String, String)>,
    },
    /// Something about its work changed, which it is told with the next message.
    Heard { text: String },
    /// A message that another session's agent sent.
    Told {
        session: String,
        title: String,
        text: String,
    },
}

const HEAD: (&str, &str) = (
    "[This message is from another session, \"",
    "\", not from the user]\n",
);

/// A message from another session, as the model reads it.
pub(crate) fn from_other(title: &str, text: &str) -> String {
    format!("{}{}{}{text}", HEAD.0, title.replace('"', "'"), HEAD.1)
}

/// The title and the text of such a message.
pub(crate) fn read_from_other(text: &str) -> Option<(&str, &str)> {
    text.strip_prefix(HEAD.0)?.split_once(HEAD.1)
}

/// Whether a title was made from such a message.
pub(crate) fn is_from_other(title: &str) -> bool {
    title.starts_with(HEAD.0)
}

/// How much a session lets happen without a question.
const fn rank(p: Permissions) -> u8 {
    match p {
        Permissions::Never => 0,
        Permissions::Ask => 1,
        Permissions::Edits => 2,
        Permissions::Auto => 3,
        Permissions::All => 4,
    }
}

/// Whether `a` lets more happen than `b`.
pub(crate) fn looser(a: Permissions, b: Permissions) -> bool {
    rank(a) > rank(b)
}

/// How many sessions are named when none or several fit.
const FEW: usize = 8;

/// The session that `what` means, by its id or its title, other than `but`.
pub(crate) fn find_session(home: &Path, but: &str, what: &str) -> Result<SessionInfo, String> {
    let all: Vec<_> = list_sessions(home)
        .into_iter()
        .filter(|s| s.id != but && !s.title.is_empty())
        .collect();
    let want = what.trim().to_lowercase();
    let whole = |s: &&SessionInfo| s.id == want || s.title.to_lowercase() == want;
    let part = |s: &&SessionInfo| s.title.to_lowercase().contains(&want);
    let mut fit: Vec<_> = all.iter().filter(whole).collect();
    if fit.is_empty() {
        fit = all.iter().filter(part).collect();
    }
    if let [one] = fit[..] {
        return Ok(one.clone());
    }
    let line = |s: &SessionInfo| format!("\n- {} ({})", cut(&one_line(&s.title), 80), s.id);
    let (head, list) = if fit.is_empty() {
        (
            "No session is called that. The latest:",
            all.iter().collect(),
        )
    } else {
        ("Several sessions fit. Name one by its id:", fit)
    };
    let list: String = list.into_iter().take(FEW).map(line).collect();
    Err(format!("{head}{list}"))
}

/// The file in which a session's conversation can be read.
pub fn conversation_path(home: &Path, id: &str) -> PathBuf {
    session_dir(home, id).join("conversation.md")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::store::save_session;

    #[test]
    fn what_an_agent_says_of_its_item() {
        let read = |v| TodoCall::read(&v);
        for nothing in [json!({}), json!({"done": " "}), json!({"follow_up": {}})] {
            assert!(read(nothing).is_err());
        }
        let c = read(json!({
            "steps": ["look", {"text": "fix", "done": true}, " "],
            "link": "https://a.b/1",
            "follow_up": {"title": "Later\nit", "done_when": "x"},
            "mark": "ready",
        }));
        let c = c.unwrap();
        let steps: Vec<_> = { c.steps.unwrap().into_iter() }
            .map(|s| (s.text, s.done))
            .collect();
        assert_eq!(
            steps,
            [("look".to_owned(), false), ("fix".to_owned(), true)]
        );
        assert_eq!(c.links, ["https://a.b/1"]);
        let f = c.follow_up.unwrap();
        assert_eq!((f.title.as_str(), f.done_when.as_str()), ("Later it", "x"));
        let one = read(json!({"follow_up": "Only a title"})).unwrap();
        assert_eq!(one.follow_up.unwrap().title, "Only a title");
        assert_eq!(read(json!({"steps": []})).unwrap().steps, Some(Vec::new()));
    }

    #[test]
    fn a_message_from_another_session_is_known_again() {
        let text = from_other("Fix \"it\"", "do\nthis");
        assert_eq!(read_from_other(&text), Some(("Fix 'it'", "do\nthis")));
        assert_eq!(read_from_other("do this"), None);
    }

    #[test]
    fn a_session_is_found_by_its_title_or_its_id() {
        let t = tempfile::tempdir().unwrap();
        for (used, (id, title)) in [
            ("a", "Rework the API"),
            ("b", "Docs"),
            ("c", "Docs of the API"),
            ("d", ""),
        ]
        .into_iter()
        .enumerate()
        {
            let s = SessionInfo {
                id: id.into(),
                title: title.into(),
                used: used as u64,
                ..SessionInfo::default()
            };
            save_session(t.path(), &s).unwrap();
        }
        let find = |what: &str| find_session(t.path(), "a", what).map(|s| s.id);
        assert_eq!(find("docs"), Ok("b".into()), "the whole title comes first");
        assert_eq!(find("of the api"), Ok("c".into()));
        assert_eq!(find("c"), Ok("c".into()));
        assert_eq!(
            find("doc"),
            Err(
                "Several sessions fit. Name one by its id:\n- Docs of the API (c)\n- Docs (b)"
                    .into()
            )
        );
        assert!(find("rework").unwrap_err().starts_with("No session"));
    }
}
