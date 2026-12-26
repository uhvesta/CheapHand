//! The todo tree of earlier versions, which had items beside the sessions. Each becomes a session
//! with an intent, and nothing of it is lost.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::{fs, io};

use cheaphand_core::{
    Origin, drop_session, edit_session, load_session, now_ms, put_beside, read_about, save_about,
    sessions_beside, stamp, write_session_as, write_whole,
};
use cheaphand_protocol::{AboutChange, Attachment, Intent, Intents, Stage, Standing, Step, Why};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::HEARS;
use super::keeper::{Kept, move_to_free};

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

/// Puts the old file away once the new one is written. An earlier version may have been used in
/// between, so there may be one already.
pub(super) fn put_away(home: &Path) {
    if move_to_free(&path(home), "old").is_ok() {
        let _ = fs::remove_file(taken(home));
    }
}

/// Which sessions the items get, as it is written down while they are taken over.
#[derive(Serialize, Deserialize)]
struct Taken {
    /// The file they are in. In another one the same numbers are other items.
    of: u64,
    ids: HashMap<u64, String>,
}

fn taken(home: &Path) -> PathBuf {
    home.join("todo.json.taken")
}

/// What there was in the todo tree, as intents.
///
/// # Errors
/// If its file can't be read, or a session for one can't be written. What was done until then is
/// done again the next time.
pub(super) fn taken_over(home: &Path) -> Result<Kept, Wrong> {
    let bytes = match fs::read(path(home)) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Kept::default()),
        Err(e) => return Err(e.into()),
    };
    let old: Old = serde_json::from_slice(&bytes).map_err(|e| Wrong::Damaged(e.to_string()))?;
    let of = stamp(&bytes);
    let mut t = old.todo;
    with_proposals(&mut t);
    let mut plans: HashMap<u64, Vec<String>> = HashMap::new();
    for s in sessions_beside(home) {
        let of = s.origin.from.strip_prefix("item-");
        if let Some(n) = of.and_then(|n| n.parse().ok()) {
            plans.entry(n).or_default().push(s.id);
        }
    }
    let ids = sessions_of(home, of, &t.items, &old.folders, &plans)?;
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

/// The session of each item: the one that works on it, or else its planning chat, or a new one. Which
/// that is stands written before any is made, so that no item gets two if this is cut off.
fn sessions_of(
    home: &Path,
    of: u64,
    items: &[Item],
    folders: &BTreeMap<u64, PathBuf>,
    plans: &HashMap<u64, Vec<String>>,
) -> io::Result<HashMap<u64, String>> {
    let known = fs::read(taken(home)).ok();
    let known = known.and_then(|b| serde_json::from_slice::<Taken>(&b).ok());
    let known = known.filter(|t| t.of == of).map(|t| t.ids);
    let mut ids = known.unwrap_or_default();
    let there = |id: &String| load_session(home, id).is_some();
    for i in items {
        ids.entry(i.id).or_insert_with(|| {
            let works = Some(&i.session).filter(|s| there(s)).cloned();
            let plan = || plans.get(&i.id).and_then(|p| p.first().cloned());
            { works.or_else(plan) }.unwrap_or_else(|| Uuid::new_v4().to_string())
        });
    }
    let t = Taken { of, ids };
    write_whole(&taken(home), &serde_json::to_string(&t)?)?;
    let new = { items.iter() }.filter(|i| !there(&t.ids[&i.id]));
    let new: Vec<_> = new.map(|i| (&t.ids[&i.id], i)).collect();
    let done = new.iter().try_for_each(|(id, i)| {
        let folder = folders.get(&i.id).map_or(Path::new(""), PathBuf::as_path);
        write_session_as(home, id, &i.title, folder, HEARS)
    });
    if done.is_err() {
        for (id, _) in new {
            let _ = drop_session(home, id);
        }
    }
    done.map(|()| t.ids)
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

    use cheaphand_core::{load_about, write_session};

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

    /// An earlier version was used again, which began a todo tree of its own.
    #[test]
    fn what_an_earlier_version_adds_later_is_taken_over_as_well() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        earlier(home);
        let mut k = super::super::Keeper::load(home, Default::default());
        let before = k.all().clone();
        // It was cut off here, before all was put away.
        let ids = before.intents.iter().map(|i| (1, i.id.clone()));
        let of = Taken {
            of: 0,
            ids: ids.take(1).collect(),
        };
        fs::write(taken(home), serde_json::to_string(&of).unwrap()).unwrap();
        let todo = r#"{"todo": {"items": [{"id": 1, "title": "Mend", "outcome": "It holds", "made": 1}], "last": 1, "at_once": 1}}"#;
        fs::write(path(home), todo).unwrap();
        k = super::super::Keeper::load(home, Default::default());
        let t = k.all();
        assert_eq!((t.run, t.at_once), (true, 3));
        assert_eq!(t.intents.len(), before.intents.len() + 1);
        for i in &before.intents {
            assert_eq!(t.get(&i.id), Some(i));
        }
        assert!(t.intents.iter().any(|i| i.title == "Mend"));
        assert!(!path(home).exists() && !taken(home).exists());
        // What the first one held is still there too.
        assert!(home.join("todo.json.old").exists() && home.join("todo.json.old-2").exists());

        // One that makes no sense is no reason to hide what there is.
        fs::write(path(home), "{").unwrap();
        k = super::super::Keeper::load(home, Default::default());
        assert_eq!(k.broken(), None);
        assert_eq!(k.all().intents.len(), before.intents.len() + 1);
        assert!(path(home).exists());
    }

    #[test]
    fn the_old_file_goes_once_the_new_one_could_be_written() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path();
        earlier(home);
        std::os::unix::fs::symlink(home.join("disk/i.json"), home.join("intents.json")).unwrap();
        let mut k = super::super::Keeper::load(home, Default::default());
        assert!(path(home).exists());
        fs::create_dir(home.join("disk")).unwrap();
        let shop = { k.all().intents.iter() }.find(|i| i.title == "Shop");
        let shop = shop.unwrap().id.clone();
        edit_session(home, &shop, |s| s.title = "Market".into()).unwrap();
        k.change(|_| Ok(())).unwrap();
        assert!(!path(home).exists());
        // So it isn't taken over once more, over what the user did since.
        k = super::super::Keeper::load(home, Default::default());
        assert_eq!(k.all().get(&shop).unwrap().title, "Market");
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
        // It was cut off when some of the sessions were there.
        assert!(taken_over(home).is_ok());
        let made = cheaphand_core::list_sessions(home);
        let new = made.iter().filter(|s| !s.hears.is_empty()).take(2);
        new.for_each(|s| drop_session(home, &s.id).unwrap());
        let k = super::super::Keeper::load(home, Default::default());
        let t = k.all();
        assert_eq!(t.intents.iter().filter(|i| i.title == "Shop").count(), 1);
        assert_eq!(cheaphand_core::list_sessions(home).len(), t.intents.len());
        assert!(!path(home).exists() && !taken(home).exists());
    }
}
