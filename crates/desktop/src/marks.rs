//! Text that isn't in a box, marked with the mouse or the keys and copied.
//!
//! What is marked goes from one place in the text to another, not from one point of the window to
//! another. So it holds while the text scrolls, goes on or is out of view, and what is out of view is
//! copied too.
//!
//! A view that wants this puts its content into an [`Area`] and makes its texts with [`Marks::words`]
//! and [`Marks::page`], in the order in which they are read. Each row of a list calls [`Marks::row`]
//! first. That is all, unless some of its rows aren't always there: then the window has to know how
//! to make them again, as it does for a conversation in `shell/copying.rs`.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::ops::Range;
use std::rc::Rc;

use gpui::base::text::{CaretAffinity, TextViewState};
use gpui::{
    AnyElement, App, Bounds, CursorStyle, Element, ElementId, Entity, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, SharedString,
    StyledText, TextLayout, TextStyleRefinement, UniformListScrollHandle, Window, fill, point, px,
};

/// How far the mouse goes before a press is more than a click.
const SLACK: f32 = 3.;
/// This near to the edge of its area, or beyond, the mouse scrolls it.
const EDGE: f32 = 14.;

/// Names one of the areas of a window: what it is, and which of those.
pub type AreaId = (&'static str, u64);

/// A row of an area. The number is where it stands now, and the rest tells it from the others
/// wherever that is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub at: usize,
    pub key: u64,
    pub part: usize,
}

/// A place in the text of an area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Spot {
    row: Row,
    /// Which text of the row, and how many bytes into it.
    piece: usize,
    byte: usize,
}

impl Spot {
    fn order(&self, other: &Self) -> Ordering {
        let of = |s: &Self| (s.row.at, s.piece, s.byte);
        of(self).cmp(&of(other))
    }
}

/// How much a press takes at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Letter,
    Word,
    Line,
}

/// What stands between a text and the one before it in the same row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum After {
    /// It is one text, drawn in two parts.
    Nothing,
    /// They stand beside each other.
    Space,
    #[default]
    Line,
}

/// What moves when the mouse is held at the edge of an area.
#[derive(Clone)]
pub enum Scroll {
    Nothing,
    List(ListState),
    Rows(UniformListScrollHandle),
}

impl Scroll {
    fn by(&self, distance: Pixels) {
        match self {
            Self::Nothing => {}
            Self::List(l) => l.scroll_by(distance),
            Self::Rows(l) => {
                let l = l.0.borrow().base_handle.clone();
                let mut to = l.offset();
                to.y = (to.y - distance).clamp(-l.max_offset().y, px(0.));
                l.set_offset(to);
            }
        }
    }
}

/// A text that is drawn.
#[derive(Clone)]
struct Drawn {
    row: Row,
    piece: usize,
    after: After,
    /// The part of it that shows.
    seen: Bounds<Pixels>,
    /// A press on it does something else, so two quick ones don't mark a word.
    leads: bool,
    text: Text,
}

#[derive(Clone)]
enum Text {
    Words(SharedString, TextLayout),
    Page(Entity<TextViewState>),
}

impl Drawn {
    fn whole(&self, cx: &App) -> SharedString {
        match &self.text {
            Text::Words(t, _) => t.clone(),
            Text::Page(p) => p.read(cx).rendered_text().as_str().to_owned().into(),
        }
    }

    fn says(&self, cx: &App) -> Said {
        let said = match &self.text {
            Text::Words(t, _) => Said {
                text: t.to_string(),
                ..Said::default()
            },
            Text::Page(p) => page_text(p, cx),
        };
        Said {
            piece: self.piece,
            after: self.after,
            ..said
        }
    }

    /// How many bytes into it a point is, or the nearest place to it.
    fn byte_at(&self, at: Point<Pixels>, cx: &App) -> usize {
        match &self.text {
            Text::Words(t, layout) => {
                let b = layout.bounds();
                if at.y < b.top() {
                    return 0;
                }
                if at.y >= b.bottom() {
                    return t.len();
                }
                let n = layout.index_for_position(at).unwrap_or_else(|near| near);
                // One that is cut short ends with dots that stand for the rest.
                if n >= layout.len() {
                    t.len()
                } else {
                    t.floor_char_boundary(n)
                }
            }
            Text::Page(p) => {
                let p = p.read(cx);
                let t = p.rendered_text();
                let b = self.seen;
                if at.y < b.top() {
                    return 0;
                }
                if at.y >= b.bottom() {
                    return t.len();
                }
                let inside = point(
                    at.x.clamp(b.left(), (b.right() - px(1.)).max(b.left())),
                    at.y.min(b.bottom() - px(1.)).max(b.top()),
                );
                let Some(hit) = p.source_offset_for_point(inside) else {
                    return 0;
                };
                let (n, all) = (hit.offset(), t.source().len());
                let before = || t.range_for_source(0..n).map(|r| r.end);
                let behind = || t.range_for_source(n..all).map(|r| r.start);
                let near = match hit.affinity() {
                    CaretAffinity::Downstream => behind().or_else(before),
                    CaretAffinity::Upstream => before().or_else(behind),
                };
                near.unwrap_or(0)
            }
        }
    }
}

/// What a text says.
#[derive(Debug, Default)]
pub struct Said {
    piece: usize,
    after: After,
    text: String,
    /// What is drawn there and isn't in the text, and where that goes: the signs of a list, and the
    /// room between two paragraphs.
    signs: Vec<(usize, String)>,
}

impl Said {
    pub fn of(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// A part of it as it is copied.
    fn part(&self, r: &Range<usize>) -> String {
        let t = &self.text;
        let (from, to) = (t.floor_char_boundary(r.start), t.floor_char_boundary(r.end));
        let mut out = String::new();
        let mut at = from;
        let lines = t[from..to].contains('\n');
        for (n, sign) in &self.signs {
            // Who marks one word at the start of a line wants no more than that.
            let first = *n == from && lines && sign != "\n";
            if *n < to && (*n > from || first) {
                out.push_str(&t[at..*n]);
                out.push_str(sign);
                at = *n;
            }
        }
        out.push_str(&t[at..to]);
        out
    }
}

/// The text of a page as it reads, without the signs that format it.
pub fn page_text(p: &Entity<TextViewState>, cx: &App) -> Said {
    /// Longer than any part of an answer, unless it is written to be hard to read.
    const MOST: usize = 100_000;
    let t = p.read(cx).rendered_text();
    let source = t.source();
    let signs = if source.len() < MOST {
        signs(source)
    } else {
        Vec::new()
    };
    let there = signs.into_iter().filter_map(|(at, sign)| {
        let n = t.range_for_source(at..source.len())?.start;
        // Each of them stands at the beginning of a line.
        (n == 0 || t.as_str()[..n].ends_with('\n')).then_some((n, sign))
    });
    Said {
        signs: there.collect(),
        text: t.as_str().trim_end().to_owned(),
        ..Said::default()
    }
}

/// The signs that Markdown is drawn with, and where in it what they stand before begins.
fn signs(source: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut fence: Option<&str> = None;
    let (mut at, mut empty) = (0, false);
    for full in source.split_inclusive('\n') {
        let line = full.trim_end();
        let inner = line.trim_start();
        let begins = at + line.len() - inner.len();
        let mark = ["```", "~~~"].into_iter().find(|m| inner.starts_with(m));
        if std::mem::take(&mut empty) && fence.is_none() && !inner.is_empty() {
            out.push((begins, "\n".to_owned()));
        }
        match fence {
            Some(f) => {
                if mark == Some(f) {
                    fence = None;
                }
            }
            None if mark.is_some() => fence = mark,
            None => {
                empty = inner.is_empty();
                let digits = inner.bytes().take_while(u8::is_ascii_digit).count();
                let rest = &inner[digits..];
                let sign = if digits == 0 {
                    ["- ", "* ", "+ "].iter().any(|s| rest.starts_with(s))
                } else {
                    digits < 10 && (rest.starts_with(". ") || rest.starts_with(") "))
                };
                if sign {
                    let room = " ".repeat((line.len() - inner.len()).min(24));
                    let sign = if digits == 0 {
                        "- "
                    } else {
                        &inner[..digits + 2]
                    };
                    out.push((begins + digits + 2, format!("{room}{sign}")));
                }
            }
        }
        at += full.len();
    }
    out
}

/// What is marked, and where it comes from.
#[derive(Clone, Copy, Debug)]
struct Marked {
    area: AreaId,
    unit: Unit,
    /// What the first press took, which stays marked, and what the mouse is at.
    from: [Spot; 2],
    to: [Spot; 2],
}

impl Marked {
    fn ends(&self) -> (Spot, Spot) {
        let first = |a: Spot, b: Spot| if a.order(&b).is_le() { a } else { b };
        let last = |a: Spot, b: Spot| if a.order(&b).is_le() { b } else { a };
        (
            first(self.from[0], self.to[0]),
            last(self.from[1], self.to[1]),
        )
    }

    fn is_empty(&self) -> bool {
        let (a, b) = self.ends();
        a.order(&b).is_ge()
    }

    /// The part of a text of `len` bytes that is marked.
    fn of(&self, at: usize, piece: usize, len: usize) -> Option<Range<usize>> {
        let (a, b) = self.ends();
        let here = (at, piece);
        let (first, last) = ((a.row.at, a.piece), (b.row.at, b.piece));
        if here < first || here > last {
            return None;
        }
        let from = if here == first { a.byte.min(len) } else { 0 };
        let to = if here == last { b.byte.min(len) } else { len };
        (from < to).then_some(from..to)
    }
}

/// The button that was pressed in an area, and is down.
#[derive(Clone, Copy)]
struct Held {
    began: Point<Pixels>,
    now: Point<Pixels>,
    /// It is more than a click.
    moved: bool,
}

struct Place {
    id: AreaId,
    bounds: Bounds<Pixels>,
    scroll: Scroll,
    drawn: Vec<Drawn>,
}

#[derive(Default)]
struct Inner {
    marked: Option<Marked>,
    held: Option<Held>,
    /// The areas that are drawn.
    places: Vec<Place>,
    /// The area, the row and the text that is made next.
    area: AreaId,
    row: Row,
    piece: usize,
    /// Texts are only asked what they say.
    asked: Option<Vec<Said>>,
    /// Something was marked when the button went down last.
    cleared: bool,
    /// A press on what isn't drawn yet, and whether the button is up again.
    later: Option<(AreaId, MouseDownEvent, bool)>,
}

/// What a mouse button that moved or went up has changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Took {
    Nothing,
    /// More or less is marked than before.
    Marked,
    /// The mouse is at the edge, where the area scrolls.
    Edge,
}

/// What is marked in a window. All of its texts share this.
#[derive(Clone, Default)]
pub struct Marks(Rc<RefCell<Inner>>);

impl Marks {
    // ------------------------------------------------------------ making texts

    /// The texts that are made from now on are in this row of an area.
    pub fn row(&self, area: AreaId, row: Row) {
        let mut m = self.0.borrow_mut();
        (m.area, m.row, m.piece) = (area, row, 0);
    }

    fn next(&self) -> (AreaId, Row, usize) {
        let mut m = self.0.borrow_mut();
        m.piece += 1;
        (m.area, m.row, m.piece - 1)
    }

    /// A text that can be marked.
    pub fn words(&self, text: impl Into<SharedString>) -> Words {
        let text = text.into();
        let (area, row, piece) = self.next();
        if let Some(asked) = &mut self.0.borrow_mut().asked {
            asked.push(Said {
                piece,
                text: text.to_string(),
                ..Said::default()
            });
        }
        Words {
            marks: self.clone(),
            area,
            row,
            piece,
            after: After::Line,
            leads: false,
            styled: StyledText::new(text.clone()),
            text,
            style: None,
        }
    }

    /// Formatted text, drawn by `child`. Its state has to be one that can be hit
    /// (`hit_testable`). The second is what of it is marked.
    pub fn page(
        &self,
        state: &Entity<TextViewState>,
        child: impl IntoElement,
        cx: &App,
    ) -> (Page, Option<Range<usize>>) {
        let (area, row, piece) = self.next();
        let marked = {
            let m = self.0.borrow();
            let here = m.marked.as_ref().filter(|m| m.area == area);
            here.filter(|m| m.of(row.at, piece, usize::MAX).is_some())
                .copied()
        };
        let marked = marked.and_then(|m| {
            let t = state.read(cx).rendered_text();
            let r = m.of(row.at, piece, t.len())?;
            let t = t.as_str();
            Some(t.floor_char_boundary(r.start)..t.floor_char_boundary(r.end))
        });
        let page = Page {
            marks: self.clone(),
            area,
            row,
            piece,
            state: state.clone(),
            child: child.into_any_element(),
        };
        (page, marked.filter(|r| !r.is_empty()))
    }

    /// The same for one that isn't drawn, and only asked what it says.
    pub fn says(&self, said: Said) {
        let (_, _, piece) = self.next();
        if let Some(asked) = &mut self.0.borrow_mut().asked {
            asked.push(Said { piece, ..said });
        }
    }

    pub fn is_asking(&self) -> bool {
        self.0.borrow().asked.is_some()
    }

    /// What of a row is marked, of which `make` makes all texts.
    pub fn ask(&self, at: usize, make: impl FnOnce()) -> String {
        self.0.borrow_mut().asked = Some(Vec::new());
        make();
        let mut m = self.0.borrow_mut();
        let all = m.asked.take().unwrap_or_default();
        let Some(marked) = m.marked else {
            return String::new();
        };
        join(&marked, at, &all)
    }

    // ------------------------------------------------------------ what is marked

    /// The area in which something is marked.
    pub fn area(&self) -> Option<AreaId> {
        let m = self.0.borrow();
        m.marked.filter(|m| !m.is_empty()).map(|m| m.area)
    }

    /// The first and the last row of that.
    pub fn rows(&self) -> Option<Range<usize>> {
        let m = self.0.borrow().marked.filter(|m| !m.is_empty())?;
        let (a, b) = m.ends();
        Some(a.row.at..b.row.at + 1)
    }

    /// The area that was pressed last, with something marked or not.
    pub fn last_area(&self) -> Option<AreaId> {
        self.0.borrow().marked.map(|m| m.area)
    }

    /// Whether an area is there to be marked.
    pub fn is_drawn(&self, area: AreaId) -> bool {
        self.0.borrow().places.iter().any(|p| p.id == area)
    }

    pub fn clear(&self) {
        let mut m = self.0.borrow_mut();
        (m.marked, m.held) = (None, None);
    }

    /// Marks an area from its first row to its last.
    pub fn all(&self, area: AreaId, first: Row, last: Row) {
        let spot = |row, end: usize| Spot {
            row,
            piece: end,
            byte: end,
        };
        self.0.borrow_mut().marked = Some(Marked {
            area,
            unit: Unit::Letter,
            from: [spot(first, 0); 2],
            to: [spot(last, usize::MAX); 2],
        });
    }

    /// The same for one whose rows are all drawn.
    pub fn all_drawn(&self, area: AreaId) {
        let ends = {
            let m = self.0.borrow();
            let place = m.places.iter().find(|p| p.id == area);
            place.and_then(|p| Some((p.drawn.first()?.row, p.drawn.last()?.row)))
        };
        if let Some((first, last)) = ends {
            self.all(area, first, last);
        }
    }

    /// What is marked, where all rows of the area are drawn.
    pub fn drawn_text(&self, cx: &App) -> String {
        let m = self.0.borrow();
        let Some(marked) = m.marked else {
            return String::new();
        };
        let Some(place) = m.places.iter().find(|p| p.id == marked.area) else {
            return String::new();
        };
        let rows = place.drawn.chunk_by(|a, b| a.row == b.row);
        let rows = rows.map(|r| {
            let all: Vec<_> = r.iter().map(|d| d.says(cx)).collect();
            join(&marked, r[0].row.at, &all)
        });
        let rows: Vec<_> = rows.filter(|t| !t.is_empty()).collect();
        rows.join("\n")
    }

    /// The rows of an area may stand elsewhere now. If one is gone where something begins or ends to
    /// be marked, nothing is anymore.
    pub fn follow(&self, area: AreaId, find: impl Fn(Row) -> Option<usize>) {
        let mut m = self.0.borrow_mut();
        let Some(marked) = m.marked.as_mut().filter(|m| m.area == area) else {
            return;
        };
        let mut there = true;
        for s in marked.from.iter_mut().chain(&mut marked.to) {
            match find(s.row) {
                Some(at) => s.row.at = at,
                None => there = false,
            }
        }
        if !there {
            (m.marked, m.held) = (None, None);
        }
    }

    // ------------------------------------------------------------ the mouse

    /// The nearest text of an area to a point, and whether the point is on it.
    fn nearest(&self, area: AreaId, at: Point<Pixels>) -> Option<(Drawn, bool)> {
        let m = self.0.borrow();
        let place = m.places.iter().find(|p| p.id == area)?;
        let off =
            |at: Pixels, from: Pixels, to: Pixels| f32::from((from - at).max(at - to).max(px(0.)));
        let far = |d: &Drawn| {
            let b = d.seen;
            (
                off(at.y, b.top(), b.bottom()),
                off(at.x, b.left(), b.right()),
            )
        };
        let seen = place.drawn.iter().filter(|d| !d.seen.is_empty());
        let near = seen.min_by(|a, b| {
            let (a, b) = (far(a), far(b));
            a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
        })?;
        Some((near.clone(), far(near) == (0., 0.)))
    }

    fn unit_at(&self, area: AreaId, at: Point<Pixels>, unit: Unit, cx: &App) -> Option<[Spot; 2]> {
        let (near, on) = self.nearest(area, at)?;
        let byte = near.byte_at(at, cx);
        let spot = |byte| Spot {
            row: near.row,
            piece: near.piece,
            byte,
        };
        if unit == Unit::Letter || !on && unit == Unit::Word {
            return Some([spot(byte); 2]);
        }
        let all = near.whole(cx);
        let r = if unit == Unit::Word {
            word_at(&all, byte)
        } else {
            line_at(&all, byte)
        };
        Some([spot(r.start), spot(r.end)])
    }

    /// The button is about to go down somewhere in the window.
    pub fn before_press(&self) {
        let some = self.area().is_some();
        let mut m = self.0.borrow_mut();
        (m.cleared, m.later) = (some, None);
    }

    /// Whether that took away what was marked.
    pub fn took_away(&self) -> bool {
        self.0.borrow().cleared
    }

    /// The button went down in an area where something else is about to stand, which is what the
    /// press is on.
    pub fn press_later(&self, area: AreaId, e: &MouseDownEvent) {
        self.0.borrow_mut().later = Some((area, e.clone(), false));
    }

    /// The button went up anywhere.
    pub fn after_press(&self) {
        if let Some(later) = &mut self.0.borrow_mut().later {
            later.2 = true;
        }
    }

    /// Does what waited until the area was drawn. Whether there was anything.
    fn press_now(&self, area: AreaId, cx: &App) -> bool {
        let later = self.0.borrow_mut().later.take_if(|l| l.0 == area);
        let Some((_, e, up)) = later else {
            return false;
        };
        self.press(area, &e, cx);
        if up {
            self.release();
        }
        true
    }

    /// The left button went down in an area.
    pub fn press(&self, area: AreaId, e: &MouseDownEvent, cx: &App) {
        let was = self.0.borrow().marked.filter(|m| m.area == area);
        let leads = self
            .nearest(area, e.position)
            .is_some_and(|(d, on)| on && d.leads);
        let unit = match e.click_count {
            _ if leads => Unit::Letter,
            0 | 1 => Unit::Letter,
            2 => Unit::Word,
            _ => Unit::Line,
        };
        let goes_on = was.filter(|_| e.modifiers.shift && e.click_count < 2);
        let unit = goes_on.map_or(unit, |m| m.unit);
        let to = self.unit_at(area, e.position, unit, cx);
        let mut m = self.0.borrow_mut();
        m.marked = to.map(|to| Marked {
            area,
            unit,
            from: goes_on.map_or(to, |m| m.from),
            to,
        });
        m.held = Some(Held {
            began: e.position,
            now: e.position,
            moved: goes_on.is_some(),
        });
    }

    fn is_held(&self, area: AreaId) -> bool {
        let m = self.0.borrow();
        m.held.is_some() && m.marked.is_some_and(|m| m.area == area)
    }

    /// What is under the mouse was scrolled with the button down, so that is no click anymore.
    fn slide(&self) {
        if let Some(h) = &mut self.0.borrow_mut().held {
            h.moved = true;
        }
    }

    /// The mouse went somewhere with the button down.
    pub fn pull(&self, at: Point<Pixels>, cx: &App) -> Took {
        let (area, unit, was) = {
            let mut m = self.0.borrow_mut();
            let Some(held) = &mut m.held else {
                return Took::Nothing;
            };
            held.now = at;
            held.moved |= (at - held.began).magnitude() > f64::from(SLACK);
            if !held.moved {
                return Took::Nothing;
            }
            let Some(m) = m.marked else {
                return Took::Nothing;
            };
            (m.area, m.unit, m.to)
        };
        let to = self.unit_at(area, at, unit, cx).unwrap_or(was);
        if let Some(m) = &mut self.0.borrow_mut().marked {
            m.to = to;
        }
        if self.pace().is_some() {
            Took::Edge
        } else if to == was {
            Took::Nothing
        } else {
            Took::Marked
        }
    }

    /// How far to scroll at once while the mouse is held at an edge, or beyond it.
    fn pace(&self) -> Option<(Scroll, Pixels)> {
        let m = self.0.borrow();
        let held = m.held.filter(|h| h.moved)?;
        let area = m.marked?.area;
        let place = m.places.iter().find(|p| p.id == area)?;
        if matches!(place.scroll, Scroll::Nothing) {
            return None;
        }
        let (at, b) = (f32::from(held.now.y), place.bounds);
        let began = f32::from(held.began.y);
        let (top, bottom) = (f32::from(b.top()), f32::from(b.bottom()));
        // Who begins at the edge doesn't mean that yet.
        let over = if at < top + EDGE && at < began {
            at - top - EDGE
        } else if at > bottom - EDGE && at > began {
            at - bottom + EDGE
        } else {
            return None;
        };
        let by = over.abs().mul_add(0.4, 2.).min(60.);
        Some((place.scroll.clone(), px(by.copysign(over))))
    }

    /// Scrolls one step, if the mouse is held where that happens, and marks what came there.
    pub fn scroll(&self, cx: &App) -> bool {
        let Some((scroll, by)) = self.pace() else {
            return false;
        };
        let now = self.0.borrow().held.map(|h| h.now);
        if let Some(now) = now {
            self.pull(now, cx);
        }
        scroll.by(by);
        true
    }

    /// The button went up. Tells whether that was more than a click.
    pub fn release(&self) -> bool {
        self.0.borrow_mut().held.take().is_some_and(|h| h.moved)
    }

    // ------------------------------------------------------------ drawing

    fn begin(&self, id: AreaId, bounds: Bounds<Pixels>, scroll: Scroll) {
        let mut m = self.0.borrow_mut();
        let place = Place {
            id,
            bounds,
            scroll,
            drawn: Vec::new(),
        };
        match m.places.iter_mut().find(|p| p.id == id) {
            Some(p) => *p = place,
            None => m.places.push(place),
        }
    }

    fn draw(&self, area: AreaId, d: Drawn) {
        let mut m = self.0.borrow_mut();
        if let Some(p) = m.places.iter_mut().find(|p| p.id == area) {
            p.drawn.push(d);
        }
    }

    /// Forgets the areas that aren't there anymore. This goes before a window is drawn.
    pub fn forget(&self) {
        self.0.borrow_mut().places.clear();
    }

    fn of(&self, area: AreaId, at: usize, piece: usize, len: usize) -> Option<Range<usize>> {
        let m = self.0.borrow();
        m.marked.filter(|m| m.area == area)?.of(at, piece, len)
    }
}

/// What is marked of the texts of a row.
fn join(marked: &Marked, at: usize, all: &[Said]) -> String {
    let mut out = String::new();
    for said in all {
        let Some(r) = marked.of(at, said.piece, said.text.len()) else {
            continue;
        };
        if !out.is_empty() {
            match said.after {
                After::Nothing => {}
                After::Space => out.push(' '),
                After::Line if out.ends_with('\n') => {}
                After::Line => out.push('\n'),
            }
        }
        out.push_str(&said.part(&r));
    }
    out
}

/// The word around a place, or what else stands there.
fn word_at(t: &str, at: usize) -> Range<usize> {
    #[derive(PartialEq)]
    enum Kind {
        Word,
        Room,
        End,
        Sign,
    }
    let kind = |c: char| match c {
        '\n' => Kind::End,
        c if c.is_alphanumeric() || c == '_' => Kind::Word,
        c if c.is_whitespace() => Kind::Room,
        _ => Kind::Sign,
    };
    let at = t.floor_char_boundary(at);
    let Some(c) = t[at..].chars().next().filter(|c| *c != '\n') else {
        // Behind the last letter of a line it is the word before.
        let before = t[..at].chars().next_back().filter(|c| *c != '\n');
        return before.map_or(at..at, |c| word_at(t, at - c.len_utf8()));
    };
    let is = kind(c);
    if is == Kind::Sign {
        return at..at + c.len_utf8();
    }
    let holds = |c: char| kind(c) == is;
    let mut from = at;
    let mut to = at;
    loop {
        from = t[..from]
            .rfind(|c| !holds(c))
            .map_or(0, |i| i + t[i..].chars().next().map_or(1, char::len_utf8));
        // The sign in "don't" is part of it.
        let quote = t[..from].chars().next_back().filter(|c| "'’".contains(*c));
        let Some(q) = quote.filter(|_| is == Kind::Word) else {
            break;
        };
        let before = &t[..from - q.len_utf8()];
        if !before
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
        {
            break;
        }
        from -= q.len_utf8();
    }
    loop {
        to += t[to..].find(|c| !holds(c)).unwrap_or(t.len() - to);
        let quote = t[to..].chars().next().filter(|c| "'’".contains(*c));
        let Some(q) = quote.filter(|_| is == Kind::Word) else {
            break;
        };
        let behind = &t[to + q.len_utf8()..];
        if !behind.chars().next().is_some_and(char::is_alphanumeric) {
            break;
        }
        to += q.len_utf8();
    }
    from..to
}

fn line_at(t: &str, at: usize) -> Range<usize> {
    let at = t.floor_char_boundary(at);
    let from = t[..at].rfind('\n').map_or(0, |i| i + 1);
    let to = t[at..].find('\n').map_or(t.len(), |i| at + i);
    from..to
}

// ---------------------------------------------------------------- elements

/// A text that can be marked. See [`Marks::words`].
pub struct Words {
    marks: Marks,
    area: AreaId,
    row: Row,
    piece: usize,
    after: After,
    leads: bool,
    text: SharedString,
    styled: StyledText,
    style: Option<TextStyleRefinement>,
}

impl Words {
    /// It stands beside the text before it.
    pub fn beside(self) -> Self {
        self.comes(After::Space)
    }

    /// It goes on with the text before it.
    pub fn joined(self) -> Self {
        self.comes(After::Nothing)
    }

    fn comes(mut self, after: After) -> Self {
        self.after = after;
        if let Some(asked) = &mut self.marks.0.borrow_mut().asked
            && let Some(last) = asked.last_mut()
        {
            last.after = after;
        }
        self
    }

    /// A press on it does something, which the mouse shows.
    pub fn leads(mut self) -> Self {
        self.leads = true;
        self
    }

    pub fn style(mut self, style: TextStyleRefinement) -> Self {
        self.style = Some(style);
        self
    }

    pub fn looks(
        mut self,
        looks: impl IntoIterator<Item = (Range<usize>, gpui::HighlightStyle)>,
    ) -> Self {
        self.styled = self.styled.with_highlights(looks);
        self
    }

    /// Where its letters stand once it is drawn.
    pub fn layout(&self) -> &TextLayout {
        self.styled.layout()
    }
}

/// The boxes behind the letters from one place of a text to another.
fn boxes(layout: &TextLayout, r: &Range<usize>) -> Vec<Bounds<Pixels>> {
    let (b, high) = (layout.bounds(), layout.line_height());
    let at = |i: usize| layout.position_for_index(i.min(layout.len()));
    let (Some(from), Some(to)) = (at(r.start), at(r.end)) else {
        return Vec::new();
    };
    let to_corner = |a, b| Bounds::from_corners(a, b);
    if from.y == to.y {
        return vec![to_corner(from, point(to.x, to.y + high))];
    }
    let mut out = vec![to_corner(from, point(b.right(), from.y + high))];
    if to.y > from.y + high {
        out.push(to_corner(
            point(b.left(), from.y + high),
            point(b.right(), to.y),
        ));
    }
    out.push(to_corner(point(b.left(), to.y), point(to.x, to.y + high)));
    out
}

fn color(cx: &App) -> Hsla {
    gpui::base::Theme::global(cx).tokens.colors.selection
}

impl Element for Words {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        seen: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        window.with_text_style(self.style.clone(), |window| {
            self.styled.request_layout(id, seen, window, cx)
        })
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        seen: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Hitbox> {
        self.styled.prepaint(id, seen, bounds, &mut (), window, cx);
        (!self.leads).then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal))
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        seen: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled.layout().clone();
        let marked = self
            .marks
            .of(self.area, self.row.at, self.piece, self.text.len());
        if let Some(r) = marked {
            for b in boxes(&layout, &r) {
                window.paint_quad(fill(b, color(cx)));
            }
        }
        if let Some(h) = hitbox {
            window.set_cursor_style(CursorStyle::IBeam, h);
        }
        let d = Drawn {
            row: self.row,
            piece: self.piece,
            after: self.after,
            seen: bounds.intersect(&window.content_mask().bounds),
            leads: self.leads,
            text: Text::Words(self.text.clone(), layout),
        };
        self.marks.draw(self.area, d);
        self.styled
            .paint(id, seen, bounds, &mut (), &mut (), window, cx);
    }
}

/// Formatted text that can be marked. See [`Marks::page`].
pub struct Page {
    marks: Marks,
    area: AreaId,
    row: Row,
    piece: usize,
    state: Entity<TextViewState>,
    child: AnyElement,
}

impl Element for Page {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        // Under what it holds, whose links have a pointer of their own.
        let h = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.child.prepaint(window, cx);
        h
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.set_cursor_style(CursorStyle::IBeam, hitbox);
        let d = Drawn {
            row: self.row,
            piece: self.piece,
            after: After::Line,
            seen: bounds.intersect(&window.content_mask().bounds),
            leads: false,
            text: Text::Page(self.state.clone()),
        };
        self.marks.draw(self.area, d);
        self.child.paint(window, cx);
    }
}

/// What an area tells the window of.
#[derive(Clone, Copy, Debug)]
pub enum Hand {
    /// The button went down in it.
    Pressed,
    Moved(Took),
    /// It went up, after more than a click or not.
    Up(bool),
    /// It went down elsewhere, and nothing is marked anymore.
    Cleared,
}

type Tell = Rc<dyn Fn(Hand, &mut Window, &mut App)>;

/// The part of a window in which the mouse goes from one text to the next.
pub struct Area {
    id: AreaId,
    marks: Marks,
    scroll: Scroll,
    tell: Tell,
    child: AnyElement,
}

impl Area {
    pub fn new(
        id: AreaId,
        marks: &Marks,
        scroll: Scroll,
        tell: impl Fn(Hand, &mut Window, &mut App) + 'static,
        child: impl IntoElement,
    ) -> Self {
        Self {
            id,
            marks: marks.clone(),
            scroll,
            tell: Rc::new(tell),
            child: child.into_any_element(),
        }
    }
}

impl Element for Area {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        let h = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.child.prepaint(window, cx);
        h
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.marks.begin(self.id, bounds, self.scroll.clone());
        self.child.paint(window, cx);
        // What is told of last here hears of a button first, before what it holds.
        let (id, marks, tell, h) = (
            self.id,
            self.marks.clone(),
            self.tell.clone(),
            hitbox.clone(),
        );
        if marks.press_now(id, cx) {
            let tell = tell.clone();
            window.defer(cx, move |window, cx| tell(Hand::Pressed, window, cx));
        }
        let held = marks.clone();
        window.on_mouse_event(move |_: &ScrollEvent, phase, _, _| {
            if phase.capture() && held.is_held(id) {
                held.slide();
            }
        });
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            let here = h.is_hovered(window);
            if phase.capture() {
                if !here && marks.last_area() == Some(id) {
                    marks.clear();
                    tell(Hand::Cleared, window, cx);
                }
            } else if here && e.button == MouseButton::Left {
                marks.press(id, e, cx);
                tell(Hand::Pressed, window, cx);
            }
        });
        let (marks, tell) = (self.marks.clone(), self.tell.clone());
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
            if !phase.bubble() || !marks.is_held(id) {
                return;
            }
            if e.pressed_button == Some(MouseButton::Left) {
                let took = marks.pull(e.position, cx);
                tell(Hand::Moved(took), window, cx);
            } else {
                // It went up where nobody could tell.
                tell(Hand::Up(marks.release()), window, cx);
            }
        });
        let (marks, tell) = (self.marks.clone(), self.tell.clone());
        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
            if !phase.bubble() || e.button != MouseButton::Left || !marks.is_held(id) {
                return;
            }
            let more = marks.release();
            if more {
                // It isn't a click on what is there.
                cx.stop_propagation();
            }
            tell(Hand::Up(more), window, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_what_two_clicks_take() {
        let t = "let größe = don't(42);\nnext";
        let word = |at| &t[word_at(t, at)];
        assert_eq!([word(0), word(3), word(5)], ["let", " ", "größe"]);
        assert_eq!([word(15), word(18), word(19)], ["don't", "don't", "("]);
        let end = t.find('\n').unwrap();
        assert_eq!(
            [word(end), word(end + 1), word(t.len())],
            [";", "next", "next"]
        );
        assert_eq!(&t[line_at(t, 4)], "let größe = don't(42);");
        assert_eq!(&t[line_at(t, t.len())], "next");
        assert_eq!(word_at("", 0), 0..0);
    }

    fn spot(at: usize, piece: usize, byte: usize) -> Spot {
        let row = Row {
            at,
            ..Row::default()
        };
        Spot { row, piece, byte }
    }

    #[test]
    fn what_is_marked_goes_from_place_to_place() {
        let m = Marked {
            area: ("a", 1),
            unit: Unit::Letter,
            from: [spot(3, 1, 2); 2],
            to: [spot(1, 0, 4); 2],
        };
        assert_eq!(m.of(0, 9, 10), None);
        assert_eq!(m.of(1, 0, 10), Some(4..10));
        assert_eq!(m.of(2, 5, 10), Some(0..10));
        assert_eq!(m.of(3, 1, 10), Some(0..2));
        assert_eq!(m.of(3, 2, 10), None);
        // One that ends before the place has nothing to give.
        assert_eq!(m.of(1, 0, 3), None);
        let said = |piece, after, text: &str| Said {
            piece,
            after,
            text: text.to_owned(),
            ..Said::default()
        };
        let all = [said(0, After::Line, "one"), said(1, After::Space, "two")];
        assert_eq!(join(&m, 3, &all), "one tw");
    }

    #[test]
    fn a_list_is_copied_with_its_signs() {
        let source = "Two:\n\n- One\n  1. more\n* **Two**\n\n```\n- no\n\nnot here\n```\n";
        let all = signs(source);
        let there: Vec<_> = all
            .iter()
            .map(|(at, s)| (&source[*at..=*at], &**s))
            .collect();
        assert_eq!(
            there,
            [
                ("-", "\n"),
                ("O", "- "),
                ("m", "  1. "),
                ("*", "- "),
                ("`", "\n"),
            ]
        );
        let said = Said {
            text: "Two:\nOne\nTwo".into(),
            signs: vec![(5, "\n".into()), (5, "- ".into()), (9, "- ".into())],
            ..Said::default()
        };
        assert_eq!(said.part(&(0..12)), "Two:\n\n- One\n- Two");
        assert_eq!(said.part(&(5..12)), "- One\n- Two");
        assert_eq!(said.part(&(5..8)), "One");
        assert_eq!(said.part(&(6..12)), "ne\n- Two");
    }
}
