//! What was said, while nobody looks at it. It takes a tenth of the room then, more or less.

use std::fmt;
use std::io::{Read, Write};
use std::ops::{Deref, DerefMut};
use std::sync::OnceLock;

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;

use crate::transcript::Item;

/// A text as small as it gets without taking long.
#[derive(Clone, PartialEq, Eq)]
pub struct Pressed(Box<[u8]>);

impl Pressed {
    /// `None` where it can't be done, so the text has to stay as it is.
    pub fn of(text: &str) -> Option<Self> {
        let mut to = DeflateEncoder::new(Vec::new(), Compression::fast());
        to.write_all(text.as_bytes()).ok()?;
        Some(Self(to.finish().ok()?.into()))
    }

    /// The text again.
    ///
    /// # Panics
    /// Never: nothing else makes one, and it stays in memory.
    pub fn text(&self) -> String {
        let mut text = String::new();
        let mut from = DeflateDecoder::new(&*self.0);
        from.read_to_string(&mut text).expect("what was pressed");
        text
    }
}

impl fmt::Debug for Pressed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Pressed({} bytes)", self.0.len())
    }
}

/// A conversation, which is pressed while its session rests. Whoever looks at it finds it as it was.
#[derive(Debug, Default)]
pub(crate) struct Items {
    open: OnceLock<Vec<Item>>,
    pressed: Option<Pressed>,
}

/// Less isn't worth the while.
const SMALL: usize = 16 * 1024;

impl Items {
    pub fn press(&mut self) {
        if self.pressed.is_none()
            && let Some(all) = self.open.get()
            && let Ok(text) = serde_json::to_string(all)
            && text.len() > SMALL
        {
            self.pressed = Pressed::of(&text);
        }
        if self.pressed.is_some() {
            self.open.take();
        }
    }
}

impl From<Vec<Item>> for Items {
    fn from(all: Vec<Item>) -> Self {
        Self {
            open: all.into(),
            pressed: None,
        }
    }
}

impl Deref for Items {
    type Target = Vec<Item>;

    fn deref(&self) -> &Vec<Item> {
        self.open.get_or_init(|| match &self.pressed {
            Some(p) => serde_json::from_str(&p.text()).expect("what was pressed"),
            None => Vec::new(),
        })
    }
}

impl DerefMut for Items {
    fn deref_mut(&mut self) -> &mut Vec<Item> {
        let _ = &**self;
        self.pressed = None;
        self.open.get_mut().expect("it was just opened")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::transcript::ToolCall;

    #[test]
    fn a_conversation_that_was_pressed_is_as_it_was() {
        let calls = vec![ToolCall {
            id: "1".into(),
            name: "bash".into(),
            arguments: json!({"command": "ls", "z": 1, "a": [null, 1.5]}),
        }];
        let mut said = vec![
            Item::User {
                text: "look\0 \u{1F980}".into(),
                files: vec![json!({"type": "blob", "data": "x"})],
            },
            Item::Assistant {
                text: String::new(),
                calls,
            },
        ];
        said.extend((0..2000).map(|n| Item::Tool {
            call: "1".into(),
            text: format!("line {n} of what came of it"),
        }));
        let mut items = Items::from(said.clone());
        for _ in 0..2 {
            items.press();
            assert!(items.open.get().is_none());
            assert!(items.pressed.as_ref().unwrap().0.len() < 20_000);
            assert_eq!(*items, said);
        }
        items.pop();
        assert!(items.pressed.is_none());
        items.press();
        assert_eq!(items.len(), said.len() - 1);
    }
}
