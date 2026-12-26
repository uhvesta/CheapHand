//! Signing in to GitHub Copilot, and noticing a sign-in that was made elsewhere.

use cheaphand_protocol::Event;
use serde_json::{Value, json};

use super::{Ask, Core, Fx};
use crate::json::Json;
use crate::signin::{
    COPILOT_TOKEN, account_of, gh_login, nobody_text, passed_over_text, signed_in_text,
    unreachable, who_of,
};

/// The id that a consent to store a sign-in in a plain file is asked under.
pub(super) const PLAINTEXT: &str = "login-plaintext";

#[derive(Debug, Default)]
pub(super) struct Login {
    flow: String,
    /// `/login` was asked for before the session was open.
    wanted: bool,
    /// Variables whose tokens Copilot didn't take.
    refused: Vec<String>,
    /// Nobody was signed in when last asked; `looking` while that is asked again.
    pub signed_out: bool,
    pub looking: bool,
    /// It was, for the message that comes next.
    pub looked: bool,
}

impl Login {
    /// It waits for the user, or for GitHub.
    pub fn is_open(&self) -> bool {
        self.looking || !self.flow.is_empty()
    }
}

impl Core {
    pub(super) fn waits_for_auth(&self) -> bool {
        !self.opts.own_provider && !self.opts.shared_tokens.is_empty()
    }

    pub(super) fn login_asked(&mut self, fx: &mut Fx) {
        if self.ready {
            // A sign-in made elsewhere may be there by now, so look before asking for a code.
            fx.call("auth.getStatus", json!({}), Ask::LoginLook);
        } else {
            self.login.wanted = true;
        }
    }

    /// The session is open, so a `/login` from before can go on.
    pub(super) fn login_if_wanted(&mut self, fx: &mut Fx) {
        if std::mem::take(&mut self.login.wanted) {
            self.login_asked(fx);
        }
    }

    pub(super) fn auth(&mut self, r: &Value, fx: &mut Fx) {
        if !r.flag("isAuthenticated") {
            return fx.call("account.getCurrentAuth", json!({}), Ask::AuthWhy);
        }
        self.login.signed_out = false;
        fx.account = Some(account_of(r));
        if !self.login.refused.is_empty() {
            fx.note(passed_over_text(&self.login.refused, &who_of(r)));
        }
        if self.waits_for_auth() {
            self.open(fx);
        }
    }

    /// Nobody is signed in, and `r` may say why.
    pub(super) fn auth_why(&mut self, r: &Value, fx: &mut Fx) {
        self.login.signed_out = true;
        if !unreachable(r).is_empty() {
            fx.note("Your GitHub sign-in can't be checked, because GitHub doesn't answer. `cheaphand doctor` says more.");
        } else if self.waits_for_auth() {
            // The GitHub CLI may have a sign-in that these tokens hide.
            fx.start_without = std::mem::take(&mut self.opts.shared_tokens);
            self.login.refused.extend(fx.start_without.iter().cloned());
            return;
        } else {
            fx.account = Some(String::new());
            if self.opts.copilot_token && !self.login.refused.iter().any(|r| r == COPILOT_TOKEN) {
                self.login.refused.push(COPILOT_TOKEN.to_owned());
            }
            fx.note(nobody_text(&self.login.refused));
        }
        if self.waits_for_auth() {
            self.open(fx);
        }
    }

    pub(super) fn auth_again(&mut self, r: &Value, now: u64, fx: &mut Fx) {
        if r.flag("isAuthenticated") {
            fx.call(
                "session.gitHubAuth.applyCurrentState",
                self.of(json!({})),
                Ask::AuthApply { login: false },
            );
        } else {
            self.looked(now, fx);
        }
    }

    pub(super) fn auth_applied(&mut self, r: &Value, wanted: bool, now: u64, fx: &mut Fx) {
        if !r.is_null() {
            self.login.signed_out = false;
            self.end_login(fx);
            fx.account = Some(account_of(r.at("authInfo")));
            fx.events.push(Event::SignedIn {
                login: r.at("authInfo").text("login").to_owned(),
            });
        } else if wanted {
            self.login_begin(fx);
        }
        self.looked(now, fx);
    }

    pub(super) fn login_look(&mut self, r: &Value, fx: &mut Fx) {
        if !r.flag("isAuthenticated") {
            self.login_begin(fx);
        } else if self.login.signed_out {
            fx.call(
                "session.gitHubAuth.applyCurrentState",
                self.of(json!({})),
                Ask::AuthApply { login: true },
            );
        } else {
            fx.note(signed_in_text(r));
            self.login_begin(fx);
        }
    }

    /// Sends what waited for the sign-in to be looked up, also when there is still none: the
    /// runtime says so then.
    pub(super) fn looked(&mut self, now: u64, fx: &mut Fx) {
        self.login.looking = false;
        self.login.looked = true;
        self.flush_waiting(now, fx);
    }

    pub(super) fn login_begin(&mut self, fx: &mut Fx) {
        self.end_login(fx);
        fx.call(
            "account.authenticate.begin",
            json!({"kind": "gitHub", "method": "device-code"}),
            Ask::LoginBegin,
        );
    }

    /// Gives up the code that was last shown.
    fn end_login(&mut self, fx: &mut Fx) {
        let flow = std::mem::take(&mut self.login.flow);
        if !flow.is_empty() {
            fx.call(
                "account.authenticate.cancel",
                json!({"flowId": flow}),
                Ask::Other,
            );
        }
    }

    pub(super) fn login_begun(&mut self, r: &Value, fx: &mut Fx) {
        self.login.flow = r.text("flowId").to_owned();
        self.login_step(fx);
    }

    fn login_step(&self, fx: &mut Fx) {
        let flow = self.login.flow.clone();
        fx.call(
            "account.authenticate.advance",
            json!({"flowId": flow}),
            Ask::LoginStep { flow },
        );
    }

    /// The user says whether the sign-in may be kept in a plain file.
    pub(super) fn plaintext(&mut self, allow: bool, fx: &mut Fx) {
        fx.events.push(Event::Settled {
            id: PLAINTEXT.to_owned(),
            allowed: allow,
        });
        let flow = self.login.flow.clone();
        fx.call(
            "account.authenticate.advance",
            json!({"flowId": flow, "allowPlaintext": allow}),
            Ask::LoginStep { flow },
        );
    }

    pub(super) fn login_stepped(&mut self, flow: &str, r: Result<&Value, &str>, fx: &mut Fx) {
        // An earlier code that was given up has nothing more to say.
        if flow != self.login.flow {
            return;
        }
        let r = match r {
            Ok(r) => r,
            Err(why) => return fx.error(format!("The sign-in didn't finish: {why}")),
        };
        match r.text("kind") {
            "device-code" => {
                fx.events.push(Event::Device { url: r.text("verificationUri").to_owned(), code: r.text("userCode").to_owned() });
                if self.login.signed_out {
                    let how = gh_login(&self.login.refused);
                    fx.note(format!("Or use the GitHub CLI: run `{how}` in another shell, then send your message here. You don't need to restart."));
                }
                self.login_step(fx);
            }
            "open-url" => {
                fx.events.push(Event::Device { url: r.text("url").to_owned(), code: String::new() });
                self.login_step(fx);
            }
            "plaintext-consent-required" => fx.events.push(Event::Permission {
                id: PLAINTEXT.to_owned(),
                call: String::new(),
                tool: "sign-in".to_owned(),
                detail: "This machine has no keychain the Copilot runtime can use. Allow it to keep the sign-in in a plain file in its own folder (~/.copilot)?".to_owned(),
                why: String::new(),
                suggest: Vec::new(),
                edits: false,
            }),
            "completed" => {
                let a = r.at("account");
                self.login.signed_out = false;
                self.login.flow.clear();
                fx.account = Some(account_of(a));
                fx.events.push(Event::SignedIn { login: a.text("login").to_owned() });
                if self.ready && !a.text("accountId").is_empty() {
                    fx.call("session.account.setActive", self.of(json!({"accountId": a.text("accountId")})), Ask::Other);
                }
            }
            _ => fx.error(format!("The sign-in didn't finish: {}", r.text("message"))),
        }
    }
}
