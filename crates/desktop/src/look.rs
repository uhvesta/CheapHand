//! Colors, fonts and pictures.

use std::borrow::Cow;
use std::cell::Cell;
use std::ops::Range;
use std::time::Duration;

use cheaphand_view::{Token, guess, highlight};
use gpui::base::input::CursorBlink;
use gpui::base::text::{CodeBlock, TextViewDefaults, TextViewStyle};
use gpui::base::{ColorTokens, Theme, ThemeAppearance};
use gpui::{App, AssetSource, HighlightStyle, Hsla, Pixels, SharedString, rgb, rgba};

pub const SANS: &str = "Inter";
pub const MONO: &str = "JetBrains Mono";

/// How fast the caret blinks, and how long after the last key.
const BLINK: Duration = Duration::from_millis(500);
const BLINKS: Duration = Duration::from_secs(8);

/// How large all of it can be, in percent.
pub const SIZES: [u32; 8] = [80, 90, 100, 110, 125, 150, 175, 200];

thread_local! {
    /// How large the window shows everything, which one thread draws.
    static ZOOM: Cell<f32> = const { Cell::new(1.) };
}

/// The size of something in the window, as large as the user wants it all.
pub fn px(size: f32) -> Pixels {
    gpui::px(size * ZOOM.get())
}

/// What `px` made of it.
pub fn unzoomed(size: Pixels) -> f32 {
    f32::from(size) / ZOOM.get()
}

/// Has everything be this large, in percent. `true` where that is new.
pub fn zoom_to(percent: f32) -> bool {
    let to = percent / 100.;
    ZOOM.replace(to).to_bits() != to.to_bits()
}

/// The next larger or smaller size.
pub fn next_size(now: f32, larger: bool) -> u32 {
    let mut all = SIZES.iter();
    let now = now.round() as u32;
    let to = if larger {
        all.find(|s| **s > now)
    } else {
        all.rev().find(|s| **s < now)
    };
    to.copied().unwrap_or(now)
}

/// The colors of the window, by what they are for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub dark: bool,
    /// Behind the conversation, and behind the sessions.
    pub ground: Hsla,
    pub side: Hsla,
    /// Behind the bars at the top and the bottom, and behind the panel.
    pub bar: Hsla,
    pub panel: Hsla,
    /// Behind a field to write in.
    pub field: Hsla,
    /// Behind what stands out, and under the pointer.
    pub raised: Hsla,
    pub hover: Hsla,
    pub line: Hsla,
    pub text: Hsla,
    pub quiet: Hsla,
    pub faint: Hsla,
    pub accent: Hsla,
    /// Behind the line that is picked.
    pub picked: Hsla,
    /// On something in the accent's color.
    pub on_accent: Hsla,
    pub good: Hsla,
    pub bad: Hsla,
    pub warn: Hsla,
    /// Behind lines that were added and removed.
    pub added: Hsla,
    pub removed: Hsla,
    /// Behind the part of such a line that differs.
    pub added_more: Hsla,
    pub removed_more: Hsla,
    pub selected: Hsla,
    /// The labels of pictures and of sessions that are put aside.
    pub violet: Hsla,
    pub keyword: Hsla,
    pub string: Hsla,
    pub number: Hsla,
    /// Names of types and of what is called, in code.
    pub kind: Hsla,
    pub call: Hsla,
}

/// The ring around what the keys are at.
pub fn ring(color: Hsla) -> Vec<gpui::BoxShadow> {
    vec![
        gpui::BoxShadow::new(px(0.), px(0.), color)
            .spread_radius(px(2.))
            .inset(),
    ]
}

impl Look {
    pub fn dark() -> Self {
        Self {
            dark: true,
            ground: rgb(0x001b_1b1e).into(),
            side: rgb(0x0023_2327).into(),
            bar: rgb(0x0026_262a).into(),
            panel: rgb(0x001f_1f22).into(),
            field: rgb(0x0031_3136).into(),
            raised: rgb(0x0026_262b).into(),
            hover: rgb(0x0033_3339).into(),
            line: rgb(0x0038_383e).into(),
            text: rgb(0x00ed_edf0).into(),
            quiet: rgb(0x00b4_b4bb).into(),
            faint: rgb(0x008f_8f98).into(),
            accent: rgb(0x005f_a8ff).into(),
            picked: rgb(0x001f_64c4).into(),
            on_accent: rgb(0x00ff_ffff).into(),
            good: rgb(0x005f_c97b).into(),
            bad: rgb(0x00ff_7b72).into(),
            warn: rgb(0x00f5_a742).into(),
            added: rgba(0x3fb9_5f26).into(),
            removed: rgba(0xf851_4926).into(),
            added_more: rgba(0x3fb9_5f61).into(),
            removed_more: rgba(0xf851_4961).into(),
            selected: rgba(0x5fa8_ff47).into(),
            violet: rgb(0x00b3_8df5).into(),
            keyword: rgb(0x00d8_9bf0).into(),
            string: rgb(0x008f_d19e).into(),
            number: rgb(0x00f0_b777).into(),
            kind: rgb(0x007f_d1d1).into(),
            call: rgb(0x0082_b1ff).into(),
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            ground: rgb(0x00ff_ffff).into(),
            side: rgb(0x00f2_f2f6).into(),
            bar: rgb(0x00f6_f6f8).into(),
            panel: rgb(0x00fa_fafc).into(),
            field: rgb(0x00e9_e9ee).into(),
            raised: rgb(0x00f5_f5f7).into(),
            hover: rgb(0x00e8_e8ed).into(),
            line: rgb(0x00e3_e3e8).into(),
            text: rgb(0x001d_1d1f).into(),
            quiet: rgb(0x003a_3a3c).into(),
            faint: rgb(0x006e_6e73).into(),
            accent: rgb(0x0000_66cc).into(),
            picked: rgb(0x000a_63ce).into(),
            on_accent: rgb(0x00ff_ffff).into(),
            good: rgb(0x001f_7a3a).into(),
            bad: rgb(0x00d9_3025).into(),
            warn: rgb(0x00b2_5e00).into(),
            added: rgba(0x1f9d_4a1f).into(),
            removed: rgba(0xd930_251a).into(),
            added_more: rgba(0x1f9d_4a59).into(),
            removed_more: rgba(0xd930_254d).into(),
            selected: rgba(0x0066_cc33).into(),
            violet: rgb(0x007f_52c8).into(),
            keyword: rgb(0x009b_2393).into(),
            string: rgb(0x001f_7a3a).into(),
            number: rgb(0x009a_5b00).into(),
            kind: rgb(0x000b_7a7a).into(),
            call: rgb(0x0024_59c4).into(),
        }
    }

    /// Blue and orange in place of green and red.
    pub fn without_red_and_green(mut self) -> Self {
        let (blue, orange) = if self.dark {
            (0x6c_b6ff, 0xff_a657)
        } else {
            (0x0b_5cad, 0xa8_4a00)
        };
        self.good = rgb(blue).into();
        self.bad = rgb(orange).into();
        self.added = Hsla {
            a: 0.13,
            ..self.good
        };
        self.removed = Hsla {
            a: 0.13,
            ..self.bad
        };
        self.added_more = Hsla {
            a: 0.36,
            ..self.good
        };
        self.removed_more = Hsla {
            a: 0.36,
            ..self.bad
        };
        self.string = self.good;
        self
    }

    /// What lies behind marked text, in a box and out of one.
    pub fn marked(&self) -> Hsla {
        self.accent.opacity(0.4)
    }

    /// Has the text views and the selection go by it.
    pub fn install(&self, cx: &mut App) {
        // Its theme writes over ours, which is set after it.
        crate::parts::dress(self, cx);
        let theme = Theme::global_mut(cx);
        theme.appearance = if self.dark {
            ThemeAppearance::Dark
        } else {
            ThemeAppearance::Light
        };
        let mut c = if self.dark {
            ColorTokens::dark()
        } else {
            ColorTokens::light()
        };
        c.background = self.ground;
        c.foreground = self.text;
        c.surface = self.ground;
        c.surface_foreground = self.text;
        c.primary = self.accent;
        c.primary_foreground = self.on_accent;
        c.muted = self.raised;
        c.muted_foreground = self.faint;
        // Boxes mark their text with this one, thinned to 40%.
        c.accent = self.accent;
        c.accent_foreground = self.text;
        c.border = self.line;
        c.input = self.line;
        c.ring = self.accent;
        c.selection = self.marked();
        theme.tokens.colors = c;
        // Each blink draws the whole window, which nobody looks at after a while.
        theme.cursor_blink = CursorBlink::blinking(BLINK).with_idle_timeout(BLINKS);
        theme.tokens.typography.sans = SANS.into();
        theme.tokens.typography.mono = MONO.into();
        let style = TextViewStyle::from_theme(&Theme::global(cx))
            .with_code_background(self.raised)
            .with_inline_code(HighlightStyle {
                background_color: Some(self.raised),
                ..HighlightStyle::default()
            })
            .with_link(self.accent);
        // The button that copies it has room of its own, also in a narrow window.
        let mut block = style.code_block().clone();
        block.padding.right = Some(px(40.).into());
        let style = style.with_code_block(block);
        let look = *self;
        TextViewDefaults::new()
            .with_style(style)
            .with_code_block_highlighter(move |b| look.paint(b))
            .install(cx);
    }

    fn paint(&self, b: &CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> {
        let (lang, code) = (b.lang().unwrap_or_default(), b.code());
        let lang = if lang.is_empty() { guess(&code) } else { &lang };
        self.paint_code(lang, &code)
    }

    /// The colors of a piece of code.
    pub fn paint_code(&self, lang: &str, code: &str) -> Vec<(Range<usize>, HighlightStyle)> {
        self.paint_pieces(highlight(lang, code))
    }

    /// The colors of pieces of code that follow each other.
    pub fn paint_pieces(&self, pieces: Vec<(Token, &str)>) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut at = 0;
        let looks = pieces.into_iter().filter_map(|(token, t)| {
            let from = at;
            at += t.len();
            Some((from..at, HighlightStyle::color(self.of_token(token)?)))
        });
        looks.collect()
    }

    /// The color of a piece of code, where it has one of its own.
    pub const fn of_token(&self, token: Token) -> Option<Hsla> {
        Some(match token {
            Token::Plain => return None,
            Token::Word => self.keyword,
            Token::Text => self.string,
            Token::Number => self.number,
            Token::Comment => self.faint,
            Token::Type => self.kind,
            Token::Call => self.call,
        })
    }
}

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[$((
            concat!("icons/", $name, ".svg"),
            include_bytes!(concat!("../icons/", $name, ".svg")),
        )),*];
    };
}

icons!(
    "archive",
    "arrow-up",
    "bot",
    "check",
    "chevron-down",
    "chevron-left",
    "chevron-right",
    "comment",
    "copy",
    "diff",
    "external",
    "file",
    "folder",
    "gear",
    "inbox",
    "machine",
    "more",
    "note",
    "panel",
    "panel-right",
    "pause",
    "pen",
    "pin",
    "pill",
    "play",
    "plus",
    "pull",
    "search",
    "session",
    "stop",
    "terminal",
    "trash",
    "upload",
    "warning",
    "x",
);

/// The pictures that are part of the program.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let found = ICONS.iter().find(|(p, _)| *p == path);
        if found.is_none() {
            return kb_app::assets::Assets.load(path);
        }
        Ok(found.map(|(_, data)| Cow::Borrowed(*data)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let there = ICONS.iter().filter(|(p, _)| p.starts_with(path));
        Ok(there.map(|(p, _)| SharedString::from(*p)).collect())
    }
}

/// The fonts that are part of the program.
pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    [
        include_bytes!("../fonts/Inter-Regular.otf").as_slice(),
        include_bytes!("../fonts/Inter-Italic.otf"),
        include_bytes!("../fonts/Inter-Medium.otf"),
        include_bytes!("../fonts/Inter-SemiBold.otf"),
        include_bytes!("../fonts/Inter-Bold.otf"),
        include_bytes!("../fonts/JetBrainsMono-Regular.ttf"),
        include_bytes!("../fonts/JetBrainsMono-Bold.ttf"),
    ]
    .map(Cow::Borrowed)
    .to_vec()
}
