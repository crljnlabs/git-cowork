//! `git cowork`: the team's tasks and review requests from the terminal.
//! Same data as the app (refs/cowork/main), written the same way, through
//! git-cowork-core. Port of the Mac app's GitCoworkCLI / GitCoworkCLIKit.
//!
//! Cargo builds it as `git-cowork-cli` (`git-cowork` is the app's binary
//! there); the package installs it as `git-cowork`, so `git cowork` finds it,
//! and the app in `/usr/lib/git-cowork/`, started by `git cowork open`
//! (packaging/aur/PKGBUILD). Its messages say `git cowork`, as on the Mac.
//!
//! | Rust | Swift |
//! |---|---|
//! | `args.rs` | GitCoworkCLIKit/Args.swift |
//! | `spec.rs` | GitCoworkCLIKit/CommandSpec.swift |
//! | `people.rs` | GitCoworkCLIKit/People.swift |
//! | `commands.rs` | GitCoworkCLI/Commands.swift |
//! | `output.rs`, `json.rs` | GitCoworkCLI/Output.swift (JSONSerialization) |
//! | `start.rs` | GitCoworkCore/TaskStart.swift, refs part of Parsers.parseRefs |
//! | `main.rs` | GitCoworkCLI/main.swift |

pub mod args;
pub mod commands;
pub mod json;
pub mod open;
pub mod output;
pub mod people;
pub mod spec;
pub mod start;

#[cfg(test)]
mod tests;
