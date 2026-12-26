//! What the user said that hasn't happened yet, over the message box that it was typed in.

use crate::look::px;
use cheaphand_view::{Chat, Waiting, When, Which};
use gpui::prelude::*;
use gpui::{AnyElement, Context, div};

use super::copying::code_row;
use super::reach::Reach as _;
use super::{Shell, icon};
use crate::desk::Do;
use crate::marks::{AreaId, Scroll};

/// Most things that show, and most lines of one.
const LINES: usize = 5;
const TALL: usize = 3;

/// A number for what a row stands for, that no other one has.
fn number(w: Which) -> u64 {
    match w {
        Which::There(id) => id * 3,
        Which::Behind(i) => i as u64 * 3 + 1,
        Which::Early(i) => i as u64 * 3 + 2,
    }
}

impl Shell {
    /// Each with when it is its turn, and what can be done about it. Nothing where nothing waits.
    pub(super) fn waiting(&self, c: &Chat, cx: &Context<Self>) -> Option<AnyElement> {
        let all = c.line();
        if all.is_empty() {
            return None;
        }
        let l = self.look;
        let area = ("waits", u64::from(c.is_beside()));
        let more = all.len().saturating_sub(LINES);
        let rows = all.iter().take(LINES).enumerate().map(|(i, w)| {
            let when = match i {
                _ if c.stays => "Held",
                0 => "Waits",
                _ => "Then",
            };
            self.one_that_waits(when, w, (area, i), cx)
        });
        let alt = if cfg!(target_os = "macos") {
            "Option"
        } else {
            "Alt"
        };
        let (why, now) = c.waits_for();
        let back = if all.len() > 1 { "the last" } else { "it" };
        let keys = if c.ready {
            format!(", {alt}-M {now}")
        } else {
            String::new()
        };
        let how = format!("{why}. ↑ takes {back} back to edit{keys}");
        let says = match more {
            0 => how,
            n => format!("{n} more. {how}"),
        };
        let now = (all.iter().any(|w| w.when != When::Open)).then(|| {
            div()
                .id("send-now")
                .ml_auto()
                .flex_none()
                .cursor_pointer()
                .px_1()
                .rounded(px(5.))
                .text_color(l.accent)
                .hover(move |s| s.bg(l.hover))
                .on_click(self.does_once(Do::SendWaiting, cx))
                .reach(&l)
                .child("Send now")
        });
        let rows: Vec<_> = rows.collect();
        self.marks.row(area, code_row(LINES));
        let says = self.marks.words(says);
        let last = div()
            .pl_3()
            .pr_2()
            .flex()
            .items_start()
            .gap_2()
            .text_size(px(12.))
            .text_color(l.faint)
            .child(div().flex_1().min_w_0().child(says))
            .children(now);
        let whole = div().pb_1().children(rows).child(last);
        let whole = self.markable(area, Scroll::Nothing, whole, cx);
        Some(whole.into_any_element())
    }

    fn one_that_waits(
        &self,
        when: &'static str,
        w: &Waiting,
        (area, at): (AreaId, usize),
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let l = self.look;
        let all: Vec<_> = w.text.lines().filter(|t| !t.trim().is_empty()).collect();
        let left = all.len().saturating_sub(TALL);
        let shown = all.iter().take(TALL).enumerate();
        self.marks.row(area, code_row(at));
        let text: Vec<_> = shown
            .map(|(i, t)| {
                let line: String = t.chars().take(300).collect();
                let line = if i + 1 == TALL && left > 0 {
                    format!("{line} … {left} more")
                } else {
                    line
                };
                div().truncate().child(self.marks.words(line))
            })
            .collect();
        let n = number(w.which);
        div()
            .id(("next", n))
            .pl_3()
            .pr_2()
            .py(px(3.))
            .flex()
            .items_start()
            .gap_2()
            .text_size(px(13.))
            .line_height(px(20.))
            .child(div().w(px(40.)).flex_none().text_color(l.faint).child(when))
            .child(div().flex_1().min_w_0().text_color(l.quiet).children(text))
            .child(
                div()
                    .id(("take-back", n))
                    .flex_none()
                    .cursor_pointer()
                    .rounded(px(5.))
                    .p_1()
                    .hover(move |s| s.bg(l.hover))
                    .on_click(self.does_once(Do::Unqueue(w.which), cx))
                    .reach(&l)
                    .child(icon("x", 12.).text_color(l.faint)),
            )
    }
}
