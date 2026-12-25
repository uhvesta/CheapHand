//! review-base's pieces on the page with a diff.

use std::path::Path;
use std::sync::Arc;

use cheaphand_protocol::{NoteChange, Stands, Thread};
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, Keystroke, Subscription, Task, WeakEntity, Window, div, px,
};
use rb_app::api::{Api, Side};
use rb_app::model;
use rb_app::ui::Workbench;
use tokio::sync::oneshot;

use super::Shell;
use super::reach::Reach as _;
use crate::aside::{PageOf, Reading};
use crate::desk::{Action, Desk};
use crate::drafts::Place;
use crate::parts::{Feed, NAME, Post, Posted};

/// The pieces that are open.
pub(super) struct Parts {
    piece: Entity<Workbench>,
    feed: Feed,
    /// What they show, which reading of it, and the comments that they know.
    of: (PageOf, String),
    read: u64,
    rev: u64,
    /// The list of files makes room for the diff, and is there when it is asked for.
    narrow: bool,
    /// Those who wait for the comments to have what they posted.
    wait: Vec<(u64, oneshot::Sender<Result<(), String>>)>,
    /// The checkout that they are of.
    root: String,
    /// Where a comment is being written, whether it is on its way, and whether the box is still to
    /// get what was written there before.
    at: Option<Place>,
    goes: bool,
    fills: bool,
    _posts: Task<()>,
    _watch: Subscription,
}

/// Puts `text` into the comment box that just opened, as if it was typed, once that is drawn and
/// has the keys.
fn fill(piece: WeakEntity<Workbench>, text: String, window: &Window) {
    window.on_next_frame(move |window, _| {
        window.on_next_frame(move |window, cx| {
            let empty = piece.read_with(cx, |w, _| {
                w.read(|s| s.composer.as_ref().is_some_and(|c| c.text.is_empty()))
            });
            if empty.unwrap_or(false) {
                let key = Keystroke {
                    key_char: Some(text),
                    ..Keystroke::default()
                };
                window.dispatch_keystroke(key, cx);
            }
        });
    });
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
            let watch = cx.observe_in(&piece, window, |this, _, window, cx| {
                this.mind_comment(window, cx);
            });
            self.parts = Some(Parts {
                piece,
                root: p.root().to_owned(),
                at: None,
                goes: false,
                fills: false,
                _watch: watch,
                feed,
                of,
                read: p.read,
                rev: chat.notes_rev,
                narrow: false,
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

    /// Keeps what is being written on a line, and puts it into the box again when that opens.
    fn mind_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(parts) = &mut self.parts else { return };
        let session = &parts.of.1;
        let now = parts.piece.read(cx).read(|s| {
            let c = s.composer.as_ref()?;
            let at = Place {
                session: session.clone(),
                root: parts.root.clone(),
                file: c.path.clone(),
                old: c.side == Side::Base,
                from: c.from,
                line: c.line,
                reply: c.reply_to,
            };
            Some((at, c.text.clone(), c.sending))
        });
        let kept = |at: &Place| self.store.with_state(|d| d.drafts.comment(at).to_owned());
        let (at, text) = match now {
            Some((at, text, goes)) => {
                if parts.at.as_ref() != Some(&at) {
                    parts.at = Some(at.clone());
                    let had = kept(&at);
                    parts.fills = !had.is_empty() && text.is_empty();
                    if parts.fills {
                        fill(parts.piece.downgrade(), had, window);
                    }
                }
                parts.goes = goes;
                if parts.fills && text.is_empty() {
                    return;
                }
                parts.fills = false;
                (at, text)
            }
            None => {
                let sent = std::mem::take(&mut parts.goes);
                let at = parts.at.take();
                cx.notify();
                let Some(at) = at.filter(|_| sent) else {
                    return;
                };
                (at, String::new())
            }
        };
        if kept(&at) != text {
            self.send(Action::Jot { at, text }, window, cx);
        }
    }

    /// The button that opens the comment again that was begun here last, while none is open.
    pub(super) fn unfinished(&self) -> Option<AnyElement> {
        let l = self.look;
        let parts = self.parts.as_ref().filter(|p| p.at.is_none())?;
        let at = self.store.with_state(|d| {
            let Reading::There(c) = &d.page.as_ref()?.state else {
                return None;
            };
            let at = &d.drafts.last_comment(&parts.of.1, &parts.root)?.at;
            let there = at.reply.is_some() || c.files.iter().any(|f| f.name == at.file);
            there.then(|| at.clone())
        })?;
        let piece = parts.piece.downgrade();
        let word = div()
            .id("unfinished")
            .flex_none()
            .text_size(px(12.5))
            .text_color(l.accent)
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                let go = match at.reply {
                    Some(id) => model::Action::StartReply(id),
                    None => model::Action::StartComment {
                        path: at.file.clone(),
                        side: if at.old { Side::Base } else { Side::Head },
                        from: at.from,
                        line: at.line,
                    },
                };
                piece.update(cx, |w, cx| w.send(go, cx)).ok();
            })
            .child("Go on with your comment");
        Some(word.into_any_element())
    }

    /// The comment that is being written, for a test.
    #[doc(hidden)]
    pub fn comment(&self, cx: &gpui::App) -> Option<String> {
        let piece = &self.parts.as_ref()?.piece;
        piece
            .read(cx)
            .read(|s| s.composer.as_ref().map(|c| c.text.clone()))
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
            .reach(&l)
            .child(if diff.split { "Unified" } else { "Split" });
        Some(word.into_any_element())
    }

    /// Puts the list of files away where both have no room, and back where they do.
    pub(super) fn mind_files(&mut self, narrow: bool, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.parts
            && p.narrow != narrow
        {
            p.narrow = narrow;
            p.piece.update(cx, |w, cx| {
                if w.read(|s| s.file_tree) == narrow {
                    w.send(model::Action::ToggleFileTree, cx);
                }
            });
        }
    }

    /// The word that shows the files, or the diff again, where there is only room for one.
    pub(super) fn files_word(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let p = self.parts.as_ref().filter(|p| p.narrow)?;
        let open = p.piece.read(cx).read(|s| s.file_tree);
        let piece = p.piece.downgrade();
        let word = div()
            .id("files-list")
            .flex_none()
            .text_size(px(12.5))
            .text_color(if open { l.accent } else { l.faint })
            .cursor_pointer()
            .hover(move |s| s.text_color(l.text))
            .on_click(move |_, _, cx| {
                piece
                    .update(cx, |w, cx| w.send(model::Action::ToggleFileTree, cx))
                    .ok();
            })
            .reach(&l)
            .child("Files");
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
