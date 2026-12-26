//! Looking for words in the conversation.

use cheaphand_text::plain_message;

use crate::chat::{Chat, Whole};

/// A place where the words are: the entry, and which of the places in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    pub entry: usize,
    pub nth: usize,
}

/// Whether each word of `want` is in one of these texts, in whatever order.
pub fn has_words(want: &str, texts: &[&str]) -> bool {
    if want.trim().is_empty() {
        return true;
    }
    let all = texts.join("\n").to_lowercase();
    let want = want.to_lowercase();
    want.split_whitespace().all(|w| all.contains(w))
}

impl Chat {
    /// Goes to the last place that has `what`, and with nothing to the one before the last found.
    /// What is folded is looked through too, and opened.
    pub fn find(&mut self, what: &str) {
        if self.is_part() && !(what.is_empty() && self.sought.is_none()) {
            self.flash("Looking through all that was said before, too.");
            return self.once_whole(Whole::Find(what.to_owned()));
        }
        let (want, before) = match (&self.sought, what) {
            (None, "") => return self.write_find(),
            (Some((w, at)), "") => (w.clone(), Some(*at)),
            _ => (plain_message(what).to_lowercase(), None),
        };
        let mut places = Vec::new();
        for (entry, e) in self.entries.iter().enumerate() {
            let n: usize = e
                .texts()
                .iter()
                .map(|t| t.to_lowercase().matches(&want).count())
                .sum();
            places.extend((0..n).map(|nth| Found { entry, nth }));
        }
        let Some(last) = places.len().checked_sub(1) else {
            self.flash(format!("Nothing here says \"{want}\"."));
            self.sought = Some((want, 0));
            return;
        };
        let at = match before {
            Some(at) if at > 0 && at <= last => at - 1,
            _ => last,
        };
        self.sought = Some((want, at));
        let e = &mut self.entries[places[at].entry];
        if e.folds() {
            e.open = Some(true);
        }
        self.found = Some(places[at]);
        self.flash(format!(
            "{} of {} from the end. Ctrl-F goes to the one before.",
            last + 1 - at,
            last + 1
        ));
    }

    /// The words that were looked for last, in small letters.
    pub fn words_sought(&self) -> &str {
        self.sought.as_ref().map_or("", |s| s.0.as_str())
    }
}
