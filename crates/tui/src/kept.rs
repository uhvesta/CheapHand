//! Compares windows with those that are kept in a file. After a change that is meant,
//! `UPDATE_SCREENS=1 cargo test -p cheaphand-tui` writes those files anew; read their diff before
//! you commit them.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Mutex;

use ratatui_core::buffer::Buffer;

use crate::line::width_of;

const MARK: &str = "=== ";

/// The rows of a window as text.
pub(crate) fn rows(b: &Buffer) -> Vec<String> {
    (0..b.area.height)
        .map(|y| {
            let mut row = String::new();
            let mut skip = 0;
            for x in 0..b.area.width {
                let c = b[(x, y)].symbol();
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                skip = width_of(c).saturating_sub(1);
                row.push_str(c);
            }
            row.trim_end().to_owned()
        })
        .collect()
}

/// Compares a window with the one of this name in `kept`, which is the text of `file` in `src`.
pub(crate) fn check(file: &'static str, kept: &str, name: &str, now: &str) {
    if std::env::var_os("UPDATE_SCREENS").is_some() {
        return update(file, name, now);
    }
    let parts = kept.split(MARK).filter_map(|p| p.split_once('\n'));
    let was = { parts }.find(|p| p.0 == name).map_or("", |p| p.1);
    let was = was.trim_end_matches('\n');
    assert!(
        was == now,
        "the window {name:?} is another one now.\n--- it was\n{was}\n--- it is\n{now}"
    );
}

fn update(file: &'static str, name: &str, now: &str) {
    static ALL: Mutex<BTreeMap<&str, BTreeMap<String, String>>> = Mutex::new(BTreeMap::new());
    let mut held = ALL.lock().unwrap();
    let all = held.entry(file).or_default();
    all.insert(name.to_owned(), now.trim_end_matches('\n').to_owned());
    let mut out = String::new();
    for (n, t) in &*all {
        let _ = writeln!(out, "{MARK}{n}\n{t}\n");
    }
    let path = format!("{}/src/{file}", env!("CARGO_MANIFEST_DIR"));
    std::fs::write(path, out).unwrap();
}
