//! Profile pictures instead of initials (Linux addition: the Mac draws
//! initials only). Looked up in the background on the repository's host
//! (core `host::avatars`), kept on disk (core `avatar_cache`), and held here
//! by email for drawing.
//!
//! Drawing only calls `picture(email)`: a map lookup, no disk, no network.
//! Windows name the people they show with `look_up`. Each host and email is
//! looked at once and then rests for an hour; the disk entry decides whether
//! the host is asked again (a week for a picture, a day for none).

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

use gpui_kit::*;

use git_cowork_core::avatar_cache::Cache;
use git_cowork_core::host::avatars::{self as av, Answer, Place, Step};
use git_cowork_core::host::{HostAccount, is_rate_limited};
use git_cowork_core::remote_links::HostKind;

use crate::theme::{self, Palette};

/// How long a person rests after a look, whatever came of it.
const REST: Duration = Duration::from_secs(3600);
/// After a failure (offline, server error): try again sooner.
const RETRY: Duration = Duration::from_secs(15 * 60);
/// A rate-limited host is left alone this long (HostPollRules.rateLimitPause).
const PAUSE: Duration = Duration::from_secs(600);
/// People looked up per call; the rest come with the next call.
const MAX_PEOPLE: usize = 200;
/// People asked about at once.
const AT_ONCE: usize = 6;

/// Someone to find a picture for: their email and, if known, one of their
/// commits in the repository.
#[derive(Debug, Clone)]
pub struct Person {
    pub email: String,
    pub sha: Option<String>,
}

impl Person {
    pub fn new(email: &str, sha: Option<&str>) -> Self {
        Self { email: email.trim().to_lowercase(), sha: sha.map(str::to_string) }
    }
}

/// Lower-cased email → the host the picture came from, and its file.
type Pictures = HashMap<String, (String, Arc<Path>)>;

static PICTURES: LazyLock<RwLock<Pictures>> = LazyLock::new(Default::default);

#[derive(Default)]
struct Book {
    /// "host\nemail" → when to look again.
    next: HashMap<String, Instant>,
    /// "host\nemail" being looked up now.
    busy: HashSet<String>,
    /// Host → asked to slow down until then.
    paused: HashMap<String, Instant>,
    pruned: bool,
}

static BOOK: LazyLock<Mutex<Book>> = LazyLock::new(Default::default);

fn book() -> std::sync::MutexGuard<'static, Book> {
    BOOK.lock().unwrap_or_else(|e| e.into_inner())
}

fn key(host: &str, email: &str) -> String {
    format!("{host}\n{email}")
}

/// The person's picture, if one was found: for drawing.
pub fn picture(email: &str) -> Option<Arc<Path>> {
    if email.is_empty() {
        return None;
    }
    let map = PICTURES.read().ok()?;
    map.get(&email.trim().to_lowercase()).map(|(_, p)| p.clone())
}

fn show(email: &str, host: &str, path: PathBuf) -> bool {
    let mut map = PICTURES.write().unwrap_or_else(|e| e.into_inner());
    if map.get(email).is_some_and(|(_, p)| **p == *path) {
        return false;
    }
    map.insert(email.to_string(), (host.to_string(), Arc::from(path.as_path())));
    true
}

/// The host has none (any more): drop a picture it gave earlier, keep one
/// from another host.
fn hide(email: &str, host: &str) -> bool {
    let mut map = PICTURES.write().unwrap_or_else(|e| e.into_inner());
    if map.get(email).is_some_and(|(h, _)| h == host) {
        map.remove(email);
        return true;
    }
    false
}

/// Looks up the pictures of `people` for a repository on `place` that are
/// due, in the background. `network`: the host may be asked; else only
/// what's on disk shows. Cheap when nothing is due.
pub fn look_up(place: Place, account: Option<HostAccount>, people: Vec<Person>, network: bool, cx: &mut App) {
    if people.is_empty() {
        return;
    }
    let now = Instant::now();
    let todo: Vec<Person> = {
        let mut b = book();
        let mut seen = HashSet::new();
        let mut todo = Vec::new();
        for p in people {
            if p.email.is_empty() || !seen.insert(p.email.clone()) {
                continue;
            }
            let k = key(&place.host, &p.email);
            if b.busy.contains(&k) || b.next.get(&k).is_some_and(|t| *t > now) {
                continue;
            }
            b.busy.insert(k);
            todo.push(p);
            if todo.len() >= MAX_PEOPLE {
                break;
            }
        }
        todo
    };
    if todo.is_empty() {
        return;
    }
    cx.spawn(async move |cx| run(place, account, todo, network, cx).await).detach();
}

/// What came of looking someone up.
enum Outcome {
    Picture(PathBuf),
    Nothing,
    /// No step could tell; nothing kept.
    Unknown,
    RateLimited,
    Failed,
}

async fn run(place: Place, account: Option<HostAccount>, people: Vec<Person>, network: bool, cx: &mut AsyncApp) {
    let host = place.host.clone();
    let Some(cache) = Cache::standard() else {
        finish(&host, &people, REST);
        return;
    };
    let bg = cx.background_executor().clone();

    // What's on disk shows at once; the host is asked about what's due.
    let prune = !std::mem::replace(&mut book().pruned, true);
    let (dir, list, h) = (cache.dir().to_path_buf(), people.clone(), host.clone());
    let (shown, due) = bg
        .spawn(async move {
            let cache = Cache::new(dir);
            let now = unix_now();
            if prune {
                let _ = cache.prune(now);
            }
            let mut shown = Vec::new();
            let mut due = Vec::new();
            for p in list {
                match cache.read(&h, &p.email) {
                    Some(e) => {
                        if let Some(path) = cache.picture(&e) {
                            shown.push((p.email.clone(), path));
                        }
                        if e.due(now) {
                            due.push(p);
                        }
                    }
                    None => due.push(p),
                }
            }
            (shown, due)
        })
        .await;
    let mut changed = false;
    for (email, path) in shown {
        changed |= show(&email, &host, path);
    }
    if changed {
        cx.update(|cx| cx.refresh_windows());
    }
    let due_set: HashSet<String> = due.iter().map(|p| p.email.clone()).collect();
    let fresh: Vec<Person> = people.into_iter().filter(|p| !due_set.contains(&p.email)).collect();
    finish(&host, &fresh, REST);
    if due.is_empty() {
        return;
    }
    let paused = book().paused.get(&host).is_some_and(|t| *t > Instant::now());
    if !network || paused {
        finish(&host, &due, if paused { PAUSE } else { REST });
        return;
    }

    // The token once for the whole round (gh hands it out per call).
    let token = match account {
        Some(acc) => bg.spawn(async move { crate::accounts::tokens(&acc).ok().flatten().map(|t| t.access) }).await,
        None => None,
    };
    // GitHub Enterprise doesn't answer without one.
    if token.is_none() && place.kind == HostKind::Github && place.host != "github.com" {
        finish(&host, &due, REST);
        return;
    }

    // GitHub, Gitea, Forgejo: the recent commits link many people in one
    // call, and show whether the repository can be seen at all.
    let mut known: HashMap<String, Option<String>> = HashMap::new();
    let mut visible = true;
    if let Some(r) = av::recent_commits_request(&place, due.len(), token.as_deref()) {
        match bg.spawn(async move { crate::net::send(&r) }).await {
            Ok(resp) if limited(&resp) => {
                pause(&host);
                finish(&host, &due, PAUSE);
                return;
            }
            Ok(resp) if resp.status == 200 => known = av::commit_authors(&resp.body).into_iter().collect(),
            Ok(resp) if av::closed(&place, resp.status) => visible = false,
            _ => {}
        }
    }

    let mut rest = due.as_slice();
    while !rest.is_empty() {
        let (batch, after) = rest.split_at(rest.len().min(AT_ONCE));
        rest = after;
        let (batch_v, place2, token2, dir) = (batch.to_vec(), place.clone(), token.clone(), cache.dir().to_path_buf());
        let hints: Vec<Option<Option<String>>> = batch.iter().map(|p| known.get(&p.email).cloned()).collect();
        let outcomes: Vec<Outcome> = bg
            .spawn(async move {
                let cache = Cache::new(dir);
                std::thread::scope(|s| {
                    let handles: Vec<_> = batch_v
                        .iter()
                        .zip(hints)
                        .map(|(p, hint)| {
                            let (cache, place, token) = (&cache, &place2, token2.as_deref());
                            s.spawn(move || resolve(cache, place, p, hint, visible, token))
                        })
                        .collect();
                    handles.into_iter().map(|h| h.join().unwrap_or(Outcome::Failed)).collect()
                })
            })
            .await;
        let mut changed = false;
        let mut stop = false;
        for (p, o) in batch.iter().zip(outcomes) {
            let wait = match o {
                Outcome::Picture(path) => {
                    changed |= show(&p.email, &host, path);
                    REST
                }
                Outcome::Nothing => {
                    changed |= hide(&p.email, &host);
                    REST
                }
                Outcome::Unknown => REST,
                Outcome::Failed => RETRY,
                Outcome::RateLimited => {
                    stop = true;
                    PAUSE
                }
            };
            finish(&host, std::slice::from_ref(p), wait);
        }
        if changed {
            cx.update(|cx| cx.refresh_windows());
        }
        if stop {
            pause(&host);
            finish(&host, rest, PAUSE);
            return;
        }
    }
}

/// Done with `people` for now: they rest for `wait`.
fn finish(host: &str, people: &[Person], wait: Duration) {
    let at = Instant::now() + wait;
    let mut b = book();
    for p in people {
        let k = key(host, &p.email);
        b.busy.remove(&k);
        b.next.insert(k, at);
    }
}

fn pause(host: &str) {
    book().paused.insert(host.to_string(), Instant::now() + PAUSE);
}

fn limited(r: &crate::net::Response) -> bool {
    is_rate_limited(r.status, r.header("x-ratelimit-remaining"), r.header("retry-after"))
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Finds and keeps one person's picture; blocking. `hint`: what the recent
/// commits said about them, if they were among them. `visible`: whether
/// the repository answered at all (else only no-API steps run).
fn resolve(cache: &Cache, place: &Place, p: &Person, hint: Option<Option<String>>, visible: bool, token: Option<&str>) -> Outcome {
    let answer = match hint {
        Some(Some(url)) if av::picture_allowed(&url, place) => Answer::Picture(url),
        Some(_) => Answer::Nothing,
        None => ask(place, p, visible, token),
    };
    let keep = |png: Option<&[u8]>| match cache.store(&place.host, &p.email, png, unix_now()) {
        Ok(e) => match cache.picture(&e) {
            Some(path) => Outcome::Picture(path),
            None => Outcome::Nothing,
        },
        Err(_) => Outcome::Failed,
    };
    match answer {
        Answer::Picture(url) => match load(&url, place, token) {
            Ok(Some(png)) => keep(Some(&png)),
            Ok(None) => keep(None),
            Err(()) => Outcome::Failed,
        },
        Answer::Nothing => keep(None),
        Answer::Next => Outcome::Unknown,
        Answer::RateLimited => Outcome::RateLimited,
        Answer::Failed => Outcome::Failed,
    }
}

/// Goes through the steps until one tells.
fn ask(place: &Place, p: &Person, visible: bool, token: Option<&str>) -> Answer {
    let mut answer = Answer::Next;
    for step in av::steps(place, &p.email, p.sha.as_deref(), token) {
        answer = match step {
            Step::Picture(url) => Answer::Picture(url),
            Step::Ask(..) if !visible => continue,
            Step::Ask(r, reading) => match crate::net::send(&r) {
                Ok(resp) => av::read(reading, place, &p.email, resp.status, limited(&resp), &resp.body),
                Err(_) => Answer::Failed,
            },
        };
        if answer != Answer::Next {
            break;
        }
    }
    answer
}

/// The picture at `url`, small if the host can make it small; a size it
/// refuses, however it says so, isn't the end. Ok(None): there is no
/// picture there.
fn load(url: &str, place: &Place, token: Option<&str>) -> Result<Option<Vec<u8>>, ()> {
    let mut last = Ok(None);
    for address in av::addresses(url, place) {
        last = download(av::Download::new(&address, place, token));
        if matches!(last, Ok(Some(_))) {
            break;
        }
    }
    last
}

/// Loads a picture, following a few redirects by hand (net.rs follows
/// none). `Download` says where each request goes and whether the token
/// goes with it.
fn download(mut way: av::Download) -> Result<Option<Vec<u8>>, ()> {
    loop {
        let resp = crate::net::send(&way.request()).map_err(|_| ())?;
        match resp.status {
            200 => return Ok(av::looks_like_picture(&resp.body).then(|| shrink(&resp.body)).flatten()),
            301 | 302 | 303 | 307 | 308 if resp.header("location").is_some_and(|l| way.follow(l)) => {}
            301 | 302 | 303 | 307 | 308 | 404 | 410 => return Ok(None),
            _ => return Err(()),
        }
    }
}

/// The picture as a square PNG of `PIXELS`, cropped to fill: small to keep
/// and to hold decoded. None if it doesn't decode.
fn shrink(data: &[u8]) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::new(Cursor::new(data)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 << 20);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let side = av::PIXELS;
    let img = if img.width() == side && img.height() == side { img } else { img.resize_to_fill(side, side, image::imageops::FilterType::Lanczos3) };
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img.to_rgba8()).write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
    Some(out)
}

/// A person's picture on `under` (the circle), or their `initials` on their
/// `color` when there is none. Never both: many pictures have see-through
/// parts, and the letters and the color showed in them.
pub fn over(under: Div, color: Rgba, initials: impl Fn() -> AnyElement + 'static, email: &str, size: f32, p: &Palette) -> Div {
    match picture(email) {
        Some(path) => under.relative().child(round(path, color, initials, p).absolute().top_0().left_0().size(px(size))),
        None => under.bg(color).child(initials()),
    }
}

/// Behind a picture's see-through parts, as on GitHub: white, in dark a
/// tenth of it over the background.
fn backdrop(p: &Palette) -> Rgba {
    theme::blend(p.content, theme::white(1., 1.), if p.dark { 0.1 } else { 1. })
}

/// The picture in `path`, cut round; the `initials` on `color` in its place
/// if the file can't be read (gone or damaged on disk).
pub fn round(path: Arc<Path>, color: Rgba, initials: impl Fn() -> AnyElement + 'static, p: &Palette) -> Img {
    img(path)
        .rounded_full()
        .bg(backdrop(p))
        .object_fit(ObjectFit::Cover)
        .with_fallback(move || div().size_full().rounded_full().bg(color).flex().items_center().justify_center().child(initials()).into_any_element())
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's prelude brings its own `test` macro.
    use super::{Cursor, HostKind, Path, PathBuf, Place, av, hide, load, picture, show, shrink};

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 40, 40, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(img).write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn pictures_are_kept_square_and_small() {
        let out = shrink(&png(460, 300)).unwrap();
        assert!(av::looks_like_picture(&out));
        let back = image::load_from_memory(&out).unwrap();
        assert_eq!((back.width(), back.height()), (av::PIXELS, av::PIXELS));
        assert!(shrink(b"<html>not a picture</html>").is_none());
    }

    #[test]
    fn drawing_finds_pictures_by_email_in_any_case() {
        assert!(show("pic-test@example.com", "github.com", PathBuf::from("/tmp/a.png")));
        assert!(!show("pic-test@example.com", "github.com", PathBuf::from("/tmp/a.png")));
        assert_eq!(picture(" Pic-Test@Example.com").as_deref(), Some(Path::new("/tmp/a.png")));
        // Another host having none doesn't take it away; its own host does.
        assert!(!hide("pic-test@example.com", "gitlab.com"));
        assert!(picture("pic-test@example.com").is_some());
        assert!(hide("pic-test@example.com", "github.com"));
        assert!(picture("pic-test@example.com").is_none());
        assert!(picture("").is_none());
    }

    /// A real curl against a local server: the picture comes and is
    /// shrunk, a size the server doesn't know is asked for again without, a
    /// redirect to plain http isn't followed. The server is on plain http,
    /// so the token stays here (where it's sent is tested in core).
    #[test]
    fn downloads_never_send_a_token_over_plain_http() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = png(8, 8);
        let server = std::thread::spawn(move || {
            let mut heads = Vec::new();
            for _ in 0..4 {
                let (mut sock, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = sock.read(&mut buf).unwrap();
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = head.split(' ').nth(1).unwrap().to_string();
                heads.push(head);
                if path == "/avatars/a1" {
                    sock.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes()).unwrap();
                    sock.write_all(&body).unwrap();
                } else if path.starts_with("/avatars/a1?") {
                    sock.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n").unwrap();
                } else {
                    sock.write_all(format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{port}/avatars/a1\r\nContent-Length: 0\r\n\r\n").as_bytes()).unwrap();
                }
            }
            heads
        });
        let host = format!("127.0.0.1:{port}");
        let forgejo = Place::new(HostKind::Gitea, &host, "team/app");
        let got = load(&format!("http://{host}/avatars/a1"), &forgejo, Some("tok")).unwrap().unwrap();
        let back = image::load_from_memory(&got).unwrap();
        assert_eq!((back.width(), back.height()), (av::PIXELS, av::PIXELS));
        assert_eq!(load(&format!("http://{host}/moved"), &forgejo, Some("tok")), Ok(None));
        assert_eq!(load(&format!("http://{host}/moved"), &Place::new(HostKind::Gitlab, &host, "team/app"), Some("tok")), Ok(None));
        let heads = server.join().unwrap();
        let asked: Vec<&str> = heads.iter().filter_map(|h| h.split(' ').nth(1)).collect();
        assert_eq!(asked, ["/avatars/a1?size=128", "/avatars/a1", "/moved", "/moved"]);
        assert!(heads.iter().all(|h| !h.to_ascii_lowercase().contains("authorization")), "{heads:?}");
    }
}
