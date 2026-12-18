use super::{Plan, Topology, dns};
use crate::dns_config::Resolvers;
use route_manager::{Route, RouteManager};
use std::{collections::BTreeSet, io, net::IpAddr, time::Duration};
use tailscale::PacketIo;
use tokio::sync::{broadcast, watch};
use tun_rs::DeviceBuilder;

struct HostRoutes {
    manager: RouteManager,
    index: u32,
    installed: BTreeSet<IpAddr>,
}

fn prefix(address: IpAddr) -> u8 {
    if address.is_ipv4() { 32 } else { 128 }
}

fn owned_host(route: &Route, index: u32, installed: &BTreeSet<IpAddr>) -> bool {
    route.if_index() == Some(index)
        && !route.if_scope()
        && route.prefix() == prefix(route.destination())
        && installed.contains(&route.destination())
}

impl HostRoutes {
    fn apply(&mut self, plan: &Plan) -> io::Result<()> {
        let mut wanted: BTreeSet<_> = plan.routes.forward.keys().copied().collect();
        if !plan.domains.is_empty() {
            wanted.insert(dns::SERVER.into());
        }
        if !self.installed.is_subset(&wanted) {
            self.remove_except(&wanted)?;
        }
        for address in wanted {
            if !self.installed.contains(&address) {
                let route = Route::new(address, prefix(address)).with_if_index(self.index);
                self.manager.add(&route).map_err(|error| {
                    io::Error::new(error.kind(), format!("Cannot route {address}. {error}"))
                })?;
                self.installed.insert(address);
            }
        }
        Ok(())
    }

    fn remove_except(&mut self, wanted: &BTreeSet<IpAddr>) -> io::Result<()> {
        // Darwin deletes unscoped routes by destination. Another VPN may
        // have replaced one of ours since it was installed.
        for route in self.manager.list()? {
            if owned_host(&route, self.index, &self.installed)
                && !wanted.contains(&route.destination())
            {
                self.manager.delete(&route)?;
            }
        }
        self.installed.retain(|address| wanted.contains(address));
        Ok(())
    }
}

impl Drop for HostRoutes {
    fn drop(&mut self) {
        if !self.installed.is_empty()
            && let Err(error) = self.remove_except(&BTreeSet::new())
        {
            eprintln!("Failed to remove utun routes. {error}");
        }
    }
}

pub(super) async fn forward(
    networks: &mut watch::Receiver<Topology>,
    mut incoming: broadcast::Receiver<(usize, Vec<u8>)>,
    notify: &mut impl FnMut(bool),
) -> io::Result<()> {
    let Some(local) = networks.borrow().plan.primary else {
        return Ok(());
    };
    let device = DeviceBuilder::new()
        .associate_route(false)
        .ipv4(local.ipv4, 32, Some(local.ipv4))
        .ipv6(local.ipv6, 128)
        .mtu(PacketIo::MTU as u16)
        .build_async()?;
    // Tear down resolvers and routes before closing the utun descriptor.
    let mut routes = HostRoutes {
        manager: RouteManager::new()?,
        index: device.if_index()?,
        installed: BTreeSet::new(),
    };
    let mut resolvers = Resolvers::default();
    let mut buffer = [0; PacketIo::MTU + 1];
    loop {
        let (snapshot, plan) = {
            let state = networks.borrow_and_update();
            (state.networks.clone(), state.plan.clone())
        };
        if plan.primary != Some(local) || plan.routes.forward.is_empty() {
            return Ok(());
        }
        routes.apply(&plan)?;
        resolvers.apply(&plan.domains)?;
        notify(true);
        loop {
            let packet = tokio::select! {
                _ = networks.changed() => break,
                size = device.recv(&mut buffer) => {
                    let size = size?;
                    if size == 0 { return Err(io::ErrorKind::UnexpectedEof.into()); }
                    if size > PacketIo::MTU { continue; }
                    let Some(reply) = plan.outbound(&snapshot, buffer[..size].to_vec()) else { continue };
                    reply
                }
                received = incoming.recv() => {
                    let (id, mut packet) = match received {
                        Ok(data) => data,
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => return Ok(()),
                    };
                    if plan.inbound(&snapshot, id, &mut packet).is_none() { continue; }
                    packet
                }
            };
            tokio::time::timeout(Duration::from_secs(10), device.send(&packet)).await??;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_preserves_replaced_scoped_and_overlapping_routes() {
        let address = IpAddr::from([100, 64, 0, 0]);
        let installed = BTreeSet::from([address]);
        let owned = |route: &Route| owned_host(route, 42, &installed);
        let host = Route::new(address, 32).with_if_index(42);
        assert!(owned(&host));
        assert!(!owned(&host.clone().with_if_index(43)));
        assert!(!owned(&host.with_if_scope(true)));
        assert!(!owned(&Route::new(address, 10).with_if_index(42)));
        assert!(!owned(
            &Route::new(dns::SERVER.into(), 32).with_if_index(42)
        ));
    }
}
