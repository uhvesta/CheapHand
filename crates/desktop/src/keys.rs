//! The keys of the window, as `/help` tells of them. `README.md` has them all too.

use cheaphand_view::{Item, Keys, key_items};

/// They are named as elsewhere than on a Mac.
pub const KEYS: Keys = &[
    (
        "In the message box",
        &[
            (
                "Enter",
                "sends; Shift-Enter starts a line, Ctrl-Enter sends once the turn is over",
            ),
            (
                "Esc",
                "stops the turn, or closes what you opened; twice it goes back to an earlier message",
            ),
            (
                "Up, Ctrl-R",
                "takes back what waits, then earlier messages, one by one; or searches them",
            ),
            (
                "Alt-M",
                "sends what is typed and what waits right now, without waiting for the turn",
            ),
            (
                "Shift-Tab, Ctrl-Shift-P",
                "chat, plan or autopilot; what runs without asking",
            ),
            ("Ctrl-Shift-M", "the model"),
            ("Ctrl-F", "finds words in the conversation"),
            (
                "PageUp, PageDown",
                "scroll; Ctrl-Home and Ctrl-End go to the first line and the last",
            ),
            (
                "Ctrl-Shift-B",
                "puts the command that runs into the background",
            ),
            (
                "1, 2, 3",
                "answer a question, and so do Up, Down and Enter; Tab adds words, Left and Right say for how long",
            ),
            (
                "Tab, Space, Ctrl-D",
                "where the agent asks you something: the next question, ticks an answer, and declines; Escape cancels",
            ),
            (
                "Left, Right, Tab",
                "in the list of models: how hard it thinks, and how much context it gets",
            ),
        ],
    ),
    (
        "Around",
        &[
            (
                "Ctrl-K",
                "goes to a session, a review, a command or a setting",
            ),
            ("Ctrl-N, Ctrl-O", "a new session, or one in another folder"),
            (
                "Ctrl-Tab, Ctrl-Shift-Tab",
                "the next session and the one before",
            ),
            (
                "Ctrl-Alt-Down, Ctrl-Alt-Up",
                "the next line at the left and the one before: sessions, and the reviews, sub-agents and chats under them",
            ),
            ("Ctrl-Alt-Left", "back to where you were, and there again"),
            (
                "Tab",
                "goes to what can be opened or pressed, Up and Down from block to block, Enter opens, Esc goes back",
            ),
            (
                "Ctrl-0",
                "to the tree of sessions: arrows move and fold, Enter opens, N makes one under it, F2 renames, A archives, Delete deletes, Space shows all that can be done. With an intent, R is ready and D draft, and Alt with the arrows moves it",
            ),
            ("Ctrl +, Ctrl -", "everything larger, or smaller"),
            (
                "Ctrl-B, Ctrl-Shift-I",
                "show or hide the sessions, and the panel of this one",
            ),
            ("Ctrl-Shift-X, Ctrl-,", "the archive, and the settings"),
            ("Ctrl-W, Ctrl-Q", "close the window, and leave"),
        ],
    ),
    (
        "Beside the conversation",
        &[
            ("Ctrl-Shift-R", "all changes of the checkout"),
            ("Ctrl-Shift-Enter", "sends your comments on the changes"),
            (
                "F12, Alt-F12, Alt-Left",
                "in code: where the name that you pressed is defined, the same without leaving, and back; so does a press with Ctrl",
            ),
            ("Ctrl-Shift-E", "what the agent writes, as it writes it"),
            (
                "Ctrl-Shift-A",
                "the sub-agents; Ctrl-[ and Ctrl-] go from one to the next",
            ),
            (
                "Ctrl-`",
                "a terminal in the session's folder; in there, keys without Shift are for what runs in it",
            ),
            ("Ctrl-Shift-U", "marks the session as unread"),
        ],
    ),
];

/// The same name on a Mac, where Cmd does it. Two are the same everywhere.
pub fn named(key: &str) -> String {
    if !cfg!(target_os = "macos") {
        return key.to_owned();
    }
    let mac = key.replace("Ctrl-", "Cmd-");
    let mac = mac.replace("Cmd-`", "Ctrl-`").replace("Alt", "Option");
    mac.replace("Cmd-Tab", "Ctrl-Tab")
        .replace("Cmd-Shift-Tab", "Ctrl-Shift-Tab")
}

/// The keys for `/help`.
pub fn help() -> Vec<Item> {
    key_items(KEYS, named)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_readme_has_them_all() {
        let readme = include_str!("../../../README.md");
        let from = readme.find("\n## In the desktop app").unwrap();
        let part = &readme[from..];
        let part = &part[..part[4..].find("\n## ").unwrap()];
        for (key, _) in KEYS.iter().flat_map(|k| k.1) {
            for one in key.split(", ") {
                let one = one.replace('`', "");
                let mut lines = part.lines().filter(|l| l.starts_with('|'));
                let there = lines.any(|l| l.contains(&one));
                assert!(there, "README.md says nothing of {one}");
            }
        }
    }
}
