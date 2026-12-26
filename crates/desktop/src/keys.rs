//! The keys of the window, as `/help` tells of them. `README.md` has them all too.

use std::sync::LazyLock;

/// What a key is called elsewhere than on a Mac, and what it does.
type Key = (&'static str, &'static str);

pub const KEYS: &[(&str, &[Key])] = &[
    (
        "In the message box",
        &[
            (
                "Enter",
                "sends; Shift-Enter starts a line, Ctrl-Enter sends once the turn is over",
            ),
            (
                "Esc",
                "stops the turn; twice it goes back to an earlier message",
            ),
            ("Up, Ctrl-R", "earlier messages, one by one or to search"),
            (
                "Shift-Tab, Ctrl-Shift-P",
                "chat, plan or autopilot; what runs without asking",
            ),
            ("Ctrl-Shift-M", "the model"),
            ("Ctrl-F", "finds words in the conversation"),
            (
                "Ctrl-Shift-B",
                "puts the command that runs into the background",
            ),
            (
                "1, 2, 3",
                "answer a question, and so do Up, Down and Enter; Tab adds words, Left and Right say for how long",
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
                "to the tree of sessions: arrows move and fold, Enter opens, N makes one under it, F2 renames, A archives, Delete deletes, Space shows all that can be done",
            ),
            (
                "Ctrl-B, Ctrl-Shift-I",
                "show or hide the sessions, and the panel of this one",
            ),
            ("Ctrl-Shift-X, Ctrl-,", "the archive, and the settings"),
            (
                "Ctrl-Shift-T",
                "to the todo tree, once there is one: arrows move and fold, with Alt they move the item, Enter opens it, R is ready, D draft, N adds one in it, A one after it, X drops it, Space shows all that can be done",
            ),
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
            ("Ctrl-`", "a terminal in the session's folder"),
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
    let mac = mac.replace("Cmd-`", "Ctrl-`");
    mac.replace("Cmd-Tab", "Ctrl-Tab")
        .replace("Cmd-Shift-Tab", "Ctrl-Shift-Tab")
}

/// What `/help` says before the commands.
pub fn help() -> &'static str {
    static HELP: LazyLock<String> = LazyLock::new(|| {
        let mut out = String::new();
        for (name, keys) in KEYS {
            out.push_str(&format!("{name}\n"));
            for (key, what) in *keys {
                out.push_str(&format!("  {}  {}\n", named(key), named(what)));
            }
            out.push('\n');
        }
        out + "Commands"
    });
    &HELP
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
