//! Map overlapping addresses to individual host routes on this Mac.
//! Keep assignments through reconnects so a cached answer can't change owners.
use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

use aws_lc_rs::digest::{SHA256, digest};

use super::{Networks, dns, tailnet_ip};

#[derive(Default)]
pub(super) struct Aliases {
    assigned: BTreeMap<(String, IpAddr), IpAddr>,
    reserved: BTreeSet<IpAddr>,
    ambiguous: BTreeSet<IpAddr>,
}

#[derive(Default)]
pub(super) struct Routes {
    pub forward: BTreeMap<IpAddr, (usize, IpAddr)>,
    pub reverse: BTreeMap<(usize, IpAddr), IpAddr>,
    pub aliased: usize,
}

impl Aliases {
    pub fn routes(&mut self, networks: &Networks) -> Routes {
        let mut owners = BTreeMap::<IpAddr, BTreeMap<usize, Option<&str>>>::new();
        let mut real = BTreeSet::new();
        for (&id, net) in networks {
            if !net.local.valid() {
                continue;
            }
            real.extend(net.local.addresses());
            for peer in net.peers.iter() {
                for ip in peer.addresses() {
                    if !tailnet_ip(ip) || ip == dns::SERVER {
                        continue;
                    }
                    // Multiple owners within one network are indistinguishable on the wire.
                    owners
                        .entry(ip)
                        .or_default()
                        .entry(id)
                        .and_modify(|owner| *owner = None)
                        .or_insert(Some(&peer.stable_id));
                }
            }
        }
        for (&ip, peers) in &owners {
            if peers.len() > 1 || real.contains(&ip) {
                self.ambiguous.insert(ip);
            }
        }
        real.extend(owners.keys().copied());
        self.reserved.extend(&real);
        // If a real address appears on an existing alias, neither peer should
        // get traffic intended for the other. Retire that address entirely.
        self.assigned.retain(|_, alias| {
            if real.contains(alias) {
                self.ambiguous.insert(*alias);
                return false;
            }
            true
        });
        let mut routes = Routes::default();
        let mut pending = BTreeMap::new();
        for (ip, peers) in owners {
            for (id, stable_id) in peers {
                let Some(stable_id) = stable_id else { continue };
                if self.ambiguous.contains(&ip) {
                    let owner = format!("{}:{stable_id}", networks[&id].identity);
                    pending.entry((owner, ip)).or_insert(id);
                } else {
                    routes.forward.insert(ip, (id, ip));
                    routes.reverse.insert((id, ip), ip);
                }
            }
        }
        // Resolve competing candidates by stable identity, never session order.
        for (key, id) in pending {
            let ip = key.1;
            let alias = match self.assigned.get(&key) {
                Some(&alias) => alias,
                None => {
                    let Some(alias) = self.allocate(&key) else {
                        continue;
                    };
                    self.assigned.insert(key, alias);
                    alias
                }
            };
            routes.aliased += 1;
            routes.forward.insert(alias, (id, ip));
            routes.reverse.insert((id, ip), alias);
        }
        routes
    }

    fn allocate(&mut self, (owner, ip): &(String, IpAddr)) -> Option<IpAddr> {
        // Use the same candidate on every Mac, independent of which other
        // tailnets it has joined. Only probe further if the candidate is taken.
        let hash = digest(&SHA256, format!("{owner}/{ip}").as_bytes());
        let start = u64::from_be_bytes(hash.as_ref()[..8].try_into().unwrap());
        for offset in 0..=self.reserved.len() {
            let index = start.wrapping_add(offset as u64);
            // Individual /32 and /128 routes inside the existing tunnel ranges.
            let candidate = match ip {
                IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::from(
                    u32::from(Ipv4Addr::new(100, 120, 0, 0)) | (index as u32 & 0x7_ffff),
                )),
                IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::from(
                    0xfd7a_115c_a1e0_ffff_0000_0000_0000_0000 | index as u128,
                )),
            };
            if self.reserved.insert(candidate) {
                return Some(candidate);
            }
        }
        None
    }
}
