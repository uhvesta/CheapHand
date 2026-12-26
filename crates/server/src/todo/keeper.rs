//! Keeps the todo tree in one file, with what only the server needs to know of its items.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::{fs, io};

use cheaphand_core::{Env, make_item_space, stamp, write_whole};
use cheaphand_protocol::{Item, Stage, Todo, Way, Why, WhyKind, item_name};
use serde::{Deserialize, Serialize};

/// What there is in the file.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    todo: Todo,
    /// The folder of each item that has one.
    folders: BTreeMap<u64, PathBuf>,
    /// What the agent of each item was told of it, in short.
    told: BTreeMap<u64, u64>,
}

pub(crate) struct Keeper {
    at: PathBuf,
    kept: Kept,
    /// The file couldn't be read, and where it is now.
    broken: Option<String>,
    /// What the agents said that they did, before their turns were over.
    pub said: HashMap<u64, String>,
    /// Items whose agents were asked already why they stopped.
    pub nudged: HashSet<u64>,
    /// What went wrong last in the session of an item, and what its agent said last.
    pub wrong: HashMap<u64, (String, Way)>,
    pub last: HashMap<u64, String>,
    /// The last one that failed may have met with what the next one would too.
    pub failing: bool,
    /// What to say to items whose sessions are just closing.
    pub later: Vec<(u64, String)>,
    /// The environment of whoever had the agents run.
    pub env: Env,
    /// Something is different since the clients heard of it.
    pub news: bool,
}

/// Whether the item goes on by itself once its user has answered.
pub(super) fn asks(why: Option<&Why>) -> bool {
    why.is_some_and(|w| matches!(w.kind, WhyKind::Question | WhyKind::Permission))
}

/// Whether its agent is at something, be it that it waits for an answer.
pub(super) fn at_work(i: &Item) -> bool {
    i.stage == Stage::Working || i.stage == Stage::NeedsYou && asks(i.why.as_ref())
}

/// Puts a file that can't be read aside, under a name that is free.
fn put_aside(at: &Path) -> io::Result<PathBuf> {
    let mut to = at.with_extension("json.damaged");
    let mut n = 1;
    while to.exists() {
        n += 1;
        to = at.with_extension(format!("json.damaged-{n}"));
    }
    fs::rename(at, &to)?;
    Ok(to)
}

impl Keeper {
    pub fn load(home: &Path, env: Env) -> Self {
        let at = home.join("todo.json");
        let mut broken = None;
        let read = match fs::read(&at) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| e.to_string()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Kept::default()),
            Err(e) => Err(e.to_string()),
        };
        let mut kept = read.unwrap_or_else(|why| {
            let now = put_aside(&at).unwrap_or_else(|_| at.clone());
            broken = Some(format!(
                "The todo tree can't be read: {why}. Its file is kept as {}. Adding an item begins a new tree.",
                now.display()
            ));
            Kept::default()
        });
        kept.todo.at_once = kept.todo.at_once.max(1);
        for i in kept.todo.items.iter_mut().filter(|i| at_work(i)) {
            // Its session ended with the server. It is taken up again in its turn.
            (i.stage, i.why) = (Stage::Open, None);
        }
        Self {
            at,
            kept,
            broken,
            said: HashMap::new(),
            nudged: HashSet::new(),
            wrong: HashMap::new(),
            last: HashMap::new(),
            failing: false,
            later: Vec::new(),
            env,
            news: false,
        }
    }

    pub fn todo(&self) -> &Todo {
        &self.kept.todo
    }

    /// Why there is no tree, though there was one.
    pub fn broken(&self) -> Option<&str> {
        self.broken.as_deref()
    }

    /// Changes the tree, and writes it down.
    ///
    /// # Errors
    /// Says why it can't be.
    pub fn change<T>(
        &mut self,
        c: impl FnOnce(&mut Todo) -> Result<T, String>,
    ) -> Result<T, String> {
        let done = c(&mut self.kept.todo)?;
        self.broken = None;
        self.save()?;
        Ok(done)
    }

    pub fn set(&mut self, id: u64, stage: Stage, why: Option<Why>) {
        // What can't be written is in memory still, and is tried again with the next change.
        let _ = self.change(|t| {
            if let Some(i) = t.item_mut(id) {
                (i.stage, i.why) = (stage, why);
            }
            Ok(())
        });
    }

    fn save(&mut self) -> Result<(), String> {
        self.news = true;
        let t = &self.kept.todo;
        self.kept.folders.retain(|id, _| t.item(*id).is_some());
        self.kept.told.retain(|id, _| t.item(*id).is_some());
        let text = serde_json::to_string(&self.kept).map_err(|e| e.to_string())?;
        write_whole(&self.at, &text).map_err(|e| format!("The todo tree can't be saved: {e}."))
    }

    /// The folder of an item, in that of the one above it. It is made at first use and stays the
    /// same, whatever the item is called later and wherever it goes.
    pub fn folder(&mut self, home: &Path, id: u64) -> io::Result<PathBuf> {
        if let Some(f) = self.kept.folders.get(&id) {
            fs::create_dir_all(f)?;
            return Ok(f.clone());
        }
        let i = self.kept.todo.item(id);
        let (above, title) = i.map_or((0, String::new()), |i| (i.parent, i.title.clone()));
        let above = match above {
            0 => None,
            a => Some(self.folder(home, a)?),
        };
        let at = make_item_space(home, above.as_deref(), &title, |at| {
            self.kept.folders.values().any(|f| f == at)
        })?;
        self.kept.folders.insert(id, at.clone());
        let _ = self.save();
        Ok(at)
    }

    /// The folder in which an item is planned: its own if it has one by now or a title to call it by.
    pub fn planning_folder(&mut self, home: &Path, id: u64) -> io::Result<PathBuf> {
        let i = self.kept.todo.item(id);
        let (above, named) = i.map_or((0, true), |i| (i.parent, !i.title.is_empty()));
        if named || above == 0 || self.kept.folders.contains_key(&id) {
            return self.folder(home, id);
        }
        self.folder(home, above)
    }

    /// Whether the agent was told of the item as it is now. From now on it was.
    pub fn is_told(&mut self, id: u64, words: &str) -> bool {
        let now = stamp(words.as_bytes());
        let told = self.kept.told.insert(id, now) == Some(now);
        if !told {
            let _ = self.save();
        }
        told
    }

    /// Its agent has to be told of the item anew.
    pub fn untold(&mut self, id: u64) {
        self.kept.told.remove(&id);
    }

    /// The item that a session works on, or that is planned in it.
    pub fn item_of(&self, session: &str, beside: Option<&(String, String)>) -> Option<u64> {
        let works = self.todo().of_session(session).map(|i| i.id);
        works.or_else(|| cheaphand_protocol::item_named(&beside?.0))
    }
}

/// `outcome` set off, with a word where there is none.
fn outcome_of(i: &Item) -> &str {
    if i.outcome.is_empty() {
        "(not worked out yet)"
    } else {
        &i.outcome
    }
}

fn title(i: &Item) -> &str {
    if i.title.is_empty() {
        "(no title yet)"
    } else {
        &i.title
    }
}

/// An item, as its agent is told of it.
pub(crate) fn words_of(t: &Todo, i: &Item) -> String {
    let mut out = format!("# {}\n\nDone means:\n{}", title(i), outcome_of(i));
    let above = t.above(i.id);
    if !above.is_empty() {
        out.push_str("\n\nIt is a part of these, the nearest first:");
        for a in above {
            out.push_str(&format!(
                "\n- {}: {}",
                title(a),
                a.outcome.replace('\n', "\n  ")
            ));
        }
    }
    if !i.links.is_empty() {
        out.push_str("\n\nThese go with it:");
        for l in &i.links {
            out.push_str(&format!("\n- {}", l.target));
        }
    }
    out
}

/// The same for the chat in which it is planned, with what stands under it already.
pub(crate) fn plan_words_of(t: &Todo, i: &Item) -> String {
    let mut out = words_of(t, i);
    let rows = t.rows();
    let from = rows.iter().position(|r| r.0.id == i.id).unwrap_or(0);
    let deep = rows.get(from).map_or(0, |r| r.1);
    let under: Vec<_> = { rows.iter().skip(from + 1) }
        .take_while(|r| r.1 > deep)
        .collect();
    if !under.is_empty() {
        out.push_str("\n\nThese stand under it already:");
    }
    for (u, d) in under {
        let how = match u.stage {
            Stage::Done => " (done)",
            Stage::Dropped => " (dropped)",
            _ if u.draft => " (draft)",
            _ => "",
        };
        let indent = "  ".repeat(d - deep - 1);
        let outcome = u.outcome.replace('\n', &format!("\n{indent}  "));
        out.push_str(&format!("\n{indent}- {}{how}: {outcome}", title(u)));
    }
    out
}

/// What the chat of an item is called that has no title yet.
pub(crate) fn called(i: &Item) -> String {
    if i.title.is_empty() {
        item_name(i.id)
    } else {
        i.title.clone()
    }
}

#[cfg(test)]
mod tests {
    use cheaphand_protocol::{ItemChange, NewItem};

    use super::*;

    fn add(k: &mut Keeper, title: &str, parent: u64) -> u64 {
        let n = NewItem {
            title: title.into(),
            outcome: format!("{title} works"),
            parent,
            ..NewItem::default()
        };
        k.change(|t| t.add(n, 1)).unwrap()
    }

    #[test]
    fn it_is_there_again_and_what_was_at_work_is_open() {
        let d = tempfile::tempdir().unwrap();
        let mut k = Keeper::load(d.path(), Env::new());
        assert_eq!(k.todo().at_once, 1);
        let (a, b) = (add(&mut k, "Shop", 0), add(&mut k, "Pay", 1));
        k.set(a, Stage::Working, None);
        let why = Why::default();
        k.set(b, Stage::NeedsYou, Some(why.clone()));
        let k = Keeper::load(d.path(), Env::new());
        assert_eq!(k.todo().item(a).unwrap().stage, Stage::Open);
        let i = k.todo().item(b).unwrap();
        assert_eq!((i.stage, i.why.as_ref()), (Stage::NeedsYou, Some(&why)));
        assert!(!d.path().join("todo.json.damaged").exists());
    }

    #[test]
    fn a_damaged_file_is_kept_and_told_of() {
        let d = tempfile::tempdir().unwrap();
        for n in 0..2 {
            fs::write(d.path().join("todo.json"), "{\"todo\": {").unwrap();
            let mut k = Keeper::load(d.path(), Env::new());
            let kept = ["todo.json.damaged", "todo.json.damaged-2"][n];
            assert!(k.broken().unwrap().contains(kept), "{:?}", k.broken());
            assert_eq!(fs::read(d.path().join(kept)).unwrap(), b"{\"todo\": {");
            add(&mut k, "a", 0);
            assert_eq!(k.broken(), None);
        }
    }

    #[test]
    fn folders_go_by_titles_and_stay() {
        let d = tempfile::tempdir().unwrap();
        let mut k = Keeper::load(d.path(), Env::new());
        let (a, b) = (
            add(&mut k, "Open the shop!", 0),
            add(&mut k, "Übung: Pay & go", 1),
        );
        let c = add(&mut k, "übung pay go", 1);
        let at = k.folder(d.path(), b).unwrap();
        assert!(at.ends_with("spaces/open-the-shop/übung-pay-go"), "{at:?}");
        assert!(
            k.folder(d.path(), c)
                .unwrap()
                .ends_with("open-the-shop/übung-pay-go-2")
        );
        k.change(|t| t.change(b, ItemChange::Title { text: "x".into() }, 2))
            .unwrap();
        k.change(|t| {
            t.change(
                b,
                ItemChange::Move {
                    parent: 0,
                    before: 0,
                },
                2,
            )
        })
        .unwrap();
        assert_eq!(k.folder(d.path(), b).unwrap(), at);
        // One that was taken away while it was empty isn't given to another.
        fs::remove_dir(&at).unwrap();
        let d2 = add(&mut k, "Übung pay go", 1);
        assert!(k.folder(d.path(), d2).unwrap().ends_with("übung-pay-go-3"));
        assert_eq!(k.folder(d.path(), b).unwrap(), at);
        let shop = k.folder(d.path(), a).unwrap();
        assert_eq!(cheaphand_core::space_of(d.path(), &at), Some(shop.clone()));
        let new = add(&mut k, "", a);
        assert_eq!(k.planning_folder(d.path(), new).unwrap(), shop);
        let top = add(&mut k, "", 0);
        assert!(
            k.planning_folder(d.path(), top)
                .unwrap()
                .parent()
                .unwrap()
                .ends_with("spaces")
        );
    }

    #[test]
    fn an_agent_hears_what_is_above_and_a_plan_what_is_under() {
        let d = tempfile::tempdir().unwrap();
        let mut k = Keeper::load(d.path(), Env::new());
        let (a, b) = (add(&mut k, "Shop", 0), add(&mut k, "Pay", 1));
        add(&mut k, "Card", b);
        k.change(|t| t.attach(b, "https://jira.example/SHOP-1"))
            .unwrap();
        let t = k.todo();
        assert_eq!(
            words_of(t, t.item(b).unwrap()),
            "# Pay\n\nDone means:\nPay works\n\nIt is a part of these, the nearest first:\n- Shop: Shop works\n\nThese go with it:\n- https://jira.example/SHOP-1"
        );
        let plan = plan_words_of(t, t.item(a).unwrap());
        assert!(
            plan.ends_with("already:\n- Pay (draft): Pay works\n  - Card (draft): Card works"),
            "{plan}"
        );
        let words = words_of(t, t.item(b).unwrap());
        assert!(!k.is_told(b, &words));
        assert!(k.is_told(b, &words));
    }
}
