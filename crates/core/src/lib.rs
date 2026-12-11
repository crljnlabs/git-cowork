//! Everything of git-cowork that needs no UI: reading a repository with the
//! git CLI, the commit graph layout, and (later) the shared tasks and reviews
//! on refs/cowork/main. Mirrors GitCoworkCore of the Mac app.

pub mod avatar_cache;
pub mod cowork;
pub mod dirs;
pub mod branch;
pub mod commit_text;
pub mod command_log_height;
pub mod branch_changes;
pub mod branch_double_click;
pub mod task_start;
pub mod ignored_paths;
pub mod diff;
pub mod failure;
pub mod file_tree;
pub mod git;
pub mod git_config;
pub mod gitignore;
pub mod graph;
pub mod history;
pub mod host;
pub mod log;
pub mod names;
pub mod new_repo;
pub mod starter;
pub mod onboarding;
pub mod auto_fetch;
pub mod refs;
pub mod remote_links;
pub mod settings;
pub mod update_check;
pub mod i18n;
pub mod query;
pub mod remote;
pub mod run;
pub mod semantic_version;
pub mod session;
pub mod shortcuts;
pub mod stash;
pub mod status;
pub mod tab_groups;
pub mod tab_reorder;
pub mod workspace;
pub mod worktree_checkout;
pub mod worktree_removal;
pub mod undo;
