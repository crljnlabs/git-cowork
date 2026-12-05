//! `git cowork`: the team's tasks and review requests from the terminal.
//! Same data as the app (refs/cowork/main), written the same way, through
//! git-cowork-core. Port of the Mac app's GitCoworkCLI / GitCoworkCLIKit.
//!
//! The binary is `git-cowork-cli` for now, since `git-cowork` is the app's
//! binary; packaging will install it as `git-cowork-cli` and/or as the
//! `git cowork` subcommand later. Its messages say `git cowork`, as on the Mac.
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
pub mod output;
pub mod people;
pub mod spec;
pub mod start;

#[cfg(test)]
mod tests;
