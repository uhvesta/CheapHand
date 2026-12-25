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
enum St { Open, Working, Needs, Blocked, Done, Dropped, Vague }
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
        let tc = if self.on { w } else if matches!(self.s, Dropped | Done) { k.faint } else { k.text };
        r().h(px(h)).px(px(8.)).gap(px(8.)).rounded(px(6.)).when(self.on, |d| d.bg(k.picked))
            .pl(px(8. + 24. * self.deep as f32))
            .child(if self.kids { r().w(px(14.)).child(ic("chevron-down", 13., if self.on { w } else { k.faint })) } else { r().w(px(14.)) })
            .child(mark(self.s, self.on))
            .child(t(self.title, 14., tc).when(self.s == Dropped, |d| d.line_through()).flex_none())
            .when(self.s == Vague && !self.on, |d| d.child(vague())).when(self.s == Vague && self.on, |d| d.child(tag("Incomplete spec", w).border_dashed().border_color(w)))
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
fn side(todo_on: bool, todo_note: &str, rest: Vec<Div>) -> Div {
    let k = l();
    let c = if todo_on { k.on_accent } else { k.text };
    col().w(px(256.)).flex_none().bg(k.side).border_r_1().border_color(k.line).p(px(8.))
        .child(r().gap(px(8.)).child(r().flex_1().h(px(28.)).px(px(9.)).gap(px(8.)).rounded(px(7.)).bg(k.field)
            .child(ic("search", 13., k.faint)).child(t("Filter sessions", 13.5, k.faint)).child(sp()).child(t("Ctrl K", 12., k.faint)))
            .child(r().w(px(24.)).justify_center().child(ic("plus", 15., k.text))))
        .child(r().mt(px(8.)).h(px(30.)).px(px(9.)).gap(px(8.)).rounded(px(6.)).when(todo_on, |d| d.bg(k.picked))
            .child(r().justify_center().size(px(15.)).rounded(px(4.)).border_1p5(c).child(ic("check", 10., c)))
            .child(t("Todo", 13.5, c).font_weight(FontWeight::MEDIUM)).child(sp())
            .when(!todo_note.is_empty(), |d| d.child(div().size(px(8.)).rounded_full().bg(k.warn).when(todo_on, |d| d.border_1().border_color(k.on_accent)))
                .child(t(todo_note, 12., if todo_on { k.on_accent } else { k.quiet }))))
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
        li(0, Vague, "Open the shop", "2 of 8 done").kids(),
        li(1, Open, "Checkout", "2 of 5 done").kids(),
        li(2, Done, "Pay by card", "Done"),
        li(2, Done, "Work out the shipping", "Done"),
        li(2, Working, "Coupon codes", "Working"),
        li(2, Needs, "Refunds", "Needs you"),
        li(2, Open, "Receipts by e-mail", "").more(pill("Next")),
        li(1, Vague, "Customer accounts", "").kids(),
        li(2, Open, "Sign in with e-mail", ""),
        li(2, Vague, "Wish lists", ""),
        li(1, Blocked, "Product photos", "Waits for the photographer"),
        li(1, Dropped, "Loyalty points", "Dropped"),
        li(0, Vague, "Sell in other countries", "1 suggestion"),
    ]
}
fn runbar(running: bool) -> Div {
    let k = l();
    r().gap(px(10.)).px(px(24.)).h(px(48.)).flex_none().border_b_1().border_color(k.line)
        .when(!running, |d| d.child(go("Run")).child(t("Nothing runs until you press it.", 13., k.faint)))
        .when(running, |d| d.child(btn("Pause all")).child(div().size(px(8.)).rounded_full().bg(k.accent)).child(t("1 working", 13., k.accent)).child(t("1 needs you", 13., k.warn)))
        .child(sp()).child(r().gap(px(5.)).child(ic("plus", 13., k.accent)).child(link("Add")))
}
fn popover(w: f32) -> Div { card().w(px(w)).shadow_lg().p(px(14.)).gap(px(10.)) }
fn choice(key: &str, s: &str, why: &str, first: bool) -> Div {
    let k = l();
    r().gap(px(10.)).px(px(8.)).py(px(5.)).rounded(px(6.)).when(first, |d| d.bg(k.raised))
        .child(r().justify_center().size(px(18.)).rounded(px(4.)).border_1().border_color(k.line).flex_none().child(t(key, 11.5, k.faint)))
        .child(col().child(t(s, 13.5, if first { k.accent } else { k.text })).when(!why.is_empty(), |d| d.child(t(why, 12., k.faint))))
}

fn p1() -> Div {
    let k = l();
    let key = |s: St, a: &str| r().gap(px(6.)).child(mark(s, false)).child(t(a, 12.5, k.quiet));
    page("1", "The tree", "Every line says two things: whether it is defined, and where the work stands. Agents only take what is defined, from the top down, in your order.",
        win(W, H).child(bar("Todo", "Your plan. Agents work through what is defined.", vec![]))
            .child(div().flex().flex_1().min_h_0().child(side(true, "1", chats()))
                .child(col().flex_1().child(runbar(true))
                    .child(col().flex_1().px(px(24.)).py(px(14.)).child(list(shop(), 34.)).child(sp())
                        .child(r().gap(px(20.)).pt(px(12.)).border_t_1().border_color(k.line)
                            .child(key(Vague, "Incomplete spec: you're still working it out")).child(key(Open, "Open")).child(key(Working, "Working")).child(key(Needs, "Needs you"))
                            .child(key(Blocked, "Blocked")).child(key(Done, "Done")).child(key(Dropped, "Dropped")))))))
}
fn p2() -> Div {
    let k = l();
    let sec = |h: &str| head(h).mt(px(16.)).mb(px(6.));
    page("2", "One item, with its chat beside it", "Opening an item shows its words and the agent's steps. The steps stay in the item. What you write in the chat steers the agent while it works.",
        win(W, H).child(bar("Coupon codes", "Todo  ›  Open the shop  ›  Checkout", vec![r().gap(px(7.)).child(mark(Working, false)).child(t("Working", 13., k.accent)).into_any_element(), btn("Stop").into_any_element()]))
            .child(div().flex().flex_1().min_h_0().child(side(true, "1", chats()))
                .child(col().w(px(478.)).flex_none().px(px(24.)).py(px(6.)).border_r_1().border_color(k.line)
                    .child(sec("What")).child(says("A customer can type one code at checkout and sees what it takes off."))
                    .child(sec("Done when")).child(col().gap(px(5.)).child(says("• A code comes off once, before shipping.")).child(says("• A code that ran out says so, and nothing is lost.")).child(says("• The tests cover both.")))
                    .child(sec("Leave alone")).child(says("How cards are charged."))
                    .child(sec("Steps, by the agent")).child(col().gap(px(8.)).child(step(2, "Find where the total is worked out")).child(step(2, "Take the code off before shipping")).child(step(1, "Say so when a code ran out")).child(step(0, "Tests for both")))
                    .child(sec("Suggested for later")).child(card().p(px(10.)).gap(px(8.)).child(t("Codes for one customer only", 13.5, k.text))
                        .child(r().gap(px(14.)).child(link("Add to Checkout")).child(t("Not now", 13., k.faint)).child(sp()).child(t("Never runs by itself", 12., k.faint))))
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
    let a = small("You define an item", col().gap(px(9.)).child(r().gap(px(8.)).child(mark(Vague, false)).child(b("Wish lists", 15., k.text)).child(vague()))
        .child(head("What")).child(says("A customer can keep things for later."))
        .child(head("Done when"))
        .child(card().border_color(k.accent).p(px(10.)).gap(px(4.)).child(says("• Anything can be kept with one click.")).child(says("• The list is still there on another device.")))
        .child(r().gap(px(10.)).mt(px(6.)).child(go("Mark as defined")).child(btn("Ask an agent what's missing")))
        .child(t("The agent then only asks and suggests. It changes nothing itself.", 12.5, k.faint)));
    let pop = |x: f32, y: f32, d: Div| d.absolute().left(px(x)).top(px(y));
    let b2 = small("You mark one incomplete, under a defined item", div().child(list(vec![li(0, Open, "Checkout", "Defined").kids(), li(1, Done, "Pay by card", "Done"), li(1, Open, "Refunds", "").on()], 32.))
        .child(pop(56., 112., popover(500.).gap(px(7.)).child(b("Refunds can't be an incomplete spec here", 13.5, k.text)).child(t("Checkout is defined, so everything in it is too.", 13., k.faint))
            .child(col().child(choice("1", "Write down what's unclear as a question", "Refunds waits for you until it's answered", true)).child(choice("2", "Mark Checkout incomplete too", "", false)).child(choice("3", "Move Refunds out of Checkout", "", false))))));
    let c = small("You drag an incomplete one into a defined item", div().child(list(vec![li(0, Open, "Checkout", "Defined").kids(), li(1, Working, "Coupon codes", "Working"), li(1, Vague, "Wish lists", "").on()], 32.))
        .child(pop(56., 112., popover(500.).gap(px(7.)).child(b("Wish lists isn't defined yet", 13.5, k.text)).child(t("Checkout is defined, so what goes into it has to be.", 13., k.faint))
            .child(col().child(choice("1", "Put it beside Checkout", "", true)).child(choice("2", "Define it now, then it goes in", "", false)).child(choice("3", "Mark Checkout incomplete too", "", false))))));
    let d = small("You define a parent with incomplete ones in it", div().child(list(vec![li(0, Vague, "Customer accounts", "").kids().on(), li(1, Open, "Sign in with e-mail", "Defined"), li(1, Vague, "Wish lists", "")], 32.))
        .child(pop(56., 112., popover(500.).gap(px(7.)).child(b("Wish lists is still incomplete", 13.5, k.text)).child(t("Once Customer accounts is defined, all in it has to be.", 13., k.faint))
            .child(col().child(choice("1", "Define Wish lists first", "", true)).child(choice("2", "Move Wish lists out, beside it", "", false)).child(choice("3", "Leave it incomplete", "", false))))));
    page("3", "Incomplete or defined", "An incomplete spec can only sit under another one. cheaphand checks this itself on every add, move and mark, and always offers a way on.",
        col().gap(px(12.)).child(div().flex().gap(px(20.)).child(a).child(b2)).child(div().flex().gap(px(20.)).child(c).child(d)))
}
fn p4() -> Div {
    let k = l();
    let live = |s: &str| t(s, 12.5, k.faint);
    let v = vec![
        li(0, Vague, "Open the shop", "2 of 8 done").kids(),
        li(1, Open, "Checkout", "2 of 5 done").kids(),
        li(2, Done, "Pay by card", "Done"), li(2, Done, "Work out the shipping", "Done"),
        li(2, Working, "Coupon codes", "Working").more(live("Step 3 of 4: Say so when a code ran out")).more(btn("Stop").py(px(2.)).text_size(px(12.))),
        li(2, Needs, "Refunds", "Needs you").more(live("How long can someone send things back?")),
        li(2, Working, "Receipts by e-mail", "Working").more(live("Step 1 of 3: Read how mails are sent")).more(btn("Stop").py(px(2.)).text_size(px(12.))),
        li(1, Vague, "Customer accounts", "").kids(),
        li(2, Open, "Sign in with e-mail", "").more(pill("Next")),
        li(2, Vague, "Wish lists", "Skipped, not defined yet"),
        li(1, Blocked, "Product photos", "Skipped, waits for the photographer"),
        li(1, Dropped, "Loyalty points", "Dropped"),
        li(0, Vague, "Sell in other countries", "1 suggestion"),
    ];
    let n = |s: &str, on: bool| t(s, 13., if on { k.on_accent } else { k.text }).px(px(10.)).py(px(4.)).rounded(px(6.)).when(on, |d| d.bg(k.picked));
    page("4", "While it runs", "Nothing runs until you press Run. One agent takes one item, and a line that waits for you is skipped. Pause stops all of them after the step they are at.",
        win(W, H).child(bar("Todo", "Your plan. Agents work through what is defined.", vec![]))
            .child(div().flex().flex_1().min_h_0().child(side(true, "1", chats()))
                .child(col().flex_1().relative()
                    .child(r().gap(px(12.)).px(px(24.)).h(px(48.)).border_b_1().border_color(k.line)
                        .child(btn("Pause all")).child(r().gap(px(7.)).child(div().size(px(8.)).rounded_full().bg(k.accent)).child(t("2 working", 13., k.accent)))
                        .child(t("1 needs you", 13., k.warn)).child(sp())
                        .child(r().gap(px(6.)).px(px(10.)).py(px(5.)).rounded(px(7.)).bg(k.field).child(t("Up to 2 at once", 13., k.text)).child(ic("chevron-down", 12., k.faint)))
                        .child(r().gap(px(5.)).child(ic("plus", 13., k.accent)).child(link("Add"))))
                    .child(col().flex_1().px(px(24.)).py(px(14.)).child(list(v, 34.)))
                    .child(popover(400.).absolute().right(px(24.)).bottom(px(24.)).child(b("How many at once", 13.5, k.text)).child(r().gap(px(6.)).child(n("1", false)).child(n("2", true)).child(n("3", false)).child(n("4", false)).child(n("5", false)))
                        .child(t("With more than one, each works in its own copy of the repository, on its own branch.", 12.5, k.faint).line_height(px(18.)))
                        .child(div().h(px(1.)).bg(k.line)).child(t("What runs without asking is set as in any session: Asks first.", 12.5, k.faint).line_height(px(18.)))))))
}
fn p5() -> Div {
    let k = l();
    let kid = |on: bool, a: &str, w: &str| r().items_start().gap(px(10.)).px(px(12.)).py(px(9.)).border_b_1().border_color(k.line).child(check(on).mt(px(2.)))
        .child(col().flex_1().gap(px(2.)).child(t(a, 14., if on { k.text } else { k.faint })).child(t(w, 12.5, k.faint))).child(ic("pen", 14., k.faint));
    page("5", "An item that is too big", "An agent can't add items. It shows you one list, and nothing is in the tree until you say so. If you trust it with a branch, let it split there, up to a number you set.",
        win(W, H).child(bar("Order history", "Todo  ›  Open the shop  ›  Customer accounts", vec![r().gap(px(7.)).child(mark(Needs, false)).child(t("Needs you", 13., k.warn)).into_any_element()]))
            .child(div().flex().flex_1().min_h_0().child(side(true, "2", chats()))
                .child(col().flex_1().items_center().py(px(22.)).child(col().w(px(720.)).flex_1().gap(px(16.))
                    .child(says("A customer sees all orders, looks one up, and can order the same again."))
                    .child(card().border_color(k.warn).child(col().p(px(14.)).gap(px(3.)).child(b("This is too big for one go. Split it into these?", 14.5, k.warn)).child(t("They'd go under Order history, in this order, and all are defined.", 13., k.faint)))
                        .child(div().h(px(1.)).bg(k.line))
                        .child(kid(true, "List all orders", "Done when: newest first, 20 to a page"))
                        .child(kid(true, "Open one order", "Done when: shows what was bought, the total and where it is"))
                        .child(kid(true, "Order the same again", "Done when: fills the cart, and says what isn't sold any more"))
                        .child(kid(false, "Send the list as a file", "Done when: downloads all orders of a year"))
                        .child(r().p(px(12.)).gap(px(10.)).child(go("Add these 3")).child(btn("Do it as one item")).child(sp()).child(t("or write what to change", 13., k.faint))))
                    .child(sp())
                    .child(card().p(px(14.)).gap(px(10.)).child(r().child(col().gap(px(2.)).child(t("Let agents split in Order history without asking", 14., k.text)).child(t("Off everywhere unless you turn it on for a branch.", 12.5, k.faint))).child(sp())
                        .child(r().w(px(36.)).h(px(20.)).rounded_full().bg(k.field).px(px(2.)).child(div().size(px(16.)).rounded_full().bg(k.ground).shadow_sm())))
                        .child(r().gap(px(8.)).child(t("At most", 13., k.faint)).child(pill("5").text_size(px(13.))).child(t("more items in this branch. After that they ask again.", 13., k.faint))))))))
}
fn p6() -> Div {
    let k = l();
    let top = |a: &str, p: &str| r().gap(px(9.)).child(mark(Needs, false)).child(b(a, 15., k.text)).child(t(p, 12.5, k.faint)).child(sp()).child(link("Open the chat"));
    let ok = |s: &str| r().gap(px(8.)).child(ic("check", 13., k.good)).child(t(s, 13.5, k.text));
    page("6", "What needs you", "All that waits for you, in one place. An agent can say that it's finished, but only you make it done. The other items go on meanwhile.",
        win(W, H).child(bar("Needs you", "Todo", vec![btn("Show the whole tree").into_any_element()]))
            .child(div().flex().flex_1().min_h_0().child(side(true, "2", chats()))
                .child(col().flex_1().items_center().py(px(24.)).child(col().w(px(760.)).gap(px(20.))
                    .child(card().border_color(k.warn).p(px(16.)).gap(px(11.)).child(top("Refunds", "Checkout"))
                        .child(says("How long can someone send things back? The terms say 14 days, the help page says 30."))
                        .child(col().child(choice("1", "14 days", "", true)).child(choice("2", "30 days", "", false)).child(choice("3", "Something else, I'll write it", "", false))))
                    .child(card().border_color(k.warn).p(px(16.)).gap(px(11.)).child(top("Coupon codes", "Checkout"))
                        .child(says("I think this is done. A code comes off once, and one that ran out says so."))
                        .child(col().gap(px(6.)).child(ok("A code comes off once, before shipping")).child(ok("A code that ran out says so")).child(ok("The tests cover both: 14 pass")))
                        .child(card().px(px(12.)).py(px(8.)).child(r().gap(px(8.)).child(ic("diff", 14., k.accent)).child(t("4 files changed", 13.5, k.text)).child(t("+61", 12.5, k.good)).child(t("−9", 12.5, k.bad)).child(m("coupon-codes", 12.5, k.faint)).child(sp()).child(link("Review it"))))
                        .child(r().gap(px(10.)).child(go("Yes, it's done")).child(btn("Not yet")).child(t("Not yet asks what's missing, and the same agent goes on.", 12.5, k.faint))))))))
}
fn p7() -> Div {
    let k = l();
    let half = |title: &str, h: f32, inner: Div| col().gap(px(8.)).child(b(title, 14., k.quiet)).child(win(610., h).child(inner));
    let menu = |x: Vec<(&str, bool)>| card().shadow_lg().p(px(5.)).w(px(236.)).children(x.into_iter().map(|(s, on)| t(s, 13.5, if on { k.on_accent } else { k.text }).px(px(10.)).py(px(6.)).rounded(px(6.)).when(on, |d| d.bg(k.picked))));
    let top = |a: &str, u: &str| r().h(px(50.)).flex_none().px(px(18.)).bg(k.bar).border_b_1().border_color(k.line).child(col().child(b(a, 14., k.text)).child(t(u, 12., k.faint))).child(sp()).child(ic("panel-right", 16., k.quiet));
    let a = half("From a chat to an item", 724., col().size_full().child(top("Faster search", "~/shop"))
        .child(col().flex_1().relative().p(px(20.)).gap(px(14.))
            .child(user("Search takes two seconds. Can it be faster?"))
            .child(says("Yes. It reads every product each time. An index would answer in a few milliseconds."))
            .child(user("Good, but not today."))
            .child(sp())
            .child(menu(vec![("Rename", false), ("Fork", false), ("Make it a todo", true), ("Archive", false)]).absolute().right(px(18.)).top(px(8.)))
            .child(card().shadow_lg().p(px(16.)).gap(px(11.)).child(b("Make it a todo", 14.5, k.text))
                .child(r().gap(px(10.)).child(t("Under", 13., k.faint)).child(r().gap(px(6.)).px(px(10.)).py(px(4.)).rounded(px(7.)).border_1().border_color(k.line).child(t("Open the shop", 13., k.text)).child(ic("chevron-down", 12., k.faint)))
                    .child(sp()).child(pill("Defined").bg(k.accent.opacity(0.12)).text_color(k.accent).text_size(px(12.5)).py(px(3.))).child(t("Incomplete spec", 12.5, k.faint)))
                .child(head("Done when")).child(says("• Search answers in under 50 ms with all products."))
                .child(t("Taken from the pinned intent of this chat. Change it if it's off.", 12.5, k.faint))
                .child(r().gap(px(10.)).child(go("Add")).child(btn("Cancel"))))
            .child(composer("Ask for something, or / for commands"))));
    let bb = half("And from an item to its chat", 440., col().size_full().child(top("Todo", "Your plan. Agents work through what is defined."))
        .child(col().flex_1().relative().p(px(14.)).gap(px(4.))
            .child(list(vec![li(0, Vague, "Open the shop", "2 of 9 done").kids(), li(1, Open, "Checkout", "2 of 5 done"), li(1, Open, "Faster search", "").on(), li(1, Vague, "Customer accounts", ""), li(1, Blocked, "Product photos", "Blocked")], 33.))
            .child(menu(vec![("Open the chat", true), ("Run only this one", false), ("Waits for…", false), ("Show it in sessions", false), ("Take it out of the todo tree", false), ("Drop it", false)]).absolute().left(px(230.)).top(px(112.)))
            ));
    let note = |a: &str, w: &str| col().gap(px(3.)).child(b(a, 14., k.text)).child(t(w, 13.5, k.quiet).line_height(px(19.)));
    let bb = col().gap(px(16.)).child(bb).child(col().w(px(610.)).px(px(4.)).gap(px(14.))
        .child(note("An item and its chat are one", "The chat is an ordinary session, with the same panel, review and sub-agents."))
        .child(note("The sessions at the left stay as they are", "An item's chat is listed there only if you ask for it. The filter finds it either way."))
        .child(note("Off until you use it", "Never made a todo? Then there is no Todo line, and no agent is told of any.")));
    page("7", "Between chats and the tree", "Both ways of working stay open. A chat becomes an item with a click and keeps all it said, and an item is steered in its chat.",
        div().flex().gap(px(20.)).child(a).child(bb))
}
fn p8() -> Div {
    let k = l();
    let ln = |parts: Vec<(&str, Hsla)>| r().h(px(23.)).children(parts.into_iter().map(|(s, c)| m(s, 14., c).whitespace_nowrap().flex_none()));
    let row = |on: bool, a: &str, g: &str, gc: Hsla, s: &str, e: &str, ec: Hsla| {
        let w = k.on_accent;
        r().h(px(24.)).px(px(8.)).rounded(px(4.)).when(on, |d| d.bg(k.picked)).child(m(a, 14., k.faint).whitespace_nowrap()).child(m(g, 14., if on { w } else { gc }).w(px(22.))).child(m(s, 14., if on { w } else if gc == k.good || gc == k.line { k.faint } else { k.text })).child(sp()).child(m(e, 13., if on { w } else { ec }))
    };
    let i = "   ";
    let key = |a: &str, b: &str| r().gap(px(6.)).child(m(a, 13., k.accent)).child(m(b, 13., k.faint));
    page("8", "In the terminal", "/todo opens the same tree with the same words. Outside of it, one short line at the bottom tells you when something needs you.",
        win(W, H).child(r().h(px(32.)).bg(k.bar).border_b_1().border_color(k.line).px(px(12.)).gap(px(7.)).children([0xff5f57, 0xfebc2e, 0x28c840].map(|c| div().size(px(11.)).rounded_full().bg(rgb(c)))).child(sp()).child(t("cheaphand", 12.5, k.faint)).child(sp()))
            .child(col().flex_1().px(px(22.)).py(px(16.))
                .child(r().child(m("Todo", 14., k.text).font_weight(FontWeight::BOLD)).child(m("   2 working, 1 needs you, up to 2 at once", 13., k.faint)))
                .child(div().h(px(10.)))
                .child(row(false, "", "▾", k.faint, "Open the shop", "incomplete spec, 2 of 8 done", k.violet))
                .child(row(false, i, "▾", k.faint, "Checkout", "2 of 5 done", k.faint))
                .child(row(false, "      ", "✓", k.good, "Pay by card", "done", k.good))
                .child(row(false, "      ", "✓", k.good, "Work out the shipping", "done", k.good))
                .child(row(false, "      ", "●", k.accent, "Coupon codes", "working, step 3 of 4", k.accent))
                .child(row(true, "      ", "?", k.warn, "Refunds", "needs you", k.warn))
                .child(row(false, "      ", "●", k.accent, "Receipts by e-mail", "working, step 1 of 3", k.accent))
                .child(row(false, i, "▾", k.faint, "Customer accounts", "incomplete spec", k.violet))
                .child(row(false, "      ", "○", k.faint, "Sign in with e-mail", "next", k.quiet))
                .child(row(false, "      ", "◌", k.violet, "Wish lists", "incomplete spec", k.violet))
                .child(row(false, i, "–", k.faint, "Product photos", "waits for the photographer", k.faint))
                .child(row(false, i, "×", k.faint, "Loyalty points", "dropped", k.faint))
                .child(row(false, "", "◌", k.violet, "Sell in other countries", "incomplete spec, 1 suggestion", k.violet))
                .child(sp())
                .child(col().rounded(px(6.)).border_1().border_color(k.warn).p(px(12.)).gap(px(2.))
                    .child(ln(vec![("Refunds asks: ", k.warn), ("how long can someone send things back?", k.text)]))
                    .child(ln(vec![("The terms say 14 days, the help page says 30.", k.faint)]))
                    .child(ln(vec![("1", k.accent), (" 14 days   ", k.text), ("2", k.accent), (" 30 days   ", k.text), ("3", k.accent), (" write something else", k.text)])))
                .child(div().h(px(12.)))
                .child(r().gap(px(22.)).child(key("enter", "chat")).child(key("space", "its words")).child(key("a", "add")).child(key("d", "define")).child(key("r", "run")).child(key("p", "pause all")).child(key("s", "stop this one")).child(key("esc", "back")))))
}

struct Pic(fn() -> Div);
impl Render for Pic { fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { (self.0)() } }

#[::core::prelude::v1::test]
fn todo_drawings() {
    let mut cx = HeadlessAppContext::with_platform(Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts("Inter")), Arc::new(Assets), || gpui::platform::current_headless_renderer());
    cx.update(|cx| { cx.text_system().add_fonts(fonts()).unwrap(); });
    let only = std::env::var("ONLY").unwrap_or_default();
    for (n, f) in [p1 as fn() -> Div, p2, p3, p4, p5, p6, p7, p8].into_iter().enumerate() {
        let n = (n + 1).to_string();
        if !only.is_empty() && !only.contains(&n) { continue; }
        let w = cx.open_window(size(px(1280.), px(872.)), |_, cx| cx.new(|_| Pic(f))).unwrap();
        cx.simulate_window_scale_factor_change(w.into(), 1.25);
        cx.run_until_parked();
        cx.update_window(w.into(), |_, window, cx| { window.draw(cx).clear(cx); }).unwrap();
        cx.run_until_parked();
        cx.capture_screenshot(w.into()).unwrap().save(format!("/tmp/todo/pics/todo-{n}.png")).unwrap();
    }
}
