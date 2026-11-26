//! Helpers shared by the daemon's integration tests.
#![allow(dead_code)]

pub mod fuzzkit;

use std::net::{TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use downrange_core::ipc::{self, Health, Hello, Message};
use downrange_core::schema::Mission;
use downrange_gen::{DemoRocket, Framer, Impair, DEMO_MISSION_TOML};
use downranged::{Daemon, Options};

static N: AtomicU32 = AtomicU32::new(0);

pub fn tmp(name: &str) -> PathBuf {
    let n = N.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!("downrange-test-{}-{n}-{name}", std::process::id()));
    let _ = std::fs::remove_file(&p);
    p
}

pub fn mission() -> Arc<Mission> {
    Arc::new(Mission::from_toml(DEMO_MISSION_TOML).unwrap())
}

pub fn opts_for(mission: Arc<Mission>, record: Option<PathBuf>, tcp: bool) -> Options {
    let mut o = Options::new(mission);
    o.udp = "127.0.0.1:0".into();
    o.tcp = tcp.then(|| "127.0.0.1:0".to_string());
    o.record = record;
    o.sync_ms = 100;
    o
}

pub fn opts(record: Option<PathBuf>, tcp: bool) -> Options {
    opts_for(mission(), record, tcp)
}

pub fn wait_for(d: &Daemon, what: &str, f: impl Fn(&Health) -> bool) -> Health {
    let t = Instant::now();
    loop {
        let h = d.health();
        if f(&h) {
            return h;
        }
        assert!(t.elapsed() < Duration::from_secs(20), "timed out waiting for {what}: {h:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub fn socket_to(d: &Daemon) -> UdpSocket {
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    sock.connect(d.udp_addr.unwrap()).unwrap();
    sock
}

/// Send `packets` packets from `rocket` through `framer`, paced to stay inside the loopback receive buffer.
/// Every datagram sent is appended to `sent` if given.
pub fn pump(d: &Daemon, rocket: &mut DemoRocket, framer: &mut Framer, packets: usize, mut sent: Option<&mut Vec<Vec<u8>>>) {
    let sock = socket_to(d);
    for i in 0..packets {
        framer.push(&rocket.next_packet(), |b| {
            sock.send(b).unwrap();
            if let Some(s) = sent.as_deref_mut() {
                s.push(b.to_vec());
            }
        });
        if i % 64 == 0 {
            std::thread::sleep(Duration::from_micros(300));
        }
        // Test senders must not overload the daemon by accident: a slow CI disk can stall the
        // recorder for longer than the 8,192-frame queue covers at this send rate. Wait for the
        // queues to drain before sending more. Overload is tested on purpose elsewhere.
        if i % 1024 == 1023 {
            drain(d);
        }
    }
}

/// Wait until the daemon's queues are nearly empty, or 20 s.
#[allow(dead_code)]
pub fn drain(d: &Daemon) {
    let t = Instant::now();
    loop {
        let h = d.health();
        if (h.rec_queue < 1024 && h.dec_queue < 1024 && h.ana_queue < 1024) || t.elapsed() > Duration::from_secs(20) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub fn send(d: &Daemon, packets: usize, impair: Impair, seed: u64) -> Framer {
    let mut rocket = DemoRocket::new(seed, None);
    let mut framer = Framer::new(impair, seed);
    pump(d, &mut rocket, &mut framer, packets, None);
    framer
}

pub struct Client {
    pub stream: TcpStream,
    scratch: Vec<u8>,
    health_len: usize,
}

impl Client {
    pub fn connect(d: &Daemon) -> (Client, Hello) {
        let stream = TcpStream::connect(d.tcp_addr.unwrap()).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut c = Client {
            stream,
            scratch: vec![],
            health_len: 0,
        };
        let Message::Hello(h) = c.next() else {
            panic!("first message must be hello")
        };
        c.health_len = h.health_fields.len();
        (c, *h)
    }
    pub fn next(&mut self) -> Message {
        ipc::read_message(&mut self.stream, &mut self.scratch).unwrap();
        ipc::decode(&self.scratch, self.health_len).unwrap()
    }
}
