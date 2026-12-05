//! What each `git cowork` command accepts (CommandSpec.swift), so a typo
//! like `--asign` is an error instead of being silently ignored.

use crate::args::{Args, CliError};

/// Options every command takes.
pub const COMMON: &[&str] = &["json", "sync", "no-sync", "remote", "C", "help"];

struct Spec {
    options: &'static [&'static str],
    /// Most positional words after the command; None = free text at the end.
    max_args: Option<usize>,
}

fn spec(name: &str) -> Option<Spec> {
    let (options, max_args): (&'static [&'static str], Option<usize>) = match name {
        "list" => (&["mine", "assignee", "status", "label", "all"], Some(0)),
        "show" => (&[], Some(1)),
        "new" => (&["status", "assign", "label", "body"], None),
        "edit" => (&["title", "body", "status", "assign", "label", "branch"], Some(1)),
        "move" => (&[], Some(2)),
        "assign" => (&[], Some(2)),
        "done" => (&[], Some(1)),
        "comment" => (&[], None),
        "start" => (&["worktree", "worktree-path"], Some(1)),
        "reviews" => (&["waiting", "mine", "all"], Some(0)),
        "review" => (&["to", "base", "title", "body", "task"], Some(1)),
        "approve" => (&[], None),
        "changes" => (&[], None),
        "inbox" => (&[], Some(0)),
        "sync" => (&[], Some(0)),
        "open" => (&[], Some(1)),
        _ => return None,
    };
    Some(Spec { options, max_args })
}

fn alias(command: &str) -> Option<&'static str> {
    match command {
        "ls" | "tasks" => Some("list"),
        "add" => Some("new"),
        "status" => Some("move"),
        _ => None,
    }
}

/// The command's main name ("ls" -> "list"), or None if there's no such command.
pub fn canonical(command: &str) -> Option<String> {
    let name = alias(command).unwrap_or(command);
    spec(name).map(|_| name.to_string())
}

/// A usage error for an unknown command, an option the command doesn't
/// take, or extra words after its arguments.
pub fn check(args: &Args) -> Result<(), CliError> {
    let Some(command) = args.positional.first() else { return Ok(()) };
    let Some(spec) = canonical(command).and_then(|n| spec(&n)) else {
        return Err(CliError::usage(format!("unknown command {command}")));
    };
    // option_names is sorted, so the first bad one is the smallest, as in Swift.
    if let Some(bad) = args.option_names().into_iter().find(|o| !spec.options.contains(&o.as_str()) && !COMMON.contains(&o.as_str())) {
        let dashes = if bad == "C" { "-" } else { "--" };
        return Err(CliError::usage(format!("{command} doesn't take {dashes}{bad}")));
    }
    if let Some(max) = spec.max_args
        && args.positional.len() - 1 > max
    {
        let extra = args.positional[max + 1..].join(" ");
        return Err(CliError::usage(format!("too many arguments for {command}: {extra}")));
    }
    Ok(())
}
