//! The keys commits can be signed with on this computer, for picking one by
//! its name instead of typing an ID (this app's own, asked for by the user).
//! GPG lists its own; those for SSH come from the app, which knows the agent.

use std::process::Stdio;

use crate::git_config::Config;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Gpg,
    Ssh,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigningKey {
    pub kind: Kind,
    /// What goes into user.signingkey.
    pub value: String,
    /// Whose it is, or for SSH what it is called.
    pub name: String,
    /// What tells it from another one of the same name.
    pub detail: String,
    /// Everything else a git config may have for it: GPG's IDs and
    /// fingerprints, its subkeys' too; an SSH key's files and the key itself.
    pub known_as: Vec<String>,
    /// Seconds since 1970.
    pub expires: Option<i64>,
    /// Not expired, revoked or for encryption only.
    pub usable: bool,
}

/// GPG's keys with a private half here. None without GPG. Starts gpg: not
/// for the UI's thread.
pub fn gpg_keys(config: &Config) -> Vec<SigningKey> {
    // The one git starts.
    let set = ["gpg.openpgp.program", "gpg.program"].into_iter().map(|k| config.text(k)).find(|p| !p.is_empty());
    let program = set.map(crate::dirs::untilde).unwrap_or_else(|| "gpg".into());
    let mut c = crate::run::program(program);
    c.args(["--batch", "--no-tty", "--with-colons", "--list-secret-keys"]).stdin(Stdio::null());
    c.output().map(|o| parse_gpg(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

/// `gpg --with-colons`: a key's line, its fingerprint and names, then the
/// same for its subkeys (GnuPG's doc/DETAILS).
fn parse_gpg(out: &str) -> Vec<SigningKey> {
    let mut keys: Vec<SigningKey> = vec![];
    for line in out.lines() {
        let f: Vec<&str> = line.split(':').collect();
        let at = |i: usize| f.get(i).copied().unwrap_or("");
        match at(0) {
            "sec" => keys.push(SigningKey {
                kind: Kind::Gpg,
                value: at(4).into(),
                name: String::new(),
                detail: at(4).into(),
                known_as: vec![at(4).into()],
                expires: at(6).parse().ok().filter(|t| *t > 0),
                // A capital letter: the key as a whole can do it.
                usable: !at(1).starts_with(['e', 'r', 'd', 'i', 'n']) && at(11).contains('S'),
            }),
            "ssb" => keys.iter_mut().last().into_iter().for_each(|k| k.known_as.push(at(4).into())),
            "fpr" => keys.iter_mut().last().into_iter().for_each(|k| k.known_as.push(at(9).into())),
            "uid" => {
                if let Some(k) = keys.last_mut().filter(|k| k.name.is_empty()) {
                    k.name = unescape(at(9));
                }
            }
            _ => {}
        }
    }
    keys
}

/// `\x3a` is a colon in a name.
fn unescape(s: &str) -> String {
    let mut out: Vec<u8> = vec![];
    let mut rest = s.as_bytes();
    while let Some((&b, more)) = rest.split_first() {
        let code = rest.strip_prefix(b"\\x").and_then(|r| r.get(..2)).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match code {
            Some(c) => {
                out.push(c);
                rest = &rest[4..];
            }
            None => {
                out.push(b);
                rest = more;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The key a git config means by `value`.
pub fn find<'a>(keys: &'a [SigningKey], value: &str) -> Option<&'a SigningKey> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    // GPG takes an ID with 0x before it, one subkey with ! after it, any
    // case, and the end of a fingerprint.
    let id = value.strip_prefix("0x").unwrap_or(value).trim_end_matches('!').replace(' ', "").to_ascii_uppercase();
    let is_id = id.len() >= 8 && id.chars().all(|c| c.is_ascii_hexdigit());
    let path = crate::dirs::untilde(value).to_string_lossy().into_owned();
    keys.iter().find(|k| match k.kind {
        Kind::Gpg if is_id => k.known_as.iter().any(|a| a.ends_with(&id)),
        Kind::Gpg => value.contains('@') && k.name.contains(value),
        // "key::" before it, a comment after it.
        Kind::Ssh => k.value == value || k.known_as.iter().any(|a| *a == path || value.strip_prefix("key::").unwrap_or(value).starts_with(a.as_str())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "\
sec:u:255:22:1111222233334444:1700000000:1858719405::u:::scSC:::+:::ed25519:::0:
fpr:::::::::AAAABBBBCCCCDDDDEEEEFFFF1111222233334444:
grp:::::::::00:
uid:u::::1700000000::HASH::Sam Doe <sam@example.com>::::::::::0:
uid:u::::1700000000::HASH::Sam Doe <other@example.com>::::::::::0:
ssb:u:255:18:5555666677778888:1700000000:1858719405:::::e:::+:::cv25519::
fpr:::::::::9999000099990000999900005555666677778888:
sec:e:255:22:AAAA0000AAAA0000:1600000000:1600000001::u:::sc:::+:::ed25519:::0:
uid:e::::1600000000::HASH::Work\\x3a Sam <sam@work.example>::::::::::0:
sec:u:255:18:BBBB0000BBBB0000:1600000000:::u:::eE:::+:::cv25519:::0:
uid:u::::1600000000::HASH::Only for mail <mail@example.com>::::::::::0:
";

    #[test]
    fn gpg_lists_whose_keys_there_are() {
        let keys = parse_gpg(LIST);
        assert_eq!(keys.iter().map(|k| (k.name.as_str(), k.value.as_str(), k.usable)).collect::<Vec<_>>(), [
            ("Sam Doe <sam@example.com>", "1111222233334444", true),
            ("Work: Sam <sam@work.example>", "AAAA0000AAAA0000", false),
            ("Only for mail <mail@example.com>", "BBBB0000BBBB0000", false),
        ]);
        assert_eq!((keys[0].expires, keys[2].expires), (Some(1858719405), None));
        assert!(parse_gpg("").is_empty());
    }

    #[test]
    fn a_key_is_found_by_everything_git_takes_for_it() {
        let mut keys = parse_gpg(LIST);
        keys.push(SigningKey {
            kind: Kind::Ssh,
            value: "/home/sam/.ssh/id".into(),
            name: "sam@laptop".into(),
            detail: "id".into(),
            known_as: vec!["/home/sam/.ssh/id".into(), "/home/sam/.ssh/id.pub".into(), "ssh-ed25519 AAAAkey".into()],
            expires: None,
            usable: true,
        });
        let name = |v: &str| find(&keys, v).map(|k| k.name.as_str());
        for v in ["1111222233334444", "0x1111222233334444", "33334444", "AAAABBBBCCCCDDDDEEEEFFFF1111222233334444", "aaaa bbbb cccc dddd eeee ffff 1111 2222 3333 4444", "5555666677778888!", "sam@example.com"] {
            assert_eq!(name(v), Some("Sam Doe <sam@example.com>"), "{v}");
        }
        for v in ["/home/sam/.ssh/id", "/home/sam/.ssh/id.pub", "ssh-ed25519 AAAAkey", "key::ssh-ed25519 AAAAkey sam@laptop"] {
            assert_eq!(name(v), Some("sam@laptop"), "{v}");
        }
        for v in ["", "4444", "CCCC0000CCCC0000", "/home/sam/.ssh/other", "ssh-ed25519 AAAAother"] {
            assert_eq!(name(v), None, "{v}");
        }
    }
}
