//! Drawings only: the todo tree as it could look. Not part of the program.
#![allow(clippy::all, clippy::pedantic, dead_code)]
#![recursion_limit = "512"]
extern crate gpui_kit as gpui;
use std::sync::Arc;
use cheaphand_desktop::look::{Assets, Look, fonts};
use gpui::prelude::*;
use gpui::*;

type E = AnyElement;
#[derive(Clone, Copy, PartialEq)]
enum St { Open, Working, Needs, Blocked, Done, Dropped, Vague, Draft }
use St::*;

fn l() -> Look { Look::light() }
fn r() -> Div { div().flex().items_center() }
fn col() -> Div { div().flex().flex_col() }
fn ic(n: &str, s: f32, c: Hsla) -> Svg { svg().path(SharedString::from(format!("icons/{n}.svg"))).size(px(s)).flex_none().text_color(c) }
fn t(s: &str, size: f32, c: Hsla) -> Div { div().text_size(px(size)).text_color(c).child(s.to_string()) }
fn b(s: &str, size: f32, c: Hsla) -> Div { t(s, size, c).font_weight(FontWeight::SEMIBOLD) }
fn m(s: &str, size: f32, c: Hsla) -> Div { t(s, size, c).font_family("JetBrains Mono") }
fn sp() -> Div { div().flex_1() }

fn mark(s: St, on: bool) -> Div {
    let k = l();
    let w = k.on_accent;
    let base = r().justify_center().flex_none().size(px(15.)).rounded_full();
    match s {
        Open => base.border_1p5(if on { w } else { k.faint }),
        Vague => base.border_1p5(if on { w } else { k.violet }).border_dashed(),
        Draft => base.child(div().size(px(6.)).rounded_full().bg(if on { w } else { k.faint })),
        Working => base.border_1p5(if on { w } else { k.accent }).child(div().size(px(7.)).rounded_full().bg(if on { w } else { k.accent })),
        Needs => base.bg(k.warn).child(div().text_size(px(10.5)).line_height(px(12.)).font_weight(FontWeight::BOLD).text_color(w).child("?")),
        Blocked => base.border_1p5(k.faint).child(div().w(px(7.)).h(px(1.5)).bg(k.faint)),
        Done => base.bg(k.good).child(ic("check", 10., w)),
        Dropped => base.border_1p5(k.line).child(ic("x", 9., k.faint)),
    }
}
trait B15: Styled + Sized { fn border_1p5(self, c: Hsla) -> Self { self.border(px(1.5)).border_color(c) } }
impl<T: Styled + Sized> B15 for T {}

fn tag(s: &str, c: Hsla) -> Div {
    t(s, 11.5, c).px(px(6.)).py(px(1.)).rounded(px(5.)).border_1().border_color(c.opacity(0.45)).flex_none()
}
fn vague() -> Div { tag("Incomplete spec", l().violet).border_dashed() }
fn pill(s: &str) -> Div { t(s, 11.5, l().quiet).px(px(6.)).py(px(1.)).rounded(px(5.)).bg(l().field).flex_none() }
fn btn(s: &str) -> Div { t(s, 13., l().text).px(px(12.)).py(px(5.)).rounded(px(7.)).border_1().border_color(l().line).bg(l().ground).flex_none() }
fn go(s: &str) -> Div { t(s, 13., l().on_accent).px(px(12.)).py(px(6.)).rounded(px(7.)).bg(l().picked).flex_none() }
fn link(s: &str) -> Div { t(s, 13., l().accent).flex_none() }
fn card() -> Div { col().rounded(px(10.)).border_1().border_color(l().line).bg(l().ground) }
fn head(s: &str) -> Div { b(s, 12.5, l().faint) }
fn user(s: &str) -> Div { r().child(sp()).child(t(s, 14., l().text).line_height(px(21.)).px(px(14.)).py(px(9.)).rounded(px(12.)).bg(l().raised).max_w(px(330.))) }
fn says(s: &str) -> Div { t(s, 14., l().text).line_height(px(21.)) }
fn tool(icon: &str, verb: &str, what: &str, more: &str) -> Div {
    let k = l();
    r().gap(px(8.)).child(ic(icon, 14., k.faint)).when(!verb.is_empty(), |d| d.child(t(verb, 13., k.faint)))
        .child(m(what, 12.5, k.text)).when(!more.is_empty(), |d| d.child(t(more, 12., k.faint)))
}
fn composer(hint: &str) -> Div {
    let k = l();
    card().shadow_sm().p(px(12.)).gap(px(12.)).child(t(hint, 14., k.faint))
        .child(r().gap(px(18.)).child(t("Asks first", 12.5, k.quiet)).child(t("gpt-x high", 12.5, k.quiet)).child(sp())
            .child(r().justify_center().size(px(26.)).rounded(px(7.)).bg(k.field).child(ic("arrow-up", 14., k.quiet))))
}
fn check(on: bool) -> Div {
    let k = l();
    let d = r().justify_center().size(px(15.)).rounded(px(4.)).flex_none();
    if on { d.bg(k.picked).child(ic("check", 11., k.on_accent)) } else { d.border_1p5(k.faint) }
}
fn step(done: u8, s: &str) -> Div {
    let k = l();
    r().gap(px(9.)).child(match done {
        2 => r().size(px(15.)).justify_center().child(ic("check", 13., k.good)),
        1 => r().size(px(15.)).justify_center().child(div().size(px(7.)).rounded_full().bg(k.accent)),
        _ => r().size(px(15.)).justify_center().child(div().size(px(6.)).rounded_full().border_1().border_color(k.faint)),
    }).child(t(s, 13.5, if done == 2 { k.faint } else { k.text }))
}

/// A line of the tree.
struct L { deep: usize, s: St, title: &'static str, kids: bool, note: &'static str, more: Vec<E>, on: bool }
fn li(deep: usize, s: St, title: &'static str, note: &'static str) -> L { L { deep, s, title, kids: false, note, more: vec![], on: false } }
impl L {
    fn kids(mut self) -> Self { self.kids = true; self }
    fn on(mut self) -> Self { self.on = true; self }
    fn more(mut self, e: impl IntoElement) -> Self { self.more.push(e.into_any_element()); self }
    fn el(self, h: f32) -> Div {
        let k = l();
        let w = k.on_accent;
        let nc = match self.s { Working => k.accent, Needs => k.warn, Done => k.good, _ => k.faint };
        let tc = if self.on { w } else if matches!(self.s, Dropped | Done | Draft) { if self.s == Draft { k.quiet } else { k.faint } } else { k.text };
        r().h(px(h)).px(px(8.)).gap(px(8.)).rounded(px(6.)).when(self.on, |d| d.bg(k.picked))
            .pl(px(8. + 24. * self.deep as f32))
            .child(if self.kids { r().w(px(14.)).child(ic("chevron-down", 13., if self.on { w } else { k.faint })) } else { r().w(px(14.)) })
            .child(mark(self.s, self.on))
            .child(t(self.title, 14., tc).when(self.s == Dropped, |d| d.line_through()).flex_none())
            .when(self.s == Vague && !self.on, |d| d.child(vague())).when(self.s == Vague && self.on, |d| d.child(tag("Incomplete spec", w).border_dashed().border_color(w)))
            .when(self.s == Draft, |d| d.child(tag("Draft", if self.on { w } else { k.quiet })))
            .child(sp())
            .children(self.more)
            .when(!self.note.is_empty(), |d| d.child(t(self.note, 12.5, if self.on { w } else { nc }).flex_none()))
    }
}
fn list(ls: Vec<L>, h: f32) -> Div { col().children(ls.into_iter().map(|x| x.el(h))) }

fn sess(deep: f32, dot: Option<Hsla>, s: &str, on: bool) -> Div {
    let k = l();
    r().h(px(28.)).pl(px(16. + deep * 16.)).gap(px(6.)).rounded(px(6.)).when(on, |d| d.bg(k.picked))
        .child(r().size(px(10.)).justify_center().children(dot.map(|c| div().size(px(8.)).rounded_full().bg(c))))
        .child(t(s, 13.5, if on { k.on_accent } else { k.text }))
}
fn side(at: u8, _n: &str, rest: Vec<Div>) -> Div {
    let k = l();
    let line = |on: bool, icon: E, s: &str, n: &str| {
        let c = if on { k.on_accent } else { k.text };
        r().h(px(30.)).px(px(9.)).gap(px(8.)).rounded(px(6.)).when(on, |d| d.bg(k.picked)).child(icon).child(t(s, 13.5, c).font_weight(FontWeight::MEDIUM)).child(sp())
            .when(!n.is_empty(), |d| d.child(t(n, 12., if on { k.on_accent } else { k.quiet })))
    };
    let c = |on: bool| if on { k.on_accent } else { k.text };
    col().w(px(256.)).flex_none().bg(k.side).border_r_1().border_color(k.line).p(px(8.))
        .child(r().gap(px(8.)).child(r().flex_1().h(px(28.)).px(px(9.)).gap(px(8.)).rounded(px(7.)).bg(k.field)
            .child(ic("search", 13., k.faint)).child(t("Filter sessions", 13.5, k.faint)).child(sp()).child(t("Ctrl K", 12., k.faint)))
            .child(r().w(px(24.)).justify_center().child(ic("plus", 15., k.text))))
        .child(col().mt(px(8.)).gap(px(1.)).child(line(at == 2, ic("comment", 15., c(at == 2)).into_any_element(), "Inbox", "3"))
            .child(line(at == 1, r().justify_center().size(px(15.)).rounded(px(4.)).border_1p5(c(at == 1)).child(ic("check", 10., c(at == 1))).into_any_element(), "Todo", "")))
        .child(r().mt(px(14.)).mb(px(2.)).px(px(5.)).gap(px(6.)).child(ic("chevron-down", 12., k.faint)).child(b("Sessions", 12.5, k.faint)))
        .children(rest).child(sp())
        .child(r().gap(px(16.)).p(px(5.)).child(ic("archive", 15., k.text)).child(ic("gear", 15., k.text)))
}
fn chats() -> Vec<Div> {
    vec![sess(0., None, "Why is the build flaky?", false), sess(0., Some(l().accent), "Release notes", false), sess(0., None, "Try a darker header", false)]
}
fn bar(title: &str, under: &str, right: Vec<E>) -> Div {
    let k = l();
    r().h(px(50.)).flex_none().bg(k.bar).border_b_1().border_color(k.line).px(px(16.))
        .child(r().w(px(248.)).flex_none().child(sp()).child(ic("panel", 16., k.quiet)).pr(px(18.)))
        .child(col().child(b(title, 14., k.text)).when(!under.is_empty(), |d| d.child(t(under, 12., k.faint))))
        .child(sp()).child(r().gap(px(10.)).children(right))
}
fn win(w: f32, h: f32) -> Div {
    col().w(px(w)).h(px(h)).flex_none().rounded(px(11.)).overflow_hidden().bg(l().ground).border_1().border_color(rgb(0xc9c9d1)).shadow_lg()
}
fn page(n: &str, title: &str, words: &str, body: impl IntoElement) -> Div {
    let k = l();
    col().size_full().bg(rgb(0xe2e2ea)).font_family("Inter").text_color(k.text).px(px(20.)).pt(px(14.)).pb(px(12.)).gap(px(12.))
        .child(r().gap(px(10.)).child(b(n, 17., k.faint)).child(b(title, 17., k.text)).child(sp())
            .child(b("Drawing", 12.5, k.violet).px(px(10.)).py(px(3.)).rounded_full().border_1p5(k.violet).border_dashed()))
        .child(body).child(t(words, 14., k.quiet).line_height(px(20.)))
}
const W: f32 = 1240.;
const H: f32 = 756.;

fn shop() -> Vec<L> {
    vec![
        li(0, Vague, "Open the shop", "2 of 9 done").kids(),
        li(1, Open, "Checkout", "2 of 6 done").kids(),
        li(2, Done, "Pay by card", "Done"),
        li(2, Done, "Work out the shipping", "Done"),
        li(2, Working, "Coupon codes", "Working"),
        li(2, Needs, "Refunds", "Needs you"),
        li(2, Open, "Receipts by e-mail", "").more(pill("Next")),
        li(2, Draft, "Codes for one customer only", "").more(from("Coupon codes")),
        li(1, Vague, "Customer accounts", "").kids(),
        li(2, Open, "Sign in with e-mail", ""),
        li(2, Vague, "Wish lists", ""),
        li(1, Draft, "Product photos", ""),
        li(1, Dropped, "Loyalty points", "Dropped"),
        li(0, Vague, "Sell in other countries", ""),
    ]
}
fn from(s: &str) -> Div { r().gap(px(5.)).child(ic("bot", 12., l().faint)).child(t(&format!("from {s}"), 12.5, l().faint)) }
fn runbar(right: &str) -> Div {
    let k = l();
    r().gap(px(12.)).px(px(24.)).h(px(48.)).flex_none().border_b_1().border_color(k.line)
        .child(btn("Pause")).child(r().gap(px(7.)).child(div().size(px(8.)).rounded_full().bg(k.accent)).child(t(right, 13., k.accent))).child(t("1 needs you", 13., k.warn))
        .child(sp()).child(r().gap(px(5.)).child(ic("comment", 13., k.accent)).child(link("Plan in a chat"))).child(r().gap(px(5.)).child(ic("plus", 13., k.accent)).child(link("Add")))
}
fn popover(w: f32) -> Div { card().w(px(w)).shadow_lg().p(px(14.)).gap(px(10.)) }
fn choice(key: &str, s: &str, why: &str, first: bool) -> Div {
    let k = l();
    r().gap(px(10.)).px(px(8.)).py(px(5.)).rounded(px(6.)).when(first, |d| d.bg(k.raised))
        .child(r().justify_center().size(px(18.)).rounded(px(4.)).border_1().border_color(k.line).flex_none().child(t(key, 11.5, k.faint)))
        .child(col().child(t(s, 13.5, if first { k.accent } else { k.text })).when(!why.is_empty(), |d| d.child(t(why, 12., k.faint))))
}
const PLAN: &str = "Your plan. Agents work through what is ready.";

fn p1() -> Div {
    let k = l();
    let key = |s: St, a: &str| r().gap(px(6.)).child(mark(s, false)).child(t(a, 12.5, k.quiet));
    page("1", "The tree", "You mark what is ready. Agents take it from the top down, in your order. An incomplete spec and a draft are never started, but ready work under an incomplete spec is.",
        win(W, H).child(bar("Todo", PLAN, vec![]))
            .child(div().flex().flex_1().min_h_0().child(side(1, "1", chats()))
                .child(col().flex_1().child(runbar("1 working"))
                    .child(col().flex_1().px(px(24.)).py(px(12.)).child(list(shop(), 34.)).child(sp())
                        .child(r().gap(px(20.)).pt(px(12.)).border_t_1().border_color(k.line)
                            .child(key(Vague, "Incomplete spec: still being worked out")).child(key(Draft, "Draft: not to be started yet")).child(key(Open, "Ready")).child(key(Working, "Working")).child(key(Needs, "Needs you"))
                            .child(key(Done, "Done")).child(key(Dropped, "Dropped")))))))
}
fn art(icon: &str, a: &str, w: &str, st: &str, c: Hsla) -> Div {
    let k = l();
    r().h(px(32.)).px(px(10.)).gap(px(9.)).child(ic(icon, 14., k.quiet)).child(t(a, 13.5, k.accent).flex_none()).child(t(w, 12.5, k.faint)).child(sp()).child(t(st, 12.5, c).flex_none())
}
fn p2() -> Div {
    let k = l();
    let sec = |h: &str| head(h).mt(px(18.)).mb(px(6.));
    page("2", "One item, with its chat beside it", "An item says what done means. Its agent keeps the steps and attaches what it makes. What you write in the chat steers it while it works.",
        win(W, H).child(bar("Coupon codes", "Todo  ›  Open the shop  ›  Checkout", vec![r().gap(px(7.)).child(mark(Working, false)).child(t("Working", 13., k.accent)).into_any_element(), btn("Stop").into_any_element()]))
            .child(div().flex().flex_1().min_h_0().child(side(1, "1", chats()))
                .child(col().w(px(500.)).flex_none().px(px(24.)).py(px(6.)).border_r_1().border_color(k.line)
                    .child(sec("Done when")).child(col().gap(px(5.)).child(says("• A customer types one code at checkout and sees what it takes off.")).child(says("• A code that ran out says so, and nothing is lost.")).child(says("• The tests cover both.")))
                    .child(sec("Steps, by the agent")).child(col().gap(px(8.)).child(step(2, "Find where the total is worked out")).child(step(2, "Take the code off before shipping")).child(step(1, "Say so when a code ran out")).child(step(0, "Tests for both")))
                    .child(sec("Links")).child(card().py(px(3.))
                        .child(art("note", "SHOP-142", "Jira, by you", "In progress", k.faint))
                        .child(art("diff", "Take coupon codes at checkout", "review-base", "Open", k.good))
                        .child(art("pull", "acme/shop #318", "GitHub, the old try", "Closed", k.faint)))
                    .child(r().gap(px(5.)).mt(px(8.)).child(ic("plus", 13., k.accent)).child(link("Attach a link or a file")))
                    .child(sp()).child(t("It also knows the words of Checkout and Open the shop.", 12.5, k.faint).pb(px(10.))))
                .child(col().flex_1().min_w_0().p(px(20.)).gap(px(14.))
                    .child(tool("file", "Read", "src/cart.rs, src/total.rs", ""))
                    .child(says("The code came off after shipping. I moved it before, and the total is right now."))
                    .child(card().px(px(12.)).py(px(8.)).child(r().gap(px(8.)).child(ic("diff", 14., k.accent)).child(t("2 files changed", 13.5, k.text)).child(t("+24", 12.5, k.good)).child(t("−6", 12.5, k.bad)).child(sp()).child(link("View diff"))))
                    .child(user("Use the words from the help page for a code that ran out."))
                    .child(says("Will do. I'll take the sentence from there."))
                    .child(tool("terminal", "", "rg -n 'ran out' help/", "1 line"))
                    .child(sp()).child(composer("Steer this item")))))
}
fn small(title: &str, body: impl IntoElement) -> Div {
    let k = l();
    col().gap(px(7.)).child(b(title, 14., k.quiet)).child(win(610., 340.).p(px(14.)).relative().child(body))
}
fn p3() -> Div {
    let k = l();
    let pop = |x: f32, y: f32, d: Div| d.absolute().left(px(x)).top(px(y));
    let row = |s: St, a: &str, w: &str, key: &str, on: bool| r().gap(px(10.)).px(px(10.)).py(px(6.)).rounded(px(6.)).when(on, |d| d.bg(k.picked)).child(mark(s, on))
        .child(col().child(t(a, 13.5, if on { k.on_accent } else { k.text })).child(t(w, 12., if on { k.on_accent } else { k.faint }))).child(sp()).child(t(key, 12., if on { k.on_accent } else { k.faint }));
    let a = small("You mark an item, with a click or a key", div().child(list(vec![li(0, Open, "Checkout", "").kids(), li(1, Working, "Coupon codes", "Working"), li(1, Draft, "Gift cards", "").on()], 32.))
        .child(pop(56., 112., card().w(px(470.)).shadow_lg().p(px(6.)).child(row(Open, "Ready", "It says what done means. An agent takes it when its turn comes.", "R", true)).child(row(Draft, "Draft", "No agent starts it, nor anything in it.", "D", false)).child(row(Vague, "Incomplete spec", "Still being worked out. Agents add nothing to it.", "I", false)))));
    let d = small("Nothing in a draft starts", div().child(list(vec![li(0, Draft, "Newsletter", "").kids(), li(1, Open, "Sign up in the footer", "Waits for Newsletter"), li(1, Open, "Send it every Friday", "Waits for Newsletter"), li(0, Vague, "Customer accounts", "").kids(), li(1, Open, "Sign in with e-mail", "").more(pill("Next")), li(1, Vague, "Wish lists", "")], 32.))
        .child(t("Mark Newsletter ready, and both join the queue. Sign in with e-mail can start already: it is ready, and an incomplete spec above doesn't hold it back.", 13., k.faint).line_height(px(19.)).px(px(10.)).pt(px(16.))));
    let b2 = small("You mark one incomplete, under a defined item", div().child(list(vec![li(0, Open, "Checkout", "").kids(), li(1, Done, "Pay by card", "Done"), li(1, Open, "Refunds", "").on()], 32.))
        .child(pop(56., 112., popover(500.).gap(px(7.)).child(b("Refunds can't be an incomplete spec here", 13.5, k.text)).child(t("Checkout is defined, so everything in it is too.", 13., k.faint))
            .child(col().child(choice("1", "Make it a draft", "No agent starts it until you're happy with it", true)).child(choice("2", "Mark Checkout incomplete too", "", false)).child(choice("3", "Move Refunds out of Checkout", "", false))))));
    let c = small("You drag an incomplete one into a defined item", div().child(list(vec![li(0, Open, "Checkout", "").kids(), li(1, Working, "Coupon codes", "Working"), li(1, Vague, "Wish lists", "").on()], 32.))
        .child(pop(56., 112., popover(500.).gap(px(7.)).child(b("Wish lists is still an incomplete spec", 13.5, k.text)).child(t("Checkout is defined, so what goes into it has to be.", 13., k.faint))
            .child(col().child(choice("1", "Put it in as a draft", "", true)).child(choice("2", "Put it beside Checkout", "", false)).child(choice("3", "Mark Checkout incomplete too", "", false))))));
    page("3", "Ready, draft or incomplete", "Only you set these marks. An incomplete spec can only sit under another one, and cheaphand checks that on every add, move and mark.",
        col().gap(px(12.)).child(div().flex().gap(px(20.)).child(a).child(d)).child(div().flex().gap(px(20.)).child(b2).child(c)))
}
fn p4() -> Div {
    let k = l();
    let live = |s: &str| t(s, 12.5, k.faint);
    let stop = || btn("Stop").py(px(2.)).text_size(px(12.));
    let v = vec![
        li(0, Vague, "Open the shop", "2 of 9 done").kids(),
        li(1, Open, "Checkout", "2 of 6 done").kids(),
        li(2, Done, "Pay by card", "Done"), li(2, Done, "Work out the shipping", "Done"),
        li(2, Working, "Coupon codes", "Working").more(live("Step 3 of 4: Say so when a code ran out")).more(stop()),
        li(2, Needs, "Refunds", "Needs you").more(live("How long can someone send things back?")),
        li(2, Working, "Receipts by e-mail", "Working").more(live("Step 1 of 3: Read how mails are sent")).more(stop()),
        li(2, Draft, "Codes for one customer only", "").more(from("Coupon codes")),
        li(1, Vague, "Customer accounts", "").kids(),
        li(2, Open, "Sign in with e-mail", "").more(pill("Next")),
        li(2, Vague, "Wish lists", ""),
        li(1, Draft, "Product photos", ""),
    ];
    let f = |d: f32, s: &str, w: &str| r().pl(px(d * 18.)).gap(px(8.)).child(ic("folder", 13., k.faint)).child(m(s, 12.5, k.text)).child(t(w, 12.5, k.faint));
    page("4", "While it runs", "Run stays on until you pause it. Whatever you mark ready joins the queue. An item that waits for you holds up nothing else.",
        win(W, H).child(bar("Todo", PLAN, vec![]))
            .child(div().flex().flex_1().min_h_0().child(side(1, "1", chats()))
                .child(col().flex_1()
                    .child(r().gap(px(12.)).px(px(24.)).h(px(48.)).flex_none().border_b_1().border_color(k.line)
                        .child(btn("Pause")).child(r().gap(px(7.)).child(div().size(px(8.)).rounded_full().bg(k.accent)).child(t("2 working", 13., k.accent)))
                        .child(t("1 needs you", 13., k.warn)).child(sp())
                        .child(r().gap(px(8.)).child(t("At once", 13., k.faint)).child(r().rounded(px(7.)).border_1().border_color(k.line).child(t("−", 14., k.quiet).px(px(9.)).py(px(3.))).child(t("2", 13.5, k.text).px(px(8.))).child(t("+", 14., k.quiet).px(px(9.)).py(px(3.))))))
                    .child(col().flex_1().px(px(24.)).py(px(12.)).child(list(v, 34.)).child(sp())
                        .child(card().p(px(14.)).gap(px(7.)).child(r().child(b("Each item has a folder of its own", 13.5, k.text)).child(sp()).child(t("Agents fetch the repositories they need into it, so two never meet.", 12.5, k.faint)))
                            .child(f(0., "~/.cheaphand/todo/open-the-shop/checkout/", ""))
                            .child(f(1., "coupon-codes/shop/", "a clone that this agent made"))
                            .child(f(1., "receipts-by-e-mail/shop/", "another clone")).child(f(1., "receipts-by-e-mail/mails/", "and a second repository")))))))
}
fn p5() -> Div {
    let k = l();
    let kid = |d: f32, on: bool, a: &str, w: &str| r().items_start().gap(px(10.)).pl(px(12. + d * 22.)).pr(px(12.)).py(px(7.)).child(check(on).mt(px(2.)))
        .child(col().flex_1().gap(px(1.)).child(t(a, 14., if on { k.text } else { k.faint })).child(t(w, 12.5, k.faint))).child(ic("pen", 13., k.faint));
    page("5", "Planning in a chat", "/intent on an incomplete spec, or on nothing yet: you work out together what to build. The agent proposes, and only what you add gets into the tree.",
        win(W, H).child(bar("Customer accounts", "Todo  ›  Open the shop", vec![r().gap(px(7.)).child(vague()).into_any_element()]))
            .child(div().flex().flex_1().min_h_0().child(side(1, "1", chats()))
                .child(col().flex_1().min_w_0().p(px(20.)).gap(px(14.)).border_r_1().border_color(k.line)
                    .child(r().gap(px(7.)).child(ic("comment", 13., k.faint)).child(t("Intent chat. It changes no files and starts nothing.", 12.5, k.faint)))
                    .child(user("Customers should have an account. What do we need first?"))
                    .child(says("What should an account do on the first day: only show past orders, or also keep addresses?"))
                    .child(user("Orders and addresses. Wish lists can wait, I don't know yet how they should work."))
                    .child(tool("file", "Read", "src/orders.rs, src/mail.rs", ""))
                    .child(says("The sign-in is in the tree already. Orders would come next, and then the addresses."))
                    .child(sp()).child(composer("Say what to change, or edit the list")))
                .child(col().w(px(470.)).flex_none().p(px(18.)).gap(px(12.))
                    .child(card().border_color(k.accent)
                        .child(col().px(px(14.)).py(px(11.)).gap(px(2.)).child(b("Proposed for Customer accounts", 14.5, k.text)).child(t("5 items. Click one to change its words, drag to move it.", 12.5, k.faint)))
                        .child(div().h(px(1.)).bg(k.line)).child(col().py(px(5.))
                        .child(kid(0., true, "Order history", "Done when: everything in it is"))
                        .child(kid(1., true, "List all orders", "Done when: newest first, 20 to a page"))
                        .child(kid(1., true, "Order the same again", "Done when: fills the cart, says what isn't sold any more"))
                        .child(kid(0., true, "Keep addresses", "Done when: a saved one fills the checkout"))
                        .child(kid(0., false, "Change the e-mail address", "Done when: the new one is checked by mail first")))
                        .child(div().h(px(1.)).bg(k.line))
                        .child(r().p(px(12.)).gap(px(10.)).child(go("Add 4 as ready")).child(btn("Add as drafts")).child(sp()).child(t("Not now", 13., k.faint))))
                    .child(col().px(px(4.)).gap(px(10.)).pt(px(4.))
                        .child(r().items_start().gap(px(9.)).child(mark(Open, false).mt(px(2.))).child(div().w(px(400.)).child(t("Ready ones join the queue. If it runs, the next free agent takes the first.", 13., k.quiet).line_height(px(19.)))))
                        .child(r().items_start().gap(px(9.)).child(mark(Draft, false).mt(px(2.))).child(t("Drafts stay until you mark them ready, one at a time or all.", 13., k.quiet).line_height(px(19.)).flex_1())))
                    .child(sp()).child(t("Wish lists stays an incomplete spec.", 12.5, k.faint)))))
}
fn p6() -> Div {
    let k = l();
    page("6", "What an agent finds on the way", "An agent can note what should follow. That is always a draft beside its own item, linked to where it came from. It never starts by itself.",
        win(W, H).child(bar("Todo", PLAN, vec![]))
            .child(div().flex().flex_1().min_h_0().child(side(1, "1", chats()))
                .child(col().flex_1().child(runbar("1 working"))
                    .child(col().px(px(24.)).pt(px(12.)).child(list(vec![
                        li(0, Vague, "Open the shop", "2 of 9 done").kids(), li(1, Open, "Checkout", "2 of 6 done").kids(),
                        li(2, Working, "Coupon codes", "Working"),
                        li(2, Draft, "Codes for one customer only", "").more(r().gap(px(5.)).child(ic("bot", 12., k.on_accent)).child(t("from Coupon codes", 12.5, k.on_accent))).on(),
                        li(2, Draft, "Round prices in one place", "").more(from("Coupon codes")),
                        li(2, Open, "Receipts by e-mail", "").more(pill("Next"))], 34.)))
                    .child(r().items_start().gap(px(20.)).px(px(24.)).pt(px(20.))
                        .child(card().flex_1().p(px(16.)).gap(px(10.)).child(r().gap(px(8.)).child(mark(Draft, false)).child(b("Codes for one customer only", 15., k.text)).child(tag("Draft", k.quiet)))
                            .child(head("Done when")).child(says("• A code can belong to one customer, and works for nobody else."))
                            .child(head("Links")).child(r().gap(px(8.)).child(ic("todo", 0., k.quiet)).child(t("Came from", 13., k.faint)).child(link("Coupon codes")))
                            .child(r().gap(px(10.)).mt(px(4.)).child(go("Mark as ready")).child(btn("Talk about it")).child(btn("Drop it"))))
                        .child(card().w(px(400.)).p(px(16.)).gap(px(12.)).child(b("From the agent's chat", 12.5, k.faint))
                            .child(says("The shop also sends codes to single customers. That isn't part of this item, so I left it alone."))
                            .child(r().gap(px(8.)).child(ic("note", 14., k.faint)).child(t("Noted for later:", 13., k.faint)).child(link("Codes for one customer only"))))))))
}
fn entry(icon: E, a: &str, w: &str, of: &str, age: &str, on: bool) -> Div {
    let k = l();
    r().items_start().gap(px(11.)).px(px(16.)).py(px(11.)).border_b_1().border_color(k.line).when(on, |d| d.bg(k.raised)).child(r().size(px(18.)).justify_center().child(icon))
        .child(col().flex_1().min_w_0().gap(px(2.)).child(r().child(t(a, 14., k.text).font_weight(FontWeight::MEDIUM)).child(sp()).child(t(age, 12., k.faint)))
            .child(t(w, 13., k.quiet)).child(t(of, 12., k.faint)))
}
fn p7() -> Div {
    let k = l();
    let sec = |s: &str| b(s, 13., k.quiet);
    page("7", "The inbox", "All that waits for you, from every chat and from the todo tree: reviews, questions, and what an agent says is done. An entry leaves once it's dealt with.",
        win(W, H).child(bar("Inbox", "3 wait for you", vec![]))
            .child(div().flex().flex_1().min_h_0().child(side(2, "", chats()))
                .child(col().w(px(400.)).flex_none().border_r_1().border_color(k.line)
                    .child(entry(ic("diff", 16., k.accent).into_any_element(), "Take coupon codes at checkout", "Review  +61 −9 in 4 files", "Todo  ›  Checkout  ›  Coupon codes", "4 min", true))
                    .child(entry(mark(Needs, false).into_any_element(), "How long can someone send things back?", "Question", "Todo  ›  Checkout  ›  Refunds", "20 min", false))
                    .child(entry(mark(Done, false).into_any_element(), "Words for the 2.0 release notes", "Says it's done", "Chat  ›  Release notes", "1 h", false))
                    .child(sp()).child(t("Empty? Then there is no Inbox line at the left.", 12.5, k.faint).p(px(16.))))
                .child(col().flex_1().min_w_0().p(px(22.)).gap(px(9.))
                    .child(b("Take coupon codes at checkout", 18., k.text))
                    .child(r().gap(px(8.)).child(tag("Open", k.good)).child(t("review-base pull request from", 13., k.faint)).child(link("Coupon codes")))
                    .child(sec("What").mt(px(8.))).child(says("Customers can type one code at checkout and see what it takes off."))
                    .child(sec("Why")).child(says("Codes from the newsletter only worked by phone so far."))
                    .child(sec("Approach")).child(says("The code comes off in total(), before shipping, so receipts and refunds see the same number."))
                    .child(sec("Tested")).child(says("14 tests, with a code that ran out and one used twice."))
                    .child(sec("Gotchas")).child(says("Old orders have no code. They read as none, not as an error."))
                    .child(sp()).child(r().gap(px(10.)).child(go("Review it")).child(btn("Open its chat")).child(sp()).child(t("4 files", 13., k.faint)).child(t("+61", 12.5, k.good)).child(t("−9", 12.5, k.bad))))))
}
fn p8() -> Div {
    let k = l();
    let dl = |n: &str, s: &str, c: Hsla, g: &str| r().h(px(22.)).bg(c).child(m(n, 12., k.faint).w(px(44.)).pl(px(12.))).child(m(g, 12.5, k.faint).w(px(16.))).child(m(s, 12.5, k.text).whitespace_nowrap());
    let no = hsla(0., 0., 0., 0.); let add = k.good.opacity(0.13); let del = k.bad.opacity(0.13);
    let tab = |icon: &str, s: &str, n: &str, on: bool| r().gap(px(6.)).pb(px(8.)).when(on, |d| d.border_b_2().border_color(k.accent)).child(ic(icon, 14., k.quiet)).child(t(s, 13.5, k.text)).when(!n.is_empty(), |d| d.child(pill(n)));
    page("8", "A review, opened from the inbox", "It is review-base's own page. Your comments go to the agent that opened it. It answers in the thread and updates the same pull request.",
        win(W, H).child(bar("Take coupon codes at checkout", "Inbox", vec![btn("Not yet, see comments").into_any_element(), go("Yes, it's done").into_any_element()]))
            .child(div().flex().flex_1().min_h_0().child(side(2, "", chats()))
                .child(col().flex_1().min_w_0().px(px(24.)).pt(px(16.)).gap(px(14.))
                    .child(r().gap(px(8.)).child(b("Take coupon codes at checkout", 20., k.text)).child(tag("Open", k.good)).child(sp()).child(r().gap(px(6.)).child(ic("terminal", 13., k.quiet)).child(t("Code", 13., k.text)).px(px(10.)).py(px(5.)).rounded(px(7.)).border_1().border_color(k.line)))
                    .child(r().gap(px(24.)).border_b_1().border_color(k.line).child(tab("comment", "Conversation", "1", false)).child(tab("session", "Commits", "2", false)).child(tab("diff", "Files changed", "4", true)).child(sp()).child(t("1 of 4 viewed", 12.5, k.faint)))
                    .child(card().overflow_hidden()
                        .child(r().h(px(36.)).px(px(12.)).gap(px(8.)).bg(k.raised).border_b_1().border_color(k.line).child(ic("chevron-down", 12., k.faint)).child(m("src/total.rs", 12.5, k.text)).child(t("+9", 12., k.good)).child(t("−3", 12., k.bad)).child(sp()).child(check(false)).child(t("Viewed", 12.5, k.quiet)))
                        .child(dl("41", "pub fn total(cart: &Cart, code: Option<&Code>) -> Money {", no, " "))
                        .child(dl("42", "    let sum = cart.sum() + shipping(cart);", del, "−"))
                        .child(dl("42", "    let off = code.map_or(Money::ZERO, |c| c.off(cart.sum()));", add, "+"))
                        .child(dl("43", "    let sum = cart.sum() - off + shipping(cart);", add, "+"))
                        .child(col().p(px(14.)).gap(px(12.)).border_t_1().border_b_1().border_color(k.line)
                            .child(col().gap(px(4.)).child(r().gap(px(8.)).child(b("You", 13., k.text)).child(t("2 min", 12., k.faint))).child(says("Can this go below zero with a large code?")))
                            .child(col().gap(px(4.)).child(r().gap(px(8.)).child(b("cheaphand", 13., k.text)).child(tag("agent", k.accent)).child(t("just now", 12., k.faint))).child(says("It could. The code now takes off at most the sum, and there's a test for it."))
                                .child(r().gap(px(6.)).child(t("Changed", 12.5, k.faint)).child(link("src/total.rs:42").text_size(px(12.5)))))
                            .child(r().child(t("Reply…", 13.5, k.faint).flex_1().px(px(10.)).py(px(6.)).rounded(px(7.)).border_1().border_color(k.line))))
                        .child(dl("44", "    sum.rounded()", no, " ")).child(dl("45", "}", no, " ")))
                    .child(r().gap(px(8.)).px(px(12.)).child(ic("chevron-right", 12., k.faint)).child(m("src/cart.rs", 12.5, k.text)).child(t("+15", 12., k.good)).child(t("−6", 12., k.bad)))
                    .child(sp()))))
}
fn term(w: f32, h: f32, body: Div) -> Div {
    let k = l();
    win(w, h).child(r().h(px(30.)).flex_none().bg(k.bar).border_b_1().border_color(k.line).px(px(12.)).gap(px(7.)).children([0xff5f57, 0xfebc2e, 0x28c840].map(|c| div().size(px(11.)).rounded_full().bg(rgb(c)))).child(sp()).child(t("cheaphand", 12.5, k.faint)).child(sp())).child(body)
}
fn p9() -> Div {
    let k = l();
    let ln = |parts: Vec<(&str, Hsla)>| r().h(px(22.)).children(parts.into_iter().map(|(s, c)| m(s, 13., c).whitespace_nowrap().flex_none()));
    let row = |on: bool, a: &str, g: &str, gc: Hsla, s: &str, e: &str, ec: Hsla| {
        let w = k.on_accent;
        r().h(px(23.)).px(px(8.)).rounded(px(4.)).when(on, |d| d.bg(k.picked)).child(m(a, 13., k.faint).whitespace_nowrap()).child(m(g, 13., if on { w } else { gc }).w(px(20.))).child(m(s, 13., if on { w } else if gc == k.good || gc == k.line { k.faint } else { k.text })).child(sp()).child(m(e, 12.5, if on { w } else { ec }))
    };
    let i = "  "; let j = "    ";
    let key = |a: &str, b: &str| r().gap(px(5.)).child(m(a, 12.5, k.accent)).child(m(b, 12.5, k.faint));
    let title = |a: &str, w: &str| r().child(m(a, 13.5, k.text).font_weight(FontWeight::BOLD)).child(m(w, 12.5, k.faint).pl(px(14.)));
    let todo = col().flex_1().px(px(16.)).py(px(13.)).child(title("Todo", "running, 1 at once, 1 needs you")).child(div().h(px(8.)))
        .child(row(false, "", "▾", k.faint, "Open the shop", "incomplete spec", k.violet))
        .child(row(false, i, "▾", k.faint, "Checkout", "2 of 6 done", k.faint))
        .child(row(false, j, "✓", k.good, "Pay by card", "done", k.good))
        .child(row(false, j, "✓", k.good, "Work out the shipping", "done", k.good))
        .child(row(false, j, "●", k.accent, "Coupon codes", "working, step 3 of 4", k.accent))
        .child(row(true, j, "?", k.warn, "Refunds", "needs you", k.warn))
        .child(row(false, j, "○", k.faint, "Receipts by e-mail", "next", k.quiet))
        .child(row(false, j, "·", k.faint, "Codes for one customer only", "draft", k.faint))
        .child(row(false, i, "▾", k.faint, "Customer accounts", "incomplete spec", k.violet))
        .child(row(false, j, "○", k.faint, "Sign in with e-mail", "ready", k.faint))
        .child(row(false, j, "◌", k.violet, "Wish lists", "incomplete spec", k.violet))
        .child(row(false, i, "·", k.faint, "Product photos", "draft", k.faint))
        .child(sp())
        .child(col().rounded(px(6.)).border_1().border_color(k.warn).p(px(10.))
            .child(ln(vec![("Refunds asks ", k.warn), ("How long can someone send things back?", k.text)]))
            .child(ln(vec![("1", k.accent), (" 14 days   ", k.text), ("2", k.accent), (" 30 days   ", k.text), ("3", k.accent), (" write something else", k.text)])))
        .child(div().h(px(10.)))
        .child(r().gap(px(16.)).child(key("enter", "chat")).child(key("a", "add")).child(key("r", "ready")).child(key("d", "draft")).child(key("i", "plan in a chat")).child(key("p", "pause")).child(key("esc", "back")));
    let inbox = col().flex_1().px(px(16.)).py(px(13.)).child(title("Inbox", "3 wait for you")).child(div().h(px(8.)))
        .child(row(true, "", "±", k.accent, "Take coupon codes at checkout", "review", k.accent))
        .child(row(false, "", "?", k.warn, "How long can someone send things back?", "question", k.warn))
        .child(row(false, "", "✓", k.good, "Words for the 2.0 release notes", "says it's done", k.good))
        .child(div().h(px(14.))).child(div().h(px(1.)).bg(k.line)).child(div().h(px(12.)))
        .child(ln(vec![("Take coupon codes at checkout  ", k.text), ("+61 ", k.good), ("−9", k.bad)]))
        .child(ln(vec![("Todo › Checkout › Coupon codes", k.faint)])).child(div().h(px(8.)))
        .child(ln(vec![("What      ", k.accent), ("One code at checkout, and what it takes off.", k.text)]))
        .child(ln(vec![("Why       ", k.accent), ("Newsletter codes only worked by phone.", k.text)]))
        .child(ln(vec![("Approach  ", k.accent), ("Comes off in total(), before shipping.", k.text)]))
        .child(ln(vec![("Tested    ", k.accent), ("14 tests, also a code that ran out.", k.text)]))
        .child(ln(vec![("Gotchas   ", k.accent), ("Old orders have no code: read as none.", k.text)]))
        .child(sp())
        .child(r().gap(px(16.)).child(key("enter", "review")).child(key("c", "chat")).child(key("y", "it's done")).child(key("n", "not yet")).child(key("esc", "back")));
    let foot = col().flex_1().px(px(16.)).py(px(10.)).child(sp()).child(div().h(px(1.)).bg(k.line)).child(div().h(px(8.)))
        .child(ln(vec![("› ", k.accent), ("Ask for something, or / for commands", k.faint)]))
        .child(r().h(px(22.)).child(m("release notes", 12.5, k.faint)).child(sp()).child(m("3 wait for you, /inbox", 12.5, k.warn)).child(m("  ·  gpt-x high  ·  12k/128k", 12.5, k.faint)));
    page("9", "In the terminal", "/todo and /inbox open the same two lists with the same words. Anywhere else, the bottom line tells you when something waits.",
        col().gap(px(14.)).child(div().flex().gap(px(20.)).child(term(610., 600., todo)).child(term(610., 600., inbox))).child(term(1240., 140., foot)))
}

struct Pic(fn() -> Div);
impl Render for Pic { fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { (self.0)() } }

#[::core::prelude::v1::test]
fn todo_drawings() {
    let mut cx = HeadlessAppContext::with_platform(Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts("Inter")), Arc::new(Assets), || gpui::platform::current_headless_renderer());
    cx.update(|cx| { cx.text_system().add_fonts(fonts()).unwrap(); });
    let only = std::env::var("ONLY").unwrap_or_default();
    for (n, f) in [p1 as fn() -> Div, p2, p3, p4, p5, p6, p7, p8, p9].into_iter().enumerate() {
        let n = (n + 1).to_string();
        if !only.is_empty() && !only.contains(&n) { continue; }
        let w = cx.open_window(size(px(1280.), px(872.)), |_, cx| cx.new(|_| Pic(f))).unwrap();
        cx.simulate_window_scale_factor_change(w.into(), 1.25);
        cx.run_until_parked();
        cx.update_window(w.into(), |_, window, cx| { window.draw(cx).clear(cx); }).unwrap();
        cx.run_until_parked();
        cx.capture_screenshot(w.into()).unwrap().save(format!("/tmp/todod/pics/todo2-{n}.png")).unwrap();
    }
}
