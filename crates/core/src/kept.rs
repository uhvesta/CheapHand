//! Rules that outlast a session: the user's own in the settings, and those for one project in
//! `projects.json` of cheaphand's folder, so that a project's files never hold what one user allowed.

use std::fs::File;
use std::path::{Path, PathBuf};

use cheaphand_protocol::{Keep, Rule, Verdict};
use serde_json::{Map, Value, json};

use crate::config::{Config, ConfigError, make_home, read_object, write_whole};
use crate::json::Json;

fn projects(home: &Path) -> PathBuf {
    home.join("projects.json")
}

fn list_of(v: Verdict) -> &'static str {
    match v {
        Verdict::Allow => "allow",
        Verdict::Ask => "ask",
        Verdict::Deny => "deny",
    }
}

/// The user's rules for the project at `root`: what to allow, to ask about and to deny.
pub(crate) fn project_rules(home: &Path, root: &Path) -> [Vec<String>; 3] {
    let all = Value::Object(
        read_object(&projects(home))
            .ok()
            .flatten()
            .unwrap_or_default(),
    );
    let own = all.at(&root.to_string_lossy());
    [Verdict::Allow, Verdict::Ask, Verdict::Deny].map(|v| own.texts(list_of(v)))
}

fn changed(mut list: Vec<String>, rule: &str, remove: bool) -> Vec<String> {
    list.retain(|r| r != rule);
    if !remove {
        list.push(rule.to_owned());
    }
    list
}

/// Writes a rule down, or takes it out.
pub(crate) fn keep_rule(
    c: &Config,
    root: &Path,
    rule: &Rule,
    remove: bool,
) -> Result<(), ConfigError> {
    make_home(&c.home);
    // Two sessions may do this at once, and neither may lose the other's.
    let lock = File::create(c.home.join("rules.lock")).ok();
    if let Some(l) = &lock {
        let _ = l.lock();
    }
    let name = list_of(rule.verdict);
    if rule.keep == Keep::User {
        let now = Value::Object(read_object(&c.path())?.unwrap_or_default());
        return c.save_key(name, json!(changed(now.texts(name), &rule.rule, remove)));
    }
    let path = projects(&c.home);
    let mut all = read_object(&path)?.unwrap_or_default();
    let own = all
        .entry(root.to_string_lossy())
        .or_insert_with(|| Value::Object(Map::new()));
    own[name] = json!(changed(own.texts(name), &rule.rule, remove));
    let text = serde_json::to_string_pretty(&all).unwrap_or_default();
    write_whole(&path, &format!("{text}\n")).map_err(|source| ConfigError::Write { path, source })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_stay_with_the_user_or_the_project() {
        let t = tempfile::tempdir().unwrap();
        let env = [("CHEAPHAND_HOME".to_owned(), t.path().display().to_string())].into();
        let c = || Config::load(&env).unwrap();
        let (a, b) = (Path::new("/w/a"), Path::new("/w/b"));
        let rule = |rule: &str, keep| Rule {
            verdict: Verdict::Allow,
            rule: rule.into(),
            keep,
        };
        keep_rule(&c(), a, &rule("bash(make:*)", Keep::Project), false).unwrap();
        keep_rule(&c(), a, &rule("bash(make:*)", Keep::Project), false).unwrap();
        keep_rule(&c(), a, &rule("bash(ls)", Keep::User), false).unwrap();
        assert_eq!(project_rules(t.path(), a)[0], ["bash(make:*)"]);
        assert!(project_rules(t.path(), b)[0].is_empty());
        assert_eq!(c().allow, ["bash(ls)"]);
        keep_rule(&c(), a, &rule("bash(make:*)", Keep::Project), true).unwrap();
        keep_rule(&c(), a, &rule("bash(ls)", Keep::User), true).unwrap();
        assert!(project_rules(t.path(), a)[0].is_empty() && c().allow.is_empty());
    }
}
