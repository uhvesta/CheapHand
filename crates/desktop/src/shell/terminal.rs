//! The person's own shells, under the conversation.

use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, ClickEvent, ClipboardItem, Context, CursorStyle, FocusHandle, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollDelta, ScrollEvent,
    SharedString, StyledText, Window, canvas, div, font,
};

use super::reach::Reach as _;
use super::{Shell, icon};
use crate::desk::Action;
use crate::look::{MONO, px, unzoomed};
use crate::shells::{Typing, keys, pasted};

const HIGH: f32 = 268.;
/// How low it gets for the sake of the conversation, and what that has before the terminal gives way.
const LOW: f32 = 110.;
const ABOVE: f32 = 300.;
const LINE: f32 = 18.;
const LETTERS: f32 = 12.;
/// Room at the left and at the right.
const SIDE: f32 = 16.;

/// How high the terminal is in this window.
pub(super) fn high(window: &Window) -> f32 {
    (unzoomed(window.viewport_size().height) - ABOVE).clamp(LOW, HIGH)
}

/// What the window keeps of the terminal in view.
pub(super) struct Held {
    pub(super) focus: FocusHandle,
    /// Where its lines are drawn, and how wide a letter is.
    at: Bounds<Pixels>,
    letter: Pixels,
    /// What the mouse marked: lines and columns.
    marked: Option<[(u16, u16); 2]>,
    /// Which terminal that is.
    of: u64,
    /// Small moves of the wheel add up to lines.
    wheel: f32,
}

impl Held {
    pub fn new(cx: &mut Context<Shell>) -> Self {
        Self {
            focus: cx.focus_handle(),
            at: Bounds::default(),
            letter: px(LETTERS * 0.6),
            marked: None,
            of: 0,
            wheel: 0.,
        }
    }

    fn place(&self, p: Point<Pixels>) -> (u16, u16) {
        let n = |d: Pixels, by: f32| (unzoomed(d) / by).max(0.) as u16;
        let row = n(p.y - self.at.origin.y, LINE);
        // The nearer edge of a letter.
        let half = self.letter / 2.;
        let column = n(
            p.x - self.at.origin.x - px(SIDE) + half,
            unzoomed(self.letter),
        );
        (row, column)
    }
}

impl Shell {
    pub(super) fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Action::Terminals, window, cx);
        if self.store.with_state(|d| d.terminal_in_view().is_some()) {
            self.terminal.focus.focus(window, cx);
        } else {
            self.write_on(window, cx);
        }
    }

    fn typing(&mut self, it: Typing, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Action::Terminal(it), window, cx);
    }

    fn terminal_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = &k.modifiers;
        let ways = self
            .store
            .with_state(|d| d.terminal_in_view().map(|t| t.screen.ways()));
        let Some(ways) = ways else { return };
        // The usual keys of the system on a Mac, and those of terminals elsewhere.
        let own = m.platform || (m.control && m.shift);
        let bytes = match k.key.as_str() {
            "v" if own => {
                let text = cx.read_from_clipboard().and_then(|c| c.text());
                text.map(|t| pasted(&t, ways))
            }
            "c" if own => {
                cx.stop_propagation();
                return self.copy_marked(cx);
            }
            _ => keys(&k.key, k.key_char.as_deref(), m, ways),
        };
        let Some(bytes) = bytes else { return };
        cx.stop_propagation();
        self.terminal.marked = None;
        self.typing(Typing::Keys(bytes), window, cx);
    }

    /// Marks all that the terminal shows.
    pub(super) fn mark_terminal(&mut self, cx: &mut Context<Self>) {
        let size = self
            .store
            .with_state(|d| d.terminal_in_view().map(|t| t.screen.columns_and_rows()));
        if let Some((columns, rows)) = size {
            self.terminal.marked = Some([(0, 0), (rows.saturating_sub(1), columns)]);
            cx.notify();
        }
    }

    pub(super) fn copy_marked(&self, cx: &mut Context<Self>) {
        let text = self.marked_text();
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// What is marked in the terminal.
    #[doc(hidden)]
    pub fn marked_text(&self) -> String {
        let Some([a, b]) = self.terminal.marked else {
            return String::new();
        };
        self.store.with_state(|d| {
            let t = d.terminal_in_view();
            t.map(|t| t.screen.between(a, b)).unwrap_or_default()
        })
    }

    /// Fits the terminal to the room that there is.
    fn fit(&mut self, at: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.terminal.at = at;
        let n = |room: f32, by: f32, least: f32| (room / by).floor().max(least) as u16;
        let room = unzoomed(at.size.width) - 2. * SIDE;
        let columns = n(room, unzoomed(self.terminal.letter), 10.);
        let rows = n(unzoomed(at.size.height), LINE, 2.);
        let now = self
            .store
            .with_state(|d| d.terminal_in_view().map(|t| t.screen.columns_and_rows()));
        if now.is_some_and(|n| n != (columns, rows)) {
            // Not while it is being drawn.
            cx.spawn_in(window, async move |this, cx| {
                let size = Typing::Size { columns, rows };
                let _ = this.update_in(cx, |this, window, cx| this.typing(size, window, cx));
            })
            .detach();
        }
    }

    pub(super) fn terminal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let l = self.look;
        let id = window.text_system().resolve_font(&font(MONO));
        let letter = window.text_system().advance(id, px(LETTERS), 'm');
        self.terminal.letter = letter.map_or(px(LETTERS * 0.6), |s| s.width);
        let here = self
            .store
            .with_state(|d| d.terminal_in_view().map_or(0, |t| t.id));
        if self.terminal.of != here {
            self.terminal.of = here;
            self.terminal.marked = None;
        }
        let marked = self.terminal.marked;
        let store = self.store.clone();
        let (tabs, rows, closing) = store.with_state(|d| {
            let session = &d.in_view().chat.session;
            let front = *d.terminal.get(session)?;
            let of = d.terminals.iter().filter(|t| t.session == *session);
            let tabs: Vec<_> = of.map(|t| (t.id, t.name.clone(), t.id == front)).collect();
            let t = d.terminals.iter().find(|t| t.id == front)?;
            Some((tabs, t.screen.rows(&l, true, marked), d.closing.clone()))
        })?;
        let tabs = tabs.into_iter().map(|(id, name, on)| {
            div()
                .id(("terminal", id))
                .group("tab")
                .h(px(24.))
                .pl_2()
                .pr_1()
                .flex()
                .items_center()
                .gap_1()
                .rounded(px(6.))
                .cursor_pointer()
                .text_color(if on { l.text } else { l.faint })
                .when(on, |e| e.bg(l.line))
                .when(!on, |e| e.hover(move |s| s.bg(l.hover)))
                .on_click(self.sends(move || Action::FrontTerminal(id), cx))
                .reach(&l)
                .child(name)
                .child(
                    div()
                        .id(("close-terminal", id))
                        .size(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .invisible()
                        .group_hover("tab", |s| s.visible())
                        .hover(move |s| s.bg(l.hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.send(Action::CloseTerminal(id), window, cx);
                        }))
                        .child(icon("x", 11.).text_color(l.faint)),
                )
        });
        let tabs: Vec<_> = tabs.collect();
        let rows = rows.into_iter().map(|r| {
            div()
                .h(px(LINE))
                .whitespace_nowrap()
                .child(StyledText::new(SharedString::from(r.text)).with_highlights(r.looks))
        });
        let me = cx.entity().downgrade();
        let room = canvas(
            move |at, window, cx| {
                let _ = me.update(cx, |this, cx| this.fit(at, window, cx));
            },
            |_, _, _, _| {},
        );
        let closing = closing.map(|(_, runs)| {
            let word = |id, word, yes| {
                div()
                    .id(id)
                    .px_2()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .text_color(if yes { l.bad } else { l.text })
                    .hover(move |s| s.bg(l.hover))
                    .on_click(self.sends(move || Action::Terminal(Typing::Close(yes)), cx))
                    .reach(&l)
                    .child(word)
            };
            div()
                .h(px(28.))
                .px_4()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .bg(l.field)
                .text_size(px(12.5))
                .child(format!("{runs} is still running here."))
                .child(word("stop-it", "Close and stop it", true))
                .child(word("keep-it", "Keep it open", false))
        });
        Some(
            div()
                .h(px(high(window)))
                .w_full()
                .flex_none()
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(l.line)
                .bg(l.ground)
                .child(
                    div()
                        .h(px(36.))
                        .px_2()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .text_size(px(12.5))
                        .children(tabs)
                        .child(
                            self.button("new-terminal", "plus", false, cx, || Action::NewTerminal),
                        )
                        .child(div().flex_1())
                        .child(self.button("hide-terminal", "chevron-down", false, cx, || {
                            Action::Terminals
                        })),
                )
                .children(closing)
                .child(
                    div()
                        .id("screen")
                        .key_context("Terminal")
                        .track_focus(&self.terminal.focus)
                        .relative()
                        .cursor(CursorStyle::IBeam)
                        .on_key_down(cx.listener(Self::terminal_key))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, e: &MouseDownEvent, window, cx| {
                                this.terminal.focus.focus(window, cx);
                                let at = this.terminal.place(e.position);
                                this.terminal.marked = Some([at, at]);
                                cx.notify();
                            }),
                        )
                        .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                            let to = this.terminal.place(e.position);
                            if e.pressed_button == Some(MouseButton::Left)
                                && let Some([_, b]) = &mut this.terminal.marked
                                && *b != to
                            {
                                *b = to;
                                cx.notify();
                            }
                        }))
                        .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                            this.terminal.wheel += match e.delta {
                                ScrollDelta::Pixels(p) => unzoomed(p.y) / LINE,
                                ScrollDelta::Lines(l) => l.y,
                            };
                            let lines = this.terminal.wheel.trunc();
                            if lines != 0. {
                                this.terminal.wheel -= lines;
                                this.terminal.marked = None;
                                this.typing(Typing::Scroll(lines as isize), window, cx);
                            }
                        }))
                        .flex_1()
                        .min_h_0()
                        .px(px(SIDE))
                        .overflow_hidden()
                        .font_family(MONO)
                        .text_size(px(LETTERS))
                        .line_height(px(LINE))
                        .children(rows)
                        .child(room.absolute().inset_0()),
                )
                .into_any_element(),
        )
    }
}
