use super::{button, card_color, label, scroll_list};
use crate::{Kestrel, Profile, peers::Peer};
use rune::{Color, Cx, El, TextEdit, TextStyle, col, el, row, text_input};

pub struct View {
    pub id: usize,
    search: TextEdit,
    feedback: Option<(&'static str, i64)>,
}

impl View {
    pub(super) fn new(id: usize) -> Self {
        Self {
            id,
            search: TextEdit::new(""),
            feedback: None,
        }
    }

    pub(super) fn render(
        &self,
        root: El,
        profile: &Profile,
        router: &crate::routing::Router,
        fg: Color,
        cx: &Cx<Kestrel>,
    ) -> El {
        let muted = fg.alpha(0.7);
        let query = self.search.text.trim().to_ascii_lowercase();
        let mut list = col().w_full().gap(10.);
        let mut count = 0;
        for peer in profile.peers.iter() {
            let routed = router.addresses(profile.id, peer);
            let [ipv4, ipv6] = routed.map(|ip| ip.to_string());
            if !query.is_empty()
                && !peer.name.to_ascii_lowercase().contains(&query)
                && !peer
                    .fqdn
                    .as_ref()
                    .is_some_and(|s| s.to_ascii_lowercase().contains(&query))
                && !ipv4.contains(&query)
                && !ipv6.contains(&query)
                && !peer.ipv4.to_string().contains(&query)
                && !peer.ipv6.to_string().contains(&query)
            {
                continue;
            }
            count += 1;
            list = list.child(card(
                peer,
                ipv4,
                ipv6,
                routed != peer.addresses(),
                fg,
                card_color(cx.system_dark()),
            ));
        }
        if count == 0 {
            list = list.child(label(
                if profile.peers.is_empty() {
                    "No peers on this tailnet."
                } else {
                    "No peers match your search."
                },
                14.,
                500.,
                muted,
            ));
        }
        let hint = if let Some((message, until)) =
            self.feedback.filter(|(_, until)| *until > cx.unix_ms())
        {
            cx.wake_at_unix(until);
            message
        } else {
            "Click a name or IP to copy"
        };
        let name = profile
            .alias
            .as_ref()
            .or(profile.name.as_ref())
            .cloned()
            .unwrap_or_default();
        root.child(
            row()
                .w_full()
                .center_y()
                .gap(12.)
                .child(button("‹ Tailnets", fg, false, |s, _| {
                    s.peers_view = None
                }))
                .child(
                    label(name, 23., 700., fg)
                        .grow(1.)
                        .min_w(0.)
                        .max_lines(1)
                        .truncate_fade(),
                )
                .child(label(
                    if count == 1 {
                        "1 peer".into()
                    } else {
                        format!("{count} peers")
                    },
                    13.,
                    500.,
                    muted,
                )),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .gap(16.)
                .child(
                    text_input(&self.search, TextStyle::new(14., 400.))
                        .key("Search peers")
                        .label("Search peers")
                        .single_line()
                        .placeholder("Search peers by name or IP", muted)
                        .color(fg)
                        .grow(1.)
                        .min_w(0.)
                        .padding(10.)
                        .fill(fg.alpha(0.08))
                        .radius(8.)
                        .on_edit_opt(|s: &mut Kestrel| {
                            s.peers_view.as_mut().map(|view| &mut view.search)
                        }),
                )
                .child(label(hint, 13., 500., muted).w(164.)),
        )
        .child(scroll_list("peers", list))
    }
}

fn card(peer: &Peer, ipv4: String, ipv6: String, aliased: bool, fg: Color, bg: Color) -> El {
    let muted = fg.alpha(0.7);
    let (state, dot) = match peer.online {
        Some(true) => ("Online", 0x28b77c),
        Some(false) => ("Offline", 0x99939f),
        None => ("Unknown", 0xdc961e),
    };
    let mut names = col()
        .w_full()
        .gap(8.)
        .child(label(&peer.name, 15., 650., fg).wrap_anywhere());
    if let Some(fqdn) = &peer.fqdn {
        names = names.child(label(fqdn, 13., 400., muted).wrap_anywhere());
    }
    if aliased {
        names = names.child(label("Local IP alias", 12., 500., muted));
    }
    let host = peer.fqdn.as_ref().unwrap_or(&peer.name);
    row()
        .key(ipv4.clone())
        .w_full()
        .center_y()
        .gap(12.)
        .padding(12.)
        .radius(14.)
        .fill(bg)
        .child(copy("Hostname", host, fg).grow(1.).min_w(0.).child(names))
        .child(
            col()
                .w(196.)
                .gap(2.)
                .child(
                    copy("IPv4", &ipv4, fg)
                        .w_full()
                        .child(label(ipv4, 14., 550., fg)),
                )
                .child(
                    copy("IPv6", &ipv6, fg)
                        .w_full()
                        .child(label(ipv6, 12., 400., muted).w_full().wrap_anywhere()),
                ),
        )
        .child(
            row()
                .w(80.)
                .center_y()
                .gap(6.)
                .child(el().w(8.).h(8.).radius(4.).fill(Color::srgb(dot)))
                .child(label(state, 13., 500., muted)),
        )
}

fn copy(field: &'static str, value: &str, color: Color) -> El {
    let value = value.to_owned();
    el().key(field)
        .label(format!("Copy {field} {value}"))
        .focusable(true)
        .padding(4.)
        .radius(6.)
        .hover(color.alpha(0.08))
        .press(color.alpha(0.14))
        .on_press(move |_: &mut Kestrel, tx: &mut rune::Tx| {
            tx.copy_then(value.clone(), move |s: &mut Kestrel, result, tx| {
                if let Some(view) = &mut s.peers_view {
                    let message = if result.is_ok() {
                        "Copied"
                    } else {
                        "Copy failed"
                    };
                    view.feedback = Some((message, tx.unix_ms() + 1600));
                }
            });
        })
}

pub fn scene(app: &mut Kestrel) {
    super::scene(app);
    let p = &mut app.profiles[0];
    p.peers = [
        (14, "home-server", Some(true)),
        (26, "laptop", Some(false)),
        (32, "media-room", None),
        (57, "raspberry-pi", Some(true)),
        (68, "workshop", Some(true)),
    ]
    .into_iter()
    .map(|(n, name, online)| Peer {
        stable_id: name.into(),
        name: name.into(),
        fqdn: Some(format!("{name}.home.ts.net")),
        ipv4: [100, 64, 12, n].into(),
        ipv6: format!("fd7a:115c:a1e0::1234:56{n}").parse().unwrap(),
        online,
    })
    .collect();
    app.peers_view = Some(View::new(p.id));
}
