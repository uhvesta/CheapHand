//! The editor beside the conversation that goes along with what the agent writes.

use std::collections::HashSet;

use cheaphand_protocol::{Event, FileText, Happened};
use cheaphand_text::Partial;
use serde_json::Value;

use crate::doc::Doc;

/// Files of one command that are opened.
const MOST: usize = 12;

#[derive(Debug, Clone)]
pub enum Pairing {
    /// Opens the view, or closes it.
    Toggle,
    /// Goes along with the agent, or stays where the user is.
    Follow(bool),
    /// The user looks at this file.
    Front(usize),
    /// A file as it stands on disk.
    File { path: String, text: String },
    /// More of what the agent hands to a tool.
    Piece {
        call: String,
        tool: String,
        piece: String,
    },
    /// The call ended: what it wrote is in the file, or it isn't.
    Over { call: String, saved: bool },
    /// The turn is over, and nothing that was only on its way comes any more.
    Still,
    /// Goes along with this sub-agent, or with the session's own agent.
    Of(Option<String>),
    /// What the server says of a file.
    Read {
        path: String,
        answer: Result<Value, String>,
    },
}

/// A call whose arguments come in.
#[derive(Debug)]
struct Writing {
    call: String,
    tool: String,
    args: Partial,
    /// How many bytes came, and how many had when it was last shown.
    came: usize,
    shown: usize,
}

#[derive(Debug, Default)]
pub struct Pair {
    pub open: bool,
    /// Whether it goes to where the agent writes.
    pub follow: bool,
    pub docs: Vec<Doc>,
    pub at: usize,
    calls: Vec<Writing>,
    /// The session whose writing the server sends, and the sub-agent that is followed.
    pub session: String,
    pub host: String,
    pub agent: Option<String>,
    /// Files to read, and those that were asked for.
    pub wants: Vec<String>,
    asked: HashSet<String>,
    /// Changes when the place that the agent is at is to be in view.
    pub moved: u64,
    /// What the settings said last of whether it is open.
    set: String,
}

impl Pair {
    pub fn doc(&self) -> Option<&Doc> {
        self.docs.get(self.at)
    }

    fn of(&mut self, path: &str) -> usize {
        let at = self.docs.iter().position(|d| d.path == path);
        at.unwrap_or_else(|| {
            self.docs.push(Doc::new(path, ""));
            self.docs.len() - 1
        })
    }

    fn went(&mut self, at: usize) {
        if self.follow {
            self.at = at;
            self.moved += 1;
        }
    }

    /// Has a file read, unless that is on its way.
    fn want(&mut self, at: usize) {
        let path = &self.docs[at].path;
        if self.asked.insert(path.clone()) {
            self.wants.push(path.clone());
        }
    }

    /// Takes in what happened in the session. `cwd` is the folder that paths count from.
    pub fn happened(&mut self, h: &Happened, cwd: &str) {
        if h.agent != self.agent {
            return;
        }
        match &h.event {
            Event::Writing { call, tool, piece } => self.act(Pairing::Piece {
                call: call.clone(),
                tool: tool.clone(),
                piece: piece.clone(),
            }),
            Event::ToolEnd { id, ok, .. } => self.act(Pairing::Over {
                call: id.clone(),
                saved: *ok,
            }),
            Event::Idle { .. } => self.act(Pairing::Still),
            Event::Wrote { root, files } => {
                for f in files.iter().filter(|f| f.kind != "deleted").take(MOST) {
                    let full = format!("{root}/{}", f.path);
                    let path = full.strip_prefix(&format!("{cwd}/")).unwrap_or(&full);
                    let at = self.of(path);
                    self.want(at);
                    self.went(at);
                }
                for f in files.iter().filter(|f| f.kind == "deleted") {
                    let full = format!("{root}/{}", f.path);
                    self.docs
                        .retain(|d| !full.ends_with(&format!("/{}", d.path)) && d.path != full);
                    self.at = self.at.min(self.docs.len().saturating_sub(1));
                }
            }
            _ => {}
        }
    }

    /// Begins with nothing, for another session.
    pub fn turn_to(&mut self, session: &str) {
        *self = Self {
            open: self.open,
            follow: true,
            session: session.to_owned(),
            moved: self.moved,
            set: std::mem::take(&mut self.set),
            ..Self::default()
        };
    }

    /// Opens or closes it where the setting says something new.
    pub fn mind_setting(&mut self, value: &str) {
        if value.is_empty() || value == self.set {
            return;
        }
        let first = self.set.is_empty();
        value.clone_into(&mut self.set);
        let on = value == "true";
        if self.open != on && (on || !first) {
            self.act(Pairing::Toggle);
        }
    }

    pub fn act(&mut self, it: Pairing) {
        match it {
            Pairing::Toggle => {
                self.open = !self.open;
                self.follow |= self.open;
            }
            Pairing::Follow(on) => {
                self.follow = on;
                if on {
                    let writes = self.docs.iter().position(Doc::pending);
                    self.went(writes.unwrap_or(self.at));
                }
            }
            Pairing::Front(at) => {
                if at < self.docs.len() && at != self.at {
                    self.at = at;
                    self.follow = false;
                }
            }
            Pairing::File { path, text } => {
                let known = self.docs.iter().position(|d| d.path == path);
                let at = self.of(&path);
                let was = self.docs[at].place();
                if known.is_some_and(|at| !self.docs[at].is_blank()) {
                    self.docs[at].renewed(&text);
                } else {
                    self.docs[at] = Doc::new(&path, &text);
                }
                for i in 0..self.calls.len() {
                    self.write(i);
                }
                if self.at == at && self.docs[at].place() != was {
                    self.went(at);
                }
            }
            Pairing::Read { path, answer } => {
                self.asked.remove(&path);
                let f = answer
                    .and_then(|v| serde_json::from_value::<FileText>(v).map_err(|e| e.to_string()));
                match f {
                    Ok(f) if !f.gone => self.act(Pairing::File { path, text: f.text }),
                    // One that is only on its way, or that can't be shown.
                    _ => {
                        let at = self
                            .docs
                            .iter()
                            .position(|d| d.path == path && !d.pending());
                        if let Some(at) = at {
                            self.docs.remove(at);
                            self.at = self.at.min(self.docs.len().saturating_sub(1));
                        }
                    }
                }
            }
            Pairing::Still => {
                self.calls.clear();
                self.docs.iter_mut().for_each(Doc::dropped);
            }
            Pairing::Of(agent) => {
                self.act(Pairing::Still);
                self.agent = agent;
            }
            Pairing::Piece { call, tool, piece } => {
                let at = self.calls.iter().position(|c| c.call == call);
                let at = at.unwrap_or_else(|| {
                    self.calls.push(Writing {
                        call,
                        tool,
                        args: Partial::default(),
                        came: 0,
                        shown: 0,
                    });
                    self.calls.len() - 1
                });
                let c = &mut self.calls[at];
                c.args.feed(&piece);
                c.came += piece.len();
                // What is shown is made anew each time. In a long text a few letters can wait, so
                // that a file ten times as long doesn't take a hundred times the work.
                if c.came - c.shown > c.shown / 200 {
                    self.write(at);
                }
            }
            Pairing::Over { call, saved } => {
                let Some(at) = self.calls.iter().position(|c| c.call == call) else {
                    return;
                };
                self.write(at);
                let c = self.calls.remove(at);
                if let Some(path) = c.args.path() {
                    let at = self.of(path);
                    if saved {
                        self.docs[at].saved();
                        self.want(at);
                    } else {
                        self.docs[at].dropped();
                    }
                }
            }
        }
    }

    /// Shows what a call writes, as far as it came.
    fn write(&mut self, call: usize) {
        let c = &mut self.calls[call];
        c.shown = c.came;
        let Some(path) = c.args.path().map(str::to_owned) else {
            return;
        };
        if !self.docs.iter().any(|d| d.path == path) {
            let at = self.of(&path);
            self.want(at);
        }
        let c = &self.calls[call];
        let writes = c.args.writes(&c.tool);
        if writes.is_empty() {
            return;
        }
        let Some(at) = self.docs.iter().position(|d| d.path == path) else {
            return;
        };
        let doc = &mut self.docs[at];
        let mut found = false;
        for (nth, w) in writes.iter().enumerate() {
            found |= match w.old {
                Some(old) => doc.edit(nth, old, w.new, w.whole),
                None => {
                    doc.write(w.new, w.whole);
                    true
                }
            };
        }
        if found {
            self.went(at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(call: &str, tool: &str, piece: &str) -> Pairing {
        Pairing::Piece {
            call: call.into(),
            tool: tool.into(),
            piece: piece.into(),
        }
    }

    fn over(call: &str, saved: bool) -> Pairing {
        let call = call.into();
        Pairing::Over { call, saved }
    }

    #[test]
    fn it_goes_along_until_the_user_goes_elsewhere() {
        let mut p = Pair::default();
        p.act(Pairing::Toggle);
        p.act(piece("1", "write", r#"{"path":"a","content":"x"#));
        p.act(piece("2", "write", r#"{"path":"b","content":"y"#));
        assert_eq!(p.doc().unwrap().path, "b");
        p.act(Pairing::Front(0));
        p.act(piece("2", "write", "y"));
        assert_eq!((p.at, p.follow), (0, false));
        p.act(over("1", false));
        assert_eq!(p.doc().unwrap().len(), 0);
        p.act(Pairing::Follow(true));
        assert_eq!(p.doc().unwrap().path, "b");
        p.act(over("2", true));
        assert_eq!(p.doc().unwrap().row(0).unwrap().text, "yy");
        assert!(!p.doc().unwrap().pending());
    }

    #[test]
    fn the_setting_opens_it_once() {
        let mut p = Pair::default();
        for (value, open) in [("", false), ("false", false), ("true", true)] {
            p.mind_setting(value);
            assert_eq!(p.open, open);
        }
        // Closed by hand it stays closed, also in the next session.
        p.act(Pairing::Toggle);
        p.turn_to("s");
        p.mind_setting("true");
        assert!(!p.open);
        // It was open before the setting was known.
        let mut p = Pair::default();
        p.act(Pairing::Toggle);
        p.mind_setting("false");
        assert!(p.open);
    }

    #[test]
    fn several_replacements_come_in_letter_by_letter() {
        let mut p = Pair::default();
        p.act(Pairing::File {
            path: "a".into(),
            text: "1\n2\n3\n".into(),
        });
        let args =
            r#"{"path":"a","edits":[{"old":"3","new":"three\nfour"},{"old":"1","new":"one"}]}"#;
        for c in args.chars() {
            p.act(piece("1", "edit", &c.to_string()));
        }
        let d = p.doc().unwrap();
        assert!(d.pending() && d.caret().is_none());
        p.act(over("1", true));
        let d = p.doc().unwrap();
        let lines: Vec<_> = (0..d.len()).map(|i| d.row(i).unwrap().text).collect();
        assert_eq!(lines, ["one", "2", "three", "four"]);
    }

    #[test]
    fn a_long_file_streams_quickly() {
        let mut p = Pair::default();
        p.act(piece("1", "write", r#"{"path":"a.rs","content":""#));
        let from = std::time::Instant::now();
        for _ in 0..100_000 {
            p.act(piece("1", "write", "let a = 1;\\n"));
        }
        p.act(piece("1", "write", "\"}"));
        p.act(over("1", true));
        let took = from.elapsed();
        assert_eq!(p.doc().unwrap().len(), 100_000);
        assert!(took.as_secs() < 20, "{took:?}");
    }
}
