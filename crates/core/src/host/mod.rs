//! Accounts/: signed-in accounts on GitHub, GitLab and Gitea/Forgejo, and
//! the host API calls git-cowork makes with them (sign-in, repo list, pull
//! requests, CI, releases, SSH keys, new repositories).
//!
//! Nothing here does networking: request builders return a [`Request`] for
//! the app to send, and parsers take the status and body it got back.
//!
//! The Swift `HostAPI` namespace is flattened into this module
//! (`host::api_base`, `host::pulls_request`, …); `DeviceFlow`,
//! `CredentialConfig`, `RepoAccounts` and `SSHKey` keep their own modules.

pub mod account;
pub mod api;
pub mod avatars;
pub mod browser_flow;
pub mod ci;
pub mod create_repo;
pub mod credentials;
pub mod device_flow;
pub mod gh_cli;
pub mod merge;
pub mod pulls;
pub mod releases;
pub mod repo_accounts;
pub mod repos;
pub mod ssh_key;

pub use account::*;
pub use api::*;
pub use ci::*;
pub use device_flow::{DeviceCode, Poll};
pub use merge::*;
pub use pulls::*;
pub use releases::*;
pub use repo_accounts::Choice;
pub use repos::*;

pub use crate::remote_links::HostKind;
