//! The todo tree of earlier versions, which had items beside the sessions. Each becomes a session
//! with an intent, and nothing of it is lost.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::{fs, io};

use cheaphand_core::{
    Origin, drop_session, edit_session, load_session, now_ms, put_beside, read_about, save_about,
    sessions_beside, write_session, write_whole,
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

/// Why the todo tree couldn't be taken over.
#[derive(Debug)]
pub(super) enum Wrong {
    /// Its file makes no sense.
    Damaged(String),
    /// Something can't be read or written now, which may be over the next time.
    Now(io::Error),
}

impl From<io::Error> for Wrong {
    fn from(e: io::Error) -> Self {
        Self::Now(e)
    }
}

pub(super) fn path(home: &Path) -> PathBuf {
    home.join("todo.json")
}

/// Puts the old file away once the new one is written.
pub(super) fn put_away(home: &Path) {
    let _ = fs::rename(path(home), home.join("todo.json.old"));
    let _ = fs::remove_file(taken(home));
}

/// Which sessions the items get, while they are taken over.
fn taken(home: &Path) -> PathBuf {
    home.join("todo.json.taken")
}

/// What there was in the todo tree, as intents.
///
/// # Errors
/// If its file can't be read, or a session for one can't be written. What was done until then is
/// done again the next time.
pub(super) fn taken_over(home: &Path) -> Result<Kept, Wrong> {
    let old: Old = match fs::read(path(home)) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| Wrong::Damaged(e.to_string()))?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Kept::default()),
        Err(e) => return Err(e.into()),
    };
    let mut t = old.todo;
    with_proposals(&mut t);
    let mut plans: HashMap<u64, Vec<String>> = HashMap::new();
    for s in sessions_beside(home) {
        let of = s.origin.from.strip_prefix("item-");
        if let Some(n) = of.and_then(|n| n.parse().ok()) {
            plans.entry(n).or_default().push(s.id);
        }
    }
    let ids = sessions_of(home, &t.items, &old.folders, &plans)?;
    for i in &t.items {
        let plans = plans.remove(&i.id).unwrap_or_default();
        take_in(home, i, old.folders.get(&i.id), &ids[&i.id], plans)?;
    }
    let id = |n: u64| ids.get(&n).cloned().unwrap_or_default();
    let mut all = Vec::with_capacity(t.items.len());
    for i in t.items {
        let parent = match i.parent {
            0 => from_chat(home, &i.chat),
            p => id(p),
        };
        let mut about = read_about(home, &id(i.id))?;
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
        save_about(home, &id(i.id), &about)?;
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

/// The session of each item: the one that works on it, or else its planning chat, or a new one. That
/// is written down before anything else is done, so that no item gets two if this is cut off.
fn sessions_of(
    home: &Path,
    items: &[Item],
    folders: &BTreeMap<u64, PathBuf>,
    plans: &HashMap<u64, Vec<String>>,
) -> io::Result<HashMap<u64, String>> {
    let known = fs::read(taken(home)).ok();
    let mut ids: HashMap<u64, String> = known
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut new = Vec::new();
    let mut all = || {
        for i in items {
            if ids
                .get(&i.id)
                .is_some_and(|id| load_session(home, id).is_some())
            {
                continue;
            }
            let works = load_session(home, &i.session).map(|s| s.id);
            let plan = || plans.get(&i.id).and_then(|p| p.first().cloned());
            let id = if let Some(id) = works.or_else(plan) {
                id
            } else {
                let none = PathBuf::new();
                let folder = folders.get(&i.id).unwrap_or(&none);
                let id = write_session(home, &i.title, folder, HEARS)?;
                new.push(id.clone());
                id
            };
            ids.insert(i.id, id);
        }
        write_whole(&taken(home), &serde_json::to_string(&ids)?)
    };
    let done = all();
    if done.is_err() {
        for id in new {
            let _ = drop_session(home, &id);
        }
    }
    done.map(|()| ids)
}

/// Makes `id` the session of an item. The chats that it was planned in stand beside that.
fn take_in(
    home: &Path,
    i: &Item,
    folder: Option<&PathBuf>,
    id: &str,
    plans: Vec<String>,
) -> io::Result<()> {
    let planned = plans.iter().any(|p| p == id);
    edit_session(home, id, |s| {
        s.origin = Origin::default();
        if planned {
            // A planning chat was in the folder of the session that the item came from, and work is
            // done in one of its own, which is made if there is none yet.
            s.cwd = folder.cloned().unwrap_or_default();
        }
        if !i.title.is_empty() {
            (s.title, s.named) = (i.title.clone(), true);
        }
    })?;
    for p in plans.iter().filter(|p| *p != id) {
        put_beside(home, p, id)?;
    }
    Ok(())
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

    use cheaphand_core::load_about;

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
        let plan = load_session(home, &plan).unwrap();
        assert!(!plan.origin.is_beside());
        // It is worked on in a folder of its own, and not where it was planned.
        assert_eq!(plan.cwd, Path::new(""));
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

    #[test]
    fn what_cant_be_written_now_is_taken_over_the_next_time() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        earlier(home);
        let before = sessions_beside(home).len() + cheaphand_core::list_sessions(home).len();
        fs::create_dir(taken(home)).unwrap();
        let mut k = super::super::Keeper::load(home, Default::default());
        assert!(k.broken().unwrap().contains("tried again"));
        assert!(k.change(|_| Ok(())).is_err());
        assert!(path(home).exists() && !home.join("intents.json").exists());
        let after = sessions_beside(home).len() + cheaphand_core::list_sessions(home).len();
        assert_eq!(before, after);

        fs::remove_dir(taken(home)).unwrap();
        // It was cut off once it was written down which sessions there are.
        assert!(taken_over(home).is_ok());
        let k = super::super::Keeper::load(home, Default::default());
        let t = k.all();
        assert_eq!(t.intents.iter().filter(|i| i.title == "Shop").count(), 1);
        assert_eq!(cheaphand_core::list_sessions(home).len(), t.intents.len());
        assert!(!path(home).exists() && !taken(home).exists());
    }
}
