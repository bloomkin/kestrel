mod bridge;
mod packet;

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::Arc,
};
use tailscale::{NodeInfo, PacketIo};
use tokio::sync::{broadcast, mpsc, watch};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Local {
    ipv4: Ipv4Addr,
    ipv6: Ipv6Addr,
}

impl From<&NodeInfo> for Local {
    fn from(node: &NodeInfo) -> Self {
        Self {
            ipv4: node.tailnet_address.ipv4.addr(),
            ipv6: node.tailnet_address.ipv6.addr(),
        }
    }
}

impl Local {
    fn for_peer(self, peer: IpAddr) -> IpAddr {
        match peer {
            IpAddr::V4(_) => self.ipv4.into(),
            IpAddr::V6(_) => self.ipv6.into(),
        }
    }

    fn addresses(self) -> [IpAddr; 2] {
        [self.ipv4.into(), self.ipv6.into()]
    }
}

#[derive(Clone)]
struct Network {
    local: Local,
    peers: BTreeSet<IpAddr>,
    outgoing: mpsc::Sender<Vec<u8>>,
}

type Networks = BTreeMap<usize, Network>;

#[derive(Clone)]
pub struct Router {
    networks: watch::Sender<Networks>,
    incoming: broadcast::Sender<(usize, Vec<u8>)>,
}

impl Default for Router {
    fn default() -> Self {
        Self {
            networks: watch::Sender::new(Networks::new()),
            incoming: broadcast::channel(256).0,
        }
    }
}

impl Router {
    pub fn session(&self, id: usize) -> Session {
        Session {
            id,
            router: self.clone(),
        }
    }

    pub async fn run(&self, mut notify: impl FnMut(String)) -> Result<(), String> {
        let mut networks = self.networks.subscribe();
        loop {
            let plan = Plan::new(&networks.borrow_and_update());
            if plan.routes.is_empty() {
                notify(if plan.conflicts.is_empty() {
                    "Waiting for peers".into()
                } else {
                    plan.summary()
                });
                networks.changed().await.map_err(|_| "No more sessions")?;
                continue;
            }
            notify("Starting VPN · Allow Kestrel in System Settings".into());
            let connection = bridge::connect();
            tokio::pin!(connection);
            let tunnel = loop {
                tokio::select! {
                    result = &mut connection => break Some(result?),
                    _ = networks.changed() => {
                        if Plan::new(&networks.borrow_and_update()).routes.is_empty() {
                            break None;
                        }
                    }
                }
            };
            if let Some(tunnel) = tunnel {
                bridge::forward(
                    tunnel.stream,
                    &mut networks,
                    self.incoming.subscribe(),
                    &mut notify,
                )
                .await
                .map_err(|e| format!("VPN stopped. {e}"))?;
            }
        }
    }
}

// One registration per connection attempt. Cancellation removes only that attempt's routes.
pub struct Session {
    id: usize,
    router: Router,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.router
            .networks
            .send_if_modified(|map| map.remove(&self.id).is_some());
    }
}

impl Session {
    pub async fn serve(
        &self,
        packets: &PacketIo,
        local: &NodeInfo,
        mut peers: watch::Receiver<Arc<[NodeInfo]>>,
    ) -> &'static str {
        let local = Local::from(local);
        let (outgoing, mut rx) = mpsc::channel::<Vec<u8>>(128);
        let send = async {
            while let Some(packet) = rx.recv().await {
                if packets
                    .send(&packet)
                    .await
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe)
                {
                    break;
                }
            }
        };
        tokio::pin!(send);
        loop {
            let addresses = peers
                .borrow_and_update()
                .iter()
                .flat_map(|node| Local::from(node).addresses())
                .collect();
            self.router.networks.send_if_modified(|map| {
                if map.get(&self.id).is_some_and(|net| {
                    net.peers == addresses
                        && net.local == local
                        && net.outgoing.same_channel(&outgoing)
                }) {
                    return false;
                }
                map.insert(
                    self.id,
                    Network {
                        local,
                        peers: addresses,
                        outgoing: outgoing.clone(),
                    },
                );
                true
            });
            loop {
                tokio::select! {
                    _ = &mut send => return "Packet transport closed",
                    changed = peers.changed() => {
                        if changed.is_err() { return "Peer discovery stopped"; }
                        break;
                    }
                    packet = packets.recv() => {
                        let Some(packet) = packet else { return "Packet transport closed" };
                        // Drain the device even when system routing is off. Never replay old packets.
                        let _ = self.router.incoming.send((self.id, packet));
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct Plan {
    primary: Option<Local>,
    routes: BTreeMap<IpAddr, usize>,
    conflicts: BTreeSet<IpAddr>,
}

fn tailnet_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64,
        IpAddr::V6(a) => a
            .octets()
            .starts_with(&[0xfd, 0x7a, 0x11, 0x5c, 0xa1, 0xe0]),
    }
}

impl Plan {
    fn new(networks: &Networks) -> Self {
        let mut plan = Self::default();
        let local: BTreeSet<_> = networks
            .values()
            .flat_map(|n| n.local.addresses())
            .collect();
        for (&id, net) in networks {
            if !net.local.addresses().into_iter().all(tailnet_ip) {
                continue;
            }
            plan.primary.get_or_insert(net.local);
            for &addr in &net.peers {
                if !tailnet_ip(addr) {
                    continue;
                }
                if local.contains(&addr) || plan.routes.insert(addr, id).is_some() {
                    plan.conflicts.insert(addr);
                }
            }
        }
        for addr in &plan.conflicts {
            plan.routes.remove(addr);
        }
        plan
    }

    fn summary(&self) -> String {
        let mut text = format!("{} IP routes", self.routes.len());
        if let Some(first) = self.conflicts.first() {
            text.push_str(&format!(" · Conflict skipped: {first}"));
            if self.conflicts.len() > 1 {
                text.push_str(&format!(" (+{})", self.conflicts.len() - 1));
            }
        }
        text
    }

    fn outbound(&self, networks: &Networks, mut data: Vec<u8>) -> Option<()> {
        let (src, dst) = packet::addresses(&data)?;
        let net = networks.get(self.routes.get(&dst)?)?;
        if src == self.primary?.for_peer(dst)
            && packet::translate(&mut data, src, net.local.for_peer(dst))
        {
            // A stalled device must not stall other tailnets.
            net.outgoing.try_send(data).ok()?;
        }
        Some(())
    }

    fn inbound(&self, networks: &Networks, id: usize, data: &mut [u8]) -> Option<()> {
        let (src, dst) = packet::addresses(data)?;
        if self.routes.get(&src) != Some(&id) || dst != networks.get(&id)?.local.for_peer(src) {
            return None;
        }
        packet::translate(data, dst, self.primary?.for_peer(src)).then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use etherparse::PacketBuilder;

    #[test]
    fn ambiguous_and_foreign_addresses_never_cross_tailnets() {
        let local = |n| Local {
            ipv4: Ipv4Addr::new(100, 64, 0, n),
            ipv6: format!("fd7a:115c:a1e0::{n}").parse().unwrap(),
        };
        let ip = |n| IpAddr::V4(local(n).ipv4);
        let (a, mut first) = mpsc::channel(1);
        let (b, mut second) = mpsc::channel(1);
        let mut networks = BTreeMap::from([
            (
                1,
                Network {
                    local: local(1),
                    peers: BTreeSet::from([ip(2), ip(3), "8.8.8.8".parse().unwrap()]),
                    outgoing: a,
                },
            ),
            (
                2,
                Network {
                    local: local(2),
                    peers: BTreeSet::from([ip(3), ip(4)]),
                    outgoing: b,
                },
            ),
        ]);
        let plan = Plan::new(&networks);
        assert_eq!(plan.routes, BTreeMap::from([(ip(4), 2)]));
        assert_eq!(plan.conflicts, BTreeSet::from([ip(2), ip(3)]));
        let udp = |a, b| {
            let mut packet = vec![];
            PacketBuilder::ipv4(local(a).ipv4.octets(), local(b).ipv4.octets(), 64)
                .udp(443, 53000)
                .write(&mut packet, b"data")
                .unwrap();
            packet
        };
        plan.outbound(&networks, udp(1, 3));
        plan.outbound(&networks, udp(1, 4));
        assert_eq!(second.try_recv().unwrap(), udp(2, 4));
        assert!(first.try_recv().is_err());
        assert!(plan.inbound(&networks, 1, &mut udp(4, 1)).is_none());
        assert!(plan.inbound(&networks, 2, &mut udp(4, 1)).is_none());
        let mut reply = udp(4, 2);
        plan.inbound(&networks, 2, &mut reply).unwrap();
        assert_eq!(reply, udp(4, 1));
        networks.remove(&1);
        assert_eq!(Plan::new(&networks).routes.get(&ip(3)), Some(&2));
    }
}
