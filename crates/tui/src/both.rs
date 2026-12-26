//! The session, and the chat beside it while one is open: next to each other where the window is wide
//! enough, and else one of them at a time.

use cheaphand_protocol::{Event, Happened, IntentState, TodoChange, TodoItem, TodoTree};
use cheaphand_text::plural;
use cheaphand_view::pair::Pairing;
use cheaphand_view::todo::{TodoWish, facts_of};
use cheaphand_view::{Ask, Body, Chat, Effect, Intent, Side, Wanted};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};
use ratatui_core::buffer::{Buffer, Cell};
use ratatui_core::layout::{Position, Rect};
use serde_json::{Value, json};

use crate::keys::Act;
use crate::line::{FAINT, Ink, Line, Look, QUIET, TEXT, fit};
use crate::pair::Beside;
use crate::screen::Screen;
use crate::theme::Theme;
use crate::todo::{List, Went};

/// How wide a window has to be for two chats.
const WIDE: u16 = 110;

/// Whose something is: the session's, or that of the chat beside it.
pub(crate) type Who = Option<Side>;

struct Pane {
    side: Side,
    screen: Screen,
    /// The session it is beside.
    main: String,
}

pub(crate) struct Both {
    pub main: Screen,
    /// The one that is open, and the others that were.
    pane: Option<Pane>,
    kept: Vec<Pane>,
    /// The keys go to it.
    at_side: bool,
    /// Where it begins, when both were drawn last.
    split: u16,
    /// The session's window begins under the line with its intent.
    under: u16,
    /// What the agent writes, and whether that shows. A chat beside the session comes before it.
    pair: Beside,
    paired: bool,
    /// The todo tree, which is over all of this while it is open.
    pub todo: List,
    /// How wide the window was when it was drawn last.
    width: u16,
}

impl Both {
    pub fn new(main: Screen) -> Self {
        Self {
            main,
            pane: None,
            kept: Vec::new(),
            at_side: false,
            split: 0,
            under: 0,
            pair: Beside::default(),
            paired: false,
            todo: List::default(),
            width: 0,
        }
    }

    fn panes(&mut self) -> impl Iterator<Item = &mut Pane> {
        self.pane.iter_mut().chain(&mut self.kept)
    }

    /// Where the keys go.
    pub fn front(&mut self) -> &mut Screen {
        match &mut self.pane {
            Some(p) if self.at_side => &mut p.screen,
            _ => &mut self.main,
        }
    }

    pub fn is_moving(&self) -> bool {
        self.pane
            .as_ref()
            .is_some_and(|p| p.screen.chat.busy || p.screen.chat.compacting)
    }

    pub fn set_now(&mut self, now: u64) {
        self.main.chat.now = now;
        self.panes().for_each(|p| p.screen.chat.now = now);
    }

    pub fn recolor(&mut self, theme: &Theme) {
        self.main.theme = *theme;
        self.panes().for_each(|p| p.screen.theme = *theme);
    }

    pub fn happened(&mut self, session: &str, h: Happened) {
        match &h.event {
            Event::Todo => return self.todo.todos.read(),
            Event::Proposed { parent, items } => self.todo.offered(session, *parent, items),
            _ => {}
        }
        if self.pair.pair.session == session {
            self.pair.pair.happened(&h, &self.main.chat.cwd);
        }
        if matches!(h.event, Event::Writing { .. } | Event::Wrote { .. }) {
            return;
        }
        for p in self.panes() {
            p.screen.chat.happened(session, h.clone());
        }
        if session == self.main.chat.session {
            self.tell_intent(&h.event);
        }
        self.main.chat.happened(session, h);
        self.mind();
    }

    /// What becomes of the session's intent shows over there, so the chat about it says it too.
    fn tell_intent(&mut self, e: &Event) {
        let had = &self.main.chat.intent;
        let text = match e {
            Event::Intent { text, state, .. } if (*state, text) != (had.state, &had.text) => {
                match state {
                    IntentState::Pinned => "Pinned. The session goes by it from now on.",
                    IntentState::Held => "It isn't pinned any more.",
                    IntentState::Cleared | IntentState::None => "The session has no intent now.",
                }
            }
            // It couldn't be done.
            Event::Note { text } if self.at_side && text.contains("intent") => text,
            _ => return,
        };
        if let Some(p) = self.pane.as_mut().filter(|p| p.side == Side::Intent) {
            p.screen.chat.note(text);
        }
    }

    pub fn answered(&mut self, who: Who, ask: Ask, answer: Result<Value, String>) {
        if let Ask::PairFile { path, .. } = ask {
            return self.pair.pair.act(Pairing::Read { path, answer });
        }
        if let Ask::Todo { name, .. } = ask {
            return self.todo_answered(name, answer);
        }
        match who {
            None => self.main.chat.answered(ask, answer),
            Some(s) => {
                let sets = matches!(ask, Ask::Set { .. });
                let mut now = None;
                if let Some(p) = self.panes().find(|p| p.side == s) {
                    p.screen.chat.answered(ask, answer);
                    now = Some(p.screen.chat.settings.clone());
                }
                // The session goes by the same settings.
                if let Some(now) = now.filter(|_| sets) {
                    self.main.chat.settings = now;
                }
            }
        }
        self.mind();
    }

    /// The connection is another one.
    pub fn renew(&mut self) {
        let talks = self.main.chat.has_talk();
        self.pair.pair.session.clear();
        self.todo.todos.known = false;
        self.todo.todos.asks.clear();
        self.main.chat.lost();
        self.main.chat.reconnect();
        for p in self.panes().filter(|p| talks || p.screen.chat.has_talk()) {
            p.screen.chat.lost();
            p.screen.chat.reconnect();
        }
    }

    /// Chats beside a session that isn't in view any more go with it.
    fn mind(&mut self) {
        let now = &self.main.chat.session;
        if now.is_empty() {
            return;
        }
        self.kept.retain(|p| p.main == *now);
        if self.pane.as_ref().is_some_and(|p| p.main != *now) {
            self.pane = None;
            self.at_side = false;
        }
    }

    /// What is left to do for the program around this, and who wants it.
    pub fn effects(&mut self) -> Vec<(Who, Effect)> {
        let mut out = Vec::new();
        let mut more = false;
        for e in self.main.effects() {
            match e {
                Effect::Beside(w) => self.open(&w),
                Effect::Pull(url) => {
                    self.main.chat.open_pull(&url);
                    more = true;
                }
                Effect::Review(id) => {
                    self.main.chat.read_review(id);
                    more = true;
                }
                Effect::PullChanges => {
                    self.main.chat.read_pull();
                    more = true;
                }
                Effect::Pair => self.turn_pair(),
                Effect::Todo(w) => self.with_todo(w),
                e => out.push((None, e)),
            }
        }
        if more {
            out.extend(self.main.effects().into_iter().map(|e| (None, e)));
        }
        self.mind_pair(&mut out);
        let mut wishes = Vec::new();
        for p in self.panes() {
            let side = p.side;
            let mut own = p.screen.effects();
            wishes.extend(own.extract_if(.., |e| matches!(e, Effect::Todo(_))));
            let own = own.into_iter();
            // It ends nothing, and what is said there is no news for the desktop.
            let own = own.filter(|e| matches!(e, Effect::Ask(_) | Effect::Copy(_)));
            out.extend(own.map(|e| (Some(side), e)));
        }
        for w in wishes {
            if let Effect::Todo(w) = w {
                self.with_todo(w);
            }
        }
        let asks = std::mem::take(&mut self.todo.todos.asks);
        out.extend(asks.into_iter().map(|a| (None, Effect::Ask(a))));
        out
    }

    /// Whoever has a list hears of what is on it from the beginning, and nobody else sees any of
    /// this.
    pub fn reads_todo(&mut self) {
        let env = self.main.chat.env().clone();
        self.todo.todos.env = env;
        self.todo.todos.read();
    }

    fn with_todo(&mut self, w: TodoWish) {
        let t = &mut self.todo.todos;
        match w {
            TodoWish::Show => self.show_todo(),
            TodoWish::Add(title) => {
                t.at = 0;
                t.add(&title, "", false);
                self.front()
                    .chat
                    .flash("It is on the list. /todo shows it.");
            }
            TodoWish::This(session) => {
                t.change(&TodoChange::Adopt {
                    session,
                    parent: 0,
                    mark: None,
                });
                self.show_todo();
            }
            TodoWish::Propose(session) => {
                let params = json!({"session": session});
                let name = "propose";
                t.asks.push(Ask::Todo { name, params });
            }
        }
    }

    fn show_todo(&mut self) {
        self.todo.open = true;
        if !self.todo.todos.known {
            self.reads_todo();
        }
    }

    fn todo_answered(&mut self, name: &str, answer: Result<Value, String>) {
        let wrong = answer.as_ref().err().cloned();
        if name != "propose" {
            self.todo.todos.answered(answer);
        }
        // A server that has no list is no news to those who don't want one.
        if let Some(why) = wrong.filter(|_| !self.todo.open && name != "read") {
            self.front().chat.error(why);
        }
    }

    fn turn_pair(&mut self) {
        self.pair.pair.act(Pairing::Toggle);
        if self.pair.pair.open && self.width < WIDE {
            let text = format!("It shows once the window is {WIDE} columns wide.");
            self.main.chat.flash(text);
        }
    }

    /// Asks for the agent's writing in the session in view, or no more, and for files to show.
    fn mind_pair(&mut self, out: &mut Vec<(Who, Effect)>) {
        let c = &self.main.chat;
        let p = &mut self.pair.pair;
        p.mind_setting(c.setting("pair"));
        let want = if p.open && !c.ended {
            c.session.clone()
        } else {
            String::new()
        };
        if p.session != want {
            let was = std::mem::take(&mut p.session);
            if p.open {
                p.turn_to(&want);
            }
            for (session, on) in [(was, false), (want, true)] {
                if !session.is_empty() {
                    out.push((None, Effect::Ask(Ask::Pair { session, on })));
                }
            }
        }
        for path in std::mem::take(&mut p.wants) {
            let cwd = c.cwd.clone();
            out.push((None, Effect::Ask(Ask::PairFile { cwd, path })));
        }
    }

    fn open(&mut self, w: &Wanted) {
        let c = &mut self.main.chat;
        if c.session.is_empty() || c.ended {
            c.flash("The session isn't open yet. Try again in a moment.");
            let line = format!("/{} {}", w.side.name(), w.text);
            return self.main.fill(line.trim());
        }
        self.close();
        let kept = self.kept.iter().position(|p| p.side == w.side);
        let mut p = kept.map_or_else(
            || Pane {
                side: w.side,
                screen: Screen::new(self.main.chat.beside(w.side, w.anew), self.main.theme),
                main: self.main.chat.session.clone(),
            },
            |at| self.kept.remove(at),
        );
        let c = &mut p.screen.chat;
        if w.anew && c.has_talk() {
            c.command("new");
        }
        if !w.text.is_empty() {
            let had = p.screen.editor.text().to_owned();
            c.fill(&w.text);
            c.submit(false);
            c.typed(&had, had.len());
        }
        self.pane = Some(p);
        self.at_side = true;
    }

    /// Puts the chat away, to go on with it later.
    fn close(&mut self) {
        self.kept.extend(self.pane.take());
        self.at_side = false;
    }

    pub fn key(&mut self, k: KeyEvent) -> Act {
        if self.todo.open {
            let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
            match k.code {
                KeyCode::Char('l') if ctrl => return Act::Repaint,
                KeyCode::Char('z') if ctrl => return Act::Suspend,
                _ => {}
            }
            if let Went::Chat(id) = self.todo.key(k) {
                self.todo.open = false;
                self.close();
                self.main.chat.open_item(id);
            }
            return Act::Nothing;
        }
        if let Some(p) = self.pane.as_ref().filter(|_| self.at_side) {
            let s = &p.screen;
            let idle = !s.chat.busy && s.chat.menu.is_none() && s.chat.questions.is_empty();
            if k.code == KeyCode::Esc && idle && s.editor.is_empty() && s.cursor.is_none() {
                self.close();
                return Act::Nothing;
            }
        }
        match self.front().key(k) {
            Act::Other => {
                if self.pane.is_none() {
                    let side = self.kept.last().map_or(Side::Chat, |p| p.side);
                    self.open(&Wanted {
                        side,
                        anew: false,
                        text: String::new(),
                    });
                } else {
                    self.at_side = !self.at_side;
                }
                Act::Nothing
            }
            Act::Pair => {
                self.turn_pair();
                Act::Nothing
            }
            Act::Follow => {
                self.pair.pair.act(Pairing::Follow(true));
                Act::Nothing
            }
            Act::Over => {
                self.send_over();
                Act::Nothing
            }
            Act::Todo => {
                self.show_todo();
                Act::Nothing
            }
            act => act,
        }
    }

    /// Puts the last answer of the chat into the session's message, where its owner sees it before
    /// it goes.
    fn send_over(&mut self) {
        let Some(p) = &self.pane else { return };
        let said = p.screen.chat.entries.iter().rev();
        let said = said.filter_map(|e| match &e.body {
            Body::Answer(t) => Some(t.trim()),
            _ => None,
        });
        let Some(text) = { said }.next().map(str::to_owned) else {
            return self.front().chat.flash("Nothing was answered here yet.");
        };
        let had = self.main.chat.message().trim_end().to_owned();
        let sep = if had.is_empty() { "" } else { "\n\n" };
        self.main.fill(&format!("{had}{sep}{text}"));
        self.at_side = false;
    }

    pub fn paste(&mut self, text: &str) {
        if self.todo.open {
            self.todo.paste(text);
        } else {
            self.front().paste(text);
        }
    }

    pub fn mouse(&mut self, mut m: MouseEvent) {
        if self.todo.open {
            return self.todo.mouse(m);
        }
        if self.paired && m.column >= self.split {
            m.column -= self.split;
            return self.pair.mouse(m);
        }
        if self.pane.is_some() && self.split > 0 {
            self.at_side = m.column >= self.split;
        }
        if self.at_side && self.pane.is_some() {
            m.column = m.column.saturating_sub(self.split);
            m.row = m.row.saturating_sub(1);
        } else {
            m.row = m.row.saturating_sub(self.under);
        }
        self.front().mouse(m);
    }

    pub fn draw(&mut self, buf: &mut Buffer) -> Option<Position> {
        if self.todo.open {
            return self.todo.draw(buf, &self.main.theme);
        }
        let mut area = buf.area;
        if let Some(l) = self.todo_line(area.width as usize)
            && area.height > 8
        {
            area.height -= 1;
            let at = Rect::new(area.x, area.bottom(), area.width, 1);
            put(buf, at, &l, &self.main.theme);
        }
        let wide = area.width >= WIDE;
        self.split = 0;
        self.width = area.width;
        self.paired = wide && self.pane.is_none() && self.pair.pair.open;
        if self.pane.is_none() && !self.paired {
            return self.draw_main(buf, area);
        }
        if !wide {
            return if self.at_side {
                self.draw_side(buf, area)
            } else {
                self.draw_main(buf, area)
            };
        }
        let left = area.width / 2;
        let main = Rect::new(area.x, area.y, left - 1, area.height);
        let side = Rect::new(area.x + left, area.y, area.width - left, area.height);
        self.split = left;
        let a = self.draw_main(buf, main);
        let b = if self.paired {
            self.pair.draw(buf, side, &self.main.theme);
            None
        } else {
            self.draw_side(buf, side)
        };
        let style = self.main.theme.style(FAINT);
        for y in area.top()..area.bottom() {
            buf.set_stringn(area.x + left - 1, y, "│", 1, style);
        }
        if self.at_side { b } else { a }
    }

    /// What the todo tree has to say to somebody who looks at something else, in a line.
    fn todo_line(&self, width: usize) -> Option<Line> {
        let mut shown = vec![&self.main.chat.session];
        shown.extend(self.pane.iter().map(|p| &p.screen.chat.session));
        let n = shown.iter().map(|s| self.todo.offers(s)).sum::<usize>();
        let t = &self.todo.todos;
        // The one whose chat is in view shows it there.
        let here = t.tree.need_you().all(|i| shown.contains(&&i.session));
        let (text, look) = if n > 0 {
            (
                format!("{} proposed for the list", plural(n, "item")),
                Ink::Accent,
            )
        } else {
            (t.news().filter(|_| !here)?, Ink::Warn)
        };
        let end = "  Ctrl-X T";
        let mut l = Line::of(" Todo  ", FAINT);
        let room = width.saturating_sub(l.width() + end.len() + 1);
        l.add(fit(&cheaphand_view::clean(&text), room), Look::of(look));
        l.add(end, FAINT);
        Some(l)
    }

    fn draw_main(&mut self, buf: &mut Buffer, mut area: Rect) -> Option<Position> {
        self.under = 0;
        let (c, width) = (&self.main.chat, area.width as usize);
        let item = self.todo.todos.tree.items.iter();
        let item = { item }.find(|i| !c.session.is_empty() && i.session == c.session);
        let item = item.map(|i| item_line(&self.todo.todos.tree, i, width));
        let lines = [item, pull_line(c, width), intent_line(c, width)];
        for l in lines.into_iter().flatten() {
            if area.height <= 8 {
                break;
            }
            put(buf, area, &l, &self.main.theme);
            self.under += 1;
            area.y += 1;
            area.height -= 1;
        }
        within(&mut self.main, buf, area)
    }

    fn draw_side(&mut self, buf: &mut Buffer, mut area: Rect) -> Option<Position> {
        let p = self.pane.as_mut()?;
        let (name, about) = match p.side {
            Side::Chat => ("Side chat", "The session doesn't see it"),
            Side::Intent => ("Intent", "/intent pin holds the session to it"),
        };
        let mut l = Line::of(format!(" {name}"), Look::of(Ink::Accent).bold());
        let earlier = match p.screen.chat.earlier().count() {
            0 => String::new(),
            n => format!("  {n} earlier, /resume"),
        };
        let room = (area.width as usize).saturating_sub(name.len() + 24 + earlier.len());
        l.add(format!("  {}", fit(about, room)), QUIET);
        l.add(earlier, QUIET);
        l.add("  Ctrl-X O, Esc", FAINT);
        put(buf, area, &l, &p.screen.theme);
        area.y += 1;
        area.height -= 1;
        within(&mut p.screen, buf, area)
    }
}

/// The line that says which item of the todo tree the session is the chat of.
fn item_line(t: &TodoTree, i: &TodoItem, width: usize) -> Line {
    let mut l = Line::of(" Todo  ", Look::of(Ink::Accent));
    let end = format!("  {}  Ctrl-X T", facts_of(t, i).0);
    let room = width.saturating_sub(l.width() + end.len() + 1);
    l.add(fit(&cheaphand_view::clean(&i.title), room), TEXT);
    l.add(end, FAINT);
    l
}

/// The line that says which pull request the session is about.
fn pull_line(c: &Chat, width: usize) -> Option<Line> {
    let p = c.pull.as_ref()?;
    let mut l = Line::of(format!(" {}  ", p.name), Look::of(Ink::Accent));
    let mut end = Line::default();
    if !matches!(p.state.as_str(), "" | "Open") {
        end.add(format!("  {}", p.state), QUIET);
    }
    let news = p.news();
    if !news.is_empty() {
        end.add(format!("  {news}"), Look::of(Ink::Warn));
        end.add("  /pr update", FAINT);
    }
    let room = width.saturating_sub(l.width() + end.width() + 1);
    l.add(fit(&p.title, room), TEXT);
    l.spans.append(&mut end.spans);
    Some(l)
}

/// The line that says what holds for the session.
fn intent_line(c: &Chat, width: usize) -> Option<Line> {
    let i = &c.intent;
    let (word, text) = match i.state {
        IntentState::Pinned => ("Intent", i.text.as_str()),
        IntentState::Held => ("Intent, not pinned", i.text.as_str()),
        _ if !i.draft.is_empty() => ("Intent, not pinned yet", i.draft.as_str()),
        IntentState::Cleared => {
            let mut l = Line::of(" The intent no longer holds.", FAINT);
            l.add("  /intent undo", QUIET);
            return Some(l);
        }
        IntentState::None => return None,
    };
    let pinned = i.state == IntentState::Pinned;
    let look = if pinned { Look::of(Ink::Accent) } else { FAINT };
    let mut l = Line::of(format!(" {word}  "), look);
    let tokens = format!("  {} tokens", Intent::tokens_of(text));
    let room = width.saturating_sub(l.width() + tokens.len() + 1);
    l.add(fit(&Intent::line_of(text), room), TEXT);
    l.add(tokens, FAINT);
    Some(l)
}

fn put(buf: &mut Buffer, area: Rect, l: &Line, theme: &Theme) {
    let mut x = area.x;
    for s in &l.spans {
        let left = area.right().saturating_sub(x) as usize;
        (x, _) = buf.set_stringn(x, area.y, &s.text, left, theme.style(s.look));
    }
}

/// Draws a chat as if this part of the window were all of it.
fn within(s: &mut Screen, buf: &mut Buffer, area: Rect) -> Option<Position> {
    if area == buf.area {
        return s.draw(buf);
    }
    let own = Rect::new(0, 0, area.width, area.height);
    let mut part = Buffer::filled(own, Cell::default());
    let at = s.draw(&mut part)?;
    for y in 0..area.height {
        for x in 0..area.width {
            buf[(area.x + x, area.y + y)] = part[(x, y)].clone();
        }
    }
    Some(Position {
        x: area.x + at.x,
        y: area.y + at.y,
    })
}

#[cfg(test)]
mod tests {
    use cheaphand_protocol::{AgentMode, FileChange, OpenSession, Permissions};
    use crossterm::event::KeyModifiers;
    use serde_json::json;

    use super::*;

    fn press(b: &mut Both, code: KeyCode, m: KeyModifiers) {
        b.key(KeyEvent::new(code, m));
    }

    fn write(b: &mut Both, text: &str) {
        b.front().paste(text);
        press(b, KeyCode::Enter, KeyModifiers::NONE);
    }

    /// Answers what was asked: each session has the name of what it is for.
    fn serve(b: &mut Both) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        for (who, e) in b.effects() {
            let Effect::Ask(a) = e else { continue };
            let (method, params) = a.request();
            let answer = match method.as_str() {
                "session.open" => {
                    let side = params["side"].as_str().unwrap_or("main");
                    json!({"session": side})
                }
                "folder.info" => json!({"trusted": true}),
                "settings.get" => json!({"path": "", "settings": []}),
                _ => json!({}),
            };
            b.answered(who, a, Ok(answer));
            out.push((method, params));
        }
        for session in ["main", "side", "intent"] {
            let ready = Event::Ready {
                model: "m".into(),
                effort: String::new(),
                cwd: "/w".into(),
                resumed: false,
                mode: AgentMode::Chat,
                permissions: Permissions::Ask,
            };
            b.happened(session, ready.into());
        }
        out
    }

    fn window(b: &mut Both, width: u16) -> String {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, 14));
        b.draw(&mut buf);
        let cells = buf.content.chunks(width as usize);
        let row = |r: &[Cell]| r.iter().map(Cell::symbol).collect::<String>();
        cells.map(|r| row(r) + "\n").collect()
    }

    #[test]
    fn a_chat_stands_beside_the_session_or_in_its_place() {
        let mut c = Chat::new("/w", "/", OpenSession::default());
        c.open("");
        let mut b = Both::new(Screen::new(c, Theme::plain()));
        // Before the session is there nothing opens, and what was typed stays.
        write(&mut b, "/btw why?");
        assert!(b.effects().iter().all(|(who, _)| who.is_none()));
        assert_eq!(b.front().editor.text(), "/side why?");
        b.main.editor.set("");
        b.main.typed();
        let mut c = Chat::new("/w", "/", OpenSession::default());
        c.open("");
        let mut b = Both::new(Screen::new(c, Theme::plain()));
        serve(&mut b);
        write(&mut b, "/btw why?");
        let asks = serve(&mut b);
        let open = asks.iter().find(|a| a.0 == "session.open").unwrap();
        assert_eq!(
            (&open.1["beside"], &open.1["side"]),
            (&json!("main"), &json!("side"))
        );
        let asks = serve(&mut b);
        let said = asks.iter().find(|a| a.0 == "session.prompt").unwrap();
        assert_eq!(
            (said.0.as_str(), &said.1["session"]),
            ("session.prompt", &json!("side"))
        );
        let answer = |t: &str| Event::Answer { text: t.into() };
        b.happened("side", answer("Because.").into());
        b.happened("main", answer("At work.").into());
        let wide = window(&mut b, 120);
        assert!(
            wide.contains("Because.") && wide.contains("At work."),
            "{wide}"
        );
        let narrow = window(&mut b, 70);
        assert!(
            narrow.contains("Because.") && !narrow.contains("At work."),
            "{narrow}"
        );
        // What was said there goes over only as a message to be sent.
        press(&mut b, KeyCode::Char('x'), KeyModifiers::CONTROL);
        press(&mut b, KeyCode::Char('s'), KeyModifiers::NONE);
        assert_eq!(b.main.editor.text(), "Because.");
        assert!(window(&mut b, 70).contains("At work."));
        press(&mut b, KeyCode::Char('x'), KeyModifiers::CONTROL);
        press(&mut b, KeyCode::Char('o'), KeyModifiers::NONE);
        assert!(!window(&mut b, 70).contains("At work."));
        press(&mut b, KeyCode::Esc, KeyModifiers::NONE);
        assert!(!window(&mut b, 120).contains("Side chat"));

        let intent = Event::Intent {
            text: "What: bills".into(),
            state: IntentState::Pinned,
            draft: String::new(),
        };
        b.happened("main", intent.into());
        let first = window(&mut b, 70);
        assert!(first.starts_with(" Intent  bills  3 tokens"), "{first}");
        b.main.editor.set("");
        write(&mut b, "/intent bills");
        serve(&mut b);
        let intent = Event::Intent {
            text: "What: bills".into(),
            state: IntentState::Held,
            draft: String::new(),
        };
        b.happened("main", intent.into());
        let both = window(&mut b, 120);
        assert!(both.contains("It isn't pinned any more."), "{both}");
    }

    #[test]
    fn earlier_chats_show_once_there_are_any() {
        let mut c = Chat::new("/w", "/", OpenSession::default());
        c.open("");
        let mut b = Both::new(Screen::new(c, Theme::plain()));
        serve(&mut b);
        write(&mut b, "/side");
        serve(&mut b);
        assert!(!window(&mut b, 120).contains("earlier"));
        // What is done there is done to that chat alone.
        for (line, method) in [
            ("/model quick", "session.model"),
            ("/compact with it was twice", "session.compact"),
        ] {
            write(&mut b, line);
            let asks = serve(&mut b);
            let of = asks.iter().find(|a| a.0 == method).unwrap();
            assert_eq!(of.1["session"], "side", "{asks:?}");
            let main = |a: &&(String, Value)| a.1["session"] == "main" && a.0 != "session.look";
            assert_eq!(asks.iter().find(main), None);
        }
        // It shows that it goes on, though no turn does.
        b.happened("side", Event::Compacting.into());
        assert!(b.is_moving() && window(&mut b, 120).contains("Summarizing 0"));
        write(&mut b, "/clear");
        let asks = b.effects();
        let mut opens = 0;
        for (who, e) in asks {
            let Effect::Ask(a) = e else { continue };
            assert_eq!(who, Some(Side::Chat));
            let (method, params) = a.request();
            let answer = match method.as_str() {
                "session.open" => {
                    opens += 1;
                    assert_eq!(params["anew"], true);
                    json!({"session": "side2"})
                }
                "session.list" => json!({"sessions": [
                    {"id": "side", "title": "why twice?", "how": "side", "ago": 60_000},
                ]}),
                _ => json!({}),
            };
            b.answered(who, a, Ok(answer));
        }
        assert_eq!(opens, 1);
        let seen = window(&mut b, 120);
        assert!(seen.contains("1 earlier, /resume"), "{seen}");
        assert_eq!(b.main.chat.session, "main");
        // In a narrow window it is still said.
        assert!(window(&mut b, 60).contains("1 earlier"));
        // The model for new ones is known to the session at once.
        let set = Ask::Set {
            key: "side_model".into(),
            value: "quick".into(),
            show: false,
        };
        let now = json!({"path": "", "settings": [{"key": "side_model", "kind": "text",
            "value": "quick", "default": "", "set": true, "choices": [], "about": ""}]});
        b.answered(Some(Side::Chat), set, Ok(now));
        assert_eq!(b.main.chat.setting("side_model"), "quick");
    }

    #[test]
    fn the_agents_writing_shows_beside_the_session() {
        let mut c = Chat::new("/w", "/", OpenSession::default());
        c.open("");
        let mut b = Both::new(Screen::new(c, Theme::plain()));
        // Nobody asks for it unless it is wanted.
        assert!(serve(&mut b).iter().all(|a| a.0 != "session.pair"));
        window(&mut b, 120);
        write(&mut b, "/pair");
        let asks = serve(&mut b);
        let on = json!({"session": "main", "on": true});
        assert!(asks.contains(&("session.pair".to_owned(), on)), "{asks:?}");
        assert!(window(&mut b, 120).contains("What the agent writes shows here."));
        let piece = |piece: &str| Event::Writing {
            call: "1".into(),
            tool: "write".into(),
            piece: piece.into(),
        };
        let begins = r#"{"path":"src/a.rs","content":"let a = 1;\nlet b"#;
        b.happened("main", piece(begins).into());
        let mut wants = Vec::new();
        for (_, e) in b.effects() {
            if let Effect::Ask(a @ Ask::PairFile { .. }) = e {
                wants.push(a.request().1);
                b.answered(None, a, Err("There is none.".into()));
            }
        }
        assert_eq!(wants, [json!({"cwd": "/w", "path": "src/a.rs"})]);
        let seen = window(&mut b, 120);
        assert!(
            seen.contains("a.rs •") && seen.contains("1 +let a = 1;"),
            "{seen}"
        );
        assert!(
            seen.contains("2 +let b") && seen.contains("Writing, not saved yet"),
            "{seen}"
        );
        // There is no room for both in a narrow one.
        assert!(!window(&mut b, 80).contains("let a = 1;"));
        b.happened("main", piece(r#" = 2;"}"#).into());
        let done = Event::ToolEnd {
            id: "1".into(),
            ok: true,
            output: String::new(),
            ms: 1,
        };
        b.happened("main", done.into());
        let seen = window(&mut b, 120);
        assert!(
            seen.contains("▎let b = 2;") && !seen.contains("not saved"),
            "{seen}"
        );
        // A command that changes a file shows it too.
        let files = vec![FileChange {
            path: "b.py".into(),
            kind: "added".into(),
            ..FileChange::default()
        }];
        let root = "/w".into();
        b.happened("main", Event::Wrote { root, files }.into());
        for (who, e) in b.effects() {
            if let Effect::Ask(a @ Ask::PairFile { .. }) = e {
                let text = (1..60).map(|n| format!("x = {n}\n")).collect::<String>();
                b.answered(who, a, Ok(json!({"path": "/w/b.py", "text": text})));
            }
        }
        assert!(window(&mut b, 120).contains("x = 1 "));
        // The wheel leaves the agent, and Ctrl-X F goes back to it.
        for _ in 0..4 {
            b.mouse(MouseEvent {
                kind: crossterm::event::MouseEventKind::ScrollDown,
                column: 90,
                row: 5,
                modifiers: KeyModifiers::NONE,
            });
        }
        let seen = window(&mut b, 120);
        assert!(
            seen.contains("x = 14") && !seen.contains("Following"),
            "{seen}"
        );
        press(&mut b, KeyCode::Char('x'), KeyModifiers::CONTROL);
        press(&mut b, KeyCode::Char('f'), KeyModifiers::NONE);
        assert!(window(&mut b, 120).contains("Following"));
        press(&mut b, KeyCode::Char('x'), KeyModifiers::CONTROL);
        press(&mut b, KeyCode::Char('p'), KeyModifiers::NONE);
        let off = json!({"session": "main", "on": false});
        assert!(serve(&mut b).contains(&("session.pair".to_owned(), off)));
        assert!(!window(&mut b, 120).contains("x = 14"));
    }
}
