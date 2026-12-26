//! Carries a session from one machine to another, both of which this front end is connected to. The
//! servers do the work at either end; what is between them, a connection that comes and goes, is
//! dealt with here. Until the first machine has let go of the session, stopping at any point leaves
//! it as it was there; from then on it is carried through, if need be the next time.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use cheaphand_protocol::{Going, GoingFile, Haul, Leg, Parcel, Placed, Room, RpcError, Take};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio::time::sleep;

use crate::far::Host;
use crate::fleet::Fleet;
use crate::known::write;

/// How much is in one message, and how many of these are on their way at once. What else is said on
/// the connection waits behind them, so it isn't much.
const PIECE: u64 = 128 << 10;
const AHEAD: usize = 8;
/// The pause before a machine that is away is asked again.
const PAUSE: Duration = Duration::from_secs(1);
/// How often the first machine hears that the session is still on its way.
const HOLD: Duration = Duration::from_secs(30);
/// How often it is packed anew where something changed meanwhile.
const TRIES: usize = 3;

/// A session that has arrived.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Arrived {
    pub cwd: String,
    /// What there is to know, each in a line.
    pub notes: Vec<String>,
}

/// Stops a session on its way. Copies stop the same one.
#[derive(Debug, Clone, Default)]
pub struct Stop(Arc<(AtomicBool, Notify)>);

impl Stop {
    pub fn press(&self) {
        self.0.0.store(true, Ordering::Relaxed);
        self.0.1.notify_waiters();
    }

    fn is_pressed(&self) -> bool {
        self.0.0.load(Ordering::Relaxed)
    }

    async fn pressed(&self) {
        let told = self.0.1.notified();
        tokio::pin!(told);
        told.as_mut().enable();
        if !self.is_pressed() {
            told.await;
        }
    }
}

/// Why it came to nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotMoved {
    /// Somebody stopped it.
    Stopped,
    /// The text is for the user.
    Failed(String),
}

impl From<RpcError> for NotMoved {
    fn from(e: RpcError) -> Self {
        Self::Failed(e.message)
    }
}

/// One that the first machine is about to let go of, or has.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Open {
    from: String,
    to: String,
    session: String,
    parcel: String,
    /// What the other machine is called where it left.
    name: String,
}

fn kept_at(home: &Path) -> PathBuf {
    home.join("machines").join("moves")
}

/// Files that nobody was asked about, as they weren't there yet.
fn unasked(asked: &[GoingFile], now: &[GoingFile]) -> Option<String> {
    let new = now
        .iter()
        .filter(|n| !asked.iter().any(|a| a.path == n.path));
    let new: Vec<&str> = new.map(|n| n.path.as_str()).collect();
    let more = new.len().saturating_sub(3);
    let rest = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    let few = new[..new.len() - more].join(", ");
    (!new.is_empty()).then(|| format!("New since you were asked, and left there: {few}{rest}."))
}

/// Those that weren't carried through. Each is a file, as several windows may write.
fn open_ones(home: &Path) -> Vec<Open> {
    let all = fs::read_dir(kept_at(home)).into_iter().flatten().flatten();
    let read = |e: fs::DirEntry| serde_json::from_slice(&fs::read(e.path()).ok()?).ok();
    all.filter_map(read).collect()
}

fn file_of(home: &Path, o: &Open) -> PathBuf {
    kept_at(home).join(format!("{}.json", o.parcel))
}

fn read_as<T: DeserializeOwned>(v: Value) -> Result<T, RpcError> {
    serde_json::from_value(v)
        .map_err(|e| RpcError::failed(format!("The server's answer can't be read: {e}.")))
}

/// Says to the user why a machine won't have anything to do with moving, if that is it.
fn wont(machine: &str, e: RpcError) -> RpcError {
    let name = machine.parse::<Host>();
    let name = name.map_or_else(|_| machine.to_owned(), |h| h.name().to_owned());
    match e.code {
        RpcError::OFF if machine.is_empty() => {
            RpcError::failed("Moving sessions is off. /settings move_sessions on turns it on.")
        }
        RpcError::OFF => RpcError::failed(format!(
            "Moving sessions is off on {name}, and it has to be on on both machines. This turns it on there: cheaphand config move_sessions on"
        )),
        RpcError::NO_METHOD if !machine.is_empty() => RpcError::failed(format!(
            "The cheaphand on {name} is older and can't move sessions yet."
        )),
        _ => e,
    }
}

impl Fleet {
    /// Asks the machine `from` what goes with a session, and `to` how that would stand there.
    pub async fn weigh(&self, from: &str, to: &str, take: Take) -> Result<Haul, RpcError> {
        let ask = serde_json::to_value(&take).unwrap_or_default();
        let going = self.call(from, "move.look", ask).await;
        let going: Going = read_as(going.map_err(|e| wont(from, e))?)?;
        let room = self.call(to, "move.room", json!({"going": going})).await;
        let room = room.map_err(|e| wont(to, e))?;
        let room: Room = read_as(room)?;
        if !room.no.is_empty() {
            return Err(RpcError::failed(room.no));
        }
        Ok(Haul {
            from: from.to_owned(),
            to: to.to_owned(),
            take,
            going,
            room,
            halt: false,
        })
    }

    /// Asks a machine until it is there to answer.
    async fn insist(
        &self,
        machine: &str,
        method: &str,
        params: Value,
        tell: &(dyn Fn(Leg) + Send + Sync),
    ) -> Result<Value, RpcError> {
        loop {
            match self.call(machine, method, params.clone()).await {
                Err(e) if e.code == RpcError::GONE => {
                    if !self.has(machine) {
                        return Err(e);
                    }
                    tell(Leg::Away(machine.to_owned()));
                    sleep(PAUSE).await;
                }
                r => return r,
            }
        }
    }

    /// Moves a session. `tell` hears how far it is.
    ///
    /// # Errors
    /// The session is where it was then, as it was.
    pub async fn carry(
        &self,
        mut h: Haul,
        stop: Stop,
        tell: impl Fn(Leg) + Send + Sync,
    ) -> Result<Arrived, NotMoved> {
        let mut left = TRIES;
        let asked = h.going.asks.clone();
        loop {
            left -= 1;
            let way = async {
                self.wait_for_it(&mut h, &tell).await?;
                self.bring(&h, &tell).await
            };
            let r = tokio::select! {
                r = way => r,
                () = stop.pressed() => {
                    self.let_go(&h);
                    return Err(NotMoved::Stopped);
                }
            };
            let (parcel, there) = match r {
                Ok(p) => p,
                Err(e) => {
                    self.let_go(&h);
                    return Err(e.into());
                }
            };
            tell(Leg::Settling);
            let o = Open {
                from: h.from.clone(),
                to: h.to.clone(),
                session: h.take.session.clone(),
                parcel: parcel.id,
                name: if h.to.is_empty() {
                    h.room.host.clone()
                } else {
                    h.to.clone()
                },
            };
            // Without that written down it isn't let go of there.
            let home = self.home();
            let text = serde_json::to_string(&o).unwrap_or_default();
            if let Err(e) = write(&file_of(home, &o), &text) {
                self.let_go(&h);
                return Err(NotMoved::Failed(format!(
                    "The move can't be written down: {e}."
                )));
            }
            match self.through(&o, &tell).await {
                Ok(()) => {
                    let mut notes = there.notes;
                    notes.extend(unasked(&asked, &h.going.asks));
                    return Ok(Arrived {
                        cwd: there.cwd,
                        notes,
                    });
                }
                Err(e) if left == 0 || stop.is_pressed() => return Err(e.into()),
                // Something changed there meanwhile, so all of it is asked again.
                Err(e) => {
                    let new = self.weigh(&h.from, &h.to, h.take.clone()).await?;
                    let same = |a: &Haul, b: &Haul| {
                        let of = |r: &cheaphand_protocol::RoomRoot| (r.path.clone(), r.how);
                        a.room.roots.iter().map(of).eq(b.room.roots.iter().map(of))
                            && a.going.asks == b.going.asks
                    };
                    if !same(&h, &new) || !new.going.busy.is_empty() {
                        return Err(e.into());
                    }
                    h = new;
                }
            }
        }
    }

    /// Nothing goes before the turns in it are over, which end at once where that is wanted.
    async fn wait_for_it(
        &self,
        h: &mut Haul,
        tell: &(dyn Fn(Leg) + Send + Sync),
    ) -> Result<(), RpcError> {
        if h.halt {
            for s in &h.going.busy {
                let _ = self
                    .call(&h.from, "session.abort", json!({"session": s}))
                    .await;
            }
        }
        while !h.going.busy.is_empty() {
            if !h.halt {
                tell(Leg::Waiting);
            }
            sleep(PAUSE).await;
            let ask = serde_json::to_value(&h.take).unwrap_or_default();
            h.going = read_as(self.insist(&h.from, "move.look", ask, tell).await?)?;
            if h.going.busy.is_empty() {
                // The turn may have changed what that machine has to have.
                let ask = json!({"going": h.going});
                h.room = read_as(self.insist(&h.to, "move.room", ask, tell).await?)?;
                if !h.room.no.is_empty() {
                    return Err(RpcError::failed(h.room.no.clone()));
                }
            }
        }
        Ok(())
    }

    /// Packs it, takes it over and has it laid out there.
    async fn bring(
        &self,
        h: &Haul,
        tell: &(dyn Fn(Leg) + Send + Sync),
    ) -> Result<(Parcel, Placed), RpcError> {
        tell(Leg::Packing);
        let shown = h.going.sessions.iter().filter(|s| !s.beside && !s.left);
        let ids: Vec<&String> = shown.map(|s| &s.id).collect();
        let ask = json!({"take": h.take, "room": h.room, "sessions": ids});
        let mut again = true;
        loop {
            let p = self.insist(&h.from, "move.pack", ask.clone(), tell).await?;
            let p: Parcel = read_as(p)?;
            self.send(h, &p, tell).await?;
            tell(Leg::Placing);
            let ask = json!({"id": p.id, "room": h.room});
            let placing = self.insist(&h.to, "move.place", ask, tell);
            tokio::pin!(placing);
            let r = loop {
                tokio::select! {
                    r = &mut placing => break r,
                    () = sleep(HOLD) => {
                        let ask = json!({"id": p.id, "at": 0, "most": 0});
                        drop(self.call(&h.from, "move.read", ask));
                    }
                }
            };
            match r {
                Ok(v) => return Ok((p, read_as(v)?)),
                // It isn't there whole. That happens once at most.
                Err(e) if e.message.contains("isn't what was sent") && again => again = false,
                Err(e) => return Err(e),
            }
        }
    }

    async fn send(
        &self,
        h: &Haul,
        p: &Parcel,
        tell: &(dyn Fn(Leg) + Send + Sync),
    ) -> Result<(), RpcError> {
        loop {
            let begin = json!({"parcel": p});
            let at = self.insist(&h.to, "move.begin", begin, tell).await?;
            let at = at["at"].as_u64().unwrap_or_default();
            tell(Leg::Sending(at, p.bytes));
            match self.pour(h, p, at, tell).await {
                // It goes on where it was as soon as both are there.
                Err(e) if e.code == RpcError::GONE => {
                    let none = json!({"id": p.id, "at": 0, "most": 0});
                    self.insist(&h.from, "move.read", none, tell).await?;
                }
                r => return r,
            }
        }
    }

    /// Reads on the one side and writes on the other, with several pieces under way.
    async fn pour(
        &self,
        h: &Haul,
        p: &Parcel,
        mut next: u64,
        tell: &(dyn Fn(Leg) + Send + Sync),
    ) -> Result<(), RpcError> {
        let (mut reads, mut writes) = (VecDeque::new(), VecDeque::new());
        while next < p.bytes || !reads.is_empty() || !writes.is_empty() {
            while next < p.bytes && reads.len() < AHEAD {
                let most = PIECE.min(p.bytes - next);
                let ask = json!({"id": p.id, "at": next, "most": most});
                reads.push_back((next, self.call(&h.from, "move.read", ask)));
                next += most;
            }
            if let Some((at, piece)) = reads.pop_front() {
                let data = piece.await?["data"].take();
                let ask = json!({"id": p.id, "at": at, "data": data});
                writes.push_back(self.call(&h.to, "move.write", ask));
            }
            if writes.len() >= AHEAD || reads.is_empty() {
                let Some(w) = writes.pop_front() else {
                    continue;
                };
                let there = w.await?["at"].as_u64().unwrap_or_default();
                tell(Leg::Sending(there, p.bytes));
            }
        }
        Ok(())
    }

    /// Has both machines forget it, neither of which has changed anything.
    fn let_go(&self, h: &Haul) {
        for m in [&h.from, &h.to] {
            drop(self.call(m, "move.drop", json!({"session": h.take.session})));
        }
    }

    /// Lets go of it on the one machine and takes it up on the other. All of it can be asked again.
    async fn through(&self, o: &Open, tell: &(dyn Fn(Leg) + Send + Sync)) -> Result<(), RpcError> {
        let ask = json!({"id": o.parcel, "session": o.session, "to": o.name});
        let done = || {
            let _ = fs::remove_file(file_of(self.home(), o));
        };
        if let Err(e) = self.insist(&o.from, "move.leave", ask.clone(), tell).await {
            if e.code == RpcError::GONE {
                return Err(e);
            }
            // It stays there, so nothing of it may stay here.
            for m in [&o.to, &o.from] {
                self.insist(m, "move.drop", ask.clone(), tell).await?;
            }
            done();
            return Err(e);
        }
        self.insist(&o.to, "move.settle", ask.clone(), tell).await?;
        done();
        drop(self.call(&o.from, "move.drop", ask));
        Ok(())
    }

    /// Carries through what was broken off once the one machine had let go of it, as far as both
    /// are there now.
    pub(crate) async fn carry_through(&self) {
        for o in open_ones(self.home()) {
            if self.client(&o.from).is_some() && self.client(&o.to).is_some() {
                let _ = self.through(&o, &|_| {}).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stopping_is_heard_before_and_after() {
        let s = Stop::default();
        let t = s.clone();
        let wait = tokio::spawn(async move { t.pressed().await });
        tokio::task::yield_now().await;
        s.press();
        wait.await.unwrap();
        s.pressed().await;
    }

    #[test]
    fn what_is_open_is_found_again() {
        let d = tempfile::tempdir().unwrap();
        let o = Open {
            session: "s".into(),
            parcel: "p".into(),
            to: "box".into(),
            ..Open::default()
        };
        assert!(open_ones(d.path()).is_empty());
        write(&file_of(d.path(), &o), &serde_json::to_string(&o).unwrap()).unwrap();
        assert_eq!(open_ones(d.path()), [o]);
    }
}
