//! What `ssh` wants to know when there is no terminal: whether a machine that is new is the right
//! one, a passphrase, a password. It starts a program with the question and takes what that prints
//! for the answer. That program is `cheaphand` itself, which passes the question on to the window
//! that began it, over a socket that only this user can use.
//!
//! Only a person answers. What they say goes to `ssh` and is kept nowhere.

use std::fmt;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::process::Command;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

/// Where the program that `ssh` starts finds the window.
pub const ASKS: &str = "CHEAPHAND_ASKS";

/// The longest question that is passed on.
const LONGEST: usize = 32 << 10;

/// An answer that may be a password: it never shows, not even among what a program says of itself.
#[derive(Clone, PartialEq, Eq)]
pub struct Hush(pub String);

impl fmt::Debug for Hush {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(not shown)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Whether to go on.
    YesOrNo,
    /// Something that nobody else is to read.
    Secret,
    /// Nothing is to be typed, such as when a key wants to be touched.
    Notice,
}

/// A question in the words of `ssh`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub id: u64,
    pub text: String,
    pub kind: Kind,
}

/// What comes of the questions of one machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asking {
    Asks(Question),
    /// Nobody waits for the answer to this one any more.
    Settled(u64),
}

type Waits = Arc<Mutex<Vec<(u64, oneshot::Sender<Option<Hush>>)>>>;

fn whole(w: &Waits) -> MutexGuard<'_, Vec<(u64, oneshot::Sender<Option<Hush>>)>> {
    w.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Takes the questions of `ssh` for as long as it lives.
#[derive(Debug)]
pub(crate) struct Asker {
    program: PathBuf,
    dir: PathBuf,
    waits: Waits,
    listens: JoinHandle<()>,
}

/// Questions of all machines are told apart by their numbers.
static LAST: AtomicU64 = AtomicU64::new(0);

impl Drop for Asker {
    fn drop(&mut self) {
        self.listens.abort();
        // Whoever still asks hears that there is no answer.
        whole(&self.waits).clear();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Asker {
    pub fn new(program: &Path, tell: impl Fn(Asking) + Send + Sync + 'static) -> io::Result<Self> {
        let id = uuid::Uuid::new_v4().simple().to_string();
        // The path of a socket has to be short, and $TMPDIR may be long.
        let temp = std::env::temp_dir();
        let temp = if temp.as_os_str().len() > 70 {
            Path::new("/tmp")
        } else {
            &temp
        };
        let dir = temp.join(format!("cheaphand-{}", &id[..12]));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let listener = UnixListener::bind(dir.join("s"))?;
        let waits = Waits::default();
        let tell = Arc::new(tell);
        let all = waits.clone();
        let listens = tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                tokio::spawn(one(s, all.clone(), tell.clone()));
            }
        });
        Ok(Self {
            program: program.to_owned(),
            dir,
            waits,
            listens,
        })
    }

    /// Has `ssh` ask here.
    pub fn attend(&self, c: &mut Command) {
        c.env(ASKS, self.dir.join("s"))
            .env("SSH_ASKPASS", &self.program)
            .env("SSH_ASKPASS_REQUIRE", "force");
        // An older one only asks this way where there is a display.
        if std::env::var_os("DISPLAY").is_none() {
            c.env("DISPLAY", "none:0");
        }
    }

    /// Gives the answer, or that there is none. `false` if this isn't one of its questions.
    pub fn answer(&self, id: u64, says: Option<Hush>) -> bool {
        let mut all = whole(&self.waits);
        let Some(at) = all.iter().position(|w| w.0 == id) else {
            return false;
        };
        let _ = all.swap_remove(at).1.send(says);
        true
    }

    /// Whether somebody is being asked.
    pub fn waits(&self) -> bool {
        !whole(&self.waits).is_empty()
    }
}

/// Passes on the question of one program that `ssh` started.
async fn one(s: UnixStream, waits: Waits, tell: Arc<impl Fn(Asking) + Send + Sync>) {
    let (from, mut to) = s.into_split();
    let mut lines = tokio::io::BufReader::new(from.take(LONGEST as u64)).lines();
    let Ok(Some(line)) = lines.next_line().await else {
        return;
    };
    let v: Value = serde_json::from_str(&line).unwrap_or_default();
    let text = v["text"].as_str().unwrap_or_default();
    // What it shows comes from the other machine in part.
    let text: String = text
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    let text = text.trim().to_owned();
    let kind = match v["hint"].as_str().unwrap_or_default() {
        "none" => Kind::Notice,
        "confirm" => Kind::YesOrNo,
        _ if text.contains("(yes/no") => Kind::YesOrNo,
        _ => Kind::Secret,
    };
    let id = LAST.fetch_add(1, Ordering::Relaxed) + 1;
    let (back, answer) = oneshot::channel();
    whole(&waits).push((id, back));
    tell(Asking::Asks(Question { id, text, kind }));
    // `ssh` may give up, or have what it needs, before anyone answers.
    let says = tokio::select! {
        a = answer => a.ok().flatten(),
        _ = lines.next_line() => None,
    };
    whole(&waits).retain(|w| w.0 != id);
    tell(Asking::Settled(id));
    if let Some(Hush(says)) = says {
        let _ = to.write_all(format!("{}\n", json!(says)).as_bytes()).await;
    }
}

/// The part of the program that `ssh` starts: passes `text` on to the window behind `socket`, and
/// gives its answer.
pub fn pass_on(socket: &Path, text: &str) -> Option<Hush> {
    let mut s = std::os::unix::net::UnixStream::connect(socket).ok()?;
    let hint = std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
    let mut end = text.len().min(LONGEST / 4);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let line = json!({"text": &text[..end], "hint": hint});
    s.write_all(format!("{line}\n").as_bytes()).ok()?;
    let mut answer = String::new();
    BufReader::new(s).read_line(&mut answer).ok()?;
    serde_json::from_str(&answer).ok().map(Hush)
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc;

    use super::*;

    #[tokio::test]
    async fn a_question_goes_to_the_window_and_its_answer_back() {
        let (tell, mut told) = mpsc::unbounded_channel();
        let asker = Asker::new(Path::new("x"), move |a| drop(tell.send(a))).unwrap();
        let ask = |text: &'static str| {
            let at = asker.dir.join("s");
            tokio::task::spawn_blocking(move || pass_on(&at, text))
        };
        let new = "The authenticity of host 'box' can't be established.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";
        let answer = ask(new);
        let Some(Asking::Asks(q)) = told.recv().await else {
            panic!("nothing was asked");
        };
        assert_eq!((q.kind, q.text.lines().count()), (Kind::YesOrNo, 2));
        assert!(asker.waits() && !asker.answer(q.id + 1, None));
        assert!(asker.answer(q.id, Some(Hush("yes".into()))));
        assert_eq!(answer.await.unwrap(), Some(Hush("yes".into())));
        assert_eq!(told.recv().await, Some(Asking::Settled(q.id)));

        let answer = ask("me@box's password:\u{1b}[2J");
        let Some(Asking::Asks(q)) = told.recv().await else {
            panic!("nothing was asked");
        };
        assert_eq!(
            (q.kind, q.text.as_str()),
            (Kind::Secret, "me@box's password:[2J")
        );
        assert!(asker.answer(q.id, None));
        assert_eq!(answer.await.unwrap(), None);
        assert_eq!(format!("{:?}", Hush("x".into())), "(not shown)");
        // Nobody is left to wait once the window is gone.
        let answer = ask("Enter passphrase:");
        while !asker.waits() {
            tokio::task::yield_now().await;
        }
        let dir = asker.dir.clone();
        drop(asker);
        assert_eq!(answer.await.unwrap(), None);
        assert!(!dir.exists());
    }
}
