mod cli;
mod menu;
mod network;
mod peers;
mod profiles;
mod reachability;
mod routing;
mod updater;

use menu::Action;
use network::Status;
use profiles::{Profile, Store};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, watch},
};

// Serialize menu actions, network events and read-only CLI queries on one task.
type Update = Box<dyn FnOnce(&mut Kestrel) + Send>;

#[derive(Clone)]
struct Handle(mpsc::UnboundedSender<Update>);

impl Handle {
    fn update(&self, f: impl FnOnce(&mut Kestrel) + Send + 'static) -> bool {
        self.0.send(Box::new(f)).is_ok()
    }

    fn change(&self, f: impl FnOnce(&mut Kestrel) + Send + 'static) {
        self.update(move |app| {
            f(app);
            menu::update(app);
        });
    }
}

struct Kestrel {
    handle: Handle,
    store: Option<Store>,
    profiles: Vec<Profile>,
    next_id: usize,
    error: Option<String>,
    offline: bool,
    routed: bool,
    router: routing::Router,
    tunnel: Option<tokio::task::JoinHandle<()>>,
    tunnel_status: Option<String>,
    monitor: Option<tokio::task::JoinHandle<()>>,
}

fn main() {
    cli::run_if_requested();
    let runtime = Runtime::new().expect("start network runtime");
    let (tx, mut rx) = mpsc::unbounded_channel::<Update>();
    let handle = Handle(tx);
    let worker = handle.clone();
    runtime.spawn(async move {
        let mut app = Kestrel::new(worker);
        while let Some(update) = rx.recv().await {
            update(&mut app);
        }
    });
    menu::run(move |action| handle.change(move |app| app.action(action)));
}

impl Kestrel {
    fn new(handle: Handle) -> Self {
        Self {
            handle,
            store: None,
            profiles: Vec::new(),
            next_id: 0,
            error: None,
            offline: false,
            routed: false,
            router: routing::Router::default(),
            tunnel: None,
            tunnel_status: None,
            monitor: None,
        }
    }

    fn action(&mut self, action: Action) {
        match action {
            Action::Ready => self.start(),
            Action::RetryRouting => self.start_routing(),
            Action::Add { device, alias } if self.store.is_some() => {
                self.profiles.push(Profile {
                    device: Some(device),
                    alias,
                    ..Default::default()
                });
                self.connect(self.profiles.len() - 1, true);
            }
            Action::Add { .. } => {}
            Action::Rename { id, .. }
            | Action::Disconnect(id)
            | Action::Reconnect(id)
            | Action::Forget(id)
            | Action::SignIn(id)
            | Action::Cancel(id) => {
                let Some(i) = self.profiles.iter().position(|p| p.id == id) else {
                    return;
                };
                let profile = &mut self.profiles[i];
                match action {
                    Action::Rename { alias, .. } => {
                        profile.alias = alias;
                        self.save();
                    }
                    Action::Disconnect(_) => self.disconnect(i),
                    Action::Cancel(_) if !matches!(profile.status, Status::Connected { .. }) => {
                        self.disconnect(i)
                    }
                    Action::Reconnect(_) if profile.refresh.is_none() => {
                        self.connect(i, true);
                        self.save();
                    }
                    Action::Forget(_) if !profile.enabled => {
                        self.profiles.remove(i);
                        self.save();
                    }
                    Action::SignIn(_) => {
                        if let Status::SignIn(url) = &profile.status {
                            self.error = browser(url);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn start(&mut self) {
        let Some(home) = std::env::home_dir() else {
            self.error = Some("Couldn’t locate your home folder.".into());
            return;
        };
        match Store::open(&home.join("Library/Application Support/Kestrel")) {
            Ok((store, profiles)) => {
                self.store = Some(store);
                self.profiles = profiles;
                if let Err(e) = cli::serve(self.handle.clone()) {
                    self.error = Some(format!("Couldn’t start the local CLI. {e}"));
                }
                for i in 0..self.profiles.len() {
                    if self.profiles[i].enabled {
                        self.connect(i, false);
                    } else {
                        self.next_id += 1;
                        self.profiles[i].id = self.next_id;
                    }
                }
            }
            Err(e) => self.error = Some(format!("Couldn’t open saved tailnets. {e}")),
        }
    }

    fn save(&mut self) {
        if let Some(store) = &self.store {
            self.error = store
                .save(&self.profiles)
                .err()
                .map(|e| format!("Couldn’t save tailnets. {e}"));
        }
    }

    fn connect(&mut self, index: usize, mut interactive: bool) {
        let handle = self.handle.clone();
        self.start_routing();
        if self.monitor.is_none() {
            let ui = handle.clone();
            self.monitor = Some(tokio::spawn(reachability::watch(move |reachable| {
                ui.change(move |app| app.network_changed(reachable));
            })));
        }
        // A fresh ID per attempt discards queued updates after cancel or retry.
        self.next_id += 1;
        let id = self.next_id;
        let profile = &mut self.profiles[index];
        profile.peers = Default::default();
        let (refresh, rx) = watch::channel(());
        profile.refresh = Some(refresh);
        profile.id = id;
        profile.status = Status::Connecting;
        profile.enabled = true;
        let peer_ui = handle.clone();
        let session = self.router.session(id, move |peers| {
            peer_ui.change(move |app| {
                if let Some(profile) = app
                    .profiles
                    .iter_mut()
                    .find(|p| p.id == id && p.refresh.is_some())
                {
                    profile.peers = peers;
                }
            });
        });
        tokio::spawn(network::run(
            profile.keys.clone(),
            profile.device.clone(),
            session,
            rx,
            move |status| {
                let open = interactive && matches!(status, Status::SignIn(_));
                if !matches!(status, Status::Connecting) {
                    interactive = false;
                }
                handle.change(move |app| app.receive(id, status, open));
            },
        ));
    }

    fn receive(&mut self, id: usize, status: Status, open: bool) {
        let Some(index) = self
            .profiles
            .iter()
            .position(|p| p.id == id && p.refresh.is_some())
        else {
            return;
        };
        if matches!(status, Status::Failed(_) | Status::Connecting) {
            self.profiles[index].peers = Default::default();
        }
        if matches!(status, Status::Failed(_)) {
            self.profiles[index].refresh = None;
        }
        let p = &mut self.profiles[index];
        if let Status::Connected { name, .. } = &status {
            p.name = Some(name.clone());
        }
        if let Status::SignIn(url) = &status
            && open
        {
            self.error = browser(url);
        }
        let connected = matches!(status, Status::Connected { .. });
        p.status = status;
        if connected {
            self.save();
        }
    }

    fn network_changed(&mut self, reachable: bool) {
        if self.monitor.is_none() {
            return;
        }
        self.offline = !reachable;
        if reachable {
            // Let each worker finish shutting down before reusing its keys.
            // Never interrupt a browser login or retry rejected credentials.
            for profile in &self.profiles {
                if profile.enabled
                    && profile.name.is_some()
                    && matches!(
                        profile.status,
                        Status::Connected { .. } | Status::Connecting
                    )
                    && let Some(refresh) = &profile.refresh
                {
                    refresh.send_replace(());
                }
            }
        }
    }

    fn start_routing(&mut self) {
        if !cfg!(feature = "system-tunnel") || self.tunnel.is_some() {
            return;
        }
        let handle = self.handle.clone();
        self.tunnel_status = None;
        let router = self.router.clone();
        self.tunnel = Some(tokio::spawn(async move {
            let result = router
                .run(|ready| {
                    handle.change(move |app| app.routed = ready);
                })
                .await;
            handle.change(move |app| {
                app.routed = false;
                app.tunnel = None;
                app.tunnel_status = Some(
                    result
                        .err()
                        .unwrap_or_else(|| "System routing was disconnected in macOS.".into()),
                );
            });
        }));
    }

    fn stop_monitor_if_idle(&mut self) {
        if !self.profiles.iter().any(|p| p.enabled)
            && let Some(task) = self.monitor.take()
        {
            task.abort();
            // The router drops its activation when the last route disappears.
            self.tunnel_status = None;
            self.offline = false;
        }
    }

    fn disconnect(&mut self, index: usize) {
        let p = &mut self.profiles[index];
        p.peers = Default::default();
        if p.name.is_none() {
            self.profiles.remove(index);
        } else {
            p.refresh = None;
            p.enabled = false;
            p.status = Status::Disconnected;
            self.save();
        }
        self.stop_monitor_if_idle();
    }
}

fn browser(url: &str) -> Option<String> {
    (!menu::open_url(url)).then(|| "Couldn’t open your browser. Try signing in again.".into())
}
