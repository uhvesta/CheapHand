//! The session, and the chat beside it while one is open: next to each other where the window is wide
//! enough, and else one of them at a time.

use cheaphand_protocol::{Happened, IntentState};
use cheaphand_view::{Ask, Body, Chat, Effect, Intent, Side, Wanted};
use crossterm::event::{KeyCode, KeyEvent, MouseEvent};
use ratatui_core::buffer::{Buffer, Cell};
use ratatui_core::layout::{Position, Rect};
use serde_json::Value;

use crate::keys::Act;
use crate::line::{FAINT, Ink, Line, Look, QUIET, TEXT, fit};
use crate::screen::Screen;
use crate::theme::Theme;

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
        self.pane.as_ref().is_some_and(|p| p.screen.chat.busy)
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
        for p in self.panes() {
            p.screen.chat.happened(session, h.clone());
        }
        self.main.chat.happened(session, h);
        self.mind();
    }

    pub fn answered(&mut self, who: Who, ask: Ask, answer: Result<Value, String>) {
        match who {
            None => self.main.chat.answered(ask, answer),
            Some(s) => {
                if let Some(p) = self.panes().find(|p| p.side == s) {
                    p.screen.chat.answered(ask, answer);
                }
            }
        }
        self.mind();
    }

    /// The connection is another one.
    pub fn renew(&mut self) {
        let talks = self.main.chat.has_talk();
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
        for e in self.main.effects() {
            match e {
                Effect::Beside(w) => self.open(&w),
                e => out.push((None, e)),
            }
        }
        for p in self.panes() {
            let side = p.side;
            let own = p.screen.effects().into_iter();
            // It ends nothing, and what is said there is no news for the desktop.
            let own = own.filter(|e| matches!(e, Effect::Ask(_) | Effect::Copy(_)));
            out.extend(own.map(|e| (Some(side), e)));
        }
        out
    }

    fn open(&mut self, w: &Wanted) {
        let c = &mut self.main.chat;
        if c.session.is_empty() || c.ended {
            c.flash("The session isn't open yet. Try again in a moment.");
            let line = format!("/{} {}", w.side.name(), w.text);
            self.main.editor.set(line.trim());
            return self.main.typed();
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
            c.typed(&w.text, w.text.len());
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
            Act::Over => {
                self.send_over();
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
        let had = self.main.editor.text().trim_end().to_owned();
        let sep = if had.is_empty() { "" } else { "\n\n" };
        self.main.editor.set(&format!("{had}{sep}{text}"));
        self.main.typed();
        self.at_side = false;
    }

    pub fn mouse(&mut self, mut m: MouseEvent) {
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
        let area = buf.area;
        let wide = area.width >= WIDE;
        self.split = 0;
        if self.pane.is_none() {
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
        let b = self.draw_side(buf, side);
        let style = self.main.theme.style(FAINT);
        for y in area.top()..area.bottom() {
            buf.set_stringn(area.x + left - 1, y, "│", 1, style);
        }
        if self.at_side { b } else { a }
    }

    fn draw_main(&mut self, buf: &mut Buffer, mut area: Rect) -> Option<Position> {
        self.under = 0;
        if let Some(l) = intent_line(&self.main.chat, area.width as usize)
            && area.height > 8
        {
            put(buf, area, &l, &self.main.theme);
            self.under = 1;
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
        let room = (area.width as usize).saturating_sub(name.len() + 24);
        l.add(format!("  {}", fit(about, room)), QUIET);
        l.add("  Ctrl-X O, Esc", FAINT);
        put(buf, area, &l, &p.screen.theme);
        area.y += 1;
        area.height -= 1;
        within(&mut p.screen, buf, area)
    }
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
    use cheaphand_protocol::{AgentMode, Event, OpenSession, Permissions};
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
        let open = &serve(&mut b)[0];
        assert_eq!(
            (&open.1["beside"], &open.1["side"]),
            (&json!("main"), &json!("side"))
        );
        let said = &serve(&mut b)[0];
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
    }
}
