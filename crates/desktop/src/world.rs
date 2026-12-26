//! What the app reaches outside itself, each behind a trait, so that a test can stand in for it.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use cheaphand_client::Hush;
use cheaphand_protocol::{Happened, Haul, Take};
use cheaphand_view::Notice;
use serde_json::Value;
use tca::{BoxFuture, Sender};

use crate::desk::Action;
use crate::drafts::Drafts;

/// What the link to the server tells.
#[derive(Debug, Clone)]
pub enum Link {
    Up,
    /// Something to know about the server.
    Says(String),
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

    /// Sends a request to a machine, or with no name to this one, before it returns, so that
    /// requests keep their order. The answer comes with what is returned.
    fn call(&self, machine: &str, method: &str, params: Value) -> BoxFuture<Result<Value, String>>;

    /// Keeps up connections to these machines and no others, and tells what comes of them as
    /// [`Action::Far`]. For the one that is new `ssh` may ask at once.
    fn machines(&self, all: &[String], new: Option<&str>);

    /// Tries a machine again, with `mend` after putting there what it lacks. `ssh` may ask.
    fn reach(&self, machine: &str, mend: bool);

    /// Gives `ssh` the answer to a question, or none.
    fn answer(&self, id: u64, says: Option<Hush>);

    /// Asks two machines what it would mean to move a session from the one to the other.
    fn weigh(&self, from: &str, to: &str, take: Take) -> BoxFuture<Result<Haul, String>>;

    /// Moves a session, and tells how far it is as [`Action::Carry`], for the conversation `talk`.
    fn carry(&self, talk: u64, h: Haul, tell: Sender<Action>) -> BoxFuture<()>;

    /// Stops the one that is on its way.
    fn stop_carry(&self);
}

/// The computer around the window.
pub trait Desktop: Send + Sync {
    /// Milliseconds of a clock that only goes forward.
    fn now(&self) -> u64;
    fn copy(&self, text: String);
    /// Opens a link in the GitHub Copilot app, or says why it can't be.
    fn open_app(&self, link: &str) -> Result<(), String>;
    fn notify(&self, talk: u64, notice: Notice);
    /// The messages that were sent from a folder, the oldest first.
    fn said(&self, cwd: &str) -> Vec<String>;
    fn say(&self, cwd: &str, text: &str);
    /// What was written and not sent the last time, and its keeping.
    fn drafts(&self) -> Drafts;
    fn keep(&self, drafts: &Drafts);
    /// Puts a picture from the clipboard into a file of this computer, whose name ends with `kind`.
    fn picture(&self, data: &[u8], kind: &str) -> io::Result<PathBuf>;
}

#[derive(Clone)]
pub struct World {
    pub server: Arc<dyn Server>,
    pub desktop: Arc<dyn Desktop>,
}
