//! What tests of a whole agent need: a model that says what it is told to, a home and a project of
//! their own, and a session to drive.
//!
//! Tests that need the Copilot runtime take it from `$CHEAPHAND_TEST_RUNTIME`, and pass without
//! having done anything where that isn't set. The build on every push sets it.

mod copilot;
mod forge;
mod model;
mod web;
mod world;

pub use copilot::{Copilot, Offers};
pub use forge::{Forge, PULL};
pub use model::{Model, Say, Script, bash, call, of_server, says};
pub use web::Web;
pub use world::{Session, World, runtime};
