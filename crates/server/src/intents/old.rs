//! The todo tree of earlier versions, which had items beside the sessions. Each becomes a session
//! with an intent, and nothing of it is lost.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::{fs, io};

use cheaphand_core::{
    Origin, edit_session, load_about, load_session, now_ms, put_beside, save_about,
    sessions_beside, write_session,
};
use cheaphand_protocol::{AboutChange, Attachment, Intent, Intents, Stage, Standing, Step, Why};
use serde::Deserialize;

use super::HEARS;
use super::keeper::Kept;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Old {
    todo: Todo,
    folders: BTreeMap<u64, PathBuf>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Todo {
    items: Vec<Item>,
    run: bool,
    at_once: u64,
    paused: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Item {
    id: u64,
    title: String,
    outcome: String,
    draft: bool,
    parent: u64,
    /// With `dropped` as well.
    stage: String,
    why: Option<Why>,
    steps: Vec<Step>,
    links: Vec<Attachment>,
    from: u64,
    chat: String,
    session: String,
    proposal: Option<Proposal>,
    made: u64,
    ended: u64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Proposal {
    title: String,
    outcome: String,
    items: Vec<Proposed>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Proposed {
    title: String,
    outcome: String,
    under: Option<usize>,
}

pub(super) fn path(home: &Path) -> PathBuf {
    home.join("todo.json")
}

/// Puts the old file away once the new one is written.
pub(super) fn put_away(home: &Path) {
    let _ = fs::rename(path(home), home.join("todo.json.old"));
}

/// What there was in the todo tree, as intents.
///
/// # Errors
/// If its file can't be read.
pub(super) fn taken_over(home: &Path) -> Result<Kept, String> {
    let old: Old = match fs::read(path(home)) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Kept::default()),
        Err(e) => return Err(e.to_string()),
    };
    let wrong = |e: io::Error| format!("a session can't be written for it: {e}");
    let mut t = old.todo;
    with_proposals(&mut t);
    let mut plans: HashMap<u64, Vec<String>> = HashMap::new();
    for s in sessions_beside(home) {
        let of = s.origin.from.strip_prefix("item-");
        if let Some(n) = of.and_then(|n| n.parse().ok()) {
            plans.entry(n).or_default().push(s.id);
        }
    }
    let mut ids: HashMap<u64, String> = HashMap::new();
    for i in &t.items {
        let folder = old.folders.get(&i.id);
        let plans = plans.remove(&i.id).unwrap_or_default();
        let id = session_of(home, i, folder, plans).map_err(wrong)?;
        ids.insert(i.id, id);
    }
    let id = |n: u64| ids.get(&n).cloned().unwrap_or_default();
    let mut all = Vec::with_capacity(t.items.len());
    for i in t.items {
        let parent = match i.parent {
            0 => from_chat(home, &i.chat),
            p => id(p),
        };
        let mut about = load_about(home, &id(i.id));
        about.parent = if parent.is_empty() {
            "-".to_owned()
        } else {
            parent
        };
        let away = (i.stage == "dropped").then_some(AboutChange::Stand {
            standing: Standing::Archived,
        });
        let links = i
            .links
            .into_iter()
            .map(|l| AboutChange::Attach { target: l.target });
        for c in links.chain(away) {
            // It said what it is about when it was attached.
            let _ = about.apply(c, now_ms(), |_| String::new());
        }
        save_about(home, &id(i.id), &about).map_err(wrong)?;
        all.push(Intent {
            id: id(i.id),
            text: i.outcome,
            draft: i.draft,
            stage: match i.stage.as_str() {
                "done" => Stage::Done,
                "needs_you" => Stage::NeedsYou,
                _ => Stage::Open,
            },
            why: i.why,
            steps: i.steps,
            from: id(i.from),
            made: i.made,
            ended: i.ended,
            ..Intent::default()
        });
    }
    Ok(Kept {
        all: Intents {
            intents: all,
            run: t.run,
            at_once: t.at_once,
            paused: t.paused,
            ..Intents::default()
        },
        ..Kept::default()
    })
}

/// What a planning chat proposed and nobody took yet becomes drafts, as anything else is.
fn with_proposals(t: &mut Todo) {
    let mut last = t.items.iter().map(|i| i.id).max().unwrap_or(0);
    let mut new = Vec::new();
    for i in &mut t.items {
        let Some(p) = i.proposal.take() else { continue };
        if i.title.is_empty() {
            i.title = p.title;
        }
        if i.outcome.is_empty() {
            i.outcome = p.outcome;
        }
        let first = last + 1;
        for n in p.items {
            last += 1;
            new.push(Item {
                id: last,
                title: n.title,
                outcome: n.outcome,
                draft: true,
                parent: n.under.map_or(i.id, |u| first + u as u64),
                made: now_ms(),
                ..Item::default()
            });
        }
    }
    t.items.extend(new);
}

/// The session of an item: the one that works on it, or else its planning chat, or a new one. Other
/// chats that it was planned in stand beside that.
fn session_of(
    home: &Path,
    i: &Item,
    folder: Option<&PathBuf>,
    plans: Vec<String>,
) -> io::Result<String> {
    let mut plans = plans.into_iter();
    let works = load_session(home, &i.session).map(|s| s.id);
    let id = match works.or_else(|| plans.next()) {
        Some(id) => id,
        None => {
            let none = PathBuf::new();
            return write_session(home, &i.title, folder.unwrap_or(&none), HEARS);
        }
    };
    edit_session(home, &id, |s| {
        s.origin = Origin::default();
        if !i.title.is_empty() {
            (s.title, s.named) = (i.title.clone(), true);
        }
    })?;
    for p in plans {
        put_beside(home, &p, &id)?;
    }
    Ok(id)
}

/// The session that an item came from, if that is still there.
fn from_chat(home: &Path, chat: &str) -> String {
    let Some(s) = load_session(home, chat) else {
        return String::new();
    };
    let main = if s.origin.is_beside() {
        s.origin.from
    } else {
        s.id
    };
    load_session(home, &main).map_or_else(String::new, |s| s.id)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// A tree of an earlier version, with a chat for every case there was.
    fn earlier(home: &Path) -> [String; 4] {
        let new = |title: &str| write_session(home, title, Path::new("/w"), "").unwrap();
        let (chat, works, plan, other) = (new("Chat"), new("Pay"), new(""), new(""));
        for (id, n) in [(&plan, 3), (&other, 2)] {
            edit_session(home, id, |s| {
                s.origin = Origin {
                    from: format!("item-{n}"),
                    how: "intent".into(),
                    ..Origin::default()
                };
            })
            .unwrap();
        }
        let items = serde_json::json!([
            {"id": 1, "title": "Shop", "outcome": "It sells", "stage": "open", "chat": chat, "made": 1},
            {"id": 2, "title": "Pay", "outcome": "Cards work", "parent": 1, "stage": "needs_you", "why": {"kind": "says_done", "text": "Did it", "at": 5}, "session": works, "made": 1,
             "links": [{"id": 1, "kind": "pull", "name": "o/r #7", "about": "", "target": "https://github.com/o/r/pull/7"}]},
            {"id": 3, "title": "Ship", "draft": true, "parent": 1, "stage": "open", "made": 1,
             "proposal": {"outcome": "Parcels go out", "items": [{"title": "Weigh", "outcome": "a"}, {"title": "Print", "outcome": "b", "under": 0}]}},
            {"id": 4, "title": "Old", "outcome": "x", "stage": "dropped", "from": 2, "made": 1, "ended": 3},
        ]);
        let todo = serde_json::json!({
            "todo": {"items": items, "last": 9, "run": true, "at_once": 3},
            "folders": {"1": "/h/spaces/shop"},
        });
        fs::write(path(home), todo.to_string()).unwrap();
        [chat, works, plan, other]
    }

    #[test]
    fn a_todo_tree_becomes_sessions_with_intents() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        let [chat, works, plan, other] = earlier(home);
        let mut k = super::super::Keeper::load(home, Default::default());
        let t = k.all().clone();
        assert_eq!((t.run, t.at_once), (true, 3));
        let of = |title: &str| t.intents.iter().find(|i| i.title == title).unwrap();
        let (shop, pay, ship, old) = (of("Shop"), of("Pay"), of("Ship"), of("Old"));
        // The chat it came from holds it, and the others stand as they stood.
        assert!(t.get(&chat).unwrap().plain);
        assert_eq!((&shop.parent, &pay.parent), (&chat, &shop.id));
        assert_eq!((&pay.id, &ship.id), (&works, &plan));
        assert_eq!(pay.why.as_ref().unwrap().text, "Did it");
        assert_eq!(load_about(home, &works).attachments[0].name, "o/r #7");
        assert_eq!(load_session(home, &other).unwrap().origin.from, works);
        assert_eq!(
            load_session(home, &shop.id).unwrap().cwd,
            Path::new("/h/spaces/shop")
        );
        assert!(!load_session(home, &plan).unwrap().origin.is_beside());
        // What was only proposed is a draft like others.
        assert_eq!((ship.text.as_str(), ship.draft), ("Parcels go out", true));
        assert_eq!(
            (&of("Weigh").parent, &of("Print").parent),
            (&ship.id, &of("Weigh").id)
        );
        assert!(old.archived && old.from == pay.id && old.ended == 3);
        let ids: BTreeSet<_> = t.intents.iter().map(|i| &i.id).collect();
        assert_eq!(ids.len(), 7);
        // Only once.
        assert!(!path(home).exists() && home.join("todo.json.old").exists());
        k = super::super::Keeper::load(home, Default::default());
        assert_eq!(k.all(), &t);
    }

    #[test]
    fn a_damaged_one_is_kept_and_told_of() {
        let d = tempfile::tempdir().unwrap();
        fs::write(path(d.path()), "{\"todo\": {").unwrap();
        let k = super::super::Keeper::load(d.path(), Default::default());
        assert!(
            k.broken().unwrap().contains("todo.json.damaged"),
            "{:?}",
            k.broken()
        );
        assert!(d.path().join("todo.json.damaged").exists());
    }
}
