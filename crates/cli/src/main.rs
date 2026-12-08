//! `git cowork`: the team's tasks and review requests from the terminal
//! (main.swift). Same data as the app (refs/cowork/main), written the same way.
//!
//! Built as `git-cowork-cli` (`git-cowork` is the app's binary in the
//! workspace); the package installs it as `git-cowork`, the app in
//! `/usr/lib/git-cowork/` (`git cowork open`).

use git_cowork_cli::args::{Args, CliError};
use git_cowork_cli::commands::{self, Commands};
use git_cowork_cli::output::say;
use git_cowork_cli::spec;
use git_cowork_core::cowork::{CoworkRepo, ReviewVerdict, TaskStatus, remote};
use git_cowork_core::run;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
usage: git cowork <command> [options]

Tasks
  list [--mine] [--assignee WHO] [--status S] [--label L] [--all]
                                 open tasks (--all includes done)
  show <ID>                      a task or review, with comments
  new <title> [--status S] [--assign WHO] [--label L]... [--body TEXT]
                                 prints the new task's id
  edit <ID> [--title T] [--body TEXT] [--status S] [--assign WHO]
            [--label L | --label -L]... [--branch NAME|none]
  move <ID> <status>             backlog, todo, doing, review, done
  assign <ID> <WHO>              WHO: me, none, an email, or a teammate's handle
  done <ID>
  comment <ID> <text>            on a task or a review
  start <ID> [--worktree] [--worktree-path PATH]
                                 check out (or create) the task's branch here,
                                 or in its own worktree; links it, moves the
                                 task to doing and assigns it to you

Reviews
  reviews [--waiting | --mine | --all]
                                 open reviews (--waiting: asked of you)
  review <branch> --to WHO[,WHO] [--base B] [--title T] [--body TEXT] [--task ID]
  approve <R-ID> [comment]
  changes <R-ID> <what should change>

Other
  open [PATH]                    open the app on this repository (or PATH)
  inbox                          assigned to you, review requests, @mentions, replies
  sync                           fetch, merge and push the shared tasks now

Options
  --json         machine-readable output (for agents and scripts)
  --sync         fetch teammates' changes before reading
  --no-sync      don't push after a change (it goes out with the next sync)
  --remote NAME  remote to sync with (default: git config cowork.remote, else a
                 remote that already has tasks, else origin; same as the app)
  -C PATH        run in another repository

Titles and comments don't need quotes: git cowork new Fix login bug.
Tasks live in the repository on refs/cowork/main and sync through your
normal remote. Your identity is git config user.email.";

/// Commands that write, and so need an identity.
const WRITES: &[&str] = &["new", "edit", "move", "assign", "done", "comment", "start", "review", "approve", "changes"];

fn fail(message: &str, code: u8) -> ExitCode {
    eprintln!("git-cowork: {message}");
    ExitCode::from(code)
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match Args::parse(&argv) {
        Ok(a) => a,
        Err(CliError::Usage(m) | CliError::Failed(m)) => return fail(&format!("{m}\n\n{USAGE}"), 2),
    };

    let typed = match args.positional.first() {
        Some(t) if !args.flag("help") && t != "help" => t.clone(),
        _ => {
            say(USAGE);
            return ExitCode::from(if args.positional.is_empty() && !args.flag("help") { 2 } else { 0 });
        }
    };
    if let Err(CliError::Usage(m) | CliError::Failed(m)) = spec::check(&args) {
        return fail(&format!("{m} (see git cowork help)"), 2);
    }
    let command = spec::canonical(&typed).unwrap_or_else(|| typed.clone());

    // Linux and Windows: no repository needed, the app shows its welcome screen
    // for a folder that isn't one.
    if command == "open" {
        let path = args.positional.get(1).map(String::as_str).or(args.value("C")).unwrap_or(".");
        return match git_cowork_cli::open::open(std::path::Path::new(path)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(m) => fail(&m, 1),
        };
    }

    let start = match args.value("C") {
        Some(c) => PathBuf::from(c),
        None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    };
    let top = run::execute(&start, &["rev-parse", "--show-toplevel"], None);
    let top_line = top.text().trim().to_string();
    if !top.ok() || top_line.is_empty() {
        return fail("not in a git repository", 1);
    }
    let root = PathBuf::from(top_line);

    let me = CoworkRepo::identity(&root);
    if me.email.is_empty() && WRITES.contains(&command.as_str()) {
        return fail("set your email first: git config user.email you@example.com", 1);
    }

    // Same remote as the app: --remote, else the app's choice.
    let remote = match args.value("remote") {
        Some(r) => Some(r.to_string()),
        None => remote::choose(&root).remote,
    };

    let c = Commands { repo: CoworkRepo::new(root, me), remote, args };
    let result = match command.as_str() {
        "list" => c.list(),
        "show" => c.show(),
        "new" => c.new_task(),
        "edit" => c.edit(None, None),
        "move" => c.args.arg(2, "status").and_then(|s| commands::status(&s)).and_then(|s| c.edit(Some(s), None)),
        "assign" => c.args.arg(2, "who (me, none or an email)").and_then(|w| c.assign(&w)),
        "done" => c.edit(Some(TaskStatus::Done), None),
        "comment" => c.comment(),
        "start" => c.start(),
        "reviews" => c.reviews(),
        "review" => c.request_review(),
        "approve" => c.verdict(ReviewVerdict::Approved),
        "changes" => c.verdict(ReviewVerdict::ChangesRequested),
        "inbox" => c.inbox(),
        "sync" => c.sync(),
        _ => return fail(&format!("unknown command {typed}\n\n{USAGE}"), 2),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(CliError::Usage(m)) => fail(&format!("{m} (see git cowork help)"), 2),
        Err(CliError::Failed(m)) => fail(&m, 1),
    }
}
