/// Whether `s` fits `pattern`, in which `*` stands for any text.
pub(crate) fn fits(pattern: &str, s: &str) -> bool {
    let Some((head, rest)) = pattern.split_once('*') else {
        return pattern == s;
    };
    let Some(mut left) = s.strip_prefix(head) else {
        return false;
    };
    let mut parts: Vec<&str> = rest.split('*').collect();
    let last = parts.pop().unwrap_or_default();
    for p in parts {
        let Some(at) = left.find(p) else { return false };
        left = &left[at + p.len()..];
    }
    left.ends_with(last)
}

#[cfg(test)]
mod tests {
    use super::fits;

    #[test]
    fn a_star_stands_for_any_text() {
        for (p, s) in [
            ("a", "a"),
            ("a*", "a"),
            ("a*", "abc"),
            ("*c", "abc"),
            ("a*b*c", "a-b-b-c"),
            ("*", ""),
            ("a**", "ab"),
        ] {
            assert!(fits(p, s), "{p} {s}");
        }
        for (p, s) in [
            ("a", "ab"),
            ("a*c", "ab"),
            ("a*b*c", "a-c"),
            ("ab*ba", "aba"),
            ("", "x"),
        ] {
            assert!(!fits(p, s), "{p} {s}");
        }
    }
}
