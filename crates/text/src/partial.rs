//! Reads the arguments of a tool call while they still stream in: JSON that ends anywhere, also in
//! the middle of an escape. Each piece is read once, however long the whole gets.

/// A text in the arguments, as far as it is there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Said {
    /// Where it stands, such as `path` or `edits.0.new`.
    pub at: String,
    pub text: String,
    /// Whether that is all of it.
    pub whole: bool,
}

/// What a call puts into a file, as far as it is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece<'a> {
    /// The text that it stands in for, or nothing if it is the whole file.
    pub old: Option<&'a str>,
    pub new: &'a str,
    pub whole: bool,
}

#[derive(Debug)]
enum Frame {
    Object { key: String, wants_key: bool },
    Array { at: usize },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Escape {
    #[default]
    None,
    /// After a backslash.
    Begun,
    /// In `\uXXXX`: the digits so far and what they make.
    Code { digits: u8, value: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum In {
    Nothing,
    Key,
    Text,
}

#[derive(Debug)]
pub struct Partial {
    said: Vec<Said>,
    frames: Vec<Frame>,
    inside: In,
    escape: Escape,
    /// The first half of a character that takes two codes.
    half: Option<u32>,
}

impl Default for Partial {
    fn default() -> Self {
        Self {
            said: Vec::new(),
            frames: Vec::new(),
            inside: In::Nothing,
            escape: Escape::None,
            half: None,
        }
    }
}

const PATH: [&str; 3] = ["path", "file_path", "file"];
const OLD: [&str; 4] = ["old", "oldText", "old_string", "old_str"];
const NEW: [&str; 4] = ["new", "newText", "new_string", "new_str"];
const TEXT: [&str; 3] = ["content", "text", "file_text"];

impl Partial {
    pub fn feed(&mut self, piece: &str) {
        for c in piece.chars() {
            match self.inside {
                In::Nothing => self.between(c),
                In::Key | In::Text => self.within(c),
            }
        }
    }

    /// The text that stands there, as far as it came.
    pub fn get(&self, at: &str) -> Option<&Said> {
        self.said.iter().rev().find(|s| s.at == at)
    }

    pub fn all(&self) -> &[Said] {
        &self.said
    }

    fn either(&self, under: &str, keys: &[&str]) -> Option<&Said> {
        let fits = |s: &&Said| {
            let name = s.at.strip_prefix(under);
            name.is_some_and(|n| keys.contains(&n))
        };
        self.said.iter().find(fits)
    }

    /// The file that the call is about, once its name is all there.
    pub fn path(&self) -> Option<&str> {
        let s = self.either("", &PATH).filter(|s| s.whole)?;
        Some(s.text.as_str())
    }

    /// What it writes: the whole file for `write`, and for `edit` each replacement whose old text
    /// is all there.
    pub fn writes(&self, tool: &str) -> Vec<Piece<'_>> {
        if tool == "write" {
            let text = self.either("", &TEXT).into_iter();
            return text
                .map(|s| Piece {
                    old: None,
                    new: &s.text,
                    whole: s.whole,
                })
                .collect();
        }
        if tool != "edit" {
            return Vec::new();
        }
        let one = |under: &str| {
            let old = self.either(under, &OLD).filter(|s| s.whole)?;
            let new = self.either(under, &NEW);
            Some(Piece {
                old: Some(&old.text),
                new: new.map_or("", |s| &s.text),
                whole: new.is_some_and(|s| s.whole),
            })
        };
        let mut out: Vec<_> = one("").or_else(|| one("edits.")).into_iter().collect();
        out.extend(
            (0..)
                .map_while(|i| {
                    let under = format!("edits.{i}.");
                    let there = self.said.iter().any(|s| s.at.starts_with(&under));
                    there.then(|| one(&under))
                })
                .flatten(),
        );
        out
    }

    /// Between the texts.
    fn between(&mut self, c: char) {
        match c {
            '{' => self.frames.push(Frame::Object {
                key: String::new(),
                wants_key: true,
            }),
            '[' => self.frames.push(Frame::Array { at: 0 }),
            '}' | ']' => {
                self.frames.pop();
            }
            ':' => {
                if let Some(Frame::Object { wants_key, .. }) = self.frames.last_mut() {
                    *wants_key = false;
                }
            }
            ',' => match self.frames.last_mut() {
                Some(Frame::Object { wants_key, .. }) => *wants_key = true,
                Some(Frame::Array { at }) => *at += 1,
                None => {}
            },
            '"' => {
                if let Some(Frame::Object {
                    key,
                    wants_key: true,
                }) = self.frames.last_mut()
                {
                    key.clear();
                    self.inside = In::Key;
                } else {
                    let names = self.frames.iter().map(|f| match f {
                        Frame::Object { key, .. } => key.clone(),
                        Frame::Array { at } => at.to_string(),
                    });
                    self.said.push(Said {
                        at: names.collect::<Vec<_>>().join("."),
                        ..Said::default()
                    });
                    self.inside = In::Text;
                }
            }
            _ => {}
        }
    }

    /// In a text or a name.
    fn within(&mut self, c: char) {
        match self.escape {
            Escape::None => match c {
                '\\' => self.escape = Escape::Begun,
                '"' => {
                    self.no_half();
                    if self.inside == In::Text
                        && let Some(s) = self.said.last_mut()
                    {
                        s.whole = true;
                    }
                    self.inside = In::Nothing;
                }
                c => {
                    self.no_half();
                    self.put(c);
                }
            },
            Escape::Begun => {
                self.escape = Escape::None;
                let c = match c {
                    'u' => {
                        self.escape = Escape::Code {
                            digits: 0,
                            value: 0,
                        };
                        return;
                    }
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    c => c,
                };
                self.no_half();
                self.put(c);
            }
            Escape::Code { digits, value } => {
                let value = value * 16 + c.to_digit(16).unwrap_or(0);
                if digits < 3 {
                    self.escape = Escape::Code {
                        digits: digits + 1,
                        value,
                    };
                    return;
                }
                self.escape = Escape::None;
                self.code(value);
            }
        }
    }

    fn code(&mut self, value: u32) {
        match (self.half.take(), value) {
            (Some(high), 0xdc00..0xe000) => {
                let c = 0x1_0000 + ((high - 0xd800) << 10) + (value - 0xdc00);
                self.put(char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER));
            }
            (left, value) => {
                if left.is_some() {
                    self.put(char::REPLACEMENT_CHARACTER);
                }
                if (0xd800..0xdc00).contains(&value) {
                    self.half = Some(value);
                } else {
                    self.put(char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER));
                }
            }
        }
    }

    /// The second half of a character didn't come.
    fn no_half(&mut self) {
        if self.half.take().is_some() {
            self.put(char::REPLACEMENT_CHARACTER);
        }
    }

    fn put(&mut self, c: char) {
        match (self.inside, self.frames.last_mut()) {
            (In::Key, Some(Frame::Object { key, .. })) => key.push(c),
            (In::Text, _) => {
                if let Some(s) = self.said.last_mut() {
                    s.text.push(c);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(pieces: &[&str]) -> Partial {
        let mut p = Partial::default();
        for piece in pieces {
            p.feed(piece);
        }
        p
    }

    #[test]
    fn a_file_comes_in() {
        let mut p = read(&["{\"pa", "th\": \"src/"]);
        assert_eq!(p.path(), None);
        p.feed("a.rs\", \"content\": \"fn a() {\\n  \\\"x");
        assert_eq!(p.path(), Some("src/a.rs"));
        let writes = p.writes("write");
        assert_eq!(writes[0].new, "fn a() {\n  \"x");
        assert!(!writes[0].whole && writes[0].old.is_none());
        p.feed("\\\"\\n}\"}");
        let writes = p.writes("write");
        assert_eq!(writes[0].new, "fn a() {\n  \"x\"\n}");
        assert!(writes[0].whole);
    }

    #[test]
    fn an_escape_is_cut_anywhere() {
        let text = r#"{"content":"a\\\"\/\n\u00e9\ud83d\ude00\t\ud83d!é😀\ude00\ud83d"}"#;
        let want = "a\\\"/\n\u{e9}\u{1f600}\t\u{fffd}!é😀\u{fffd}\u{fffd}";
        for (cut, _) in text.char_indices() {
            let p = read(&[&text[..cut], &text[cut..]]);
            assert_eq!(p.get("content").unwrap().text, want, "cut at {cut}");
        }
        // Whatever shows on the way is the beginning of what comes out, but for halves.
        let mut p = Partial::default();
        for c in text.chars() {
            p.feed(c.encode_utf8(&mut [0; 4]));
            let so_far = p.get("content").map_or("", |s| s.text.as_str());
            assert!(want.starts_with(so_far), "{so_far:?}");
        }
        assert!(p.get("content").unwrap().whole);
    }

    #[test]
    fn one_letter_at_a_time_is_the_same() {
        let text = r#" { "path" : "a", "edits": [ {"old": "x", "new": "y{[,:"}, {"old":"p\u0041", "new":""} ], "n": [1, {"a": null}, "z"], "deep": {"er": {"k\n": "v"}} } "#;
        let at_once = read(&[text]);
        let mut p = Partial::default();
        for c in text.chars() {
            p.feed(c.encode_utf8(&mut [0; 4]));
        }
        assert_eq!(p.all(), at_once.all());
        let edits = p.writes("edit");
        assert_eq!(edits.len(), 2);
        assert_eq!((edits[0].old, edits[0].new), (Some("x"), "y{[,:"));
        assert_eq!((edits[1].old, edits[1].new), (Some("pA"), ""));
        assert!(edits[1].whole);
        assert_eq!(p.get("n.2").unwrap().text, "z");
        assert_eq!(p.get("deep.er.k\n").unwrap().text, "v");
    }

    #[test]
    fn an_edit_shows_once_its_place_is_known() {
        let mut p = read(&[r#"{"path":"a","edits":[{"old":"on"#]);
        assert!(p.writes("edit").is_empty());
        p.feed(r#"e","new":"tw"#);
        let writes = p.writes("edit");
        assert_eq!((writes[0].old, writes[0].new), (Some("one"), "tw"));
        assert!(!writes[0].whole);
        // Small models leave the list away or name things their own way.
        for text in [
            r#"{"file_path":"a","old_string":"one","new_string":"two"}"#,
            r#"{"path":"a","edits":{"oldText":"one","newText":"two"}}"#,
        ] {
            let p = read(&[text]);
            let writes = p.writes("edit");
            assert_eq!((writes[0].old, writes[0].new), (Some("one"), "two"));
            assert_eq!(p.path(), Some("a"));
        }
        assert!(read(&[r#"{"command":"ls"}"#]).writes("bash").is_empty());
    }

    #[test]
    fn what_is_no_json_does_no_harm() {
        for text in [
            "",
            "}}]]",
            "\"a",
            "{{\"\"\"",
            "[,,\"\\uzzzz",
            "{\"a\" \"b\"",
        ] {
            read(&[text]).writes("edit");
        }
    }
}
