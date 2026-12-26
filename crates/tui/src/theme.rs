//! Colors.

use cheaphand_view::Token;
use ratatui_core::style::{Color, Modifier, Style};

use crate::line::{Ground, Ink, Look};

/// The colors of one kind of background. Text without a color of its own has the terminal's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Theme {
    quiet: Color,
    faint: Color,
    accent: Color,
    ok: Color,
    warn: Color,
    danger: Color,
    word: Color,
    string: Color,
    number: Color,
    kind: Color,
    call: Color,
    said: Color,
    pill: Color,
    added: Color,
    removed: Color,
    /// The terminal shows no colors, or the user wants none.
    plain: bool,
}

impl Theme {
    /// `exact` says that the terminal shows any color and not only those of the usual table.
    pub fn dark(exact: bool) -> Self {
        Self {
            quiet: Color::Indexed(248),
            faint: Color::Indexed(242),
            accent: Color::Indexed(111),
            ok: Color::Indexed(114),
            warn: Color::Indexed(215),
            danger: Color::Indexed(210),
            word: Color::Indexed(176),
            string: Color::Indexed(150),
            number: Color::Indexed(180),
            kind: Color::Indexed(116),
            call: Color::Indexed(111),
            said: Color::Indexed(236),
            pill: Color::Indexed(239),
            added: tint(exact, 0x12, 0x29, 0x1d),
            removed: tint(exact, 0x33, 0x1a, 0x1d),
            plain: false,
        }
    }

    pub fn light(exact: bool) -> Self {
        Self {
            quiet: Color::Indexed(240),
            faint: Color::Indexed(246),
            accent: Color::Indexed(26),
            ok: Color::Indexed(28),
            warn: Color::Indexed(130),
            danger: Color::Indexed(160),
            word: Color::Indexed(90),
            string: Color::Indexed(28),
            number: Color::Indexed(130),
            kind: Color::Indexed(30),
            call: Color::Indexed(26),
            said: Color::Indexed(254),
            pill: Color::Indexed(251),
            added: tint(exact, 0xdd, 0xf4, 0xe4),
            removed: tint(exact, 0xfb, 0xe3, 0xe4),
            plain: false,
        }
    }

    /// The same without telling anything by red and green alone: blue is good and orange isn't.
    pub fn without_red_and_green(self, light: bool, exact: bool) -> Self {
        let (ok, danger, added, removed) = if light {
            (25, 130, (0xdb, 0xea, 0xfb), (0xfb, 0xe8, 0xd3))
        } else {
            (75, 208, (0x12, 0x26, 0x3d), (0x3a, 0x25, 0x10))
        };
        let tint = |(r, g, b)| tint(exact, r, g, b);
        Self {
            ok: Color::Indexed(ok),
            string: Color::Indexed(ok),
            danger: Color::Indexed(danger),
            added: tint(added),
            removed: tint(removed),
            ..self
        }
    }

    pub fn plain() -> Self {
        Self {
            plain: true,
            ..Self::dark(false)
        }
    }

    pub fn style(&self, l: Look) -> Style {
        let mut s = Style::new();
        for (on, m) in [
            (l.bold, Modifier::BOLD),
            (l.italic, Modifier::ITALIC),
            (l.underline, Modifier::UNDERLINED),
            (l.strike, Modifier::CROSSED_OUT),
            (l.reverse, Modifier::REVERSED),
            (self.plain && l.ink == Ink::Faint, Modifier::DIM),
        ] {
            if on {
                s = s.add_modifier(m);
            }
        }
        // Code that came or went is told by what is behind its line, or else by its color.
        let ink = match l.ink {
            Ink::Came(_) if self.added == Color::Reset => Ink::Ok,
            Ink::Went(_) if self.removed == Color::Reset => Ink::Danger,
            Ink::Came(t) | Ink::Went(t) => Ink::Code(t),
            ink => ink,
        };
        let color = match ink {
            _ if self.plain => return s,
            Ink::Text | Ink::Came(_) | Ink::Went(_) => return s,
            Ink::Quiet => self.quiet,
            Ink::Faint => self.faint,
            Ink::Accent => self.accent,
            Ink::Ok => self.ok,
            Ink::Warn => self.warn,
            Ink::Danger => self.danger,
            Ink::Code(t) => match t {
                Token::Plain => return s,
                Token::Comment => self.faint,
                Token::Word => self.word,
                Token::Text => self.string,
                Token::Number => self.number,
                Token::Type => self.kind,
                Token::Call => self.call,
            },
        };
        let s = s.fg(color);
        if l.pill { s.bg(self.pill) } else { s }
    }

    /// What is behind a whole line.
    pub fn ground(&self, g: Ground) -> Option<Style> {
        let color = match g {
            _ if self.plain => return None,
            Ground::None => return None,
            Ground::Said => self.said,
            Ground::Added => self.added,
            Ground::Removed => self.removed,
        };
        (color != Color::Reset).then(|| Style::new().bg(color))
    }
}

/// A color that the usual table has nothing near enough to, and then none.
fn tint(exact: bool, r: u8, g: u8, b: u8) -> Color {
    if exact {
        Color::Rgb(r, g, b)
    } else {
        Color::Reset
    }
}
