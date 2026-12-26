//! The bars over and under everything.

use cheaphand_text::plural;
use gpui::prelude::*;
use gpui::{AnyElement, Context, FontWeight, Window, WindowControlArea, div, px};

use super::reach::Reach as _;
use super::room::Drawer;
use super::side::SIDE;
use super::todo::title as todo_title;
use super::{Shell, icon};
use crate::aside::Purpose;
use crate::desk::Action;
use crate::machines::short;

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
        let (title, under, color, folder, session, page, item) = store.with_state(|d| {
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
            let page = d.settings.is_some() || d.archive.is_some() || d.todo.shows.is_some();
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
                under = "Sessions that you put away. Nothing of them is deleted.".to_owned();
                "Archive".to_owned()
            } else if let Some((name, about)) = todo_title(d) {
                under = match c.flashed().filter(|_| page) {
                    Some(t) => {
                        color = l.text;
                        t.to_owned()
                    }
                    None => about,
                };
                name
            } else {
                title
            };
            let folder = if d.item_in_view().is_some() {
                String::new()
            } else {
                folder
            };
            let item = d.item_in_view().is_some();
            (title, under, color, folder, c.session.clone(), page, item)
        });
        let state = self.item_state(cx);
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
                    .when(!sidebar && cfg!(target_os = "macos"), |e| e.pl(px(LIGHTS)))
                    .when(!sidebar && !cfg!(target_os = "macos"), |e| e.pl_3())
                    .pr_2()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .child(self.button("sidebar", "panel", false, cx, || Action::Sidebar)),
            )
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
            .children(state)
            .when(!page && !item, |e| {
                e.child(self.button("panel", "panel-right", panel, cx, || Action::Panel))
            })
            .into_any_element()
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
