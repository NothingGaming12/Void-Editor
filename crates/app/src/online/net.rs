//! Talking to the community site: its lists and its files, with the system
//! `curl` as everywhere in the editor.
//!
//! Nothing here runs unless the Online tab asked for it. A request carries the
//! editor's version (`User-Agent`), what was searched for and which page or
//! file is wanted; nothing about the user, the computer or a project.
//! Everything that comes back is untrusted: bounded in size, checked, and
//! never more than text, a theme file or an MP3.

use super::json::{self, Json};
use crate::themes::file::clean_to;
use std::io::Read;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};

/// Where the community site is unless the settings say otherwise.
pub const DEFAULT_SERVER: &str = "https://void-community.nothing-gaming.site";

/// Largest list the site may answer with.
const MAX_LIST: u64 = 512 * 1024;
/// Most entries of one list that are looked at.
const MAX_ITEMS: usize = 100;
/// Largest sound (the site keeps ten minutes of MP3 at most).
pub const MAX_SOUND: u64 = 25 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Kind {
    #[default]
    Sound,
    Theme,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sort {
    #[default]
    New,
    Popular,
}

/// One upload, as the list describes it. The texts are cleaned.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub author: String,
    pub description: String,
    pub licence: Licence,
    pub size: u64,
    pub sha256: String,
    pub seconds: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Licence {
    Cc0,
    CcBy,
    CcBySa,
}

impl Licence {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "cc0" => Self::Cc0,
            "cc-by" => Self::CcBy,
            "cc-by-sa" => Self::CcBySa,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cc0 => "CC0",
            Self::CcBy => "CC BY 4.0",
            Self::CcBySa => "CC BY-SA 4.0",
        }
    }

    pub fn meaning(self) -> &'static str {
        match self {
            Self::Cc0 => "Free to use, without conditions",
            Self::CcBy => "Free to use if you credit the author",
            Self::CcBySa => "Free to use if you credit the author and share changed versions the same way",
        }
    }
}

/// What a list is asked for.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Ask {
    pub kind: Kind,
    pub query: String,
    pub sort: Sort,
    /// From 1.
    pub page: u32,
}

/// `text` as a server address: `https://host` or `https://host:port`, in the
/// form requests are built from. Plain `http` only for this computer.
pub fn server(text: &str) -> Option<String> {
    let text = text.trim().trim_end_matches('/');
    let (scheme, host) = text.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let (name, port) = match host.split_once(':') {
        Some((n, p)) => (n, Some(p.parse::<u16>().ok().filter(|p| *p > 0)?)),
        None => (host, None),
    };
    let name = name.to_ascii_lowercase();
    let label = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    if name.len() > 253 || !name.split('.').all(label) {
        return None;
    }
    let here = matches!(name.as_str(), "localhost" | "127.0.0.1");
    if scheme != "https" && !(scheme == "http" && here) {
        return None;
    }
    Some(match port {
        Some(p) => format!("{scheme}://{name}:{p}"),
        None => format!("{scheme}://{name}"),
    })
}

/// The host of a [`server`] address, for texts.
pub fn host(server: &str) -> &str {
    server.split_once("://").map_or(server, |(_, h)| h)
}

fn escaped(s: &str) -> String {
    use std::fmt::Write;
    s.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
        out
    })
}

fn list_url(server: &str, ask: &Ask) -> String {
    let kind = if ask.kind == Kind::Sound { "sound" } else { "theme" };
    let sort = if ask.sort == Sort::New { "new" } else { "popular" };
    let q = clean_to(&ask.query, 60);
    format!("{server}/api/v1/items?kind={kind}&sort={sort}&page={}&q={}", ask.page.max(1), escaped(&q))
}

/// The page of an upload on the site.
pub fn page_url(server: &str, item: &Item) -> String {
    format!("{server}/item/{}", item.id)
}

/// One page of a list, and whether there are more.
pub fn list(server: &str, ask: &Ask, cancel: &AtomicBool) -> Result<(Vec<Item>, bool), String> {
    let body = get(&list_url(server, ask), MAX_LIST, 20, cancel)?;
    let odd = || format!("{} answered, but not like the community site.", host(server));
    read_list(std::str::from_utf8(&body).map_err(|_| odd())?, ask.kind).ok_or_else(odd)
}

/// The usable entries of a list. One that is not as it should be is left out.
fn read_list(text: &str, kind: Kind) -> Option<(Vec<Item>, bool)> {
    let j = json::parse(text)?;
    let Json::List(items) = j.get("items")? else { return None };
    let more = j.get("more") == Some(&Json::Bool(true));
    Some((items.iter().take(MAX_ITEMS).filter_map(|i| read_item(i, kind)).collect(), more))
}

fn read_item(j: &Json, kind: Kind) -> Option<Item> {
    let hex = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let (wanted, max) = match kind {
        Kind::Sound => ("sound", MAX_SOUND),
        Kind::Theme => ("theme", crate::themes::file::MAX_BYTES),
    };
    if j.text("kind")? != wanted {
        return None;
    }
    let item = Item {
        // Becomes part of an address: hexadecimal and nothing else.
        id: j.text("id").filter(|s| hex(s, 16))?.to_owned(),
        sha256: j.text("sha256").filter(|s| hex(s, 64))?.to_owned(),
        size: j.whole("size").filter(|s| (1..=max).contains(s))?,
        title: clean_to(j.text("title")?, 60),
        author: clean_to(j.text("author")?, 60),
        description: clean_to(j.text("description").unwrap_or_default(), 280),
        licence: Licence::parse(j.text("licence")?)?,
        seconds: j.whole("duration_ms").unwrap_or(0) as f64 / 1000.0,
    };
    (!item.title.is_empty() && !item.author.is_empty()).then_some(item)
}

/// The file of `item`, exactly as long and with the checksum the list gave.
/// `install`: the site counts it as a download.
pub fn file(server: &str, item: &Item, install: bool, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    let url = format!("{server}/file/{}{}", item.id, if install { "?download=1" } else { "" });
    let data = get(&url, item.size, 120, cancel)?;
    if !is_file_of(&data, item) {
        return Err("The file is not the one the site listed. Try again later.".into());
    }
    Ok(data)
}

/// `data` is what the list promised for `item`.
pub fn is_file_of(data: &[u8], item: &Item) -> bool {
    data.len() as u64 == item.size && crate::update::sha256::of_reader(data).is_ok_and(|s| s == item.sha256)
}

/// The start of an MP3 frame. The site sends nothing else for a sound.
pub fn looks_like_mp3(data: &[u8]) -> bool {
    matches!(data, [0xff, b, ..] if b & 0xe0 == 0xe0)
}

/// The `curl` arguments: no config file, the address's own scheme only, no
/// redirects followed, no cookies, bounded size and time.
fn curl_arguments(url: &str, max: u64, seconds: u32) -> Vec<String> {
    let scheme = if url.starts_with("https:") { "=https" } else { "=http" };
    let agent = concat!("void-editor/", env!("CARGO_PKG_VERSION"));
    let [max, seconds] = [max.to_string(), seconds.to_string()];
    [
        "-q",
        "--silent",
        "--fail",
        "--proto",
        scheme,
        "--connect-timeout",
        "10",
        "--max-time",
        &seconds,
        "--max-filesize",
        &max,
        "-A",
        agent,
        "-w",
        "%{stderr}%{http_code}",
        "--url",
        url,
    ]
    .map(str::to_owned)
    .to_vec()
}

/// One request; at most `max` bytes come back.
fn get(url: &str, max: u64, seconds: u32, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    let host = host(url).split('/').next().unwrap_or_default().to_owned();
    let mut cmd = void_media::process::command(void_media::tools::curl());
    cmd.args(curl_arguments(url, max, seconds));
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = void_media::process::spawn_tied(&mut cmd)
        .map_err(|e| format!("Couldn't run curl, which the Online tab needs: {e}"))?;
    let mut out = child.stdout.take().ok_or("curl has no output")?;
    let (mut data, mut buf) = (vec![], vec![0; 64 * 1024]);
    let stopped = loop {
        match out.read(&mut buf) {
            Ok(0) => break None,
            Ok(n) => data.extend_from_slice(&buf[..n]),
            Err(e) => break Some(e.to_string()),
        }
        if cancel.load(Ordering::SeqCst) {
            break Some("Cancelled.".into());
        }
        // A server that doesn't say how much it sends is stopped here.
        if data.len() as u64 > max {
            break Some(format!("{host} sent more than it said."));
        }
    };
    if let Some(why) = stopped {
        let _ = child.kill();
        let _ = child.wait();
        return Err(why);
    }
    // Only the status goes there, so it fits the pipe.
    let mut status = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = (&mut e).take(4096).read_to_string(&mut status);
    }
    let exit = child.wait().map_err(|e| e.to_string())?;
    answer(exit.code(), status.trim(), &host).map(|()| data)
}

/// Whether the request worked, or why not, in words.
fn answer(exit: Option<i32>, status: &str, host: &str) -> Result<(), String> {
    Err(match (exit, status) {
        (Some(0), "200") => return Ok(()),
        (_, "404") => "It is no longer on the site.".into(),
        (_, "429") => format!("{host} is getting too many requests from your connection. Wait a minute and try again."),
        (Some(5..=7), _) => format!("Couldn't reach {host}. You may be offline, or the site isn't running."),
        (Some(28), _) => format!("{host} didn't answer in time."),
        (Some(35 | 51 | 58 | 60), _) => format!("Couldn't make a secure connection to {host}."),
        (Some(63), _) => format!("{host} sent more than it said."),
        (Some(18 | 52 | 55 | 56 | 92), _) => "The connection was lost.".into(),
        (_, s) if s.len() == 3 && s != "000" => format!("{host} isn't working right now (HTTP {s})."),
        (code, _) => format!("The request to {host} failed (curl {}).", code.unwrap_or(-1)),
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::io::Write;

    /// A one-thread web server on this computer: `answer(path)` gives the
    /// status line and body. Returns its address and the requests it saw.
    pub fn serve(
        answer: impl Fn(&str) -> (&'static str, Vec<u8>) + Send + 'static,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let log = seen.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { return };
                let (mut head, mut b) = (vec![], [0]);
                while !head.ends_with(b"\r\n\r\n") && c.read(&mut b).is_ok_and(|n| n == 1) {
                    head.push(b[0]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let (status, body) = answer(head.split(' ').nth(1).unwrap_or_default());
                log.lock().unwrap().push(head);
                let _ = c.write_all(format!("HTTP/1.1 {status}\r\nConnection: close\r\n\r\n").as_bytes());
                let _ = c.write_all(&body);
            }
        });
        (at, seen)
    }

    pub fn item(data: &[u8]) -> Item {
        Item {
            id: "0123456789abcdef".into(),
            title: "A".into(),
            author: "B".into(),
            description: String::new(),
            licence: Licence::Cc0,
            size: data.len() as u64,
            sha256: crate::update::sha256::of_reader(data).unwrap(),
            seconds: 1.0,
        }
    }

    static NO: AtomicBool = AtomicBool::new(false);

    #[test]
    fn addresses() {
        assert_eq!(server(DEFAULT_SERVER).as_deref(), Some(DEFAULT_SERVER));
        assert_eq!(server(" HTTPS://A.Example.com:8443/ ").as_deref(), Some("https://a.example.com:8443"));
        assert_eq!(server("http://localhost:8787").as_deref(), Some("http://localhost:8787"));
        for bad in [
            "",
            "example.com",
            "http://example.com",
            "ftp://example.com",
            "file:///etc",
            "https://",
            "https://a/b",
            "https://a?b",
            "https://u@a",
            "https://u:p@a",
            "https://a:0",
            "https://a:99999",
            "https://a b",
            "https://-a",
            "https://a\\b",
            "https://a#b",
            "https://[::1]",
            "https://a..b",
            "https://a\n-o x",
            "http://localhost.evil.example",
        ] {
            assert_eq!(server(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_search_is_only_a_search() {
        let ask = Ask { query: "a&kind=x #é/../\u{202e}".into(), page: 2, ..Default::default() };
        assert_eq!(
            list_url("https://a", &ask),
            "https://a/api/v1/items?kind=sound&sort=new&page=2&q=a%26kind%3Dx%20%23%C3%A9%2F..%2F"
        );
        let a = curl_arguments("https://a/x", 77, 20);
        assert_eq!(a[0], "-q", "the user's curl configuration is not read");
        assert!(!a.iter().any(|s| ["--location", "-L", "--insecure", "-k", "-b", "-c"].contains(&s.as_str())));
        assert!(
            a.windows(2).any(|w| w == ["--proto", "=https"]) && a.windows(2).any(|w| w == ["--max-filesize", "77"])
        );
    }

    #[test]
    fn list_entries_that_are_off_are_left_out() {
        let good = format!(
            r#"{{"id":"0123456789abcdef","kind":"sound","title":"Po\u202ep\n!","author":"Sam","description":"","licence":"cc-by","size":10,"sha256":"{}","duration_ms":350,"new_field":[1]}}"#,
            "ab".repeat(32)
        );
        let read = |i: &str| read_list(&format!(r#"{{"items":[{i}],"more":true}}"#), Kind::Sound).unwrap();
        let (items, more) = read(&good);
        assert_eq!(
            (items[0].title.as_str(), items[0].seconds, items[0].licence, more),
            ("Po p !".replace("Po p", "Pop").as_str(), 0.35, Licence::CcBy, true)
        );
        for (from, to) in [
            ("0123456789abcdef", "../../../../etc/x"),
            ("0123456789abcdef", "0123456789ABCDEF"),
            ("\"sound\"", "\"theme\""),
            ("\"size\":10", "\"size\":0"),
            ("\"size\":10", "\"size\":99999999999"),
            ("\"size\":10", "\"size\":\"10\""),
            ("abab", "zz"),
            ("cc-by", "mine"),
            ("\"Sam\"", "\"\""),
            ("\"author\"", "\"x\""),
        ] {
            assert!(read(&good.replacen(from, to, 1)).0.is_empty(), "{to}");
        }
        for bad in ["<html>", "[]", "{}", r#"{"items":{}}"#] {
            assert_eq!(read_list(bad, Kind::Sound), None);
        }
    }

    #[test]
    fn files_must_be_what_was_listed() {
        let data = b"\xff\xfb some sound".to_vec();
        let (it, body) = (item(&data), data.clone());
        let (at, seen) = serve(move |path| match path {
            "/file/0123456789abcdef" => ("200 OK", body.clone()),
            _ => ("302 Found\r\nLocation: http://127.0.0.1:9/", vec![]),
        });
        assert_eq!(file(&at, &it, false, &NO), Ok(data.clone()));
        // A redirect is not followed.
        assert!(file(&at, &it, true, &NO).unwrap_err().contains("HTTP 302"));
        let head = seen.lock().unwrap()[0].to_lowercase();
        let names: Vec<_> = head.lines().skip(1).filter_map(|l| l.split_once(':')).map(|(k, _)| k).collect();
        assert_eq!(names, ["host", "user-agent", "accept"], "nothing else is sent");
        let other = Item { sha256: "0".repeat(64), ..it.clone() };
        assert!(file(&at, &other, false, &NO).unwrap_err().contains("not the one"));
        // Endless, without saying so.
        let (at, _) = serve(|_| ("200 OK", vec![0xff; 5_000_000]));
        assert!(file(&at, &it, false, &NO).unwrap_err().contains("more than it said"));
    }

    #[test]
    fn a_site_that_is_not_there_is_said_in_words() {
        let at = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", l.local_addr().unwrap())
        };
        let ask = Ask::default();
        assert!(list(&at, &ask, &NO).unwrap_err().contains("Couldn't reach 127.0.0.1"));
        for (status, body, why) in [
            ("503 Busy", "x", "HTTP 503"),
            ("429 Slow", "x", "too many requests"),
            ("200 OK", "<html>parked</html>", "not like the community site"),
        ] {
            let (at, _) = serve(move |_| (status, body.into()));
            let got = list(&at, &ask, &NO).unwrap_err();
            assert!(got.contains(why), "{got}");
        }
    }
}
