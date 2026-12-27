//! The agent: what it knows, decides and runs, without a front end.
mod alike;
mod between;
mod carry;
mod checkout;
mod config;
mod core;
mod elsewhere;
mod engine;
mod export;
mod fetch;
mod files;
mod filetools;
mod glob;
mod install;
mod instructions;
mod job;
mod json;
mod judge;
mod kept;
mod kinds;
mod kit;
mod leftover;
mod limits;
mod mcp;
mod models;
mod past;
mod picture;
mod place;
mod plugins;
mod pressed;
mod profile;
mod prompt;
mod review_base;
mod rules;
mod runtime;
mod runtimes;
mod sandbox;
mod sending;
mod served;
mod serving;
mod settings;
mod shell;
mod signin;
mod skills;
mod snapshot;
mod spaces;
mod spending;
mod store;
mod theirs;
mod tidy;
mod toolset;
mod transcript;
mod trust;
mod turns;
mod unlisted;
mod warm;
mod worktree;

pub use crate::core::{BEGUN, DRAFT, WRITTEN, above_path, aim_path, keep_draft, said_path};
pub use between::{Bounds, Errand, Want, Word, conversation_path, own_prompt_of};
pub use carry::{
    begin_part, drop_move, drop_moves, is_same, left_at, look, pack, place, read_parcel, room,
    settle, sweep_moves, write_part,
};
pub use cheaphand_text as text;
pub use checkout::{checkouts, count_changes, review, whereabouts};
pub use config::{
    Config, ConfigError, Env, Stamp, home_dir, make_home, own_env, replace_file, write_whole,
};
pub use elsewhere::{CantCopy, FROM_CLI, Foreign, copy_foreign, is_foreign, list_foreign};
pub use engine::{Agent, CantStart, Start, delete_sessions, rules_above, start};
pub use export::{markdown_of, told_in};
pub use fetch::{download_runtime, install_runtime};
pub use files::project_files;
pub use filetools::{change_near, stamp, stamp_of};
pub use install::{
    AddedPlugin, InstallError, Offer, add_plugin, is_own_plugin, plugin_source, remove_plugin,
    switch_plugin, switch_skill, updatable_plugins, update_plugin,
};
pub use instructions::{Instructions, find_instructions};
pub use kinds::{add_kind, describe_kinds, remove_kind, set_kind};
pub use kit::Kit;
pub use leftover::{delete_copies, end_leftovers};
pub use mcp::{ServersOff, switch_server};
pub use past::{FROM_PAST, LOOKS_FOR, Look, find_said, working_for};
pub use place::Place;
pub use plugins::Plugin;
pub use pressed::Pressed;
pub use profile::{Broken, CustomTool, Profile, Profiles, Ways};
pub use prompt::system_prompt;
pub use review_base::{
    RbBy, RbComment, RbFor, RbStands, ReviewBase, is_rb_submit, rb_file, rb_reviews, rb_stands,
    rb_user,
};
pub use runtime::{RUNTIME_VERSION, find_runtime, installed_runtime, platform};
pub use runtimes::Runtimes;
pub use sandbox::TOKEN;
pub use sending::{
    SENDS, name_program, read_sends, send_review, send_tree, sends_of, take_trees, took_send,
};
pub use settings::{SettingError, describe as describe_settings, set as set_setting};
pub use signin::{SignIn, find_sign_in};
pub use skills::{Skill, SkillFrom};
pub use spaces::{
    drop_empty_space, losses, make_named_space, make_space, quiet_git, remove_space, space_of,
    spaces_left,
};
pub use spending::millicredits_of;
pub use store::{
    HANDED, Origin, SessionInfo, clock, drop_session, edit_session, goes_on_in, left_for,
    list_sessions, load_about, load_session, log_path, notes_path, now_ms, open_log, put_beside,
    read_about, save_about, session_dir, sessions_beside, sweep_output, time_of, write_session,
    write_session_as,
};
pub use theirs::{Tool, UseError, drop_use, look_at_uses, take_use};
pub use tidy::{ask_away, is_agents_own, take_away, why_kept, with_handed};
pub use unlisted::keep_all_out;
pub use worktree::{
    Worktree, WorktreeError, main_repository, on_github, open_worktree, repository_of,
};
