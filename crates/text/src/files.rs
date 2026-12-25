//! Picking a file by a part of its path.

/// The paths that go with what was typed, the best first: the name begins with it, holds it, the
/// path holds it, or its letters come in that order.
pub fn match_files<'a>(files: &'a [String], typed: &str, most: usize) -> Vec<&'a str> {
    let want = typed.to_lowercase();
    let rank = |f: &'a String| {
        let path = f.to_lowercase();
        let name = path.rsplit('/').next().unwrap_or_default();
        let r = if name.starts_with(&want) {
            0
        } else if name.contains(&want) {
            1
        } else if path.contains(&want) {
            2
        } else if in_order(&path, &want) {
            3
        } else {
            return None;
        };
        Some(((r, f.len()), f.as_str()))
    };
    let mut found: Vec<_> = files.iter().filter_map(rank).collect();
    found.sort_by_key(|x| x.0);
    found.into_iter().take(most).map(|x| x.1).collect()
}

/// Whether the letters of `want` come in `s` one after the other.
fn in_order(s: &str, want: &str) -> bool {
    let mut left = s.chars();
    want.chars().all(|w| left.any(|c| c == w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_found_by_name_then_by_path_then_by_letters() {
        let files = [
            "src/cart.py",
            "docs/art.md",
            "art/readme.md",
            "src/a/really/thing.py",
            "README.md",
        ]
        .map(str::to_owned);
        assert_eq!(
            match_files(&files, "art", 9),
            [
                "docs/art.md",
                "src/cart.py",
                "art/readme.md",
                "src/a/really/thing.py"
            ]
        );
        assert_eq!(
            match_files(&files, "READ", 9),
            ["README.md", "art/readme.md"]
        );
        assert_eq!(match_files(&files, "", 2), ["README.md", "src/cart.py"]);
        assert!(match_files(&files, "zz", 9).is_empty());
    }
}
