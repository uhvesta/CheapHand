//! A connection that outlives the wire it runs on. Both ends count the lines that they send and
//! get, and keep what they sent until the other end says that it has it. After a cut they tell
//! each other how many they got, and go on from there: nothing is lost and nothing comes twice.
//!
//! The lines of this module, whose methods begin with `link.`, aren't counted themselves.

use std::collections::VecDeque;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The first line of a client that wants such a connection.
pub const BEGIN: &str = "link.begin";
/// The server's answer to it.
pub const MADE: &str = "link.made";
/// How many lines each end has, asked and answered now and then.
pub const PING: &str = "link.ping";
pub const PONG: &str = "link.pong";
/// The client leaves for good.
pub const END: &str = "link.end";

/// What a client says first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Begin {
    /// The client's own name for the connection, the same on every wire.
    pub link: String,
    /// How many lines it has got so far.
    pub got: u64,
    /// The server's token, where the way in wants one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub token: String,
}

/// What the server says to that.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Made {
    pub got: u64,
    /// It is the connection that there was. Otherwise the server has forgotten it, if there was
    /// one, and everything begins anew.
    pub known: bool,
    pub version: String,
    pub protocol: u64,
    /// The name of its machine, the user's home directory there, and cheaphand's folder.
    pub host: String,
    pub home: String,
    pub folder: String,
    /// The Copilot runtime is installed there.
    pub runtime: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Got {
    pub got: u64,
}

/// One of the lines of a connection itself.
pub fn link_line(method: &str, params: impl Serialize) -> String {
    let params = serde_json::to_value(params).unwrap_or(Value::Null);
    format!(
        "{}\n",
        json!({"jsonrpc": "2.0", "method": method, "params": params})
    )
}

/// The lines on their way to the other end.
#[derive(Debug, Default)]
pub struct Outbox {
    lines: VecDeque<Arc<str>>,
    /// The number of the first of them, and of the next to go out.
    start: u64,
    next: u64,
    held: usize,
    /// Lines stay until the other end has them.
    keep: bool,
}

impl Outbox {
    pub fn new(keep: bool) -> Self {
        Self {
            keep,
            ..Self::default()
        }
    }

    /// Keeps lines from now on. Nothing may have gone out before.
    pub fn keep(&mut self) {
        self.keep = true;
    }

    pub fn push(&mut self, line: Arc<str>) {
        self.held += line.len();
        self.lines.push_back(line);
    }

    /// The next line to send.
    pub fn take(&mut self) -> Option<Arc<str>> {
        let line = self.lines.get((self.next - self.start) as usize)?.clone();
        self.next += 1;
        if !self.keep {
            self.drop_to(self.next);
        }
        Some(line)
    }

    /// The other end has this many.
    pub fn got(&mut self, n: u64) {
        self.drop_to(n.min(self.next));
    }

    /// Goes on at the line `n` on a new wire. `false` when it isn't there any more, or never was.
    pub fn resume(&mut self, n: u64) -> bool {
        if n < self.start || n > self.start + self.lines.len() as u64 {
            return false;
        }
        self.next = n;
        self.drop_to(n);
        true
    }

    fn drop_to(&mut self, n: u64) {
        while self.start < n
            && let Some(l) = self.lines.pop_front()
        {
            self.held -= l.len();
            self.start += 1;
        }
    }

    /// How many bytes wait here.
    pub fn held(&self) -> usize {
        self.held
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(o: &mut Outbox) -> Vec<String> {
        std::iter::from_fn(|| o.take())
            .map(|l| (*l).to_owned())
            .collect()
    }

    fn with(keep: bool, lines: &[&str]) -> Outbox {
        let mut o = Outbox::new(keep);
        lines.iter().for_each(|l| o.push((*l).into()));
        o
    }

    #[test]
    fn a_new_wire_goes_on_where_the_old_one_was_cut() {
        let mut o = with(true, &["a", "b", "c"]);
        assert_eq!(all(&mut o), ["a", "b", "c"]);
        o.push("d".into());
        // Only the first two arrived.
        assert!(o.resume(2));
        assert_eq!(all(&mut o), ["c", "d"]);
        o.got(3);
        assert_eq!(o.held(), 1);
        assert!(!o.resume(2), "it is gone");
        assert!(!o.resume(5), "it never was");
        assert!(o.resume(4));
        assert_eq!((all(&mut o).len(), o.held()), (0, 0));
        o.push("e".into());
        assert_eq!(all(&mut o), ["e"]);
    }

    #[test]
    fn what_isnt_out_yet_cant_be_there() {
        let mut o = with(true, &["a", "b"]);
        o.take();
        o.got(9);
        assert_eq!(all(&mut o), ["b"]);
    }

    #[test]
    fn a_plain_connection_keeps_nothing() {
        let mut o = with(false, &["a", "b"]);
        o.take();
        assert_eq!(o.held(), 1);
        assert_eq!(all(&mut o), ["b"]);
    }
}
