use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_net::UdpSocket;
use rt_ring::Reactor;
use tokio::sync::mpsc;

use crate::attr::Attribute;
use crate::client::datagram_bytes;
use crate::message::{self, Class, Message};
use crate::turn::{CHANNEL_LIFETIME, PERMISSION_LIFETIME};

pub(crate) enum RelayCommand {
    Send { to: SocketAddr, data: Vec<u8> },
    Permission(IpAddr),
    Channel { number: u16, peer: SocketAddr },
}

pub(crate) fn permitted(permissions: &HashMap<IpAddr, Instant>, ip: IpAddr) -> bool {
    permissions
        .get(&ip)
        .is_some_and(|expiry| *expiry > Instant::now())
}

pub(crate) async fn relay_loop(
    reactor: Arc<Reactor>,
    mut socket: UdpSocket,
    mut commands: mpsc::Receiver<RelayCommand>,
    peer_tx: mpsc::Sender<(SocketAddr, Vec<u8>)>,
    client: SocketAddr,
) {
    let mut permissions: HashMap<IpAddr, Instant> = HashMap::new();
    let mut peers: HashMap<SocketAddr, u16> = HashMap::new();
    loop {
        tokio::select! {
            received = socket.recv_from() => {
                let Ok(datagram) = received else { break };
                let from = datagram.from;
                let raw = datagram_bytes(&reactor, &datagram).to_vec();
                reactor.release(datagram.buf);
                if !permitted(&permissions, from.ip()) {
                    continue;
                }
                let packet = match peers.get(&from).copied() {
                    Some(channel) => channel_frame(channel, &raw),
                    None => data_indication(from, &raw),
                };
                if peer_tx.send((client, packet)).await.is_err() {
                    break;
                }
            }
            command = commands.recv() => match command {
                None => break,
                Some(RelayCommand::Send { to, data }) => {
                    let _ = socket.send_to(&data, to).await;
                }
                Some(RelayCommand::Permission(ip)) => {
                    permissions.insert(ip, Instant::now() + Duration::from_secs(PERMISSION_LIFETIME as u64));
                }
                Some(RelayCommand::Channel { number, peer }) => {
                    peers.insert(peer, number);
                    permissions.insert(peer.ip(), Instant::now() + Duration::from_secs(CHANNEL_LIFETIME as u64));
                }
            },
        }
    }
}

fn channel_frame(channel: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + data.len() + 3);
    out.extend_from_slice(&channel.to_be_bytes());
    out.extend_from_slice(&(data.len() as u16).to_be_bytes());
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

fn data_indication(from: SocketAddr, data: &[u8]) -> Vec<u8> {
    let Ok(txid) = Message::transaction_id() else {
        return Vec::new();
    };
    let mut message = Message::new(message::method::DATA, Class::Indication, txid);
    message.attributes.push(Attribute::XorPeerAddress(from));
    message.attributes.push(Attribute::Data(data.to_vec()));
    message.encode().unwrap_or_default()
}
