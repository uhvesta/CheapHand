//! A home, a project and sessions in them.

use std::fmt::Write;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use cheaphand_core::{Agent, Start, start};
use cheaphand_protocol::{Command, Event, Happened};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::time::timeout;

use crate::model::{Model, Script};

/// The Copilot runtime to test with, if one is named.
///
/// # Panics
/// Where what is named isn't there.
pub fn runtime() -> Option<PathBuf> {
    let Some(at) = std::env::var_os("CHEAPHAND_TEST_RUNTIME").map(PathBuf::from) else {
        eprintln!("Not tested: $CHEAPHAND_TEST_RUNTIME isn't set.");
        return None;
    };
    assert!(
        at.is_file(),
        "$CHEAPHAND_TEST_RUNTIME names {}, which isn't there",
        at.display()
    );
    Some(at)
}

const PATIENCE: Duration = Duration::from_secs(30);

pub struct World {
    dir: TempDir,
    pub model: Model,
    config: Value,
}

impl World {
    /// `None` where there is no runtime to test with.
    ///
    /// # Panics
    /// Where the folders can't be made.
    pub async fn new(script: Script) -> Option<Self> {
        let runtime = runtime()?;
        let model = Model::start(script).await;
        // By the path it really has: macOS keeps such folders behind a link.
        let temp = std::env::temp_dir().canonicalize().expect("a folder");
        let dir = tempfile::tempdir_in(temp).expect("a folder");
        for d in ["home", "work/.git"] {
            fs::create_dir_all(dir.path().join(d)).expect("folders");
        }
        let provider = json!({"type": "openai", "base_url": model.url, "wire_api": "completions", "api_key_env": "SCRIPTED_KEY"});
        let config = json!({"model": "scripted", "runtime": runtime, "provider": provider, "permissions": "all"});
        let w = Self { dir, model, config };
        w.write("home/config.json", &w.config.to_string());
        Some(w)
    }

    /// Changes a setting for the sessions that start from now on. What a session wrote stays.
    pub fn set(&mut self, key: &str, value: Value) {
        if let Ok(now) = serde_json::from_str(&self.read("home/config.json")) {
            self.config = now;
        }
        self.config[key] = value;
        self.write("home/config.json", &self.config.to_string());
    }

    /// `home` and `work` are the folders in it.
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// # Panics
    /// Where the file can't be written.
    pub fn write(&self, name: &str, text: &str) {
        let at = self.path(name);
        fs::create_dir_all(at.parent().expect("a folder")).expect("its folder");
        fs::write(at, text).expect("the file");
    }

    pub fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    /// The environment that sessions get: no account of this machine takes part.
    pub fn env(&self) -> cheaphand_core::Env {
        let at = |n: &str| self.path(n).display().to_string();
        let path = std::env::var("PATH").unwrap_or_default();
        [
            ("HOME", self.dir.path().display().to_string()),
            ("CHEAPHAND_HOME", at("home")),
            ("COPILOT_HOME", at("copilot")),
            ("SCRIPTED_KEY", "none".to_owned()),
            ("PATH", path),
        ]
        .map(|(k, v)| (k.to_owned(), v))
        .into()
    }

    pub fn begin(&self) -> Start {
        Start {
            env: self.env(),
            cwd: self.path("work"),
            ..Start::default()
        }
    }

    /// Opens a session and waits until it is ready.
    pub async fn open(&self) -> Session {
        self.open_with(self.begin()).await
    }

    /// # Panics
    /// Where it can't start.
    pub async fn open_with(&self, s: Start) -> Session {
        let agent = start(s).expect("a session");
        let mut s = Session {
            agent,
            seen: Vec::new(),
            log: self.path("home/logs/runtime.log"),
        };
        s.until(|e| matches!(e, Event::Ready { .. })).await;
        s
    }
}

/// A session and all that happened in it.
pub struct Session {
    pub agent: Agent,
    pub seen: Vec<Happened>,
    /// Where the runtime says what is wrong with it.
    log: PathBuf,
}

impl Session {
    pub fn tell(&self, c: Command) {
        self.agent.command(c);
    }

    pub fn say(&self, text: &str) {
        self.tell(Command::Prompt {
            text: text.to_owned(),
            queue: false,
        });
    }

    /// Waits for an event that fits.
    ///
    /// # Panics
    /// Where none comes for half a minute, or the session ends before.
    pub async fn until(&mut self, fits: impl Fn(&Event) -> bool) -> Happened {
        loop {
            let got = timeout(PATIENCE, self.agent.events.recv()).await;
            let Ok(Some(h)) = got else {
                let log = std::fs::read_to_string(&self.log).unwrap_or_default();
                panic!(
                    "it never came. What did:\n{}The runtime's log:\n{log}",
                    self.told()
                )
            };
            // What was said before comes in one piece.
            let all = match h.event {
                Event::Past { events } => events.into_iter().map(Happened::from).collect(),
                _ => vec![h],
            };
            let first = all.iter().find(|h| fits(&h.event)).cloned();
            self.seen.extend(all);
            if let Some(h) = first {
                return h;
            }
        }
    }

    /// Waits for the end of the session's own turn, and not only of a sub-agent's.
    pub async fn idle(&mut self) {
        while self
            .until(|e| matches!(e, Event::Idle { .. }))
            .await
            .agent
            .is_some()
        {}
    }

    /// Says something and waits for the end of the turn.
    pub async fn turn(&mut self, text: &str) {
        self.say(text);
        self.idle().await;
    }

    /// What happened, for a person to read.
    pub fn told(&self) -> String {
        self.seen.iter().fold(String::new(), |mut s, h| {
            let _ = writeln!(s, "  {}", h.to_json());
            s
        })
    }

    /// Ends it, waits until it has, and gives its id.
    pub async fn close(self) -> String {
        let Agent {
            id,
            commands,
            mut events,
            ..
        } = self.agent;
        drop(commands);
        while timeout(PATIENCE, events.recv())
            .await
            .is_ok_and(|e| e.is_some())
        {}
        id
    }
}
