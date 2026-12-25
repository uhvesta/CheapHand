//! review-base's pieces on the page with a diff.

use std::path::Path;
use std::sync::Arc;

use cheaphand_protocol::{NoteChange, Stands, Thread};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, Task, Window, div, px};
use rb_app::api::Api;
use rb_app::model;
use rb_app::ui::Workbench;
use tokio::sync::oneshot;

use super::Shell;
use crate::aside::{PageOf, Reading};
use crate::desk::{Action, Desk};
use crate::parts::{Feed, NAME, Post, Posted};

/// The pieces that are open.
pub(super) struct Parts {
    piece: Entity<Workbench>,
    feed: Feed,
    /// What they show, which reading of it, and the comments that they know.
    of: (PageOf, String),
    read: u64,
    rev: u64,
    /// Those who wait for the comments to have what they posted.
    wait: Vec<(u64, oneshot::Sender<Result<(), String>>)>,
    _posts: Task<()>,
}

impl Shell {
    /// Opens the pieces with the page, closes them with it, and keeps their comments in step.
    pub(super) fn mind_parts(&mut self, d: &Desk, window: &mut Window, cx: &mut Context<Self>) {
        let there = d.page.as_ref().and_then(|p| match &p.state {
            Reading::There(c) => Some((p, c)),
            _ => None,
        });
        let Some((p, c)) = there else {
            self.parts = None;
            return;
        };
        let chat = &d.in_view().chat;
        let threads = || {
            let root = p.root();
            // Those on the session's own folder are on its checkout too.
            let own = root.is_empty() || Path::new(&chat.cwd).starts_with(root);
            let on = |t: &&Thread| t.root == root || (own && t.root.is_empty());
            let on = chat.notes.iter().filter(on);
            on.collect::<Vec<_>>()
        };
        if c.files.is_empty() && threads().is_empty() {
            self.parts = None;
            return;
        }
        let of = (p.of.clone(), chat.session.clone());
        if self.parts.as_ref().is_none_or(|p| p.of != of) {
            let (feed, mut posts) = Feed::new(c);
            feed.tell(&threads());
            let runtime = self.runtime.clone();
            let spawn: rb_app::Spawner = Arc::new(move |f| drop(runtime.spawn(f)));
            let editor = model::Editor::new(Api::new(feed.clone()));
            let mac = cfg!(target_os = "macos");
            let piece = cx.new(|cx| Workbench::piece(editor, NAME, mac, spawn, window, cx));
            let hear = cx.spawn_in(window, async move |this, cx| {
                while let Some(post) = posts.recv().await {
                    let took = this.update_in(cx, |this, window, cx| this.posted(post, window, cx));
                    if took.is_err() {
                        return;
                    }
                }
            });
            self.parts = Some(Parts {
                piece,
                feed,
                of,
                read: p.read,
                rev: chat.notes_rev,
                wait: Vec::new(),
                _posts: hear,
            });
            return;
        }
        let Some(parts) = &mut self.parts else { return };
        let news = (p.read, chat.notes_rev);
        if (parts.read, parts.rev) != news {
            if parts.read != p.read {
                parts.feed.renew(c);
            }
            (parts.read, parts.rev) = news;
            parts.feed.tell(&threads());
            parts.piece.update(cx, |w, cx| {
                w.send(model::Action::Changed(NAME.to_owned()), cx);
            });
        }
        let done = |ticket: u64| d.noted.iter().find(|n| n.0 == ticket);
        for (ticket, tell) in std::mem::take(&mut parts.wait) {
            match done(ticket) {
                Some((_, r)) => drop(tell.send(r.clone())),
                None => parts.wait.push((ticket, tell)),
            }
        }
    }

    /// How the comments stand, for a test.
    #[doc(hidden)]
    pub fn notes(&self) -> Vec<(u64, Stands)> {
        let all = |d: &Desk| {
            let of = d.in_view().chat.notes.iter();
            of.map(|t| (t.id, t.stands)).collect()
        };
        self.store.with_state(all)
    }

    /// Whether a page is open, for a test.
    #[doc(hidden)]
    pub fn has_page(&self) -> bool {
        self.store.with_state(|d| d.page.is_some())
    }

    fn posted(&mut self, (post, tell): Posted, window: &mut Window, cx: &mut Context<Self>) {
        self.tickets += 1;
        let ticket = self.tickets;
        if let Some(p) = &mut self.parts {
            p.wait.push((ticket, tell));
        }
        let send = matches!(post, Post::Reply { .. });
        let change = self.store.with_state(|d| match post {
            Post::Comment { at, text } => NoteChange::Add {
                root: d.page.as_ref().map_or("", |p| p.root()).to_owned(),
                code: d.code_at(&at),
                at,
                text,
            },
            Post::Reply { id, text } => NoteChange::Reply { id, text },
            Post::Resolve { id, on } => {
                // One that the agent never saw is only taken away.
                let mine = |t: &Thread| {
                    t.id == id && t.stands == Stands::Unsent && t.said.iter().all(|s| !s.agent)
                };
                if on && d.in_view().chat.notes.iter().any(mine) {
                    NoteChange::Remove { id }
                } else {
                    NoteChange::Resolve { id, on }
                }
            }
        });
        let action = Action::Note {
            ticket,
            change,
            send,
        };
        self.send(action, window, cx);
    }

    /// The word that puts the two sides of the diff beside each other, or into one again.
    pub(super) fn split_word(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let piece = &self.parts.as_ref()?.piece;
        let diff = piece.read(cx).read(|s| s.diff);
        let piece = piece.downgrade();
        let word = div()
            .id("split")
            .text_size(px(12.5))
            .text_color(l.faint)
            .cursor_pointer()
            .hover(move |s| s.text_color(l.text))
            .on_click(move |_, _, cx| {
                let to = model::DiffOptions {
                    split: !diff.split,
                    ..diff
                };
                piece
                    .update(cx, |w, cx| w.send(model::Action::SetDiff(to), cx))
                    .ok();
            })
            .child(if diff.split { "Unified" } else { "Split" });
        Some(word.into_any_element())
    }

    pub(super) fn pieces(&self) -> AnyElement {
        div()
            .flex_1()
            .min_h_0()
            .children(self.parts.as_ref().map(|p| p.piece.clone()))
            .into_any_element()
    }
}
