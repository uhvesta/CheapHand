//! What is typed outside a chat: a new title, an intent, what is missing, an answer, and the words
//! that are looked for in the tree.

use cheaphand_protocol::IntentChange;
use cheaphand_view::intents::IntentAsk;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::page::{ACCENT, Page, barred};
use super::{Planner, View};
use crate::editor::Editor;
use crate::line::{FAINT, Line, TEXT};

/// Most rows of it.
const ROWS: usize = 10;

/// What it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Of {
    /// A new one behind the session `by`, or as the last one under it. Without one it is the last
    /// of all.
    Add {
        by: String,
        under: bool,
    },
    Title(String),
    /// The intent itself. With `ready` it may begin once that is said.
    Text {
        id: String,
        ready: bool,
    },
    NotYet(String),
    /// The instructions that a session has of its own.
    Prompt(String),
    Answer {
        session: String,
        question: String,
    },
    /// Only the sessions with these words show.
    Find,
}

pub(super) struct Entry {
    pub of: Of,
    pub editor: Editor,
    /// The text that Esc was pressed at, after which another one lets go of it.
    leaves: Option<String>,
    /// How wide it was drawn last.
    pub width: usize,
}

impl Entry {
    pub fn new(of: Of, text: &str) -> Self {
        let mut editor = Editor::default();
        editor.set(text);
        Self {
            of,
            leaves: Some(editor.text().to_owned()),
            editor,
            width: 60,
        }
    }

    /// It has one line only.
    pub fn is_title(&self) -> bool {
        matches!(self.of, Of::Add { .. } | Of::Title(_) | Of::Find)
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
            Of::Add { .. } | Of::Title(_) | Of::Find => "Title",
            Of::Text { ready: true, .. } => "Say what done means first",
            Of::Text { .. } => "Intent",
            Of::NotYet(_) => "What is missing?",
            Of::Prompt(_) => "Its instructions. Without a text they are gone",
            Of::Answer { .. } => "Your answer",
        }
    }

    /// The box it is typed in, and where in it the caret is.
    pub fn draw(&mut self, width: usize) -> (Page, (usize, usize)) {
        self.width = width.saturating_sub(4).max(1);
        let (rows, row, col) = self.editor.view(self.width, &[]);
        let from = (row + 1).saturating_sub(ROWS);
        let mut p = Page::default();
        p.lines.push(Line::of(self.asks(), ACCENT.bold()));
        p.lines.extend(rows.into_iter().skip(from).take(ROWS));
        (barred(p, ACCENT), (row - from + 1, col + 2))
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
        let finds = e.of == Of::Find;
        let new_line = k.code == KeyCode::Enter && !k.modifiers.is_empty()
            || ctrl && k.code == KeyCode::Char('j');
        match k.code {
            KeyCode::Esc => self.leave_entry(),
            KeyCode::Char('c') if ctrl => self.leave_entry(),
            KeyCode::Up | KeyCode::Down if finds => self.step(k.code == KeyCode::Up),
            _ if new_line && !e.is_title() => e.editor.insert("\n"),
            KeyCode::Enter => self.keep_entry(),
            KeyCode::Tab | KeyCode::BackTab => {
                if let Of::Add { by, under } = &mut e.of {
                    *under = k.code == KeyCode::Tab && !by.is_empty();
                }
            }
            _ => {
                e.edit(k);
                self.mind_search();
            }
        }
    }

    /// Nobody loses more than a line by one key.
    fn leave_entry(&mut self) {
        if let Some(e) = self.entry.as_mut().filter(|e| !e.is_title()) {
            let text = e.editor.text().to_owned();
            if !text.trim().is_empty() && e.leaves.as_ref() != Some(&text) {
                e.leaves = Some(text);
                return self.say("Esc again leaves it, and what you wrote is gone.");
            }
        }
        self.end_entry();
    }

    /// Leaves everything as it was before it was typed.
    pub(super) fn end_entry(&mut self) {
        let finds = self.entry.take().is_some_and(|e| e.of == Of::Find);
        if finds {
            // What was found stays chosen, also where it was folded away.
            let at = self.tree.at.clone();
            self.choose(&at);
            self.follow = true;
        }
    }

    /// The words that are looked for in the tree.
    pub(super) fn sought(&self) -> String {
        let e = self.entry.as_ref().filter(|e| e.of == Of::Find);
        e.map_or_else(String::new, |e| e.editor.text().trim().to_lowercase())
    }

    /// Shows what goes with the words that are looked for, and chooses the first of it.
    pub(super) fn mind_search(&mut self) {
        if self.entry.as_ref().is_none_or(|e| e.of != Of::Find) {
            return;
        }
        self.lay();
        let words = self.sought();
        let first = { self.rows.iter() }.position(|r| r.title.to_lowercase().contains(&words));
        if let Some(n) = first {
            self.choose_row(n);
        }
    }

    /// A new one: under the chosen one if that holds others or has no intent itself, and else beside
    /// it. Beside the chat of an intent it is always under that.
    pub(super) fn begin_adding(&mut self) {
        let by = match self.view {
            View::Intent => self.of.clone(),
            _ if self.through => String::new(),
            _ => self.tree.at.clone(),
        };
        let i = self.tree.all.get(&by);
        let holds = i.is_some_and(|i| i.plain) || self.tree.all.under(&by).next().is_some();
        let under = i.is_some() && (holds || self.view == View::Intent);
        self.entry = Some(Entry::new(Of::Add { by, under }, ""));
        self.follow = true;
    }

    fn keep_entry(&mut self) {
        let Some(e) = self.entry.take() else { return };
        let text = e.editor.text().trim().to_owned();
        match e.of {
            Of::Text { id, ready } => {
                self.change(&id, IntentChange::Text { text: text.clone() });
                if ready && !text.is_empty() {
                    self.change(&id, IntentChange::Ready { under: false });
                }
            }
            Of::Prompt(id) => self.keep_prompt(&id, text),
            Of::Find => {
                let at = self.tree.at.clone();
                if self.chosen_row().is_some() {
                    self.open_session(&at);
                }
                self.lay();
            }
            _ if text.is_empty() => {}
            Of::Add { by, under } => {
                let (parent, before) = self.place_for(&by, under);
                self.add(&text, &parent, &before);
            }
            Of::Title(id) => self.change(&id, IntentChange::Title { text }),
            Of::NotYet(id) => {
                self.tree.all.inbox.retain(|w| w.session != id);
                self.change(&id, IntentChange::NotYet { text });
                self.at = self.at.min(self.waiting().saturating_sub(1));
            }
            Of::Answer { session, question } => self.answer_with(IntentAsk::Reply {
                session,
                question,
                text,
            }),
        }
    }

    /// Where a new one goes that was begun at `by`: the session it stands under, and the one behind
    /// it.
    fn place_for(&self, by: &str, under: bool) -> (String, String) {
        let t = &self.tree.all;
        if under || by.is_empty() {
            return (by.to_owned(), String::new());
        }
        let parent = t.get(by).map_or("", |i| &i.parent);
        let mut after = t.under(parent).skip_while(|i| i.id != by).skip(1);
        let before = after.next().map_or("", |i| &i.id);
        (parent.to_owned(), before.to_owned())
    }

    /// The box of what is typed, unless it has its place in the tree.
    pub(super) fn draw_entry(&mut self, width: usize) -> Option<(Page, (usize, usize))> {
        let e = self.entry.as_mut()?;
        let in_tree = match e.of {
            Of::Add { .. } => self.view == View::Tree,
            Of::Find => true,
            _ => false,
        };
        (!in_tree).then(|| e.draw(width))
    }

    /// The line in which a new title or the words to look for are typed, behind `before`, and the
    /// caret's column. While nothing is there it says `asks`.
    pub(super) fn typed_in(
        &mut self,
        mut before: Line,
        asks: &str,
        width: usize,
    ) -> Option<(Line, usize)> {
        let e = self.entry.as_mut()?;
        let from = before.width();
        e.width = width.saturating_sub(from + 1).max(1);
        let (rows, row, col) = e.editor.view(e.width, &[]);
        if e.editor.is_empty() {
            before.add(asks, FAINT);
        } else if let Some(r) = rows.get(row) {
            before.add(r.text(), TEXT);
        }
        Some((before, from + col))
    }
}
