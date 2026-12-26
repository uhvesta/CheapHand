//! What is typed outside a chat: a new title, what done means, what is missing, an answer.

use cheaphand_protocol::ItemChange;
use cheaphand_view::todo::TodoAsk;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::page::{ACCENT, Page, framed};
use super::{Planner, View};
use crate::editor::Editor;
use crate::line::{FAINT, Line, TEXT};

/// Most rows of it.
const ROWS: usize = 6;

/// What it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Of {
    /// A new item behind another one, or as the last one under it. With 0 it is the last of all.
    Add {
        by: u64,
        under: bool,
    },
    Title(u64),
    /// Once that is said the item may be ready.
    Outcome {
        id: u64,
        ready: bool,
    },
    NotYet(u64),
    Answer {
        session: String,
        question: String,
    },
    /// A line of the proposal.
    Part(usize),
}

pub(super) struct Entry {
    pub of: Of,
    pub editor: Editor,
    /// How wide it was drawn last.
    pub width: usize,
}

impl Entry {
    pub fn new(of: Of, text: &str) -> Self {
        let mut editor = Editor::default();
        editor.set(text);
        Self {
            of,
            editor,
            width: 60,
        }
    }

    /// It has one line only.
    pub fn is_title(&self) -> bool {
        matches!(self.of, Of::Add { .. } | Of::Title(_))
    }

    pub fn insert(&mut self, text: &str) {
        if self.is_title() {
            let text: Vec<_> = text.lines().collect();
            self.editor.insert(&text.join(" "));
        } else {
            self.editor.insert(text);
        }
    }

    fn asks(&self) -> &'static str {
        match self.of {
            Of::Add { .. } | Of::Title(_) => "Title",
            Of::Outcome { ready: true, .. } => "Say what done means first",
            Of::Outcome { .. } => "Done when",
            Of::NotYet(_) => "What is missing?",
            Of::Answer { .. } => "Your answer",
            Of::Part(_) => "Its title, and from the next line on what done means",
        }
    }

    /// The box it is typed in, and where in it the caret is.
    pub fn draw(&mut self, width: usize) -> (Page, (usize, usize)) {
        self.width = width.saturating_sub(5).max(1);
        let (rows, row, col) = self.editor.view(self.width, &[]);
        let from = (row + 1).saturating_sub(ROWS);
        let mut p = Page::default();
        p.lines.push(Line::of(self.asks(), ACCENT));
        p.lines.extend(rows.into_iter().skip(from).take(ROWS));
        (framed(p, width, ACCENT), (row - from + 2, col + 2))
    }

    /// A key that only changes the text.
    fn edit(&mut self, k: KeyEvent) {
        let e = &mut self.editor;
        let far = k
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match k.code {
            KeyCode::Backspace if far => e.delete_word_left(),
            KeyCode::Backspace => e.backspace(),
            KeyCode::Delete => e.delete(),
            KeyCode::Left if far => e.word_left(),
            KeyCode::Right if far => e.word_right(),
            KeyCode::Left => e.left(),
            KeyCode::Right => e.right(),
            KeyCode::Home => e.home(),
            KeyCode::End => e.end(),
            KeyCode::Up | KeyCode::Down => {
                e.vertical(k.code == KeyCode::Up, self.width);
            }
            KeyCode::Char('a') if far => e.home(),
            KeyCode::Char('e') if far => e.end(),
            KeyCode::Char('u') if far => e.cut_to_start(),
            KeyCode::Char('k') if far => e.cut_to_end(),
            KeyCode::Char('w') if far => e.cut_word(),
            KeyCode::Char('y') if far => e.put_back(),
            KeyCode::Char(c) if !far => e.insert(c.encode_utf8(&mut [0; 4])),
            _ => {}
        }
    }
}

impl Planner {
    pub(super) fn entry_key(&mut self, k: KeyEvent) {
        let Some(e) = &mut self.entry else { return };
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let new_line = k.code == KeyCode::Enter && !k.modifiers.is_empty()
            || ctrl && k.code == KeyCode::Char('j');
        match k.code {
            KeyCode::Esc => self.entry = None,
            KeyCode::Char('c') if ctrl => self.entry = None,
            _ if new_line && !e.is_title() => e.editor.insert("\n"),
            KeyCode::Enter => self.keep_entry(),
            KeyCode::Tab | KeyCode::BackTab => {
                if let Of::Add { by, under } = &mut e.of {
                    *under = k.code == KeyCode::Tab && *by != 0;
                }
            }
            _ => e.edit(k),
        }
    }

    /// A new item, right under the chosen one if that holds others already, or else beside it.
    pub(super) fn begin_adding(&mut self) {
        let by = self.tree.at;
        let under = self.tree.todo.under(by).next().is_some() && by != 0;
        self.entry = Some(Entry::new(Of::Add { by, under }, ""));
        self.follow = true;
    }

    /// Changes the chosen line of the proposal.
    pub(super) fn edit_part(&mut self) {
        let Some(p) = &self.picks else { return };
        let text = match self.pick_at.checked_sub(usize::from(p.has_own())) {
            None if p.now.title.is_empty() => p.now.outcome.clone(),
            None => format!("{}\n{}", p.now.title, p.now.outcome),
            Some(i) => match p.now.items.get(i) {
                Some(i) => format!("{}\n{}", i.title, i.outcome),
                None => return,
            },
        };
        self.entry = Some(Entry::new(Of::Part(self.pick_at), text.trim_end()));
    }

    fn keep_entry(&mut self) {
        let Some(e) = self.entry.take() else { return };
        let text = e.editor.text().trim().to_owned();
        match e.of {
            Of::Outcome { id, ready } => {
                self.change(id, ItemChange::Outcome { text: text.clone() });
                if ready && !text.is_empty() {
                    self.change(id, ItemChange::Ready { under: false });
                }
            }
            _ if text.is_empty() => {}
            Of::Add { by, under } => {
                let (parent, before) = self.place(by, under);
                self.add(&text, parent, before);
            }
            Of::Title(id) => self.change(id, ItemChange::Title { text }),
            Of::NotYet(id) => {
                self.tree.todo.inbox.retain(|w| w.item != id);
                self.change(id, ItemChange::NotYet { text });
                self.at = self.at.min(self.waiting().saturating_sub(1));
            }
            Of::Answer { session, question } => self.answer_with(TodoAsk::Reply {
                session,
                question,
                text,
            }),
            Of::Part(at) => self.keep_part(at, &text),
        }
    }

    /// Where a new one goes that was begun at `by`: the item it stands under, and the one behind it.
    fn place(&self, by: u64, under: bool) -> (u64, u64) {
        let t = &self.tree.todo;
        if under {
            return (by, 0);
        }
        let parent = t.item(by).map_or(0, |i| i.parent);
        let mut after = t.under(parent).skip_while(|i| i.id != by).skip(1);
        (parent, after.next().map_or(0, |i| i.id))
    }

    fn keep_part(&mut self, at: usize, text: &str) {
        let Some(p) = &mut self.picks else { return };
        let (title, outcome) = text.split_once('\n').unwrap_or((text, ""));
        let (title, outcome) = (title.trim().to_owned(), outcome.trim().to_owned());
        match at.checked_sub(usize::from(p.has_own())) {
            None if p.now.title.is_empty() => text.clone_into(&mut p.now.outcome),
            None => (p.now.title, p.now.outcome) = (title, outcome),
            Some(i) => {
                if let Some(i) = p.now.items.get_mut(i) {
                    (i.title, i.outcome) = (title, outcome);
                }
            }
        }
    }

    /// The box of what is typed, unless it has its place in the tree.
    pub(super) fn draw_entry(&mut self, width: usize) -> Option<(Page, (usize, usize))> {
        let e = self.entry.as_mut()?;
        let in_tree = matches!(e.of, Of::Add { .. }) && self.view == View::Tree;
        (!in_tree).then(|| e.draw(width))
    }

    /// The row in the tree where a new title is typed, and the caret's column.
    pub(super) fn new_row(&mut self, deep: usize, width: usize) -> Option<(Line, usize)> {
        let e = self.entry.as_mut()?;
        let mut l = Line::of(" ".repeat(deep * 2 + 1), TEXT);
        l.add("· ", ACCENT);
        let from = l.width();
        e.width = width.saturating_sub(from + 1).max(1);
        let (rows, row, col) = e.editor.view(e.width, &[]);
        if e.editor.is_empty() {
            l.add("What is there to do?", FAINT);
        } else if let Some(r) = rows.get(row) {
            l.add(r.text(), TEXT);
        }
        Some((l, from + col))
    }
}
