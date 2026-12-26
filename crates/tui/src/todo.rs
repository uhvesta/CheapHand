//! The todo tree over the whole window, with its keys on the last line.

use cheaphand_protocol::{Mark, Progress, TodoChange, TodoNew};
use cheaphand_view::clean;
use cheaphand_view::todo::{Reply, Todos, Tone, facts_of, sign_of};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Position;

use crate::editor::Editor;
use crate::line::{FAINT, Ink, Line, Look, QUIET, TEXT, fit, width_of, wrap};
use crate::theme::Theme;

const ACCENT: Look = Look::of(Ink::Accent);
const WARN: Look = Look::of(Ink::Warn);

/// Most rows of what is said about an item, below the tree.
const ABOUT: usize = 14;

/// What is being written, on the line at the bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
enum What {
    /// The title of a new one, and after that when it is done. `within` puts it into the item that
    /// is chosen.
    New {
        within: bool,
        title: Option<String>,
    },
    Say,
    Title,
    DoneWhen,
    Notes,
    Link,
    Waits,
}

struct Typing {
    what: What,
    editor: Editor,
}

/// Items that a chat proposed, until the person has dealt with them.
struct Offer {
    session: String,
    parent: u64,
    /// How deep each is, what it says without those in it, and whether it is wanted.
    rows: Vec<(usize, TodoNew, bool)>,
    at: usize,
}

impl Offer {
    fn new(session: &str, parent: u64, items: &[TodoNew]) -> Self {
        fn put(rows: &mut Vec<(usize, TodoNew, bool)>, deep: usize, items: &[TodoNew]) {
            for i in items {
                let one = TodoNew {
                    items: Vec::new(),
                    ..i.clone()
                };
                rows.push((deep, one, true));
                put(rows, deep + 1, &i.items);
            }
        }
        let mut rows = Vec::new();
        put(&mut rows, 0, items);
        Self {
            session: session.to_owned(),
            parent,
            rows,
            at: 0,
        }
    }

    /// Where those end that are in the one in view.
    fn end(&self) -> usize {
        let deep = self.rows.get(self.at).map_or(0, |r| r.0);
        let more = self.rows.iter().skip(self.at + 1);
        self.at + 1 + more.take_while(|r| r.0 > deep).count()
    }

    fn turn(&mut self) {
        let (at, end) = (self.at, self.end());
        let on = !self.rows[at].2;
        self.rows[at..end].iter_mut().for_each(|r| r.2 = on);
        // It can't be added without what it is in.
        if on {
            let mut deep = self.rows[at].0;
            for r in self.rows[..at].iter_mut().rev() {
                if r.0 < deep {
                    (deep, r.2) = (r.0, true);
                }
            }
        }
    }

    /// Those that are wanted, each with what is in it.
    fn wanted(&self) -> Vec<TodoNew> {
        fn take(rows: &mut std::slice::Iter<(usize, TodoNew, bool)>, deep: usize) -> Vec<TodoNew> {
            let mut out: Vec<TodoNew> = Vec::new();
            while let Some((d, new, on)) = rows.as_slice().first() {
                if *d < deep {
                    break;
                }
                rows.next();
                let items = take(rows, deep + 1);
                if *on {
                    out.push(TodoNew {
                        items,
                        ..new.clone()
                    });
                }
            }
            out
        }
        take(&mut self.rows.iter(), 0)
    }
}

/// What a key wants of the window around the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Went {
    Nowhere,
    /// To the chat of this item.
    Chat(u64),
}

#[derive(Default)]
pub(crate) struct List {
    pub todos: Todos,
    pub open: bool,
    /// What the item says shows below the tree.
    words: bool,
    keys: bool,
    /// How far it is thought out is being picked.
    marks: bool,
    /// The item that goes when the key is pressed again.
    sure: u64,
    typing: Option<Typing>,
    offer: Option<Offer>,
    /// The first row in view, and where the rows begin.
    top: usize,
    from: usize,
    rows: usize,
}

/// The keys, the first ones on the line at the bottom and all of them with `?`.
const KEYS: [(&str, &str); 21] = [
    ("enter", "chat"),
    ("space", "its words"),
    ("a", "add"),
    ("e", "edit"),
    ("d", "define"),
    ("r", "run"),
    ("p", "pause all"),
    ("s", "stop this one"),
    ("y", "it's done"),
    ("?", "all keys"),
    ("esc", "back"),
    ("n", "the next that needs you"),
    ("w", "write to its agent"),
    ("R", "run only this one"),
    ("+ -", "how many at once"),
    ("shift-↑ ↓", "move it"),
    ("shift-← →", "out of or into the one above"),
    ("b", "it waits for something, or no more"),
    ("l", "attach a link or a file"),
    ("x", "drop it, or take it up again"),
    ("delete", "take it off the list"),
];
/// How many of them stand on the line at the bottom.
const FIRST: usize = 11;

fn key_line(keys: &[(&str, &str)], width: usize) -> Line {
    let mut l = Line::default();
    for (key, does) in keys {
        if l.width() + key.chars().count() + does.len() + 1 > width {
            break;
        }
        l.add(*key, ACCENT);
        l.add(format!(" {does}   "), QUIET);
    }
    l
}

/// Those that there is room for, and always how to see them all and to leave.
fn first_keys(width: usize) -> Line {
    let (most, last) = KEYS[..FIRST].split_at(FIRST - 2);
    let mut end = key_line(last, width);
    let mut l = key_line(most, width.saturating_sub(end.width()));
    l.spans.append(&mut end.spans);
    l
}

impl List {
    /// A chat proposed these; none if that is dealt with.
    pub fn offered(&mut self, session: &str, parent: u64, items: &[TodoNew]) {
        if !items.is_empty() {
            self.offer = Some(Offer::new(session, parent, items));
        } else if self.offer.as_ref().is_some_and(|o| o.session == session) {
            self.offer = None;
        }
    }

    /// The items that the chat in view proposed and that nobody has dealt with.
    pub fn offers(&self, session: &str) -> usize {
        let of = self.offer.as_ref().filter(|o| o.session == session);
        of.map_or(0, |o| o.rows.len())
    }

    fn write(&mut self, what: What, text: &str) {
        let mut editor = Editor::default();
        editor.set(text);
        self.typing = Some(Typing { what, editor });
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(t) = &mut self.typing {
            t.editor.insert(text.trim_end());
        }
    }

    pub fn mouse(&mut self, m: MouseEvent) {
        match m.kind {
            MouseEventKind::ScrollUp => self.go(true),
            MouseEventKind::ScrollDown => self.go(false),
            MouseEventKind::Down(_) => {
                let row = usize::from(m.row).checked_sub(self.from);
                let row = row.filter(|r| *r < self.rows).map(|r| r + self.top);
                if self.offer.is_none()
                    && let Some(id) = row.and_then(|r| self.todos.rows().get(r).map(|i| i.id))
                {
                    self.todos.at = id;
                }
            }
            _ => {}
        }
    }

    fn go(&mut self, up: bool) {
        match &mut self.offer {
            Some(o) if up => o.at = o.at.saturating_sub(1),
            Some(o) => o.at = (o.at + 1).min(o.rows.len().saturating_sub(1)),
            None => self.todos.step(up),
        }
    }

    pub fn key(&mut self, k: KeyEvent) -> Went {
        if k.kind == KeyEventKind::Release {
            return Went::Nowhere;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if self.typing.is_some() {
            self.type_key(k, ctrl);
            return Went::Nowhere;
        }
        if ctrl {
            if k.code == KeyCode::Char('c') {
                self.open = false;
            }
            return Went::Nowhere;
        }
        if self.offer.is_some() {
            self.offer_key(k);
            return Went::Nowhere;
        }
        let sure = std::mem::take(&mut self.sure);
        if std::mem::take(&mut self.marks) && self.mark_key(k) {
            return Went::Nowhere;
        }
        self.todos.wrong.clear();
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let t = &mut self.todos;
        let id = t.at;
        let Some(i) = t.chosen().cloned() else {
            match k.code {
                KeyCode::Char('a') => self.write(
                    What::New {
                        within: false,
                        title: None,
                    },
                    "",
                ),
                KeyCode::Esc | KeyCode::Char('q') => self.open = false,
                _ => {}
            }
            return Went::Nowhere;
        };
        match k.code {
            KeyCode::Up if shift => t.shift(true),
            KeyCode::Down if shift => t.shift(false),
            KeyCode::Left if shift => t.nest(false),
            KeyCode::Right if shift => t.nest(true),
            KeyCode::Up => t.step(true),
            KeyCode::Down => t.step(false),
            KeyCode::Left => t.fold(true),
            KeyCode::Right => t.fold(false),
            KeyCode::PageUp => (0..10).for_each(|_| t.step(true)),
            KeyCode::PageDown => (0..10).for_each(|_| t.step(false)),
            KeyCode::Enter => return Went::Chat(id),
            KeyCode::Char(' ') => self.words = !self.words,
            KeyCode::Char('?') => self.keys = !self.keys,
            KeyCode::Char('n') => t.next_ask(),
            KeyCode::Char('a') => {
                let new = What::New {
                    within: i.mark == Mark::Incomplete || t.has_children(id),
                    title: None,
                };
                self.write(new, "");
            }
            KeyCode::Char('e') => self.write(What::Title, &i.title),
            KeyCode::Char('d') => self.marks = true,
            KeyCode::Char('r') => t.run(false),
            KeyCode::Char('R') => t.run(true),
            KeyCode::Char('p') => t.pause(),
            KeyCode::Char('s') => t.stop_one(),
            KeyCode::Char('+' | '=') => t.at_once(true),
            KeyCode::Char('-') => t.at_once(false),
            KeyCode::Char('y') => t.change(&TodoChange::Agree { id }),
            KeyCode::Char('w') => self.write(What::Say, ""),
            KeyCode::Char('l') => self.write(What::Link, ""),
            KeyCode::Char('b') if i.progress == Progress::Blocked => {
                t.change(&TodoChange::Unblock { id });
            }
            KeyCode::Char('b') => self.write(What::Waits, ""),
            KeyCode::Char('x') if i.progress.over() => t.change(&TodoChange::Reopen { id }),
            KeyCode::Char('x') => t.change(&TodoChange::Drop { id }),
            KeyCode::Delete | KeyCode::Backspace if sure == id => {
                t.change(&TodoChange::Remove { id });
            }
            KeyCode::Delete | KeyCode::Backspace => self.sure = id,
            KeyCode::Char(c @ '1'..='9') => {
                let n = c as usize - '1' as usize;
                let r = t.wants().and_then(|w| w.replies.into_iter().nth(n));
                match r {
                    Some((_, Reply::Write)) => self.write(What::Say, ""),
                    Some((_, r)) => t.reply(r),
                    None => {}
                }
            }
            KeyCode::Esc if self.keys || self.words => (self.keys, self.words) = (false, false),
            KeyCode::Esc | KeyCode::Char('q') => self.open = false,
            _ => {}
        }
        Went::Nowhere
    }

    fn mark_key(&mut self, k: KeyEvent) -> bool {
        let KeyCode::Char(c @ '1'..='4') = k.code else {
            return k.code == KeyCode::Esc;
        };
        let (mark, within) = match c {
            '1' => (Mark::Ready, false),
            '2' => (Mark::Draft, false),
            '3' => (Mark::Incomplete, false),
            _ => (Mark::Ready, true),
        };
        let id = self.todos.at;
        self.todos.change(&TodoChange::Mark { id, mark, within });
        true
    }

    fn type_key(&mut self, k: KeyEvent, ctrl: bool) {
        let Some(t) = &mut self.typing else { return };
        let e = &mut t.editor;
        match k.code {
            KeyCode::Esc => self.typing = None,
            KeyCode::Char('c') if ctrl => self.typing = None,
            KeyCode::Enter => self.typed(),
            KeyCode::Tab => {
                if let What::New { within, .. } = &mut t.what {
                    *within = !*within;
                }
            }
            KeyCode::Backspace => e.backspace(),
            KeyCode::Delete => e.delete(),
            KeyCode::Left => e.left(),
            KeyCode::Right => e.right(),
            KeyCode::Home => e.home(),
            KeyCode::End => e.end(),
            KeyCode::Char('a') if ctrl => e.home(),
            KeyCode::Char('e') if ctrl => e.end(),
            KeyCode::Char('u') if ctrl => e.cut_to_start(),
            KeyCode::Char('k') if ctrl => e.cut_to_end(),
            KeyCode::Char('w') if ctrl => e.cut_word(),
            KeyCode::Char('j') if ctrl => e.insert("\n"),
            KeyCode::Char(c) if !ctrl => e.insert(c.encode_utf8(&mut [0; 4])),
            _ => {}
        }
    }

    /// Enter on the line at the bottom.
    fn typed(&mut self) {
        let Some(Typing { what, editor }) = self.typing.take() else {
            return;
        };
        let text = editor.text().trim().to_owned();
        if self.offer.is_some() {
            return self.offer_typed(what, text);
        }
        let id = self.todos.at;
        let i = self.todos.chosen().cloned().unwrap_or_default();
        let mut edit = |title, done_when, notes| {
            self.todos.change(&TodoChange::Edit {
                id,
                title,
                done_when,
                notes,
            });
        };
        match what {
            What::New { title: None, .. } if text.is_empty() => {}
            What::New {
                within,
                title: None,
            } => self.write(
                What::New {
                    within,
                    title: Some(text),
                },
                "",
            ),
            What::New {
                within,
                title: Some(title),
            } => self.todos.add(&title, &text, within),
            What::Say if text.is_empty() => {}
            What::Say => self.todos.say(&text),
            // One after the other: Enter goes on to the next, and Esc leaves the rest as it is.
            What::Title => {
                if text != i.title && !text.is_empty() {
                    edit(Some(text), None, None);
                }
                self.write(What::DoneWhen, &i.done_when);
            }
            What::DoneWhen => {
                if text != i.done_when {
                    edit(None, Some(text), None);
                }
                self.write(What::Notes, &i.notes);
            }
            What::Notes => {
                if text != i.notes {
                    edit(None, None, Some(text));
                }
            }
            What::Link => self.todos.change(&TodoChange::Attach { id, target: text }),
            What::Waits => {
                // An item goes by its title.
                let same = |i: &&cheaphand_protocol::TodoItem| i.title.eq_ignore_ascii_case(&text);
                let on = self.todos.tree.items.iter().find(same).map_or(0, |i| i.id);
                let why = if on == 0 { text } else { String::new() };
                self.todos.change(&TodoChange::Block { id, on, why });
            }
        }
    }

    // ------------------------------------------------------------ what a chat proposed

    fn offer_key(&mut self, k: KeyEvent) {
        let Some(o) = &mut self.offer else { return };
        let Some(row) = o.rows.get(o.at).cloned() else {
            return;
        };
        match k.code {
            KeyCode::Up | KeyCode::Down => self.go(k.code == KeyCode::Up),
            KeyCode::Char(' ') => o.turn(),
            KeyCode::Char('d') => {
                o.rows[o.at].1.mark = match row.1.mark {
                    Mark::Ready => Mark::Draft,
                    Mark::Draft | Mark::Incomplete => Mark::Ready,
                }
            }
            KeyCode::Char('e') => self.write(What::Title, &row.1.title),
            KeyCode::Enter | KeyCode::Char('x') => {
                let items = if k.code == KeyCode::Enter {
                    o.wanted()
                } else {
                    Vec::new()
                };
                let c = TodoChange::Add {
                    parent: o.parent,
                    before: 0,
                    items,
                    session: o.session.clone(),
                };
                self.todos.change(&c);
            }
            KeyCode::Esc | KeyCode::Char('q') => self.open = false,
            _ => {}
        }
    }

    fn offer_typed(&mut self, what: What, text: String) {
        let Some(o) = &mut self.offer else { return };
        let Some((_, new, _)) = o.rows.get_mut(o.at) else {
            return;
        };
        let next = match what {
            What::Title => {
                if !text.is_empty() {
                    new.title = text;
                }
                (What::DoneWhen, new.done_when.clone())
            }
            What::DoneWhen => {
                new.done_when = text;
                (What::Notes, new.notes.clone())
            }
            _ => {
                new.notes = text;
                return;
            }
        };
        self.write(next.0, &next.1);
    }

    // ------------------------------------------------------------ drawing

    pub fn draw(&mut self, buf: &mut Buffer, theme: &Theme) -> Option<Position> {
        let area = buf.area;
        let (width, height) = (area.width as usize, area.height as usize);
        let inner = width.saturating_sub(4);
        let put = |buf: &mut Buffer, y: usize, l: &Line| {
            if y >= height {
                return;
            }
            let mut x = area.x;
            for s in &l.spans {
                let left = area.right().saturating_sub(x) as usize;
                (x, _) = buf.set_stringn(x, area.y + y as u16, &s.text, left, theme.style(s.look));
            }
        };
        let mut head = Line::of("  Todo", TEXT.bold());
        let line = match &self.offer {
            Some(o) => {
                let into = self.todos.tree.get(o.parent);
                let into = into.map(|i| format!(", for \"{}\"", clean(&i.title)));
                format!("proposed in the chat{}", into.unwrap_or_default())
            }
            None => self.todos.headline(),
        };
        head.add(format!("   {}", fit(&line, inner.saturating_sub(7))), QUIET);
        put(buf, 0, &head);

        let below = self.about(inner);
        let below: Vec<_> = below.into_iter().take(height.saturating_sub(6)).collect();
        let foot = height.saturating_sub(1);
        let above = foot.saturating_sub(below.len() + 1);
        self.from = 2;
        self.rows = above.saturating_sub(self.from);
        let (rows, at) = if let Some(o) = &self.offer {
            (o.rows.iter().map(offer_line).collect(), o.at)
        } else {
            self.tree_lines()
        };
        self.top = self.top.min(at);
        if at >= self.top + self.rows {
            self.top = at + 1 - self.rows.max(1);
        }
        self.top = self.top.min(rows.len().saturating_sub(self.rows));
        for (n, (left, right)) in rows.iter().enumerate().skip(self.top).take(self.rows) {
            put(
                buf,
                self.from + n - self.top,
                &row(left, right, width, n == at),
            );
        }
        if rows.is_empty() && self.todos.known {
            let text = "Nothing is on it yet. a adds something that agents are to do.";
            put(buf, 2, &Line::of(format!("  {text}"), QUIET));
        }
        for (n, l) in below.iter().enumerate() {
            put(buf, above + n, &l.clone().after("  ", TEXT));
        }
        self.foot(buf, foot, inner, &put)
    }

    fn tree_lines(&self) -> (Vec<(Line, Line)>, usize) {
        let t = &self.todos;
        let mut at = 0;
        let mut out = Vec::new();
        for (n, i) in t.rows().into_iter().enumerate() {
            if i.id == t.at {
                at = n;
            }
            let (facts, tone) = facts_of(&t.tree, i);
            let look = match tone {
                Tone::Quiet => QUIET,
                Tone::Busy | Tone::Open => ACCENT,
                Tone::Asks => WARN,
                Tone::Good => Look::of(Ink::Ok),
            };
            let mut l = Line::of("   ".repeat(t.tree.depth(i.id)), TEXT);
            let sign = match t.has_children(i.id) {
                true if t.is_folded(i.id) => '▸',
                true if i.progress == Progress::Open => '▾',
                _ => sign_of(i),
            };
            let sign_look = if tone == Tone::Open { QUIET } else { look };
            l.add(format!("{sign} "), sign_look);
            let title = if i.progress.over() { QUIET } else { TEXT };
            l.add(clean(&i.title), title);
            out.push((l, Line::of(clean(&facts), look)));
        }
        (out, at)
    }

    /// What stands between the tree and the last line.
    fn about(&self, width: usize) -> Vec<Line> {
        let mut out = Vec::new();
        let say = |head: &str, text: &str, look: Look, out: &mut Vec<Line>| {
            let mut lines = wrap(format!("{head} {text}").trim_end(), width, TEXT);
            if let Some(first) = lines.first_mut() {
                let [_, mut a, b] = first.cut(0, width_of(head));
                a.spans.iter_mut().for_each(|s| s.look = look);
                a.spans.extend(b.spans);
                *first = a;
            }
            out.extend(lines);
        };
        if !self.todos.wrong.is_empty() {
            say(&self.todos.wrong, "", Look::of(Ink::Danger), &mut out);
        }
        if let Some(o) = &self.offer {
            if let Some((_, n, _)) = o.rows.get(o.at) {
                if !n.done_when.is_empty() {
                    say("Done when", &n.done_when, QUIET, &mut out);
                }
                if !n.notes.is_empty() {
                    say("Notes", &n.notes, QUIET, &mut out);
                }
            }
        } else if self.keys {
            let mut rest = &KEYS[..];
            while !rest.is_empty() {
                let l = key_line(rest, width);
                // Each key is two pieces of the line.
                let n = (l.spans.len() / 2).max(1);
                rest = &rest[n.min(rest.len())..];
                out.push(l);
            }
        } else if self.marks {
            let marks = Mark::ALL.map(|m| (m.label(), m.about()));
            for (n, (label, about)) in marks.into_iter().enumerate() {
                let mut l = Line::of(format!("{} ", n + 1), ACCENT);
                l.add(label, TEXT);
                l.add(format!("  {about}"), QUIET);
                out.push(l);
            }
            if self.todos.has_children(self.todos.at) {
                let mut l = Line::of("4 ", ACCENT);
                l.add("Ready, with all that is in it", TEXT);
                out.push(l);
            }
        } else {
            if self.words {
                let i = self.todos.chosen();
                say(i.map_or("", |i| &i.title), "", TEXT.bold(), &mut out);
                for (what, text) in self.todos.words() {
                    say(what, &text, QUIET, &mut out);
                }
            }
            if let Some(w) = self.todos.wants() {
                say(&clean(&w.head), &w.text, WARN, &mut out);
                let mut l = Line::default();
                for (n, (label, _)) in w.replies.iter().enumerate() {
                    let label = fit(&clean(label), width.saturating_sub(3));
                    if l.width() + label.chars().count() + 2 > width {
                        out.push(std::mem::take(&mut l));
                    }
                    l.add(format!("{} ", n + 1), ACCENT);
                    l.add(format!("{label}   "), TEXT);
                }
                out.push(l);
            }
        }
        if out.len() > ABOUT {
            out.truncate(ABOUT);
            out.push(Line::of("…", FAINT));
        }
        if !out.is_empty() {
            out.insert(0, Line::of("─".repeat(width), FAINT));
        }
        out
    }

    /// The last line: what is being written, or the keys.
    fn foot(
        &self,
        buf: &mut Buffer,
        y: usize,
        width: usize,
        put: &dyn Fn(&mut Buffer, usize, &Line),
    ) -> Option<Position> {
        let Some(t) = &self.typing else {
            let l = if self.sure != 0 {
                Line::of(
                    "Delete again takes it off the list, with all that is in it. Chats and folders stay.",
                    WARN,
                )
            } else if self.offer.is_some() {
                let keys = [
                    ("enter", "adds those with ✓"),
                    ("space", "in or out"),
                    ("e", "edit"),
                    ("d", "draft or ready"),
                    ("x", "none of them"),
                    ("esc", "later"),
                ];
                key_line(&keys, width)
            } else {
                first_keys(width)
            };
            put(buf, y, &l.after("  ", TEXT));
            return None;
        };
        let name = |id: u64| {
            let i = self.todos.tree.get(id);
            i.map(|i| format!(" in \"{}\"", fit(&clean(&i.title), 30)))
                .unwrap_or_default()
        };
        let (label, hint) = match &t.what {
            What::New { within, title } => {
                let i = self.todos.chosen();
                let into = i.map_or(0, |i| if *within { i.id } else { i.parent });
                let hint = match (title.is_some(), i.is_some()) {
                    (true, _) => "or nothing yet",
                    (false, true) => "Tab: beside it or in it",
                    (false, false) => "",
                };
                let label = if title.is_some() {
                    "Done when".to_owned()
                } else {
                    format!("New{}", name(into))
                };
                (label, hint)
            }
            What::Say => ("Say to it".to_owned(), ""),
            What::Title => ("Title".to_owned(), "Enter: done when"),
            What::DoneWhen => ("Done when".to_owned(), "Enter: notes"),
            What::Notes => ("Notes".to_owned(), ""),
            What::Link => ("Attach".to_owned(), "an address, or the path of a file"),
            What::Waits => (
                "Waits for".to_owned(),
                "the title of an item, or anything else",
            ),
        };
        let mut l = Line::of(format!("  {label}: "), ACCENT);
        let from = l.width();
        let room = (width + 2).saturating_sub(from + 1);
        let shown = |s: &str| clean(&s.replace('\n', "↵")).into_owned();
        let text = shown(t.editor.text());
        let before = shown(&t.editor.text()[..t.editor.caret()]);
        let caret = width_of(&before);
        // The end of a long one stays in view.
        let skip = caret.saturating_sub(room);
        let [_, view, _] = Line::of(text.clone(), TEXT).cut(skip, skip + room);
        l.spans.extend(view.spans);
        if text.is_empty() {
            l.add(fit(hint, room), FAINT);
        } else if l.width() + hint.len() + 4 < width {
            l.add(format!("   {hint}"), FAINT);
        }
        put(buf, y, &l);
        Some(Position {
            x: (from + caret - skip) as u16,
            y: y as u16,
        })
    }
}

fn offer_line((deep, new, on): &(usize, TodoNew, bool)) -> (Line, Line) {
    let mut l = Line::of("   ".repeat(*deep), TEXT);
    let (sign, look) = if *on {
        ("✓ ", Look::of(Ink::Ok))
    } else {
        ("  ", FAINT)
    };
    l.add(sign, look);
    l.add(clean(&new.title), if *on { TEXT } else { FAINT });
    let mark = new.mark.label().to_lowercase();
    (l, Line::of(mark, QUIET))
}

/// What is on the left and on the right of a row, across all of it if it is chosen.
fn row(left: &Line, right: &Line, width: usize, chosen: bool) -> Line {
    let inner = width.saturating_sub(4);
    let end = right.width().min(inner * 2 / 3);
    let [_, right, _] = right.cut(0, end);
    let room = inner.saturating_sub(end + 2);
    let mut l = left.clone();
    if l.width() > room {
        let [_, cut, _] = l.cut(0, room.saturating_sub(1));
        l = cut;
        l.add("…", FAINT);
    }
    l.add(" ".repeat(inner.saturating_sub(l.width() + end)), TEXT);
    l.spans.extend(right.spans);
    let mut l = l.after(" ", TEXT);
    l.add(" ", TEXT);
    if chosen {
        for s in &mut l.spans {
            s.look = Look {
                reverse: true,
                ..TEXT
            };
        }
    }
    l.after(" ", TEXT)
}

#[cfg(test)]
mod tests {
    use cheaphand_view::Ask;
    use ratatui_core::layout::Rect;
    use serde_json::{Value, json};

    use super::*;

    fn list() -> List {
        let mut l = List {
            open: true,
            ..List::default()
        };
        let items = json!([
            {"id": 1, "title": "Open the shop", "mark": "incomplete"},
            {"id": 2, "parent": 1, "title": "Coupon codes", "progress": "working",
             "steps": [{"text": "a", "done": true}, {"text": "b"}]},
            {"id": 3, "parent": 1, "title": "Refunds", "progress": "needs_you",
             "done_when": "money goes back", "ask":
             {"kind": "question", "id": "q", "text": "How long?", "choices": ["14 days", "30 days"]}},
            {"id": 4, "parent": 1, "title": "Pay by card", "progress": "done", "why": "It is in"},
            {"id": 5, "title": "Other countries", "mark": "draft"},
        ]);
        l.todos
            .answered(Ok(json!({"rev": 1, "running": true, "items": items})));
        l
    }

    fn shown(l: &mut List, width: u16, height: u16) -> String {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        l.draw(&mut buf, &Theme::plain());
        let cells = buf.content.chunks(width as usize);
        let rows = cells.map(|r| r.iter().map(|c| c.symbol()).collect::<String>());
        rows.map(|r| r.trim_end().to_owned() + "\n").collect()
    }

    fn press(l: &mut List, keys: &str) -> Went {
        let mut went = Went::Nowhere;
        for k in keys.split(' ') {
            let (code, m) = match k {
                "enter" => (KeyCode::Enter, KeyModifiers::NONE),
                "esc" => (KeyCode::Esc, KeyModifiers::NONE),
                "tab" => (KeyCode::Tab, KeyModifiers::NONE),
                "down" => (KeyCode::Down, KeyModifiers::NONE),
                "s-up" => (KeyCode::Up, KeyModifiers::SHIFT),
                "space" => (KeyCode::Char(' '), KeyModifiers::NONE),
                "delete" => (KeyCode::Delete, KeyModifiers::NONE),
                word => {
                    if l.typing.is_some() {
                        l.paste(word);
                    } else {
                        for c in word.chars() {
                            went = l.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
                        }
                    }
                    continue;
                }
            };
            went = l.key(KeyEvent::new(code, m));
        }
        went
    }

    fn asked(l: &mut List) -> Vec<Value> {
        let all = std::mem::take(&mut l.todos.asks);
        let one = |a: Ask| {
            let (name, p) = a.request();
            if p["change"].is_null() {
                json!([name, p])
            } else {
                p["change"].clone()
            }
        };
        all.into_iter().map(one).collect()
    }

    #[test]
    fn the_tree_fills_the_window() {
        let mut l = list();
        press(&mut l, "n");
        assert_eq!(
            shown(&mut l, 72, 14),
            "  Todo   1 working, 1 needs you

  ▾ Open the shop                         incomplete spec, 1 of 3 done
     ● Coupon codes                               working, step 2 of 2
     ? Refunds                                               needs you
     ✓ Pay by card                                                done
  ◌ Other countries                                              draft


  ────────────────────────────────────────────────────────────────────
  Refunds asks: How long?
  1 14 days   2 30 days   3 write something else

  enter chat   space its words   a add   ? all keys   esc back
"
        );
        press(&mut l, "2");
        assert_eq!(
            asked(&mut l),
            [json!(["todo.say", {"id": 3, "text": "30 days"}])]
        );
        // A small window keeps the line that is chosen.
        assert!(shown(&mut l, 40, 7).contains("? Refunds"));
        shown(&mut l, 5, 3);
        press(&mut l, "space");
        assert!(shown(&mut l, 72, 16).contains("Done when money goes back"));
        assert_eq!(press(&mut l, "enter"), Went::Chat(3));
        press(&mut l, "esc esc");
        assert!(!l.open);
    }

    #[test]
    fn the_keys_say_what_is_done() {
        let mut l = list();
        // It is incomplete, so a new one goes into it; Tab says otherwise.
        press(&mut l, "a Mail");
        assert!(shown(&mut l, 72, 10).contains("New in \"Open the shop\": Mail"));
        press(&mut l, "tab enter works enter");
        assert_eq!(
            asked(&mut l),
            [json!({"do": "add", "parent": 0, "before": 5, "items":
                [{"title": "Mail", "done_when": "works", "mark": "ready"}]})]
        );
        press(&mut l, "e !");
        press(&mut l, "enter always enter");
        press(&mut l, "esc");
        assert_eq!(
            asked(&mut l),
            [
                json!({"do": "edit", "id": 1, "title": "Open the shop!"}),
                json!({"do": "edit", "id": 1, "done_when": "always"})
            ]
        );
        press(&mut l, "d");
        assert!(shown(&mut l, 72, 14).contains("4 Ready, with all that is in it"));
        press(&mut l, "4");
        assert_eq!(
            asked(&mut l),
            [json!({"do": "mark", "id": 1, "mark": "ready", "within": true})]
        );
        press(&mut l, "down b refunds enter");
        assert_eq!(
            asked(&mut l),
            [json!({"do": "block", "id": 2, "on": 3, "why": ""})]
        );
        press(&mut l, "delete");
        assert!(asked(&mut l).is_empty());
        assert!(shown(&mut l, 100, 14).contains("Delete again"));
        press(&mut l, "delete r p s y x");
        let all = asked(&mut l);
        assert_eq!(all[0], json!({"do": "remove", "id": 2}));
        assert_eq!(all.len(), 6);
    }

    #[test]
    fn what_is_proposed_is_looked_through_before_it_is_added() {
        let mut l = list();
        let items: Vec<TodoNew> = serde_json::from_value(json!([
            {"title": "One", "items": [{"title": "Part"}, {"title": "Other part"}]},
            {"title": "Two", "done_when": "x"},
        ]))
        .unwrap();
        l.offered("s", 1, &items);
        assert_eq!((l.offers("s"), l.offers("t")), (4, 0));
        let text = shown(&mut l, 72, 12);
        assert!(text.contains("proposed in the chat, for \"Open the shop\""));
        assert!(text.contains("     ✓ Part"), "{text}");
        // One of them is out, and one is a draft with another name.
        press(&mut l, "down space down d e s enter");
        press(&mut l, "esc enter");
        assert_eq!(
            asked(&mut l),
            [
                json!({"do": "add", "parent": 1, "before": 0, "session": "s", "items": [
                    {"title": "One", "mark": "ready", "items": [{"title": "Other parts", "mark": "draft"}]},
                    {"title": "Two", "done_when": "x", "mark": "ready"},
                ]})
            ]
        );
        l.offered("t", 0, &[]);
        assert_eq!(l.offers("s"), 4, "that was another chat");
        l.offered("s", 0, &[]);
        assert_eq!(l.offers("s"), 0);
    }
}
