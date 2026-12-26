//! Sessions about a pull request: starting one, seeing what is new there, and putting something on
//! GitHub, which is only done once its text was seen and agreed to.

use cheaphand_protocol::{
    Attachment, Commit, FileChange, Opened, PullEntry, PullList, PullNote, Pulled, Reviewed,
    SessionEntry, Side, Stands, Thread, pull_of,
};
use cheaphand_text::plural;

use super::{Chat, Effect};
use crate::chat::ask::Ask;
use crate::entry::Body;
use crate::menu::{Item, Menu, Pick};

/// How many lines of what is to be posted fit on the question.
const SHOWN: usize = 6;

impl Chat {
    /// `/pr` with what is to be done.
    pub(super) fn name_pull(&mut self, rest: &str) {
        let (word, more) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let number = word.trim_start_matches('#').parse::<u64>().ok();
        let here = self.pull.as_ref().and_then(|p| pull_of(&p.name));
        match (word, number) {
            ("", _) if self.pull.is_some() => self.offer_pull(),
            ("" | "list", _) => self.ask_pulls(),
            (_, Some(n)) if here.is_some() => {
                let repo = here.map(|h| h.0).unwrap_or_default();
                self.effects.push(Effect::Pull(format!("{repo}#{n}")));
            }
            ("diff" | "changes", _) => self.of_pull(|s| s.effects.push(Effect::PullChanges)),
            ("look", _) => self.of_pull(|s| {
                s.flash("Looking on GitHub…");
                let session = s.session.clone();
                s.ask(Ask::PullLook { session });
            }),
            ("update", _) => self.of_pull(|s| {
                s.flash("Getting what is new…");
                let session = s.session.clone();
                s.ask(Ask::PullUpdate { session });
            }),
            ("comment", _) if more.trim().is_empty() => {
                self.error("Say what to post: /pr comment TEXT. You see it once more before it goes to GitHub.");
            }
            ("comment", _) => {
                let text = more.trim().to_owned();
                self.of_pull(|s| s.offer_post(text, &[]));
            }
            ("post", _) => self.of_pull(Self::post_notes),
            _ if pull_of(rest).is_some() => self.effects.push(Effect::Pull(rest.to_owned())),
            _ => self.error(
                "/pr takes the link of a pull request or OWNER/REPO#NUMBER. Alone it lists yours.",
            ),
        }
    }

    fn of_pull(&mut self, act: impl FnOnce(&mut Self)) {
        if self.pull.is_some() {
            act(self);
        } else {
            self.error("This session isn't about a pull request. /pr LINK starts one that is.");
        }
    }

    fn ask_pulls(&mut self) {
        self.flash("Asking GitHub for your pull requests…");
        self.ask(Ask::Pulls);
    }

    /// Opens a new session about a pull request in place of the one there is. That one stays until
    /// the other is there, and for good if it never is.
    pub fn open_pull(&mut self, url: &str) {
        if self.getting > 0 {
            return self.flash("One is on its way already.");
        }
        let mut o = self.opening.clone();
        url.clone_into(&mut o.pull);
        (o.cwd, o.parent, o.resume) = Default::default();
        self.fetching(url);
        self.ask(Ask::OpenPull(Box::new(o)));
    }

    /// Says that a pull request is being fetched, here or for a session of its own.
    pub fn fetching(&mut self, url: &str) {
        let name = pull_of(url).map_or_else(|| url.to_owned(), |(repo, n)| format!("{repo}#{n}"));
        self.note(format!("Getting {name} from GitHub…"));
        self.getting = self.keys;
    }

    /// It is there, or won't be for the reason that is given.
    pub fn fetched(&mut self, why: Option<String>) {
        let getting = std::mem::take(&mut self.getting);
        self.entries.retain(|e| getting == 0 || e.key != getting);
        if let Some(why) = why {
            self.error(why);
        }
    }

    /// The session about it is open. The conversation goes on there, unless the model is at work
    /// here.
    pub(super) fn take_pull(&mut self, o: Opened) {
        self.fetched(None);
        let early = std::mem::take(&mut self.early);
        if self.busy || !self.questions.is_empty() {
            self.ask(Ask::Leave(o.session));
            return self.note("The pull request is there: /resume opens its session.");
        }
        self.close();
        self.clear();
        self.under.clear();
        self.cwd.clear();
        self.folder = Default::default();
        self.files_since = None;
        self.first = None;
        self.add(Body::Hello);
        self.session = o.session;
        self.opened_with(o.past, o.turns);
        for (session, h) in early {
            self.happened(&session, h);
        }
        self.ask(Ask::Settings { show: false });
    }

    fn offer_pull(&mut self) {
        let Some(p) = &self.pull else { return };
        let news = p.news();
        let command = |label: &str, hint: &str, line: &str| {
            Item::new(label, hint, Pick::Command(line.to_owned()))
        };
        let mut items = vec![command("See its changes", "", "pr diff")];
        items.push(if news.is_empty() {
            command("Look for new commits", "", "pr look")
        } else {
            command(
                "Get what is new",
                &format!("{news}; brings the checkout up to date"),
                "pr update",
            )
        });
        let mine = self.to_post().len();
        if mine > 0 {
            items.push(command(
                "Post your comments on GitHub",
                &format!("{}; you see them first", plural(mine, "comment")),
                "pr post",
            ));
        }
        items.push(command("Another pull request", "", "pr list"));
        let title = format!("{}, {}: {}", p.name, p.state.to_lowercase(), p.title);
        self.menu = Some(Menu::new(title, items));
    }

    pub(super) fn offer_pulls(&mut self, l: &PullList) {
        self.flash = None;
        let item = |p: &PullEntry, mine: bool| {
            let draft = if p.draft { "draft, " } else { "" };
            let by = if mine {
                String::new()
            } else {
                format!("by {}, waits for your review, ", p.by)
            };
            let hint = format!("{}  {by}{draft}{}", p.name, ago(p.ago));
            Item::new(p.title.as_str(), hint, Pick::Pull(p.name.clone()))
        };
        let reviews = l.reviews.iter().map(|p| item(p, false));
        let items: Vec<_> = reviews
            .chain(l.mine.iter().map(|p| item(p, true)))
            .collect();
        let title = if items.is_empty() {
            "None of yours is open, and none waits for your review. Paste a link"
        } else {
            "Open a pull request: pick one, or paste a link"
        };
        self.menu = Some(Menu::new(title, items).searched().with_links());
    }

    /// The comments that their writer hasn't given the agent yet.
    fn to_post(&self) -> Vec<&Thread> {
        let waits = |t: &&Thread| t.stands == Stands::Unsent;
        self.notes.iter().filter(waits).collect()
    }

    fn post_notes(&mut self) {
        let said = |t: &&Thread| {
            let last = t.said.iter().rposition(|s| s.agent).map_or(0, |i| i + 1);
            let own: Vec<_> = t.said[last..].iter().map(|s| s.text.as_str()).collect();
            let side = if t.at.side == Side::Old {
                " (removed)"
            } else {
                ""
            };
            let at = format!("{}:{}{side}", t.at.file, t.at.line);
            let id = t.id;
            (
                at,
                PullNote {
                    id,
                    text: own.join("\n\n"),
                },
            )
        };
        let all: Vec<_> = self.to_post().iter().map(said).collect();
        if all.is_empty() {
            return self.flash(
                "There are no comments of yours to post. /pr comment TEXT posts one on the whole.",
            );
        }
        self.offer_post(String::new(), &all);
    }

    /// Shows what would be posted, and where.
    fn offer_post(&mut self, text: String, notes: &[(String, PullNote)]) {
        let Some(p) = self.pull.clone() else { return };
        let mut about: Vec<String> = text.lines().map(str::to_owned).collect();
        for (at, n) in notes {
            about.push(format!("{at}  {}", n.text));
        }
        let title = format!(
            "Post this on {}, in your name? Whoever can see it there reads it.",
            p.name
        );
        // All of it is there to be read, however much it is.
        if about.len() > SHOWN || about.iter().map(String::len).sum::<usize>() > SHOWN * 80 {
            self.note(format!(
                "To be posted on {}:\n\n{}",
                p.name,
                about.join("\n")
            ));
            self.reveal = Some(self.entries.len() - 1);
            about = vec!["All of it is above, in the conversation.".to_owned()];
        }
        let post = Ask::PullPost {
            session: self.session.clone(),
            text,
            notes: notes.iter().map(|n| n.1.clone()).collect(),
        };
        let items = vec![
            Item::new("Don't post", "it stays as it is", Pick::Nothing),
            Item::new("Post on GitHub", "", Pick::Act(Box::new(post))),
        ];
        self.menu = Some(Menu::new(title, items).about(about));
    }

    pub(super) fn pull_is(&mut self, now: cheaphand_protocol::PullOf) {
        self.pull = Some(now);
    }

    pub(super) fn pull_looked_at(&mut self) {
        let Some(p) = &self.pull else { return };
        let news = p.news();
        self.flash(if news.is_empty() {
            format!("Nothing is new. It is {}.", p.state.to_lowercase())
        } else {
            format!("There is something new: {news}. /pr update gets it.")
        });
    }

    /// Asks for the changes of the pull request, to show them in the conversation.
    pub fn read_pull(&mut self) {
        if let Some(p) = &self.pull {
            let url = p.url();
            self.ask(Ask::PullRead { url });
        }
    }

    pub(super) fn show_pull(&mut self, p: Pulled) {
        if files_in(&p.diff).is_empty() {
            return self.note("The pull request changes nothing.");
        }
        let at = self.entries.len();
        self.show_changes(p.diff);
        self.reveal = Some(at);
    }

    fn show_changes(&mut self, diff: String) {
        let e = self.add(Body::Changed {
            turn: String::new(),
            files: files_in(&diff),
            diff,
        });
        e.open = Some(true);
    }

    /// The changes that the agent sent for review, to pick one from.
    pub(super) fn offer_reviews(&mut self, all: &[SessionEntry]) {
        let about = all.iter().find(|s| s.id == self.session).map(|s| &s.about);
        let sent = about.into_iter().flat_map(|a| &a.attachments);
        self.reviews = sent.filter(|a| a.review.is_some()).cloned().collect();
        let item = |a: &Attachment| {
            let r = a.review.as_deref()?;
            let files = plural(r.files as usize, "file");
            let new = if r.new { ", new" } else { "" };
            let hint = format!("+{} \u{2212}{}, {files}{new}", r.add, r.del);
            let name = format!("#{} {}", r.number, a.name);
            Some(Item::new(name, hint, Pick::Review(a.id)))
        };
        let items: Vec<Item> = self.reviews.iter().filter_map(item).collect();
        match &items[..] {
            [] => self.note(
                "The agent of this session has sent you nothing to review. /send-review asks it to.",
            ),
            [one] => self.pick(one.pick.clone()),
            _ => self.menu = Some(Menu::new("Sent to you for review", items)),
        }
    }

    /// Asks for a change that was sent for review, to show it in the conversation.
    pub fn read_review(&mut self, id: u64) {
        if let Some(of) = self.reviews.iter().find(|a| a.id == id) {
            self.read_sent(of.clone());
        }
    }

    /// The same for one that is known from elsewhere, such as the inbox.
    pub fn read_sent(&mut self, of: Attachment) {
        self.ask(Ask::ReviewRead {
            session: self.session.clone(),
            of: Box::new(of),
        });
    }

    pub(super) fn show_review(&mut self, of: &Attachment, now: Reviewed) {
        let Some(r) = of.review.as_deref() else {
            return;
        };
        let mut head = format!("#{} {}", r.number, of.name);
        if !now.base.is_empty() && !now.branch.is_empty() {
            head.push_str(&format!(", {} into {}", now.branch, now.base));
        }
        let mut text = r.body.clone();
        if let Some(rb) = r.rb.as_ref().filter(|rb| !rb.link.is_empty()) {
            text.push_str(&format!(
                "\n\nIn review-base, while `rb web` runs: {}",
                rb.link
            ));
        }
        if now.kept {
            text.push_str("\n\n*Its branch is gone. This is how it was when it was sent.*");
        }
        if !now.commits.is_empty() {
            let one = |c: &Commit| {
                let sha = c.sha.get(..7).unwrap_or(&c.sha);
                format!("- `{sha}` {}", c.subject)
            };
            let all: Vec<_> = now.commits.iter().map(one).collect();
            text.push_str(&format!("\n\n{}", all.join("\n")));
        }
        let at = self.entries.len();
        let text = text.trim().to_owned();
        self.add(Body::Summary { head, text }).open = Some(true);
        if now.diff.is_empty() {
            self.note("Nothing is changed any more.");
        } else {
            self.show_changes(now.diff);
        }
        self.reveal = Some(at);
    }
}

/// How long ago that was, as people say it.
fn ago(ms: u64) -> String {
    let (n, of) = match ms / 60_000 {
        0 => return "just now".to_owned(),
        m @ 1..60 => (m, "minute"),
        m @ 60..2880 => (m / 60, "hour"),
        m => (m / 1440, "day"),
    };
    format!("{} ago", plural(n as usize, of))
}

/// The files that a diff changes.
fn files_in(diff: &str) -> Vec<FileChange> {
    let mut out: Vec<FileChange> = Vec::new();
    let mut inside = false;
    for l in diff.lines() {
        if let Some(rest) = l.strip_prefix("diff --git ") {
            let path = rest.rsplit_once(" b/").map_or(rest, |x| x.1);
            out.push(FileChange {
                path: path.trim_end_matches('"').to_owned(),
                kind: "modified".to_owned(),
                ..FileChange::default()
            });
            inside = false;
        }
        let Some(f) = out.last_mut() else { continue };
        if l.starts_with("@@") {
            inside = true;
        } else if inside {
            f.add += u64::from(l.starts_with('+'));
            f.del += u64::from(l.starts_with('-'));
        } else if l.starts_with("new file") {
            "added".clone_into(&mut f.kind);
        } else if l.starts_with("deleted file") {
            "deleted".clone_into(&mut f.kind);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use cheaphand_protocol::{Event, OpenSession, PullOf, Said, Sent, Spot, note_message};
    use serde_json::json;

    use super::*;

    fn chat() -> Chat {
        let mut c = Chat::new("/w", "/", OpenSession::default());
        c.session = "s".into();
        c.ready = true;
        c.pull = Some(PullOf {
            name: "acme/shop#142".into(),
            title: "Take the coupon off once".into(),
            state: "Open".into(),
            ..PullOf::default()
        });
        c
    }

    fn asks(c: &mut Chat) -> Vec<(String, serde_json::Value)> {
        let all = c.effects().into_iter();
        all.filter_map(|e| match e {
            Effect::Ask(a) => Some(a.request()),
            _ => None,
        })
        .collect()
    }

    #[test]
    fn nothing_is_posted_before_its_text_was_seen() {
        let mut c = chat();
        c.command("pr comment Thanks,\nI'll look.");
        assert!(asks(&mut c).is_empty());
        let m = c.menu.as_ref().unwrap();
        assert_eq!(m.about, ["Thanks,", "I'll look."]);
        assert!(m.title.contains("acme/shop#142"));
        // Enter alone doesn't.
        c.choose();
        assert!(asks(&mut c).is_empty());
        let said = |agent, text: &str| Said {
            by: String::new(),
            agent,
            text: text.into(),
            ..Said::default()
        };
        let note = |id, stands| Thread {
            id,
            stands,
            at: Spot {
                file: "a.rs".into(),
                line: 3,
                ..Spot::default()
            },
            said: vec![
                said(false, "old"),
                said(true, "answer"),
                said(false, "Why?"),
            ],
            ..Thread::default()
        };
        c.notes = vec![note(1, Stands::Unsent), note(2, Stands::Answered)];
        c.command("pr post");
        assert_eq!(c.menu.as_ref().unwrap().about, ["a.rs:3  Why?"]);
        c.menu.as_mut().unwrap().step(false);
        c.choose();
        let want = json!({"session": "s", "text": "", "notes": [{"id": 1, "text": "Why?"}]});
        assert_eq!(asks(&mut c), [("pull.post".to_owned(), want)]);
    }

    #[test]
    fn a_pull_request_that_cant_be_had_changes_nothing() {
        let mut c = chat();
        c.entries.clear();
        c.command("pr acme/shop#1");
        assert!(c.effects().contains(&Effect::Pull("acme/shop#1".into())));
        let ask = |c: &mut Chat| {
            c.open_pull("acme/shop#1");
            let mut all = c.effects();
            assert_eq!(all.len(), 1, "{all:?}");
            let Some(Effect::Ask(a)) = all.pop() else {
                panic!("nothing is asked")
            };
            let (method, params) = a.request();
            assert_eq!(
                (method.as_str(), &params["pull"]),
                ("session.open", &json!("acme/shop#1"))
            );
            assert_eq!(params["cwd"], json!(null));
            a
        };
        let a = ask(&mut c);
        assert_eq!(c.entries.len(), 1);
        c.open_pull("acme/shop#2");
        assert!(c.effects().is_empty(), "one at a time");
        c.answered(a, Err("You aren't signed in to GitHub.".into()));
        assert_eq!((c.session.as_str(), c.cwd.as_str()), ("s", "/w"));
        let said: Vec<_> = c.entries.iter().map(|e| &e.body).collect();
        assert!(matches!(said[..], [Body::Error(_)]), "{said:?}");

        // The other session takes its place once it is there, with what came before the answer.
        let a = ask(&mut c);
        let user = |t: &str| cheaphand_protocol::Event::User { text: t.into() };
        c.happened("t", user("hello").into());
        c.answered(a, Ok(json!({"session": "t"})));
        assert_eq!(c.session, "t");
        assert!(asks(&mut c).iter().any(|a| a.0 == "session.close"));
        assert!(c.entries.iter().any(|e| matches!(e.body, Body::User(_))));

        // One that is at work isn't left.
        let a = ask(&mut c);
        c.busy = true;
        c.answered(a, Ok(json!({"session": "u"})));
        assert_eq!(c.session, "t");
        let left = json!({"session": "u"});
        assert!(asks(&mut c).contains(&("session.leave".to_owned(), left)));
    }

    #[test]
    fn comments_that_were_sent_keep_code_and_words_apart() {
        let mut c = chat();
        let note = |id, root: &str, text: &str| Thread {
            id,
            root: root.into(),
            at: Spot {
                file: "a.rs".into(),
                line: 3,
                ..Spot::default()
            },
            code: "  sum - `c`".into(),
            said: vec![Said {
                text: text.into(),
                ..Said::default()
            }],
            ..Thread::default()
        };
        let (a, b) = (
            note(1, "/w", "Why?\n> quoted"),
            note(2, "/other", "And here?"),
        );
        let text = note_message(&[&a, &b]);
        c.happened("s", Event::User { text }.into());
        let Body::Summary { text, .. } = &c.entries.last().unwrap().body else {
            panic!("it isn't shown as comments")
        };
        assert_eq!(
            text,
            "#1 a.rs:3\n\n> `` sum - `c` ``\n\nWhy?\n> quoted\n\n#2 /other/a.rs:3\n\n> `` sum - `c` ``\n\nAnd here?"
        );
    }

    #[test]
    fn what_the_agent_sent_is_listed_and_shown() {
        let mut c = chat();
        let mut one = SessionEntry {
            id: "s".into(),
            ..SessionEntry::default()
        };
        c.offer_reviews(&[one.clone()]);
        let Some(Body::Note(t)) = c.entries.last().map(|e| &e.body) else {
            panic!("nothing is said")
        };
        assert!(t.contains("/send-review"), "{t}");
        let sent = |branch: &str, title: &str| Sent {
            root: "/w".into(),
            branch: branch.into(),
            base: "main".into(),
            title: title.into(),
            body: Some("It came off **twice**.".into()),
            files: 1,
            add: 2,
            del: 1,
            ..Sent::default()
        };
        let id = one.about.sent(sent("a", "Take it off once"), 1);
        c.effects();
        // The only one is shown right away.
        c.offer_reviews(&[one.clone()]);
        assert_eq!(c.effects(), [Effect::Review(id)]);
        c.read_review(id);
        let want = json!({"session": "s", "id": id});
        assert_eq!(asks(&mut c), [("review.read".to_owned(), want)]);
        let now = Reviewed {
            diff: "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n-1\n+2\n+3\n".into(),
            branch: "a".into(),
            base: "main".into(),
            commits: vec![Commit {
                sha: "ca78db6e5d0f".into(),
                subject: "Off once".into(),
                ..Commit::default()
            }],
            kept: false,
        };
        let of = one.about.attachments[0].clone();
        c.show_review(&of, now);
        let last: Vec<_> = c.entries.iter().rev().take(2).collect();
        assert!(matches!(&last[0].body, Body::Changed { files, .. } if files[0].add == 2));
        let Body::Summary { head, text } = &last[1].body else {
            panic!("{:?}", last[1].body)
        };
        assert_eq!(head, "#1 Take it off once, a into main");
        assert_eq!(text, "It came off **twice**.\n\n- `ca78db6` Off once");

        one.about.sent(sent("b", "Round it"), 2);
        c.offer_reviews(&[one]);
        let m = c.menu.as_ref().unwrap();
        let hints: Vec<_> = m
            .shown()
            .into_iter()
            .map(|i| (&*i.label, &*i.hint))
            .collect();
        let hint = "+2 \u{2212}1, 1 file, new";
        assert_eq!(
            hints,
            [("#2 Round it", hint), ("#1 Take it off once", hint)]
        );
    }

    #[test]
    fn a_link_that_is_pasted_into_the_list_can_be_picked() {
        let mut c = chat();
        let mine = PullEntry {
            name: "acme/shop#139".into(),
            title: "Round prices".into(),
            ..PullEntry::default()
        };
        c.offer_pulls(&PullList {
            mine: vec![mine],
            reviews: Vec::new(),
        });
        let m = c.menu.as_mut().unwrap();
        m.look_for("https://github.com/a/b/pull/7".into());
        assert_eq!(m.chosen().unwrap().label, "a/b#7");
        m.look_for("round".into());
        assert_eq!(
            (m.shown().len(), m.chosen().unwrap().label.as_str()),
            (1, "Round prices")
        );
        m.look_for("a/b#8".into());
        c.choose();
        assert!(c.effects().contains(&Effect::Pull("a/b#8".into())));
        c.command("pr 9");
        assert!(c.effects().contains(&Effect::Pull("acme/shop#9".into())));
    }

    #[test]
    fn a_diff_is_counted() {
        let f = files_in(
            "diff --git a/x y b/x y\nnew file mode 1\n--- /dev/null\n+++ b/x y\n@@ -0,0 +1 @@\n+a\ndiff --git a/z b/z\n--- a/z\n+++ b/z\n@@ -1 +1 @@\n--b\n+c\n",
        );
        let of = |f: &FileChange| (f.path.clone(), f.kind.clone(), f.add, f.del);
        assert_eq!(
            f.iter().map(of).collect::<Vec<_>>(),
            [
                ("x y".into(), "added".into(), 1, 0),
                ("z".into(), "modified".into(), 1, 1)
            ]
        );
    }
}
