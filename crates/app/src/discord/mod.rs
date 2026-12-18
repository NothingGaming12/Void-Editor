//! Discord rich presence: "Playing Void Editor" on the user's Discord profile.
//!
//! **Local only.** It talks to the Discord desktop app on the same computer
//! through Discord's IPC socket ([`ipc`]); the editor itself makes no
//! network request for it. What it shows is fixed and never depends on the
//! project: the app name (from the Discord application), the details line
//! "Editing a video", the `void` image with the text "Void Editor", and the
//! time since the editor started ([`activity_json`] takes nothing else).
//!
//! It runs on its own thread and never blocks the UI: the UI only sends it
//! [`Msg`]s over a channel. When Discord is not running it tries again every
//! 30 to 60 seconds ([`Backoff`]), silently (debug log only). Turning it off
//! (Preferences > Privacy) clears the presence at once and stops all
//! connection attempts; on exit the presence is cleared.

pub mod ipc;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use ipc::{Conn, Connector, Op, Reply};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// The Discord application ("Void Editor"). Public, not a secret.
pub const CLIENT_ID: &str = "1583537681508466691";
/// The image uploaded to the Discord application.
pub const LARGE_IMAGE: &str = "void";
pub const LARGE_TEXT: &str = "Void Editor";
pub const DETAILS: &str = "Editing a video";

// ------------------------------------------------------------------ payload

/// The handshake: protocol version and the application id.
pub fn handshake_json() -> String {
    format!(r#"{{"v":1,"client_id":"{CLIENT_ID}"}}"#)
}

/// The activity shown. Its only input is when the editor started: there is
/// no way to put a project, file or clip name in it.
pub fn activity_json(started_unix: u64) -> String {
    format!(
        r#"{{"details":"{DETAILS}","timestamps":{{"start":{started_unix}}},"assets":{{"large_image":"{LARGE_IMAGE}","large_text":"{LARGE_TEXT}"}}}}"#
    )
}

/// The `SET_ACTIVITY` command: show `activity`, or clear it (`None`). The
/// process id lets Discord clear it itself if the editor dies.
pub fn set_activity_json(pid: u32, activity: Option<&str>, nonce: u64) -> String {
    match activity {
        Some(a) => format!(r#"{{"cmd":"SET_ACTIVITY","args":{{"pid":{pid},"activity":{a}}},"nonce":"{nonce}"}}"#),
        None => format!(r#"{{"cmd":"SET_ACTIVITY","args":{{"pid":{pid}}},"nonce":"{nonce}"}}"#),
    }
}

// ------------------------------------------------------------------ timing

/// The waits of the presence thread (shorter in tests).
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// Before the first attempt, so start-up is never shared with it.
    pub first: Duration,
    /// Between liveness checks of an open connection (pings, Discord quitting).
    pub poll: Duration,
    /// For a reply to the handshake or a command.
    pub reply: Duration,
    /// Retry delays after failed attempts; the last one repeats.
    pub retry: [Duration; 3],
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(2),
            poll: Duration::from_secs(5),
            reply: Duration::from_secs(5),
            retry: [Duration::from_secs(30), Duration::from_secs(45), Duration::from_secs(60)],
        }
    }
}

/// Retry delays: 30 s, 45 s, then every 60 s, back to 30 s after a success.
#[derive(Clone, Debug)]
pub struct Backoff {
    steps: [Duration; 3],
    failures: usize,
}

impl Backoff {
    pub fn new(steps: [Duration; 3]) -> Self {
        Self { steps, failures: 0 }
    }

    /// An attempt failed: how long to wait before the next.
    pub fn failed(&mut self) -> Duration {
        let d = self.steps[self.failures.min(self.steps.len() - 1)];
        self.failures += 1;
        d
    }

    pub fn reset(&mut self) {
        self.failures = 0;
    }
}

// ------------------------------------------------------------------ runtime

/// What the UI tells the thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    Enable(bool),
    Quit,
}

/// What the thread is doing (for Preferences and tests).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Switched off: no connection, no attempts.
    Off,
    /// On, but Discord is not reachable (or refused); retrying.
    Waiting,
    /// Discord accepted the presence.
    Shown,
}

impl State {
    fn from_u8(n: u8) -> State {
        match n {
            1 => State::Waiting,
            2 => State::Shown,
            _ => State::Off,
        }
    }
}

/// The presence thread's handle, owned by the UI.
pub struct Presence {
    tx: Option<Sender<Msg>>,
    done: Option<Receiver<()>>,
    enabled: bool,
    state: Arc<AtomicU8>,
}

impl Presence {
    /// Start the thread with the real sockets.
    pub fn start(enabled: bool) -> Self {
        Self::with(enabled, Box::new(ipc::Sockets), Timing::default(), crate::update::unix_now())
    }

    /// No thread at all (benches and screenshots).
    pub fn disabled() -> Self {
        Self { tx: None, done: None, enabled: false, state: Arc::new(AtomicU8::new(0)) }
    }

    /// Start the thread with `connector` (tests pass a fake).
    pub fn with(enabled: bool, connector: Box<dyn Connector>, timing: Timing, started_unix: u64) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let (done_tx, done) = crossbeam_channel::bounded(1);
        let state = Arc::new(AtomicU8::new(if enabled { 1 } else { 0 }));
        let worker = Worker { rx, connector, timing, started_unix, state: state.clone(), nonce: 0 };
        let spawned = void_media::guard::spawn("discord-presence", "Discord presence", move || {
            worker.run(enabled);
            let _ = done_tx.send(());
        });
        match spawned {
            Ok(_) => Self { tx: Some(tx), done: Some(done), enabled, state },
            Err(e) => {
                log::debug!("discord presence: no thread: {e}");
                Self::disabled()
            }
        }
    }

    /// Turn it on or off (Preferences > Privacy). Off clears it at once.
    pub fn set_enabled(&mut self, on: bool) {
        if on != self.enabled {
            self.enabled = on;
            if let Some(tx) = &self.tx {
                let _ = tx.send(Msg::Enable(on));
            }
        }
    }

    pub fn state(&self) -> State {
        State::from_u8(self.state.load(Ordering::Relaxed))
    }

    /// Clear the presence and stop the thread, waiting at most `wait`.
    pub fn shutdown(&mut self, wait: Duration) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Msg::Quit);
        }
        if let Some(done) = self.done.take() {
            let _ = done.recv_timeout(wait);
        }
    }
}

impl Drop for Presence {
    fn drop(&mut self) {
        // Never wait here: `on_exit` already waited, and a test's drop must not hang.
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Msg::Quit);
        }
    }
}

/// A connection with the presence shown, and what was read but not used.
struct Session {
    conn: Box<dyn Conn>,
    buf: Vec<u8>,
}

impl Session {
    /// The next frame within `wait` (`Err` when the connection is gone or sends garbage).
    fn frame(&mut self, wait: Duration) -> Result<Option<ipc::Frame>, ()> {
        let until = Instant::now() + wait;
        loop {
            match ipc::decode(&mut self.buf) {
                Ok(Some(f)) => return Ok(Some(f)),
                Ok(None) => {}
                Err(e) => {
                    log::debug!("discord presence: bad frame ({e:?}); disconnecting");
                    return Err(());
                }
            }
            let left = until.saturating_duration_since(Instant::now());
            let bytes = self.conn.recv(left).map_err(|_| ())?;
            if bytes.is_empty() {
                return Ok(None);
            }
            self.buf.extend_from_slice(&bytes);
            if self.buf.len() > ipc::MAX_FRAME + 8 {
                return Err(());
            }
        }
    }

    /// The reply to what was just sent, answering pings meanwhile; other
    /// events are skipped. `None` on timeout or a dead connection.
    fn reply(&mut self, wait: Duration) -> Option<Reply> {
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let f = self.frame(left).ok()??;
            if f.op == Op::Ping {
                self.conn.send(&ipc::encode(Op::Pong, &f.json)).ok()?;
                continue;
            }
            match ipc::reply(&f) {
                Reply::Other if !left.is_zero() => continue,
                Reply::Other => return None,
                r => return Some(r),
            }
        }
    }

    /// Still connected: answers pings, notices Discord closing.
    fn alive(&mut self) -> bool {
        loop {
            match self.frame(Duration::from_millis(1)) {
                Err(()) => return false,
                Ok(None) => return true,
                Ok(Some(f)) => match f.op {
                    Op::Ping => {
                        if self.conn.send(&ipc::encode(Op::Pong, &f.json)).is_err() {
                            return false;
                        }
                    }
                    Op::Close => return false,
                    _ => {}
                },
            }
        }
    }
}

struct Worker {
    rx: Receiver<Msg>,
    connector: Box<dyn Connector>,
    timing: Timing,
    started_unix: u64,
    state: Arc<AtomicU8>,
    nonce: u64,
}

impl Worker {
    fn set_state(&self, s: State) {
        self.state.store(s as u8, Ordering::Relaxed);
    }

    fn run(mut self, mut enabled: bool) {
        let mut session: Option<Session> = None;
        let mut backoff = Backoff::new(self.timing.retry);
        let mut next_try = Instant::now() + self.timing.first;
        loop {
            let now = Instant::now();
            let wait = if session.is_some() {
                self.timing.poll
            } else if enabled {
                next_try.saturating_duration_since(now)
            } else {
                Duration::from_secs(3600)
            };
            match self.rx.recv_timeout(wait) {
                Ok(Msg::Enable(on)) if on != enabled => {
                    enabled = on;
                    if on {
                        backoff.reset();
                        next_try = Instant::now();
                        self.set_state(State::Waiting);
                    } else {
                        if let Some(s) = session.take() {
                            self.clear(s);
                        }
                        self.set_state(State::Off);
                    }
                }
                Ok(Msg::Enable(_)) | Err(RecvTimeoutError::Timeout) => {}
                Ok(Msg::Quit) | Err(RecvTimeoutError::Disconnected) => {
                    if let Some(s) = session.take() {
                        self.clear(s);
                    }
                    self.set_state(State::Off);
                    return;
                }
            }
            if !enabled {
                continue;
            }
            if let Some(s) = &mut session {
                if !s.alive() {
                    log::debug!("discord presence: Discord closed the connection; retrying later");
                    session = None;
                    self.set_state(State::Waiting);
                    next_try = Instant::now() + backoff.failed();
                }
                continue;
            }
            if Instant::now() >= next_try {
                match self.connect() {
                    Some(s) => {
                        session = Some(s);
                        backoff.reset();
                        self.set_state(State::Shown);
                    }
                    None => {
                        self.set_state(State::Waiting);
                        next_try = Instant::now() + backoff.failed();
                    }
                }
            }
        }
    }

    /// Connect, shake hands and show the activity.
    fn connect(&mut self) -> Option<Session> {
        let conn = self.connector.connect()?;
        let mut s = Session { conn, buf: vec![] };
        s.conn.send(&ipc::encode(Op::Handshake, &handshake_json())).ok()?;
        if s.reply(self.timing.reply)? != Reply::Ready {
            log::debug!("discord presence: handshake refused");
            return None;
        }
        self.nonce += 1;
        let activity = activity_json(self.started_unix);
        let cmd = set_activity_json(std::process::id(), Some(&activity), self.nonce);
        s.conn.send(&ipc::encode(Op::Frame, &cmd)).ok()?;
        match s.reply(self.timing.reply)? {
            Reply::Ok => {
                log::debug!("discord presence: shown");
                Some(s)
            }
            r => {
                log::debug!("discord presence: refused ({r:?})");
                None
            }
        }
    }

    /// Clear the activity (best effort, briefly), then close.
    fn clear(&mut self, mut s: Session) {
        self.nonce += 1;
        let cmd = set_activity_json(std::process::id(), None, self.nonce);
        if s.conn.send(&ipc::encode(Op::Frame, &cmd)).is_ok() {
            let _ = s.reply(Duration::from_millis(500));
        }
        log::debug!("discord presence: cleared");
    }
}

#[cfg(test)]
mod tests;
