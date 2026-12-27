//! What the user has said yes to of another program's setup: a sum for each thing, in `used.json` of
//! cheaphand's own folder. Nothing of what those files say stands there.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::Tool;
use crate::config::{Config, ConfigError, hold, make_home, read_object, write_whole};
use crate::json::Json;

/// Most that is kept for one program. The oldest go first.
const MOST: usize = 5000;

fn book(home: &Path) -> PathBuf {
    home.join("used.json")
}

/// Without a book that can be read, the user has said yes to nothing.
pub(super) fn seen(home: &Path, tool: Tool) -> HashSet<String> {
    let all = read_object(&book(home)).ok().flatten().unwrap_or_default();
    { Value::Object(all).texts(tool.name()).into_iter() }.collect()
}

/// Forgets what the user said yes to of `tool`, if the settings still say that it isn't used.
pub(super) fn forget(c: &Config, tool: Tool) {
    if !seen(&c.home, tool).is_empty() && c.read_again().is_ok_and(|c| !c.uses.contains(&tool)) {
        // The next session tries again.
        let _ = note(&c.home, tool, None);
    }
}

/// Adds `sums` to what was seen before, or with none forgets all of it.
pub(super) fn note(home: &Path, tool: Tool, sums: Option<&[String]>) -> Result<(), ConfigError> {
    make_home(home);
    let _held = hold(home);
    let path = book(home);
    let mut all = read_object(&path).ok().flatten().unwrap_or_default();
    let had = Value::Object(all.clone()).texts(tool.name());
    match sums {
        None => drop(all.shift_remove(tool.name())),
        Some(new) => {
            let mut list: Vec<_> = had.into_iter().filter(|s| !new.contains(s)).collect();
            list.extend(new.iter().cloned());
            list.drain(..list.len().saturating_sub(MOST));
            all.insert(tool.name().to_owned(), json!(list));
        }
    }
    write_whole(&path, &Value::Object(all).to_string())
        .map_err(|source| ConfigError::Write { path, source })
}
