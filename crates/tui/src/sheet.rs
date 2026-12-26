//! The shaded part of the window that takes what is typed, with a line at its left.

use std::ops::Range;

use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::Color;

use crate::line::{Ground, Look};
use crate::theme::Theme;

/// The columns that its edge takes, before what stands in it.
pub(crate) const EDGE: usize = 2;

/// Draws one over all of `area`. With `airy` its first and its last row are only half of it. What
/// stood there goes.
pub(crate) fn draw(buf: &mut Buffer, area: Rect, theme: &Theme, side: Look, airy: bool) {
    let (whole, half) = (theme.ground(Ground::Sheet), theme.half(Ground::Sheet));
    for y in area.top()..area.bottom() {
        let (edge, fill) = match (y == area.top(), y + 1 == area.bottom()) {
            (true, _) if airy => ("╻", Some("▄")),
            (_, true) if airy => ("╹", Some("▀")),
            _ => ("┃", None),
        };
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            cell.reset();
            if x == area.left() {
                cell.set_symbol(edge).set_style(theme.style(side));
            } else if let (Some(fill), Some(style)) = (fill, half) {
                cell.set_symbol(fill).set_style(style);
            } else if let (None, Some(style)) = (fill, whole) {
                cell.set_style(style);
            }
        }
    }
}

/// Puts something else behind row `y` of a sheet. What isn't the sheet's own has a margin of it.
pub(crate) fn behind(buf: &mut Buffer, area: Rect, y: u16, theme: &Theme, g: Ground) {
    let color = match g {
        Ground::None | Ground::Sheet => return,
        Ground::Well => Some(Color::Reset),
        g => theme.ground(g).and_then(|s| s.bg),
    };
    let from = if g == Ground::Chosen { 1 } else { EDGE as u16 };
    let to = area.right() - u16::from(g != Ground::Chosen);
    for x in area.left() + from..to {
        if let Some(c) = color {
            buf[(x, y)].bg = c;
        }
    }
}

/// Shades some rows of the columns of `area` for what is typed there, with half a row more over and
/// under them where the window is `airy`.
pub(crate) fn shade(buf: &mut Buffer, area: Rect, rows: Range<usize>, theme: &Theme, airy: bool) {
    let (whole, half) = (theme.ground(Ground::Sheet), theme.half(Ground::Sheet));
    let (Some(whole), Some(half)) = (whole, half) else {
        return;
    };
    for x in area.left()..area.right() {
        for y in rows.clone() {
            buf[(x, y as u16)].set_style(whole);
        }
        if airy {
            for (y, fill) in [(rows.start - 1, "▄"), (rows.end, "▀")] {
                buf[(x, y as u16)].set_symbol(fill).set_style(half);
            }
        }
    }
}
