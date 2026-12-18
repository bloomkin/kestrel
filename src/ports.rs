use crate::{Kestrel, Profile, forward};
use std::{net::SocketAddr, time::Duration};
use tailscale::Device;
use tokio_util::task::AbortOnDropHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    Outgoing { local: u16, remote: SocketAddr },
    Incoming { port: u16, local: u16 },
}

pub enum Event {
    Listening,
    Opened { peer: SocketAddr, latency: Duration },
    Closed,
    Failed(String),
    Stopped(String),
}

pub struct Entry {
    pub id: usize,
    pub rule: Rule,
    pub listening: bool,
    pub active: usize,
    pub last: Option<(SocketAddr, Duration)>,
    pub error: Option<String>,
    task: Option<AbortOnDropHandle<()>>,
}

impl Entry {
    fn new(id: usize, rule: Rule) -> Self {
        Self {
            id,
            rule,
            listening: false,
            active: 0,
            last: None,
            error: None,
            task: None,
        }
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Listening => self.listening = true,
            Event::Opened { peer, latency } => {
                self.active += 1;
                self.last = Some((peer, latency));
                self.error = None;
            }
            Event::Closed => self.active = self.active.saturating_sub(1),
            Event::Failed(reason) => self.error = Some(reason),
            Event::Stopped(reason) => {
                self.task = None;
                self.listening = false;
                self.active = 0;
                self.error = Some(reason);
            }
        }
    }
}

// Owned by an authenticated session. Dropping it cancels listeners and probes.
#[derive(Default)]
pub struct Ports {
    pub device: Option<Device>,
    pub entries: Vec<Entry>,
    pub probe: Option<String>,
    pending: Option<AbortOnDropHandle<()>>,
    serial: usize,
}

impl Ports {
    fn diagnostic(&mut self, text: String) {
        self.pending = None;
        self.serial += 1;
        self.probe = Some(text);
    }
}

fn conflict(candidate: Rule, existing: Rule, same_tailnet: bool) -> Option<&'static str> {
    use Rule::*;
    match (candidate, existing) {
        (Outgoing { local: a, .. }, Outgoing { local: b, .. }) if a == b => {
            Some("That local port is already in use by Kestrel.")
        }
        (Incoming { port: a, .. }, Incoming { port: b, .. }) if same_tailnet && a == b => {
            Some("That port is already shared on this tailnet.")
        }
        (Incoming { local: a, .. }, Outgoing { local: b, .. })
        | (Outgoing { local: a, .. }, Incoming { local: b, .. })
            if a == b =>
        {
            Some("Choose another local port. Kestrel can’t share its own forwards.")
        }
        _ => None,
    }
}

impl Kestrel {
    fn session(&mut self, id: usize) -> Option<&mut Ports> {
        self.profiles
            .iter_mut()
            .find(|p| p.id == id && p.ports.device.is_some())
            .map(|p| &mut p.ports)
    }

    pub fn start_forward(&mut self, index: usize, rule: Rule) {
        let Some(handle) = self.handle.clone().filter(|_| !self.offline) else {
            return;
        };
        let Some(device) = self.profiles[index].ports.device.clone() else {
            return;
        };
        let session = self.profiles[index].id;
        let conflict = self.profiles.iter().find_map(|p| {
            p.ports
                .entries
                .iter()
                .filter(|e| e.task.is_some())
                .find_map(|e| conflict(rule, e.rule, p.id == session))
        });
        let ports = &mut self.profiles[index].ports;
        if let Some(reason) = conflict {
            ports.diagnostic(reason.into());
            return;
        }
        ports.pending = None;
        ports.probe = None;
        ports.serial += 1;
        let id = ports.serial;
        let mut entry = Entry::new(id, rule);
        entry.task = Some(AbortOnDropHandle::new(tokio::spawn(async move {
            let report = move |event| {
                handle.update(move |app, _| {
                    if let Some(entry) = app.session(session).and_then(|p| {
                        p.entries
                            .iter_mut()
                            .find(|e| e.id == id && e.task.is_some())
                    }) {
                        entry.apply(event);
                    }
                })
            };
            if let Err(message) = forward::serve(device, rule, report.clone()).await {
                report(Event::Stopped(message));
            }
        })));
        ports.entries.insert(0, entry);
    }

    pub fn stop_forward(&mut self, index: usize, id: usize) {
        self.profiles[index].ports.entries.retain(|e| e.id != id);
    }

    pub fn probe(&mut self, index: usize, remote: SocketAddr) {
        let Some(handle) = self.handle.clone().filter(|_| !self.offline) else {
            return;
        };
        let Profile { id, ports, .. } = &mut self.profiles[index];
        let session = *id;
        let Some(device) = ports.device.clone() else {
            return;
        };
        ports.diagnostic(format!("Testing {remote}…"));
        let serial = ports.serial;
        ports.pending = Some(AbortOnDropHandle::new(tokio::spawn(async move {
            let result = match forward::probe(&device, remote).await {
                Ok(d) => format!("{remote} connected in {:.1} ms", d.as_secs_f64() * 1000.),
                Err(message) => format!("{remote} · {message}"),
            };
            handle.update(move |app, _| {
                if let Some(ports) = app.session(session)
                    && ports.serial == serial
                {
                    ports.diagnostic(result);
                }
            });
        })));
    }
}

pub fn scene(s: &mut Kestrel) {
    crate::ports_ui::scene(s);
    let mut entry = Entry::new(
        1,
        Rule::Outgoing {
            local: 2222,
            remote: "100.64.1.10:22".parse().unwrap(),
        },
    );
    entry.apply(Event::Listening);
    entry.apply(Event::Opened {
        peer: "100.64.1.10:22".parse().unwrap(),
        latency: Duration::from_millis(12),
    });
    let mut share = Entry::new(
        2,
        Rule::Incoming {
            port: 8080,
            local: 3000,
        },
    );
    share.apply(Event::Listening);
    s.profiles[0].ports.entries = vec![entry, share];
}

#[test]
fn keep_tailnets_isolated_even_when_rules_are_added_in_reverse_order() {
    let out = Rule::Outgoing {
        local: 2222,
        remote: "100.64.0.2:22".parse().unwrap(),
    };
    let share = Rule::Incoming {
        port: 443,
        local: 2222,
    };
    assert!(conflict(out, share, false).is_some());
    assert!(conflict(share, out, false).is_some());
    assert!(conflict(share, share, false).is_none());
    assert!(conflict(share, share, true).is_some());
}
