//! What the app reaches outside itself, each behind a trait, so that a test can stand in for it.

use std::sync::Arc;

use cheaphand_protocol::Happened;
use cheaphand_view::Notice;
use serde_json::Value;
use tca::{BoxFuture, Sender};

use crate::desk::Action;

/// What the link to the server tells.
#[derive(Debug, Clone)]
pub enum Link {
    Up,
    Happened(String, Happened),
    /// The wire to another machine is cut, and why, or is there again. Nothing is lost by that.
    Cut(Option<String>),
    /// The server ended. The link starts it again by itself.
    Lost,
    /// It can't be started; the text says what to do.
    Unreachable(String),
}

pub trait Server: Send + Sync {
    /// Keeps up a connection, and tells what comes of it as [`Action::Link`] for as long as it is
    /// polled.
    fn link(&self, tell: Sender<Action>) -> BoxFuture<()>;

    /// Sends a request before it returns, so that requests keep their order. The answer comes with
    /// what is returned.
    fn call(&self, method: &str, params: Value) -> BoxFuture<Result<Value, String>>;
}

/// The computer around the window.
pub trait Desktop: Send + Sync {
    /// Milliseconds of a clock that only goes forward.
    fn now(&self) -> u64;
    fn copy(&self, text: String);
    fn notify(&self, talk: u64, notice: Notice);
    /// The messages that were sent from a folder, the oldest first.
    fn said(&self, cwd: &str) -> Vec<String>;
    fn say(&self, cwd: &str, text: &str);
}

#[derive(Clone)]
pub struct World {
    pub server: Arc<dyn Server>,
    pub desktop: Arc<dyn Desktop>,
}
