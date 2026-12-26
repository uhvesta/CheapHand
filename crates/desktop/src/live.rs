//! The servers of this computer and of others, and the files beside them.

use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use cheaphand_client::{Fleet, Hush, News, Place, Said, ShowIt, Stop, Told, ssh_names};
use cheaphand_protocol::{Haul, Take};
use cheaphand_text::is_image;
use cheaphand_view::{EPOCH, Notice};
use serde_json::Value;
use tca::{BoxFuture, Sender};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::carry::Carrying;
use crate::desk::Action;
use crate::drafts::Drafts;
use crate::world::{Desktop, Link, Server};

/// Reaches the server of a place and those of other machines, starts them where none run, and joins
/// them again when they are lost.
pub struct LiveServer {
    place: Place,
    user_home: PathBuf,
    fleet: Fleet,
    told: Mutex<Option<UnboundedReceiver<Told>>>,
    /// Stops the session that is on its way to another machine.
    stop: Mutex<Stop>,
}

impl LiveServer {
    /// `home` is cheaphand's folder here, and `program` its program, which other machines may lack.
    pub fn new(
        place: Place,
        home: &Path,
        program: PathBuf,
        user_home: &str,
        log: Option<File>,
        runtime: &Handle,
    ) -> Self {
        let (fleet, told) = Fleet::new(home.to_owned(), program, None, log, runtime.clone());
        Self {
            place,
            user_home: user_home.into(),
            fleet,
            told: Mutex::new(Some(told)),
            stop: Mutex::default(),
        }
    }

    /// Leaves the servers once everything that was asked for is said.
    pub fn end(&self) -> impl Future<Output = ()> + Send + use<> {
        let fleet = self.fleet.clone();
        async move { fleet.end().await }
    }
}

impl Server for LiveServer {
    fn link(&self, tell: Sender<Action>) -> BoxFuture<()> {
        let told = self.told.lock().ok().and_then(|mut t| t.take());
        let (fleet, place) = (self.fleet.clone(), self.place.clone());
        let home = self.user_home.clone();
        Box::pin(async move {
            let Some(mut told) = told else { return };
            fleet.join("", place, None, false);
            tell.send(Action::Places {
                last: fleet.last(),
                names: ssh_names(&home),
            });
            while let Some(Told { machine, news }) = told.recv().await {
                if matches!(news, News::Happened(..)) {
                    tell.ready().await;
                }
                if !machine.is_empty() {
                    tell.send(Action::Far(machine, news));
                    continue;
                }
                let l = match news {
                    News::Up(_) => {
                        tell.send(Action::Link(Link::Cut(None)));
                        Link::Up
                    }
                    News::Happened(session, h) => Link::Happened(session, h),
                    News::Says(what) => Link::Says(what),
                    News::Cut(why, _) => Link::Cut(why),
                    News::Lost => Link::Lost,
                    News::Away(why) | News::Stuck(_, why) => Link::Unreachable(why),
                    News::Known(_) | News::Joining | News::Doing(_) | News::Asks(_) => continue,
                };
                tell.send(Action::Link(l));
            }
        })
    }

    fn call(&self, machine: &str, method: &str, params: Value) -> BoxFuture<Result<Value, String>> {
        let answer = self.fleet.call(machine, method, params);
        Box::pin(async move { answer.await.map_err(|e| e.message) })
    }

    fn machines(&self, all: &[String], new: Option<&str>) {
        for name in self.fleet.names() {
            if !name.is_empty() && !all.contains(&name) {
                self.fleet.part(&name, true);
            }
        }
        for name in all {
            if let Ok(h) = name.parse()
                && !self.fleet.has(name)
            {
                let asks = new == Some(name.as_str());
                self.fleet.join(name, Place::Host(h), None, asks);
            }
        }
    }

    fn reach(&self, machine: &str, mend: bool) {
        if mend {
            self.fleet.mend(machine);
        } else {
            self.fleet.again(machine);
        }
    }

    fn answer(&self, id: u64, says: Option<Hush>) {
        self.fleet.answer(id, says);
    }

    fn weigh(&self, from: &str, to: &str, take: Take) -> BoxFuture<Result<Haul, String>> {
        let (f, from, to) = (self.fleet.clone(), from.to_owned(), to.to_owned());
        Box::pin(async move { f.weigh(&from, &to, take).await.map_err(|e| e.message) })
    }

    fn carry(&self, talk: u64, h: Haul, tell: Sender<Action>) -> BoxFuture<()> {
        let (f, stop) = (self.fleet.clone(), Stop::default());
        if let Ok(mut s) = self.stop.lock() {
            *s = stop.clone();
        }
        Box::pin(async move {
            let legs = tell.clone();
            let leg = move |l| {
                legs.send(Action::Carry(Carrying::Leg(talk, l)));
            };
            let r = f.carry(h.clone(), stop, leg).await;
            tell.send(Action::Carry(Carrying::Done(talk, Box::new(h), r)));
        })
    }

    fn stop_carry(&self) {
        if let Ok(s) = self.stop.lock() {
            s.press();
        }
    }
}

/// What the window's own thread has to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Chore {
    Copy(String),
    Notify(u64, Notice),
    /// Another window wants to have this session shown.
    Show(ShowIt),
}

pub struct LiveDesktop {
    home: PathBuf,
    from: Instant,
    chores: UnboundedSender<Chore>,
    /// The drafts as this window wrote or found them last.
    kept: Mutex<Drafts>,
}

impl LiveDesktop {
    pub fn new(home: &Path, chores: UnboundedSender<Chore>) -> Self {
        Self {
            home: home.to_owned(),
            from: Instant::now(),
            chores,
            kept: Mutex::default(),
        }
    }
}

impl Desktop for LiveDesktop {
    fn now(&self) -> u64 {
        EPOCH + self.from.elapsed().as_millis() as u64
    }

    fn copy(&self, text: String) {
        let _ = self.chores.send(Chore::Copy(text));
    }

    fn open_app(&self, link: &str) -> Result<(), String> {
        cheaphand_client::open_app(link)
    }

    fn notify(&self, talk: u64, notice: Notice) {
        let _ = self.chores.send(Chore::Notify(talk, notice));
    }

    fn said(&self, cwd: &str) -> Vec<String> {
        Said::open(&self.home, cwd).1
    }

    fn drafts(&self) -> Drafts {
        let d = Drafts::load(&self.home);
        if let Ok(mut kept) = self.kept.lock() {
            d.clone_into(&mut kept);
        }
        d
    }

    fn keep(&self, drafts: &Drafts) {
        let Ok(mut kept) = self.kept.lock() else {
            return;
        };
        match drafts.save_after(&kept, &self.home) {
            Ok(()) => drafts.clone_into(&mut kept),
            Err(e) => eprintln!("cheaphand-desktop: What isn't sent yet can't be kept: {e}"),
        }
    }

    fn picture(&self, data: &[u8], kind: &str) -> io::Result<PathBuf> {
        let ms = SystemTime::now().duration_since(UNIX_EPOCH);
        let name = ms.unwrap_or_default().as_millis();
        let to = std::env::temp_dir().join(format!("cheaphand-{name}.{kind}"));
        let mut new = File::options();
        new.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut new, 0o600);
        new.open(&to)?.write_all(data)?;
        if is_image(&to.to_string_lossy()) {
            return Ok(to);
        }
        // Models take a few kinds only, and some programs on a Mac copy another one.
        let png = to.with_extension("png");
        let made = Command::new("sips")
            .args(["-s", "format", "png"])
            .arg(&to)
            .arg("--out")
            .arg(&png)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = fs::remove_file(&to);
        if made.is_ok_and(|s| s.success()) {
            Ok(png)
        } else {
            Err(io::Error::other(format!(
                "pictures of the kind {kind} can't be sent"
            )))
        }
    }

    fn say(&self, cwd: &str, text: &str) {
        // A history that can't be written is no reason to stop.
        let _ = Said::open(&self.home, cwd).0.add(text);
    }
}
