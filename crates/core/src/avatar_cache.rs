//! The profile pictures found for people (Linux addition), kept on disk in
//! the state folder (`dirs::state()/avatars`), so they show at once on the
//! next start and the hosts are asked only now and then.
//!
//! One entry per host and email: `<key>.json` says when the host was asked
//! and which file holds the picture, `<key>-<content>.png`. The key is a
//! hash, so no email lands on disk. The content hash in the picture's name
//! gives a changed picture a new path (GPUI keeps decoded images by path).
//! "No picture" is kept too, for a shorter time.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// A picture is asked for again after a week.
pub const FOUND_LIFETIME: i64 = 7 * 86_400;
/// "No picture" is asked again after a day: someone may link their email.
pub const NOTHING_LIFETIME: i64 = 86_400;
/// Entries nobody looked at for this long are removed.
pub const FORGET_AFTER: i64 = 90 * 86_400;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// When the host was asked (Unix seconds).
    pub checked: i64,
    /// The picture's file name in the cache folder; None: the host has none.
    pub file: Option<String>,
}

impl Entry {
    /// Whether to ask the host again.
    pub fn due(&self, now: i64) -> bool {
        let life = if self.file.is_some() { FOUND_LIFETIME } else { NOTHING_LIFETIME };
        // A clock set back counts as due rather than fresh for years.
        now < self.checked || now - self.checked >= life
    }
}

pub struct Cache {
    dir: PathBuf,
}

impl Cache {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// `avatars` in the state folder.
    pub fn standard() -> Option<Self> {
        crate::dirs::state().map(|d| Self::new(d.join("avatars")))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The entry's name: host and email, both case-insensitive, hashed.
    pub fn key(host: &str, email: &str) -> String {
        let text = format!("{}\n{}", host.trim().to_lowercase(), email.trim().to_lowercase());
        hex(&Sha256::digest(text.as_bytes())[..16])
    }

    /// The entry, if there is one whose picture (if any) is still there.
    pub fn read(&self, host: &str, email: &str) -> Option<Entry> {
        let key = Self::key(host, email);
        let text = std::fs::read_to_string(self.dir.join(format!("{key}.json"))).ok()?;
        let v: Value = serde_json::from_str(&text).ok()?;
        let checked = v.get("checked")?.as_i64()?;
        let file = match v.get("file") {
            None | Some(Value::Null) => None,
            Some(Value::String(f)) if owned_by(f, &key) && self.dir.join(f).is_file() => Some(f.clone()),
            Some(_) => return None,
        };
        Some(Entry { checked, file })
    }

    /// Where the entry's picture is.
    pub fn picture(&self, entry: &Entry) -> Option<PathBuf> {
        entry.file.as_ref().map(|f| self.dir.join(f))
    }

    /// Keeps what the host said at `now`: the picture (PNG bytes) or that
    /// there is none. Older pictures of the entry are removed.
    pub fn store(&self, host: &str, email: &str, png: Option<&[u8]>, now: i64) -> io::Result<Entry> {
        std::fs::create_dir_all(&self.dir)?;
        let key = Self::key(host, email);
        let file = match png {
            Some(bytes) => {
                let name = format!("{key}-{}.png", hex(&Sha256::digest(bytes)[..8]));
                let path = self.dir.join(&name);
                if !path.is_file() {
                    write_atomic(&path, bytes)?;
                }
                Some(name)
            }
            None => None,
        };
        let meta = json!({ "checked": now, "file": file });
        write_atomic(&self.dir.join(format!("{key}.json")), meta.to_string().as_bytes())?;
        for name in self.names()? {
            if owned_by(&name, &key) && Some(&name) != file.as_ref() {
                let _ = std::fs::remove_file(self.dir.join(&name));
            }
        }
        Ok(Entry { checked: now, file })
    }

    /// Removes entries last asked about before `now - FORGET_AFTER`, their
    /// pictures, and pictures no entry names.
    pub fn prune(&self, now: i64) -> io::Result<()> {
        let names = match self.names() {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        let mut kept = std::collections::HashSet::new();
        for name in &names {
            let Some(key) = name.strip_suffix(".json") else { continue };
            let path = self.dir.join(name);
            let v: Option<Value> = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok());
            let checked = v.as_ref().and_then(|v| v.get("checked")?.as_i64());
            match checked {
                Some(c) if now - c < FORGET_AFTER => {
                    if let Some(f) = v.as_ref().and_then(|v| v.get("file")?.as_str()).filter(|f| owned_by(f, key)) {
                        kept.insert(f.to_string());
                    }
                }
                _ => {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        for name in names.iter().filter(|n| n.ends_with(".png") && !kept.contains(*n)) {
            let _ = std::fs::remove_file(self.dir.join(name));
        }
        Ok(())
    }

    fn names(&self) -> io::Result<Vec<String>> {
        Ok(std::fs::read_dir(&self.dir)?.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect())
    }
}

/// A picture file of the entry `key`: "<key>-<hex>.png", nothing else (a
/// changed .json can't point outside the folder).
fn owned_by(name: &str, key: &str) -> bool {
    name.strip_prefix(key)
        .and_then(|r| r.strip_prefix('-'))
        .and_then(|r| r.strip_suffix(".png"))
        .is_some_and(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Writes through a temporary file, so another window never reads half a file.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::credentials::tests::TempDir;

    const DAY: i64 = 86_400;

    fn cache() -> (TempDir, Cache) {
        let t = TempDir::new("avatars");
        let c = Cache::new(t.path.join("avatars"));
        (t, c)
    }

    #[test]
    fn found_pictures_live_a_week_and_nothing_a_day() {
        let found = Entry { checked: 1000, file: Some("k-ab.png".into()) };
        assert!(!found.due(1000 + 6 * DAY));
        assert!(found.due(1000 + 7 * DAY));
        let nothing = Entry { checked: 1000, file: None };
        assert!(!nothing.due(1000 + DAY - 1));
        assert!(nothing.due(1000 + DAY));
        // The clock went back: ask again.
        assert!(found.due(999));
    }

    #[test]
    fn keys_ignore_case_and_hold_no_email() {
        let k = Cache::key("GitHub.com", " Anna@Example.com");
        assert_eq!(k, Cache::key("github.com", "anna@example.com"));
        assert_ne!(k, Cache::key("gitlab.com", "anna@example.com"));
        assert_eq!(k.len(), 32);
        assert!(!k.contains("anna"));
    }

    #[test]
    fn keeps_pictures_and_nothing_across_starts() {
        let (_t, c) = cache();
        assert_eq!(c.read("github.com", "a@b.c"), None);
        let e = c.store("github.com", "a@b.c", Some(b"\x89PNG one"), 100).unwrap();
        let file = e.file.clone().unwrap();
        assert!(file.starts_with(&Cache::key("github.com", "a@b.c")));
        // Read back by a new cache on the same folder, as on the next start.
        let again = Cache::new(c.dir().to_path_buf());
        assert_eq!(again.read("GITHUB.COM", "A@B.C"), Some(e.clone()));
        assert_eq!(std::fs::read(again.picture(&e).unwrap()).unwrap(), b"\x89PNG one");
        // No email in any file name.
        let names: Vec<String> = std::fs::read_dir(c.dir()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert!(names.iter().all(|n| !n.contains('@')), "{names:?}");

        let none = c.store("github.com", "x@y.z", None, 200).unwrap();
        assert_eq!(c.read("github.com", "x@y.z"), Some(Entry { checked: 200, file: None }));
        assert_eq!(c.picture(&none), None);
    }

    #[test]
    fn a_new_picture_gets_a_new_file_and_the_old_one_goes() {
        let (_t, c) = cache();
        let old = c.store("github.com", "a@b.c", Some(b"old"), 1).unwrap();
        let other = c.store("github.com", "z@b.c", Some(b"old"), 1).unwrap();
        let new = c.store("github.com", "a@b.c", Some(b"new"), 2).unwrap();
        assert_ne!(old.file, new.file);
        assert!(!c.picture(&old).unwrap().exists());
        assert!(c.picture(&new).unwrap().exists());
        // Another person's file with the same picture stays.
        assert!(c.picture(&other).unwrap().exists());
        // The host now has none: the picture goes too.
        c.store("github.com", "a@b.c", None, 3).unwrap();
        assert!(!c.picture(&new).unwrap().exists());
        assert_eq!(c.read("github.com", "a@b.c").unwrap().file, None);
    }

    #[test]
    fn a_missing_or_foreign_file_means_no_entry() {
        let (_t, c) = cache();
        let e = c.store("github.com", "a@b.c", Some(b"pic"), 1).unwrap();
        std::fs::remove_file(c.picture(&e).unwrap()).unwrap();
        assert_eq!(c.read("github.com", "a@b.c"), None);
        // A .json pointing outside the folder is ignored.
        let key = Cache::key("github.com", "q@b.c");
        std::fs::write(c.dir().join(format!("{key}.json")), r#"{"checked":1,"file":"../../etc/passwd"}"#).unwrap();
        assert_eq!(c.read("github.com", "q@b.c"), None);
        std::fs::write(c.dir().join(format!("{key}.json")), "garbage").unwrap();
        assert_eq!(c.read("github.com", "q@b.c"), None);
    }

    #[test]
    fn prune_forgets_old_entries_and_stray_pictures() {
        let (_t, c) = cache();
        c.prune(0).unwrap(); // no folder yet
        let old = c.store("github.com", "old@b.c", Some(b"o"), 0).unwrap();
        let recent = c.store("github.com", "new@b.c", Some(b"n"), FORGET_AFTER).unwrap();
        std::fs::write(c.dir().join("stray-00.png"), b"x").unwrap();
        c.prune(FORGET_AFTER + DAY).unwrap();
        assert_eq!(c.read("github.com", "old@b.c"), None);
        assert!(!c.picture(&old).unwrap().exists());
        assert_eq!(c.read("github.com", "new@b.c"), Some(recent));
        assert!(!c.dir().join("stray-00.png").exists());
    }
}
