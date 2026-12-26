//! Keeps the intents in one file, with what only the server needs to know of them. The title of each,
//! where it stands and whether it is put away are the session's, and are read from there.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::{fs, io};

use cheaphand_core::{Env, load_about, load_session, stamp, write_whole};
use cheaphand_protocol::{Intent, Intents, Lot, Stage, Standing, Way, Why, WhyKind};
use serde::{Deserialize, Serialize};

use super::old::{self, Wrong};

/// What there is in the file.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Kept {
    pub all: Intents,
    /// The sessions whose agents laid something out: what that was last, and what they know of it.
    pub laid: BTreeMap<String, Layer>,
}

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

/// Whether its agent is at something, be it that it waits for an answer.
pub(super) fn at_work(i: &Intent) -> bool {
    i.stage == Stage::Working || i.stage == Stage::NeedsYou && asks(i.why.as_ref())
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
        for i in kept.all.intents.iter_mut().filter(|i| at_work(i)) {
            // Its session ended with the server. It is taken up again in its turn.
            (i.stage, i.why) = (Stage::Open, None);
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

    pub fn set(&mut self, id: &str, stage: Stage, why: Option<Why>) {
        // What can't be written is in memory still, and is tried again with the next change.
        let _ = self.change(|t| {
            if let Some(i) = t.get_mut(id) {
                (i.stage, i.why) = (stage, why);
            }
            Ok(())
        });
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
