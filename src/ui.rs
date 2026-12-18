pub mod peers;

use crate::{Kestrel, Profile, Status, browser};
use rune::{Color, Cx, El, ScrollSpec, TextStyle, Tx, col, el, row, spacer, text};

pub(super) fn label(value: impl Into<String>, size: f32, weight: f32, color: Color) -> El {
    text(value.into())
        .font(TextStyle::new(size, weight))
        .color(color)
}

pub(super) fn button(
    title: &'static str,
    color: Color,
    primary: bool,
    action: impl Fn(&mut Kestrel, &mut Tx) + 'static,
) -> El {
    let bg = if primary {
        Color::srgb(0xb42b65)
    } else {
        color.alpha(0.08)
    };
    el().key(title)
        .h(32.)
        .px(13.)
        .radius(9.)
        .center()
        .focusable(true)
        .fill(bg)
        .hover(if primary {
            Color::srgb(0xcc3779)
        } else {
            color.alpha(0.14)
        })
        .press(color.alpha(0.22))
        .child(label(
            title,
            13.,
            600.,
            if primary {
                Color::srgb(0xffffff)
            } else {
                color
            },
        ))
        .on_press(action)
}

fn card_color(dark: bool) -> Color {
    Color::srgb(if dark { 0x2d2736 } else { 0xffffff })
}

pub fn view(app: &Kestrel, cx: &mut Cx<Kestrel>) -> El {
    let dark = cx.system_dark();
    let fg = Color::srgb(if dark { 0xf6f1fa } else { 0x342339 });
    let muted = fg.alpha(0.7);
    let mut root = col()
        .w_full()
        .h_full()
        .padding(24.)
        .gap(16.)
        .fill(Color::srgb(if dark { 0x1d1924 } else { 0xf7f5fa }));
    if let Some(error) = &app.error {
        root = root.child(label(error, 13., 500., fg).wrap_anywhere());
        if app.store.is_none() {
            return root;
        }
    }
    if let Some(names) = &app.names {
        return root.center().child(names.view(fg));
    }
    if let Some(view) = &app.peers_view
        && let Some(profile) = app.profiles.iter().find(|p| p.id == view.id)
        && matches!(profile.status, Status::Connected { .. })
    {
        return view.render(root, profile, &app.router, fg, cx);
    }
    let add = button("Add Tailnet", fg, true, |app, tx| {
        app.names = Some(crate::names::Names::new());
        tx.focus("Device name", true);
    });
    if app.profiles.is_empty() {
        let mut welcome = col().center().gap(13.);
        if let Some(mascot) = &app.mascot {
            welcome = welcome.child(el().w(136.).pixels(mascot.pixels()));
        }
        return root.center().child(
            welcome
                .child(label("Kestrel", 26., 750., fg))
                .child(label(
                    "Connect this Mac to multiple tailnets at once.",
                    14.,
                    400.,
                    muted,
                ))
                .child(add),
        );
    }
    let count = app
        .profiles
        .iter()
        .filter(|p| matches!(p.status, Status::Connected { .. }))
        .count();
    root = root.child(
        row()
            .w_full()
            .center_y()
            .gap(12.)
            .child(label("Tailnets", 23., 700., fg))
            .child(label(
                if app.offline {
                    "Tailscale unreachable".into()
                } else {
                    format!("{count} connected")
                },
                13.,
                500.,
                muted,
            ))
            .child(spacer())
            .child(add),
    );
    if cfg!(feature = "system-tunnel") {
        let active = app.tunnel.is_some();
        let description = app.tunnel_status.as_deref().unwrap_or(
            "Use peer names and IPs in Mac apps. Allow incoming traffic permitted by each tailnet.",
        );
        root = root.child(
            row()
                .w_full()
                .center_y()
                .gap(12.)
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(3.)
                        .child(label("System routing", 14., 600., fg))
                        .child(label(description, 12., 400., muted).wrap_anywhere()),
                )
                .child(button(
                    if active { "Stop VPN" } else { "Start VPN" },
                    fg,
                    false,
                    |app, _| app.toggle_routing(),
                )),
        );
    }
    let mut list = col().w_full().gap(10.);
    for (i, p) in app.profiles.iter().enumerate() {
        let id = p.id;
        let removing = app.removing == Some(id);
        let (detail, dot) = match &p.status {
            _ if app.offline && p.enabled => ("Offline · Waiting for network…".into(), 0xdc961e),
            Status::Connecting => ("Connecting…".into(), 0xdc961e),
            Status::SignIn(_) => ("Finish signing in in your browser".into(), 0xdc961e),
            Status::Connected { host, ip, .. } => (format!("{host}   ·   {ip}"), 0x28b77c),
            Status::Disconnected => ("Disconnected".into(), 0x99939f),
            Status::Failed(reason) => (reason.to_string(), 0xe45463),
        };
        let name = p
            .alias
            .as_ref()
            .or(p.name.as_ref())
            .cloned()
            .unwrap_or_else(|| format!("New tailnet {id}"));
        let mut card = row()
            .key(format!("network-{id}"))
            .w_full()
            .center_y()
            .gap(10.)
            .padding(16.)
            .radius(14.)
            .fill(card_color(dark))
            .child(el().w(9.).h(9.).radius(5.).fill(Color::srgb(dot)))
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(5.)
                    .child(label(name, 15., 650., fg).max_lines(1).truncate_fade())
                    .child(
                        label(
                            if removing {
                                "Forget this identity on this Mac?".into()
                            } else {
                                detail
                            },
                            13.,
                            400.,
                            muted,
                        )
                        .wrap_anywhere(),
                    ),
            );
        if removing {
            card = card
                .child(button("Cancel", fg, false, |s, _| s.removing = None))
                .child(button("Forget", fg, true, move |s, _| {
                    s.removing = None;
                    s.profiles.remove(i);
                    s.stop_monitor_if_idle();
                    s.save();
                }));
        } else {
            if !app.offline && matches!(p.status, Status::Connected { .. }) {
                card = card.child(button("Peers", fg, false, move |s, tx| {
                    s.peers_view = Some(peers::View::new(id));
                    tx.focus("Search peers", true);
                }));
            }
            if p.name.is_some() {
                card = card.child(button("Rename", fg, false, move |s, tx| {
                    s.names = Some(crate::names::Names::rename(i, &s.profiles[i]));
                    tx.focus("Tailnet name", true);
                }));
            }
            if matches!(p.status, Status::SignIn(_)) {
                card = card.child(button("Sign In", fg, true, move |s, tx| {
                    if let Status::SignIn(url) = &s.profiles[i].status {
                        s.error = browser(tx, url);
                    }
                }));
            }
            if matches!(p.status, Status::Failed(_) | Status::Disconnected) {
                if p.name.is_some() {
                    card = card.child(button("Forget…", fg, false, move |s, _| {
                        s.removing = Some(id)
                    }));
                } else {
                    card = card.child(button("Cancel", fg, false, move |s, _| s.disconnect(i)));
                }
                card = card.child(button(
                    if matches!(p.status, Status::Failed(_)) {
                        "Retry"
                    } else {
                        "Connect"
                    },
                    fg,
                    false,
                    move |s, _| s.connect(i, true),
                ));
            } else {
                card = card.child(button(
                    if p.name.is_some() {
                        "Disconnect"
                    } else {
                        "Cancel"
                    },
                    fg,
                    false,
                    move |s, _| s.disconnect(i),
                ));
            }
        }
        list = list.child(card);
    }
    root.child(scroll_list("tailnets", list))
}

fn scroll_list(key: &'static str, list: El) -> El {
    col()
        .key(key)
        .w_full()
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec::default())
        .child(list)
}

pub fn scene(s: &mut Kestrel) {
    for (id, name, ip) in [
        (1, "home.ts.net", "100.64.12.4"),
        (2, "work.ts.net", "100.87.32.8"),
    ] {
        s.profiles.push(Profile {
            id,
            enabled: true,
            name: Some(name.into()),
            alias: Some(if id == 1 { "Personal" } else { "Work" }.into()),
            status: Status::Connected {
                name: name.into(),
                host: "mac-mini".into(),
                ip: ip.parse().unwrap(),
            },
            ..Default::default()
        });
    }
    s.profiles.push(Profile {
        id: 3,
        enabled: true,
        status: Status::SignIn(String::new()),
        ..Default::default()
    });
}
