use crate::{
    ipc::Socket,
    network::{self, Status},
    peers::{self, Peer},
    profiles::{Profile, Store},
    protocol::{Device, Request, Response, Snapshot, Tailnet},
    reachability,
    routing::Router,
};
use std::{io, sync::Arc};
use tokio::sync::{mpsc, watch};

enum Event {
    Status(usize, Status),
    Peers(usize, Arc<[Peer]>),
    Reachable(bool),
    Routed(bool),
}

struct Daemon {
    profiles: Vec<Profile>,
    store: Store,
    events: mpsc::UnboundedSender<Event>,
    router: Router,
    next_id: usize,
    offline: bool,
    routed: bool,
}

pub async fn run(store: Store, profiles: Vec<Profile>, socket: &Socket) -> io::Result<()> {
    let (events, mut rx) = mpsc::unbounded_channel();
    let (tx, mut requests) = mpsc::channel(32);
    let router = Router::default();
    let mut daemon = Daemon {
        store,
        profiles,
        router: router.clone(),
        events: events.clone(),
        next_id: 0,
        offline: false,
        routed: false,
    };
    for i in 0..daemon.profiles.len() {
        if daemon.profiles[i].enabled {
            daemon.connect(i);
        }
    }
    let routing = router.run(|ready| {
        let _ = events.send(Event::Routed(ready));
    });
    let monitor = reachability::watch(|online| {
        let _ = events.send(Event::Reachable(online));
    });
    let serve = socket.serve(tx);
    tokio::pin!(routing, monitor, serve);
    loop {
        tokio::select! {
            result=&mut serve=>return result,
            result=&mut routing=>return result.map_err(io::Error::other),
            _=&mut monitor=>return Err(io::Error::other("Network monitor terminated")),
            Some(event)=rx.recv()=>daemon.receive(event)?,
            Some((request,reply))=requests.recv()=>{
                let response=daemon.request(request).unwrap_or_else(Response::Error);
                let _=reply.send(response);
            }
        }
    }
}

impl Daemon {
    fn connect(&mut self, index: usize) {
        self.next_id += 1;
        let id = self.next_id;
        let profile = &mut self.profiles[index];
        let (refresh, rx) = watch::channel(());
        profile.refresh = Some(refresh);
        profile.id = id;
        profile.status = Status::Connecting;
        profile.enabled = true;
        let peer_tx = self.events.clone();
        let session = self.router.session(id, move |peers| {
            let _ = peer_tx.send(Event::Peers(id, peers));
        });
        let tx = self.events.clone();
        tokio::spawn(network::run(
            profile.keys.clone(),
            Some(profile.hostname.clone()),
            session,
            rx,
            move |status| {
                let _ = tx.send(Event::Status(id, status));
            },
        ));
    }

    fn receive(&mut self, event: Event) -> io::Result<()> {
        match event {
            Event::Routed(ready) => self.routed = ready,
            Event::Reachable(online) => {
                self.offline = !online;
                if online {
                    for p in &self.profiles {
                        if p.enrolled
                            && matches!(p.status, Status::Connecting | Status::Connected { .. })
                            && let Some(refresh) = &p.refresh
                        {
                            refresh.send_replace(());
                        }
                    }
                }
            }
            Event::Peers(id, peers) => {
                if let Some(p) = self
                    .profiles
                    .iter_mut()
                    .find(|p| p.id == id && p.refresh.is_some())
                {
                    p.peers = peers;
                }
            }
            Event::Status(id, status) => {
                let Some(p) = self
                    .profiles
                    .iter_mut()
                    .find(|p| p.id == id && p.refresh.is_some())
                else {
                    return Ok(());
                };
                if matches!(status, Status::Connecting | Status::Failed(_)) {
                    p.peers = Default::default();
                }
                if matches!(status, Status::Failed(_)) {
                    p.refresh = None;
                }
                p.status = status;
                if matches!(p.status, Status::Connected { .. }) {
                    p.enrolled = true;
                    self.store.save(&self.profiles)?;
                }
            }
        }
        Ok(())
    }

    fn index(&self, name: &str) -> Result<usize, String> {
        self.profiles
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("Unknown tailnet: {name}"))
    }

    fn validate_name(&self, name: &str) -> Result<(), String> {
        if name.trim() != name
            || name.is_empty()
            || name.len() > 128
            || name.starts_with('-')
            || name.chars().any(char::is_control)
        {
            return Err("Invalid tailnet name".into());
        }
        if self.index(name).is_ok() {
            return Err(format!("Tailnet already exists: {name}"));
        }
        Ok(())
    }

    fn request(&mut self, req: Request) -> Result<Response, String> {
        use Request::*;
        match req {
            Status => Ok(Response::Status(Snapshot {
                version: env!("CARGO_PKG_VERSION").into(),
                offline: self.offline,
                routed: self.routed && !self.offline,
                tailnets: self.profiles.iter().map(summary).collect(),
            })),
            Devices { tailnet } => {
                let profiles = if let Some(name) = tailnet {
                    std::slice::from_ref(&self.profiles[self.index(&name)?])
                } else {
                    &self.profiles
                };
                Ok(Response::Devices(self.devices(profiles)))
            }
            Add { name, hostname } => {
                self.validate_name(&name)?;
                if !peers::valid_label(&hostname) {
                    return Err("Use a hostname of 1–63 letters, digits or interior hyphens".into());
                }
                self.profiles.push(Profile {
                    name,
                    hostname,
                    ..Default::default()
                });
                let index = self.profiles.len() - 1;
                self.connect(index);
                Ok(poll(&self.profiles[index]))
            }
            Connect { name } => {
                let i = self.index(&name)?;
                if self.profiles[i].refresh.is_none() {
                    self.set_enabled(i, true)?;
                    self.connect(i);
                }
                Ok(poll(&self.profiles[i]))
            }
            Poll { ref id } | Cancel { ref id } => {
                let id = id.parse::<usize>().map_err(|_| "Invalid connection ID")?;
                let i = self
                    .profiles
                    .iter()
                    .position(|p| p.id == id && id != 0)
                    .ok_or("Connection no longer exists")?;
                let result = poll(&self.profiles[i]);
                if matches!(req, Cancel { .. }) && matches!(result, Response::Pending { .. }) {
                    return self.disconnect(i);
                }
                if !self.profiles[i].enrolled && matches!(result, Response::Error(_)) {
                    self.profiles.remove(i);
                }
                Ok(result)
            }
            Disconnect { name } => self.disconnect(self.index(&name)?),
            Remove { name } => {
                let i = self.index(&name)?;
                let profile = self.profiles.remove(i);
                if let Err(e) = self.store.save(&self.profiles) {
                    self.profiles.insert(i, profile);
                    return Err(e.to_string());
                }
                Ok(Response::Ok)
            }
            Rename { name, new } => {
                let i = self.index(&name)?;
                self.validate_name(&new)?;
                let before = std::mem::replace(&mut self.profiles[i].name, new);
                if let Err(e) = self.store.save(&self.profiles) {
                    self.profiles[i].name = before;
                    return Err(e.to_string());
                }
                Ok(Response::Ok)
            }
        }
    }

    fn set_enabled(&mut self, i: usize, enabled: bool) -> Result<(), String> {
        let before = std::mem::replace(&mut self.profiles[i].enabled, enabled);
        if let Err(e) = self.store.save(&self.profiles) {
            self.profiles[i].enabled = before;
            return Err(e.to_string());
        }
        Ok(())
    }

    fn disconnect(&mut self, i: usize) -> Result<Response, String> {
        if !self.profiles[i].enrolled {
            self.profiles.remove(i);
        } else {
            self.set_enabled(i, false)?;
            let p = &mut self.profiles[i];
            p.refresh = None;
            p.status = Status::Disconnected;
            p.peers = Default::default();
        }
        Ok(Response::Ok)
    }

    fn devices(&self, profiles: &[Profile]) -> Vec<Device> {
        let mut devices = Vec::new();
        for p in profiles {
            let Status::Connected { name, .. } = &p.status else {
                continue;
            };
            for peer in p.peers.iter() {
                let route = self.router.routed_addresses(p.id, peer);
                let [ipv4, ipv6] = route.unwrap_or_else(|| peer.addresses());
                devices.push(Device {
                    id: format!("{name}:{}", peer.stable_id),
                    tailnet: p.name.clone(),
                    name: peer.name.clone(),
                    ipv4,
                    ipv6,
                    fqdn: peer.fqdn.clone(),
                    online: peer.online,
                    os: peer.host.os.clone(),
                    os_version: peer.host.os_version.clone(),
                    distro: peer.host.distro.clone(),
                    device_model: peer.host.device_model.clone(),
                    container: peer.host.container,
                    desktop: peer.host.desktop,
                    routed: self.routed && !self.offline && route.is_some(),
                });
            }
        }
        devices
    }
}

fn poll(profile: &Profile) -> Response {
    match &profile.status {
        Status::Connected { .. } => Response::Ok,
        Status::Disconnected => Response::Error("Disconnected".into()),
        Status::Failed(reason) => Response::Error((*reason).into()),
        state => Response::Pending {
            id: profile.id.to_string(),
            url: if let Status::SignIn(url) = state {
                Some(url.clone())
            } else {
                None
            },
        },
    }
}

fn summary(p: &Profile) -> Tailnet {
    let mut result = Tailnet {
        name: p.name.clone(),
        host: Some(p.hostname.clone()),
        ip: None,
        devices: p.peers.len(),
        error: None,
        status: String::new(),
    };
    result.status = match &p.status {
        Status::Connecting => "connecting",
        Status::Disconnected => "disconnected",
        Status::SignIn(_) => "sign_in",
        Status::Failed(msg) => {
            result.error = Some((*msg).into());
            "failed"
        }
        Status::Connected { ip, host, .. } => {
            result.host = Some(host.clone());
            result.ip = Some(*ip);
            "connected"
        }
    }
    .into();
    result
}

#[test]
fn management_preserves_enrollment_and_rejects_late_session_events() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state");
    let (store, _) = Store::open(&path).unwrap();
    let (refresh, _) = watch::channel(());
    let mut daemon = Daemon {
        store,
        profiles: vec![Profile {
            name: "Work".into(),
            hostname: "studio".into(),
            id: 1,
            refresh: Some(refresh),
            status: Status::SignIn("https://login.tailscale.com/secret".into()),
            enabled: true,
            ..Default::default()
        }],
        events: mpsc::unbounded_channel().0,
        router: Router::default(),
        next_id: 1,
        offline: false,
        routed: false,
    };
    let status = daemon.request(Request::Status).unwrap();
    assert!(!serde_json::to_string(&status).unwrap().contains("secret"));
    daemon
        .receive(Event::Status(
            1,
            Status::Connected {
                name: "example.ts.net".into(),
                host: "studio".into(),
                ip: [100, 64, 1, 1].into(),
            },
        ))
        .unwrap();
    daemon
        .request(Request::Rename {
            name: "Work".into(),
            new: "Office".into(),
        })
        .unwrap();
    daemon
        .request(Request::Disconnect {
            name: "Office".into(),
        })
        .unwrap();
    daemon
        .receive(Event::Status(1, Status::Connecting))
        .unwrap();
    assert!(matches!(daemon.profiles[0].status, Status::Disconnected));
    drop(daemon);
    let (_, restored) = Store::open(&path).unwrap();
    assert_eq!(restored[0].name, "Office");
    assert!(!restored[0].enabled);
}
