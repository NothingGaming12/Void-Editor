use super::*;
use parking_lot::Mutex;
use std::io;

/// A pretend Discord app: answers the handshake and commands like the real
/// one, records every frame the editor sent, and can be quit or garbled.
#[derive(Default)]
struct Fake {
    running: bool,
    /// Reply garbage instead of READY.
    garbage: bool,
    /// Frames the editor sent, decoded.
    sent: Vec<ipc::Frame>,
    /// Bytes waiting for the editor to read.
    inbox: Vec<u8>,
    /// Open connections (a new one closes the old).
    generation: u32,
    connects: u32,
}

type Shared = Arc<Mutex<Fake>>;

struct FakeConnector(Shared);

impl Connector for FakeConnector {
    fn connect(&mut self) -> Option<Box<dyn Conn>> {
        let mut f = self.0.lock();
        f.connects += 1;
        if !f.running {
            return None;
        }
        f.generation += 1;
        f.inbox.clear();
        Some(Box::new(FakeConn { fake: self.0.clone(), generation: f.generation, buf: vec![] }))
    }
}

struct FakeConn {
    fake: Shared,
    generation: u32,
    buf: Vec<u8>,
}

impl Conn for FakeConn {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut f = self.fake.lock();
        if !f.running || f.generation != self.generation {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.buf.extend_from_slice(bytes);
        while let Ok(Some(frame)) = ipc::decode(&mut self.buf) {
            let answer = match frame.op {
                Op::Handshake if f.garbage => Some((Op::Frame, "\u{1}not json".to_string())),
                Op::Handshake => Some((
                    Op::Frame,
                    r#"{"cmd":"DISPATCH","data":{"v":1,"user":{"username":"x"}},"evt":"READY","nonce":null}"#
                        .to_string(),
                )),
                Op::Frame => {
                    Some((Op::Frame, r#"{"cmd":"SET_ACTIVITY","data":null,"evt":null,"nonce":"1"}"#.to_string()))
                }
                _ => None,
            };
            if let Some((op, json)) = answer {
                f.inbox.extend_from_slice(&ipc::encode(op, &json));
            }
            f.sent.push(frame);
        }
        Ok(())
    }

    fn recv(&mut self, wait: Duration) -> io::Result<Vec<u8>> {
        let until = Instant::now() + wait;
        loop {
            {
                let mut f = self.fake.lock();
                if !f.running || f.generation != self.generation {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                if !f.inbox.is_empty() {
                    return Ok(std::mem::take(&mut f.inbox));
                }
            }
            if Instant::now() >= until {
                return Ok(vec![]);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

fn fast() -> Timing {
    Timing {
        first: Duration::ZERO,
        poll: Duration::from_millis(10),
        reply: Duration::from_millis(300),
        retry: [Duration::from_millis(30), Duration::from_millis(45), Duration::from_millis(60)],
    }
}

fn wait_for(what: &str, mut cond: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    while !cond() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Every `"key":` in a JSON text.
fn keys(json: &str) -> Vec<String> {
    let mut out = vec![];
    let mut rest = json;
    while let Some(i) = rest.find("\":") {
        let start = rest[..i].rfind('"').map_or(0, |s| s + 1);
        out.push(rest[start..i].to_string());
        rest = &rest[i + 2..];
    }
    out
}

#[test]
fn the_activity_holds_only_the_app_name_details_image_and_start_time() {
    assert_eq!(
        activity_json(1_766_000_000),
        r#"{"details":"Editing a video","timestamps":{"start":1766000000},"assets":{"large_image":"void","large_text":"Void Editor"}}"#
    );
    let cmd = set_activity_json(42, Some(&activity_json(5)), 7);
    let mut k = keys(&cmd);
    k.sort();
    let mut want = [
        "cmd",
        "args",
        "pid",
        "activity",
        "details",
        "timestamps",
        "start",
        "assets",
        "large_image",
        "large_text",
        "nonce",
    ];
    want.sort();
    assert_eq!(k, want);
    assert_eq!(keys(&set_activity_json(42, None, 8)), ["cmd", "args", "pid", "nonce"], "clearing sends no activity");
    assert_eq!(handshake_json(), r#"{"v":1,"client_id":"1583537681508466691"}"#);
}

#[test]
fn every_frame_sent_carries_only_allowed_fields() {
    let fake: Shared = Arc::new(Mutex::new(Fake { running: true, ..Default::default() }));
    let mut p = Presence::with(true, Box::new(FakeConnector(fake.clone())), fast(), 1_700_000_000);
    wait_for("the presence", || p.state() == State::Shown);
    p.shutdown(Duration::from_secs(2));
    let sent = fake.lock().sent.clone();
    assert_eq!(sent.len(), 3, "handshake, show, clear: {sent:?}");
    assert_eq!((sent[0].op, sent[1].op, sent[2].op), (Op::Handshake, Op::Frame, Op::Frame));
    let allowed = [
        "v",
        "client_id",
        "cmd",
        "args",
        "pid",
        "activity",
        "details",
        "timestamps",
        "start",
        "assets",
        "large_image",
        "large_text",
        "nonce",
    ];
    for f in &sent {
        for k in keys(&f.json) {
            assert!(allowed.contains(&k.as_str()), "unexpected field {k} in {}", f.json);
        }
        // Nothing about a project: no paths, no file names.
        assert!(!f.json.contains(['/', '\\']) && !f.json.contains(".void") && !f.json.contains(".mp4"), "{}", f.json);
    }
    assert!(sent[1].json.contains(r#""start":1700000000"#));
    assert!(!sent[2].json.contains("activity"), "exit clears the presence");
    assert_eq!(p.state(), State::Off);
}

#[test]
fn without_discord_it_retries_quietly_on_a_slowing_timer() {
    let mut b = Backoff::new(Timing::default().retry);
    let secs: Vec<u64> = (0..5).map(|_| b.failed().as_secs()).collect();
    assert_eq!(secs, [30, 45, 60, 60, 60], "between 30 and 60 seconds, never faster");
    b.reset();
    assert_eq!(b.failed().as_secs(), 30);

    let fake: Shared = Arc::new(Mutex::new(Fake::default()));
    let mut p = Presence::with(true, Box::new(FakeConnector(fake.clone())), fast(), 1);
    wait_for("a few attempts", || fake.lock().connects >= 3);
    assert_eq!(p.state(), State::Waiting);
    // Discord starts: the next attempt shows the presence.
    fake.lock().running = true;
    wait_for("the presence", || p.state() == State::Shown);
    // Discord quits: noticed, and it reconnects once Discord is back.
    fake.lock().running = false;
    wait_for("the disconnect", || p.state() == State::Waiting);
    fake.lock().running = true;
    wait_for("the reconnect", || p.state() == State::Shown);
    p.shutdown(Duration::from_secs(2));
}

#[test]
fn turning_it_off_clears_at_once_and_stops_trying_and_on_reconnects() {
    let fake: Shared = Arc::new(Mutex::new(Fake { running: true, ..Default::default() }));
    let mut p = Presence::with(true, Box::new(FakeConnector(fake.clone())), fast(), 1);
    wait_for("the presence", || p.state() == State::Shown);
    p.set_enabled(false);
    wait_for("off", || p.state() == State::Off);
    {
        let f = fake.lock();
        let last = f.sent.last().unwrap();
        assert!(last.json.contains("SET_ACTIVITY") && !last.json.contains("activity\""), "cleared: {}", last.json);
    }
    let connects = fake.lock().connects;
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(fake.lock().connects, connects, "no attempts while off");
    p.set_enabled(true);
    wait_for("shown again without a restart", || p.state() == State::Shown);
    assert!(fake.lock().connects > connects);
    p.shutdown(Duration::from_secs(2));

    // Off from the start: never even tries.
    let fake: Shared = Arc::new(Mutex::new(Fake { running: true, ..Default::default() }));
    let mut p = Presence::with(false, Box::new(FakeConnector(fake.clone())), fast(), 1);
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!((fake.lock().connects, p.state()), (0, State::Off));
    p.shutdown(Duration::from_secs(2));
}

#[test]
fn malformed_replies_never_panic_and_are_retried_later() {
    let fake: Shared = Arc::new(Mutex::new(Fake { running: true, garbage: true, ..Default::default() }));
    let mut p = Presence::with(true, Box::new(FakeConnector(fake.clone())), fast(), 1);
    wait_for("two attempts", || fake.lock().connects >= 2);
    assert_eq!(p.state(), State::Waiting);
    fake.lock().garbage = false;
    wait_for("the presence", || p.state() == State::Shown);
    p.shutdown(Duration::from_secs(2));
}

#[test]
fn a_disabled_presence_has_no_thread() {
    let mut p = Presence::disabled();
    p.set_enabled(true);
    assert_eq!(p.state(), State::Off);
    p.shutdown(Duration::from_millis(1));
}

/// Opt-in check against a real Discord app (`VOID_DISCORD_LIVE_TEST=1`):
/// read-only apart from the presence itself, which is cleared at the end.
#[test]
fn live_discord_accepts_the_presence_when_asked_to_test() {
    if std::env::var_os("VOID_DISCORD_LIVE_TEST").is_none() {
        return;
    }
    let timing = Timing { first: Duration::ZERO, ..Timing::default() };
    let mut p = Presence::with(true, Box::new(ipc::Sockets), timing, crate::update::unix_now());
    let until = Instant::now() + Duration::from_secs(10);
    while p.state() != State::Shown && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    println!("discord live test: presence {:?}", p.state());
    std::thread::sleep(Duration::from_secs(3));
    p.shutdown(Duration::from_secs(2));
}
