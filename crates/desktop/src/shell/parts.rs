//! review-base's pieces on the page with a diff.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, Task, Window, div, px};
use rb_app::api::Api;
use rb_app::model;
use rb_app::ui::Workbench;
use tokio::sync::oneshot;

use super::Shell;
use crate::aside::Reading;
use crate::desk::{Action, Desk};
use crate::parts::{Feed, NAME, Post, Posted};

/// The pieces that are open.
pub(super) struct Parts {
    piece: Entity<Workbench>,
    feed: Feed,
    /// What they show, and the comments that they know.
    of: u64,
    rev: u64,
    /// Those who wait for the comments to have what they posted.
    wait: Vec<oneshot::Sender<()>>,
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
        let session = d.in_view().chat.session.as_str();
        let mut h = DefaultHasher::new();
        (p.of, c.lines.len(), session).hash(&mut h);
        let of = h.finish();
        if self.parts.as_ref().is_none_or(|p| p.of != of) {
            let (feed, mut posts) = Feed::new(c);
            feed.tell(&d.notes, session);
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
                rev: d.notes.rev,
                wait: Vec::new(),
                _posts: hear,
            });
            return;
        }
        if let Some(parts) = &mut self.parts
            && parts.rev != d.notes.rev
        {
            parts.rev = d.notes.rev;
            parts.feed.tell(&d.notes, session);
            for w in parts.wait.drain(..) {
                w.send(()).ok();
            }
            parts.piece.update(cx, |w, cx| {
                w.send(model::Action::Changed(NAME.to_owned()), cx);
            });
        }
    }

    /// How the comments stand, for a test.
    #[doc(hidden)]
    pub fn notes(&self) -> Vec<(u64, crate::notes::Stands)> {
        let of = |d: &Desk| d.notes.threads.iter().map(|t| (t.id, t.stands)).collect();
        self.store.with_state(of)
    }

    /// Whether a page is open, for a test.
    #[doc(hidden)]
    pub fn has_page(&self) -> bool {
        self.store.with_state(|d| d.page.is_some())
    }

    fn posted(&mut self, (post, tell): Posted, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.parts {
            p.wait.push(tell);
        }
        let action = match post {
            Post::Comment { at, text } => Action::AddNote { at, text },
            Post::Reply { id, text } => Action::SendReply { id, text },
            Post::Resolve { id, on } => {
                let unsent = self.store.with_state(|d| {
                    let mut all = d.notes.threads.iter();
                    all.any(|t| t.id == id && t.stands == crate::notes::Stands::Unsent)
                });
                if on && unsent {
                    Action::Unwrite(id)
                } else {
                    Action::Resolve(id)
                }
            }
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
