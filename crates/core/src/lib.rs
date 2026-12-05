//! Everything of git-cowork that needs no UI: reading a repository with the
//! git CLI, the commit graph layout, and (later) the shared tasks and reviews
//! on refs/cowork/main. Mirrors GitCoworkCore of the Mac app.

pub mod diff;
pub mod git;
pub mod graph;
pub mod history;
pub mod run;
pub mod stash;
pub mod status;
pub mod undo;
