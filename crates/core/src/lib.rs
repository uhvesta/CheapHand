//! The agent: what it knows, decides and runs, without a front end.
mod config;
mod core;
mod engine;
mod export;
mod files;
mod glob;
mod images;
mod install;
mod job;
mod json;
mod judge;
mod kept;
mod kit;
mod limits;
mod mcp;
mod place;
mod plugins;
mod prompt;
mod rules;
mod runtime;
mod sandbox;
mod settings;
mod shell;
mod signin;
mod skills;
mod snapshot;
mod store;
pub mod text;
mod transcript;
mod turns;

pub use config::{Config, ConfigError, Env, home_dir, make_home, own_env};
pub use engine::{Agent, CantStart, Start, start};
pub use export::markdown_of;
pub use files::{match_files, project_files};
pub use images::{dropped_image, image_word, images_in, is_image};
pub use install::{AddedPlugin, InstallError, add_plugin, remove_plugin};
pub use kit::Kit;
pub use place::Place;
pub use prompt::system_prompt;
pub use runtime::{RUNTIME_VERSION, find_runtime, installed_runtime, platform};
pub use settings::{SettingError, describe as describe_settings, set as set_setting};
pub use signin::{SignIn, find_sign_in};
pub use store::{
    Origin, SessionInfo, list_sessions, load_session, log_path, now_ms, open_log, sweep_output,
};
