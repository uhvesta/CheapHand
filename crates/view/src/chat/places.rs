//! One list to go to anything from: the changes that the agent sent for review, and the other
//! sessions, each with what waits for its user there. And the way back to the one before.

use cheaphand_protocol::{Attachment, SessionEntry, Standing, Stands};
use cheaphand_text::plural;

use super::Chat;
use crate::chat::ask::Ask;
use crate::menu::{Item, Menu, Pick};

impl Chat {
    /// `/go`, with words to look for, or `-` for the session before.
    pub(super) fn go_to(&mut self, words: &str) {
        if words != "-" {
            words.clone_into(&mut self.seeks);
            return self.ask(Ask::Places);
        }
        match self.before.clone() {
            Some(session) => self.open(&session),
            None => self.flash("There is no session to go back to yet."),
        }
    }

    /// The session that this one took the place of, if there was one.
    pub fn before(&self) -> Option<&str> {
        self.before.as_deref()
    }

    pub(super) fn offer_places(&mut self, all: &[SessionEntry]) {
        let open = |s: &&SessionEntry| s.about.standing != Standing::Archived;
        let (own, others): (Vec<_>, Vec<_>) =
            { all.iter().filter(open) }.partition(|s| s.id == self.session);
        let mut items: Vec<Item> = Vec::new();
        for s in &own {
            items.extend(self.items_under(s, "", |_| true));
        }
        for s in others {
            items.push(self.session_item(s));
            items.extend(self.items_under(s, "  ", |new| new));
        }
        if items.is_empty() {
            return self.note("There is nowhere else to go yet.");
        }
        let mut menu = Menu::new("Go to", items).searched();
        for c in std::mem::take(&mut self.seeks).chars() {
            menu.seek(Some(c));
        }
        self.menu = Some(menu);
    }

    /// The reviews of a session that its user isn't through with.
    fn items_under(&self, s: &SessionEntry, inset: &str, wants: fn(bool) -> bool) -> Vec<Item> {
        let item = |a: &Attachment| {
            let r = a.review.as_deref()?;
            if r.done || !wants(r.new) {
                return None;
            }
            let answers = self.busy && s.id == self.session && { self.notes.iter() }
                .any(|t| t.root == a.target && t.stands == Stands::Sent);
            let turn = match () {
                () if answers => "the agent is answering",
                () if r.new => "new, waits for you",
                () => "waits for you",
            };
            let files = plural(r.files as usize, "file");
            let hint = format!("{turn}, +{} \u{2212}{}, {files}", r.add, r.del);
            let pick = Pick::ReviewIn(s.id.clone(), Box::new(a.clone()));
            Some(Item {
                unread: r.new,
                ..Item::new(format!("{inset}#{} {}", r.number, a.name), hint, pick)
            })
        };
        s.about.attachments.iter().filter_map(item).collect()
    }

    /// Shows a review, once the session that it is of is there.
    pub(super) fn go_to_review(&mut self, session: &str, a: Attachment) {
        if session == self.session {
            self.show_sent(a);
        } else {
            self.open(session);
            self.then = Some(a);
        }
    }

    /// The session is there, and so may be what was wanted of it.
    pub(super) fn show_then(&mut self) {
        if let Some(a) = self.then.take() {
            self.show_sent(a);
        }
    }

    fn show_sent(&mut self, a: Attachment) {
        let id = a.id;
        self.reviews.retain(|o| o.id != id);
        self.reviews.push(a);
        self.pick(Pick::Review(id));
    }
}

#[cfg(test)]
mod tests {
    use cheaphand_protocol::{OpenSession, Sent};
    use serde_json::{Value, json};

    use super::*;
    use crate::chat::Effect;
    use crate::entry::Body;

    fn session(id: &str, title: &str, sent: &[(&str, bool)]) -> SessionEntry {
        let mut s = SessionEntry {
            id: id.into(),
            title: title.into(),
            ..SessionEntry::default()
        };
        for (title, new) in sent {
            let review = Sent {
                branch: (*title).into(),
                title: (*title).into(),
                files: 1,
                add: 2,
                ..Sent::default()
            };
            s.about.sent(review, 1);
            s.about.attachments[0].review.as_mut().unwrap().new = *new;
        }
        s
    }

    fn chat() -> Chat {
        let mut c = Chat::new("/w", "", OpenSession::default());
        c.session = "here".into();
        c.add(Body::User("Fix it.".into()));
        c
    }

    fn asks(c: &mut Chat) -> Vec<(String, Value)> {
        let all = c.effects().into_iter();
        all.filter_map(|e| match e {
            Effect::Ask(a) => Some(a.request()),
            _ => None,
        })
        .collect()
    }

    fn labels(c: &Chat) -> Vec<String> {
        let all = c.menu.as_ref().unwrap().shown();
        all.into_iter().map(|i| i.label.clone()).collect()
    }

    #[test]
    fn reviews_and_sessions_are_in_one_list() {
        let mut c = chat();
        let all = [
            session("a", "Charge once", &[("Key", true), ("Retry", false)]),
            session("here", "Coupon", &[("Round it", false), ("Off once", true)]),
        ];
        c.offer_places(&all);
        // Of the others only what is new is there.
        assert_eq!(
            labels(&c),
            ["#2 Off once", "#1 Round it", "Charge once", "  #1 Key"]
        );
        let mut done = all[1].clone();
        done.about.attachments[0].review.as_mut().unwrap().done = true;
        c.offer_places(&[done]);
        assert_eq!(labels(&c), ["#1 Round it"]);
        c.command("go key");
        assert_eq!(
            asks(&mut c),
            [("session.list".to_owned(), json!({"cwd": ""}))]
        );
        c.offer_places(&all);
        assert_eq!(labels(&c), ["  #1 Key"]);
    }

    #[test]
    fn a_review_of_another_session_shows_once_that_is_open() {
        let mut c = chat();
        let other = session("a", "Charge once", &[("Key", true)]);
        c.pick(Pick::ReviewIn(
            "a".into(),
            Box::new(other.about.attachments[0].clone()),
        ));
        let has_review = |all: &[Effect]| all.iter().any(|e| matches!(e, Effect::Review(1)));
        assert!(!has_review(&c.effects()));
        c.session = "a".into();
        c.add(Body::User("Charge it once.".into()));
        c.show_then();
        assert!(has_review(&c.effects()));
        // And back, and there again.
        let opens = |c: &mut Chat| {
            let all = asks(c).into_iter();
            all.filter(|a| a.0 == "session.open")
                .map(|a| a.1["resume"].clone())
                .collect::<Vec<_>>()
        };
        c.command("go -");
        assert_eq!(opens(&mut c), ["here"]);
        c.session = "here".into();
        c.add(Body::User("Fix it.".into()));
        c.command("go -");
        assert_eq!(opens(&mut c), ["a"]);
    }
}
