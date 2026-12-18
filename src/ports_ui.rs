use crate::{
    Kestrel, Status,
    ports::Rule,
    ui::{button, label},
};
use rune::{Color, El, ScrollSpec, TextEdit, TextStyle, col, row, spacer, text_input};
use std::net::SocketAddr;

pub struct Screen {
    pub index: usize,
    incoming: bool,
    peer: TextEdit,
    target: TextEdit,
    listen: TextEdit,
    tailnet: TextEdit,
    service: TextEdit,
    error: Option<&'static str>,
}

impl Screen {
    pub fn new(index: usize) -> Self {
        Self {
            index,
            incoming: false,
            peer: TextEdit::new(""),
            target: TextEdit::new(""),
            listen: TextEdit::new(""),
            tailnet: TextEdit::new(""),
            service: TextEdit::new(""),
            error: None,
        }
    }

    fn remote(&self) -> Result<SocketAddr, &'static str> {
        let ip = self
            .peer
            .text
            .trim()
            .parse()
            .map_err(|_| "Enter a peer’s IPv4 or IPv6 address.")?;
        Ok(SocketAddr::new(ip, port(&self.target)?))
    }

    fn rule(&self) -> Result<Rule, &'static str> {
        if self.incoming {
            Ok(Rule::Incoming {
                port: port(&self.tailnet)?,
                local: port(&self.service)?,
            })
        } else {
            Ok(Rule::Outgoing {
                remote: self.remote()?,
                local: port(&self.listen)?,
            })
        }
    }
}

fn port(edit: &TextEdit) -> Result<u16, &'static str> {
    edit.text
        .trim()
        .parse()
        .ok()
        .filter(|&p| p != 0)
        .ok_or("Enter port numbers from 1 to 65535.")
}

fn form(screen: &Screen, fg: Color, dark: bool) -> El {
    let muted = fg.alpha(0.7);
    let direction = |title, incoming| {
        button(title, fg, screen.incoming == incoming, move |s, _| {
            if let Some(view) = &mut s.ports_view {
                view.incoming = incoming;
                view.error = None;
            }
        })
    };
    let field =
        |key: &'static str, hint, get: fn(&mut Screen) -> &mut TextEdit, edit: &TextEdit| {
            col()
                .w(0.)
                .grow(1.)
                .min_w(0.)
                .gap(5.)
                .child(label(key, 13., 600., fg))
                .child(
                    text_input(edit, TextStyle::new(14., 400.))
                        .key(key)
                        .label(key)
                        .single_line()
                        .color(fg)
                        .placeholder(hint, muted)
                        .w_full()
                        .padding(9.)
                        .fill(fg.alpha(0.08))
                        .radius(8.)
                        .on_edit_opt(move |s: &mut Kestrel| s.ports_view.as_mut().map(get)),
                )
        };
    let mut panel = col()
        .w_full()
        .padding(16.)
        .gap(12.)
        .radius(14.)
        .fill(Color::srgb(if dark { 0x2d2736 } else { 0xffffff }))
        .child(
            row()
                .gap(6.)
                .child(direction("Outgoing", false))
                .child(direction("Incoming", true)),
        );
    let fields = row().w_full().gap(12.);
    let mut actions = row().w_full().center_y().gap(10.);
    if screen.incoming {
        let warning = label(
            "Sharing lets permitted tailnet peers reach this Mac’s service, even if it only listens on localhost.",
            13.,
            600.,
            Color::srgb(if dark { 0xffc674 } else { 0x914500 }),
        );
        panel = panel.child(warning.wrap_anywhere()).child(
            fields
                .child(field(
                    "Tailnet port",
                    "8080",
                    |v| &mut v.tailnet,
                    &screen.tailnet,
                ))
                .child(field(
                    "Local service port",
                    "3000",
                    |v| &mut v.service,
                    &screen.service,
                )),
        );
        actions = actions
            .child(label("Forward to 127.0.0.1 on this Mac", 13., 400., muted))
            .child(spacer());
    } else {
        panel = panel.child(
            fields
                .child(field(
                    "Peer IP",
                    "100.64.0.2",
                    |v| &mut v.peer,
                    &screen.peer,
                ))
                .child(field(
                    "Target port",
                    "443",
                    |v| &mut v.target,
                    &screen.target,
                ))
                .child(field(
                    "Local port",
                    "8443",
                    |v| &mut v.listen,
                    &screen.listen,
                )),
        );
        actions = actions
            .child(label("Listen on 127.0.0.1 on this Mac", 13., 400., muted))
            .child(spacer())
            .child(button("Test", fg, false, |s, _| {
                let Some(v) = &mut s.ports_view else { return };
                let i = v.index;
                v.error = None;
                match v.remote() {
                    Ok(remote) => s.probe(i, remote),
                    Err(message) => v.error = Some(message),
                }
            }));
    }
    panel.child(actions.child(button(
        if screen.incoming {
            "Share"
        } else {
            "Start listener"
        },
        fg,
        true,
        |s, _| {
            let Some(v) = &mut s.ports_view else { return };
            let i = v.index;
            v.error = None;
            match v.rule() {
                Ok(rule) => s.start_forward(i, rule),
                Err(message) => v.error = Some(message),
            }
        },
    )))
}

pub fn view(app: &Kestrel, fg: Color, dark: bool) -> El {
    let screen = app.ports_view.as_ref().unwrap();
    let i = screen.index;
    let p = &app.profiles[i];
    let muted = fg.alpha(0.7);
    let error = Color::srgb(if dark { 0xff929e } else { 0xb42b45 });
    let name = p
        .alias
        .as_ref()
        .or(p.name.as_ref())
        .cloned()
        .unwrap_or_default();
    let root = col().w_full().grow(1.).min_h(0.).gap(16.).child(
        row()
            .w_full()
            .center_y()
            .gap(12.)
            .child(button("Back", fg, false, |s, _| s.ports_view = None))
            .child(label("TCP Ports", 23., 700., fg))
            .child(
                label(name, 14., 500., muted)
                    .min_w(0.)
                    .max_lines(1)
                    .truncate_fade(),
            ),
    );
    let ip = match &p.status {
        _ if app.offline => {
            return root.child(label("Offline · Waiting for network…", 14., 500., muted));
        }
        Status::Connected { ip, .. } => ip,
        Status::Connecting => return root.child(label("Reconnecting…", 14., 500., muted)),
        _ => return root.child(label("Return to Tailnets to reconnect.", 14., 500., muted)),
    };
    let mut body = col().w_full().gap(12.).child(form(screen, fg, dark));
    if let Some(message) = screen.error {
        body = body.child(label(message, 13., 500., error));
    } else if let Some(message) = &p.ports.probe {
        body = body.child(label(message, 13., 500., fg).wrap_anywhere());
    }
    body = body.child(
        row()
            .w_full()
            .center_y()
            .gap(10.)
            .child(label("Forwards", 16., 650., fg))
            .child(label("This session only", 13., 500., muted)),
    );
    if p.ports.entries.is_empty() {
        body = body.child(label(
            "No ports forwarded on this tailnet.",
            13.,
            400.,
            muted,
        ));
    }
    for entry in &p.ports.entries {
        let id = entry.id;
        let route = match entry.rule {
            Rule::Outgoing { local, remote } => format!("127.0.0.1:{local}  →  {remote}"),
            Rule::Incoming { port, local } => format!("{ip}:{port}  →  127.0.0.1:{local}"),
        };
        let mut status = if entry.listening {
            format!("Listening  ·  {} active", entry.active)
        } else if entry.error.is_some() {
            "Stopped".into()
        } else {
            "Starting…".into()
        };
        if let Some((addr, latency)) = entry.last {
            let ms = latency.as_secs_f64() * 1000.;
            match entry.rule {
                Rule::Outgoing { .. } => {
                    status.push_str(&format!("  ·  Last TCP connect {ms:.1} ms"))
                }
                Rule::Incoming { .. } => status.push_str(&format!(
                    "  ·  Last peer {addr}  ·  Local connect {ms:.1} ms"
                )),
            }
        }
        let mut details = col()
            .grow(1.)
            .min_w(0.)
            .gap(5.)
            .child(label(route, 14., 600., fg).wrap_anywhere())
            .child(label(status, 13., 400., muted).wrap_anywhere());
        if let Some(message) = &entry.error {
            details = details.child(label(message, 13., 500., error).wrap_anywhere());
        }
        body = body.child(
            row()
                .key(format!("forward-{id}"))
                .w_full()
                .center_y()
                .padding(14.)
                .gap(10.)
                .radius(12.)
                .fill(Color::srgb(if dark { 0x2d2736 } else { 0xffffff }))
                .child(details)
                .child(button(
                    if !entry.listening && entry.error.is_some() {
                        "Dismiss"
                    } else {
                        "Stop"
                    },
                    fg,
                    false,
                    move |s, _| s.stop_forward(i, id),
                )),
        );
    }
    root.child(
        col()
            .key("ports")
            .w_full()
            .grow(1.)
            .min_h(0.)
            .scroll(ScrollSpec::default())
            .child(body),
    )
}

pub fn scene(s: &mut Kestrel) {
    crate::ui::scene(s);
    s.ports_view = Some(Screen {
        peer: TextEdit::new("100.64.0.2"),
        target: TextEdit::new("443"),
        listen: TextEdit::new("8443"),
        ..Screen::new(0)
    });
}
