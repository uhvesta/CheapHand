//! `/app`: what is in view, in cheaphand's desktop app, or in the GitHub Copilot app. That one takes
//! links that GitHub documents: one to a pull request, one to a session by its id, since both keep
//! theirs in the same folder, and one that begins a session with a first message.

use cheaphand_protocol::{Command, Opened, pull_of};
use serde::Deserialize;

use super::ask::Ask;
use super::{Chat, Effect, Leaving};

/// Where a folder is on GitHub, as the server says it.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct OnGitHub {
    /// `OWNER/REPO`, or empty.
    repo: String,
    /// The branch that is checked out, if GitHub has it.
    branch: String,
}

/// The link to a session that is on this computer, or to the pull request `OWNER/REPO#N` that it is
/// about.
pub fn app_link(session: &str, pull: Option<&str>) -> String {
    match pull.and_then(pull_of) {
        Some((repo, n)) => format!("ghapp://github.com/{repo}/pull/{n}"),
        None => format!("ghapp://sessions/{session}"),
    }
}

/// The command that goes on with a session in Copilot CLI.
pub fn cli_command(session: &str, cwd: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "/._-+@%:,=~".contains(c);
    let cwd = if !cwd.is_empty() && cwd.chars().all(plain) && !cwd.starts_with(['~', '-']) {
        cwd.to_owned()
    } else {
        format!("'{}'", cwd.replace('\'', "'\\''"))
    };
    format!("cd {cwd} && copilot --resume={session}")
}

/// Text as a link can have it.
fn encoded(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// A new session there, about a repository and a branch or a pull request of it.
fn begins(repo: &str, about: &str, words: &str) -> String {
    let mut link = format!("ghapp://session/new?repo={}{about}", encoded(repo));
    if !words.is_empty() {
        link.push_str("&prompt=");
        link.push_str(&encoded(words));
    }
    link
}

impl Chat {
    pub(super) fn go_to_app(&mut self, words: &str) {
        let (first, rest) = words.split_once(char::is_whitespace).unwrap_or((words, ""));
        if first == "copilot" {
            return self.go_to_copilot(rest.trim());
        }
        if words == "cli" {
            return self.go_to_cli();
        }
        // The desktop app needn't open itself.
        if self.has_page {
            return self.go_to_copilot(words);
        }
        if self.session.is_empty() {
            return self.error("The session is still being opened, so /app can't show it yet.");
        }
        if words.is_empty() {
            return self.show_in_app(self.session.clone());
        }
        // The app only shows sessions, so this one begins here.
        let mut open = self.as_here();
        open.cwd.clone_from(&self.cwd);
        self.ask(Ask::Begin {
            open: Box::new(open),
            text: words.to_owned(),
        });
    }

    fn show_in_app(&mut self, session: String) {
        self.ask(Ask::InApp {
            session,
            cwd: self.cwd.clone(),
        });
    }

    /// The session for the app is open, and gets its message. It goes on without this window.
    pub(super) fn begun_for_app(&mut self, o: Opened, text: String) {
        self.early.retain(|(s, _)| *s != o.session);
        self.ask(Ask::Command {
            session: o.session.clone(),
            command: Command::Prompt { text, queue: false },
        });
        self.ask(Ask::Leave(o.session.clone()));
        self.show_in_app(o.session);
    }

    /// Copilot CLI opens a session by its id, since both keep theirs in the same folder. Both would
    /// write to it, so it ends here first.
    fn go_to_cli(&mut self) {
        if self.session.is_empty() || !self.has_talk() {
            return self.error(
                "Nothing was said here yet, so there is nothing to go on with in Copilot CLI.",
            );
        }
        if self.busy || self.compacting || self.runs_own() {
            return self.error(
                "The agent is still at work here, and both would write to the session. /app cli goes on in Copilot CLI once it is done, or once Esc stopped it.",
            );
        }
        if self.host.is_empty() && !self.has_page {
            return self.leave(Leaving::Copilot);
        }
        self.copy_for_cli("");
    }

    /// The command for another terminal, where it can't run in this one, and why it can't.
    pub fn copy_for_cli(&mut self, why: &str) {
        let place = match self.host.as_str() {
            "" => "a terminal".to_owned(),
            host => format!("a terminal on {host}"),
        };
        self.effects
            .push(Effect::Copy(cli_command(&self.session, &self.cwd)));
        self.note(format!(
            "{why}The command that goes on with this session in Copilot CLI is copied, for {place}. Go on in one of the two at a time: both write to it."
        ));
    }

    fn go_to_copilot(&mut self, words: &str) {
        let pull = self.pull.as_ref().map(|p| p.name.clone());
        let known = pull.as_deref().and_then(pull_of);
        let said = !self.session.is_empty() && self.has_talk();
        match (known, words) {
            (Some(_), "") => self.open_app(
                app_link("", pull.as_deref()),
                "Opening the pull request in the GitHub Copilot app.",
            ),
            (Some((repo, n)), _) => self.open_app(
                begins(&repo, &format!("&pr={n}"), words),
                "The GitHub Copilot app begins a session about the pull request with your message, once you say yes there.",
            ),
            (None, "") if self.host.is_empty() && said => self.open_app(
                app_link(&self.session, None),
                "Opening this session in the GitHub Copilot app. Go on in one of the two at a time: both write to it.",
            ),
            _ => self.ask(Ask::OnGitHub {
                cwd: self.cwd.clone(),
                words: words.to_owned(),
            }),
        }
    }

    /// It is known where the folder is on GitHub.
    pub(super) fn app_begins(&mut self, at: &OnGitHub, words: &str) {
        if at.repo.is_empty() {
            return self.error(if words.is_empty() && self.host.is_empty() {
                "Nothing was said here yet, and this folder isn't of a repository on GitHub, so there is nothing to open in the GitHub Copilot app."
            } else if words.is_empty() {
                "This session is on another machine, and its folder isn't of a repository on GitHub, so the GitHub Copilot app here can't open it."
            } else {
                "The GitHub Copilot app begins a session only in a repository on GitHub, and this folder isn't of one. /app copilot alone opens this session there."
            });
        }
        let about = match at.branch.as_str() {
            "" => String::new(),
            b => format!("&branch={}", encoded(b)),
        };
        let says = if !words.is_empty() {
            "The GitHub Copilot app begins a session here with your message, once you say yes there."
        } else if self.host.is_empty() {
            "Nothing was said here yet, so the GitHub Copilot app begins a session of its own in this repository."
        } else {
            "This session is on another machine, which the GitHub Copilot app can't see, so it begins one of its own in this repository."
        };
        self.open_app(begins(&at.repo, &about, words), says);
    }

    fn open_app(&mut self, link: String, says: &str) {
        let says = says.to_owned();
        self.effects.push(Effect::App { link, says });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat() -> Chat {
        let mut c = Chat::new("/w", "/h", cheaphand_protocol::OpenSession::default());
        c.session = "ab-1".into();
        c
    }

    fn asks(c: &mut Chat) -> Vec<Ask> {
        let all = c.effects().into_iter();
        let all = all.filter_map(|e| match e {
            Effect::Ask(a) => Some(a),
            _ => None,
        });
        all.collect()
    }

    fn in_app(session: &str) -> Ask {
        Ask::InApp {
            session: session.into(),
            cwd: "/w".into(),
        }
    }

    /// Also one in which nothing was said yet, in a folder that GitHub knows nothing of.
    #[test]
    fn the_session_shows_in_the_desktop_app() {
        let mut c = chat();
        c.command("app");
        assert_eq!(asks(&mut c), [in_app("ab-1")]);
        c.answered(in_app("ab-1"), Err("The desktop app isn't here.".into()));
        let last = c.entries.last().unwrap().body.clone();
        assert_eq!(
            last,
            crate::Body::Error("The desktop app isn't here.".into())
        );
    }

    /// The app only shows sessions, so the message is sent from here, and the session that is here
    /// stays.
    #[test]
    fn a_message_begins_a_session_for_the_app() {
        let mut c = chat();
        c.command("app fix it");
        let begin = asks(&mut c).pop().unwrap();
        assert!(
            matches!(&begin, Ask::Begin { open, text } if open.cwd == "/w" && open.resume.is_empty() && text == "fix it")
        );
        c.answered(begin.clone(), Ok(serde_json::json!({"session": "cd-2"})));
        let prompt = Command::Prompt {
            text: "fix it".into(),
            queue: false,
        };
        let session = "cd-2".to_owned();
        let command = Ask::Command {
            session: session.clone(),
            command: prompt,
        };
        assert_eq!(asks(&mut c), [command, Ask::Leave(session), in_app("cd-2")]);
        assert_eq!(c.session, "ab-1");
        // One that can't begin loses nothing of what was written.
        c.on_way.push(begin.clone());
        c.answered(begin, Err("No.".into()));
        assert_eq!(c.draft(), "/app fix it");
    }

    #[test]
    fn the_github_copilot_app_has_a_word_of_its_own() {
        for (page, line) in [
            (false, "app copilot fix it"),
            (true, "app fix it"),
            (true, "app copilot fix it"),
        ] {
            let mut c = chat();
            c.has_page = page;
            c.command(line);
            let asked = asks(&mut c).pop();
            assert!(matches!(asked, Some(Ask::OnGitHub { words, .. }) if words == "fix it"));
        }
    }

    #[test]
    fn copilot_cli_takes_the_session_and_the_terminal() {
        let left = |c: &mut Chat| {
            let all = c.effects().into_iter();
            all.filter(|e| !matches!(e, Effect::Remember(_)))
                .collect::<Vec<_>>()
        };
        let command = "cd /w && copilot --resume=ab-1";
        let mut c = chat();
        c.command("app cli");
        assert_eq!(left(&mut c), [], "there is nothing in it");
        c.add(crate::Body::User("hi".into()));
        c.command("app cli");
        assert_eq!(left(&mut c), [Effect::Leave(Leaving::Copilot)]);
        c.busy = true;
        c.command("app cli");
        assert_eq!(left(&mut c), [], "both would write to it");
        c.busy = false;
        // A window has no terminal to give away, and the session may be on another machine.
        c.has_page = true;
        c.command("app cli");
        assert_eq!(left(&mut c), [Effect::Copy(command.into())]);
        c.has_page = false;
        c.host = "box".into();
        c.command("app cli");
        assert_eq!(left(&mut c), [Effect::Copy(command.into())]);
        assert_eq!(
            cli_command("ab-1", "/w/it's here"),
            r"cd '/w/it'\''s here' && copilot --resume=ab-1"
        );
    }

    #[test]
    fn links_are_as_github_documents_them() {
        assert_eq!(app_link("ab-1", None), "ghapp://sessions/ab-1");
        assert_eq!(
            app_link("ab-1", Some("acme/shop#142")),
            "ghapp://github.com/acme/shop/pull/142"
        );
        assert_eq!(
            begins("acme/shop", "&branch=fix/a%23b", "Is 5 & 6 = \"ü\"?\nGo"),
            "ghapp://session/new?repo=acme/shop&branch=fix/a%23b&prompt=Is%205%20%26%206%20%3D%20%22%C3%BC%22%3F%0AGo"
        );
    }
}
