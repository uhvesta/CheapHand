//! A session of which only the end is here, until the window is scrolled up.

use cheaphand_protocol::Earlier;

use super::*;

/// Turns of different heights, the last one as `turn 400`.
fn turn(i: usize) -> Vec<Event> {
    let lines = "A line.\n\n".repeat(i % 5 + 1);
    vec![
        Event::User {
            text: format!("turn {i}"),
        },
        Event::Answer {
            text: format!("{lines}end {i}"),
        },
    ]
}

struct Long {
    t: T,
    /// The pages that were asked for, and wait for an answer.
    asks: Vec<Ask>,
    pages: usize,
}

impl Long {
    fn new() -> Self {
        let mut t = T::new();
        t.s.chat.open("long");
        for e in t.s.effects() {
            if let Effect::Ask(a @ Ask::Open(_)) = e {
                let v = json!({"session": S, "before": 780});
                t.s.chat.answered(a, Ok(v));
            }
        }
        t.all((390..=400).flat_map(turn));
        t.s.effects();
        let mut l = Self {
            t,
            asks: Vec::new(),
            pages: 0,
        };
        l.draw();
        l
    }

    /// What the window shows, with whatever it asks for on its way.
    fn draw(&mut self) -> Vec<String> {
        let rows = self.t.rows();
        let asks = self.t.s.effects().into_iter().filter_map(|e| match e {
            Effect::Ask(a @ Ask::Earlier { .. }) => Some(a),
            _ => None,
        });
        self.asks.extend(asks);
        rows
    }

    /// The server answers. `false` where there is nothing to answer.
    fn answer(&mut self) -> bool {
        let Some(a) = self.asks.pop() else {
            return false;
        };
        let Ask::Earlier { before, .. } = a else {
            unreachable!()
        };
        let from = before.saturating_sub(40);
        let all = (from / 2..before / 2).flat_map(|i| turn(i as usize));
        let all: Vec<_> = all.map(Happened::from).collect();
        let page = serde_json::from_str(&Earlier::text(&all, from)).unwrap();
        self.t.s.chat.answered(a, Ok(page));
        self.pages += 1;
        true
    }

    fn key(&mut self, code: KeyCode, m: KeyModifiers) {
        self.t.s.key(KeyEvent::new(code, m));
    }
}

/// The turns that end in view, from the top.
fn ends(rows: &[String]) -> Vec<usize> {
    let all = rows.iter().filter_map(|r| r.trim().strip_prefix("end "));
    all.filter_map(|n| n.parse().ok()).collect()
}

#[test]
fn a_page_that_comes_moves_nothing() {
    let mut l = Long::new();
    for i in 0..260 {
        // The answer comes a while after the page was asked for.
        l.key(KeyCode::PageUp, KeyModifiers::NONE);
        let before = l.draw();
        if l.answer() {
            assert_eq!(l.draw(), before, "after {i} pages");
        }
        let all = ends(&before);
        assert!(all.is_sorted_by(|a, b| a + 1 == *b), "{all:?}");
    }
    assert_eq!(l.pages, 20);
    assert!(l.t.s.chat.entries.len() > 800 && !l.t.s.chat.is_part());
    assert_eq!(ends(&l.draw()).first(), Some(&0));
}

#[test]
fn a_page_is_asked_for_long_before_it_is_needed() {
    let mut l = Long::new();
    // What is there fills some windows, and yet more is on its way at once.
    assert_eq!(l.asks.len(), 1);
    let mut waited = 0;
    for _ in 0..150 {
        l.answer();
        let before = l.draw();
        l.key(KeyCode::PageUp, KeyModifiers::NONE);
        waited += usize::from(l.draw() == before && l.t.s.chat.is_part());
    }
    assert_eq!(waited, 0);
}

#[test]
fn the_begin_is_a_key_away() {
    let mut l = Long::new();
    l.key(KeyCode::Home, KeyModifiers::CONTROL);
    l.draw();
    while l.answer() {
        l.draw();
    }
    assert_eq!(ends(&l.draw()).first(), Some(&0));
    l.key(KeyCode::End, KeyModifiers::CONTROL);
    assert_eq!(ends(&l.draw()).last(), Some(&400));
}

#[test]
fn what_is_being_selected_stays_so() {
    let mut l = Long::new();
    let mouse = |l: &mut Long, kind, column, row| {
        l.t.s.mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
    };
    let at = l.t.row_with("end 399");
    mouse(&mut l, MouseEventKind::Down(MouseButton::Left), 2, at);
    mouse(&mut l, MouseEventKind::Drag(MouseButton::Left), 71, at);
    assert!(l.answer());
    l.draw();
    mouse(&mut l, MouseEventKind::Up(MouseButton::Left), 71, at);
    let copied = l.t.s.effects().into_iter().find_map(|e| match e {
        Effect::Copy(t) => Some(t),
        _ => None,
    });
    assert_eq!(copied.as_deref(), Some("end 399"));
}
