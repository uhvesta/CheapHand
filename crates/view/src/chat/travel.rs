//! Going back and branching off: the lists behind `/rewind`, `/undo` and `/fork`.

use cheaphand_protocol::{Checkpoint, Command, FileChange, Point, read_notes};
use cheaphand_text::{count, first_line, plural};

use super::Chat;
use crate::entry::{Body, Summed};
use crate::menu::{Item, Menu, Pick};

/// What the list of messages was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Trip {
    Rewind,
    Fork,
    Undo,
    /// The last turn that changed files, for `/diff`.
    Diff,
    /// Which part to compact: where it begins, and then where it ends.
    From,
    To(String),
}

/// Stands for the last rewind in place of a message.
const BACK: &str = "back";

/// Files named under a rewind before the rest are only counted.
const PLAN_ROWS: usize = 8;

/// What was added and taken away in all of them.
fn sum_of(files: &[FileChange]) -> String {
    let (add, del) = files
        .iter()
        .fold((0, 0), |(a, d), f| (a + f.add, d + f.del));
    format!("+{add} −{del}")
}

/// A message in a line of a list.
fn titled(text: &str) -> String {
    let Some((n, comments)) = read_notes(text) else {
        return first_line(text, 60);
    };
    let first = comments.lines().next().unwrap_or_default();
    let first = first.split_once(' ').map_or("", |(_, at)| at);
    format!("{} on the changes: {first}", plural(n, "comment"))
}

impl Chat {
    pub(super) fn travel(&mut self, trip: Trip) {
        if !self.ready {
            return self.flash("The session isn't open yet.");
        }
        self.trip = Some(trip);
        self.tell(Command::Points);
    }

    pub(super) fn offer_points(&mut self, list: &[Point], back: String, why: &str) {
        self.can_back = back;
        let Some(trip) = self.trip.take() else { return };
        if trip == Trip::Undo {
            // The last turn that changed files, or the very first.
            let last = list.iter().rfind(|p| !p.files.is_empty());
            let Some(p) = last.or(list.first()) else {
                return self.note("There is nothing to undo yet.");
            };
            self.undoing = true;
            return self.look_back(&p.id, &p.text);
        }
        if trip == Trip::Diff {
            let Some(p) = list.iter().rfind(|p| !p.files.is_empty()) else {
                return self.no_changes(why);
            };
            self.add(Body::Changed {
                turn: p.id.clone(),
                files: p.files.clone(),
                diff: String::new(),
            });
            return self.show_diff();
        }
        if let Trip::From | Trip::To(_) = trip {
            return self.offer_part(list, &trip);
        }
        let fork = trip == Trip::Fork;
        if list.is_empty() && self.can_back.is_empty() {
            return self.note(if fork {
                "There is nothing to fork yet."
            } else {
                "There is nothing to go back to yet."
            });
        }
        let mut items = Vec::new();
        if fork {
            let all = Pick::Fork(String::new());
            items.push(Item::new("From here, with everything so far", "", all));
        } else if !self.can_back.is_empty() {
            let pick = Pick::Point {
                id: BACK.to_owned(),
                text: String::new(),
            };
            items.push(Item::new("Take back the last rewind", "", pick));
        }
        for p in list.iter().rev() {
            let hint = if p.files.is_empty() {
                String::new()
            } else {
                format!("{} {}", plural(p.files.len(), "file"), sum_of(&p.files))
            };
            let pick = if fork {
                Pick::Fork(p.id.clone())
            } else {
                Pick::Point {
                    id: p.id.clone(),
                    text: p.text.clone(),
                }
            };
            items.push(Item::new(titled(&p.text), hint, pick));
        }
        let title = if fork {
            "Copy the conversation from where?"
        } else {
            "Go back to before which message?"
        };
        self.menu = Some(Menu::new(title, items).searched());
    }

    // ------------------------------------------------------------ compacting

    /// `/compact`, with what stands after it.
    pub(super) fn compact(&mut self, rest: &str) {
        let (word, more) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let more = more.trim();
        let (from, to) = self.part.take().unwrap_or_default();
        let mut focus = rest.to_owned();
        let (mut with, mut show) = (String::new(), false);
        match word {
            "part" if more.is_empty() => return self.travel(Trip::From),
            "with" if more.is_empty() => {
                return self
                    .error("Say what is to stand for the conversation: /compact with TEXT.");
            }
            "with" => (focus, with) = (String::new(), more.to_owned()),
            "show" => {
                (focus, show) = (more.to_owned(), true);
                self.part = Some((from.clone(), to.clone()));
            }
            _ => {}
        }
        self.tell_open(Command::Compact {
            focus,
            with,
            label: String::new(),
            from,
            to,
            show,
        });
    }

    fn offer_part(&mut self, list: &[Point], trip: &Trip) {
        let mut items = Vec::new();
        let mut after = matches!(trip, Trip::From);
        for p in list {
            if after {
                let pick = match trip {
                    Trip::To(from) => Pick::Part {
                        from: from.clone(),
                        to: Some(p.id.clone()),
                    },
                    _ => Pick::Part {
                        from: p.id.clone(),
                        to: None,
                    },
                };
                items.push(Item::new(titled(&p.text), "", pick));
            }
            after |= matches!(trip, Trip::To(from) if *from == p.id);
        }
        let title = if let Trip::To(from) = trip {
            let all = Pick::Part {
                from: from.clone(),
                to: Some(String::new()),
            };
            items.insert(0, Item::new("Up to the end", "", all));
            "Up to before which message?"
        } else {
            "Compact from which message on?"
        };
        if items.is_empty() {
            return self.note("There is nothing to compact yet.");
        }
        self.menu = Some(Menu::new(title, items).searched());
    }

    /// One end of the part is picked, or both.
    pub(super) fn pick_part(&mut self, from: String, to: Option<String>) {
        let Some(to) = to else {
            return self.travel(Trip::To(from));
        };
        self.part = Some((from, to));
        let way = |label: &str, hint: &str, pick| Item::new(label, hint, pick);
        let run = |t: &str| Pick::Command(t.to_owned());
        let items = vec![
            way("Summarize it", "", run("compact")),
            way("Show me the summary first", "", run("compact show")),
            way(
                "Write it myself",
                "",
                Pick::Say("/compact with ".to_owned()),
            ),
        ];
        self.menu = Some(Menu::new("What is to stand for this part?", items));
    }

    // ------------------------------------------------------------ checkpoints

    /// `/session checkpoints`, with the number that stands after it.
    pub(super) fn name_checkpoint(&mut self, which: &str) {
        self.tell_open(Command::Checkpoints);
        self.checks = self.ready.then(|| which.to_owned());
    }

    /// Lists them, or shows the one that was asked for.
    pub(super) fn offer_checkpoints(&mut self, list: &[Checkpoint]) {
        // Another window may have asked.
        let Some(which) = self.checks.take() else {
            return;
        };
        if list.is_empty() {
            return self.note("This session has no checkpoints yet. /compact makes one.");
        }
        let sum = |c: &Checkpoint| Summed::new("", c.n, &c.label, &c.text);
        if which.is_empty() {
            let one = |c: &Checkpoint| {
                let label = format!("{}. {}", c.n, first_line(&sum(c).title, 80));
                let pick = Pick::Command(format!("session checkpoints {}", c.n));
                Item::new(label, format!("{} tokens", count(c.before)), pick)
            };
            let items = list.iter().rev().map(one).collect();
            self.menu = Some(Menu::new("Checkpoints of this session", items).searched());
            return;
        }
        let n = which.trim_start_matches('#').parse::<u64>().ok();
        let Some(c) = list.iter().find(|c| Some(c.n) == n) else {
            let has = plural(list.len(), "checkpoint");
            return self.error(format!(
                "There is no checkpoint {which}. This session has {has}."
            ));
        };
        let Summed { title, text, .. } = sum(c);
        let dot = if title.is_empty() { "" } else { " · " };
        let head = format!("Checkpoint {}{dot}{}", c.n, first_line(&title, 80));
        let at = self.entries.len();
        let key = self.add(Body::Summary { head, text }).key;
        self.entries[at].open = Some(true);
        self.opens(key, true);
        self.reveal = Some(at);
    }

    /// Asks what going back to `at` would do.
    pub(super) fn look_back(&mut self, at: &str, text: &str) {
        at.clone_into(&mut self.back_to);
        self.back_text = titled(text);
        self.plans = true;
        self.tell(Command::Plan { at: at.to_owned() });
    }

    /// The files that would be put back, and the ways to do it.
    pub(super) fn offer_plan(
        &mut self,
        at: &str,
        files: &[FileChange],
        left: &[String],
        why: &str,
    ) {
        if at != self.back_to {
            return;
        }
        self.plans = false;
        // A rewind of files alone left the conversation where it is.
        let undoing = std::mem::take(&mut self.undoing) || (at == BACK && self.can_back == "files");
        let (mine, safe): (Vec<_>, Vec<_>) = files.iter().partition(|f| f.mine);
        let mut items = Vec::new();
        let mut way = |label: &str, hint: String, talk, files, mine| {
            items.push(Item::new(label, hint, Pick::Rewind { talk, files, mine }));
        };
        if !safe.is_empty() {
            let hint = format!("puts back {}", plural(safe.len(), "file"));
            if !undoing {
                way("Conversation and files", hint.clone(), true, true, false);
            }
            way("Files only", hint, false, true, false);
        }
        if !undoing {
            let hint = if files.is_empty() {
                ""
            } else {
                "leaves the files as they are"
            };
            way("Conversation only", hint.to_owned(), true, false, false);
        }
        if !mine.is_empty() {
            let hint = format!("also {} changed outside the turns", mine.len());
            if !undoing {
                way("Conversation and all files", hint.clone(), true, true, true);
            }
            way("All files, nothing else", hint, false, true, true);
        }
        if items.is_empty() {
            let why = if why.is_empty() {
                "no files changed since then"
            } else {
                why
            };
            return self.note(format!("There is nothing to undo: {why}."));
        }
        let title = if at == BACK {
            "Take back the last rewind".to_owned()
        } else {
            format!("Back to before: {}", self.back_text)
        };
        self.menu = Some(Menu::new(title, items).about(about(files, left, why)));
    }

    pub(super) fn go_back(&mut self, talk: bool, files: bool, mine: bool) {
        // Files alone are put back in this session, which says so.
        (self.moving, self.plans) = (talk, !talk);
        self.tell(Command::Rewind {
            at: self.back_to.clone(),
            talk,
            files,
            mine,
        });
    }

    pub(super) fn fork(&mut self, at: String) {
        self.moving = true;
        self.tell(Command::Fork { at });
    }

    /// The conversation goes on in another session.
    pub(super) fn moved(&mut self, to: &str, how: &str, text: &str) {
        if !std::mem::take(&mut self.moving) {
            return;
        }
        let from = std::mem::take(&mut self.title);
        let works = self.busy;
        // Opening knows nothing of it once it is left. What was rewound is nowhere to go back to.
        if how == "fork" {
            self.before = Some(self.session.clone());
        }
        // Others may still be watching the one that is left.
        self.leave_session();
        self.open(to);
        self.later = Some(match how {
            "fork" if self.is_beside() => "This is a copy of the chat. The other one is among the earlier ones, which /resume lists.".to_owned(),
            "fork" if works => format!(
                "This is a copy of the conversation as far as it had come. \"{from}\" goes on with its turn, and /go - goes back to it. Both work on the same files."
            ),
            "fork" => format!(
                "This is a copy of the conversation. \"{from}\" is as it was, and /go - goes back to it. Both work on the same files."
            ),
            "back" => "The rewind is taken back.".to_owned(),
            _ => "Rewound. Your message is in the box again, and /rewind can take this back."
                .to_owned(),
        });
        if how == "rewind" && self.draft.is_empty() {
            self.write(text);
        }
    }

    /// `/diff`: opens what the last turn that changed files did to them, and says where that is.
    pub(super) fn show_diff(&mut self) {
        let changed = |e: &crate::Entry| matches!(e.body, Body::Changed { .. });
        let Some(at) = self.entries.iter().rposition(changed) else {
            // It may be in what was put aside.
            if self.ready && !self.session.is_empty() {
                return self.travel(Trip::Diff);
            }
            return self.no_changes("");
        };
        if self.entries[at].open != Some(true) {
            self.fold(at, false);
        }
        self.reveal = Some(at);
    }

    fn no_changes(&mut self, why: &str) {
        self.note(if !why.is_empty() {
            format!("The changes aren't known, because {why}.")
        } else if self.busy {
            "No files were changed in this session yet; a turn's changes show once it is over."
                .to_owned()
        } else {
            "No files were changed in this session.".to_owned()
        });
    }
}

/// What would happen to each file.
fn about(files: &[FileChange], left: &[String], why: &str) -> Vec<String> {
    let mut out = Vec::new();
    if !why.is_empty() {
        out.push(format!("Files stay as they are, because {why}."));
    } else if files.is_empty() {
        out.push("No files would change.".to_owned());
    }
    // One more is as good as a line that says so.
    let most = if files.len() == PLAN_ROWS + 1 {
        files.len()
    } else {
        PLAN_ROWS
    };
    for f in files.iter().take(most) {
        let what = match f.kind.as_str() {
            "added" => "comes back".to_owned(),
            "deleted" => "goes away".to_owned(),
            _ => format!("+{} −{}", f.add, f.del),
        };
        let mine = if f.mine {
            "  (also changed outside the turns)"
        } else {
            ""
        };
        out.push(format!("{}  {what}{mine}", f.path));
    }
    if files.len() > most {
        out.push(format!("… and {} more", files.len() - most));
    }
    for p in left {
        out.push(format!(
            "{p} can't be put back, because it was too big to copy or can't be read."
        ));
    }
    if !files.is_empty() {
        out.push("Files that Git ignores, other folders and anything a command did elsewhere stay as they are.".to_owned());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_are_named_and_not_quoted() {
        let text = "[Comments on the changes: 2]\nDo what each one asks for.\n\n#3 a.rs:7\n> code();\nwhy?\n";
        assert_eq!(titled(text), "2 comments on the changes: a.rs:7");
        assert_eq!(titled("fix it\nnow"), first_line("fix it\nnow", 60));
    }
}
