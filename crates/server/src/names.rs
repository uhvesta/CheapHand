//! Asks `cheaphand names` where names in code are defined. One process reads one checkout, from the
//! first question about it until nobody asked for a while.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cheaphand_core::Env;
use cheaphand_protocol::RpcError;
use serde_json::Value;

/// A million lines take seconds.
const LONGEST: Duration = Duration::from_secs(120);
/// Checkouts that are kept in mind at a time.
const MOST: usize = 3;

struct Reader {
    child: Child,
    to: ChildStdin,
    from: Receiver<String>,
    used: Instant,
}

impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Another one at work on the same checkout is waited for.
type Slot = Arc<Mutex<Option<Reader>>>;

#[derive(Default)]
pub(crate) struct Names(Mutex<HashMap<String, Slot>>);

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// This program, also after an update put another in its place.
fn program() -> std::io::Result<PathBuf> {
    let running = Path::new("/proc/self/exe");
    if running.exists() {
        return Ok(running.to_owned());
    }
    std::env::current_exe()
}

fn start(env: &Env) -> std::io::Result<Reader> {
    let mut child = Command::new(program()?)
        .arg("names")
        .env_clear()
        .envs(env)
        // It goes on into code that nests deeply, which takes room.
        .env("RUST_MIN_STACK", (64 << 20).to_string())
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let gone = || std::io::Error::other("it has no pipes");
    let to = child.stdin.take().ok_or_else(gone)?;
    let out = child.stdout.take().ok_or_else(gone)?;
    let (tx, from) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                return;
            }
        }
    });
    Ok(Reader {
        child,
        to,
        from,
        used: Instant::now(),
    })
}

impl Names {
    fn slot(&self, root: &str) -> Slot {
        let mut all = locked(&self.0);
        if !all.contains_key(root) && all.len() >= MOST {
            // The one that nobody asked for the longest makes room, but none that is at work.
            let used = |s: &Slot| Some(s.try_lock().ok()?.as_ref().map(|r| r.used));
            let idle = all.iter().filter_map(|(k, s)| Some((used(s)?, k.clone())));
            if let Some((_, k)) = idle.min() {
                all.remove(&k);
            }
        }
        all.entry(root.to_owned()).or_default().clone()
    }

    pub(crate) fn ask(&self, env: &Env, ask: &Value) -> Result<Value, RpcError> {
        let slot = self.slot(ask["root"].as_str().unwrap_or_default());
        let mut slot = locked(&slot);
        let line = format!("{ask}\n");
        // One that ended since, as it does when nobody asks, is started again.
        for _ in 0..2 {
            let reader =
                match slot.as_mut() {
                    Some(r) => r,
                    None => slot.insert(start(env).map_err(|e| {
                        RpcError::failed(format!("The code can't be read here: {e}."))
                    })?),
                };
            if reader.to.write_all(line.as_bytes()).is_err() {
                *slot = None;
                continue;
            }
            let answer = reader.from.recv_timeout(LONGEST);
            reader.used = Instant::now();
            let Ok(answer) = answer else {
                let over = reader.child.try_wait().is_ok_and(|s| s.is_some());
                *slot = None;
                return Err(RpcError::failed(if over {
                    "The code here couldn't be read to the end."
                } else {
                    "Reading the code here took too long."
                }));
            };
            let v: Value = serde_json::from_str(&answer).unwrap_or_default();
            return match v["error"].as_str() {
                Some(why) => Err(RpcError::bad(format!("code.names: {why}."))),
                None => Ok(v),
            };
        }
        Err(RpcError::failed("The code can't be read here."))
    }
}
