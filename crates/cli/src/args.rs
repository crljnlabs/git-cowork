//! Minimal argument parsing (Args.swift): positional words plus `--flag`,
//! `--key value`, `--key=value` and repeatable `--key value`. No dependencies.

use std::collections::{BTreeSet, HashMap, HashSet};

/// What went wrong, and so the exit code (CLIError.swift).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    /// Wrong use of the command: exit code 2.
    Usage(String),
    /// The command ran but couldn't do it: exit code 1.
    Failed(String),
}

impl CliError {
    pub fn usage(m: impl Into<String>) -> Self {
        CliError::Usage(m.into())
    }
    pub fn failed(m: impl Into<String>) -> Self {
        CliError::Failed(m.into())
    }
}

#[derive(Debug, Clone, Default)]
pub struct Args {
    pub positional: Vec<String>,
    values: HashMap<String, Vec<String>>,
    flags: HashSet<String>,
}

/// Options that take a value; everything else starting with "--" is a flag.
pub const VALUED: &[&str] =
    &["status", "assign", "assignee", "label", "body", "title", "branch", "to", "base", "task", "remote", "C", "worktree-path"];

fn is_valued(name: &str) -> bool {
    VALUED.contains(&name)
}

impl Args {
    pub fn parse<S: AsRef<str>>(argv: &[S]) -> Result<Args, CliError> {
        let argv: Vec<&str> = argv.iter().map(AsRef::as_ref).collect();
        let mut out = Args::default();
        let mut i = 0;
        while i < argv.len() {
            let a = argv[i];
            i += 1;
            if a == "--" {
                out.positional.extend(argv[i..].iter().map(|s| s.to_string()));
                break;
            }
            if a == "-C" || a == "-h" || a.starts_with("--") {
                let name = match a {
                    "-C" => "C",
                    "-h" => "help",
                    _ => &a[2..],
                };
                if let Some((key, value)) = name.split_once('=') {
                    if !is_valued(key) {
                        return Err(CliError::usage(format!("--{key} doesn't take a value")));
                    }
                    out.values.entry(key.to_string()).or_default().push(value.to_string());
                } else if is_valued(name) {
                    let Some(value) = argv.get(i) else {
                        return Err(CliError::usage(format!("--{name} needs a value")));
                    };
                    out.values.entry(name.to_string()).or_default().push(value.to_string());
                    i += 1;
                } else {
                    out.flags.insert(name.to_string());
                }
            } else if a.chars().count() > 1 && a.starts_with('-') {
                return Err(CliError::usage(format!("unknown option {a} (put -- before text that starts with -)")));
            } else {
                out.positional.push(a.to_string());
            }
        }
        Ok(out)
    }

    pub fn flag(&self, name: &str) -> bool {
        self.flags.contains(name)
    }

    /// The last value given for `name`.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).and_then(|v| v.last()).map(String::as_str)
    }

    /// Every value given for `name`, in order.
    pub fn all(&self, name: &str) -> Vec<String> {
        self.values.get(name).cloned().unwrap_or_default()
    }

    /// Every option given, without the dashes, sorted.
    pub fn option_names(&self) -> BTreeSet<String> {
        self.flags.iter().chain(self.values.keys()).cloned().collect()
    }

    /// Positional argument `i`, or a usage error naming what's missing.
    pub fn arg(&self, i: usize, what: &str) -> Result<String, CliError> {
        self.positional.get(i).cloned().ok_or_else(|| CliError::usage(format!("missing {what}")))
    }

    /// Positional words from `i` on, joined with spaces: `new Fix login bug`
    /// gives the title "Fix login bug" without quotes.
    pub fn text(&self, from: usize) -> String {
        self.positional.iter().skip(from).cloned().collect::<Vec<_>>().join(" ").trim().to_string()
    }
}
