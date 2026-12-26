//! Long texts that are pasted into the message box, where a word stands for each.

use std::borrow::Cow;
use std::path::PathBuf;

use cheaphand_text::{
    Paste, Pastes, change_pastes, dropped_image, dropped_images, file_word, image_word, is_image,
    lines_of, recount_pastes,
};

use super::{Chat, Effect};

/// The size that the setting has when nobody changed it, in lines.
const LINES: usize = 10;
/// How many characters count as a line.
const CHARS: usize = 100;
/// One with more characters isn't put into the box, where every letter would take long then.
const TOO_LONG: usize = 200_000;

/// Whether `text` has more than `n` lines, or as many characters.
fn is_long(text: &str, n: usize) -> bool {
    lines_of(text) > n || text.chars().nth(n.saturating_mul(CHARS)).is_some()
}

impl Chat {
    /// How many lines a pasted text may have before a word stands for it, or `None` for any number.
    fn paste_limit(&self) -> Option<usize> {
        let n = self.setting("paste_pill").parse().unwrap_or(LINES);
        (n > 0).then_some(n)
    }

    /// Whether a word is to stand for `text` if it is pasted.
    pub fn is_long_paste(&self, text: &str) -> bool {
        self.paste_limit().is_some_and(|n| is_long(text, n))
    }

    /// What pasting `text` puts into the message box: the text itself, or the word for a long one.
    pub fn pasted(&mut self, text: &str) -> String {
        if let Some(all) = dropped_images(text) {
            return self.files(&all);
        }
        if let Some(path) = dropped_image(text) {
            // A path from the home folder says enough by itself, and only a whole one can be kept.
            return if path.starts_with('/') {
                format!("{} ", self.pastes.add_picture(&path))
            } else {
                format!("{} ", image_word(&path))
            };
        }
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if self.is_long_paste(&text) {
            self.pastes.add(&text).to_owned()
        } else {
            text
        }
    }

    /// What files are in the message box: pictures so that they are sent along, and of others the path.
    pub fn files(&mut self, files: &[PathBuf]) -> String {
        let mut word = |f: &PathBuf| {
            let f = f.display().to_string();
            if is_image(&f) {
                self.pastes.add_picture(&f).to_owned()
            } else {
                file_word(&f)
            }
        };
        files.iter().map(|f| word(f) + " ").collect()
    }

    /// Those that the message in the box has.
    pub fn pastes_in_draft(&self) -> Vec<Paste> {
        let all = self.pastes.spans(&self.draft).into_iter();
        all.map(|(_, p)| p.clone()).collect()
    }

    pub fn pastes(&self) -> &Pastes {
        &self.pastes
    }

    /// The message in the box, with all of what was pasted.
    pub fn message(&self) -> Cow<'_, str> {
        if self.pastes.spans(&self.draft).is_empty() {
            Cow::Borrowed(&self.draft)
        } else {
            Cow::Owned(self.pastes.whole(&self.draft))
        }
    }

    /// Puts a message into the box, as [`Self::message`] gave it. The front end asks for
    /// [`Self::draft`] then.
    pub fn fill(&mut self, message: &str) {
        let text = self.pastes.boxed(message);
        self.typed(&text, text.len());
    }

    /// The same for one that an editor had, in which the pasted texts may be changed.
    pub fn fill_edited(&mut self, message: &str) {
        let limit = self.paste_limit();
        let text = change_pastes(&recount_pastes(message), |p| {
            limit
                .is_some_and(|n| !is_long(p.text, n))
                .then(|| p.text.to_owned())
        });
        self.fill(&text);
    }

    // ------------------------------------------------------------ looking at one

    /// Opens the pasted text that `word` stands for, with the caret `at` it.
    pub fn open_paste(&mut self, word: &str, at: usize) {
        self.caret = at.min(self.draft.len());
        word.clone_into(&mut self.opened);
        self.menu = None;
    }

    /// Opens the one that the caret is beside. `false` where there is none.
    pub fn open_paste_here(&mut self) -> bool {
        let at = self.pastes.at(&self.draft, self.caret);
        let word = at.map(|(_, p)| p.word.clone());
        if let Some(w) = &word {
            self.open_paste(w, self.caret);
        }
        word.is_some()
    }

    /// The pasted text that is open.
    pub fn opened_paste(&self) -> Option<&Paste> {
        let there = !self.opened.is_empty() && self.draft.contains(&self.opened);
        self.pastes.of(&self.opened).filter(|_| there)
    }

    /// Closes it. `false` when none was open.
    pub fn close_paste(&mut self) -> bool {
        let open = self.opened_paste().is_some();
        self.opened.clear();
        open
    }

    /// Puts the text that is open into the message as if it had been typed.
    pub fn put_in(&mut self) {
        let Some(p) = self.opened_paste() else {
            return;
        };
        if p.text.len() > TOO_LONG {
            return self
                .flash("That is too long to edit here. The message has all of it as it is.");
        }
        let text = p.plain().into_owned();
        self.put(text);
    }

    /// Takes the text that is open out of the message.
    pub fn take_out(&mut self) {
        if self.opened_paste().is_some() {
            self.put(String::new());
        }
    }

    fn put(&mut self, text: String) {
        let word = std::mem::take(&mut self.opened);
        // Of two that are the same it is the one beside the caret.
        let near = self.pastes.at(&self.draft, self.caret);
        let near = near.filter(|(_, p)| p.word == word).map(|(at, _)| at);
        let first = || self.draft.find(&word).map(|i| i..i + word.len());
        if let Some(at) = near.or_else(first) {
            self.effects.push(Effect::Put { at, text });
        }
    }
}
