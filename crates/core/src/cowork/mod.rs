//! The shared tasks, reviews and comments stored in the repository itself,
//! on `refs/cowork/main`. The file format is a contract with the Mac app:
//! every file must read and write back byte for byte as the Mac does.
//!
//! Ported from the Mac app (`git-cowork` submodule):
//!
//! | Rust | Swift |
//! |---|---|
//! | `models.rs` | GitCoworkCore/Cowork/CoworkModels.swift, CoworkRules.swift |
//! | `front_matter.rs` | GitCoworkCore/Cowork/FrontMatter.swift |
//! | `codec.rs` | GitCoworkCore/Cowork/CoworkCodec.swift |
//! | `date.rs` | the ISO-8601 formatter of CoworkCodec.swift, Foundation `Date` |
//! | `merge.rs` | GitCoworkCore/Cowork/CoworkMerge.swift |
//! | `mirror.rs` | GitCoworkCore/Cowork/CoworkMirror.swift (+ host/path of RemoteLinks.swift) |
//! | `inbox.rs` | GitCoworkCore/Cowork/CoworkInbox.swift, Mentions.swift |
//! | `edit.rs` | CoworkKit/CoworkEdit.swift |
//! | `repo.rs` | CoworkKit/CoworkRepo.swift (git through `crate::run`, not GitExecutor/Subprocess) |
//! | `remote.rs` | CoworkKit/CoworkRemote.swift |
//! | `text.rs` | Swift/Foundation string semantics the above rely on |
//!
//! Typical use from the UI (all blocking, run off the UI thread):
//!
//! ```no_run
//! use git_cowork_core::cowork::{self, CoworkRepo, Date};
//! let root = std::path::Path::new("/path/to/repo");
//! let repo = CoworkRepo::new(root, CoworkRepo::identity(root));
//! let snap = repo.snapshot();
//! let (_task, write) = cowork::edit::new_task(cowork::edit::TaskDraft::new("Cache sessions"),
//!                                             &repo.me.email, &snap, Date::now());
//! repo.apply(&write).unwrap();
//! if let Some(remote) = cowork::remote::choose(root).remote {
//!     repo.sync(&remote).unwrap();
//! }
//! ```

pub mod board;
pub mod codec;
pub mod date;
pub mod edit;
pub mod front_matter;
pub mod inbox;
pub mod mention;
pub mod merge;
pub mod mirror;
pub mod models;
pub mod remote;
pub mod repo;
pub mod sidebar;
mod text;

#[cfg(test)]
mod tests_core;
#[cfg(test)]
mod tests_kit;

use std::collections::BTreeMap;

/// Files on the cowork ref: path -> text.
pub type Files = BTreeMap<String, String>;
/// Changes to write: path -> new text, None deletes the file.
pub type Changes = BTreeMap<String, Option<String>>;

pub use date::Date;
pub use edit::{CoworkWrite, ReviewDraft, TaskDraft};
pub use front_matter::{FrontMatterDoc, FrontMatterValue};
pub use inbox::{InboxItem, InboxKind};
pub use mirror::MirrorRepo;
pub use models::{
    CoworkComment, CoworkSnapshot, CoworkTask, ReviewRequest, ReviewStatus, ReviewVerdict, TaskStatus, TeamMember, paths,
    task_order,
};
pub use repo::{CoworkError, CoworkRepo};
