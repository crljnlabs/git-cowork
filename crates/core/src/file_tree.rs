//! FileTree.swift: turns a flat list of changes into rows for path or tree
//! mode, sorted like FileViewControls' "Sort by" menu.

use crate::i18n::tr;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};

use crate::status::{FileChange, FileStatus};

/// How changed files are listed (FileViewMode).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileViewMode {
    #[default]
    Path,
    Tree,
}

/// How files are ordered (FileSortMode).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileSortMode {
    #[default]
    Path,
    Name,
    Status,
}

impl FileSortMode {
    pub const ALL: [FileSortMode; 3] = [FileSortMode::Path, FileSortMode::Name, FileSortMode::Status];

    pub fn title(self) -> &'static str {
        match self {
            FileSortMode::Path => tr("Path"),
            FileSortMode::Name => tr("File Name"),
            FileSortMode::Status => tr("Status"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Folder {
    pub id: String,
    /// May be "a/b/c" when single-child folders are merged.
    pub name: String,
    /// Full path from the repository root.
    pub path: String,
    pub depth: usize,
    /// Everything below this folder.
    pub files: Vec<FileChange>,
    pub collapsed: bool,
}

/// One visible row: a folder (tree mode) or a file.
#[derive(Debug, Clone, PartialEq)]
pub enum FileListItem {
    Folder(Folder),
    File(FileChange, usize),
}

/// localizedStandardCompare: case-insensitive, numbers by value.
fn standard_cmp(a: &str, b: &str) -> Ordering {
    crate::git::natural_cmp(&a.to_lowercase(), &b.to_lowercase())
}

pub fn sorted(files: &[FileChange], sort: FileSortMode) -> Vec<FileChange> {
    let mut v = files.to_vec();
    match sort {
        FileSortMode::Path => v.sort_by(|a, b| standard_cmp(&a.path, &b.path)),
        FileSortMode::Name => v.sort_by(|a, b| standard_cmp(a.file_name(), b.file_name()).then_with(|| a.path.cmp(&b.path))),
        FileSortMode::Status => v.sort_by(|a, b| status_rank(a.status).cmp(&status_rank(b.status)).then_with(|| standard_cmp(&a.path, &b.path))),
    }
    v
}

fn status_rank(s: FileStatus) -> u8 {
    match s {
        FileStatus::Conflicted => 0,
        FileStatus::Modified | FileStatus::TypeChanged | FileStatus::Unknown => 1,
        FileStatus::Added | FileStatus::Copied | FileStatus::Untracked => 2,
        FileStatus::Deleted => 3,
        FileStatus::Renamed => 4,
    }
}

#[derive(Default)]
struct Node {
    children: BTreeMap<String, Node>,
    files: Vec<FileChange>,
    all: Vec<FileChange>,
}

/// `scope` keeps folder ids unique when one list shows several sections.
pub fn items(files: &[FileChange], mode: FileViewMode, sort: FileSortMode, collapsed: &HashSet<String>, scope: &str) -> Vec<FileListItem> {
    match mode {
        FileViewMode::Path => sorted(files, sort).into_iter().map(|f| FileListItem::File(f, 0)).collect(),
        FileViewMode::Tree => {
            let mut root = Node::default();
            for f in files {
                let mut node = &mut root;
                node.all.push(f.clone());
                for part in f.directory().split('/').filter(|s| !s.is_empty()) {
                    node = node.children.entry(part.to_string()).or_default();
                    node.all.push(f.clone());
                }
                node.files.push(f.clone());
            }
            let mut out = Vec::new();
            emit(&root, "", 0, sort, collapsed, scope, &mut out);
            out
        }
    }
}

fn emit(node: &Node, path: &str, depth: usize, sort: FileSortMode, collapsed: &HashSet<String>, scope: &str, out: &mut Vec<FileListItem>) {
    let mut names: Vec<&String> = node.children.keys().collect();
    names.sort_by(|a, b| standard_cmp(a, b));
    for name in names {
        let mut child = &node.children[name];
        let mut label = name.clone();
        let mut full = if path.is_empty() { name.clone() } else { format!("{path}/{name}") };
        // Merge chains like "Sources/GitCowork/Views" into one row.
        while child.files.is_empty() && child.children.len() == 1 {
            let (n, next) = child.children.iter().next().expect("one child");
            label = format!("{label}/{n}");
            full = format!("{full}/{n}");
            child = next;
        }
        let id = format!("dir:{scope}:{full}");
        let is_collapsed = collapsed.contains(&id);
        out.push(FileListItem::Folder(Folder { id, name: label, path: full.clone(), depth, files: child.all.clone(), collapsed: is_collapsed }));
        if !is_collapsed {
            emit(child, &full, depth + 1, sort, collapsed, scope, out);
        }
    }
    let by = if sort == FileSortMode::Path { FileSortMode::Name } else { sort };
    for f in sorted(&node.files, by) {
        out.push(FileListItem::File(f, depth));
    }
}

/// Adds or removes `id` (a folder row's click).
pub fn toggle(id: &str, set: &mut HashSet<String>) {
    if !set.remove(id) {
        set.insert(id.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::Area;

    fn f(path: &str, status: FileStatus) -> FileChange {
        FileChange { path: path.into(), old_path: None, status, area: Area::Unstaged }
    }

    fn rows(items: &[FileListItem]) -> Vec<String> {
        items
            .iter()
            .map(|i| match i {
                FileListItem::Folder(d) => format!("{}{}/ ({})", "  ".repeat(d.depth), d.name, d.files.len()),
                FileListItem::File(c, depth) => format!("{}{}", "  ".repeat(*depth), c.file_name()),
            })
            .collect()
    }

    #[test]
    fn path_mode_sorts() {
        let files = [f("b/z.txt", FileStatus::Added), f("a10.txt", FileStatus::Modified), f("a9.txt", FileStatus::Deleted), f("B/a.txt", FileStatus::Conflicted)];
        let paths = |s| sorted(&files, s).into_iter().map(|c| c.path).collect::<Vec<_>>();
        assert_eq!(paths(FileSortMode::Path), ["a9.txt", "a10.txt", "B/a.txt", "b/z.txt"]);
        assert_eq!(paths(FileSortMode::Name), ["B/a.txt", "a9.txt", "a10.txt", "b/z.txt"]);
        assert_eq!(paths(FileSortMode::Status), ["B/a.txt", "a10.txt", "b/z.txt", "a9.txt"]);
    }

    #[test]
    fn tree_merges_single_child_folders() {
        let files = [
            f("Sources/App/Views/a.swift", FileStatus::Modified),
            f("Sources/App/Views/b.swift", FileStatus::Modified),
            f("Sources/App/main.swift", FileStatus::Modified),
            f("README.md", FileStatus::Modified),
            f("docs/x/y/z.md", FileStatus::Added),
        ];
        let out = items(&files, FileViewMode::Tree, FileSortMode::Path, &HashSet::new(), "s");
        assert_eq!(
            rows(&out),
            ["docs/x/y/ (1)", "  z.md", "Sources/App/ (3)", "  Views/ (2)", "    a.swift", "    b.swift", "  main.swift", "README.md"]
        );
        let FileListItem::Folder(d) = &out[2] else { panic!() };
        assert_eq!((d.id.as_str(), d.path.as_str()), ("dir:s:Sources/App", "Sources/App"));
    }

    #[test]
    fn collapsed_folders_hide_their_rows() {
        let files = [f("a/b.txt", FileStatus::Modified), f("a/c/d.txt", FileStatus::Modified), f("e.txt", FileStatus::Modified)];
        let mut collapsed = HashSet::new();
        toggle("dir::a", &mut collapsed);
        let out = items(&files, FileViewMode::Tree, FileSortMode::Path, &collapsed, "");
        assert_eq!(rows(&out), ["a/ (2)", "e.txt"]);
        toggle("dir::a", &mut collapsed);
        assert!(collapsed.is_empty());
    }
}
