use std::io;
use std::net::UdpSocket;
use std::sync::{Arc, Barrier};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, Socket, Type};

use crate::config::Config;
use crate::query::Rng;
use crate::stats::{Malformed, MALFORMED_KINDS};

const RECV_BUF: usize = 4096;
const LOOP_PAUSE: Duration = Duration::from_millis(1);

pub fn spawn(config: Config, barrier: Arc<Barrier>) -> JoinHandle<Malformed> {
    thread::spawn(move || {
        let mut stats = Malformed::default();
        let socket = connect_udp(&config.addr);
        barrier.wait();
        let Ok(socket) = socket else {
            stats.errors += 1;
            return stats;
        };
        let _ = socket.set_nonblocking(true);
        let deadline = Instant::now() + config.duration;
        let mut rng = Rng::new(config.seed ^ 0xA5A5_5A5A_C3C3_3C3C);
        let mut packet = Vec::with_capacity(RECV_BUF);
        let mut recv = vec![0u8; RECV_BUF];
        let mut last = Instant::now();
        let mut tokens = 0.0f64;
        let rate = config.malformed_qps as f64;
        while Instant::now() < deadline {
            let now = Instant::now();
            let elapsed = now.duration_since(last);
            last = now;
            tokens += rate * elapsed.as_secs_f64();
            tokens = tokens.min(rate * 0.1 + 1.0);
            let budget = tokens.floor() as usize;
            tokens -= budget as f64;
            for _ in 0..budget {
                let kind = rng.below(MALFORMED_KINDS as u64) as usize;
                build(&mut packet, kind, &mut rng);
                match socket.send(&packet) {
                    Ok(_) => {
                        stats.sent += 1;
                        stats.kinds[kind] += 1;
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                    Err(_) => stats.errors += 1,
                }
            }
            drain(&socket, &mut stats, &mut recv);
            thread::sleep(LOOP_PAUSE);
        }
        stats
    })
}

fn drain(socket: &UdpSocket, stats: &mut Malformed, recv: &mut [u8]) {
    loop {
        match socket.recv(recv) {
            Ok(length) => {
                if length < 12 {
                    stats.short_replies += 1;
                } else {
                    stats.replies += 1;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => {
                stats.errors += 1;
                return;
            }
        }
    }
}

fn build(out: &mut Vec<u8>, kind: usize, rng: &mut Rng) {
    match kind {
        0 => {
            let length = 1 + rng.below(64) as usize;
            rng.fill(out, length);
        }
        1 => {
            rng.fill(out, 8);
        }
        2 => {
            header(out, rng, 1);
            out.extend_from_slice(&[20, b'a', b'b', b'c']);
        }
        3 => {
            header(out, rng, 1);
            out.extend_from_slice(&[0xc0, 0x0c, 0x00, 0x01, 0x00, 0x01]);
        }
        4 => {
            header(out, rng, 1);
            out.push(64);
            out.extend_from_slice(&[b'x'; 64]);
            out.extend_from_slice(&[0x00, 0x01, 0x00, 0x01]);
        }
        _ => {
            header(out, rng, 1);
            let target = 4096;
            while out.len() < target {
                out.extend_from_slice(&rng.next_u64().to_le_bytes());
            }
            out.truncate(target);
        }
    }
}

fn header(out: &mut Vec<u8>, rng: &mut Rng, questions: u16) {
    out.clear();
    out.extend_from_slice(&(rng.next_u64() as u16).to_be_bytes());
    out.extend_from_slice(&0x0100u16.to_be_bytes());
    out.extend_from_slice(&questions.to_be_bytes());
    out.extend_from_slice(&[0; 6]);
}

fn connect_udp(addr: &std::net::SocketAddr) -> io::Result<UdpSocket> {
    let domain = if addr.is_ipv4() {
        Domain::IPV4
    } else {
        Domain::IPV6
    };
    let socket = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
    let _ = socket.set_send_buffer_size(1024 * 1024);
    socket.set_nonblocking(true)?;
    socket.connect(&(*addr).into())?;
    Ok(socket.into())
}
