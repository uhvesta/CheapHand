//! Picking a file by a part of its path.

/// The paths that go with what was typed, the best first: the name begins with it, holds it, the
/// path holds it, or its letters come in that order.
pub fn match_files<'a>(files: &'a [String], typed: &str, most: usize) -> Vec<&'a str> {
    let want = typed.to_lowercase();
    let mut path = String::new();
    let rank = |(i, f): (usize, &String)| {
        path.clear();
        if f.is_ascii() {
            path.push_str(f);
            path.make_ascii_lowercase();
        } else {
            path = f.to_lowercase();
        }
        // Nothing else fits where this doesn't, and most files go by it.
        if !in_order(&path, &want) {
            return None;
        }
        let name = path.rsplit('/').next().unwrap_or_default();
        let r = if name.starts_with(&want) {
            0
        } else if name.contains(&want) {
            1
        } else if path.contains(&want) {
            2
        } else {
            3
        };
        Some((r, f.len(), i))
    };
    let mut found: Vec<_> = files.iter().enumerate().filter_map(rank).collect();
    // Only those that are shown need an order.
    if most < found.len() {
        found.select_nth_unstable(most);
        found.truncate(most);
    }
    found.sort_unstable();
    found.into_iter().map(|x| files[x.2].as_str()).collect()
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

    #[test]
    fn letters_of_other_alphabets_are_found_too() {
        let files = ["Übung/Maße.md", "übrig.txt", "a/Übel"].map(str::to_owned);
        assert_eq!(
            match_files(&files, "üb", 9),
            ["a/Übel", "übrig.txt", "Übung/Maße.md"]
        );
        assert_eq!(match_files(&files, "MAß", 9), ["Übung/Maße.md"]);
        assert_eq!(match_files(&files, "üu", 9), ["Übung/Maße.md"]);
    }

    /// It is worked out anew with every key. A build for debugging may take longer.
    #[test]
    fn a_key_in_a_large_project_costs_little() {
        let files: Vec<_> = (0..100_000)
            .map(|i| format!("src/part{}/Module{}/file{i}.rs", i % 40, i % 1999))
            .collect();
        let most = if cfg!(debug_assertions) { 500 } else { 16 };
        for typed in ["", "f", "file99", "s/m", "zz"] {
            let took = (0..5)
                .map(|_| {
                    let from = std::time::Instant::now();
                    std::hint::black_box(match_files(&files, typed, 50));
                    from.elapsed()
                })
                .min();
            let took = took.unwrap();
            println!("@{typed} among 100,000 files: {took:.1?}");
            assert!(took.as_millis() < most, "@{typed} took {took:?}");
        }
    }
}
