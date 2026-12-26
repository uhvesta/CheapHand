//! What each kind of chat goes by, on the page with the settings: a list of them, and a page for each
//! with its model, its tools and its prompt.

use cheaphand_protocol::KindView;
use cheaphand_text::{count, plural, tilde};
use cheaphand_view::{Chat, kind_called, kind_tools};
use gpui::base::{Input, ObservedElement, TestSupportExt as _, Textarea};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, FontWeight, SharedString, Window, div};

use super::{Shell, icon};
use crate::desk::{Action, SettingsPage};
use crate::look::{MONO, px, ring};
use cheaphand_view::settings::toggled;

/// The part of the settings that boxes for kinds are in.
pub(super) const PART: &str = "kinds";

/// Whether it answers in reviews, and so stands with those.
fn reviews(k: &KindView) -> bool {
    matches!(k.offered.as_str(), "review" | "both")
}

impl Shell {
    /// The kinds of chats as parts of the settings, each a line that opens its page.
    pub(super) fn kinds(&self, c: &Chat, s: &SettingsPage, cx: &Context<Self>) -> Vec<Div> {
        let all = &c.kinds.kinds;
        if all.is_empty() {
            return Vec::new();
        }
        let sought = s.sought.trim().to_lowercase();
        let has = |t: &str| t.to_lowercase().contains(&sought);
        let group = |title: &'static str, about: &'static str, of: bool| {
            let whole = has(title) || has("model, tools, system prompt");
            let lines = all
                .iter()
                .filter(|k| reviews(k) == of && k.leads() || k.kind == "full" && !of)
                .filter(|k| whole || has(kind_called(k).as_str()) || has(&k.description));
            let mut lines: Vec<_> = lines.map(|k| self.kind_line(c, k, cx)).collect();
            if whole {
                lines.push(self.add_line(if of { "ask" } else { "side" }, "", s, cx));
            }
            (!lines.is_empty()).then(|| self.framed(title, about, lines))
        };
        let all = [
            group(
                "Kinds of chats",
                "Each has a model, tools and a prompt of its own.",
                false,
            ),
            group(
                "Questions in a review",
                "Begin a comment on a change with the name.",
                true,
            ),
        ];
        all.into_iter().flatten().collect()
    }

    /// A frame around lines, with a title over it.
    fn framed(&self, title: &str, about: &str, lines: Vec<AnyElement>) -> Div {
        let l = self.look;
        div()
            .mb(px(22.))
            .when(!title.is_empty(), |e| {
                e.child(
                    div()
                        .mb_1()
                        .px_3()
                        .flex()
                        .gap_2()
                        .text_size(px(12.5))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(l.quiet)
                                .child(title.to_owned()),
                        )
                        .child(div().text_color(l.faint).child(about.to_owned())),
                )
            })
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
            )
    }

    fn kind_line(&self, c: &Chat, k: &KindView, cx: &Context<Self>) -> AnyElement {
        let l = self.look;
        let name = k.name.clone();
        let some = c
            .kinds
            .kinds
            .iter()
            .filter(|o| o.kind == k.name && !o.leads());
        let some = some.count();
        let mut facts = vec![c.kind_model(k), kind_tools(k)];
        facts.push(format!("~{} tokens", count(k.tokens())));
        if some > 0 && k.kind != "full" {
            facts.push(format!("differs for {}", plural(some, "model")));
        }
        let changed = k.given && !k.own.is_empty();
        let hint = if k.wrong.is_empty() {
            facts.join(" · ")
        } else {
            "Can't be used".to_owned()
        };
        let about = if k.kind == "full" {
            String::new()
        } else {
            k.description.clone()
        };
        let id = SharedString::from(format!("kind-{}", k.name));
        self.named(kind_called(k), &about)
            .id(id.clone())
            .test_support()
            .track_focus(&self.stops.alone(&id, cx))
            .relative()
            .child(self.stops.spot())
            .focus_visible(move |s| s.shadow(ring(l.accent)))
            .cursor_pointer()
            .hover(move |s| s.bg(l.hover))
            .on_click(self.sends(move || Action::Kind(Some(name.clone())), cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.5))
                    .text_color(if k.wrong.is_empty() { l.quiet } else { l.bad })
                    .child(hint)
                    .when(changed, |e| {
                        e.child(div().text_color(l.accent).child("Changed"))
                    })
                    .child(icon("chevron-right", 12.).text_color(l.faint)),
            )
            .into_any_element()
    }

    /// A line with a name on the left, for a control on the right.
    fn named(&self, name: impl Into<SharedString>, about: &str) -> Div {
        let l = self.look;
        div()
            .min_h(px(44.))
            .px_3()
            .py(px(7.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_4()
            .gap_y_1()
            .child(
                div()
                    .flex_1()
                    .min_w(px(150.))
                    .child(div().text_size(px(13.5)).child(name.into()))
                    .when(!about.is_empty(), |e| {
                        e.child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(l.faint)
                                .child(about.to_owned()),
                        )
                    }),
            )
    }

    /// The line that adds a kind which starts from `of`, or with `models` what that goes by with some.
    fn add_line(&self, of: &str, name: &str, s: &SettingsPage, cx: &Context<Self>) -> AnyElement {
        let models = !name.is_empty();
        let key = format!("{}:{of}", if models { "for" } else { "add" });
        let at = (PART.to_owned(), key.clone());
        let (label, about) = if models {
            (
                "Another model or pattern, such as gpt-*",
                "Then press Enter.",
            )
        } else {
            (
                "Name it in small letters, such as security",
                "Then press Enter.",
            )
        };
        if s.writes.as_ref() == Some(&at) {
            return self
                .named(label, about)
                .child(self.one_line())
                .into_any_element();
        }
        let text = if models {
            "Have it differ for some models"
        } else {
            "Add one of your own"
        };
        div()
            .child(self.link(
                key,
                text,
                move || Action::WriteSetting(Some(at.clone())),
                cx,
            ))
            .px_3()
            .h(px(40.))
            .flex()
            .items_center()
            .into_any_element()
    }

    fn one_line(&self) -> Div {
        let l = self.look;
        div()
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
    }

    fn link(
        &self,
        id: impl Into<SharedString>,
        text: impl Into<SharedString>,
        does: impl Fn() -> Action + 'static,
        cx: &Context<Self>,
    ) -> ObservedElement<gpui::Stateful<Div>> {
        let l = self.look;
        let id = id.into();
        div()
            .id(id.clone())
            .test_support()
            .track_focus(&self.stops.alone(&id, cx))
            .relative()
            .child(self.stops.spot())
            .focus_visible(move |s| s.shadow(ring(l.accent)))
            .rounded(px(6.))
            .text_size(px(13.))
            .text_color(l.accent)
            .cursor_pointer()
            .on_click(self.sends(does, cx))
            .child(text.into())
    }

    fn chip(
        &self,
        id: String,
        on: bool,
        text: String,
        does: Action,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let id = SharedString::from(id);
        div()
            .id(id.clone())
            .test_support()
            .track_focus(&self.stops.alone(&id, cx))
            .relative()
            .child(self.stops.spot())
            .focus_visible(move |s| s.shadow(ring(l.accent)))
            .h(px(26.))
            .px(px(9.))
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(l.line)
            .text_size(px(12.5))
            .cursor_pointer()
            .when(on, |e| {
                e.bg(l.accent.opacity(0.14))
                    .text_color(l.accent)
                    .child(icon("check", 11.).text_color(l.accent))
            })
            .when(!on, |e| e.text_color(l.quiet).hover(move |s| s.bg(l.hover)))
            .on_click(self.sends(move || does.clone(), cx))
            .child(text)
            .into_any_element()
    }

    /// The page of one kind.
    pub(super) fn kind_page(
        &self,
        c: &Chat,
        k: &KindView,
        s: &SettingsPage,
        cx: &Context<Self>,
    ) -> Vec<Div> {
        let l = self.look;
        let name = &k.name;
        let set = |key: &str, value: Option<String>| Action::SetKind {
            name: name.clone(),
            key: key.to_owned(),
            value,
        };
        let is_own = |key: &str| k.given && k.says(key);
        // What the user changed can go back to how it comes, one thing at a time.
        let back = |key: &'static str| {
            is_own(key).then(|| {
                let does = set(key, None);
                self.link(
                    format!("back-{key}"),
                    "Back to the default",
                    move || does.clone(),
                    cx,
                )
                .text_size(px(12.))
            })
        };
        let up = if k.leads() {
            None
        } else {
            Some(k.kind.clone())
        };
        let head = div()
            .mb(px(18.))
            .child(self.link(
                "kinds-back",
                if k.leads() {
                    "‹ Settings".to_owned()
                } else {
                    format!(
                        "‹ {}",
                        c.kind(&k.kind).map_or_else(String::new, kind_called)
                    )
                },
                move || Action::Kind(up.clone()),
                cx,
            ))
            .child(
                div()
                    .mt_2()
                    .text_size(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(kind_called(k)),
            )
            .child(div().text_size(px(13.)).text_color(l.quiet).child(format!(
                "{}. Changes count for new chats.",
                k.description.trim_end_matches('.')
            )))
            .when(!k.wrong.is_empty(), |e| {
                e.child(
                    div()
                        .mt_2()
                        .text_size(px(13.))
                        .text_color(l.bad)
                        .child(k.wrong.clone()),
                )
            });
        let mut out = vec![head];

        if k.wrong.is_empty() {
            let mut lines = Vec::new();
            if k.kind != "full" {
                let of = name.clone();
                lines.push(
                    self.named("Model", "And how hard it thinks.")
                        .children(back("model"))
                        .child(
                            self.link(
                                "kind-model",
                                c.kind_model(k),
                                move || Action::KindModel(of.clone()),
                                cx,
                            )
                            .h(px(28.))
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_2()
                            .border_1()
                            .border_color(l.line)
                            .text_size(px(12.5))
                            .text_color(l.text)
                            .child(icon("chevron-down", 12.).text_color(l.faint)),
                        )
                        .into_any_element(),
                );
            }
            if !k.leads() {
                lines.push(self.written(
                    k,
                    "models",
                    "For these models",
                    "Names, patterns with *, or small.",
                    s,
                    cx,
                ));
            }
            if !k.given && k.leads() {
                let places = [("review", "Reviews"), ("chat", "Chats"), ("both", "Both")];
                let chips = places.map(|(v, text)| {
                    let does = set("offered", Some(v.to_owned()));
                    self.chip(
                        format!("offered-{v}"),
                        k.offered == v,
                        text.to_owned(),
                        does,
                        cx,
                    )
                });
                lines.push(
                    self.named(
                        "Where it is offered",
                        "In a comment on a change, as a chat beside a session, or both.",
                    )
                    .child(div().flex().gap(px(4.)).children(chips))
                    .into_any_element(),
                );
                lines.push(self.written(k, "description", "What it is for", "", s, cx));
            }
            let now = k.tools.join(", ");
            let mut tools: Vec<_> = c.kinds.tools.iter().map(|t| t.name.clone()).collect();
            tools.extend(
                k.tools
                    .iter()
                    .filter(|t| !tools.contains(t))
                    .cloned()
                    .collect::<Vec<_>>(),
            );
            let named = |t: &str| match t {
                "ask" => "questions to you".to_owned(),
                "custom" => "your own tools".to_owned(),
                "mcp" => "MCP servers".to_owned(),
                t => t.to_owned(),
            };
            let chips = tools.iter().map(|t| {
                let does = set("tools", Some(toggled(&now, t)));
                self.chip(format!("tool-{t}"), k.tools.contains(t), named(t), does, cx)
            });
            lines.push(
                self.named(
                    "Tools",
                    "What asks before it runs is the same with any of them.",
                )
                .children(back("tools"))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .children(chips),
                )
                .into_any_element(),
            );
            out.push(self.framed("", "", lines));
            out.push(self.prompt_part(k, back("prompt"), cx));
            out.push(self.sent_part(k, s, cx));
            if k.leads() {
                let some = c
                    .kinds
                    .kinds
                    .iter()
                    .filter(|o| o.kind == *name && !o.leads());
                let mut lines: Vec<_> = some.map(|o| self.kind_line(c, o, cx)).collect();
                lines.push(self.add_line(name, name, s, cx));
                let about = "What isn't changed there is as it is here.";
                out.push(self.framed("With some models", about, lines));
            }
        }
        let gone = name.clone();
        let remove = move || Action::RemoveKind(gone.clone());
        let foot = div()
            .flex()
            .items_center()
            .gap_4()
            .when(!k.given, |e| {
                e.child(
                    self.link("kind-delete", "Delete it", remove.clone(), cx)
                        .text_color(l.bad),
                )
            })
            .when(k.given && (!k.own.is_empty() || !k.wrong.is_empty()), |e| {
                e.child(self.link("kind-reset", "Back to the defaults", remove.clone(), cx))
            })
            .child(div().flex_1())
            .when(!k.path.is_empty(), |e| {
                e.child(
                    div()
                        .text_size(px(12.))
                        .text_color(l.faint)
                        .child(tilde(&k.path, &c.home)),
                )
            });
        out.push(foot);
        out
    }

    /// A key that is written on one line.
    fn written(
        &self,
        k: &KindView,
        key: &'static str,
        label: &'static str,
        about: &'static str,
        s: &SettingsPage,
        cx: &Context<Self>,
    ) -> AnyElement {
        let l = self.look;
        let at = (PART.to_owned(), key.to_owned());
        if s.writes.as_ref() == Some(&at) {
            return self
                .named(label, about)
                .child(self.one_line())
                .into_any_element();
        }
        let now = kind_value(k, key);
        let shown = if now.is_empty() {
            "Not set".to_owned()
        } else {
            now
        };
        self.named(label, about)
            .child(
                self.link(
                    format!("kind-{key}"),
                    shown,
                    move || Action::WriteSetting(Some(at.clone())),
                    cx,
                )
                .max_w(px(300.))
                .truncate()
                .px_3()
                .py_1()
                .border_1()
                .border_color(l.line)
                .text_size(px(12.5))
                .text_color(l.text),
            )
            .into_any_element()
    }

    fn prompt_part(
        &self,
        k: &KindView,
        back: Option<ObservedElement<gpui::Stateful<Div>>>,
        cx: &Context<Self>,
    ) -> Div {
        let l = self.look;
        let now = self.kind_box.read(cx).value().to_string();
        let differs = now.trim() != k.prompt.trim();
        let (name, was) = (k.name.clone(), k.prompt.clone());
        let save = Action::SetKind {
            name: name.clone(),
            key: "prompt".to_owned(),
            value: Some(now.trim().to_owned()).filter(|t| !t.is_empty()),
        };
        let undo = cx.listener(move |this, _, window, cx| {
            let was = was.trim().to_owned();
            this.kind_box
                .update(cx, |b, cx| b.set_value(was, window, cx));
            cx.notify();
        });
        let words = k.sizes.first().map_or(0, |s| s.1);
        let about = format!(
            "~{} tokens. {{tools}} stands for a line on each tool.",
            count(words)
        );
        let bar = div()
            .px_3()
            .pb_2()
            .flex()
            .items_center()
            .gap_3()
            .text_size(px(12.))
            .text_color(l.faint)
            .child(div().flex_1().child(about))
            .children(back.filter(|_| !differs))
            .when(differs, |e| {
                e.child(
                    div()
                        .id("prompt-undo")
                        .test_support()
                        .cursor_pointer()
                        .text_color(l.quiet)
                        .on_click(undo)
                        .child("Undo"),
                )
                .child(
                    self.link("prompt-save", "Save", move || save.clone(), cx)
                        .h(px(26.))
                        .px_3()
                        .flex()
                        .items_center()
                        .bg(l.accent)
                        .text_color(l.on_accent)
                        .font_weight(FontWeight::MEDIUM),
                )
            });
        let text = div()
            .id("kind-prompt-box")
            .test_support()
            .key_context("Prompt")
            .px_3()
            .py_2()
            .text_size(px(13.))
            .line_height(px(20.))
            .child(Textarea::new(&self.kind_box));
        self.framed(
            "Prompt",
            "",
            vec![div().child(text).child(bar).into_any_element()],
        )
    }

    /// All that the model is told, folded until somebody wants to see it.
    fn sent_part(&self, k: &KindView, s: &SettingsPage, cx: &Context<Self>) -> Div {
        let l = self.look;
        let sizes = k.sizes.iter().map(|(n, s)| format!("{n} ~{}", count(*s)));
        let sizes = sizes.collect::<Vec<_>>().join(" · ");
        let open = s.sent;
        let line = self
            .named(
                format!("~{} tokens with every request", count(k.tokens())),
                &sizes,
            )
            .child(self.link(
                "kind-sent",
                if open { "Hide" } else { "Show" },
                || Action::KindSent,
                cx,
            ))
            .into_any_element();
        let mut lines = vec![line];
        if open {
            let all = k.sent.trim().lines().map(|t| {
                // An empty line has no height by itself.
                div().min_h(px(18.)).child(t.to_owned())
            });
            lines.push(
                div()
                    .px_3()
                    .py_2()
                    .font_family(MONO)
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(l.quiet)
                    .children(all)
                    .into_any_element(),
            );
        }
        self.framed(
            "What is really sent",
            "The tools' own descriptions go beside it.",
            lines,
        )
    }

    /// The box with the prompt has that of the kind whose page is open.
    pub(super) fn mind_kind(
        &mut self,
        k: Option<&KindView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stops.page_is(k.map(|k| k.name.as_str()));
        let now = k.map(|k| (k.name.clone(), k.prompt.clone()));
        if self.kind_was == now {
            return;
        }
        if let Some((_, prompt)) = &now {
            let text = prompt.trim().to_owned();
            self.kind_box
                .update(cx, |b, cx| b.set_value(text, window, cx));
        }
        self.kind_was = now;
    }
}

/// What a kind has for a key that is written.
pub(super) fn kind_value(k: &KindView, key: &str) -> String {
    match key {
        "models" => k.models.join(", "),
        "description" => k.description.clone(),
        _ => String::new(),
    }
}

/// What was written in a box for a kind comes to this.
pub(super) fn kind_written(open: Option<&str>, key: &str, value: String) -> Option<Action> {
    let value = value.trim().to_owned();
    if value.is_empty() {
        return None;
    }
    Some(match key.split_once(':') {
        Some(("add", of)) => Action::AddKind {
            of: of.to_owned(),
            name: value.trim_start_matches('@').to_lowercase(),
            models: String::new(),
        },
        Some((_, of)) => Action::AddKind {
            of: of.to_owned(),
            name: String::new(),
            models: value,
        },
        None => Action::SetKind {
            name: open?.to_owned(),
            key: key.to_owned(),
            value: Some(value),
        },
    })
}
