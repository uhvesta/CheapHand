//! The bars over and under everything.

use crate::look::px;
use cheaphand_text::plural;
use gpui::prelude::*;
use gpui::{AnyElement, Context, FontWeight, Window, WindowControlArea, div};

use super::reach::Reach as _;
use super::room::Drawer;
use super::side::SIDE;
use super::{Shell, icon};
use crate::aside::Purpose;
use crate::desk::{Action, Desk};
use crate::intents::Deed;
use crate::machines::short;
use cheaphand_view::intents::title_of;

const TOP: f32 = 50.;
/// Room for the buttons of a window on a Mac.
const LIGHTS: f32 = 78.;

impl Shell {
    pub(super) fn top(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let l = self.look;
        let store = self.store.clone();
        // Its button stands over the sessions, if they stand there.
        let (sidebar, panel, _) = self.split(window);
        let panel = panel || self.drawer == Some(Drawer::Panel);
        if let Some(own) = self.plan_top(sidebar, window, cx) {
            return own;
        }
        let (title, under, color, folder, session, page) = store.with_state(|d| {
            let c = &d.in_view().chat;
            let title = if c.session.is_empty() {
                "New session".to_owned()
            } else {
                d.title_of(&c.session)
            };
            let mut under = d.path_of(&c.session).join(" / ");
            let about = d.about(&c.session);
            if !about.attachments.is_empty() {
                let dot = if under.is_empty() { "" } else { " · " };
                let n = plural(about.attachments.len(), "attachment");
                under.push_str(&format!("{dot}{n}"));
            }
            let host = short(&c.host);
            if !host.is_empty() {
                let dot = if under.is_empty() { "" } else { " · " };
                under = format!("on {host}{dot}{under}");
            }
            let mut color = l.faint;
            let page = d.settings.is_some() || d.archive.is_some();
            let folder = cheaphand_text::tilde(&c.cwd, &c.home);
            let folder = if page { String::new() } else { folder };
            let title = if d.settings.is_some() {
                let on = if host.is_empty() {
                    String::new()
                } else {
                    format!(" of {host}")
                };
                under = match c.flashed() {
                    Some(t) => {
                        color = l.text;
                        t.to_owned()
                    }
                    None => format!("For all sessions{on}. What you pick holds at once."),
                };
                "Settings".to_owned()
            } else if d.archive.is_some() {
                under = match c.flashed() {
                    Some(t) => {
                        color = l.text;
                        t.to_owned()
                    }
                    None => "Sessions that you put away. Nothing of them is deleted.".to_owned(),
                };
                "Archive".to_owned()
            } else {
                title
            };
            (title, under, color, folder, c.session.clone(), page)
        });
        self.bar(sidebar, cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .on_mouse_down(
                                gpui::MouseButton::Right,
                                cx.listener(move |this, _, window, cx| {
                                    if !session.is_empty() {
                                        window.prevent_default();
                                        this.send(Action::Row(session.clone()), window, cx);
                                    }
                                }),
                            )
                            .truncate()
                            .text_size(px(13.5))
                            .line_height(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .text_size(px(11.5))
                            .line_height(px(15.))
                            .text_color(color)
                            .when(!under.is_empty(), |e| {
                                e.child(div().mr_2().min_w_0().truncate().child(under))
                            })
                            .when(!folder.is_empty(), |e| e.child(self.folder(folder, cx))),
                    ),
            )
            .when(!page, |e| {
                e.child(self.button("panel", "panel-right", panel, cx, || Action::Panel))
            })
            .into_any_element()
    }

    /// The bar itself, with the button for the sessions.
    fn bar(&self, sidebar: bool, cx: &Context<Self>) -> gpui::Div {
        let l = self.look;
        div()
            .h(px(TOP))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .pr_3()
            .bg(l.bar)
            .border_b_1()
            .border_color(l.line)
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .when(sidebar, |e| e.w(px(SIDE)))
                    .when(!sidebar && cfg!(target_os = "macos"), |e| {
                        e.pl(gpui::px(LIGHTS))
                    })
                    .when(!sidebar && !cfg!(target_os = "macos"), |e| e.pl_3())
                    .pr_2()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .child(self.button("sidebar", "panel", false, cx, || Action::Sidebar)),
            )
    }

    /// The bar while the inbox, a session with an intent or a review from there is in view.
    fn plan_top(&self, sidebar: bool, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let narrow = window.viewport_size().width < px(760.);
        let (title, under, buttons) = self.store.with_state(|d| {
            if d.settings.is_some() || d.archive.is_some() {
                return None;
            }
            let says = |t: String, color| vec![div().truncate().text_color(color).child(t)];
            let flash = d
                .in_view()
                .chat
                .flashed()
                .map(|t| says(t.to_owned(), l.warn));
            let plain = |t: String| {
                let all = flash.unwrap_or_else(|| says(t, l.faint));
                all.into_iter().map(IntoElement::into_any_element).collect()
            };
            Some(match (d.plan.inbox, d.judged()) {
                (true, _) => {
                    let about = match d.plan.all.inbox.len() {
                        0 => "Nothing waits for you.".to_owned(),
                        1 => "1 waits for you".to_owned(),
                        n => format!("{n} wait for you"),
                    };
                    ("Inbox".to_owned(), plain(about), Vec::new())
                }
                (false, Some(of_intent)) => {
                    let p = d.page.as_ref()?;
                    let mut from = if d.plan.reviews.is_some() {
                        let inbox = self.deed_link("to-inbox", "Inbox", Deed::Inbox, cx);
                        vec![inbox.text_color(l.faint).into_any_element()]
                    } else {
                        Vec::new()
                    };
                    if from.is_empty() {
                        from = self.crumbs(d, &d.in_view().chat.session, cx);
                    }
                    (p.title.clone(), from, self.judge_buttons(d, of_intent, cx))
                }
                (false, None) => {
                    let i = d.intent_in_view()?;
                    let mut buttons = self.aim_buttons(d, i, narrow, cx);
                    let panel = self.split(window).1 || self.drawer == Some(Drawer::Panel);
                    let panel = self.button("panel", "panel-right", panel, cx, || Action::Panel);
                    buttons.push(panel.into_any_element());
                    let under = self.crumbs(d, &i.id, cx);
                    (title_of(i).to_owned(), under, buttons)
                }
            })
        })?;
        Some(
            self.bar(sidebar, cx)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.5))
                                .line_height(px(17.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .overflow_hidden()
                                .text_size(px(11.5))
                                .line_height(px(15.))
                                .children(under),
                        ),
                )
                .children(buttons)
                .into_any_element(),
        )
    }

    /// What its user says to a review: of an intent whether that is done, and otherwise that it is
    /// dealt with.
    fn judge_buttons(&self, d: &Desk, of_intent: bool, cx: &Context<Self>) -> Vec<AnyElement> {
        let written = d.in_view().unsent() > 0;
        let (no, yes) = match (of_intent, written) {
            (true, true) => (Some("Not yet, see comments"), "Yes, it's done"),
            (true, false) => (Some("Not yet"), "Yes, it's done"),
            (false, true) => (Some("Send comments"), "Done with it"),
            (false, false) => (None, "Done with it"),
        };
        let no =
            no.map(|no| self.deed_button("judge-no", no, false, Deed::Judge { done: false }, cx));
        let yes = self.deed_button("judge-yes", yes, true, Deed::Judge { done: true }, cx);
        no.into_iter()
            .chain([yes])
            .map(IntoElement::into_any_element)
            .collect()
    }

    /// Where the session works, which a click tells more of.
    fn folder(&self, folder: String, cx: &Context<Self>) -> impl IntoElement + use<> {
        let l = self.look;
        div()
            .id("place")
            .min_w_0()
            .max_w_full()
            .flex()
            .items_center()
            .gap_1()
            .rounded(px(4.))
            .text_color(l.faint)
            .cursor_pointer()
            .hover(move |s| s.text_color(l.text))
            .on_click(self.sends(|| Action::Palette(Some(Purpose::Place)), cx))
            .reach(&l)
            .child(icon("folder", 11.).text_color(l.faint))
            .child(div().min_w_0().truncate().child(folder))
    }
}
