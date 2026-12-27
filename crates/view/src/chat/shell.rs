//! Shell mode: a message that begins with `!` is a command of the user's own, and with `!!` one
//! that is kept from the model. The box shows those marks as a mode and not as text; everything
//! else keeps them in front of the command.

use super::{Chat, Effect};

/// The mode of a message box that holds a command of the user's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shell {
    /// The model doesn't see it.
    pub kept: bool,
    /// Where the command begins, after the marks and the blanks before them.
    pub begins: usize,
}

impl Shell {
    pub fn of(text: &str) -> Option<Self> {
        let rest = text.trim_start();
        let marks = match rest {
            r if r.starts_with("!!") => 2,
            r if r.starts_with('!') => 1,
            _ => return None,
        };
        Some(Self {
            kept: marks == 2,
            begins: text.len() - rest.len() + marks,
        })
    }

    /// What stands in place of the name of the agent's mode.
    pub fn label(self) -> &'static str {
        if self.kept {
            "Shell, kept from the model"
        } else {
            "Shell"
        }
    }

    /// What an empty box says.
    pub fn hint(self) -> &'static str {
        if self.kept {
            "Run a shell command that the model doesn't see"
        } else {
            "Run a shell command, or type ! again to keep it from the model"
        }
    }
}

/// A path as the shell takes it.
pub(super) fn shell_word(path: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "_-./+,:@%".contains(c);
    if path.chars().all(plain) {
        path.to_owned()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}

impl Chat {
    /// The shell mode, while the message box is in it.
    pub fn shell(&self) -> Option<Shell> {
        let here = !self.of_agent && !self.answers_now();
        Shell::of(&self.draft).filter(|_| here)
    }

    /// Whether nothing is written in the message box, whatever its mode is.
    pub fn is_blank(&self) -> bool {
        let from = self.shell().map_or(0, |s| s.begins);
        self.draft[from..].trim().is_empty()
    }

    /// Goes back to messages for the model. What was written stays.
    pub(super) fn leave_shell(&mut self) -> bool {
        if self.shell().is_none() {
            return false;
        }
        // With a ! left in front it would still be a command.
        let text = self
            .draft
            .trim_start_matches(|c: char| c == '!' || c.is_whitespace());
        self.draft = text.to_owned();
        self.caret = self.draft.len();
        self.history.rest();
        self.calm();
        self.effects.push(Effect::Draft(self.draft.clone()));
        true
    }
}
