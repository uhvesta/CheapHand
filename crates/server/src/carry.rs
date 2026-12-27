//! Moves sessions to another machine and takes them in from one. A front end that knows both servers
//! asks the one what goes and the other how it would stand there, and carries the parcel between
//! them. A session is let go of here only once all of it is there, and shows there only after that.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use cheaphand_core::{
    Config, begin_part, drop_move, drop_moves, is_same, left_at, load_about, load_session, look,
    pack, place, read_parcel, room, settle, write_part,
};
use cheaphand_protocol::{Event, Going, Parcel, Room, RpcError, Take};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::hub::{Hub, Note, reply_of};
use crate::tree;

/// How long nobody may ask for anything of a session on its way before it is free again.
const HOLD: Duration = Duration::from_mins(2);
/// Most of a parcel in one answer.
const MOST: usize = 1 << 20;

/// Sessions on their way, which nobody opens meanwhile.
pub(crate) struct Moving {
    ids: Vec<String>,
    /// Their parcel, once there is one.
    parcel: String,
    /// It is being packed, however long that takes.
    busy: bool,
    /// Who asked for that with which call.
    peer: u64,
    call: Value,
    /// The parcel of one that was stopped too late, which may be taken for this one.
    spare: String,
    at: Instant,
}

/// Sessions to pack once those of them that are closing have closed.
pub(crate) struct Packing {
    peer: u64,
    id: Value,
    ids: Vec<String>,
    take: Take,
    room: Room,
}

impl Packing {
    /// Who waits for the answer to which call.
    pub fn asked(&self) -> (u64, Value) {
        (self.peer, self.id.clone())
    }
}

/// What comes after the answer to a call.
enum After {
    Nothing,
    /// The list of sessions is another.
    Changed,
    Packed(Vec<String>),
}

fn part<T: DeserializeOwned>(p: &mut Value, method: &str, key: &str) -> Result<T, RpcError> {
    serde_json::from_value(p[key].take())
        .map_err(|e| RpcError::bad(format!("move.{method}: \"{key}\": {e}.")))
}

fn failed(why: String) -> RpcError {
    RpcError::failed(if why.ends_with('.') { why } else { why + "." })
}

fn json_of<T: serde::Serialize>(r: Result<T, String>) -> Result<Value, RpcError> {
    let v = serde_json::to_value(r.map_err(failed)?);
    v.map_err(|e| RpcError::failed(e.to_string()))
}

impl Hub {
    /// Why a session can't be opened, if it is elsewhere or on its way there.
    pub(crate) fn is_gone(&self, session: &str) -> Option<RpcError> {
        if session.is_empty() {
            return None;
        }
        let on =
            |m: &&Moving| (m.busy || m.at.elapsed() < HOLD) && m.ids.iter().any(|i| i == session);
        if self.moving.iter().any(|m| on(&m)) {
            let why = "The session is on its way to another machine. Stop that first.";
            return Some(RpcError::failed(why));
        }
        let went = load_about(&self.s.home, session).went?;
        let why = format!("The session was moved to {}, and goes on there.", went.to);
        Some(RpcError::failed(why))
    }

    /// Those that a client had under way are free again once it is gone.
    pub(crate) fn sweep_moving(&mut self) {
        let there = |m: &Moving| m.busy || self.peers.contains_key(&m.peer);
        self.moving.retain(there);
    }

    fn free(&mut self, parcel: &str, session: &str) {
        let is = |ids: &[String]| ids.first().is_some_and(|i| i == session);
        // Those that are still packed have no parcel.
        let other = |m: &Moving| parcel.is_empty() || m.parcel != parcel;
        self.moving.retain(|m| other(m) && !is(&m.ids));
        let (gone, stay) = std::mem::take(&mut self.packing)
            .into_iter()
            .partition::<Vec<_>, _>(|p| is(&p.ids));
        self.packing = stay;
        for p in gone {
            self.reply(p.peer, &p.id, Err(RpcError::failed("It was stopped.")));
        }
    }

    /// Somebody still wants something of it.
    fn hold(&mut self, parcel: &str) {
        for m in self.moving.iter_mut().filter(|m| m.parcel == parcel) {
            m.at = Instant::now();
        }
    }

    /// Does work that may take a while, and answers when it is done.
    fn away_with(
        &self,
        peer: u64,
        id: &Value,
        after: After,
        f: impl FnOnce() -> Result<Value, RpcError> + Send + 'static,
    ) {
        let Some(p) = self.sender_of(peer) else {
            return;
        };
        let (id, notes) = (id.clone(), self.notes.clone());
        tokio::task::spawn_blocking(move || {
            let r = f();
            // It has to be known before the client asks for more.
            if let After::Packed(ids) = &after {
                let parcel = r
                    .as_ref()
                    .ok()
                    .map(|v| v["id"].as_str().unwrap_or_default());
                let _ = notes.send(Note::Packed {
                    asked: (peer, id.clone()),
                    ids: ids.clone(),
                    parcel: parcel.map(str::to_owned),
                });
            }
            let done = r.is_ok();
            p.send(&reply_of(&id, r).into());
            if done && matches!(after, After::Changed) {
                let _ = notes.send(Note::Changed);
            }
        });
    }

    /// Who `asked` with which call has these sessions in a parcel now, or in none.
    pub(crate) fn packed(&mut self, asked: &(u64, Value), ids: &[String], parcel: Option<String>) {
        let is = |m: &Moving| m.peer == asked.0 && m.call == asked.1;
        let at = self.moving.iter().position(|m| m.busy && is(m));
        let mut gone = Vec::new();
        match (at, parcel) {
            (Some(at), Some(p)) => {
                let m = &mut self.moving[at];
                gone.push(std::mem::take(&mut m.spare));
                (m.busy, m.at, m.parcel) = (false, Instant::now(), p);
            }
            (Some(at), None) => gone.push(self.moving.remove(at).spare),
            // It was stopped meanwhile, and another one of the same sessions may just find it.
            (None, Some(p)) => {
                let next = { self.moving.iter_mut() }.find(|m| m.busy && m.ids == ids);
                gone.push(match next {
                    Some(m) => std::mem::replace(&mut m.spare, p),
                    None => p,
                });
            }
            (None, None) => {}
        }
        gone.retain(|p| !p.is_empty() && self.moving.iter().all(|m| m.parcel != *p));
        let home = self.s.home.clone();
        tokio::task::spawn_blocking(move || gone.iter().for_each(|p| drop_move(&home, p)));
    }

    pub(crate) fn in_move(
        &mut self,
        peer: u64,
        id: &Value,
        method: &str,
        mut p: Value,
    ) -> Result<(), RpcError> {
        // What was begun before it was turned off comes to its end.
        let begins = matches!(method, "look" | "room" | "pack" | "begin");
        if begins && !Config::load(&self.env).is_ok_and(|c| c.move_sessions) {
            return Err(RpcError {
                code: RpcError::OFF,
                message:
                    "Moving sessions is off on this machine. The setting move_sessions turns it on."
                        .to_owned(),
            });
        }
        let text = |key: &str| p[key].as_str().unwrap_or_default().to_owned();
        let (home, env) = (self.s.home.clone(), self.env.clone());
        let which = text("id");
        self.hold(&which);
        let mut after = After::Nothing;
        let work: Box<dyn FnOnce() -> Result<Value, RpcError> + Send> = match method {
            "look" => return self.look_at_going(peer, id, p),
            "pack" => {
                let ids: Vec<String> = part(&mut p, method, "sessions")?;
                let p = Packing {
                    peer,
                    id: id.clone(),
                    ids: self.with_beside(ids),
                    take: part(&mut p, method, "take")?,
                    room: part(&mut p, method, "room")?,
                };
                return self.pack(p);
            }
            "read" => {
                let at = p["at"].as_u64().unwrap_or_default();
                let most = p["most"].as_u64().unwrap_or(MOST as u64) as usize;
                Box::new(move || {
                    let data = read_parcel(&home, &which, at, most.min(MOST));
                    let data = data.map_err(failed)?;
                    Ok(json!({"data": BASE64_STANDARD.encode(data)}))
                })
            }
            "leave" => {
                let (to, session) = (text("to"), text("session"));
                after = After::Changed;
                Box::new(move || {
                    // It may be asked again, where the answer got lost.
                    let went = load_about(&home, &session).went;
                    if went.is_none_or(|w| w.parcel != which) {
                        is_same(&home, &which).map_err(failed)?;
                        let ids = left_at(&home, &which).map_err(failed)?;
                        tree::leave(&home, &which, &ids, &to)?;
                    }
                    Ok(json!({}))
                })
            }
            "back" => {
                let session = text("session");
                after = After::Changed;
                if self.live.contains_key(&session) {
                    return Err(RpcError::failed("The session is open."));
                }
                Box::new(move || {
                    let (ids, parcel) = tree::come_back(&home, &session)?;
                    drop_move(&home, &parcel);
                    Ok(json!({"sessions": ids}))
                })
            }
            "room" => {
                let going: Going = part(&mut p, method, "going")?;
                let open = self.live.values().filter(|l| l.open());
                let open: Vec<_> = open.map(|l| PathBuf::from(&l.cwd)).collect();
                Box::new(move || json_of(Ok(room(&home, &env, &going, &open))))
            }
            "begin" => {
                let parcel: Parcel = part(&mut p, method, "parcel")?;
                Box::new(move || json_of(begin_part(&home, &parcel).map(|at| json!({"at": at}))))
            }
            "write" => {
                let at = p["at"].as_u64().unwrap_or_default();
                let data = BASE64_STANDARD.decode(text("data"));
                let data =
                    data.map_err(|e| RpcError::bad(format!("\"data\" has to be Base64: {e}.")))?;
                // They come one after the other, and each is short.
                let at = write_part(&home, &which, at, &data).map_err(failed)?;
                self.reply(peer, id, Ok(json!({"at": at})));
                return Ok(());
            }
            "place" => {
                let room: Room = part(&mut p, method, "room")?;
                Box::new(move || json_of(place(&home, &env, &which, &room)))
            }
            "settle" => {
                let session = text("session");
                after = After::Changed;
                Box::new(move || {
                    let r = settle(&home, &env, &which);
                    // It was done, and the answer got lost.
                    let is = |e| {
                        let known = load_session(&home, &session).is_some();
                        if known && load_about(&home, &session).went.is_none() {
                            Ok(vec![session])
                        } else {
                            Err(e)
                        }
                    };
                    json_of(r.or_else(is).map(|ids| json!({"sessions": ids})))
                })
            }
            "drop" => {
                // Before it is packed nobody knows its parcel.
                let session = text("session");
                self.free(&which, &session);
                Box::new(move || {
                    if which.is_empty() {
                        drop_moves(&home, &session);
                    } else {
                        drop_move(&home, &which);
                    }
                    Ok(json!({}))
                })
            }
            _ => {
                return Err(RpcError {
                    code: RpcError::NO_METHOD,
                    message: format!("There is no method move.{method}."),
                });
            }
        };
        self.away_with(peer, id, after, work);
        Ok(())
    }

    /// What goes with a session, and what is under way in it.
    fn look_at_going(&mut self, peer: u64, id: &Value, p: Value) -> Result<(), RpcError> {
        let take: Take =
            serde_json::from_value(p).map_err(|e| RpcError::bad(format!("move.look: {e}.")))?;
        if let Some(e) = self.is_gone(&take.session) {
            return Err(e);
        }
        let known = tree::family(&self.s.home, &take.session, take.alone);
        for s in &known {
            self.has_no_intent(s)?;
        }
        let ids = self.with_beside(known.clone());
        let mut going = Going::default();
        for (s, l) in self.live.iter().filter(|(s, _)| ids.contains(s)) {
            if l.at_work() || self.here(s, l).asks {
                going.busy.push(s.clone());
            }
            going.ends.extend(l.runs());
        }
        let (home, env) = (self.s.home.clone(), self.env.clone());
        self.away_with(peer, id, After::Nothing, move || {
            let mut found = look(&home, &env, &known, take.bare).map_err(failed)?;
            (found.busy, found.ends) = (going.busy, going.ends);
            json_of(Ok(found))
        });
        Ok(())
    }

    fn has_no_intent(&mut self, session: &str) -> Result<(), RpcError> {
        if self.has_intent(session) {
            return Err(RpcError::failed(
                "The session has an intent, or one under it has, and those stay on this machine.",
            ));
        }
        Ok(())
    }

    /// Closes what goes, and packs it once that has written its files.
    pub(crate) fn pack(&mut self, p: Packing) -> Result<(), RpcError> {
        for s in &p.ids {
            let l = self.live.get(s);
            if l.is_some_and(|l| l.open() && (l.at_work() || self.here(s, l).asks)) {
                return Err(RpcError::failed(
                    "The session is at work. Wait until its turn is over, or stop it.",
                ));
            }
            if let Some(e) = self.is_gone(s) {
                return Err(e);
            }
            self.has_no_intent(s)?;
        }
        if p.ids.iter().any(|s| self.live.contains_key(s)) {
            for s in &p.ids {
                if self.live.get(s).is_some_and(|l| l.open()) {
                    self.publish(s, &Event::Stopped.into());
                }
                self.shut(s);
                for q in self.peers.values_mut() {
                    q.watching.retain(|w| w != s);
                    q.pairing.retain(|w| w != s);
                }
            }
            self.packing.push(p);
            return Ok(());
        }
        let Packing {
            peer,
            id,
            ids,
            take,
            room,
        } = p;
        self.moving.push(Moving {
            ids: ids.clone(),
            parcel: String::new(),
            busy: true,
            peer,
            call: id.clone(),
            spare: String::new(),
            at: Instant::now(),
        });
        let (home, env) = (self.s.home.clone(), self.env.clone());
        self.away_with(peer, &id, After::Packed(ids.clone()), move || {
            let known = tree::family(&home, &take.session, take.alone);
            if known.iter().any(|s| !ids.contains(s)) {
                return Err(RpcError::failed(
                    "There is another session under it by now. Try it again.",
                ));
            }
            json_of(pack(&home, &env, &known, &take, &room))
        });
        Ok(())
    }
}
