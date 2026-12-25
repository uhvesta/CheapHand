//! The editor beside the conversation that goes along with what the agent writes.

use cheaphand_text::Partial;

use crate::editor::Doc;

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
    /// Changes when the place that the agent is at is to be in view.
    pub moved: u64,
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
                let at = self.of(&path);
                self.docs[at] = Doc::new(&path, &text);
                for i in 0..self.calls.len() {
                    self.write(i);
                }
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
        let c = &self.calls[call];
        let Some(path) = c.args.path().map(str::to_owned) else {
            return;
        };
        let writes = c.args.writes(&c.tool);
        if writes.is_empty() {
            return;
        }
        let at = self.docs.iter().position(|d| d.path == path);
        let at = at.unwrap_or_else(|| {
            self.docs.push(Doc::new(&path, ""));
            self.docs.len() - 1
        });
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
