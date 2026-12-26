//! Pictures in a message: a word such as `@shot.png` or `@"my shot.png"` sends that file along.

use std::path::PathBuf;

const KINDS: [&str; 5] = [".png", ".jpg", ".jpeg", ".gif", ".webp"];

pub fn is_image(path: &str) -> bool {
    let p = path.to_lowercase();
    KINDS.iter().any(|k| p.len() > k.len() && p.ends_with(k))
}

/// What the end of a sentence has, which isn't part of a name before it.
const ENDS: [char; 7] = [',', '.', ';', ':', '!', '?', ')'];

/// Whether a picture's word may stand right behind `before`, and be found.
pub(crate) fn may_begin_after(before: &str) -> bool {
    let last = before.chars().next_back();
    last.is_none_or(|c| c.is_whitespace() || c == '(')
}

/// Whether one may stand right before `after`.
pub(crate) fn may_end_before(after: &str) -> bool {
    let next = after.split(char::is_whitespace).next();
    next.unwrap_or_default().trim_end_matches(ENDS).is_empty()
}

/// The pictures that `text` names, as it names them.
pub fn images_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut last = ' ';
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        let starts = c == '@' && (last.is_whitespace() || last == '(');
        last = c;
        if !starts {
            continue;
        }
        let name = if let Some(quoted) = rest.strip_prefix('"') {
            quoted.split('"').next().unwrap_or_default()
        } else {
            rest.split(char::is_whitespace)
                .next()
                .unwrap_or_default()
                .trim_end_matches(ENDS)
        };
        if is_image(name) && !out.iter().any(|o| o == name) {
            out.push(name.to_owned());
        }
    }
    out
}

/// How to write `path` in a message.
pub fn image_word(path: &str) -> String {
    if path.contains(' ') {
        format!("@\"{path}\"")
    } else {
        format!("@{path}")
    }
}

/// The same for a file that isn't sent along, only named.
pub fn file_word(path: &str) -> String {
    if path.contains(' ') {
        format!("\"{path}\"")
    } else {
        path.to_owned()
    }
}

/// The path in what a terminal pastes when a file is dropped on it: quoted, with escapes, or as a
/// URL. `None` when it isn't just the path of a picture.
pub fn dropped_image(pasted: &str) -> Option<String> {
    let t = pasted.trim();
    if t.contains('\n') || !is_image(t.trim_matches(['\'', '"'])) {
        return None;
    }
    let quoted = ['\'', '"']
        .iter()
        .find_map(|q| t.strip_prefix(*q)?.strip_suffix(*q));
    let path = if let Some(q) = quoted {
        q.to_owned()
    } else if let Some(url) = t.strip_prefix("file://") {
        url.replace("%20", " ")
    } else {
        let t = t.replace("\\ ", "\u{1}");
        if t.contains(' ') {
            return None;
        }
        t.replace('\u{1}', " ").replace('\\', "")
    };
    (path.starts_with('/') || path.starts_with("~/")).then_some(path)
}

/// The same where several pictures were dropped at once. `None` unless all are whole paths of some.
pub fn dropped_images(pasted: &str) -> Option<Vec<PathBuf>> {
    let (mut all, mut path) = (Vec::new(), String::new());
    let (mut quote, mut escaped) = (None, false);
    for c in pasted.trim().chars() {
        let plain = std::mem::take(&mut escaped);
        match c {
            '\\' if !plain && quote != Some('\'') => escaped = true,
            c if !plain && quote == Some(c) => quote = None,
            '\'' | '"' if !plain && quote.is_none() => quote = Some(c),
            c if !plain && c.is_whitespace() && quote.is_none() => {
                if !path.is_empty() {
                    all.push(std::mem::take(&mut path));
                }
            }
            // Most of what is pasted is a text, which may be long, and that is known at once.
            c if path.is_empty() && c != '/' => return None,
            c => path.push(c),
        }
        if all.last().is_some_and(|p| !is_image(p)) {
            return None;
        }
    }
    all.push(path);
    let whole = all.len() > 1 && all.iter().all(|p| is_image(p));
    whole.then(|| all.into_iter().map(Into::into).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_found_in_a_message() {
        let text = "@a.png and (see @b.jpg or @b.jpg). Mail me@c.png, @notes.txt @\"my shot.PNG\" @/x/d.webp?";
        assert_eq!(
            images_in(text),
            ["a.png", "b.jpg", "my shot.PNG", "/x/d.webp"]
        );
        assert_eq!(images_in("look at @a.png, then @a.png."), ["a.png"]);
    }

    #[test]
    fn a_dropped_file_becomes_a_word() {
        for s in [
            "/tmp/my\\ shot.png ",
            "'/tmp/my shot.png'",
            "file:///tmp/my%20shot.png",
        ] {
            assert_eq!(dropped_image(s).as_deref(), Some("/tmp/my shot.png"), "{s}");
        }
        let all = dropped_images("/tmp/my\\ shot.png '/tmp/b c.jpg' \"/tmp/d.png\"\n");
        let paths = ["/tmp/my shot.png", "/tmp/b c.jpg", "/tmp/d.png"].map(PathBuf::from);
        assert_eq!(all.unwrap(), paths);
        for s in [
            "/tmp/a.png",
            "/tmp/a.png and /tmp/b.png",
            "/tmp/a.png /tmp/b.txt",
        ] {
            assert_eq!(dropped_images(s), None, "{s}");
        }
        for s in ["see /tmp/a.png", "a.png", "/tmp/a.txt"] {
            assert_eq!(dropped_image(s), None, "{s}");
        }
    }
}
