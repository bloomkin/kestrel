mod aliases;
mod bridge;
mod dns;
mod packet;

use crate::peers::Peer;
use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::Arc,
};
use tailscale::{NodeInfo, PacketIo};
use tokio::sync::{broadcast, mpsc, watch};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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
    fn valid(self) -> bool {
        self.ipv4 != dns::SERVER && self.addresses().into_iter().all(tailnet_ip)
    }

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
    identity: String,
    local: Local,
    peers: Arc<[Peer]>,
    outgoing: mpsc::Sender<Vec<u8>>,
}

type Networks = BTreeMap<usize, Network>;

#[derive(Default)]
struct Topology {
    networks: Networks,
    aliases: aliases::Aliases,
    plan: Arc<Plan>,
}

impl Topology {
    fn update(&mut self) {
        self.plan = Arc::new(Plan::new(&self.networks, &mut self.aliases));
    }
}

#[derive(Clone)]
pub struct Router {
    networks: watch::Sender<Topology>,
    incoming: broadcast::Sender<(usize, Vec<u8>)>,
}

impl Default for Router {
    fn default() -> Self {
        Self {
            networks: watch::Sender::new(Topology::default()),
            incoming: broadcast::channel(256).0,
        }
    }
}

impl Router {
    pub fn addresses(&self, id: usize, peer: &Peer) -> [IpAddr; 2] {
        let state = self.networks.borrow();
        peer.addresses().map(|ip| {
            state
                .plan
                .routes
                .reverse
                .get(&(id, ip))
                .copied()
                .unwrap_or(ip)
        })
    }

    pub fn session(
        &self,
        id: usize,
        notify: impl Fn(Arc<[Peer]>) + Send + Sync + 'static,
    ) -> Session {
        Session {
            id,
            router: self.clone(),
            notify: Box::new(notify),
        }
    }

    pub async fn run(&self, mut notify: impl FnMut(String)) -> Result<(), String> {
        let mut networks = self.networks.subscribe();
        let mut delay = std::time::Duration::ZERO;
        loop {
            let plan = networks.borrow_and_update().plan.clone();
            if plan.routes.forward.is_empty() {
                notify("Waiting for peers".into());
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
                        if networks.borrow_and_update().plan.routes.forward.is_empty() {
                            break None;
                        }
                    }
                }
            };
            if let Some(tunnel) = tunnel {
                let started = tokio::time::Instant::now();
                let result = bridge::forward(
                    tunnel.stream,
                    &mut networks,
                    self.incoming.subscribe(),
                    &mut notify,
                )
                .await;
                // Release the activation before retrying. Authorization and
                // configuration failures from connect() remain user-visible.
                #[cfg(feature = "system-tunnel")]
                drop(tunnel.activation);
                match result {
                    Ok(bridge::Exit::Idle) => continue,
                    Ok(bridge::Exit::Stopped) => return Ok(()),
                    Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                        return Err(format!("VPN stopped. {error}"));
                    }
                    Err(_) => {
                        delay = crate::network::retry_delay(delay, Some(started.elapsed()));
                        notify(format!(
                            "VPN interrupted · Retrying in {}s",
                            delay.as_secs()
                        ));
                        tokio::time::sleep(delay).await;
                    }
                }
            }
        }
    }
}

// One registration per connection attempt. Cancellation removes only that attempt's routes.
pub struct Session {
    id: usize,
    router: Router,
    notify: Box<dyn Fn(Arc<[Peer]>) + Send + Sync>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.unregister();
    }
}

impl Session {
    pub fn unregister(&self) {
        self.router.networks.send_if_modified(|state| {
            if state.networks.remove(&self.id).is_none() {
                return false;
            }
            state.update();
            true
        });
    }

    pub async fn serve(
        &self,
        packets: &PacketIo,
        local: &NodeInfo,
        mut peers: watch::Receiver<Arc<[NodeInfo]>>,
    ) -> &'static str {
        let identity = local
            .tailnet
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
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
            let mut snapshot: Vec<_> = peers
                .borrow_and_update()
                .iter()
                .map(Peer::from_node)
                .collect();
            snapshot.sort_unstable_by(|a, b| {
                b.online
                    .cmp(&a.online)
                    .then(a.name.cmp(&b.name))
                    .then(a.ipv4.cmp(&b.ipv4))
            });
            let snapshot: Arc<[Peer]> = snapshot.into();
            if self.router.networks.send_if_modified(|state| {
                let map = &mut state.networks;
                if map.get(&self.id).is_some_and(|net| {
                    net.peers == snapshot
                        && net.local == local
                        && net.outgoing.same_channel(&outgoing)
                }) {
                    return false;
                }
                map.insert(
                    self.id,
                    Network {
                        identity: identity.clone(),
                        local,
                        peers: snapshot.clone(),
                        outgoing: outgoing.clone(),
                    },
                );
                state.update();
                true
            }) {
                (self.notify)(snapshot);
            }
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
    routes: aliases::Routes,
    domains: BTreeSet<String>,
    records: BTreeMap<String, Vec<IpAddr>>,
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
    fn new(networks: &Networks, aliases: &mut aliases::Aliases) -> Self {
        let mut plan = Self {
            primary: networks.values().map(|n| n.local).find(|a| a.valid()),
            routes: aliases.routes(networks),
            ..Default::default()
        };
        // Count names even for unroutable peers. An address conflict must
        // never cause an ambiguous short name to point at another machine.
        let mut unique = BTreeMap::new();
        for (&id, network) in networks {
            for peer in network.peers.iter() {
                let Some(fqdn) = &peer.fqdn else { continue };
                let Some((short, domain)) = fqdn.split_once('.') else {
                    continue;
                };
                plan.domains.insert(domain.to_owned());
                for name in [
                    fqdn.clone(),
                    short.to_owned(),
                    format!("{short}.kestrel.internal"),
                ] {
                    unique
                        .entry(name)
                        .and_modify(|entry| *entry = None)
                        .or_insert(Some((id, peer)));
                }
            }
        }
        for (name, entry) in unique {
            let Some((id, peer)) = entry else {
                continue;
            };
            let ips: Vec<_> = peer
                .addresses()
                .into_iter()
                .filter_map(|addr| plan.routes.reverse.get(&(id, addr)).copied())
                .collect();
            if !ips.is_empty() {
                plan.records.insert(name, ips);
            }
        }
        plan
    }

    fn summary(&self) -> String {
        let mut text = format!("{} IP routes", self.routes.forward.len());
        if !self.records.is_empty() {
            text.push_str(" · MagicDNS");
        }
        if self.routes.aliased > 0 {
            text.push_str(&format!(" · {} IP aliases", self.routes.aliased));
        }
        text
    }

    // DNS stays on this Mac. Only a local DNS response returns to the tunnel here.
    fn outbound(&self, networks: &Networks, mut data: Vec<u8>) -> Option<Vec<u8>> {
        let (src, dst) = packet::addresses(&data)?;
        if dst == dns::SERVER && src == self.primary?.ipv4 && !self.domains.is_empty() {
            return dns::answer(&data, &self.records);
        }
        let &(id, real) = self.routes.forward.get(&dst)?;
        let net = networks.get(&id)?;
        if src == self.primary?.for_peer(dst)
            && packet::translate(&mut data, (src, dst), (net.local.for_peer(dst), real))
        {
            // A stalled device must not stall other tailnets.
            let _ = net.outgoing.try_send(data);
        }
        None
    }

    fn inbound(&self, networks: &Networks, id: usize, data: &mut [u8]) -> Option<()> {
        let (src, dst) = packet::addresses(data)?;
        let &alias = self.routes.reverse.get(&(id, src))?;
        if dst != networks.get(&id)?.local.for_peer(src) {
            return None;
        }
        packet::translate(data, (src, dst), (alias, self.primary?.for_peer(src))).then_some(())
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
        let peer = |ipv4, fqdn: &str| Peer {
            stable_id: fqdn.into(),
            name: fqdn.split('.').next().unwrap().into(),
            fqdn: Some(fqdn.into()),
            ipv4,
            ipv6: Ipv6Addr::UNSPECIFIED,
            online: None,
        };
        let (a, mut first) = mpsc::channel(1);
        let (b, mut second) = mpsc::channel(1);
        let mut networks = BTreeMap::from([
            (
                1,
                Network {
                    identity: "a.ts.net".into(),
                    local: local(1),
                    peers: Arc::from([
                        peer(local(2).ipv4, "local.a.ts.net"),
                        peer(local(3).ipv4, "duplicate.a.ts.net"),
                        peer([8, 8, 8, 8].into(), "foreign.a.ts.net"),
                        peer(local(5).ipv4, "box.a.ts.net"),
                    ]),
                    outgoing: a,
                },
            ),
            (
                2,
                Network {
                    identity: "b.ts.net".into(),
                    local: local(2),
                    peers: Arc::from([
                        peer(local(3).ipv4, "another.b.ts.net"),
                        peer(local(4).ipv4, "box.b.ts.net"),
                    ]),
                    outgoing: b,
                },
            ),
        ]);
        let mut book = aliases::Aliases::default();
        let plan = Plan::new(&networks, &mut book);
        assert_eq!(plan.routes.aliased, 3);
        assert_eq!(plan.records["box.a.ts.net"], [ip(5)]);
        assert_eq!(plan.records["box.b.ts.net"], [ip(4)]);
        let left = plan.records["duplicate.a.ts.net"][0];
        let right = plan.records["another.b.ts.net"][0];
        assert_ne!(left, right);
        assert_ne!(plan.records["local.a.ts.net"], [ip(2)]);
        for unavailable in ["box.kestrel.internal", "box", "foreign.a.ts.net"] {
            assert!(!plan.records.contains_key(unavailable));
        }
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
        let mut request = udp(1, 3);
        assert!(packet::translate(
            &mut request,
            (ip(1), ip(3)),
            (ip(1), right)
        ));
        plan.outbound(&networks, request);
        assert_eq!(second.try_recv().unwrap(), udp(2, 3));
        assert!(first.try_recv().is_err());
        let mut reply = udp(3, 2);
        plan.inbound(&networks, 2, &mut reply).unwrap();
        assert_eq!(packet::addresses(&reply), Some((right, ip(1))));
        networks.remove(&1);
        let remaining = Plan::new(&networks, &mut book);
        assert_eq!(remaining.records["another.b.ts.net"], [right]);
        assert_eq!(remaining.records["box.kestrel.internal"], [ip(4)]);
        assert!(!remaining.records.contains_key("box.a.ts.net"));
    }

    #[test]
    fn aliases_are_independent_of_mac_session_and_other_tailnets() {
        let network = |zone: &str, machine, original| Network {
            identity: format!("{zone}.ts.net"),
            local: Local {
                ipv4: [100, 64, 1, machine].into(),
                ipv6: format!("fd7a:115c:a1e0::{machine}").parse().unwrap(),
            },
            peers: Arc::from([Peer {
                stable_id: format!("peer-{zone}"),
                name: "shared".into(),
                fqdn: Some(format!("shared.{zone}.ts.net")),
                ipv4: original,
                ipv6: "fd7a:115c:a1e0::abcd".parse().unwrap(),
                online: None,
            }]),
            outgoing: mpsc::channel(1).0,
        };
        let ip = Ipv4Addr::new(100, 64, 2, 3);
        let mac_a = BTreeMap::from([(1, network("a", 1, ip)), (2, network("b", 2, ip))]);
        let mac_b = BTreeMap::from([
            (42, network("c", 4, ip)),
            (77, network("a", 5, ip)),
            (91, network("d", 6, ip)),
        ]);
        fn plan(nets: &Networks) -> Plan {
            Plan::new(nets, &mut aliases::Aliases::default())
        }
        let a = plan(&mac_a);
        let b = plan(&mac_b);
        let shared = "shared.a.ts.net";
        assert_eq!(a.records[shared], b.records[shared]);
        // Keep assignments stable across versions as well as across machines.
        assert_eq!(
            a.records[shared],
            [
                "100.123.191.107".parse::<IpAddr>().unwrap(),
                "fd7a:115c:a1e0:ffff:be00:3316:8c94:8630".parse().unwrap(),
            ]
        );
        let IpAddr::V4(candidate) = a.records[shared][0] else {
            panic!()
        };
        let mut extra = mac_b;
        extra.insert(99, network("extra", 8, candidate));
        let c = plan(&extra);
        assert_ne!(c.records[shared][0], candidate);
        assert_eq!(c.records[shared][1], b.records[shared][1]);
        assert_eq!(c.records["shared.extra.ts.net"][0], candidate);
    }
}
