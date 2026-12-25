//! The page with the settings.

use cheaphand_text::tilde;
use gpui::base::Input;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Focusable, FontWeight, SharedString, Window, div, px};
use std::path::Path;

use super::talk::WIDE;
use super::{Shell, icon};
use crate::aside::Purpose;
use crate::desk::{Action, Do};
use crate::settings::{How, Line, parts, toggled};

impl Shell {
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
            for p in parts(c).into_iter().filter(|p| open.more || !p.more) {
                let lines = p.lines.into_iter();
                let lines: Vec<_> = lines
                    .map(|line| {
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
            let link = |id: &'static str, text: SharedString| {
                div()
                    .id(id)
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
                .flex()
                .items_center()
                .child(
                    link("more-settings", more.into())
                        .on_click(self.sends(|| Action::MoreSettings, cx)),
                )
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
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(WIDE))
                                    .p(px(24.))
                                    .children(body)
                                    .child(foot),
                            ),
                    )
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
        let Line {
            key,
            name,
            about,
            value,
            how,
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
        let pill = |i: usize, on: bool, name: &str| {
            div()
                .id((id("pick"), i))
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
        let shown = if value.is_empty() {
            "Not set".to_owned()
        } else {
            value.clone()
        };
        let button = |text: String| {
            div()
                .id(id("open"))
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
                .justify_end()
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
                let text = match key.as_str() {
                    "model" if value.is_empty() => "Copilot's choice".to_owned(),
                    _ => shown,
                };
                let line = match key.as_str() {
                    "model" => "settings model",
                    "plugins_off" => "plugins",
                    "skills_off" => "skills",
                    _ => "",
                };
                button(text)
                    .child(icon("chevron-down", 12.).text_color(l.faint))
                    .on_click(self.sends(
                        move || match line {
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
            .items_center()
            .gap_4()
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
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(gpui::relative(0.68))
                    .child(control),
            )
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
        self.send(Action::WriteSetting(None), window, cx);
        self.send(Action::SetSetting { key, value }, window, cx);
    }
}
