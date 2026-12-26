//! Which GitHub sign-in the runtime finds by itself: a token in the environment, its own stored
//! sign-in, or the GitHub CLI's, in that order.
//!
//! One case needs help. The GitHub CLI answers with `GH_TOKEN` or `GITHUB_TOKEN` when one is set, so
//! a token that is there for something else, and that Copilot doesn't take, hides its sign-in. When
//! nobody is signed in and such a token is set, the runtime is started once more without it.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::timeout;

use crate::config::Env;
use crate::json::Json;
use crate::runtime::{Runtime, plain};

/// The variables that the GitHub CLI and other tools use too.
const SHARED_TOKENS: [&str; 2] = ["GH_TOKEN", "GITHUB_TOKEN"];
pub(crate) const COPILOT_TOKEN: &str = "COPILOT_GITHUB_TOKEN";

/// The tokens in `env` that may be passed over.
pub(crate) fn shared_tokens(env: &Env) -> Vec<String> {
    SHARED_TOKENS
        .iter()
        .filter(|n| env.get(**n).is_some_and(|v| !v.is_empty()))
        .map(|n| (*n).to_owned())
        .collect()
}

/// Why GitHub couldn't be asked, from the answer to `account.getCurrentAuth`; empty when it said no,
/// or when there was nothing to ask about.
pub(crate) fn unreachable(current: &Value) -> String {
    let errors = current.texts("authErrors");
    if errors.iter().any(|e| {
        ["(401)", "(403)", "(404)"]
            .iter()
            .any(|code| e.contains(code))
    }) {
        return String::new();
    }
    errors.into_iter().next().unwrap_or_default()
}

pub(crate) fn nobody_text(refused: &[String]) -> String {
    let how = format!(
        "Sign in with /login, or run `{}` in another shell and then send your message.",
        gh_login(refused)
    );
    if refused.is_empty() {
        format!("No GitHub sign-in was found on this machine. {how}")
    } else {
        format!(
            "Copilot doesn't take the token in {}, and no other GitHub sign-in was found. {how}",
            refused.join(" or ")
        )
    }
}

/// How to sign in with the GitHub CLI, which refuses to while one of its tokens is set.
pub(crate) fn gh_login(refused: &[String]) -> String {
    let unset: String = refused
        .iter()
        .filter(|n| SHARED_TOKENS.contains(&n.as_str()))
        .map(|n| format!("-u {n} "))
        .collect();
    if unset.is_empty() {
        "gh auth login".to_owned()
    } else {
        format!("env {unset}gh auth login")
    }
}

/// `octo (via gh)`, from the answer to `auth.getStatus`.
pub(crate) fn who_of(status: &Value) -> String {
    let text = status.text("statusMessage");
    if text.is_empty() {
        status.text("login")
    } else {
        text
    }
    .to_owned()
}

/// The account in an answer to `auth.getStatus`, to tell it from others. Empty for nobody.
pub(crate) fn account_of(status: &Value) -> String {
    match (status.text("login"), status.text("host")) {
        ("", _) => String::new(),
        (login, host) => format!("{login}@{host}"),
    }
}

/// What `/login` says to someone who is signed in, from the answer to `auth.getStatus`. A session
/// keeps the account it has: another one that the GitHub CLI or the environment gives needs a new
/// start.
pub(crate) fn signed_in_text(status: &Value) -> String {
    let how = match status.text("authType") {
        "gh-cli" => {
            " To use another account of the GitHub CLI, run `gh auth login` or `gh auth switch` in another shell, then quit and start `cheaphand -c`: this one needs a restart."
        }
        "env" => {
            " That token comes from your shell. To use another, set it there, then quit and start `cheaphand -c`."
        }
        _ => "",
    };
    format!("You're signed in as {}.{how}", who_of(status))
}

pub(crate) fn passed_over_text(names: &[String], who: &str) -> String {
    format!(
        "Copilot doesn't take the token in {}, so this session is signed in as {who}.",
        names.join(" or ")
    )
}

/// Who is signed in to GitHub, as the runtime sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignIn {
    /// `who` is the login and where it came from, and `passed_over` names the variables whose
    /// tokens Copilot didn't take.
    In {
        who: String,
        passed_over: Vec<String>,
    },
    /// No sign-in works; `refused` names the variables whose tokens Copilot didn't take.
    Nobody { refused: Vec<String> },
    /// There is a sign-in, and GitHub couldn't be asked about it.
    Unknown { why: String },
    /// The runtime itself doesn't work.
    Broken { why: String },
}

/// Starts the runtime and asks who is signed in.
pub async fn find_sign_in(program: &Path, env: &Env) -> SignIn {
    let first = ask(program, env).await;
    if first
        != (SignIn::Nobody {
            refused: Vec::new(),
        })
    {
        return first;
    }
    let shared = shared_tokens(env);
    let own = env
        .get(COPILOT_TOKEN)
        .filter(|t| !t.is_empty())
        .map(|_| COPILOT_TOKEN.to_owned());
    let refused: Vec<_> = own.into_iter().chain(shared.clone()).collect();
    if shared.is_empty() {
        return SignIn::Nobody { refused };
    }
    let mut rest = env.clone();
    rest.retain(|k, _| !shared.contains(k));
    match ask(program, &rest).await {
        SignIn::In { who, .. } => SignIn::In {
            who,
            passed_over: shared,
        },
        SignIn::Nobody { .. } => SignIn::Nobody { refused },
        other => other,
    }
}

async fn ask(program: &Path, env: &Env) -> SignIn {
    let r = match Runtime::start(program, env, None, true).await {
        Ok(r) => r,
        Err(e) => return SignIn::Broken { why: e.to_string() },
    };
    let call = async |method| match timeout(PATIENCE, r.client.call(method, Some(json!({})))).await
    {
        Ok(r) => r.map_err(|e| plain(&e)),
        Err(_) => Err("nothing came for 20 seconds".to_owned()),
    };
    let found = match call("auth.getStatus").await {
        Err(why) => SignIn::Unknown { why },
        Ok(s) if s.flag("isAuthenticated") => SignIn::In {
            who: who_of(&s),
            passed_over: Vec::new(),
        },
        Ok(_) => match unreachable(&call("account.getCurrentAuth").await.unwrap_or_default()) {
            why if why.is_empty() => SignIn::Nobody {
                refused: Vec::new(),
            },
            why => SignIn::Unknown { why },
        },
    };
    r.stop().await;
    found
}

/// How long the runtime may take to ask GitHub.
const PATIENCE: Duration = Duration::from_secs(20);

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_refusal_is_told_from_a_network_that_fails() {
        assert_eq!(
            unreachable(&json!({"authErrors": ["GitHub said no (401)"]})),
            ""
        );
        assert_eq!(
            unreachable(&json!({"authErrors": ["connection refused"]})),
            "connection refused"
        );
        assert_eq!(
            unreachable(&json!({"authErrors": ["timeout", "bad credentials (401)"]})),
            ""
        );
        assert_eq!(unreachable(&Value::Null), "");
    }

    #[test]
    fn the_way_to_sign_in_fits_what_is_set() {
        assert_eq!(gh_login(&[]), "gh auth login");
        assert_eq!(
            gh_login(&["GH_TOKEN".into(), COPILOT_TOKEN.into()]),
            "env -u GH_TOKEN gh auth login"
        );
        assert!(nobody_text(&["GH_TOKEN".into()]).contains("the token in GH_TOKEN"));
        let env = Env::from([
            ("GH_TOKEN".into(), "x".into()),
            ("GITHUB_TOKEN".into(), String::new()),
        ]);
        assert_eq!(shared_tokens(&env), ["GH_TOKEN"]);
    }
}
