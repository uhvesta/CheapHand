//! Takes what looks like a key out of text that may end up in a bug report.

/// How the keys that turn up in logs begin.
const SECRETS: [&str; 11] = [
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "sk-",
    "Bearer ",
    "xox",
    "AKIA",
    "eyJ",
];

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

pub(crate) fn without_secrets(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let begins = !out.ends_with(word);
        if let Some(s) = SECRETS.iter().find(|s| begins && rest.starts_with(**s)) {
            let more = rest[s.len()..].find(|c| !(word(c) || c == '-' || c == '.'));
            let end = more.map_or(rest.len(), |n| s.len() + n);
            // Short ones are words.
            out.push_str(if end >= 16 {
                "[left out]"
            } else {
                &rest[..end]
            });
            rest = &rest[end..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_left_out() {
        let text =
            "token ghp_abcdefghijklmnop1234 and Bearer abc.def-ghijklmnop é, sk-1, risk-averse";
        assert_eq!(
            without_secrets(text),
            "token [left out] and [left out] é, sk-1, risk-averse"
        );
    }
}
