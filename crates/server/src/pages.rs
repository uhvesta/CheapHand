//! What was said in a session, page by page. A page begins with something that was said or done, and
//! has all that belongs to the calls it begins, also what came of them later. What belongs to a call
//! further up is left out, and is on the page with that call.

use std::collections::HashSet;

use cheaphand_core::Pressed;
use cheaphand_protocol::{Event, Happened};

/// Enough for some windows full.
const PAGE: usize = 48 << 10;
/// The longest page that a client gets.
const LONGEST: usize = 4 << 20;
/// How much of what is pressed is one piece, which is opened as a whole.
const PIECE: usize = 192 << 10;

/// Whether it begins something that shows, so that a page can begin with it.
pub(crate) fn begins(h: &Happened) -> bool {
    // A pill that was made in between has to find what it stands for before it.
    h.agent.is_none()
        && matches!(
            h.event,
            Event::User { .. }
                | Event::Told { .. }
                | Event::Pill { place: None, .. }
                | Event::Answer { .. }
                | Event::ToolStart { .. }
        )
}

/// The call that it belongs to.
fn call_of(h: &Happened) -> Option<&str> {
    let of = match &h.event {
        Event::ToolEnd { id, .. } | Event::ToolOutput { id, .. } => Some(id),
        Event::Agent { call, .. } | Event::Child { call, .. } => Some(call),
        _ => None,
    };
    h.agent.as_ref().or(of).map(String::as_str)
}

/// Which calls begin in what is looked at one after another.
#[derive(Default)]
struct Calls(HashSet<String>);

impl Calls {
    /// Whether it belongs to a call that began here, or to none.
    fn has(&mut self, h: &Happened) -> bool {
        self.goes_on(h, true)
    }

    /// Whether it belongs to a call that began here. `alone` is the answer for what belongs to none.
    fn goes_on(&mut self, h: &Happened, alone: bool) -> bool {
        let here = call_of(h).map_or(alone, |c| self.0.contains(c));
        if here && let Event::ToolStart { id, .. } = &h.event {
            self.0.insert(id.clone());
        }
        here
    }
}

/// Without what belongs to calls that began before.
pub(crate) fn alone(all: Vec<Happened>) -> Vec<Happened> {
    let mut calls = Calls::default();
    all.into_iter().filter(|h| calls.has(h)).collect()
}

/// About how much of a page it takes.
pub(crate) fn size(h: &Happened) -> usize {
    let text = match &h.event {
        Event::ToolEnd { output: t, .. }
        | Event::ToolStart { args: t, .. }
        | Event::Answer { text: t }
        | Event::Thinking { text: t }
        | Event::User { text: t } => t.len(),
        _ => 0,
    };
    text + size_of::<Happened>()
}

/// A piece of what was said, pressed.
pub(crate) struct Piece {
    text: Pressed,
    /// How many of its events begin something.
    begins: usize,
    /// Its first one does.
    first: bool,
    /// The calls that something in it belongs to, and that began before it.
    calls: Vec<String>,
}

impl Piece {
    fn of(all: &[Happened]) -> Option<Self> {
        let mut own = Calls::default();
        let mut calls: Vec<String> = Vec::new();
        for h in all {
            if !own.has(h)
                && let Some(c) = call_of(h)
                && !calls.iter().any(|k| k == c)
            {
                calls.push(c.to_owned());
            }
        }
        let text: String = all.iter().map(|h| h.to_json() + "\n").collect();
        Some(Self {
            text: Pressed::of(&text)?,
            begins: all.iter().filter(|h| begins(h)).count(),
            first: all.first().is_some_and(begins),
            calls,
        })
    }

    pub fn open(&self) -> Vec<Happened> {
        let text = self.text.text();
        text.lines().filter_map(Happened::from_json).collect()
    }
}

/// These in pieces, or nothing where that can't be done.
pub(crate) fn pieces(all: &[Happened]) -> Option<Vec<Piece>> {
    let (mut out, mut from, mut much) = (Vec::new(), 0, 0);
    for (i, h) in all.iter().enumerate() {
        much += size(h);
        if much >= PIECE || i + 1 == all.len() {
            out.push(Piece::of(&all[from..=i])?);
            (from, much) = (i + 1, 0);
        }
    }
    Some(out)
}

/// How much of what was said a client wants.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Wants {
    /// So many bytes, or as many as are usual.
    pub size: usize,
    /// At least so many things.
    pub things: usize,
    /// Messages of the user's, with what came after them.
    pub messages: usize,
}

/// What was said: `past`, and `log` after it.
pub(crate) struct Book<'a> {
    pub past: &'a [Piece],
    pub log: &'a [Happened],
}

impl Book<'_> {
    /// How many things there are that a page could begin with. What comes before the first, such as
    /// notes, counts as one more.
    pub fn len(&self) -> usize {
        let first = match self.past.first() {
            Some(p) => Some(p.first),
            None => self.log.first().map(begins),
        };
        let some = usize::from(first == Some(false));
        let past: usize = self.past.iter().map(|p| p.begins).sum();
        some + past + self.log.iter().filter(|h| begins(h)).count()
    }

    /// The page that ends before the `end`th thing, and with which one it begins. It begins no later
    /// than with the `first`th.
    pub fn page(&self, end: usize, first: usize, wants: Wants) -> (Vec<Happened>, usize) {
        let all = self.len();
        let end = end.min(all);
        // Everything that was looked at, with the number of the thing that it goes with, from 1 on.
        let mut seen: Vec<(usize, Happened)> = Vec::new();
        let mut later: Vec<&Piece> = Vec::new();
        let mut log_later = false;
        let mut after = all;
        let mut from = 0;
        let log = (self.log.iter().filter(|h| begins(h)).count(), None);
        let past = self.past.iter().rev().map(|p| (p.begins, Some(p)));
        for (count, piece) in std::iter::once(log).chain(past) {
            // What goes before the first of a piece goes with the last one before it.
            let mut at = after - count;
            after = at;
            if at > end {
                later.extend(piece);
                log_later |= piece.is_none();
                continue;
            }
            let these = piece.map_or_else(|| self.log.to_vec(), Piece::open);
            let these = these.into_iter().map(|h| {
                at += usize::from(begins(&h));
                (at, h)
            });
            // Before the first thing of all there is only what counts as one more.
            seen.splice(..0, these.map(|(n, h)| (n.max(1), h)));
            if let Some(n) = begin(&seen, end, first, wants) {
                from = n;
                break;
            }
        }
        let rest = seen.partition_point(|(n, _)| *n <= end);
        let rest = seen.split_off(rest);
        let mut calls = Calls::default();
        let page = seen.into_iter().filter(|(n, _)| *n > from).map(|s| s.1);
        let mut page: Vec<_> = page.filter(|h| calls.has(h)).collect();
        // What came of its calls after it.
        if !calls.0.is_empty() {
            let rest = rest.into_iter().map(|s| s.1);
            page.extend(rest.filter(|h| calls.goes_on(h, false)));
            for p in later.into_iter().rev() {
                if p.calls.iter().any(|c| calls.0.contains(c)) {
                    let all = p.open().into_iter();
                    page.extend(all.filter(|h| calls.goes_on(h, false)));
                }
            }
            if log_later {
                let all = self.log.iter();
                page.extend(all.filter(|h| calls.goes_on(h, false)).cloned());
            }
        }
        (page, from)
    }
}

/// Before which thing a page begins that ends with the `end`th of these, if what it is to have is
/// there.
fn begin(seen: &[(usize, Happened)], end: usize, first: usize, wants: Wants) -> Option<usize> {
    let (mut much, mut things, mut messages) = (0, 0, 0);
    // A pill says how many messages there are before it, and which it stands for is counted from it.
    let (mut said, mut least_said) = (0, 0);
    let page = seen.iter().rev().skip_while(|(n, _)| *n > end);
    for (n, h) in page {
        much += size(h);
        if let Event::Pill {
            place: Some((past, rest)),
            ..
        } = h.event
        {
            least_said = least_said.max(if past > 0 { usize::MAX } else { said + rest });
        }
        if !begins(h) {
            continue;
        }
        // What another session said isn't counted for that.
        let message = |e: &Event| matches!(e, Event::User { .. } | Event::Pill { .. });
        said += usize::from(message(&h.event));
        things += 1;
        messages += usize::from(matches!(h.event, Event::User { .. }));
        let least = wants.size.clamp(PAGE, LONGEST);
        let enough = much >= least && things >= wants.things && messages >= wants.messages;
        if enough && *n <= first && said >= least_said {
            return Some(n - 1);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(id: &str, tool: &str) -> Event {
        Event::ToolStart {
            id: id.into(),
            tool: tool.into(),
            args: "x".into(),
        }
    }

    fn end(id: &str, output: &str) -> Event {
        Event::ToolEnd {
            id: id.into(),
            ok: true,
            output: output.into(),
            ms: 1,
        }
    }

    fn of(agent: &str, event: Event) -> Happened {
        Happened {
            agent: Some(agent.into()),
            event,
        }
    }

    /// Turns with a long output each, and in the tenth a sub-agent that is through only in the 90th.
    fn talk() -> Vec<Happened> {
        let mut all: Vec<Happened> = vec![Event::Note { text: "n".into() }.into()];
        for i in 0..100 {
            let text = format!("go {i}");
            all.push(Event::User { text }.into());
            all.push(Event::Sent { at: i }.into());
            if i == 10 {
                all.push(start("a", "agent").into());
                all.push(of("a", start("a1", "bash")));
                all.push(end("a", "at work as b").into());
            }
            if i == 90 {
                all.push(of("a", end("a1", "done")));
                all.push(of("a", Event::Idle { aborted: false }));
            }
            let id = i.to_string();
            all.push(start(&id, "bash").into());
            all.push(end(&id, &"one more line\n".repeat(700)).into());
            let text = format!("done {i}");
            all.push(Event::Answer { text }.into());
        }
        all
    }

    #[test]
    fn all_pages_are_what_was_said() {
        let all = talk();
        for cut in [0, 1, 2, 300, all.len()] {
            let past = pieces(&all[..cut]).unwrap();
            let book = Book {
                past: &past,
                log: &all[cut..],
            };
            let (mut end, mut pages) = (book.len(), Vec::new());
            assert_eq!(end, 302);
            while end > 0 {
                let (page, from) = book.page(end, usize::MAX, Wants::default());
                assert!(from < end && page.iter().map(size).sum::<usize>() < 3 * PAGE);
                assert!(from == 0 || begins(&page[0]));
                end = from;
                pages.push(page);
            }
            assert!(pages.len() > 10);
            // What the sub-agent did is with the call that began it, and the rest is in its place.
            let with = |p: &&Vec<Happened>| p.iter().any(|h| h.agent.is_some());
            assert_eq!(pages.iter().filter(with).count(), 1);
            let main = |h: &&Happened| h.agent.is_none();
            let got: Vec<_> = pages.iter().rev().flatten().filter(main).collect();
            assert_eq!(got, all.iter().filter(main).collect::<Vec<_>>());
            let within: Vec<_> = pages.iter().flatten().filter(|h| !main(h)).collect();
            assert_eq!(within, all.iter().filter(|h| !main(h)).collect::<Vec<_>>());
        }
    }

    #[test]
    fn a_page_has_what_was_asked_for() {
        let all = talk();
        let past = pieces(&all).unwrap();
        let book = Book {
            past: &past,
            log: &[],
        };
        let users = |p: &[Happened]| {
            let is = |h: &&Happened| matches!(h.event, Event::User { .. });
            p.iter().filter(is).count()
        };
        let page = |first, wants| book.page(302, first, wants).0;
        let few = page(usize::MAX, Wants::default());
        assert!(users(&few) < 10);
        let wants = Wants {
            messages: 40,
            ..Wants::default()
        };
        assert_eq!(users(&page(usize::MAX, wants)), 40);
        let wants = Wants {
            things: 200,
            ..Wants::default()
        };
        assert_eq!(
            page(usize::MAX, wants).iter().filter(|h| begins(h)).count(),
            200
        );
        // One that is still at work further up has to be there.
        assert_eq!(book.page(302, 30, Wants::default()).1, 29);
    }
}
