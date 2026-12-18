mod network;
mod profiles;
mod ui;
mod updater;

use network::Status;
use profiles::{Profile, Store};
use rune::{App, AppHandle, AppSpec, Chrome, Image, ImageCache, Tx};
use tokio::{runtime::Runtime, sync::oneshot};

#[derive(Default)]
struct Kestrel {
    mascot: Option<Image>,
    handle: Option<AppHandle<Self>>,
    store: Option<Store>,
    profiles: Vec<Profile>,
    next_id: usize,
    error: Option<String>,
    removing: Option<usize>,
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
        scenes: &[("tailnets", ui::scene)],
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

    fn add(&mut self) {
        self.profiles.push(Profile::default());
        self.connect(self.profiles.len() - 1, true);
    }

    fn connect(&mut self, index: usize, mut interactive: bool) {
        let Some(handle) = self.handle.clone() else {
            return;
        };
        // A fresh ID per attempt discards queued updates after cancel or retry.
        self.next_id += 1;
        let id = self.next_id;
        let profile = &mut self.profiles[index];
        let (stop, rx) = oneshot::channel();
        profile.stop = Some(stop);
        profile.id = id;
        profile.status = Status::Connecting;
        profile.enabled = true;
        tokio::spawn(network::run(profile.keys.clone(), rx, move |status| {
            let open = interactive && matches!(status, Status::SignIn(_));
            interactive = false;
            handle.update(move |app, tx| app.receive(id, status, open, tx));
        }));
    }

    fn receive(&mut self, id: usize, status: Status, open: bool, tx: &mut Tx) {
        let Some(p) = self
            .profiles
            .iter_mut()
            .find(|p| p.id == id && p.stop.is_some())
        else {
            return;
        };
        if let Status::Connected { name, .. } = &status {
            p.name = Some(name.clone());
        }
        if let Status::SignIn(url) = &status
            && open
        {
            self.error = browser(tx, url);
        }
        if matches!(status, Status::Failed(_)) {
            p.stop = None;
        }
        let connected = matches!(status, Status::Connected { .. });
        p.status = status;
        if connected {
            self.save();
        }
    }

    fn disconnect(&mut self, index: usize) {
        let p = &mut self.profiles[index];
        if p.name.is_none() {
            self.profiles.remove(index);
        } else {
            p.stop = None;
            p.enabled = false;
            p.status = Status::Disconnected;
            self.save();
        }
    }
}

fn browser(tx: &mut Tx, url: &str) -> Option<String> {
    tx.open_url_redacted(url)
        .err()
        .map(|_| "Couldn’t open your browser. Try signing in again.".into())
}
