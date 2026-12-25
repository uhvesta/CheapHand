//! Telling the user that something waits for them while they look elsewhere: through cmux's own
//! command inside cmux, else through the terminal's notification sequence, and through a command
//! of their own.

use std::io::{self, Write};
use std::process::{Command, Stdio};

use cheaphand_view::{Chat, Notice};

use crate::clipboard::{set, through_tmux};

/// Which sequence a terminal takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Osc9,
    Osc99,
    Osc777,
}

/// The way of a terminal, from what its environment says. One that is unknown, such as the far
/// end of an SSH connection, gets the one that most know; the others ignore it.
fn way(term: &str, program: &str) -> Way {
    if term.contains("kitty") {
        Way::Osc99
    } else if ["ghostty", "foot", "rxvt"].iter().any(|t| term.contains(t))
        || program == "ghostty"
        || program == "WarpTerminal"
    {
        Way::Osc777
    } else {
        Way::Osc9
    }
}

fn sequence(way: Way, title: &str, body: &str, id: u64) -> String {
    match way {
        Way::Osc9 => format!("\u{1b}]9;{title}: {body}\u{1b}\\"),
        // Its fields are separated by semicolons.
        Way::Osc777 => format!(
            "\u{1b}]777;notify;{};{}\u{1b}\\",
            title.replace(';', ","),
            body.replace(';', ",")
        ),
        Way::Osc99 => format!(
            "\u{1b}]99;i={id}:d=0;{title}\u{1b}\\\u{1b}]99;i={id}:d=1:p=body;{body}\u{1b}\\"
        ),
    }
}

/// Starts a program without waiting for it or hearing from it.
fn launch(c: &mut Command) -> bool {
    let child = c
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    std::thread::spawn(move || child.wait());
    true
}

/// Tells the user of `n`, the `count`th time.
pub(crate) fn send(c: &Chat, n: &Notice, count: u64) -> io::Result<()> {
    let own = c.setting("notify_command");
    if !own.is_empty() {
        launch(
            Command::new("bash")
                .args(["-c", own])
                .current_dir("/")
                .env("CHEAPHAND_EVENT", n.kind.name())
                .env("CHEAPHAND_TITLE", &n.title)
                .env("CHEAPHAND_BODY", &n.body)
                .env("CHEAPHAND_SESSION", &c.session)
                .env("CHEAPHAND_CWD", &c.cwd)
                .env("CHEAPHAND_HOST", &c.host),
        );
    }
    let cmux = set("CMUX_SURFACE_ID") || set("CMUX_WORKSPACE_ID");
    if cmux {
        let title = cheaphand_text::cut(&cheaphand_text::one_line(&c.title), 80);
        let args = [
            "notify",
            "--title",
            &n.title,
            "--subtitle",
            &title,
            "--body",
            &n.body,
        ];
        if launch(Command::new("cmux").args(args)) {
            return Ok(());
        }
    }
    let var = |name| std::env::var(name).unwrap_or_default();
    // cmux without its command still reads the sequence that Ghostty does.
    let way = if cmux {
        Way::Osc777
    } else {
        way(&var("TERM"), &var("TERM_PROGRAM"))
    };
    let mut text = through_tmux(&sequence(way, &n.title, &n.body, count));
    if set("TMUX") {
        // The bell marks the window also where tmux doesn't let the sequence through.
        text.push('\u{7}');
    }
    let mut out = io::stdout().lock();
    out.write_all(text.as_bytes())?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_get_the_sequence_they_know() {
        assert_eq!(way("xterm-kitty", ""), Way::Osc99);
        assert_eq!(way("xterm-ghostty", ""), Way::Osc777);
        assert_eq!(way("xterm-256color", "iTerm.app"), Way::Osc9);
        assert_eq!(
            sequence(Way::Osc777, "a;b", "c", 1),
            "\u{1b}]777;notify;a,b;c\u{1b}\\"
        );
        assert_eq!(sequence(Way::Osc9, "t", "b", 1), "\u{1b}]9;t: b\u{1b}\\");
    }
}
