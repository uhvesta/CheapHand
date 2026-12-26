//! `/app`: what is in view, in the GitHub Copilot app. The app takes links that GitHub documents:
//! one to a pull request, one to a session by its id, since both keep theirs in the same folder, and
//! one that begins a session with a first message.

use cheaphand_protocol::pull_of;
use serde::Deserialize;

use super::ask::Ask;
use super::{Chat, Effect};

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
                "The GitHub Copilot app begins a session only in a repository on GitHub, and this folder isn't of one. /app alone opens this session there."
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
