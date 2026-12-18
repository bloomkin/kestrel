mod names;
mod network;
mod peers;
mod profiles;
mod reachability;
mod routing;
mod ui;
mod updater;

use network::Status;
use profiles::{Profile, Store};
use rune::{App, AppHandle, AppSpec, Chrome, Image, ImageCache, Tx};
use tokio::{runtime::Runtime, sync::watch};

#[derive(Default)]
struct Kestrel {
    mascot: Option<Image>,
    handle: Option<AppHandle<Self>>,
    store: Option<Store>,
    profiles: Vec<Profile>,
    next_id: usize,
    error: Option<String>,
    removing: Option<usize>,
    names: Option<names::Names>,
    peers_view: Option<ui::peers::View>,
    offline: bool,
    router: routing::Router,
    tunnel: Option<tokio::task::JoinHandle<()>>,
    tunnel_status: Option<String>,
    tunnel_attempt: usize,
    monitor: Option<tokio::task::JoinHandle<()>>,
}

fn main() {
    let runtime = Runtime::new().expect("start network runtime");
    let _guard = runtime.enter();
    let spec = AppSpec {
        min_size: Some((540., 360.)),
        setup: Some(|state: &mut Kestrel, wake| {
            let mascot = ImageCache::new(wake).load(&include_bytes!("../assets/mascot.png")[..]);
            mascot.wait().expect("decode bundled mascot");
            state.mascot = Some(mascot);
        }),
        scenes: &[
            ("tailnets", ui::scene),
            ("peers", ui::peers::scene),
            ("offline", |s| {
                ui::scene(s);
                s.offline = true;
            }),
            ("rename", |s| {
                ui::scene(s);
                s.names = Some(names::Names::rename(0, &s.profiles[0]));
            }),
            ("add", |s| s.names = Some(names::Names::new())),
        ],
        ..AppSpec::new("Kestrel", (720., 480.), Kestrel::default, ui::view)
    };
    let app = App::new(spec).chrome(Chrome {
        full_size_content: false,
        ..Chrome::default()
    });
    let handle = app.handle();
    let app = app.on_ready(move |_| {
        let ready = handle.clone();
        handle.update(move |app, _| app.start(ready));
    });
    updater::configure(app).run();
}

impl Kestrel {
    fn start(&mut self, handle: AppHandle<Self>) {
        if self.handle.is_some() || !self.profiles.is_empty() {
            return;
        }
        self.handle = Some(handle);
        let Some(home) = std::env::home_dir() else {
            self.error = Some("Couldn’t locate your home folder.".into());
            return;
        };
        match Store::open(&home.join("Library/Application Support/Kestrel")) {
            Ok((store, profiles)) => {
                self.store = Some(store);
                self.profiles = profiles;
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
        let Some(handle) = self.handle.clone() else {
            return;
        };
        if self.monitor.is_none() {
            let ui = handle.clone();
            self.monitor = Some(tokio::spawn(reachability::watch(move |reachable| {
                ui.update(move |app, _| app.network_changed(reachable));
            })));
        }
        // A fresh ID per attempt discards queued updates after cancel or retry.
        self.next_id += 1;
        let id = self.next_id;
        self.clear_peers(index);
        let profile = &mut self.profiles[index];
        let (refresh, rx) = watch::channel(());
        profile.refresh = Some(refresh);
        profile.id = id;
        profile.status = Status::Connecting;
        profile.enabled = true;
        let peer_ui = handle.clone();
        let session = self.router.session(id, move |peers| {
            peer_ui.update(move |app, _| {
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
                handle.update(move |app, tx| app.receive(id, status, open, tx));
            },
        ));
    }

    fn receive(&mut self, id: usize, status: Status, open: bool, tx: &mut Tx) {
        let Some(index) = self
            .profiles
            .iter()
            .position(|p| p.id == id && p.refresh.is_some())
        else {
            return;
        };
        if matches!(status, Status::Failed(_) | Status::Connecting) {
            self.clear_peers(index);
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
            self.error = browser(tx, url);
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
        if self.offline {
            self.peers_view = None;
        }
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

    fn toggle_routing(&mut self) {
        self.tunnel_attempt += 1;
        if let Some(task) = self.tunnel.take() {
            task.abort();
            self.tunnel_status = None;
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let attempt = self.tunnel_attempt;
        self.tunnel_status = Some("Starting…".into());
        let router = self.router.clone();
        self.tunnel = Some(tokio::spawn(async move {
            let result = router
                .run(|message| {
                    handle.update(move |app, _| {
                        if app.tunnel_attempt == attempt {
                            app.tunnel_status = Some(message);
                        }
                    });
                })
                .await;
            handle.update(move |app, _| {
                if app.tunnel_attempt == attempt {
                    app.tunnel_status = result.err();
                    app.tunnel = None;
                }
            });
        }));
    }

    fn stop_monitor_if_idle(&mut self) {
        if !self.profiles.iter().any(|p| p.enabled)
            && let Some(task) = self.monitor.take()
        {
            task.abort();
            if self.tunnel.is_some() {
                self.toggle_routing();
            }
            self.offline = false;
        }
    }

    fn clear_peers(&mut self, index: usize) {
        let p = &mut self.profiles[index];
        p.peers = Default::default();
        if self.peers_view.as_ref().is_some_and(|view| view.id == p.id) {
            self.peers_view = None;
        }
    }

    fn disconnect(&mut self, index: usize) {
        self.clear_peers(index);
        let p = &mut self.profiles[index];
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

fn browser(tx: &mut Tx, url: &str) -> Option<String> {
    tx.open_url_redacted(url)
        .err()
        .map(|_| "Couldn’t open your browser. Try signing in again.".into())
}
