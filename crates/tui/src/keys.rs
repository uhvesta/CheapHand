//! What the keys do.

use std::borrow::Cow;
use std::path::PathBuf;

use cheaphand_view::{Item, Keys, Leaving, Pick, key_items};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::screen::Screen;
use crate::vim::{Vim, Went};

/// The keys, as `/help` tells of them.
const HELP: Keys = &[
    (
        "The message",
        &[
            (
                "Enter",
                "sends; while the model works it waits for its next step, and another one joins it",
            ),
            ("Shift-Enter, Ctrl-J", "starts a new line"),
            ("Ctrl-Q", "sends once the turn is over"),
            (
                "Alt-M, Ctrl-X Ctrl-S",
                "stops the model and sends what is typed and what waits; so does Ctrl-Enter where the terminal tells it from Enter",
            ),
            ("@", "names a file; a picture named that way is sent"),
            (
                "!",
                "at the start runs a shell command that the model sees, and !! one that it doesn't; Esc goes back to messages",
            ),
            (
                "Up, Ctrl-R",
                "takes back what still waits, to change it; then earlier messages, one by one or to search",
            ),
            ("Ctrl-S", "sets the message aside, and brings it back"),
            ("Ctrl-G", "writes in your editor"),
            (
                "Ctrl-V",
                "puts in the picture or files that you copied, as does dropping them here. Most terminals tell nothing of a Command-V with a picture",
            ),
            ("Ctrl-U, Ctrl-K, Ctrl-W", "cut, and Ctrl-Y puts it back"),
            (
                "Tab",
                "opens a long text that you pasted, which is one pill; Backspace takes it out",
            ),
        ],
    ),
    (
        "The turn",
        &[
            (
                "Esc",
                "stops the model, or closes what you opened; twice it goes back to an earlier message",
            ),
            (
                "Shift-Tab",
                "chat, plan or autopilot; at a question about an edit, allows them all",
            ),
            ("Ctrl-P", "what runs without asking"),
            ("Alt-P", "picks the model"),
            (
                "1, 2, 3",
                "answer a question, and so do Up, Down and Enter; Left and Right say for how long, Tab adds words",
            ),
            ("Ctrl-B", "puts the command that runs into the background"),
        ],
    ),
    (
        "The conversation",
        &[
            ("Ctrl-O", "opens everything, or folds it"),
            ("Ctrl-T", "opens the thoughts"),
            (
                "Tab",
                "goes from block to block: Enter opens one, Ctrl-Y copies it",
            ),
            ("Click", "opens a block, and closes it from anywhere in it"),
            ("Ctrl-Y", "copies the last answer"),
            (
                "Drag",
                "copies what you mark; two clicks take a word, three a line",
            ),
            ("Ctrl-F", "finds words"),
            ("PgUp, PgDn, End", "scroll, and go to the bottom"),
        ],
    ),
    (
        "Around",
        &[
            (
                "Ctrl-X G, Ctrl-X L",
                "go to a review or a session, and back to the one before",
            ),
            (
                "Ctrl-X O, Ctrl-X S",
                "go to the side chat and back, and put its last answer into your message; Esc closes it",
            ),
            (
                "Ctrl-X P, Ctrl-X F",
                "show what the agent writes, and go along with it again after scrolling",
            ),
            ("?", "the keys at a glance, while nothing is typed"),
            ("Ctrl-Z", "puts cheaphand aside"),
            ("Ctrl-C twice, Ctrl-D", "leave"),
        ],
    ),
];

/// A key as it is written on the keyboard.
pub(crate) fn named(key: &str, mac: bool) -> Cow<'_, str> {
    if mac && key.contains("Alt") {
        Cow::Owned(key.replace("Alt", "Option"))
    } else {
        Cow::Borrowed(key)
    }
}

pub(crate) fn help(mac: bool) -> Vec<Item> {
    key_items(HELP, |key| named(key, mac).into_owned())
}

/// What a key wants of the program around the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    Nothing,
    /// Draw all of the window anew.
    Repaint,
    /// Stop, until the shell brings this back.
    Suspend,
    /// Open the message in the user's editor.
    Edit,
    /// Take a picture from the clipboard.
    Picture,
    /// Go to the chat beside the session, or back.
    Other,
    /// Put the last answer of that chat into the session's message.
    Over,
    /// Open what goes along with the agent's writing, or close it.
    Pair,
    /// Go along with the agent again.
    Follow,
}

/// How far PageUp and PageDown go in a table.
const PAGE: usize = 10;

impl Screen {
    pub fn paste(&mut self, text: &str) {
        if let Some(m) = &mut self.chat.menu {
            if let Some(s) = m.sought.clone() {
                let one = text.trim().replace("\r\n", " ");
                return m.look_for(s + &one.replace(['\r', '\n'], " "));
            }
            // As with a letter, the list goes.
            if !m.typed {
                self.chat.close_menu();
            }
        }
        let put = self.chat.pasted(text);
        self.editor.insert(&put);
        self.typed();
        if self.chat.pastes().of(put.trim_end()).is_some() {
            self.chat.flash("Tab opens it, Backspace takes it out.");
        }
    }

    /// Files that were copied: pictures so that they are sent along, and of others the path.
    pub fn paste_files(&mut self, files: &[PathBuf]) {
        let put = self.chat.files(files);
        self.editor.insert(&put);
        self.typed();
        if self.chat.pastes().of(put.trim_end()).is_some() {
            self.chat.flash("Backspace takes it out.");
        }
    }

    pub fn key(&mut self, k: KeyEvent) -> Act {
        if k.kind == KeyEventKind::Release {
            return Act::Nothing;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        // The keys go away with the next one, which does what it does unless it only asks that.
        if std::mem::take(&mut self.shows_keys)
            && matches!(k.code, KeyCode::Char('?') | KeyCode::Esc)
        {
            return Act::Nothing;
        }
        if self.chat.opened_paste().is_some() && self.peek_key(k) {
            return Act::Nothing;
        }
        if ctrl && k.code == KeyCode::Char('y') {
            if !self.selects() && self.chat.copy_id() {
                return Act::Nothing;
            }
            // As in a shell it puts back what was cut, where a message is being written.
            let writes = !self.editor.is_empty() || self.just_cut;
            if writes && self.editor.has_cut() && !self.selects() {
                self.editor.put_back();
                self.typed();
            } else {
                self.copy_best();
            }
            return Act::Nothing;
        }
        self.selection = None;
        self.low.clear();
        self.just_cut = ctrl && matches!(k.code, KeyCode::Char('u' | 'k' | 'w'));
        if std::mem::take(&mut self.begun) {
            return self.second_key(k);
        }
        if ctrl && let KeyCode::Char(c) = k.code {
            if self.menu_ctrl(c) {
                return Act::Nothing;
            }
            match c {
                'c' => self.chat.interrupt(),
                'd' if self.chat.form().is_some() && self.chat.answers_now() => {
                    self.chat.decline();
                }
                'd' if self.editor.is_empty() => self.chat.leave(Leaving::Close),
                'f' => self.chat.find(""),
                'o' => self.show_all(),
                't' => {
                    self.opened.clear();
                    self.chat.turn_thoughts(self.whole);
                }
                's' => self.set_aside(),
                'x' => self.begun = true,
                'p' => self.chat.next_permissions(),
                'r' => self.chat.look_through_history(),
                'q' => self.submit(true),
                'b' if self.editor.is_empty() => self.chat.to_background(),
                'l' => return Act::Repaint,
                'z' => return Act::Suspend,
                'g' => return Act::Edit,
                'v' => return Act::Picture,
                _ => {
                    self.edit(k, ctrl, alt);
                }
            }
            return Act::Nothing;
        }
        match k.code {
            KeyCode::Esc if self.leaves_shell() => {
                self.chat.escape();
                return Act::Nothing;
            }
            // In vim's way it leaves the message first.
            KeyCode::Esc
                if (self.editor.is_empty() || self.chat.setting("editor_mode") != "vim")
                    && self.close_opened() =>
            {
                return Act::Nothing;
            }
            KeyCode::PageUp | KeyCode::PageDown
                if self.chat.menu.as_ref().is_none_or(|m| m.table.is_none()) =>
            {
                let page = self.page.saturating_sub(2).max(1);
                self.scroll(page, k.code == KeyCode::PageUp);
                return Act::Nothing;
            }
            KeyCode::BackTab => {
                if !self.chat.answers_now() {
                    self.chat.next_mode();
                } else if !self.chat.turn_page(true) && !self.chat.allow_edits() {
                    self.chat.step_answer(true);
                }
                return Act::Nothing;
            }
            KeyCode::Home if ctrl => {
                self.go_to_begin();
                return Act::Nothing;
            }
            KeyCode::End if ctrl => {
                self.go_to_end();
                return Act::Nothing;
            }
            KeyCode::Char('p') if alt => {
                self.chat.command("model");
                return Act::Nothing;
            }
            KeyCode::Char('m') if alt => {
                self.force();
                return Act::Nothing;
            }
            KeyCode::Enter if ctrl || k.modifiers.contains(KeyModifiers::SUPER) => {
                self.force();
                return Act::Nothing;
            }
            // Option-M and Option-P on a Mac, where the terminal leaves Option to the keyboard.
            KeyCode::Char('µ') if self.mac && self.ends_with_word() => {
                self.force();
                return Act::Nothing;
            }
            KeyCode::Char('π') if self.mac && self.editor.is_empty() => {
                self.chat.command("model");
                return Act::Nothing;
            }
            KeyCode::Up | KeyCode::Down if alt && self.editor.is_empty() => {
                self.step(k.code == KeyCode::Up);
                return Act::Nothing;
            }
            _ => {}
        }
        if self.chat.menu.is_some() && self.menu_key(k) {
            return Act::Nothing;
        }
        if self.chat.answers_now() && !alt && self.answer_key(k) {
            return Act::Nothing;
        }
        if self.editor.is_empty() && !alt && self.empty_key(k) {
            return Act::Nothing;
        }
        if k.code == KeyCode::Tab && self.chat.open_paste_here() {
            return Act::Nothing;
        }
        let vim = self.chat.setting("editor_mode") == "vim" && !self.chat.answers_now();
        if vim && !alt && self.vim_key(k) {
            return Act::Nothing;
        }
        self.edit(k, ctrl, alt);
        Act::Nothing
    }

    /// Whether Escape is for the shell mode, or for a list that is open in it. In vim's way it
    /// leaves the text first.
    fn leaves_shell(&self) -> bool {
        let writes = self.chat.setting("editor_mode") == "vim" && !self.vim.normal;
        self.chat.shell().is_some() && (!writes || self.editor.is_blank())
    }

    /// Whether a sign for a unit has no place at the caret, though it could be meant to send now.
    fn ends_with_word(&self) -> bool {
        let waits = self.chat.busy || !self.chat.line().is_empty();
        let before = self.editor.text()[..self.editor.caret()].chars().last();
        waits && before.is_none_or(|c| c.is_alphabetic() || ".,!?)".contains(c))
    }

    /// The key after Ctrl-X, which some know from their shell and other programs of this kind.
    fn second_key(&mut self, k: KeyEvent) -> Act {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Char('s') if ctrl => self.force(),
            KeyCode::Char('e') => return Act::Edit,
            KeyCode::Char('b') => self.chat.to_background(),
            KeyCode::Char('o') => return Act::Other,
            KeyCode::Char('s') => return Act::Over,
            KeyCode::Char('p') => return Act::Pair,
            KeyCode::Char('f') => return Act::Follow,
            KeyCode::Char('g') => self.chat.command("go"),
            KeyCode::Char('l') => self.chat.command("go -"),
            _ => {}
        }
        Act::Nothing
    }

    /// Puts the message aside for another one, or brings it back.
    fn set_aside(&mut self) {
        let text = self.editor.text().to_owned();
        let back = std::mem::replace(&mut self.aside, text);
        if self.aside.is_empty() && back.is_empty() {
            return;
        }
        self.editor.set(&back);
        self.typed();
        self.chat
            .flash(match (self.aside.is_empty(), back.is_empty()) {
                (false, true) => "Set aside. Ctrl-S brings it back.",
                (false, false) => "Took the other message. Ctrl-S brings this one back.",
                _ => "Here it is again.",
            });
    }

    fn vim_key(&mut self, k: KeyEvent) -> bool {
        match self.vim.key(k, &mut self.editor, self.input.width) {
            Went::Past => return false,
            Went::History { up } => {
                self.chat.recall(up);
            }
            Went::Done => self.typed(),
        }
        true
    }

    /// A key while a pasted text is open. Others close it and do what they always do.
    fn peek_key(&mut self, k: KeyEvent) -> bool {
        if k.modifiers.contains(KeyModifiers::CONTROL) {
            return false;
        }
        let page = self.peek.room.saturating_sub(1).max(1);
        match k.code {
            KeyCode::Up => self.peek.scroll(1, true),
            KeyCode::Down => self.peek.scroll(1, false),
            KeyCode::PageUp => self.peek.scroll(page, true),
            KeyCode::PageDown => self.peek.scroll(page, false),
            KeyCode::Home => self.peek.scroll(usize::MAX, true),
            KeyCode::End => self.peek.scroll(usize::MAX, false),
            KeyCode::Enter => self.chat.put_in(),
            KeyCode::Delete | KeyCode::Backspace => self.chat.take_out(),
            KeyCode::Esc | KeyCode::Tab => {
                self.chat.close_paste();
            }
            _ => {
                self.chat.close_paste();
                return false;
            }
        }
        true
    }

    /// Ctrl and a letter while a list is in view. `false` when it means what it always does.
    fn menu_ctrl(&mut self, c: char) -> bool {
        match (c, &mut self.chat.menu) {
            ('t', Some(_)) => self.chat.turn_unread(),
            // As on any line that is being typed.
            ('u' | 'w', Some(m)) => m.clear(),
            _ => false,
        }
    }

    /// A key while a list is in view. `false` when it is for the message box.
    fn menu_key(&mut self, k: KeyEvent) -> bool {
        let Some(m) = &mut self.chat.menu else {
            return false;
        };
        match k.code {
            KeyCode::Up => m.step(true),
            KeyCode::Down => m.step(false),
            KeyCode::PageUp if m.table.is_some() => m.leap(PAGE, true),
            KeyCode::PageDown if m.table.is_some() => m.leap(PAGE, false),
            KeyCode::Home if m.table.is_some() => m.leap(usize::MAX, true),
            KeyCode::End if m.table.is_some() => m.leap(usize::MAX, false),
            KeyCode::Esc => self.chat.escape(),
            KeyCode::Enter if k.modifiers.is_empty() => self.chat.choose(),
            KeyCode::Char('x' | 'X') if m.works => drop(self.chat.stop_chosen()),
            KeyCode::Tab if m.typed => self.chat.complete(),
            KeyCode::Tab if m.turn_size() || m.turn_sort() => {}
            KeyCode::Tab if m.any_levels() => {
                if let Some(i) = m.chosen() {
                    let text = format!("{} has one size of context.", i.label);
                    self.chat.flash(text);
                }
            }
            KeyCode::Tab => m.step(false),
            // As a switch, where nothing is looked for yet.
            KeyCode::Char(' ')
                if m.sought.as_deref() == Some("")
                    && matches!(m.chosen().map(|i| &i.pick), Some(Pick::Setting(_))) =>
            {
                self.chat.choose();
            }
            KeyCode::Left if m.turn(true) || m.turn_source(true) => {}
            KeyCode::Right if m.turn(false) || m.turn_source(false) => {}
            KeyCode::Char(c) if m.seek(Some(c)) => {}
            KeyCode::Backspace if m.sought.is_some() => {
                if !m.seek(None) {
                    self.chat.back_a_list();
                }
            }
            _ if m.typed => return false,
            KeyCode::Left | KeyCode::Right => {
                let of_model = m.chosen().filter(|i| matches!(i.pick, Pick::Model(_)));
                if let Some(i) = of_model {
                    let text = format!("{} has no effort levels to pick from.", i.label);
                    self.chat.flash(text);
                }
            }
            // Typing goes back to the message.
            _ => {
                self.chat.close_menu();
                return false;
            }
        }
        true
    }

    /// A key while the message box is empty, which then can mean the transcript or a question.
    fn empty_key(&mut self, k: KeyEvent) -> bool {
        match (k.code, self.cursor) {
            (KeyCode::Tab, _) | (KeyCode::Up, Some(_)) => self.step(true),
            (KeyCode::Down, Some(_)) => self.step(false),
            (KeyCode::Enter | KeyCode::Char(' '), Some(i)) => self.fold(i),
            (KeyCode::Esc, Some(_)) => self.cursor = None,
            (KeyCode::End, _) if self.up > 0 => self.go_to_end(),
            (KeyCode::Home, _) if self.total > self.page => self.go_to_begin(),
            (KeyCode::Char('?'), _) if self.chat.questions.is_empty() && !self.vim.normal => {
                self.shows_keys = true;
            }
            _ => return false,
        }
        true
    }

    /// A key while a question is in view. `false` when it is for what is written with an answer.
    fn answer_key(&mut self, k: KeyEvent) -> bool {
        let (writes, empty) = (self.chat.amends(), self.editor.is_empty());
        self.cursor = None;
        match k.code {
            KeyCode::Up | KeyCode::Down => {
                let up = k.code == KeyCode::Up;
                if empty || !self.editor.vertical(up, self.input.width) {
                    self.chat.step_answer(up);
                }
            }
            KeyCode::Tab if self.chat.turn_page(false) => {}
            KeyCode::Tab => self.chat.amend(),
            KeyCode::Enter if k.modifiers.is_empty() && (empty || !writes) => self.submit(false),
            KeyCode::Left | KeyCode::Right if !writes => {
                let back = k.code == KeyCode::Left;
                if !self.chat.turn_page(back) {
                    self.chat.turn_answer(back);
                }
            }
            KeyCode::Char(' ') if !writes && self.chat.tick_answer() => {}
            KeyCode::Backspace if empty => self.chat.no_words(),
            // Only a digit and Enter answer.
            KeyCode::Char(c) if !writes && empty => return self.chat.answer_key(c) || c == ' ',
            _ => return false,
        }
        true
    }

    fn submit(&mut self, queue: bool) {
        self.go_to_end();
        self.cursor = None;
        self.vim = Vim::default();
        self.chat.submit(queue);
    }

    /// Sends what is typed and what waits now.
    fn force(&mut self) {
        self.go_to_end();
        self.cursor = None;
        self.vim = Vim::default();
        self.chat.force();
    }

    /// A key for the message box.
    fn edit(&mut self, k: KeyEvent, ctrl: bool, alt: bool) {
        let width = self.input.width;
        let e = &mut self.editor;
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        match k.code {
            KeyCode::Enter if shift || alt || ctrl => e.insert("\n"),
            KeyCode::Enter => {
                // As in a shell, a backslash at the end goes on in a new line.
                if e.caret() == e.text().len() && e.text().ends_with('\\') {
                    e.backspace();
                    e.insert("\n");
                } else {
                    return self.submit(false);
                }
            }
            KeyCode::Esc => return self.chat.escape(),
            KeyCode::Backspace if alt || ctrl => e.delete_word_left(),
            KeyCode::Backspace => e.backspace(),
            KeyCode::Delete if alt || ctrl => e.delete_word_right(),
            KeyCode::Delete => e.delete(),
            KeyCode::Left if alt || ctrl => e.word_left(),
            KeyCode::Right if alt || ctrl => e.word_right(),
            KeyCode::Left => e.left(),
            KeyCode::Right => e.right(),
            KeyCode::Home => e.home(),
            KeyCode::End => e.end(),
            KeyCode::Up | KeyCode::Down => {
                let up = k.code == KeyCode::Up;
                if !e.vertical(up, width) {
                    self.chat.recall(up);
                    return;
                }
            }
            KeyCode::Char(c) if ctrl => match c {
                'a' => e.home(),
                'e' => e.end(),
                'b' => e.left(),
                'd' => e.delete(),
                'h' => e.delete_word_left(),
                'j' => e.insert("\n"),
                'n' => {
                    if !e.vertical(false, width) {
                        self.chat.recall(false);
                        return;
                    }
                }
                'k' => e.cut_to_end(),
                'u' => e.cut_to_start(),
                'w' => e.cut_word(),
                '_' | '-' | '/' | '7' => e.undo(),
                _ => return,
            },
            KeyCode::Char(c) if alt => match c {
                'b' => e.word_left(),
                'f' => e.word_right(),
                'd' => e.delete_word_right(),
                'y' => e.put_back(),
                _ => return,
            },
            KeyCode::Char(c) => e.insert(c.encode_utf8(&mut [0; 4])),
            _ => return,
        }
        self.typed();
    }
}
