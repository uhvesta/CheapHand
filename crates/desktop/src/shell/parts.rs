//! review-base's pieces on the page with a diff.

use std::path::Path;
use std::sync::Arc;

use crate::look::px;
use cheaphand_protocol::{FolderFiles, NoteChange, Stands, Thread};
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, Keystroke, MouseMoveEvent, Subscription, Task, WeakEntity, Window,
    div,
};
use rb_app::api::{Api, Side};
use rb_app::model;
use rb_app::ui::Workbench;
use serde_json::json;
use tokio::sync::oneshot;

use super::Shell;
use crate::aside::{PageOf, Reading};
use crate::desk::{Action, Desk};
use crate::drafts::Place;
use crate::parts::{Around, Checkout, Feed, NAME, Post, Posted};
use crate::subs::KEPT;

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
        self.keep_seen();
        let there = d.page.as_ref().and_then(|p| match &p.state {
            Reading::There(c) => Some((p, c)),
            _ => None,
        });
        let done = |ticket: u64| d.noted.iter().find(|n| n.0 == ticket);
        for parts in self.parts.iter_mut().chain(&mut self.shelf) {
            for (ticket, tell) in std::mem::take(&mut parts.wait) {
                match done(ticket) {
                    Some((_, r)) => drop(tell.send(r.clone())),
                    None => parts.wait.push((ticket, tell)),
                }
            }
        }
        self.shelf
            .retain(|p| d.talks.iter().any(|t| t.chat.session == p.of.1));
        let Some((p, c)) = there else {
            self.shelve();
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
        let says = !p.head.body.is_empty() || !p.head.commits.is_empty();
        let of = (p.of.clone(), chat.session.clone());
        // Its files can be looked at all the same, once somebody wants to.
        let looks = matches!(&p.of, PageOf::Checkout(r) if self.browses.as_ref() == Some(r))
            || d.define.as_ref().is_some_and(|g| g.at > self.defined);
        if c.files.is_empty() && threads().is_empty() && !says && !looks {
            self.parts = None;
            return;
        }
        // Where the code is: for a turn, the checkout of the session.
        let dir = match (&p.of, p.root.as_str()) {
            (PageOf::Turn(_), "") => chat.folder.root.clone(),
            (_, root) => root.to_owned(),
        };
        let around = Around {
            waits: d.in_view().unsent(),
            posts: chat.pull.as_ref().is_some_and(|i| i.url() == p.url),
            folder: cheaphand_text::tilde(&dir, &chat.home),
        };
        if self.parts.as_ref().is_some_and(|p| p.of != of) {
            self.shelve();
        }
        if self.parts.is_none()
            && let Some(at) = self.shelf.iter().position(|p| p.of == of)
        {
            let mut had = self.shelf.remove(at);
            // Whatever is different by now is read anew.
            had.read = u64::MAX;
            self.parts = Some(had);
        }
        if self.parts.is_none() {
            let checkout = (!dir.is_empty()).then(|| {
                let (server, host) = (self.server.clone(), chat.host.clone());
                let names = {
                    let (server, host, dir) = (server.clone(), host.clone(), dir.clone());
                    move |mut ask: serde_json::Value| {
                        ask["root"] = json!(dir);
                        server.call(&host, "code.names", ask)
                    }
                };
                let dir = dir.clone();
                let read = move |path: &str| -> tca::BoxFuture<Result<String, String>> {
                    let ask = json!({"cwd": dir, "path": path});
                    let answer = server.call(&host, "file.read", ask);
                    Box::pin(async move {
                        let v = answer.await?;
                        match v["text"].as_str().filter(|_| v["gone"] != true) {
                            Some(text) => Ok(text.to_owned()),
                            None => Err("The file isn't there any more.".to_owned()),
                        }
                    })
                };
                Checkout {
                    read: Arc::new(read),
                    names: Arc::new(names),
                }
            });
            let whole = checkout.is_some();
            let (feed, mut posts) = Feed::new(c, checkout);
            feed.tell(&threads());
            feed.say(p, &around);
            feed.see(self.seen.get(&of).cloned().unwrap_or_default());
            if !dir.is_empty() {
                self.list_files(&dir, &chat.host, cx);
            }
            let runtime = self.runtime.clone();
            let spawn: rb_app::Spawner = Arc::new(move |f| drop(runtime.spawn(f)));
            let editor = model::Editor::new(Api::new(feed.clone()));
            let mac = cfg!(target_os = "macos");
            let view = if p.asks() {
                model::View::Conversation
            } else if c.files.is_empty() && looks {
                model::View::Editor
            } else {
                model::View::Files
            };
            let piece = cx.new(|cx| Workbench::piece(editor, NAME, view, mac, spawn, window, cx));
            if whole {
                // Go to definition, its peek and the uses, which take the code of the checkout.
                let all = model::Action::Settings {
                    terminal: false,
                    uh: true,
                    uh_extras: true,
                    calls_panel: false,
                };
                piece.update(cx, |w, cx| w.send(all, cx));
            }
            if !whole {
                // The editor has nothing to show of the rest.
                let only = model::DiffOptions {
                    changes_only: true,
                    ..Default::default()
                };
                piece.update(cx, |w, cx| w.send(model::Action::SetDiff(only), cx));
            }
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
                this.mind_names(cx);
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
        let said = parts.feed.say(p, &around);
        if said || (parts.read, parts.rev) != news {
            if parts.read != p.read {
                parts.feed.renew(c);
            }
            (parts.read, parts.rev) = news;
            parts.feed.tell(&threads());
            parts.piece.update(cx, |w, cx| {
                w.send(model::Action::Changed(NAME.to_owned()), cx);
            });
        }
    }

    /// Puts the pieces away as they are: what is open in them, how far down, and a comment that is
    /// being written.
    fn shelve(&mut self) {
        self.shelf.extend(self.parts.take());
        let old = self.shelf.len().saturating_sub(KEPT);
        self.shelf.drain(..old);
    }

    /// Has the code read once somebody waits for where a name is defined, and goes to the name that
    /// was pressed elsewhere.
    fn mind_names(&mut self, cx: &mut Context<Self>) {
        let Some(parts) = &self.parts else { return };
        let (there, waits) = parts.piece.read(cx).read(|s| {
            let waits = s.pending_def.as_ref().map(|(w, _)| {
                let known = s.said_of(w) != rb_app::names::Said::Waiting;
                (w.side == Side::Base, known.then(|| w.path.clone()))
            });
            (s.detail().is_some(), waits)
        });
        if let Some((base, known)) = waits {
            parts.feed.want(base);
            if let Some(file) = known {
                parts.feed.want_all(base, &file);
            }
        }
        let at = self.defined;
        let go = self.store.with_state(|d| {
            let g = d.define.as_ref().filter(|g| g.at > at)?;
            let here = d.page.as_ref().is_some_and(|p| p.root() == g.root);
            here.then(|| g.clone())
        });
        let Some(go) = go.filter(|_| there) else {
            return;
        };
        self.defined = go.at;
        let word = model::Word {
            path: go.path.clone(),
            line: go.line,
            word: go.word,
            side: Side::Head,
            col: Some(go.col),
        };
        parts.piece.update(cx, |w, cx| {
            w.send(model::Action::OpenInEditor(go.path.clone()), cx);
            w.send(model::Action::GoToLine(go.path, go.line), cx);
            w.send(model::Action::GoToDefinition(word), cx);
        });
    }

    /// Whether the page went to all names that it was asked for.
    fn define_done(&self) -> bool {
        let at = self.defined;
        self.store
            .with_state(|d| d.define.as_ref().is_none_or(|g| g.at <= at))
    }

    /// Goes to the definition of the name that was pressed last on the page, or shows it under its
    /// line.
    pub(super) fn on_definition(&mut self, peek: bool, cx: &mut Context<Self>) {
        let Some(parts) = &self.parts else { return };
        let go = parts.piece.read(cx).read(|s| {
            // What shows under a line is gone to next, unless another name was pressed since.
            let shows = s.def_peek.as_ref().is_some_and(|p| {
                let same = s.highlight.as_ref().is_none_or(|w| *w == p.word);
                !p.places.is_empty() && same
            });
            match &s.highlight {
                _ if shows && !peek => model::Action::DefPeekGo,
                Some(w) if peek => model::Action::PeekDefinition(w.clone()),
                Some(w) => model::Action::GoToDefinition(w.clone()),
                None => model::Action::Notice("Press a name first, then F12.".into()),
            }
        });
        parts.piece.update(cx, |w, cx| w.send(go, cx));
    }

    /// Back to where the last jump to a definition came from.
    pub(super) fn on_back(&mut self, cx: &mut Context<Self>) {
        if let Some(parts) = &self.parts {
            let go = model::Action::GoBack;
            parts.piece.update(cx, |w, cx| w.send(go, cx));
        }
    }

    /// Closes what shows a definition under a line. Whether there was one.
    pub(super) fn close_peek(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(parts) = &self.parts else {
            return false;
        };
        let open = |s: &model::State| (s.def_peek.is_some(), s.peek.is_some());
        let go = match parts.piece.read(cx).read(open) {
            (true, _) => model::Action::CloseDefPeek,
            (_, true) => model::Action::ClosePeek,
            _ => return false,
        };
        parts.piece.update(cx, |w, cx| w.send(go, cx));
        true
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
            let there = at.reply.is_some()
                || at.file.is_empty()
                || c.files.iter().any(|f| f.name == at.file);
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
                    None if at.file.is_empty() => model::Action::StartPullComment,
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

    /// Keeps which files were looked at, for when the page is opened again.
    fn keep_seen(&mut self) {
        if let Some(p) = &self.parts {
            self.seen.insert(p.of.clone(), p.feed.seen());
        }
    }

    /// Gets the names of the files of a checkout for the tree beside the code.
    fn list_files(&self, dir: &str, host: &str, cx: &mut Context<Self>) {
        let answer = self.server.call(host, "folder.files", json!({"cwd": dir}));
        cx.spawn(async move |this, cx| {
            let Ok(v) = answer.await else { return };
            let all: FolderFiles = serde_json::from_value(v).unwrap_or_default();
            let told = this.update(cx, |this, cx| {
                if let Some(p) = &this.parts {
                    let empty = |s: &model::State| {
                        s.view == model::View::Editor && s.shown_path().is_none()
                    };
                    // Something shows of a checkout whose files are looked at.
                    let first = all.files.iter().find(|f| f.starts_with("README"));
                    let first = first.or_else(|| all.files.iter().find(|f| !f.starts_with('.')));
                    let first = first
                        .cloned()
                        .filter(|_| p.piece.read(cx).read(empty) && this.define_done());
                    p.feed.list(all.files);
                    p.piece.update(cx, |w, cx| {
                        w.send(model::Action::Changed(NAME.to_owned()), cx);
                        if let Some(first) = first {
                            w.send(model::Action::OpenFile(first), cx);
                        }
                    });
                }
            });
            drop(told);
        })
        .detach();
    }

    fn posted(&mut self, (post, tell): Posted, window: &mut Window, cx: &mut Context<Self>) {
        let action = match post {
            Post::Send => Some(Action::SendNotes),
            Post::Finish => Some(Action::PostNotes),
            _ => None,
        };
        if let Some(action) = action {
            drop(tell.send(Ok(())));
            return self.send(action, window, cx);
        }
        if matches!(post, Post::Moved) {
            if let Some(p) = &self.parts {
                p.piece.update(cx, |w, cx| {
                    w.send(model::Action::Changed(NAME.to_owned()), cx);
                });
            }
            return;
        }
        self.tickets += 1;
        let ticket = self.tickets;
        if let Some(p) = &mut self.parts {
            p.wait.push((ticket, tell));
        }
        let send = matches!(post, Post::Reply { .. });
        let known = self.parts.as_ref().map(|p| p.feed.clone());
        let change = self.store.with_state(|d| match post {
            Post::Comment { at, text } => NoteChange::Add {
                root: d.page.as_ref().map_or("", |p| p.root()).to_owned(),
                code: match d.code_at(&at) {
                    // It is on a line that the diff leaves out.
                    c if c.is_empty() => known.map(|k| k.code(&at)).unwrap_or_default(),
                    c => c,
                },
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
            Post::Send | Post::Finish | Post::Moved => unreachable!("they were dealt with"),
        });
        let action = Action::Note {
            ticket,
            change,
            send,
        };
        self.send(action, window, cx);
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

    /// The page of a review that shows, whose text is its own to mark.
    pub(super) fn review_piece(&self) -> Option<Entity<Workbench>> {
        let there = |d: &Desk| d.page.is_some() && d.archive.is_none() && d.settings.is_none();
        let parts = self.parts.as_ref().filter(|_| self.store.with_state(there));
        parts.map(|p| p.piece.clone())
    }

    /// Marks nothing of it anymore. Whether all of it was.
    pub(super) fn unmark_review(&self, cx: &mut Context<Self>) -> bool {
        let piece = self.review_piece();
        piece.is_some_and(|p| p.update(cx, |p, cx| p.deselect(cx)))
    }

    pub(super) fn pieces(&self) -> AnyElement {
        let feed = self.parts.as_ref().map(|p| p.feed.clone());
        div()
            .flex_1()
            .min_h_0()
            // With this key down a press goes to a definition: what leads somewhere is marked.
            .on_mouse_move(move |e: &MouseMoveEvent, _, cx| {
                if (e.modifiers.secondary(cx) || e.modifiers.alt)
                    && let Some(feed) = &feed
                {
                    feed.want(false);
                }
            })
            .children(self.parts.as_ref().map(|p| p.piece.clone()))
            .into_any_element()
    }
}
