//! Discord's local IPC: where the Discord app listens, and its framing.
//!
//! The Discord desktop app (and clients that copy it, such as Vesktop)
//! listens on a local socket: `discord-ipc-0` to `discord-ipc-9`, a named
//! pipe on Windows and a Unix socket on Linux. Every message is a frame: a
//! little-endian `u32` opcode, a little-endian `u32` length, then that many
//! bytes of JSON. This is all local: nothing here opens a network connection.
//!
//! Everything read from the socket is untrusted: frames are length-checked
//! ([`MAX_FRAME`]), payloads that are not UTF-8 are rejected, and nothing in
//! them is ever interpreted beyond the reply's top-level `cmd` and `evt`.

use std::io;
use std::path::PathBuf;
use std::time::Duration;

/// Opcodes of the IPC protocol.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Handshake = 0,
    Frame = 1,
    Close = 2,
    Ping = 3,
    Pong = 4,
}

impl Op {
    fn from_u32(n: u32) -> Option<Op> {
        Some(match n {
            0 => Op::Handshake,
            1 => Op::Frame,
            2 => Op::Close,
            3 => Op::Ping,
            4 => Op::Pong,
            _ => return None,
        })
    }
}

/// The largest frame accepted from the socket. Discord's replies to the
/// two commands sent are a few kilobytes; anything far larger is garbage.
pub const MAX_FRAME: usize = 64 * 1024;

/// One frame: an opcode and its JSON text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub op: Op,
    pub json: String,
}

/// The bytes of a frame.
pub fn encode(op: Op, json: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + json.len());
    out.extend_from_slice(&(op as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(json.as_bytes());
    out
}

/// Why bytes from the socket are not a frame. The connection is dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BadFrame {
    UnknownOp(u32),
    TooLong(usize),
    NotText,
}

/// Take the first complete frame off the front of `buf`: `Ok(None)` while it
/// is still incomplete (wait for more bytes).
pub fn decode(buf: &mut Vec<u8>) -> Result<Option<Frame>, BadFrame> {
    if buf.len() < 8 {
        return Ok(None);
    }
    let op = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
    let len = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
    let op = Op::from_u32(op).ok_or(BadFrame::UnknownOp(op))?;
    if len > MAX_FRAME {
        return Err(BadFrame::TooLong(len));
    }
    if buf.len() < 8 + len {
        return Ok(None);
    }
    let json = String::from_utf8(buf[8..8 + len].to_vec()).map_err(|_| BadFrame::NotText)?;
    buf.drain(..8 + len);
    Ok(Some(Frame { op, json }))
}

/// What a reply says, as far as presence cares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// The handshake was accepted (`evt: READY`).
    Ready,
    /// A command was answered without an error.
    Ok,
    /// Discord refused (`evt: ERROR`), or closed the connection.
    Refused,
    /// Anything else (other events, garbage): ignored.
    Other,
}

/// Read a reply frame's top-level `evt` (tolerantly: anything unreadable is [`Reply::Other`]).
pub fn reply(frame: &Frame) -> Reply {
    if frame.op == Op::Close {
        return Reply::Refused;
    }
    if frame.op != Op::Frame {
        return Reply::Other;
    }
    let fields = crate::update::json_fields(&frame.json);
    let text = |k: &str| {
        fields.iter().find_map(|(n, v)| match v {
            crate::update::Json::Str(s) if n == k => Some(s.as_str()),
            _ => None,
        })
    };
    match (text("cmd"), text("evt")) {
        (_, Some("ERROR")) => Reply::Refused,
        (Some("DISPATCH"), Some("READY")) => Reply::Ready,
        (Some("SET_ACTIVITY"), _) => Reply::Ok,
        _ => Reply::Other,
    }
}

// ------------------------------------------------------------------ sockets

/// Where Discord may listen, in the order to try. `env` reads an
/// environment variable (tests pass fakes).
///
/// Linux: in each of `XDG_RUNTIME_DIR`, `TMPDIR`, `TMP`, `TEMP` and `/tmp`,
/// the socket itself and the same name inside the Flatpak (`app/com.discordapp.Discord`,
/// `app/dev.vencord.Vesktop`) and snap (`snap.discord`, `snap.discord-canary`) folders.
/// Windows: the named pipes `\\.\pipe\discord-ipc-N`.
pub fn candidates(env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    if cfg!(windows) {
        return (0..10).map(|n| PathBuf::from(format!(r"\\.\pipe\discord-ipc-{n}"))).collect();
    }
    unix_candidates(env)
}

/// [`candidates`] on Linux (also built on Windows, for its tests).
pub fn unix_candidates(env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let mut bases: Vec<PathBuf> = vec![];
    for var in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
        if let Some(v) = env(var).filter(|v| !v.trim().is_empty()) {
            bases.push(PathBuf::from(v));
        }
    }
    bases.push(PathBuf::from("/tmp"));
    let mut seen = std::collections::HashSet::new();
    bases.retain(|b| seen.insert(b.clone()));
    const SUBDIRS: [&str; 5] =
        ["", "app/com.discordapp.Discord", "app/dev.vencord.Vesktop", "snap.discord", "snap.discord-canary"];
    let mut out = vec![];
    for n in 0..10 {
        for base in &bases {
            for sub in SUBDIRS {
                let dir = if sub.is_empty() { base.clone() } else { base.join(sub) };
                out.push(dir.join(format!("discord-ipc-{n}")));
            }
        }
    }
    out
}

/// A connection to the Discord app.
pub trait Conn: Send {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// Bytes that arrive within `wait`: `Ok(empty)` when none did,
    /// `Err(UnexpectedEof)` when the other side closed.
    fn recv(&mut self, wait: Duration) -> io::Result<Vec<u8>>;
}

/// Opens a connection (the real sockets, or a fake in tests).
pub trait Connector: Send {
    fn connect(&mut self) -> Option<Box<dyn Conn>>;
}

/// The real sockets: the first [`candidates`] entry that accepts.
pub struct Sockets;

impl Connector for Sockets {
    fn connect(&mut self) -> Option<Box<dyn Conn>> {
        let env = |k: &str| std::env::var(k).ok();
        candidates(&env).into_iter().find_map(|p| open(&p))
    }
}

#[cfg(unix)]
fn open(path: &std::path::Path) -> Option<Box<dyn Conn>> {
    let s = std::os::unix::net::UnixStream::connect(path).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
    Some(Box::new(UnixConn(s)))
}

#[cfg(unix)]
struct UnixConn(std::os::unix::net::UnixStream);

#[cfg(unix)]
impl Conn for UnixConn {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        self.0.write_all(bytes)
    }

    fn recv(&mut self, wait: Duration) -> io::Result<Vec<u8>> {
        use std::io::Read;
        self.0.set_read_timeout(Some(wait.max(Duration::from_millis(1))))?;
        let mut buf = [0u8; 4096];
        match self.0.read(&mut buf) {
            Ok(0) => Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => Ok(buf[..n].to_vec()),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => Ok(vec![]),
            Err(e) => Err(e),
        }
    }
}

#[cfg(windows)]
fn open(path: &std::path::Path) -> Option<Box<dyn Conn>> {
    let f = std::fs::OpenOptions::new().read(true).write(true).open(path).ok()?;
    Some(Box::new(PipeConn(f)))
}

/// A named pipe opened for synchronous I/O. A blocking read could never be
/// interrupted (and would block writes on the same handle), so reads only
/// happen once `PeekNamedPipe` says bytes are waiting.
#[cfg(windows)]
struct PipeConn(std::fs::File);

#[cfg(windows)]
impl PipeConn {
    /// Bytes waiting in the pipe; an error when it is broken (Discord quit).
    fn waiting(&self) -> io::Result<u32> {
        use std::os::windows::io::AsRawHandle;
        let mut avail: u32 = 0;
        // SAFETY: a valid pipe handle owned by `self.0`; no buffer is read
        // (null, size 0), only the count of waiting bytes is written.
        let ok = unsafe {
            windows_sys::Win32::System::Pipes::PeekNamedPipe(
                self.0.as_raw_handle() as _,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut avail,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(avail) }
    }
}

#[cfg(windows)]
impl Conn for PipeConn {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        self.0.write_all(bytes)
    }

    fn recv(&mut self, wait: Duration) -> io::Result<Vec<u8>> {
        use std::io::Read;
        let until = std::time::Instant::now() + wait;
        loop {
            let n = self.waiting().map_err(|_| io::Error::from(io::ErrorKind::UnexpectedEof))?;
            if n > 0 {
                let mut buf = vec![0u8; n.min(MAX_FRAME as u32 + 8) as usize];
                let got = self.0.read(&mut buf)?;
                if got == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                buf.truncate(got);
                return Ok(buf);
            }
            if std::time::Instant::now() >= until {
                return Ok(vec![]);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_wait_for_their_bytes() {
        let bytes = encode(Op::Frame, r#"{"cmd":"SET_ACTIVITY"}"#);
        assert_eq!(&bytes[..4], &1u32.to_le_bytes());
        assert_eq!(&bytes[4..8], &22u32.to_le_bytes());
        // Arriving in pieces: nothing until the whole frame is there.
        let mut buf = bytes[..5].to_vec();
        assert_eq!(decode(&mut buf), Ok(None));
        buf.extend_from_slice(&bytes[5..12]);
        assert_eq!(decode(&mut buf), Ok(None));
        buf.extend_from_slice(&bytes[12..]);
        // Two frames back to back come out one at a time.
        buf.extend_from_slice(&encode(Op::Ping, "{}"));
        let f = decode(&mut buf).unwrap().unwrap();
        assert_eq!((f.op, f.json.as_str()), (Op::Frame, r#"{"cmd":"SET_ACTIVITY"}"#));
        let f = decode(&mut buf).unwrap().unwrap();
        assert_eq!((f.op, f.json.as_str()), (Op::Ping, "{}"));
        assert!(buf.is_empty());
        assert_eq!(decode(&mut buf), Ok(None));
    }

    #[test]
    fn garbage_from_the_socket_is_rejected_not_trusted() {
        let mut huge = encode(Op::Frame, "");
        huge[4..8].copy_from_slice(&(u32::MAX).to_le_bytes());
        assert!(matches!(decode(&mut huge), Err(BadFrame::TooLong(_))), "no 4 GB allocation");
        let mut odd = encode(Op::Frame, "{}");
        odd[0] = 99;
        assert_eq!(decode(&mut odd), Err(BadFrame::UnknownOp(99)));
        let mut bin = encode(Op::Frame, "ab");
        bin[8] = 0xff;
        assert_eq!(decode(&mut bin), Err(BadFrame::NotText));
    }

    #[test]
    fn replies_are_read_tolerantly() {
        let f = |op, json: &str| Frame { op, json: json.into() };
        assert_eq!(
            reply(&f(Op::Frame, r#"{"cmd":"DISPATCH","data":{"v":1},"evt":"READY","nonce":null}"#)),
            Reply::Ready
        );
        assert_eq!(reply(&f(Op::Frame, r#"{"cmd":"SET_ACTIVITY","data":{},"evt":null,"nonce":"1"}"#)), Reply::Ok);
        assert_eq!(
            reply(&f(Op::Frame, r#"{"cmd":"SET_ACTIVITY","data":{"code":4000},"evt":"ERROR"}"#)),
            Reply::Refused
        );
        assert_eq!(reply(&f(Op::Close, r#"{"code":4000,"message":"Invalid Client ID"}"#)), Reply::Refused);
        for junk in ["", "[]", "nul", "{\"cmd\":", "{\"evt\":{\"READY\":1}}", "\u{0}\u{1}"] {
            assert_eq!(reply(&f(Op::Frame, junk)), Reply::Other, "{junk:?}");
        }
    }

    #[test]
    fn socket_paths_cover_the_runtime_dir_flatpak_snap_and_tmp() {
        let env = |k: &str| match k {
            "XDG_RUNTIME_DIR" => Some("/run/user/1000".to_string()),
            "TMPDIR" => Some("/tmp".to_string()), // the same as the fallback: listed once
            "TMP" => Some("  ".to_string()),      // blank: ignored
            _ => None,
        };
        let paths = unix_candidates(&env);
        let s: Vec<String> = paths.iter().map(|p| p.to_string_lossy().replace('\\', "/")).collect();
        assert_eq!(s[0], "/run/user/1000/discord-ipc-0", "the plain socket in the runtime dir first");
        for want in [
            "/run/user/1000/app/com.discordapp.Discord/discord-ipc-0",
            "/run/user/1000/app/dev.vencord.Vesktop/discord-ipc-0",
            "/run/user/1000/snap.discord/discord-ipc-0",
            "/tmp/discord-ipc-0",
            "/tmp/discord-ipc-9",
        ] {
            assert!(s.contains(&want.to_string()), "{want}");
        }
        assert_eq!(s.iter().filter(|p| *p == "/tmp/discord-ipc-3").count(), 1);
        assert_eq!(paths.len(), 10 * 2 * 5, "two bases, five folders, ten sockets");
        // Nothing set at all: still /tmp.
        let none = unix_candidates(&|_| None);
        assert_eq!(none[0].to_string_lossy().replace('\\', "/"), "/tmp/discord-ipc-0");
        if cfg!(windows) {
            assert_eq!(candidates(&env)[0], PathBuf::from(r"\\.\pipe\discord-ipc-0"));
            assert_eq!(candidates(&env).len(), 10);
        }
    }
}
