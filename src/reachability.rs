use futures_util::StreamExt;
use std::{collections::BTreeSet, net::IpAddr, time::Duration};
use tokio::{
    net::TcpStream,
    time::{Instant, timeout, timeout_at},
};
use ts_netmon::{Event, Family, InterfaceId, Netmon, PlatformMon};

// One check per Mac, independent of the number of tailnets. Route events catch
// Wi-Fi changes; the timer catches upstream outages with an intact local route.
pub async fn watch(notify: impl FnMut(bool)) {
    let endpoint = tailscale::Config::default().control_server_url;
    let host = endpoint.host_str().unwrap();
    let port = endpoint.port_or_known_default().unwrap();
    monitor(host, port, notify).await;
}

// Netmon reports an initial snapshot, then deltas. Only compare the paths
// actually in use, after both families and their routes have settled.
#[derive(Default)]
struct Network {
    defaults: [Option<InterfaceId>; 2],
    gateways: BTreeSet<(InterfaceId, IpAddr)>,
    addresses: BTreeSet<(InterfaceId, IpAddr)>,
}

impl Network {
    fn update(&mut self, event: Event) -> bool {
        let added = matches!(event, Event::AddrUpsert(..) | Event::RouteUpsert(..));
        match event {
            Event::DefaultRouteInterface(id, family) => {
                let current = &mut self.defaults[usize::from(family == Family::Ipv6)];
                std::mem::replace(current, id.clone()) != id
            }
            Event::RouteUpsert(id, route) | Event::RouteRemoved(id, route)
                if route.is_default_route() =>
            {
                let mut changed = false;
                for gateway in route.gateway {
                    let key = (id.clone(), gateway);
                    changed |= if added {
                        self.gateways.insert(key)
                    } else {
                        self.gateways.remove(&key)
                    };
                }
                changed && self.defaults.contains(&Some(id))
            }
            // Avoid reconnecting on routine IPv6 privacy address rotation.
            Event::AddrUpsert(id, addr) | Event::AddrRemoved(id, addr) if addr.addr().is_ipv4() => {
                let key = (id.clone(), addr.addr());
                let changed = if added {
                    self.addresses.insert(key)
                } else {
                    self.addresses.remove(&key)
                };
                changed && self.defaults[0].as_ref() == Some(&id)
            }
            Event::InterfaceRemoved(id) => {
                self.addresses.retain(|(i, _)| i != &id);
                false
            }
            _ => false,
        }
    }

    fn paths(&self) -> [Option<(InterfaceId, Vec<IpAddr>)>; 2] {
        std::array::from_fn(|family| {
            let id = self.defaults[family].as_ref()?;
            let ips = self
                .gateways
                .iter()
                .chain(&self.addresses)
                .filter(|(i, ip)| i == id && usize::from(ip.is_ipv6()) == family)
                .map(|(_, ip)| *ip)
                .collect();
            Some((id.clone(), ips))
        })
    }
}

#[cfg(target_os = "macos")]
fn sleep_time() -> Duration {
    fn read(clock: libc::clockid_t) -> Duration {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: both clock IDs are supported and t points to writable storage.
        unsafe { libc::clock_gettime(clock, &mut t) };
        Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    }
    // Only the first clock advances during sleep. Neither follows wall-clock corrections.
    read(libc::CLOCK_MONOTONIC_RAW).saturating_sub(read(libc::CLOCK_UPTIME_RAW))
}

async fn monitor(host: &str, port: u16, mut notify: impl FnMut(bool)) {
    let events = (&PlatformMon as &dyn Netmon)
        .with_default_route_events()
        .ok();
    let mut routes = Box::pin(
        futures_util::stream::iter(events)
            .flatten()
            .chain(futures_util::stream::pending()),
    );
    let mut network = Network::default();
    let mut previous = None;
    let mut online = true;
    let mut probe = Instant::now() + Duration::from_secs(1);
    let mut woke = false;
    #[cfg(target_os = "macos")]
    let mut slept = sleep_time();
    loop {
        // Check for wake even if the network is unchanged, without opening
        // a new TCP connection on every tick.
        let deadline = probe.min(Instant::now() + Duration::from_secs(5));
        if let Ok(Some(Ok(event))) = timeout_at(deadline, routes.next()).await
            && network.update(event)
        {
            probe = Instant::now() + Duration::from_secs(1);
        }
        #[cfg(target_os = "macos")]
        {
            let now = sleep_time();
            if now.saturating_sub(slept) > Duration::from_secs(1) {
                woke = true;
                probe = Instant::now() + Duration::from_secs(1);
            }
            slept = now;
        }
        if Instant::now() < probe {
            continue;
        }
        let reachable = matches!(
            timeout(Duration::from_secs(5), TcpStream::connect((host, port))).await,
            Ok(Ok(_))
        );
        let paths = network.paths();
        let moved = previous.as_ref().is_some_and(|old| old != &paths);
        previous = Some(paths);
        if online != reachable || (reachable && (moved || woke)) {
            notify(reachable);
        }
        online = reachable;
        woke = false;
        probe = Instant::now() + Duration::from_secs(if reachable { 30 } else { 5 });
    }
}

#[test]
fn distinguishes_handoffs_from_route_churn() {
    use ts_netmon::MonType;
    let wifi = InterfaceId::new(MonType::PF_ROUTE, 1);
    let tunnel = InterfaceId::new(MonType::PF_ROUTE, 2);
    let mut network = Network::default();
    let route = Event::DefaultRouteInterface(Some(wifi.clone()), Family::Ipv4);
    let address = "192.168.1.10/24".parse().unwrap();
    network.update(route.clone());
    network.update(Event::AddrUpsert(wifi.clone(), address));
    let initial = network.paths();
    assert!(!network.update(Event::AddrUpsert(tunnel, "100.64.0.1/32".parse().unwrap())));
    assert!(!network.update(route.clone()));
    network.update(Event::DefaultRouteInterface(None, Family::Ipv4));
    network.update(route);
    assert_eq!(network.paths(), initial);
    network.update(Event::AddrRemoved(wifi.clone(), address));
    network.update(Event::AddrUpsert(wifi, "10.0.0.10/24".parse().unwrap()));
    assert_ne!(network.paths(), initial);
}

#[tokio::test]
async fn reports_loss_then_recovery() {
    use tokio::{net::TcpListener, sync::mpsc};
    let address = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(monitor("127.0.0.1", address.port(), move |online| {
        let _ = tx.send(online);
    }));
    assert_eq!(
        timeout(Duration::from_secs(8), rx.recv()).await.unwrap(),
        Some(false)
    );
    let _listener = TcpListener::bind(address).await.unwrap();
    assert_eq!(
        timeout(Duration::from_secs(8), rx.recv()).await.unwrap(),
        Some(true)
    );
    task.abort();
}
