//! A stand-in for an MCP server on the web that wants a sign-in. Its tool is `add`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

use serde_json::{Value, json};

/// The tokens that it takes now, and how many there ever were.
#[derive(Default)]
struct Tokens {
    good: Vec<String>,
    count: usize,
    renews: bool,
}

pub struct Web {
    pub at: String,
    tokens: Arc<Mutex<Tokens>>,
}

impl Default for Web {
    fn default() -> Self {
        Self::new()
    }
}

impl Web {
    /// # Panics
    /// Where there is no port.
    #[must_use]
    pub fn new() -> Self {
        let on = TcpListener::bind("127.0.0.1:0").expect("a port");
        let at = format!("http://{}", on.local_addr().expect("an address"));
        let tokens = Arc::<Mutex<Tokens>>::default();
        let (all, me) = (tokens.clone(), at.clone());
        thread::spawn(move || {
            for c in on.incoming().flatten() {
                let (all, me) = (all.clone(), me.clone());
                thread::spawn(move || answer(&c, &me, &all));
            }
        });
        Self { at, tokens }
    }

    /// The tokens that were given out don't count any more. With `renews` whoever had one gets
    /// another by itself.
    ///
    /// # Panics
    /// Where a thread of it panicked.
    pub fn runs_out(&self, renews: bool) {
        let mut t = self.tokens.lock().expect("no panic");
        t.good.clear();
        t.renews = renews;
    }

    /// Opens a page as a browser does, and goes where it leads.
    ///
    /// # Panics
    /// Where nothing answers.
    pub fn open(url: &str) {
        let mut next = Some(url.to_owned());
        while let Some(url) = next {
            let rest = url.strip_prefix("http://").expect("a local address");
            let (host, path) = rest.split_once('/').expect("a path");
            let mut c = TcpStream::connect(host).expect("an answer");
            write!(
                c,
                "GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
            )
            .expect("sent");
            let mut lines = BufReader::new(c).lines().map_while(Result::ok);
            next = lines.find_map(|l| l.strip_prefix("Location: ").map(str::to_owned));
        }
    }
}

fn answer(c: &TcpStream, me: &str, tokens: &Mutex<Tokens>) -> Option<()> {
    let mut from = BufReader::new(c);
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        from.read_line(&mut line).ok()?;
        if line.trim().is_empty() {
            break;
        }
        lines.push(line.trim().to_owned());
    }
    let header = |name: &str| {
        let all = lines.iter().filter_map(|l| l.split_once(": "));
        { all }
            .into_iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map_or("", |(_, v)| v)
    };
    let mut body = vec![0; header("content-length").parse().unwrap_or(0)];
    from.read_exact(&mut body).ok()?;
    let path = lines.first()?.split(' ').nth(1)?;
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let mut more = String::new();
    let (status, v) = match path {
        "/mcp" if lines[0].starts_with("GET") => (405, Value::Null),
        "/mcp" => {
            let token = header("authorization").trim_start_matches("Bearer ");
            let knows = tokens.lock().ok()?.good.iter().any(|t| t == token);
            if knows {
                rpc(&serde_json::from_slice(&body).ok()?)
            } else {
                more = format!(
                    "WWW-Authenticate: Bearer resource_metadata=\"{me}/.well-known/oauth-protected-resource\"\r\n"
                );
                (401, json!({"error": "invalid_token"}))
            }
        }
        "/register" => {
            let mut v: Value = serde_json::from_slice(&body).ok()?;
            v["client_id"] = json!("cheaphand");
            (201, v)
        }
        "/authorize" => {
            let part = |name: &str| query.split('&').find_map(|p| p.strip_prefix(name));
            let to = part("redirect_uri=")?
                .replace("%3A", ":")
                .replace("%2F", "/");
            more = format!("Location: {to}?code=x&state={}\r\n", part("state=")?);
            (302, Value::Null)
        }
        "/token" => {
            let mut t = tokens.lock().ok()?;
            if String::from_utf8_lossy(&body).contains("refresh_token=") && !t.renews {
                (400, json!({"error": "invalid_grant"}))
            } else {
                t.count += 1;
                let token = format!("token-{}", t.count);
                t.good.push(token.clone());
                (
                    200,
                    json!({"access_token": token, "token_type": "Bearer", "expires_in": 3600, "refresh_token": "again"}),
                )
            }
        }
        p if p.starts_with("/.well-known/oauth-protected-resource") => (
            200,
            json!({"resource": format!("{me}/mcp"), "authorization_servers": [me]}),
        ),
        p if p.starts_with("/.well-known/oauth-authorization-server") => (
            200,
            json!({
                "issuer": me,
                "authorization_endpoint": format!("{me}/authorize"),
                "token_endpoint": format!("{me}/token"),
                "registration_endpoint": format!("{me}/register"),
                "response_types_supported": ["code"],
                "grant_types_supported": ["authorization_code", "refresh_token"],
                "code_challenge_methods_supported": ["S256"],
                "token_endpoint_auth_methods_supported": ["none"],
            }),
        ),
        _ => (404, Value::Null),
    };
    let body = if v.is_null() {
        String::new()
    } else {
        v.to_string()
    };
    let mut to = c;
    write!(
        to,
        "HTTP/1.1 {status} -\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{more}\r\n{body}",
        body.len()
    )
    .ok()
}

fn rpc(q: &Value) -> (u16, Value) {
    if q["id"].is_null() {
        return (202, Value::Null);
    }
    let number = json!({"type": "number"});
    let r = match q["method"].as_str() {
        Some("initialize") => {
            json!({"protocolVersion": q["params"]["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": "web", "version": "1"}})
        }
        Some("tools/list") => {
            json!({"tools": [{"name": "add", "description": "Adds", "inputSchema": {"type": "object", "properties": {"a": number, "b": number}}}]})
        }
        Some("tools/call") => {
            let n = |k: &str| q["params"]["arguments"][k].as_i64().unwrap_or(0);
            json!({"content": [{"type": "text", "text": format!("sum={}", n("a") + n("b"))}]})
        }
        _ => {
            let e = json!({"code": -32601, "message": "Method not found"});
            return (200, json!({"jsonrpc": "2.0", "id": q["id"], "error": e}));
        }
    };
    (200, json!({"jsonrpc": "2.0", "id": q["id"], "result": r}))
}
