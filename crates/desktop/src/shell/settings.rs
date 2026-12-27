//! The page with the settings.

use cheaphand_text::tilde;
use gpui::base::Input;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Context, FocusHandle, Focusable, FontWeight, Pixels, ScrollHandle,
    SharedString, Window, canvas, div, point,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use super::talk::WIDE;
use super::{Shell, icon, kinds};
use crate::aside::Purpose;
use crate::desk::{Action, Desk, Do, SettingsPage};
use crate::look::{px, ring};
use cheaphand_view::settings::{How, Line, MODELS, Part, parts, toggled};

/// What the page keeps from one drawing to the next, so that the keys find their way on it.
#[derive(Default)]
pub(super) struct Stops {
    scroll: ScrollHandle,
    /// What can be pressed in each line, from the top down, by its id.
    lines: RefCell<Vec<Vec<String>>>,
    handles: RefCell<HashMap<String, FocusHandle>>,
    /// Where each line was drawn last.
    spots: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    /// Where the keys were last.
    at: Option<String>,
    /// The kind of chat whose page is open, and where the settings were left for it.
    kind: Option<String>,
    left: Option<(Pixels, Option<String>)>,
    /// `/kinds` had its part of the page scrolled to.
    at_kinds: bool,
}

impl Stops {
    /// The next thing that can be pressed in the line that is being drawn.
    fn take(&self, id: &str, cx: &Context<Shell>) -> FocusHandle {
        if let Some(line) = self.lines.borrow_mut().last_mut() {
            line.push(id.to_owned());
        }
        let mut all = self.handles.borrow_mut();
        let new = || cx.focus_handle().tab_stop(true);
        all.entry(id.to_owned()).or_insert_with(new).clone()
    }

    /// Something on a line of its own, for whatever isn't a setting.
    pub(super) fn alone(&self, id: &str, cx: &Context<Shell>) -> FocusHandle {
        self.lines.borrow_mut().push(Vec::new());
        self.take(id, cx)
    }

    /// Goes into what stands alone, and tells where that was drawn.
    pub(super) fn spot(&self) -> impl IntoElement + use<> {
        let at = self.lines.borrow().len().saturating_sub(1);
        let spots = self.spots.clone();
        let mind = move |b, _: &mut Window, _: &mut App| {
            spots.borrow_mut().insert(at, b);
        };
        canvas(mind, |_, (), _, _| {}).absolute().inset_0()
    }

    /// The page of a kind begins at its top, and leaves the settings as they were.
    pub(super) fn page_is(&mut self, kind: Option<&str>) {
        if self.kind.as_deref() == kind {
            return;
        }
        if self.kind.is_none() {
            self.left = Some((self.scroll.offset().y, self.at.take()));
        }
        self.kind = kind.map(str::to_owned);
        let left = self.left.take_if(|_| kind.is_none());
        let (y, at) = left.unwrap_or_default();
        self.at = at;
        self.scroll.set_offset(point(px(0.), y));
    }

    fn handle(&self, id: &str) -> Option<FocusHandle> {
        self.handles.borrow().get(id).cloned()
    }

    /// The line and the place in it that has the keys.
    fn focused(&self, window: &Window) -> Option<(usize, usize)> {
        let is = |id: &String| self.handle(id).is_some_and(|h| h.is_focused(window));
        let lines = self.lines.borrow();
        let on = |(at, l): (usize, &Vec<String>)| Some((at, l.iter().position(is)?));
        lines.iter().enumerate().find_map(on)
    }

    fn place_of(&self, id: &str) -> Option<(usize, usize)> {
        let lines = self.lines.borrow();
        let on = |(at, l): (usize, &Vec<String>)| Some((at, l.iter().position(|i| i == id)?));
        lines.iter().enumerate().find_map(on)
    }

    /// Scrolls so far that the line shows, with a little of what is around it.
    fn reveal(&self, line: usize) {
        let Some(spot) = self.spots.borrow().get(&line).copied() else {
            return;
        };
        let (view, off) = (self.scroll.bounds(), self.scroll.offset());
        let room = px(36.);
        let over = view.top() + room - spot.top();
        let under = spot.bottom() + room - view.bottom();
        let by = if over > px(0.) {
            over
        } else if under > px(0.) {
            -under
        } else {
            return;
        };
        self.go(off.y + by);
    }

    /// The line at the top of what shows, or the one at its bottom.
    fn first_in_view(&self, last: bool) -> usize {
        let view = self.scroll.bounds();
        let spots = self.spots.borrow();
        let shows = |b: &Bounds<Pixels>| b.top() >= view.top() && b.bottom() <= view.bottom();
        let all = spots.iter().filter(|(_, b)| shows(b)).map(|(at, _)| *at);
        let at = if last { all.max() } else { all.min() };
        at.unwrap_or_default()
    }

    pub(super) fn go(&self, y: Pixels) {
        let most = self.scroll.max_offset().y;
        let y = y.clamp(-most, px(0.));
        self.scroll.set_offset(point(px(0.), y));
    }
}

/// The settings with these words in what they are called, here or in the file, or in what is said of
/// them.
fn found(all: Vec<Part>, sought: &str) -> Vec<Part> {
    let words = sought.trim().to_lowercase();
    if words.is_empty() {
        return all;
    }
    let has = |t: &str| t.to_lowercase().contains(&words);
    let mut seen: Vec<String> = Vec::new();
    let mut all = all;
    for p in &mut all {
        let whole = has(p.name);
        p.lines.retain(|l| {
            let fits = whole || has(&l.name) || has(&l.key) || has(&l.about);
            // One that is there twice, to pick and to write, shows once.
            let first = fits && !seen.contains(&l.key);
            if first {
                seen.push(l.key.clone());
            }
            first
        });
    }
    all.retain(|p| !p.lines.is_empty());
    all
}

impl Shell {
    /// A key on the page that no box there has a use for.
    pub(super) fn settings_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let s = &self.stops;
        let page = s.scroll.bounds().size.height * 0.85;
        let (now, count) = (s.focused(window), s.lines.borrow().len());
        let last = count.saturating_sub(1);
        let to = match key {
            "pageup" | "pagedown" => {
                let by = if key == "pageup" { page } else { -page };
                s.go(s.scroll.offset().y + by);
                // The keys go along, or the next arrow would jump back.
                self.stops.at = None;
                self.focus.focus(window, cx);
                cx.notify();
                return true;
            }
            "home" => Some((0, 0)),
            "end" => Some((last, 0)),
            "down" | "up" if now.is_none() => {
                let was = s.at.as_ref().and_then(|id| s.place_of(id));
                Some(was.unwrap_or((s.first_in_view(key == "up"), 0)))
            }
            "down" => now.map(|(l, i)| ((l + 1).min(last), i)),
            "up" => now.map(|(l, i)| (l.saturating_sub(1), i)),
            "right" => now.map(|(l, i)| (l, i + 1)),
            "left" => now.map(|(l, i)| (l, i.saturating_sub(1))),
            _ => return false,
        };
        let Some((line, i)) = to else { return false };
        let id = s.lines.borrow().get(line).and_then(|l| {
            let i = i.min(l.len().saturating_sub(1));
            l.get(i).cloned()
        });
        if let Some(h) = id.and_then(|id| s.handle(&id)) {
            h.focus(window, cx);
            self.on_setting(window);
            if key == "home" {
                self.stops.go(px(0.));
            }
            cx.notify();
        }
        true
    }

    /// The keys came to something on the page, by whatever way.
    pub(super) fn on_setting(&mut self, window: &Window) {
        let s = &mut self.stops;
        if let Some((line, i)) = s.focused(window) {
            let id = s.lines.borrow()[line][i].clone();
            s.at = Some(id);
            s.reveal(line);
        }
    }

    /// The keys go back to where they were on the page, or to nothing on it.
    pub(super) fn to_settings(&self, window: &mut Window, cx: &mut Context<Self>) {
        let s = &self.stops;
        // What isn't drawn on this page can't have them.
        let at = s.at.as_ref().filter(|id| s.place_of(id).is_some());
        let was = at.and_then(|id| s.handle(id));
        was.unwrap_or_else(|| self.focus.clone()).focus(window, cx);
    }

    /// `/kinds` goes to the first of them, once it is laid out where they are.
    fn minds_kinds(&self, d: &Desk, cx: &Context<Self>) -> Option<AnyElement> {
        let on = |s: &SettingsPage| s.at_kinds && s.kind.is_none() && s.sought.is_empty();
        if self.stops.at_kinds || !d.settings.as_ref().is_some_and(on) {
            return None;
        }
        let me = cx.entity().downgrade();
        let mind = move |_, window: &mut Window, cx: &mut App| {
            let _ = me.update(cx, |this, cx| {
                let s = &mut this.stops;
                let first = |l: &Vec<String>| l.iter().any(|id| id.starts_with("kind-"));
                let line = s.lines.borrow().iter().position(first);
                let spot = line.and_then(|l| s.spots.borrow().get(&l).copied());
                let (Some(line), Some(spot)) = (line, spot) else {
                    return;
                };
                s.at_kinds = true;
                // The title over them shows too.
                let by = s.scroll.bounds().top() + px(56.) - spot.top();
                s.go(s.scroll.offset().y + by);
                s.at = s.lines.borrow()[line].first().cloned();
                cx.defer_in(window, |this, window, cx| this.to_settings(window, cx));
                cx.notify();
            });
        };
        let mind = canvas(mind, |_, (), _, _| {}).absolute().size_0();
        Some(mind.into_any_element())
    }

    /// The page was left, and begins at its top the next time.
    pub(super) fn settings_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.seek_settings.read(cx).value().is_empty() {
            self.seek_settings
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        if self.stops.at.is_some() || !self.stops.handles.borrow().is_empty() {
            self.stops = Stops::default();
        }
    }
    pub(super) fn settings(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let store = self.store.clone();
        store.with_state(|d| {
            let open = d.settings.as_ref()?;
            let c = d.picking();
            let list = c.menu.as_ref().map(|m| self.menu(m, c.about_chosen(), cx));
            let c = &d.in_view().chat;
            let mut body = Vec::new();
            let file = c.settings.path.clone();
            let here = c.host.is_empty();
            self.stops.lines.borrow_mut().clear();
            self.stops.spots.borrow_mut().clear();
            let kind = open.kind.as_ref().and_then(|name| c.kind(name));
            if let Some(k) = kind {
                body.extend(self.kind_page(c, k, open, cx));
            }
            let seeks = !open.sought.trim().is_empty() && kind.is_none();
            let mut kinds = Some(()).filter(|()| kind.is_none());
            let all = found(parts(c, &d.own), &open.sought).into_iter();
            for p in all.filter(|p| kind.is_none() && (seeks || open.more || !p.more)) {
                if p.more && kinds.take().is_some() {
                    body.extend(self.kinds(c, open, cx));
                }
                let first = self.stops.lines.borrow().len();
                let spots = self.stops.spots.clone();
                let lines = p.lines.into_iter();
                let lines: Vec<_> = lines
                    .map(|line| {
                        self.stops.lines.borrow_mut().push(Vec::new());
                        let writes =
                            open.writes.as_ref() == Some(&(p.name.to_owned(), line.key.clone()));
                        self.setting(p.name, line, writes, &file, here, cx)
                    })
                    .collect();
                body.push(
                    div()
                        .mb(px(22.))
                        .child(
                            div()
                                .mb_1()
                                .px_3()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(l.quiet)
                                .child(p.name),
                        )
                        .child(
                            div()
                                .on_children_prepainted(move |all, _, _| {
                                    let all = all.into_iter().enumerate();
                                    let mut spots = spots.borrow_mut();
                                    spots.extend(all.map(|(i, b)| (first + i, b)));
                                })
                                .rounded(px(10.))
                                .border_1()
                                .border_color(l.line)
                                .children(lines.into_iter().enumerate().map(|(i, e)| {
                                    div()
                                        .when(i > 0, |e| e.border_t_1().border_color(l.line))
                                        .child(e)
                                })),
                        ),
                );
            }
            if kinds.is_some() {
                body.extend(self.kinds(c, open, cx));
            }
            let foot_at = self.stops.lines.borrow().len();
            self.stops.lines.borrow_mut().push(Vec::new());
            let foot_spots = self.stops.spots.clone();
            let link = |id: &'static str, text: SharedString| {
                div()
                    .id(id)
                    .track_focus(&self.stops.take(id, cx))
                    .focus_visible(move |s| s.shadow(ring(l.accent)))
                    .rounded(px(6.))
                    .px_3()
                    .text_size(px(13.))
                    .text_color(l.accent)
                    .cursor_pointer()
                    .child(text)
            };
            let more = if open.more {
                "Fewer settings"
            } else {
                "More settings"
            };
            let place = tilde(&file, &c.home);
            let foot = div()
                .on_children_prepainted(move |all, _, _| {
                    let spot = all.first().map(|b| (foot_at, *b));
                    foot_spots.borrow_mut().extend(spot);
                })
                .flex()
                .flex_wrap()
                .items_center()
                .when(!seeks, |e| {
                    e.child(
                        link("more-settings", more.into())
                            .on_click(self.sends(|| Action::MoreSettings, cx)),
                    )
                })
                .child(div().flex_1())
                .when(here && !file.is_empty(), |e| {
                    e.child(
                        link("settings-file", place.into())
                            .text_color(l.faint)
                            .on_click(move |_, _, cx| cx.open_with_system(Path::new(&file))),
                    )
                });
            Some(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        div()
                            .id("settings-page")
                            .size_full()
                            .track_scroll(&self.stops.scroll)
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(WIDE))
                                    .p(px(24.))
                                    .children(kind.is_none().then(|| {
                                        div()
                                            .h(px(36.))
                                            .mb(px(18.))
                                            .px_3()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .rounded(px(9.))
                                            .bg(l.field)
                                            .child(icon("search", 15.).text_color(l.faint))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(Input::new(&self.seek_settings)),
                                            )
                                    }))
                                    .when(seeks && body.is_empty(), |e| {
                                        e.child(
                                            div()
                                                .px_3()
                                                .pb_3()
                                                .text_color(l.faint)
                                                .child("No setting has these words."),
                                        )
                                    })
                                    .children(body)
                                    .children(kind.is_none().then_some(foot)),
                            ),
                    )
                    .children(self.minds_kinds(d, cx))
                    .children(list.map(|list| {
                        div()
                            .id("settings-list")
                            .absolute()
                            .inset_0()
                            .flex()
                            .justify_center()
                            .pt(px(48.))
                            .bg(l.side.opacity(0.6))
                            .occlude()
                            .on_click(self.does(Do::CloseMenu, cx))
                            .child(
                                div()
                                    .id("settings-choices")
                                    .w(px(600.))
                                    .max_w_full()
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .child(list),
                            )
                    }))
                    .into_any_element(),
            )
        })
    }

    fn setting(
        &self,
        part: &str,
        line: Line,
        writes: bool,
        file: &str,
        here: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let shown = line.shown();
        let Line {
            key,
            name,
            about,
            value,
            how,
            set: _,
        } = line;
        let id = |what: &str| SharedString::from(format!("{what}-{part}-{key}"));
        let set = |to: String| {
            let key = key.clone();
            self.sends(
                move || Action::SetSetting {
                    key: key.clone(),
                    value: to.clone(),
                },
                cx,
            )
        };
        let stop = |i: usize| self.stops.take(&format!("{part}-{key}-{i}"), cx);
        let lit = move |s: gpui::StyleRefinement| s.shadow(ring(l.accent));
        let pill = |i: usize, on: bool, name: &str| {
            div()
                .id((id("pick"), i))
                .track_focus(&stop(i))
                .focus_visible(lit)
                .h(px(26.))
                .px(px(9.))
                .flex()
                .items_center()
                .rounded(px(7.))
                .text_size(px(12.5))
                .cursor_pointer()
                .when(on, |e| e.bg(l.accent.opacity(0.14)).text_color(l.accent))
                .when(!on, |e| e.text_color(l.quiet).hover(move |s| s.bg(l.hover)))
                .child(name.to_owned())
        };
        let button = |text: String| {
            div()
                .id(id("open"))
                .track_focus(&stop(0))
                .focus_visible(lit)
                .h(px(28.))
                .max_w(px(300.))
                .px_3()
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(7.))
                .border_1()
                .border_color(l.line)
                .text_size(px(12.5))
                .cursor_pointer()
                .hover(move |s| s.bg(l.hover))
                .when(value.is_empty(), |e| e.text_color(l.faint))
                .child(div().min_w_0().truncate().child(text))
        };
        let control = match how {
            How::Flag(on) => div()
                .id(id("flag"))
                .track_focus(&stop(0))
                // On its own color it wouldn't show.
                .focus_visible(move |s| s.shadow(ring(if on { l.text } else { l.accent })))
                .w(px(36.))
                .h(px(20.))
                .p(px(2.))
                .flex()
                .rounded_full()
                .cursor_pointer()
                .bg(if on { l.accent } else { l.line })
                .when(on, gpui::Styled::justify_end)
                .on_click(set((!on).to_string()))
                .child(div().size(px(16.)).rounded_full().bg(if on {
                    l.on_accent
                } else {
                    l.ground
                }))
                .into_any_element(),
            How::Pick(all) => div()
                .flex()
                .flex_wrap()
                .gap(px(2.))
                .children(
                    all.into_iter()
                        .enumerate()
                        .map(|(i, (v, name))| pill(i, v == value, &name).on_click(set(v))),
                )
                .into_any_element(),
            How::Some(all) => {
                let has = |v: &str| value.split(',').any(|o| o.trim() == v);
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(2.))
                    .children(all.into_iter().enumerate().map(|(i, (v, name))| {
                        let on = has(&v);
                        pill(i, on, &name)
                            .gap(px(5.))
                            .when(on, |e| e.child(icon("check", 11.).text_color(l.accent)))
                            .on_click(set(toggled(&value, &v)))
                    }))
                    .into_any_element()
            }
            How::Write if writes => div()
                .key_context("Setting")
                .w(px(300.))
                .h(px(28.))
                .px_2()
                .flex()
                .items_center()
                .rounded(px(7.))
                .border_1()
                .border_color(l.accent)
                .text_size(px(12.5))
                .child(Input::new(&self.setting_box))
                .into_any_element(),
            How::Write => {
                let at = (part.to_owned(), key.clone());
                button(shown)
                    .on_click(self.sends(move || Action::WriteSetting(Some(at.clone())), cx))
                    .into_any_element()
            }
            How::Open => {
                let line = match key.as_str() {
                    k if MODELS.contains(&k) => format!("settings {k}"),
                    "plugins_off" => "plugins".to_owned(),
                    "skills_off" => "skills".to_owned(),
                    "mcp_off" => "mcp".to_owned(),
                    "use_config" => "use-config".to_owned(),
                    _ => String::new(),
                };
                button(shown)
                    .child(icon("chevron-down", 12.).text_color(l.faint))
                    .on_click(self.sends(
                        move || match line.as_str() {
                            "" => Action::Palette(Some(Purpose::Machines)),
                            line => Action::Do(Do::Slash(line.to_owned())),
                        },
                        cx,
                    ))
                    .into_any_element()
            }
            How::File => {
                let file = file.to_owned();
                button(if value.is_empty() {
                    "None".into()
                } else {
                    shown
                })
                .when(here, |e| {
                    e.child(icon("external", 12.).text_color(l.faint))
                        .on_click(move |_, _, cx| cx.open_with_system(Path::new(&file)))
                })
                .into_any_element()
            }
        };
        div()
            .min_h(px(44.))
            .px_3()
            .py(px(7.))
            .flex()
            // Where it is narrow, what is picked from goes on a line of its own.
            .flex_wrap()
            .items_center()
            .gap_x_4()
            .gap_y_1()
            .child(
                div()
                    .flex_1()
                    .min_w(px(150.))
                    .child(div().text_size(px(13.5)).child(name))
                    .when(!about.is_empty(), |e| {
                        e.child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(l.faint)
                                .child(about),
                        )
                    }),
            )
            .child(div().max_w_full().child(control))
            .into_any_element()
    }

    /// Fills the box in which a setting is written, and gives it the keys.
    pub(super) fn mind_setting(
        &mut self,
        writes: Option<&(String, String)>,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sets.as_ref() == writes {
            return;
        }
        self.sets = writes.cloned();
        if writes.is_some() {
            let value = value.to_owned();
            self.setting_box
                .update(cx, |s, cx| s.set_value(value, window, cx));
            self.setting_box.read(cx).focus_handle(cx).focus(window, cx);
        } else {
            self.write_on(window, cx);
        }
    }

    /// What was written becomes the setting.
    pub(super) fn setting_written(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, key)) = self.sets.clone() else {
            return;
        };
        let value = self.setting_box.read(cx).value().to_string();
        let part = self.sets.as_ref().map(|s| s.0 == kinds::PART);
        if part == Some(true) {
            let open = |d: &crate::desk::Desk| d.settings.as_ref()?.kind.clone();
            let open = self.store.with_state(open);
            let to = kinds::kind_written(open.as_deref(), &key, value);
            self.send(Action::WriteSetting(None), window, cx);
            if let Some(to) = to {
                self.send(to, window, cx);
            }
            return;
        }
        self.send(Action::WriteSetting(None), window, cx);
        self.send(Action::SetSetting { key, value }, window, cx);
    }
}
