//! What shows of other computers beside their sessions: that one is away and what can be done about
//! it, and what `ssh` asks.

use cheaphand_client::{Asked, Hush, Need, Question};
use gpui::base::Input;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Focusable as _, FontWeight, KeyDownEvent, Window, div};

use super::reach::Reach as _;
use super::{Click, Shell, icon};
use crate::desk::{Action, Desk};
use crate::look::{MONO, px};
use crate::machines::{Fleet, short};
use crate::tree::Reach;

impl Shell {
    /// Says that the machine of the session in view is away, over its conversation.
    pub(super) fn out_of_reach(&self, d: &Desk, cx: &Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let m = d.machine_of(d.host_in_view())?;
        if m.state == Reach::Up {
            return None;
        }
        let name = short(&m.name);
        let joins = m.state == Reach::Joining;
        let (text, about) = match (joins, m.why.as_str()) {
            (true, _) => (format!("Connecting to {name}"), String::new()),
            (_, "") => (format!("{name} is away"), String::new()),
            (_, why) if why.contains(" doesn't let you in") => {
                (format!("{name} wants you to sign in"), why.to_owned())
            }
            (_, why) if m.need.is_some() || m.door => (why.to_owned(), String::new()),
            (_, why) => (
                format!("{name} is away"),
                format!("{why} It is tried again by itself."),
            ),
        };
        let go = |f: fn(String) -> Fleet| {
            let name = m.name.clone();
            self.sends(move || Action::Fleet(f(name.clone())), cx)
        };
        let button = match m.need {
            _ if joins => None,
            Some(Need::Program) => Some(("Put cheaphand there", go(Fleet::Mend))),
            Some(Need::Runtime) => Some(("Install it there", go(Fleet::Mend))),
            Some(Need::Name) => Some(("Correct its name", go(Fleet::Rename))),
            Some(Need::SignIn) => Some(("Sign in", go(Fleet::Reach))),
            _ if m.door => Some(("Sign in", go(Fleet::Reach))),
            _ => Some(("Try now", go(Fleet::Reach))),
        };
        // What goes on by itself needs nobody.
        let main = m.need.is_some() || m.door;
        let line = div()
            .mx_4()
            .my_2()
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_3()
            .rounded(px(8.))
            .bg(l.panel)
            .border_1()
            .border_color(l.line)
            .text_size(px(13.))
            .child(icon("machine", 15.).text_color(l.quiet))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(text)
                    .when(!about.is_empty(), |e| {
                        e.child(div().text_color(l.faint).child(about))
                    }),
            )
            .children(button.map(|(label, does)| self.pressed("reach", label, main, does)));
        Some(line.into_any_element())
    }

    fn pressed(&self, id: &'static str, label: &str, main: bool, does: Click) -> AnyElement {
        let l = self.look;
        div()
            .id(id)
            .h(px(28.))
            .px_3()
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(7.))
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .when(main, |e| e.bg(l.accent).text_color(l.on_accent))
            .when(!main, |e| {
                e.border_1()
                    .border_color(l.line)
                    .hover(move |s| s.bg(l.hover))
            })
            .on_click(does)
            .reach(&l)
            .child(label.to_owned())
            .into_any_element()
    }

    /// The keys go to the question of `ssh` while there is one.
    pub(super) fn mind_ssh(
        &mut self,
        q: Option<&Question>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = q.map_or(0, |q| q.id);
        if self.ssh_asks == now {
            return;
        }
        self.ssh_asks = now;
        self.secret.update(cx, |s, cx| s.set_value("", window, cx));
        match q.map(|q| q.kind) {
            Some(Asked::Secret) => self.secret.read(cx).focus_handle(cx).focus(window, cx),
            Some(_) => self.ssh_box.focus(window, cx),
            None => self.write_on(window, cx),
        }
    }

    pub(super) fn answer_ssh(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let Some(q) = store.with_state(|d| d.asked().map(|a| a.1.clone())) else {
            return;
        };
        let says = yes.then(|| match q.kind {
            Asked::Secret => self.secret.read(cx).value().to_string(),
            _ => "yes".to_owned(),
        });
        self.secret.update(cx, |s, cx| s.set_value("", window, cx));
        let says = says.map(Hush);
        self.send(Action::Fleet(Fleet::Answer(q.id, says)), window, cx);
    }

    /// The box with what `ssh` asks, in its own words.
    pub(super) fn ssh(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let l = self.look;
        let (machine, q) = self.store.with_state(|d| d.asked().cloned())?;
        let does = |yes: bool| -> Click {
            Box::new(cx.listener(move |this, _: &gpui::ClickEvent, window, cx| {
                this.answer_ssh(yes, window, cx);
            }))
        };
        let label = match q.kind {
            Asked::YesOrNo => "Yes, connect",
            _ => "Sign in",
        };
        let secret = q.kind == Asked::Secret;
        let inner = div()
            .w(px(560.))
            .max_w_full()
            .occlude()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .rounded(px(12.))
            .border_1()
            .border_color(l.line)
            .bg(l.ground)
            .shadow_2xl()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon("machine", 16.).text_color(l.quiet))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.))
                            .child(format!("ssh asks, for {}", short(&machine))),
                    ),
            )
            .child(
                div()
                    .id("ssh-says")
                    .max_h(px(260.))
                    .overflow_y_scroll()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .bg(l.panel)
                    .font_family(MONO)
                    .text_size(px(12.5))
                    .line_height(px(19.))
                    .child(q.text.clone()),
            )
            .when(secret, |e| {
                e.child(
                    div()
                        .h(px(36.))
                        .px_3()
                        .flex()
                        .items_center()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(l.line)
                        .bg(l.field)
                        .child(div().flex_1().child(Input::new(&self.secret))),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().text_size(px(12.)).text_color(l.faint).child(
                        match q.kind {
                            Asked::Secret => "It goes to ssh, and is kept nowhere.",
                            Asked::YesOrNo => {
                                "Only say yes if the fingerprint is the one of this machine."
                            }
                            Asked::Notice => "",
                        },
                    ))
                    .child(self.pressed("ssh-no", "Not now", false, does(false)))
                    .when(q.kind != Asked::Notice, |e| {
                        e.child(self.pressed("ssh-yes", label, true, does(true)))
                    }),
            );
        let keys = cx.listener(move |this, e: &KeyDownEvent, window, cx| {
            let held = e.keystroke.modifiers.control || e.keystroke.modifiers.platform;
            let answer = match e.keystroke.key.as_str() {
                "escape" => false,
                // Nobody says yes to a machine by a key that was meant for something else.
                "enter" if secret || held => true,
                _ => return,
            };
            cx.stop_propagation();
            this.answer_ssh(answer, window, cx);
        });
        Some(
            div()
                .id("ssh-veil")
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(110.))
                .px_4()
                .bg(l.side.opacity(0.6))
                .occlude()
                .track_focus(&self.ssh_box)
                .capture_key_down(keys)
                .child(inner)
                .into_any_element(),
        )
    }
}
