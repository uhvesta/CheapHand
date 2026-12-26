//! A file's lines in the window. Only those in view are made, so that the longest file is as quick
//! as a short one.

use gpui::base::Scrollbar;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, HighlightStyle, Hsla, ListHorizontalSizingBehavior, Stateful, Styled,
    TextLayout, UnderlineStyle, UniformListScrollHandle, WeakEntity, div, px, uniform_list,
};

use super::Shell;
use super::copying::{code_area, code_row};
use crate::desk::{Action, Define, Desk};
use crate::editor::{Doc, Mark};
use crate::look::{Look, MONO};
use crate::marks::{Marks, Scroll};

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
        let area = code_area(doc);
        let digits = doc.len().max(1).to_string().len().max(3);
        let gutter = 14. + 7.6 * digits as f32;
        let rows = uniform_list(
            id,
            doc.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let l = this.look;
                let over = this.over.clone();
                let me = cx.entity().downgrade();
                let store = this.store.clone();
                let marks = this.marks.clone();
                store.with_state(|d| {
                    let Some(doc) = of(d) else {
                        return Vec::new();
                    };
                    let caret = doc.caret();
                    range
                        .filter_map(|i| {
                            let at = caret.filter(|c| c.0 == i).map(|c| c.1);
                            let over = over.as_ref().filter(|o| o.0 == i).map(|o| o.1.clone());
                            marks.row(area, code_row(i));
                            let (row, text) = line(&marks, doc, i, at, gutter, over, &l)?;
                            Some(names(row, i, text, &me))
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
            .child(self.markable(area, Scroll::Rows(list.clone()), rows, cx))
            .child(Scrollbar::vertical(list).id(id))
            .into_any_element()
    }
}

/// The name that a place in a line is in.
fn word_at(text: &str, at: usize) -> Option<std::ops::Range<usize>> {
    let named = |c: char| c.is_alphanumeric() || c == '_';
    let (before, after) = (text.get(..at)?, text.get(at..)?);
    let from = before.rfind(|c| !named(c)).map_or(0, |i| {
        i + before[i..].chars().next().map_or(1, char::len_utf8)
    });
    let to = at + after.find(|c| !named(c)).unwrap_or(after.len());
    let word = text.get(from..to)?;
    let first = word.chars().next()?;
    (!first.is_numeric()).then_some(from..to)
}

/// Has a press on a name go to its definition while Cmd or Ctrl is down, and marks the one under
/// the mouse.
fn names(
    row: Stateful<Div>,
    at: usize,
    text: Option<(String, TextLayout)>,
    me: &WeakEntity<Shell>,
) -> AnyElement {
    let Some((text, layout)) = text else {
        return row.into_any_element();
    };
    let find = {
        let text = text.clone();
        move |p| word_at(&text, layout.index_for_position(p).ok()?)
    };
    let (seen, me, them) = (find.clone(), me.clone(), me.clone());
    row.on_mouse_move(move |e, _, cx| {
        let over = e
            .modifiers
            .secondary(cx)
            .then(|| seen(e.position))
            .flatten();
        let over = over.map(|o| (at, o));
        me.update(cx, |this, cx| {
            // Another line only has a say once the mouse is over one of its names.
            let mine = this.over.as_ref().is_none_or(|o| o.0 == at) || over.is_some();
            if mine && this.over != over {
                this.over = over;
                cx.notify();
            }
        })
        .ok();
    })
    .on_click(move |e, window, cx| {
        if !e.modifiers().secondary(cx) {
            return;
        }
        let Some(word) = find(e.position()) else {
            return;
        };
        them.update(cx, |this, cx| {
            let go = this.store.with_state(|d| {
                let doc = d.pair.doc()?;
                let row = doc.row(at)?;
                Some(Define {
                    path: doc.path.clone(),
                    line: row.number? as u32,
                    // A tab counts as it shows on the page.
                    col: row.text[..word.start].replace('\t', "    ").len() as u32,
                    word: row.text[word.clone()].to_owned(),
                    ..Define::default()
                })
            });
            if let Some(go) = go {
                this.over = None;
                this.send(Action::Define(go), window, cx);
            }
        })
        .ok();
    })
    .into_any_element()
}

type Drawn = (Stateful<Div>, Option<(String, TextLayout)>);

fn line(
    marks: &Marks,
    doc: &Doc,
    at: usize,
    caret: Option<usize>,
    gutter: f32,
    over: Option<std::ops::Range<usize>>,
    l: &Look,
) -> Option<Drawn> {
    let r = doc.row(at)?;
    let (ground, edge): (Option<Hsla>, Option<Hsla>) = match r.mark {
        Mark::Plain => (None, None),
        Mark::Coming => (Some(l.added), None),
        Mark::New => (None, Some(l.good)),
        Mark::Going => (Some(l.removed), None),
    };
    let piece = |text: &str| {
        let looks = l.paint_code(doc.lang(), text);
        marks.words(text.to_owned()).looks(looks).joined()
    };
    let (before, after) = r.text.split_at(caret.unwrap_or(r.text.len()));
    let first = {
        let mut looks = l.paint_code(doc.lang(), before);
        if let Some(over) = over.filter(|o| o.end <= before.len()) {
            looks = marked(looks, over, l);
        }
        marks.words(before.to_owned()).looks(looks)
    };
    // What is being written, and what goes, leads nowhere.
    let leads = caret.is_none() && r.number.is_some() && !r.text.is_empty();
    let text = leads.then(|| (r.text.to_owned(), first.layout().clone()));
    let code = div()
        .flex()
        .flex_none()
        .items_center()
        .whitespace_nowrap()
        .when(r.mark == Mark::Going, |e| e.opacity(0.62))
        .child(first)
        .when(caret.is_some(), |e| {
            e.child(div().w(px(2.)).h(px(15.)).flex_none().bg(l.accent))
        })
        .when(!after.is_empty(), |e| e.child(piece(after)));
    let row = div()
        .id(("line", at))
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
        .child(div().w(px(24.)).flex_none());
    Some((row, text))
}

/// The colors of a line, with one name of it marked as leading somewhere.
fn marked(
    looks: Vec<(std::ops::Range<usize>, HighlightStyle)>,
    over: std::ops::Range<usize>,
    l: &Look,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let mut out: Vec<_> = Vec::new();
    for (r, look) in looks {
        for part in [r.start..r.end.min(over.start), r.start.max(over.end)..r.end] {
            if part.start < part.end {
                out.push((part, look));
            }
        }
    }
    out.push((
        over,
        HighlightStyle {
            color: Some(l.accent),
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                ..UnderlineStyle::default()
            }),
            ..HighlightStyle::default()
        },
    ));
    out.sort_by_key(|o| o.0.start);
    out
}

#[cfg(test)]
mod tests {
    use super::word_at;

    #[test]
    fn a_name_is_found_under_the_mouse() {
        let text = "let größe = self.total(42);";
        let word = |at| word_at(text, at).map(|r| &text[r]);
        let all = [word(1), word(6), word(3), word(20), word(26), word(99)];
        assert_eq!(all[..2], [Some("let"), Some("größe")]);
        assert_eq!(all[3..], [Some("total"), None, None]);
    }
}
