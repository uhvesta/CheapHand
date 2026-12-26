//! Colors.

use cheaphand_view::Token;
use ratatui_core::style::{Color, Modifier, Style};

use crate::line::{Ground, Ink, Look};

/// The colors of one kind of background. Text without a color of its own has the terminal's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Theme {
    quiet: Color,
    faint: Color,
    rule: Color,
    accent: Color,
    ok: Color,
    warn: Color,
    danger: Color,
    pilot: Color,
    word: Color,
    string: Color,
    number: Color,
    kind: Color,
    call: Color,
    said: Color,
    chosen: Color,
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
            faint: Color::Indexed(244),
            rule: Color::Indexed(238),
            accent: Color::Indexed(111),
            ok: Color::Indexed(114),
            warn: Color::Indexed(215),
            danger: Color::Indexed(210),
            pilot: Color::Indexed(141),
            word: Color::Indexed(176),
            string: Color::Indexed(150),
            number: Color::Indexed(180),
            kind: Color::Indexed(116),
            call: Color::Indexed(111),
            said: Color::Indexed(236),
            chosen: Color::Indexed(239),
            pill: Color::Indexed(240),
            added: tint(exact, 0x12, 0x29, 0x1d),
            removed: tint(exact, 0x33, 0x1a, 0x1d),
            plain: false,
        }
    }

    pub fn light(exact: bool) -> Self {
        Self {
            quiet: Color::Indexed(240),
            faint: Color::Indexed(243),
            rule: Color::Indexed(251),
            accent: Color::Indexed(26),
            ok: Color::Indexed(28),
            warn: Color::Indexed(130),
            danger: Color::Indexed(160),
            pilot: Color::Indexed(92),
            word: Color::Indexed(90),
            string: Color::Indexed(28),
            number: Color::Indexed(130),
            kind: Color::Indexed(30),
            call: Color::Indexed(26),
            said: Color::Indexed(254),
            chosen: Color::Indexed(251),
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

    /// With what is behind a message a little off the terminal's own background, whichever that is.
    pub fn over(self, b: Backdrop, exact: bool) -> Self {
        Self {
            said: b.shade(12, exact),
            chosen: b.shade(38, exact),
            rule: b.shade(55, exact),
            ..self
        }
    }

    pub fn plain() -> Self {
        Self {
            plain: true,
            ..Self::dark(false)
        }
    }

    /// Whether nothing but the words tells things apart.
    pub fn is_plain(&self) -> bool {
        self.plain
    }

    pub fn style(&self, l: Look) -> Style {
        let mut s = Style::new();
        for (on, m) in [
            (l.bold, Modifier::BOLD),
            (l.italic, Modifier::ITALIC),
            (l.underline, Modifier::UNDERLINED),
            (l.strike, Modifier::CROSSED_OUT),
            (l.reverse, Modifier::REVERSED),
            (
                self.plain && matches!(l.ink, Ink::Faint | Ink::Rule),
                Modifier::DIM,
            ),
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
            Ink::Rule => self.rule,
            Ink::Accent => self.accent,
            Ink::Ok => self.ok,
            Ink::Warn => self.warn,
            Ink::Danger => self.danger,
            Ink::Pilot => self.pilot,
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
        self.behind(g).map(|c| Style::new().bg(c))
    }

    /// The half of a line that is as what is behind a whole one, for the edge of that.
    pub fn half(&self, g: Ground) -> Option<Style> {
        self.behind(g).map(|c| Style::new().fg(c))
    }

    fn behind(&self, g: Ground) -> Option<Color> {
        let color = match g {
            _ if self.plain => return None,
            Ground::None | Ground::Well => return None,
            Ground::Said | Ground::Sheet => self.said,
            Ground::Chosen => self.chosen,
            Ground::Added => self.added,
            Ground::Removed => self.removed,
        };
        (color != Color::Reset).then_some(color)
    }
}

/// The colors that the terminal has by itself, as red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Backdrop {
    pub ground: (u8, u8, u8),
    pub text: (u8, u8, u8),
}

impl Backdrop {
    /// What most terminals have, for one that wasn't asked.
    pub fn usual(light: bool) -> Self {
        let (dark, pale) = ((0x1c, 0x1c, 0x1c), (0xee, 0xee, 0xee));
        let (ground, text) = if light { (pale, dark) } else { (dark, pale) };
        Self { ground, text }
    }

    pub fn is_light(&self) -> bool {
        let sum = |c: (u8, u8, u8)| u32::from(c.0) * 3 + u32::from(c.1) * 6 + u32::from(c.2);
        sum(self.ground) > sum(self.text)
    }

    /// Its background with so many of 255 parts of the text's color in it, or the grey of the usual
    /// table that comes nearest and is another one.
    fn shade(&self, parts: i32, exact: bool) -> Color {
        let mix = |a: u8, b: u8| {
            let (a, b) = (i32::from(a), i32::from(b));
            (a + (b - a) * parts / 255).clamp(0, 255)
        };
        let (g, t) = (self.ground, self.text);
        let (r, g, b) = (mix(g.0, t.0), mix(g.1, t.1), mix(g.2, t.2));
        if exact {
            return Color::Rgb(r as u8, g as u8, b as u8);
        }
        // From 8 to 238 in steps of 10.
        let grey = (r * 3 + g * 6 + b) / 10;
        let up = i32::from(!self.is_light());
        let step = ((grey - 8 + 9 * up).div_euclid(10)).clamp(0, 23);
        Color::Indexed(232 + step as u8)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_box_is_a_little_off_the_terminals_own_background() {
        let night = Backdrop {
            ground: (13, 17, 23),
            text: (230, 237, 243),
        };
        assert_eq!(night.shade(12, true), Color::Rgb(23, 27, 33));
        for (ground, text, light) in [
            (0, 255, false),
            (30, 220, false),
            (40, 200, false),
            (255, 0, true),
            (246, 90, true),
        ] {
            let grey = |n: u8| (n, n, n);
            let (ground, text) = (grey(ground), grey(text));
            let b = Backdrop { ground, text };
            assert_eq!(b.is_light(), light);
            let Color::Indexed(n) = b.shade(12, false) else {
                panic!("not of the table")
            };
            let is = i32::from(n - 232) * 10 + 8;
            let off = is - i32::from(ground.0);
            let off = if light { -off } else { off };
            assert!((5..=20).contains(&off), "{ground:?} {is}");
        }
    }
}
