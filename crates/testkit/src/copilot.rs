//! A stand-in for GitHub's and Copilot's own service, with an account and the models it has.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use cheaphand_core::Env;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio::time::sleep;

/// What it says, and what it was asked.
#[derive(Debug, Clone, Default)]
pub struct Offers {
    pub models: Vec<String>,
    /// How long it takes to list them.
    pub takes: Duration,
    /// It has no list just now.
    pub fails: bool,
    /// How often it was asked for them.
    pub asked: usize,
}

pub struct Copilot {
    url: String,
    offers: Arc<Mutex<Offers>>,
    server: JoinHandle<()>,
}

impl Copilot {
    /// # Panics
    /// Where no port is free.
    pub async fn start(models: &[&str]) -> Self {
        let at = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let url = format!("http://{}", at.local_addr().expect("its address"));
        let offers = Arc::new(Mutex::new(Offers::default()));
        let (all, me) = (offers.clone(), url.clone());
        let server = tokio::spawn(async move {
            while let Ok((s, _)) = at.accept().await {
                tokio::spawn(answer(s, all.clone(), me.clone()));
            }
        });
        let c = Self {
            url,
            offers,
            server,
        };
        c.offers().models = models.iter().map(|m| (*m).to_owned()).collect();
        c
    }

    pub fn offers(&self) -> MutexGuard<'_, Offers> {
        self.offers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The environment in which a session is signed in there as `login`.
    pub fn sign_in(&self, mut env: Env, login: &str) -> Env {
        for (k, v) in [
            ("GITHUB_TOKEN", login),
            ("COPILOT_API_URL", &self.url),
            ("COPILOT_DEBUG_GITHUB_API_URL", &self.url),
        ] {
            env.insert(k.to_owned(), v.to_owned());
        }
        env
    }
}

impl Drop for Copilot {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn model(id: &str) -> Value {
    json!({
        "id": id, "name": id.to_uppercase(), "object": "model", "vendor": "Nobody", "version": id,
        "preview": false, "is_chat_default": false, "is_chat_fallback": false,
        "model_picker_enabled": true, "model_picker_category": "versatile",
        "policy": {"state": "enabled", "terms": ""}, "supported_endpoints": ["/chat/completions"],
        "billing": {"is_premium": true, "multiplier": 1},
        "capabilities": {
            "family": id, "object": "model_capabilities", "tokenizer": "o200k_base", "type": "chat",
            "limits": {"max_context_window_tokens": 200_000, "max_output_tokens": 8000, "max_prompt_tokens": 190_000},
            "supports": {"streaming": true, "tool_calls": true}
        }
    })
}

async fn answer(mut s: TcpStream, offers: Arc<Mutex<Offers>>, me: String) -> Option<()> {
    let mut got = Vec::new();
    while !got.windows(4).any(|w| w == b"\r\n\r\n") {
        if s.read_buf(&mut got).await.ok()? == 0 {
            return None;
        }
    }
    let head = String::from_utf8_lossy(&got).into_owned();
    let path = head.split([' ', '?']).nth(1)?.to_owned();
    let lists = path.ends_with("/meta") || path.ends_with("/models");
    let now = {
        let mut o = offers.lock().unwrap_or_else(PoisonError::into_inner);
        o.asked += usize::from(lists);
        o.clone()
    };
    let token = head.lines().find_map(|l| {
        let (name, value) = l.split_once(':')?;
        let is = name.eq_ignore_ascii_case("authorization");
        is.then(|| {
            value
                .split_whitespace()
                .last()
                .unwrap_or_default()
                .to_owned()
        })
    });
    let (code, body) = match &*path {
        _ if lists && now.fails => (500, json!({"message": "broken"})),
        _ if lists => {
            sleep(now.takes).await;
            let list: Vec<_> = now.models.iter().map(|m| model(m)).collect();
            let all = json!({"data": list, "object": "list"});
            (200, json!({"data": list, "models": all}))
        }
        "/copilot_internal/user" => (
            200,
            json!({
                "login": token, "copilot_plan": "individual_pro", "access_type_sku": "plus",
                "chat_enabled": true, "analytics_tracking_id": "x", "organization_list": [],
                "endpoints": {"api": me, "proxy": me, "telemetry": me, "origin-tracker": me},
                "quota_reset_date": "2027-01-01", "quota_snapshots": {}
            }),
        ),
        "/user" => (200, json!({"login": token, "id": 1})),
        _ => (404, json!({"message": "Not Found"})),
    };
    let body = body.to_string();
    let head = format!(
        "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    s.write_all((head + &body).as_bytes()).await.ok()
}
