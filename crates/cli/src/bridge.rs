//! `cheaphand bridge`: the far end of `cheaphand --host`. `ssh` runs it on the other machine, and
//! it joins its own input and output to the server there.

use std::io;
use std::process::ExitCode;

use cheaphand_client::{BRIDGE, reach};
use cheaphand_core::{Config, Env, make_home, open_log};
use cheaphand_protocol::socket_path;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, copy, stdin, stdout};
use tokio::net::UnixStream;

use crate::server::program;

async fn hello(params: Value) -> io::Result<()> {
    let line = json!({"jsonrpc": "2.0", "method": BRIDGE, "params": params});
    let mut out = stdout();
    // Something in the profile may have written half a line.
    out.write_all(format!("\n{line}\n").as_bytes()).await?;
    out.flush().await
}

/// A connection to the server, which is started if none runs.
async fn server(env: &Env) -> Result<UnixStream, String> {
    let c = Config::load(env).map_err(|e| format!("{e}."))?;
    make_home(&c.home);
    let log = open_log(&c.home, "server").ok();
    // The client that this gives is only there to have the server started, or a new one in place
    // of another build's. It stays until there is a connection, so that the server does.
    let kept = reach(&c.home, &program(), log).await;
    let _kept = kept.map_err(|e| e.to_string())?;
    let path = socket_path(&c.home);
    UnixStream::connect(&path)
        .await
        .map_err(|e| format!("{} can't be reached: {e}.", path.display()))
}

/// The variables that signing in gives go with every session that is opened, as those of whoever
/// starts cheaphand here do.
fn with_env(line: Vec<u8>, env: &Env) -> Vec<u8> {
    const OPEN: &[u8] = b"\"session.open\"";
    if !line.windows(OPEN.len()).any(|w| w == OPEN) {
        return line;
    }
    let Ok(mut v) = serde_json::from_slice::<Value>(&line) else {
        return line;
    };
    if v["method"] != "session.open" || !v["params"].is_object() || !v["params"]["env"].is_null() {
        return line;
    }
    v["params"]["env"] = json!(**env);
    format!("{v}\n").into_bytes()
}

pub(crate) async fn run(env: &Env) -> ExitCode {
    let (mut from, mut to) = match server(env).await {
        Ok(s) => s.into_split(),
        Err(why) => {
            let _ = hello(json!({"error": why})).await;
            return ExitCode::FAILURE;
        }
    };
    if hello(json!({})).await.is_err() {
        return ExitCode::FAILURE;
    }
    let env = env.clone();
    let there = tokio::spawn(async move {
        let mut lines = BufReader::with_capacity(64 << 10, stdin());
        loop {
            let mut line = Vec::new();
            match lines.read_until(b'\n', &mut line).await {
                Ok(1..) if to.write_all(&with_env(line, &env)).await.is_ok() => {}
                _ => break,
            }
        }
        let _ = to.shutdown().await;
    });
    let mut out = stdout();
    let _ = copy(&mut from, &mut out).await;
    let _ = out.flush().await;
    there.abort();
    // A thread still waits for input, and the runtime would wait for it.
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_new_session_gets_the_variables() {
        let env = Env::from([("A".to_owned(), "b".to_owned())]);
        let on = |s: &str| String::from_utf8(with_env(s.as_bytes().to_vec(), &env)).unwrap();
        let open = r#"{"id":1,"method":"session.open","params":{"cwd":"/x"}}"#;
        assert_eq!(
            on(open),
            "{\"id\":1,\"method\":\"session.open\",\"params\":{\"cwd\":\"/x\",\"env\":{\"A\":\"b\"}}}\n"
        );
        for same in [
            r#"{"method":"session.open","params":{"env":{}}}"#,
            r#"{"method":"session.prompt","params":{"text":"what is \"session.open\"?"}}"#,
            "\"session.open\"",
        ] {
            assert_eq!(on(same), same);
        }
    }
}
