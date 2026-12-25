//! A file's lines in the window. Only those in view are made, so that the longest file is as quick
//! as a short one.

use gpui::base::Scrollbar;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Hsla, ListHorizontalSizingBehavior, SharedString, Styled, StyledText,
    UniformListScrollHandle, div, px, uniform_list,
};

use super::Shell;
use crate::desk::Desk;
use crate::editor::{Doc, Mark};
use crate::look::{Look, MONO};

pub(super) const ROW: f32 = 20.;

impl Shell {
    /// The lines of the file that `of` finds, which are asked for again whenever they are drawn.
    pub(super) fn code(
        &self,
        id: &'static str,
        doc: &Doc,
        of: fn(&Desk) -> Option<&Doc>,
        list: &UniformListScrollHandle,
        cx: &Context<Self>,
    ) -> AnyElement {
        let digits = doc.len().max(1).to_string().len().max(3);
        let gutter = 14. + 7.6 * digits as f32;
        let rows = uniform_list(
            id,
            doc.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                let l = this.look;
                let store = this.store.clone();
                store.with_state(|d| {
                    let Some(doc) = of(d) else {
                        return Vec::new();
                    };
                    let caret = doc.caret();
                    range
                        .filter_map(|i| {
                            let at = caret.filter(|c| c.0 == i).map(|c| c.1);
                            line(doc, i, at, gutter, &l)
                        })
                        .collect()
                })
            }),
        )
        .with_width_from_item(Some(doc.widest()))
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(list)
        .size_full()
        .font_family(MONO)
        .text_size(px(12.5))
        .line_height(px(ROW));
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(rows)
            .child(Scrollbar::vertical(list).id(id))
            .into_any_element()
    }
}

fn line(doc: &Doc, at: usize, caret: Option<usize>, gutter: f32, l: &Look) -> Option<AnyElement> {
    let r = doc.row(at)?;
    let (ground, edge): (Option<Hsla>, Option<Hsla>) = match r.mark {
        Mark::Plain => (None, None),
        Mark::Coming => (Some(l.added), None),
        Mark::New => (None, Some(l.good)),
        Mark::Going => (Some(l.removed), None),
    };
    let piece = |text: &str| {
        let looks = l.paint_code(doc.lang(), text);
        StyledText::new(SharedString::from(text.to_owned())).with_highlights(looks)
    };
    let (before, after) = r.text.split_at(caret.unwrap_or(r.text.len()));
    let code = div()
        .flex()
        .flex_none()
        .items_center()
        .whitespace_nowrap()
        .when(r.mark == Mark::Going, |e| e.opacity(0.62))
        .child(piece(before))
        .when(caret.is_some(), |e| {
            e.child(div().w(px(2.)).h(px(15.)).flex_none().bg(l.accent))
        })
        .when(!after.is_empty(), |e| e.child(piece(after)));
    Some(
        div()
            .h(px(ROW))
            .min_w_full()
            .flex()
            .items_center()
            .when_some(ground, Styled::bg)
            .child(
                div()
                    .w(px(3.))
                    .h_full()
                    .flex_none()
                    .when_some(edge, Styled::bg),
            )
            .child(
                div()
                    .w(px(gutter))
                    .flex_none()
                    .pr(px(12.))
                    .text_right()
                    .text_size(px(11.5))
                    .text_color(l.faint.opacity(0.8))
                    .child(match r.mark {
                        Mark::Going => "−".to_owned(),
                        _ => r.number.map(|n| n.to_string()).unwrap_or_default(),
                    }),
            )
            .child(code)
            .child(div().w(px(24.)).flex_none())
            .into_any_element(),
    )
}
