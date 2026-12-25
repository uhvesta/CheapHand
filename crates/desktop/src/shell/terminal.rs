//! The person's own shells, under the conversation.

use gpui::prelude::*;
use gpui::{AnyElement, ClickEvent, Context, SharedString, StyledText, Window, div, px};

use super::{Shell, icon};
use crate::desk::Action;
use crate::look::MONO;

const HIGH: f32 = 268.;
const LINE: f32 = 18.;

impl Shell {
    pub(super) fn terminal(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let l = self.look;
        let store = self.store.clone();
        let (tabs, rows) = store.with_state(|d| {
            let session = &d.in_view().chat.session;
            let front = *d.terminal.get(session)?;
            let of = d.terminals.iter().filter(|t| t.session == *session);
            let tabs: Vec<_> = of.map(|t| (t.id, t.name.clone(), t.id == front)).collect();
            let t = d.terminals.iter().find(|t| t.id == front)?;
            Some((tabs, t.screen.rows(&l, true)))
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
        Some(
            div()
                .h(px(HIGH))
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
                .child(
                    div()
                        .id("screen")
                        .flex_1()
                        .min_h_0()
                        .px_4()
                        .overflow_hidden()
                        .font_family(MONO)
                        .text_size(px(12.))
                        .line_height(px(LINE))
                        .children(rows),
                )
                .into_any_element(),
        )
    }
}
