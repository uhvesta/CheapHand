//! Keeps the intents in one file, with what only the server needs to know of them. The title of each,
//! where it stands and whether it is put away are the session's, and are read from there.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::{fs, io};

use cheaphand_core::{Env, load_about, load_session, now_ms, stamp, write_whole};
use cheaphand_protocol::{Intent, Intents, Lot, Stage, Standing, Way, Why, WhyKind};
use serde::{Deserialize, Serialize};

use super::old::{self, Wrong};
use super::put_under;

/// What there is in the file.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Kept {
    pub all: Intents,
    /// The sessions whose agents laid something out: what that was last, and what they know of it.
    pub laid: BTreeMap<String, Layer>,
    /// The server ended as it should, though agents were at work.
    pub ended: bool,
    /// How often in a row it was killed while each of these was at work.
    pub killed: BTreeMap<String, u64>,
    /// The thousandths of an AI credit that agents used since their user had them run.
    pub used: u64,
}

/// So many times, and one that the server was killed with is left to its user. It may be what kills
/// it, and each time costs what the agent does until then.
const MOST_KILLED: u64 = 3;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Layer {
    pub lot: Lot,
    /// How what stands under it was when it was told, in short.
    pub told: u64,
}

pub(crate) struct Keeper {
    home: PathBuf,
    at: PathBuf,
    kept: Kept,
    /// The file couldn't be read, and where it is now.
    broken: Option<String>,
    /// There is a todo tree of an earlier version that couldn't be taken over yet. Until it is,
    /// nothing is written, or it would never be.
    waits: bool,
    /// There is one that was taken over, and nothing of it is written down yet.
    earlier: bool,
    /// What the agents said that they did, before their turns were over.
    pub said: HashMap<String, String>,
    /// Sessions whose agents were asked already why they stopped.
    pub nudged: HashSet<String>,
    /// What went wrong last in each session, and what its agent said last.
    pub wrong: HashMap<String, (String, Way)>,
    pub last: HashMap<String, String>,
    /// The last one that failed may have met with what the next one would too.
    pub failing: bool,
    /// Those that their user only asked something, though it isn't their turn yet.
    pub only_asked: HashSet<String>,
    /// What each session had used in all when that was last looked at.
    pub counted: HashMap<String, u64>,
    /// Those that stopped because the credits are used up.
    pub spent: HashSet<String>,
    /// What to say to sessions that are just closing.
    pub later: Vec<(String, String)>,
    /// The environment of whoever had the agents run.
    pub env: Env,
    /// Something is different since the clients heard of it.
    pub news: bool,
    /// None of them may start, as long as they stay as they are.
    pub at_rest: bool,
}

/// Whether it goes on by itself once its user has answered.
pub(super) fn asks(why: Option<&Why>) -> bool {
    why.is_some_and(|w| matches!(w.kind, WhyKind::Question | WhyKind::Permission))
}

/// Puts a file aside, under a name that is free and says why.
pub(super) fn move_to_free(at: &Path, why: &str) -> io::Result<PathBuf> {
    let mut to = at.with_extension(format!("json.{why}"));
    let mut n = 1;
    while to.exists() {
        n += 1;
        to = at.with_extension(format!("json.{why}-{n}"));
    }
    fs::rename(at, &to)?;
    Ok(to)
}

/// The session that one stands under, or empty.
pub(super) fn parent_of(home: &Path, id: &str) -> String {
    match load_about(home, id).parent.as_str() {
        "-" => String::new(),
        "" => load_session(home, id).map_or_else(String::new, |s| s.origin.from),
        p => p.to_owned(),
    }
}

impl Keeper {
    pub fn load(home: &Path, env: Env) -> Self {
        let at = home.join("intents.json");
        let (mut broken, mut waits) = (None, false);
        let mut earlier = old::path(home).exists();
        let read = match fs::read(&at) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| Wrong::Damaged(e.to_string())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => old::taken_over(home),
            Err(e) => Err(Wrong::Damaged(e.to_string())),
        };
        let mut kept = read.unwrap_or_else(|why| {
            let why = match why {
                Wrong::Damaged(why) => why,
                Wrong::Now(e) => {
                    waits = true;
                    broken = Some(format!(
                        "The todo items of an earlier version can't be taken over: {e}. They are all still in {}. It is tried again when the server starts.",
                        old::path(home).display()
                    ));
                    return Kept::default();
                }
            };
            let was = if at.exists() { at.clone() } else { old::path(home) };
            let now = move_to_free(&was, "damaged").unwrap_or(was);
            broken = Some(format!(
                "The intents can't be read: {why}. Their file is kept as {}. The sessions are all there. The next new intent begins a new file.",
                now.display()
            ));
            Kept::default()
        });
        if earlier && broken.is_none() && at.exists() {
            // An earlier version was used in between. What can't be read now is tried again when the
            // server starts, and nothing here waits for it.
            match old::taken_over(home) {
                Ok(more) => {
                    let new = more.all.intents.into_iter();
                    let new: Vec<_> = new.filter(|i| kept.all.get(&i.id).is_none()).collect();
                    kept.all.intents.extend(new);
                }
                Err(_) => earlier = false,
            }
        }
        kept.all.at_once = kept.all.at_once.max(1);
        let killed = !std::mem::take(&mut kept.ended);
        for i in kept.all.intents.iter_mut().filter(|i| i.at_work()) {
            // Its session ended with the server. It is taken up again in its turn.
            (i.stage, i.why) = (Stage::Open, None);
            if !killed {
                continue;
            }
            let times = kept.killed.entry(i.id.clone()).or_default();
            *times += 1;
            if *times >= MOST_KILLED {
                kept.killed.remove(&i.id);
                i.stage = Stage::NeedsYou;
                i.why = Some(Why {
                    kind: WhyKind::Failed,
                    text: format!(
                        "The server was killed {MOST_KILLED} times while this was at work. See what it did last before you start it again."
                    ),
                    at: now_ms(),
                    ..Why::default()
                });
            }
        }
        let mut k = Self {
            home: home.to_owned(),
            at,
            kept,
            broken,
            waits,
            earlier: false,
            said: HashMap::new(),
            nudged: HashSet::new(),
            only_asked: HashSet::new(),
            counted: HashMap::new(),
            spent: HashSet::new(),
            wrong: HashMap::new(),
            last: HashMap::new(),
            failing: false,
            later: Vec::new(),
            env,
            news: false,
            at_rest: false,
        };
        k.refresh();
        if earlier && k.broken.is_none() {
            k.earlier = true;
            let _ = k.save();
        }
        k
    }

    pub fn all(&self) -> &Intents {
        &self.kept.all
    }

    /// Why there are none, though there were some.
    pub fn broken(&self) -> Option<&str> {
        self.broken.as_deref()
    }

    /// Changes them, and writes that down.
    ///
    /// # Errors
    /// Says why it can't be.
    pub fn change<T>(
        &mut self,
        c: impl FnOnce(&mut Intents) -> Result<T, String>,
    ) -> Result<T, String> {
        if let Some(why) = self.broken.as_ref().filter(|_| self.waits) {
            return Err(why.clone());
        }
        let done = c(&mut self.kept.all)?;
        self.broken = None;
        self.save()?;
        Ok(done)
    }

    /// A session used so much in all by now. Gives what they used since their user had them run.
    pub fn count(&mut self, id: &str, all: u64) -> u64 {
        let before = self.counted.insert(id.to_owned(), all).unwrap_or(all);
        self.kept.used += all.saturating_sub(before);
        self.kept.used
    }

    /// Their user has them run, with as many credits again.
    pub fn count_anew(&mut self) {
        self.kept.used = 0;
    }

    pub fn set(&mut self, id: &str, stage: Stage, why: Option<Why>) {
        if stage != Stage::Working && !asks(why.as_ref()) {
            self.kept.killed.remove(id);
        }
        // What can't be written is in memory still, and is tried again with the next change.
        let _ = self.change(|t| {
            if let Some(i) = t.get_mut(id) {
                (i.stage, i.why) = (stage, why);
            }
            Ok(())
        });
    }

    /// The server ends as it should, so nothing that is at work can be why.
    pub fn ends(&mut self) {
        if self.all().intents.iter().any(Intent::at_work) {
            self.kept.ended = true;
            self.kept.killed.clear();
            let _ = self.save();
        }
    }

    fn save(&mut self) -> Result<(), String> {
        if self.waits {
            return Ok(());
        }
        (self.news, self.at_rest) = (true, false);
        let t = &self.kept.all;
        self.kept.laid.retain(|id, _| t.get(id).is_some());
        let text = serde_json::to_string(&self.kept).map_err(|e| e.to_string())?;
        write_whole(&self.at, &text).map_err(|e| format!("The intents can't be saved: {e}."))?;
        if std::mem::take(&mut self.earlier) {
            old::put_away(&self.home);
        }
        Ok(())
    }

    /// Reads from the sessions where they stand. Some may be gone, and others may stand between.
    pub fn refresh(&mut self) {
        let home = &self.home;
        let old = std::mem::take(&mut self.kept.all.intents);
        let above: HashMap<_, _> = { old.iter() }
            .map(|i| (i.id.clone(), i.parent.clone()))
            .collect();
        let mut all: Vec<Intent> = Vec::with_capacity(old.len());
        for mut i in old.into_iter().filter(|i| !i.plain) {
            let Some(s) = load_session(home, &i.id) else {
                continue;
            };
            i.title = s.title;
            i.archived = load_about(home, &i.id).standing == Standing::Archived;
            i.parent = parent_of(home, &i.id);
            all.push(i);
        }
        let known: HashSet<String> = all.iter().map(|i| i.id.clone()).collect();
        let gone = |id: &str| !known.contains(id) && load_session(home, id).is_none();
        for i in &mut all {
            let was = i.parent.clone();
            // What stood under one that was deleted stands where that stood.
            while let Some(up) = above.get(&i.parent).filter(|_| gone(&i.parent)) {
                i.parent.clone_from(up);
            }
            if i.parent != was {
                let _ = put_under(home, &i.id, &i.parent);
            }
        }
        self.kept.all.intents = all;
        self.climb();
        (self.news, self.at_rest) = (true, false);
    }

    /// Adds the sessions without an intent that others stand under.
    fn climb(&mut self) {
        let all = &mut self.kept.all.intents;
        let mut known: HashSet<String> = all.iter().map(|i| i.id.clone()).collect();
        let mut at = 0;
        while let Some(i) = all.get_mut(at) {
            at += 1;
            if i.parent.is_empty() || known.contains(&i.parent) {
                continue;
            }
            let parent = i.parent.clone();
            match plain(&self.home, &parent) {
                Some(p) => {
                    known.insert(parent);
                    all.push(p);
                }
                None => i.parent.clear(),
            }
        }
    }

    /// Has an ordinary session be there for others to stand under it.
    pub fn hold(&mut self, id: &str) {
        if self.all().get(id).is_none()
            && let Some(p) = plain(&self.home, id)
        {
            self.kept.all.intents.push(p);
            self.climb();
        }
    }

    /// What the agent of a session laid out last.
    pub fn lot(&self, by: &str) -> Option<&Lot> {
        self.kept.laid.get(by).map(|l| &l.lot)
    }

    /// The agent of a session laid this out. It knows how all under it is now.
    pub fn laid(&mut self, by: &str, lot: Lot) {
        let told = stamp(self.all().words_under(by).as_bytes());
        self.kept.laid.insert(by.to_owned(), Layer { lot, told });
        let _ = self.save();
    }

    /// Whether what stands under a session is different from what its agent knows, if that laid
    /// something out. From now on it knows.
    pub fn is_news_to(&mut self, by: &str) -> bool {
        if !self.kept.laid.contains_key(by) {
            return false;
        }
        let now = stamp(self.all().words_under(by).as_bytes());
        let Some(l) = self.kept.laid.get_mut(by) else {
            return false;
        };
        let new = std::mem::replace(&mut l.told, now) != now;
        if new {
            let _ = self.save();
        }
        new
    }

    /// A session goes on as another one since a rewind.
    pub fn goes_on_as(&mut self, was: &str, now: &str) {
        for i in &mut self.kept.all.intents {
            if i.id == was {
                now.clone_into(&mut i.id);
            }
        }
        if let Some(l) = self.kept.laid.remove(was) {
            self.kept.laid.insert(now.to_owned(), l);
        }
        for l in self.kept.laid.values_mut() {
            l.lot.goes_on_as(was, now);
        }
        let _ = self.save();
    }
}

fn plain(home: &Path, id: &str) -> Option<Intent> {
    let s = load_session(home, id)?;
    Some(Intent {
        title: s.title,
        plain: true,
        archived: load_about(home, id).standing == Standing::Archived,
        parent: parent_of(home, id),
        id: id.to_owned(),
        ..Intent::default()
    })
}

#[cfg(test)]
mod tests {
    use cheaphand_core::write_session;
    use cheaphand_protocol::NewIntent;

    use super::*;

    #[test]
    fn what_stood_under_a_deleted_one_stands_where_that_stood() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path();
        let mut k = Keeper::load(home, Env::default());
        let mut above = String::new();
        let mut ids = Vec::new();
        for title in ["Shop", "Pay", "Look at two", "Ask the bank"] {
            let id = write_session(home, title, Path::new("/w"), "").unwrap();
            put_under(home, &id, &above).unwrap();
            let new = NewIntent {
                title: title.into(),
                parent: above,
                ..NewIntent::default()
            };
            k.change(|t| t.add(&id, new, 1)).unwrap();
            above = id.clone();
            ids.push(id);
        }
        let parent = |k: &Keeper| k.all().get(&ids[3]).unwrap().parent.clone();
        for id in &ids[1..3] {
            fs::remove_dir_all(home.join("sessions").join(id)).unwrap();
        }
        k.refresh();
        assert_eq!(parent(&k), ids[0]);
        // Also from the next start on.
        k.refresh();
        assert_eq!(parent(&k), ids[0]);
        assert_eq!(parent(&Keeper::load(home, Env::default())), ids[0]);
        fs::remove_dir_all(home.join("sessions").join(&ids[0])).unwrap();
        k.refresh();
        assert_eq!(parent(&k), "");
    }

    #[test]
    fn one_that_the_server_is_killed_with_again_and_again_waits_for_its_user() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path();
        let id = write_session(home, "Job", Path::new("/w"), "").unwrap();
        let load = || Keeper::load(home, Env::default());
        let stage = |k: &Keeper| k.all().get(&id).unwrap().stage;
        let new = NewIntent {
            title: "Job".into(),
            text: "It works".into(),
            ..NewIntent::default()
        };
        load().change(|t| t.add(&id, new, 1)).unwrap();
        let begin = |k: &mut Keeper| k.set(&id, Stage::Working, None);

        // Nobody minds how often a server ends as it should.
        for _ in 0..4 {
            let mut k = load();
            assert_eq!(stage(&k), Stage::Open);
            begin(&mut k);
            k.ends();
        }
        for _ in 0..2 {
            let mut k = load();
            assert_eq!(stage(&k), Stage::Open);
            begin(&mut k);
        }
        // What it asks is no way on: it would ask the same again.
        let ask = Why {
            kind: WhyKind::Permission,
            ..Why::default()
        };
        load().set(&id, Stage::NeedsYou, Some(ask));
        let k = load();
        let i = k.all().get(&id).unwrap();
        let why = i.why.as_ref().unwrap();
        assert_eq!((i.stage, why.kind), (Stage::NeedsYou, WhyKind::Failed));
        assert!(why.text.contains("killed 3 times"), "{}", why.text);
    }
}
