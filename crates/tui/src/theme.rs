//! Colors.

use cheaphand_view::Token;
use ratatui_core::buffer::Buffer;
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
    /// What is behind the whole window and the color of its text, where they aren't the terminal's.
    own: Option<Backdrop>,
    /// The terminal shows any color, so that those can be put into every cell.
    exact: bool,
    /// The terminal shows no colors, or the user wants none.
    plain: bool,
}

impl Theme {
    /// `exact` says that the terminal shows any color and not only those of the usual table.
    pub fn dark(exact: bool) -> Self {
        Self {
            quiet: Color::Indexed(251),
            faint: Color::Indexed(247),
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
            own: None,
            exact,
            plain: false,
        }
    }

    pub fn light(exact: bool) -> Self {
        Self {
            quiet: Color::Indexed(238),
            faint: Color::Indexed(240),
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
            own: None,
            exact,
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

    /// With what is behind a message as far off the terminal's own background as it takes to be
    /// seen, whichever that is.
    pub fn over(self, b: Backdrop, exact: bool) -> Self {
        Self {
            said: b.shade(SHEET, exact),
            chosen: b.shade(CHOSEN, exact),
            rule: b.shade(LINES, exact),
            ..self
        }
    }

    /// With a background of its own.
    pub fn own(self, light: bool, exact: bool) -> Self {
        let b = Backdrop::own(light);
        let own = Some(b);
        if !exact {
            return Self {
                own,
                ..self.over(b, false)
            };
        }
        let grey = |c: u32| Color::from_u32(c);
        if light {
            Self {
                quiet: grey(0x4d_555e),
                faint: grey(0x59_636e),
                rule: grey(0xbf_c5cc),
                said: grey(0xe8_ebee),
                chosen: grey(0xd3_d9df),
                pill: grey(0xd3_d9df),
                own,
                ..self
            }
        } else {
            Self {
                quiet: grey(0xb1_bac4),
                faint: grey(0x91_98a1),
                rule: grey(0x44_4c56),
                said: grey(0x17_1f28),
                chosen: grey(0x2a_323d),
                pill: grey(0x36_3f4b),
                own,
                ..self
            }
        }
    }

    /// The background of its own, and the color of text on it.
    pub fn backdrop(&self) -> Option<Backdrop> {
        self.own.filter(|_| !self.plain)
    }

    /// Puts its own background behind all that has none, for a terminal that took no other.
    pub fn fill(&self, buf: &mut Buffer) {
        let Some(b) = self.backdrop().filter(|_| self.exact) else {
            return;
        };
        let color = |(r, g, b): (u8, u8, u8)| Color::Rgb(r, g, b);
        let (ground, text) = (color(b.ground), color(b.text));
        for cell in &mut buf.content {
            if cell.bg == Color::Reset {
                cell.bg = ground;
            }
            if cell.fg == Color::Reset {
                cell.fg = text;
            }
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
            Ink::Shell => self.kind,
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

/// How far what is behind a message, a chosen line and the lines of a frame are off the background:
/// how many times the light of the one the other has.
const SHEET: f64 = 1.18;
const CHOSEN: f64 = 1.5;
const LINES: f64 = 2.0;

/// The light that comes from a color, from 0 to 1.
fn light_of((r, g, b): (u8, u8, u8)) -> f64 {
    let part = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * part(r) + 0.7152 * part(g) + 0.0722 * part(b)
}

/// How well two colors are told apart, from 1, which is not at all, to 21.
fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    let (a, b) = (light_of(a) + 0.05, light_of(b) + 0.05);
    a.max(b) / a.min(b)
}

impl Backdrop {
    /// What the window has where it doesn't go by the terminal's.
    pub fn own(light: bool) -> Self {
        let (dark, pale) = ((0x0d, 0x11, 0x17), (0xf0, 0xf6, 0xfc));
        let (ink, white) = ((0x1f, 0x23, 0x28), (0xff, 0xff, 0xff));
        let (ground, text) = if light { (white, ink) } else { (dark, pale) };
        Self { ground, text }
    }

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

    /// Its background with as much of the text's color in it as it takes to be so far off it, or the
    /// first grey of the usual table that is.
    fn shade(&self, far: f64, exact: bool) -> Color {
        let off = |c: &(u8, u8, u8)| contrast(self.ground, *c) >= far;
        if exact {
            let mix = |a: u8, b: u8, n: i32| {
                let (a, b) = (i32::from(a), i32::from(b));
                (a + (b - a) * n / 255) as u8
            };
            let (g, t) = (self.ground, self.text);
            let mixed = |n| (mix(g.0, t.0, n), mix(g.1, t.1, n), mix(g.2, t.2, n));
            let (r, g, b) = (1..255).map(mixed).find(off).unwrap_or(t);
            return Color::Rgb(r, g, b);
        }
        // From 8 to 238 in steps of 10.
        let light = self.is_light();
        let grey = |n: &u8| {
            let v = 8 + 10 * n;
            let beyond = (light_of((v, v, v)) < light_of(self.ground)) == light;
            beyond && off(&(v, v, v))
        };
        let found = if light {
            (0..24).rev().find(grey)
        } else {
            (0..24).find(grey)
        };
        Color::Indexed(232 + found.unwrap_or(if light { 0 } else { 23 }))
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

    fn rgb(c: Color) -> (u8, u8, u8) {
        match c {
            Color::Rgb(r, g, b) => (r, g, b),
            Color::Indexed(n) if n >= 232 => {
                let v = 8 + 10 * (n - 232);
                (v, v, v)
            }
            c => panic!("{c} is no grey"),
        }
    }

    #[test]
    fn whatever_the_background_the_box_and_the_grey_text_can_be_seen() {
        let grey = |n: u8| (n, n, n);
        let of = |ground: u8, text: u8| Backdrop {
            ground: grey(ground),
            text: grey(text),
        };
        let night = Backdrop {
            ground: (13, 17, 23),
            text: (230, 237, 243),
        };
        let others = [of(0, 255), of(0, 199), of(30, 220), of(255, 0), of(246, 90)];
        for exact in [true, false] {
            let base = |light| match light {
                true => Theme::light(exact),
                false => Theme::dark(exact),
            };
            let its = [true, false].map(|l| (Backdrop::own(l), base(l).own(l, exact)));
            let theirs = others.iter().chain([&night]);
            let theirs = theirs.map(|b| (*b, base(b.is_light()).over(*b, exact)));
            for (b, t) in its.into_iter().chain(theirs) {
                let off = |c| contrast(b.ground, rgb(c));
                let what = format!("{b:?} {t:?}");
                assert!(off(t.said) >= 1.12 && off(t.said) < 1.5, "{what}");
                assert!(off(t.chosen) >= 1.4 && off(t.rule) >= 1.7, "{what}");
                for text in [t.quiet, t.faint] {
                    assert!(off(text) >= 4.5, "{what}");
                    assert!(contrast(rgb(t.said), rgb(text)) >= 4.5, "{what}");
                }
            }
        }
        // As the real one has it on black, where a few steps off it can't be seen.
        let Color::Rgb(r, ..) = of(0, 255).shade(SHEET, true) else {
            panic!("not mixed")
        };
        assert!(r >= 20, "{r}");
    }

    #[test]
    fn a_background_of_its_own_is_behind_everything() {
        let mut buf = Buffer::empty(ratatui_core::layout::Rect::new(0, 0, 2, 1));
        buf[(1, 0)].bg = Color::Indexed(1);
        let own = Color::Rgb(0x0d, 0x11, 0x17);
        Theme::dark(true)
            .over(Backdrop::own(false), true)
            .fill(&mut buf);
        assert_eq!(buf[(0, 0)].bg, Color::Reset);
        Theme::dark(true).own(false, true).fill(&mut buf);
        assert_eq!((buf[(0, 0)].bg, buf[(1, 0)].bg), (own, Color::Indexed(1)));
        assert_eq!(Theme::plain().backdrop(), None);
    }
}
