//! What the pair view and the terminals want of the server, and what comes back.

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use cheaphand_protocol::{Event, ShellInfo};
use serde_json::{Value, json};
use tca::Effect;

use crate::desk::{Action, Desk, Desking};
use crate::pair::Pairing;
use crate::screen::{Screen, Terminal, Ways};
use crate::tree::name_of;

/// Something done to a terminal, or what the server says of it.
#[derive(Debug, Clone)]
pub enum Typing {
    Opened {
        id: u64,
        host: String,
        answer: Result<Value, String>,
    },
    /// Keys for the terminal in view.
    Keys(Vec<u8>),
    Size {
        columns: u16,
        rows: u16,
    },
    Scroll(isize),
    /// What runs in it, asked before it is closed.
    Runs {
        id: u64,
        answer: Result<Value, String>,
    },
    /// Closes the one that was asked about, or not.
    Close(bool),
    Done,
}

/// The size of one that isn't drawn yet.
const USUAL: (u16, u16) = (100, 12);

impl Desk {
    /// The terminal in view.
    pub fn terminal_in_view(&self) -> Option<&Terminal> {
        let front = self.terminal.get(&self.in_view().chat.session)?;
        self.terminals.iter().find(|t| t.id == *front)
    }

    fn terminal_mut(&mut self) -> Option<&mut Terminal> {
        let id = self.terminal_in_view()?.id;
        self.terminals.iter_mut().find(|t| t.id == id)
    }

    fn drop_terminal(&mut self, id: u64) -> Option<Terminal> {
        let at = self.terminals.iter().position(|t| t.id == id)?;
        let t = self.terminals.remove(at);
        if self.terminal.get(&t.session) == Some(&id) {
            match self.terminals.iter().rev().find(|o| o.session == t.session) {
                Some(o) => self.terminal.insert(t.session.clone(), o.id),
                None => self.terminal.remove(&t.session),
            };
        }
        Some(t)
    }
}

impl Desking {
    /// Asks for something whose answer doesn't matter.
    fn ask_only(&self, host: &str, method: &str, params: Value) -> Effect<Action> {
        let answer = self.call(host, method, params);
        Effect::future(async move {
            drop(answer.await);
            Action::Terminal(Typing::Done)
        })
    }

    /// Has the server send what the agent of the session in view writes, while somebody looks, and
    /// the files that show.
    pub(crate) fn mind_pair(&self, d: &mut Desk) -> Effect<Action> {
        let host = d.host_in_view().to_owned();
        let want = if d.pair.open && d.takes(&host) {
            d.in_view().chat.session.clone()
        } else {
            String::new()
        };
        let mut out = Vec::new();
        if d.pair.session != want {
            let was = d.pair.session.clone();
            let was_on = d.pair.host.clone();
            if d.pair.open {
                d.pair.turn_to(&want);
            } else {
                d.pair.session.clear();
            }
            d.pair.host.clone_from(&host);
            for (session, host, on) in [(was, was_on, false), (want, host.clone(), true)] {
                if !session.is_empty() && d.takes(&host) {
                    out.push(self.ask_only(
                        &host,
                        "session.pair",
                        json!({"session": session, "on": on}),
                    ));
                }
            }
        }
        let wants = std::mem::take(&mut d.pair.wants);
        if !wants.is_empty() {
            let cwd = d.in_view().chat.cwd.clone();
            for path in wants {
                let params = json!({"cwd": cwd, "path": path});
                let answer = self.call(&host, "file.read", params);
                out.push(Effect::future(async move {
                    let answer = answer.await;
                    Action::Pair(Pairing::Read { path, answer })
                }));
            }
        }
        Effect::merge(out)
    }

    pub(crate) fn new_terminal(&self, d: &mut Desk) -> Effect<Action> {
        let c = &d.in_view().chat;
        let (session, cwd, host) = (c.session.clone(), c.cwd.clone(), c.host.clone());
        let mut name = name_of(&cwd).to_owned();
        let n = d.terminals.iter().filter(|t| t.session == session).count();
        if n > 0 {
            name = format!("{name} {}", n + 1);
        }
        let known = d.terminal_in_view().map(|t| t.screen.columns_and_rows());
        let (columns, rows) = known.unwrap_or(USUAL);
        d.last += 1;
        let id = d.last;
        d.terminals.push(Terminal {
            id,
            session: session.clone(),
            host: host.clone(),
            name,
            screen: Screen::new(columns, rows),
            shell: String::new(),
            over: false,
        });
        d.terminal.insert(session.clone(), id);
        let params = json!({"session": session, "cwd": cwd, "cols": columns, "rows": rows});
        let answer = self.call(&host, "shell.open", params);
        Effect::future(async move {
            let answer = answer.await;
            Action::Terminal(Typing::Opened { id, host, answer })
        })
    }

    /// Closes a terminal, or asks first if something runs in it.
    pub(crate) fn close_terminal(&self, d: &mut Desk, id: u64) -> Effect<Action> {
        let Some(t) = d.terminals.iter().find(|t| t.id == id) else {
            return Effect::none();
        };
        if t.shell.is_empty() || t.over {
            return self.closed(d, id);
        }
        let answer = self.call(&t.host, "shell.list", json!({}));
        Effect::future(async move {
            let answer = answer.await;
            Action::Terminal(Typing::Runs { id, answer })
        })
    }

    fn closed(&self, d: &mut Desk, id: u64) -> Effect<Action> {
        match d.drop_terminal(id) {
            Some(t) if !t.shell.is_empty() && !t.over => {
                self.ask_only(&t.host, "shell.close", json!({"shell": t.shell}))
            }
            _ => Effect::none(),
        }
    }

    pub(crate) fn with_terminal(&self, d: &mut Desk, it: Typing) -> Effect<Action> {
        match it {
            Typing::Opened { id, host, answer } => {
                let info = answer.and_then(|v| {
                    serde_json::from_value::<ShellInfo>(v).map_err(|e| e.to_string())
                });
                let Some(t) = d.terminals.iter_mut().find(|t| t.id == id) else {
                    // It was closed before it was there.
                    let shell = info.map(|i| i.id).unwrap_or_default();
                    return self.ask_only(&host, "shell.close", json!({"shell": shell}));
                };
                match info {
                    Ok(i) => {
                        // Meanwhile it may have got another size than it was asked for with.
                        let (columns, rows) = t.screen.columns_and_rows();
                        let size = json!({"shell": i.id, "cols": columns, "rows": rows});
                        t.shell = i.id;
                        let early = std::mem::take(&mut d.early);
                        let more = { early.iter() }.filter_map(|(h, e)| self.shell_said(d, h, e));
                        let more = more.chain([self.ask_only(&host, "shell.size", size)]);
                        return Effect::merge(more.collect::<Vec<_>>());
                    }
                    Err(why) => {
                        t.screen.write(why.replace('\n', "\r\n").as_bytes());
                        t.over = true;
                    }
                }
            }
            Typing::Keys(bytes) => {
                let Some(t) = d.terminal_mut() else {
                    return Effect::none();
                };
                t.screen.scroll(isize::MIN);
                if t.over {
                    // Any key closes what is over.
                    let id = t.id;
                    return self.closed(d, id);
                }
                let params = json!({"shell": t.shell, "data": BASE64_STANDARD.encode(bytes)});
                return self.ask_only(&t.host, "shell.write", params);
            }
            Typing::Size { columns, rows } => {
                if let Some(t) = d.terminal_mut()
                    && t.screen.columns_and_rows() != (columns, rows)
                {
                    t.screen.resize(columns, rows);
                    if !t.shell.is_empty() && !t.over {
                        let params = json!({"shell": t.shell, "cols": columns, "rows": rows});
                        return self.ask_only(&t.host, "shell.size", params);
                    }
                }
            }
            Typing::Scroll(lines) => {
                if let Some(t) = d.terminal_mut() {
                    t.screen.scroll(lines);
                }
            }
            Typing::Runs { id, answer } => {
                let shell = d.terminals.iter().find(|t| t.id == id);
                let shell = shell.map(|t| t.shell.clone()).unwrap_or_default();
                let all = answer.ok().and_then(|v| {
                    serde_json::from_value::<Vec<ShellInfo>>(v["shells"].clone()).ok()
                });
                let one = all.unwrap_or_default().into_iter().find(|s| s.id == shell);
                match one {
                    Some(s) if !s.runs.is_empty() => d.closing = Some((id, s.runs)),
                    _ => return self.closed(d, id),
                }
            }
            Typing::Close(yes) => {
                if let Some((id, _)) = d.closing.take().filter(|_| yes) {
                    return self.closed(d, id);
                }
            }
            Typing::Done => {}
        }
        Effect::none()
    }

    /// Takes in what a shell wrote. Nothing if the event is about something else.
    pub(crate) fn shell_said(&self, d: &mut Desk, host: &str, e: &Event) -> Option<Effect<Action>> {
        let (Event::ShellOutput { shell, .. } | Event::ShellEnded { shell }) = e else {
            return None;
        };
        let Some(t) = d
            .terminals
            .iter_mut()
            .find(|t| t.shell == *shell && t.host == host)
        else {
            d.early.push((host.to_owned(), e.clone()));
            return Some(Effect::none());
        };
        let Event::ShellOutput { at, anew, data, .. } = e else {
            t.over = true;
            t.screen
                .write(b"\r\n\x1b[2mThe shell ended. Any key closes this.\x1b[0m");
            return Some(Effect::none());
        };
        if *anew && t.screen.used() {
            let (columns, rows) = t.screen.columns_and_rows();
            t.screen = Screen::new(columns, rows);
        }
        t.screen
            .write(&BASE64_STANDARD.decode(data).unwrap_or_default());
        Some(self.ask_only(host, "shell.got", json!({"shell": shell, "at": at})))
    }
}

/// What a terminal sends for a key: its name, the letters that it makes, and what is held with it.
pub fn keys(key: &str, typed: Option<&str>, m: &gpui::Modifiers, w: Ways) -> Option<Vec<u8>> {
    if m.platform {
        return None;
    }
    let esc = |s: &str| [b"\x1b", s.as_bytes()].concat();
    // How xterm counts what is held.
    let held = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.control);
    let arrow = |c: char| match (held, w.arrows) {
        (2.., _) => esc(&format!("[1;{held}{c}")),
        (_, true) => esc(&format!("O{c}")),
        _ => esc(&format!("[{c}")),
    };
    let tilde = |n: u8| {
        if held > 1 {
            esc(&format!("[{n};{held}~"))
        } else {
            esc(&format!("[{n}~"))
        }
    };
    let alt = |b: &[u8]| {
        if m.alt {
            [b"\x1b", b].concat()
        } else {
            b.to_vec()
        }
    };
    Some(match key {
        "enter" => alt(b"\r"),
        "backspace" if m.control => alt(b"\x08"),
        "backspace" => alt(b"\x7f"),
        "tab" if m.shift => esc("[Z"),
        "tab" => b"\t".to_vec(),
        "escape" => b"\x1b".to_vec(),
        "up" => arrow('A'),
        "down" => arrow('B'),
        "right" => arrow('C'),
        "left" => arrow('D'),
        "home" => arrow('H'),
        "end" => arrow('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => esc("OP"),
        "f2" => esc("OQ"),
        "f3" => esc("OR"),
        "f4" => esc("OS"),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if m.control => vec![0],
        k if m.control && k.len() == 1 => {
            let b = k.as_bytes()[0].to_ascii_uppercase();
            match b {
                b'@'..=b'_' => alt(&[b & 0x1f]),
                b'/' => alt(&[0x1f]),
                _ => return None,
            }
        }
        _ => alt(typed.filter(|t| !t.is_empty())?.as_bytes()),
    })
}

/// What is pasted, as the program wants it.
pub fn pasted(text: &str, w: Ways) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if w.paste {
        // The mark that ends it can't be part of it.
        let text = text.replace("\x1b[201~", "");
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use gpui::Modifiers;

    use super::*;

    #[test]
    fn keys_are_what_a_terminal_sends() {
        let w = Ways::default();
        let none = Modifiers::default();
        let ctrl = Modifiers::control();
        let app = Ways { arrows: true, ..w };
        for (key, typed, m, w, sent) in [
            ("a", Some("a"), &none, w, "a"),
            ("ü", Some("ü"), &none, w, "ü"),
            ("c", None, &ctrl, w, "\x03"),
            ("[", None, &ctrl, w, "\x1b"),
            ("up", None, &none, w, "\x1b[A"),
            ("up", None, &none, app, "\x1bOA"),
            ("right", None, &ctrl, app, "\x1b[1;5C"),
            ("enter", None, &none, w, "\r"),
        ] {
            assert_eq!(keys(key, typed, m, w).unwrap(), sent.as_bytes(), "{key}");
        }
        assert_eq!(keys("v", Some("v"), &Modifiers::command(), w), None);
    }

    #[test]
    fn a_paste_is_marked_and_cant_leave_its_marks() {
        let w = Ways::default();
        assert_eq!(pasted("a\nb", w), b"a\rb");
        let w = Ways { paste: true, ..w };
        assert_eq!(pasted("a\x1b[201~b", w), b"\x1b[200~ab\x1b[201~");
    }
}
