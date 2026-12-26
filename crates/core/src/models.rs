//! The models that an account has. All sessions share one list, which is kept on disk too, so that it
//! is there at once. It is asked for anew behind that, by a runtime of its own that is there for only
//! as long as that takes: one that is at work goes by the first answer it got for as long as it runs,
//! and a session that rests is left alone.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::config::write_whole;
use crate::json::Json;
use crate::runtime::{Runtime, plain};
use crate::runtimes::{Needs, gh_changed};
use crate::signin::account_of;

/// How old the list gets before it is asked for anew without anybody looking at it.
const OLD: u64 = 60 * 60;
/// One that is no older than this is as good as new to whoever opens it.
const NEW: u64 = 60;
/// Nor is it asked for more often than this then, where it can't be had.
const AGAIN: u64 = 10 * 60;
/// How long it may take to ask for it.
const LONGEST: Duration = Duration::from_secs(60);
/// The lists of so many accounts are kept.
const MOST: usize = 4;

/// What says which account a runtime works for, and where it asks.
const SAYS_WHO: [&str; 11] = [
    "COPILOT_GITHUB_TOKEN",
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "COPILOT_GH_HOST",
    "GH_HOST",
    "COPILOT_API_URL",
    "COPILOT_DEBUG_GITHUB_API_URL",
    "COPILOT_HOME",
    "GH_CONFIG_DIR",
    "XDG_CONFIG_HOME",
    "HOME",
];

/// A list as the runtime gave it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Known {
    /// Which account's it is: a number for what a session has to sign in with, and what it is called.
    key: String,
    #[serde(default)]
    who: String,
    /// When it was asked for, in seconds since 1970.
    at: u64,
    list: Box<RawValue>,
}

impl Known {
    /// The runtime's answer to `models.list`.
    pub fn answer(&self) -> Value {
        serde_json::from_str(self.list.get()).unwrap_or_default()
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Kept {
    lists: Vec<Known>,
}

/// One account's, with what goes on about it.
#[derive(Default)]
struct One {
    known: Option<Known>,
    /// It was looked for on disk.
    read: bool,
    /// It was had since this program started, and when it was last asked for.
    had: bool,
    tried: u64,
    /// How often it was asked for and answered, and why there was no list the last time.
    answers: u64,
    failed: Option<String>,
    /// Whoever asks holds it, and the others wait for that answer.
    asks: Arc<tokio::sync::Mutex<()>>,
}

/// The lists of all accounts. Copies are the same ones.
#[derive(Clone, Default)]
pub(crate) struct Models(Arc<Mutex<HashMap<String, One>>>);

fn file(home: &Path) -> PathBuf {
    home.join("cache/models.json")
}

fn read(home: &Path) -> Kept {
    let text = std::fs::read_to_string(file(home)).ok();
    let kept = text.and_then(|t| serde_json::from_str(&t).ok());
    kept.unwrap_or_default()
}

/// The answer that was kept last, whoever's it is.
pub(crate) fn last_answer(home: &Path) -> Option<Value> {
    read(home).lists.first().map(Known::answer)
}

fn write(home: &Path, key: &str, known: Option<&Known>) {
    let mut kept = read(home);
    kept.lists.retain(|k| k.key != *key);
    kept.lists.splice(..0, known.cloned());
    kept.lists.truncate(MOST);
    // Without it they are asked for again.
    let _ = std::fs::create_dir_all(home.join("cache"));
    let text = serde_json::to_string(&kept).unwrap_or_default();
    let _ = write_whole(&file(home), &text);
}

/// A number for what the runtime of such a session signs in with. Nothing of that can be had from it.
fn key_of(n: &Needs) -> String {
    let mut all = String::new();
    for name in SAYS_WHO {
        all += n.env.get(name).map_or("", String::as_str);
        all.push('\n');
    }
    all += &format!("{} {:?}", n.signs_in, gh_changed(&n.env, n.signs_in));
    let first = 0xcbf2_9ce4_8422_2325_u64;
    let one = |h: u64, b: u8| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    format!("{:016x}", all.bytes().fold(first, one))
}

impl Models {
    fn with<T>(&self, n: &Needs, act: impl FnOnce(&str, &mut One) -> T) -> T {
        let key = key_of(n);
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let one = all.entry(key.clone()).or_default();
        if !std::mem::replace(&mut one.read, true) {
            one.known = read(&n.home).lists.into_iter().find(|k| k.key == key);
        }
        act(&key, one)
    }

    /// What is known by now.
    pub fn known(&self, n: &Needs) -> Option<Known> {
        self.with(n, |_, one| one.known.clone())
    }

    /// Whether somebody who opens the list should have it asked for anew.
    pub fn may_have_changed(&self, n: &Needs) -> bool {
        self.with(n, |_, one| one.is_older(NEW))
    }

    /// Whether it is time to ask for it, though nobody looks at it: it is old, or it is from before
    /// this program started. Who hears so has to do it, since nobody else will.
    pub fn is_due(&self, n: &Needs) -> bool {
        let now = seconds();
        self.with(n, |_, one| {
            let due = now.abs_diff(one.tried) >= AGAIN && (!one.had || one.is_older(OLD));
            if due {
                one.tried = now;
            }
            due
        })
    }

    /// The runtime of such a session works for this account, or for nobody. The list of another one
    /// goes.
    pub fn is_of(&self, n: &Needs, who: &str) {
        self.with(n, |key, one| {
            let Some(known) = &mut one.known else { return };
            if known.who.is_empty() && !who.is_empty() {
                who.clone_into(&mut known.who);
            } else if known.who != who {
                (one.known, one.had, one.tried) = (None, false, 0);
                write(&n.home, key, None);
            }
        });
    }

    /// Asks for the list. Whoever wants it meanwhile gets the same answer. One that can't be had
    /// again leaves the one that is known.
    ///
    /// # Errors
    /// Says why it can't be had.
    pub async fn ask(&self, n: &Needs) -> Result<Known, String> {
        let (asks, had) = self.with(n, |_, one| (one.asks.clone(), one.answers));
        let _asks = asks.lock().await;
        let came = self.with(n, |_, one| {
            (one.answers > had).then(|| match (&one.failed, &one.known) {
                (None, Some(k)) => Ok(k.clone()),
                (why, _) => Err(why.clone().unwrap_or_default()),
            })
        });
        if let Some(answer) = came {
            return answer;
        }
        let at = seconds();
        self.with(n, |_, one| one.tried = at);
        let got = timeout(LONGEST, fetch(n))
            .await
            .unwrap_or_else(|_| Err("GitHub doesn't answer".to_owned()));
        self.with(n, |key, one| {
            one.answers += 1;
            one.failed = got.as_ref().err().cloned();
            let (who, list) = got?;
            let known = Known {
                key: key.to_owned(),
                who,
                at,
                list,
            };
            one.had = true;
            one.known = Some(known.clone());
            write(&n.home, key, Some(&known));
            Ok(known)
        })
    }
}

impl One {
    fn is_older(&self, than: u64) -> bool {
        let at = self.known.as_ref().map(|k| k.at);
        at.is_none_or(|at| seconds().abs_diff(at) > than)
    }
}

fn seconds() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs())
}

/// Has a runtime that knows nothing yet ask for the list, and says whose it is.
async fn fetch(n: &Needs) -> Result<(String, Box<RawValue>), String> {
    let r = Runtime::start(&n.program, &n.env, None, n.signs_in)
        .await
        .map_err(|e| e.to_string())?;
    let list = r.client.call("models.list", Some(json!({}))).await;
    let who = r.client.call("auth.getStatus", Some(json!({}))).await;
    tokio::spawn(r.stop());
    let list = list.map_err(|e| plain(&e))?;
    if !list.at("models").is_array() {
        return Err("The runtime gave no list".to_owned());
    }
    let list = RawValue::from_string(list.to_string()).map_err(|e| e.to_string())?;
    let who = who.as_ref().map(account_of).unwrap_or_default();
    Ok((who, list))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Env;

    fn needs(home: &Path, token: &str) -> Needs {
        let env = [("GITHUB_TOKEN".to_owned(), token.to_owned())];
        Needs {
            program: PathBuf::from("/none"),
            home: home.to_owned(),
            env: Env::from(env),
            signs_in: true,
            whole: false,
        }
    }

    fn keep(n: &Needs, who: &str, at: u64) {
        let list = r#"{"models": [{"id": "wee", "modelPickerCategory": "lightweight"}]}"#;
        let known = Known {
            key: key_of(n),
            who: who.to_owned(),
            at,
            list: RawValue::from_string(list.to_owned()).unwrap(),
        };
        write(&n.home, &known.key, Some(&known));
    }

    #[test]
    fn a_list_belongs_to_an_account() {
        let dir = tempfile::tempdir().unwrap();
        let (ann, bob) = (needs(dir.path(), "ann"), needs(dir.path(), "bob"));
        keep(&ann, "ann@here", seconds());
        keep(&bob, "bob@here", seconds());
        let text = std::fs::read_to_string(file(dir.path())).unwrap();
        assert!(!text.contains("\"ann\""), "a token is nobody's business");
        let all = Models::default();
        all.is_of(&ann, "ann@here");
        assert!(all.known(&ann).is_some() && all.known(&bob).is_some());
        // Somebody else signed in, and here nobody is.
        all.is_of(&ann, "eve@here");
        all.is_of(&bob, "");
        assert!(all.known(&ann).is_none() && all.known(&bob).is_none());
        assert!(read(dir.path()).lists.is_empty());
    }

    #[test]
    fn it_is_asked_for_once_when_it_is_time() {
        let dir = tempfile::tempdir().unwrap();
        let n = needs(dir.path(), "ann");
        keep(&n, "ann@here", seconds());
        assert!(crate::profile::load_sizes(dir.path())["wee"]);
        let all = Models::default();
        assert!(!all.may_have_changed(&n));
        // It is from before this program started, and one session is enough to ask.
        assert!(all.is_due(&n) && !all.is_due(&n));
        all.with(&n, |_, one| (one.had, one.tried) = (true, 0));
        assert!(!all.is_due(&n));
        all.with(&n, |_, one| one.known.as_mut().unwrap().at -= NEW + 1);
        assert!(all.may_have_changed(&n) && !all.is_due(&n));
        all.with(&n, |_, one| one.known.as_mut().unwrap().at -= OLD);
        assert!(all.is_due(&n));
    }

    #[tokio::test]
    async fn what_is_known_stays_where_it_cant_be_had_again() {
        let dir = tempfile::tempdir().unwrap();
        let n = needs(dir.path(), "ann");
        keep(&n, "ann@here", 1);
        let all = Models::default();
        assert!(all.ask(&n).await.is_err());
        assert!(all.known(&n).is_some());
        assert!(!all.is_due(&n), "not again right away");
    }
}
