//! Putting sessions away that an agent made and that nobody needs any more. Its engine's server does
//! most of that by itself. For the rest there is the command `cheaphand sessions archive`, which
//! leaves what it is asked for where [`crate::send_review`] does, for the server to take.

use std::fs;
use std::path::{Path, PathBuf};

use cheaphand_protocol::About;

use crate::between::{conversation_path, find_session};
use crate::config::write_whole;
use crate::spaces::losses;
use crate::store::{
    HANDED, SessionInfo, about_of, list_sessions, load_about, load_session, notes_path, now_ms,
};
use crate::text::cut;

/// Whether an agent handed this off and nobody else ever did anything with it.
pub fn is_agents_own(home: &Path, s: &SessionInfo) -> bool {
    let commented = || notes_path(home, &s.id).exists();
    // What can't be read may say otherwise.
    let untouched = || about_of(home, &s.id).is_some_and(|a| a.is_untouched());
    s.origin.how == HANDED && untouched() && !commented()
}

/// Those of `ids` and all sessions that were handed off from them or from one another in turn, as
/// long as nobody else ever did anything with them.
pub fn with_handed(home: &Path, ids: Vec<String>) -> Vec<String> {
    let mut all = list_sessions(home);
    all.retain(|s| is_agents_own(home, s));
    let mut out = ids;
    let mut at = 0;
    while let Some(id) = out.get(at).cloned() {
        let of = all.iter().filter(|s| s.origin.from == id);
        let new: Vec<_> = of
            .map(|s| s.id.clone())
            .filter(|s| !out.contains(s))
            .collect();
        out.extend(new);
        at += 1;
    }
    out
}

/// The session that this one stands under, wherever it came from.
fn stands_under(home: &Path, s: &SessionInfo) -> String {
    match load_about(home, &s.id).parent.as_str() {
        "-" => String::new(),
        "" => s.origin.from.clone(),
        p => p.to_owned(),
    }
}

/// Whether the user wrote in a session that an agent made.
fn wrote_in(home: &Path, s: &SessionInfo, a: &About) -> bool {
    // One that goes its own way says who wrote, also from before that was kept.
    let said = || fs::read_to_string(conversation_path(home, &s.id)).unwrap_or_default();
    a.wrote || s.origin.how == "agent" && said().lines().any(|l| l == "## You")
}

/// Why the agent of session `by` can't put this one away.
fn kept(home: &Path, by: &SessionInfo, s: &SessionInfo) -> Option<String> {
    let made = |s: &SessionInfo| matches!(s.origin.how.as_str(), HANDED | "agent");
    let mut above = Some(s.clone());
    while let Some(a) = above.take_if(|a| a.id != by.id) {
        if !made(&a) {
            return Some("no agent of yours made it".to_owned());
        }
        above = load_session(home, &a.origin.from).filter(|up| up.id != a.id);
    }
    if above.is_none() || s.id == by.id {
        return Some("no agent of yours made it".to_owned());
    }
    let Some(a) = about_of(home, &s.id) else {
        return Some("what the user keeps about it can't be read".to_owned());
    };
    let why = if wrote_in(home, s, &a) {
        "the user wrote in it"
    } else if a.attachments.iter().any(|a| a.review.is_some()) {
        "what it sent for review is there"
    } else if a.unread != 0 || a.says.is_some() {
        "the user hasn't read yet what it says"
    } else if !a.is_untouched() || notes_path(home, &s.id).exists() {
        "the user keeps something with it"
    } else {
        ""
    };
    if !why.is_empty() {
        return Some(why.to_owned());
    }
    // What it did in the folder of the one that made it is there to be seen.
    let lost = if by.cwd.starts_with(&s.cwd) {
        Vec::new()
    } else {
        losses(&s.cwd)
    };
    (!lost.is_empty()).then(|| format!("this isn't handed over yet: {}", lost.join("; ")))
}

/// Why the agent of session `by` can't put `id` away with all that stands under it.
pub fn why_kept(home: &Path, by: &str, id: &str) -> Option<String> {
    const NONE: &str = "no agent of yours made it";
    let all: Vec<_> = list_sessions(home)
        .into_iter()
        .map(|s| (stands_under(home, &s), s))
        .collect();
    let find = |id: &str| all.iter().map(|s| &s.1).find(|s| s.id == id);
    // A chat beside a session made none of those in the list.
    let Some(by) = find(by) else {
        return Some(NONE.to_owned());
    };
    let mut under = vec![id.to_owned()];
    let mut at = 0;
    while let Some(id) = under.get(at) {
        let Some(s) = find(id) else {
            return Some(NONE.to_owned());
        };
        if let Some(why) = kept(home, by, s) {
            let which = if at == 0 {
                String::new()
            } else {
                format!("\"{}\" under it stays: ", cut(&s.title, 60))
            };
            return Some(which + &why);
        }
        let of = all.iter().filter(|o| o.0 == *id);
        let new: Vec<_> = of
            .map(|o| o.1.id.clone())
            .filter(|o| !under.contains(o))
            .collect();
        under.extend(new);
        at += 1;
    }
    None
}

/// Has the server put `what`, a session by its id or title, away for the agent whose commands leave
/// things in `to`. What comes back says it in a line.
///
/// # Errors
/// Says to the agent why it stays.
pub fn ask_away(home: &Path, to: &Path, what: &str) -> Result<String, String> {
    let by = to.parent().and_then(|d| d.file_name());
    let by = by.map(|n| n.to_string_lossy().into_owned());
    let by = by.unwrap_or_default();
    let s = find_session(home, &by, what)?;
    let title = cut(&s.title, 60);
    if let Some(why) = why_kept(home, &by, &s.id) {
        return Err(format!("\"{title}\" stays: {why}"));
    }
    let name = format!("{}-{}.away", now_ms(), std::process::id());
    fs::create_dir_all(to)
        .and_then(|()| write_whole(&to.join(name), &s.id))
        .map_err(|e| format!("It can't be asked for: {e}"))?;
    Ok(format!(
        "\"{title}\" goes to the archive, unless it is at work."
    ))
}

/// The sessions that were asked to be put away in this folder. They aren't asked for any more.
pub fn take_away(from: &Path) -> Vec<String> {
    let files = fs::read_dir(from).into_iter().flatten().flatten();
    let files: Vec<PathBuf> = files
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "away"))
        .collect();
    let read = |p: PathBuf| {
        let id = fs::read_to_string(&p).ok()?;
        fs::remove_file(&p).ok()?;
        Some(id.trim().to_owned())
    };
    files.into_iter().filter_map(read).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Origin, save_about, save_session, session_dir};

    fn made(home: &Path, id: &str, from: &str, how: &str) {
        let s = SessionInfo {
            id: id.into(),
            title: format!("the {id}"),
            cwd: home.into(),
            origin: Origin {
                from: from.into(),
                how: how.into(),
                ..Origin::default()
            },
            ..SessionInfo::default()
        };
        save_session(home, &s).unwrap();
    }

    fn away(home: &Path, by: &str, what: &str) -> Result<String, String> {
        ask_away(home, &crate::sends_of(home, by), what)
    }

    #[test]
    fn an_agent_puts_away_what_it_made_and_nobody_touched() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path();
        made(home, "main", "", "");
        made(home, "other", "", "");
        made(home, "child", "main", HANDED);
        made(home, "below", "child", HANDED);
        assert!(away(home, "main", "the child").is_ok());
        assert_eq!(take_away(&crate::sends_of(home, "main")), ["child"]);
        assert!(take_away(&crate::sends_of(home, "main")).is_empty());
        assert!(
            away(home, "main", "below").is_ok(),
            "also what is further down"
        );
        for (by, what) in [("main", "other"), ("other", "child"), ("below", "child")] {
            let why = away(home, by, what).unwrap_err();
            assert!(why.contains("no agent of yours"), "{by} {what}: {why}");
        }
        let about = About {
            wrote: true,
            ..About::default()
        };
        save_about(home, "below", &about).unwrap();
        let why = away(home, "main", "child").unwrap_err();
        assert_eq!(
            why,
            "\"the child\" stays: \"the below\" under it stays: the user wrote in it"
        );
    }

    #[test]
    fn who_wrote_in_a_session_that_goes_its_own_way_is_read_off_it() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path();
        made(home, "main", "", "");
        made(home, "child", "main", "agent");
        let at = conversation_path(home, "child");
        fs::write(&at, "\n## From the session \"x\"\n\ngo\n").unwrap();
        assert!(away(home, "main", "child").is_ok());
        fs::write(&at, "\n## You\n\ngo\n").unwrap();
        assert!(away(home, "main", "child").unwrap_err().contains("wrote"));
    }

    #[test]
    fn what_was_handed_off_goes_with_the_one_that_did() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path();
        made(home, "main", "", "");
        made(home, "a", "main", HANDED);
        made(home, "b", "a", HANDED);
        made(home, "c", "main", HANDED);
        made(home, "own", "main", "agent");
        let about = About {
            wrote: true,
            ..About::default()
        };
        save_about(home, "c", &about).unwrap();
        assert_eq!(with_handed(home, vec!["main".into()]), ["main", "a", "b"]);
    }

    #[test]
    fn what_the_user_put_under_one_keeps_it() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path();
        made(home, "main", "", "");
        made(home, "child", "main", HANDED);
        made(home, "mine", "", "");
        made(home, "aside", "main", "side");
        let why = away(home, "aside", "mine").unwrap_err();
        assert!(why.contains("no agent of yours"), "{why}");
        let about = About {
            parent: "child".into(),
            ..About::default()
        };
        save_about(home, "mine", &about).unwrap();
        let why = away(home, "main", "child").unwrap_err();
        assert!(why.contains("\"the mine\" under it stays"), "{why}");
        let about = About {
            parent: "-".into(),
            ..About::default()
        };
        save_about(home, "mine", &about).unwrap();
        fs::write(notes_path(home, "child"), "[]").unwrap();
        let why = away(home, "main", "child").unwrap_err();
        assert!(why.contains("the user keeps something"), "{why}");
        assert_eq!(with_handed(home, vec!["main".into()]), ["main"]);

        // Nobody knows what a damaged one said, so it counts as theirs, and isn't written over.
        fs::remove_file(notes_path(home, "child")).unwrap();
        assert_eq!(with_handed(home, vec!["main".into()]), ["main", "child"]);
        let at = session_dir(home, "child").join("about.json");
        fs::write(&at, "{\"wrote\": tr").unwrap();
        assert_eq!(with_handed(home, vec!["main".into()]), ["main"]);
        let why = away(home, "main", "child").unwrap_err();
        assert!(why.contains("can't be read"), "{why}");
        save_about(home, "child", &About::default()).unwrap();
        let kept = fs::read_to_string(at.with_file_name("about.json.damaged"));
        assert_eq!(kept.unwrap(), "{\"wrote\": tr");
    }
}
