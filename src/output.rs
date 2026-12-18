use crate::protocol::{Device, Snapshot};
use console::{Alignment, Term, measure_text_width as width, pad_str, style, truncate_str};

fn state(value: &str) -> String {
    match value {
        "connected" | "online" => style(value).green(),
        "failed" => style(value).red(),
        "disconnected" | "offline" => style(value).dim(),
        _ => style(value).yellow(),
    }
    .to_string()
}

pub fn status(snapshot: Snapshot) {
    let routing = if snapshot.offline {
        "offline"
    } else if snapshot.routed {
        "routing enabled"
    } else {
        "routing disabled"
    };
    println!(
        "{}  {}  ·  {routing}\n",
        style("Kestrel").bold(),
        snapshot.version
    );
    if snapshot.tailnets.is_empty() {
        println!("No tailnets. Run `kestrel add <NAME>` to sign in.");
        return;
    }
    let mut rows = Vec::new();
    for t in &snapshot.tailnets {
        rows.push([
            t.name.clone(),
            state(&t.status),
            t.devices.to_string(),
            t.host.clone().unwrap_or_else(|| "—".into()),
            t.ip.map_or_else(|| "—".into(), |ip| ip.to_string()),
        ]);
    }
    table(["TAILNET", "STATUS", "DEVICES", "HOSTNAME", "IPV4"], rows);
    for t in snapshot.tailnets {
        if let Some(error) = t.error {
            println!("{}  {error}", style(t.name).bold());
        }
    }
}

pub fn devices(devices: Vec<Device>) {
    if devices.is_empty() {
        println!("No devices found.");
        return;
    }
    let rows = devices
        .into_iter()
        .map(|d| {
            [
                d.tailnet,
                d.name,
                d.ipv4.to_string(),
                state(match d.online {
                    Some(true) => "online",
                    Some(false) => "offline",
                    None => "unknown",
                }),
                if d.routed { "yes" } else { "no" }.into(),
                d.ipv6.to_string(),
            ]
        })
        .collect();
    table(
        ["TAILNET", "DEVICE", "IPV4", "STATUS", "ROUTED", "IPV6"],
        rows,
    );
}

fn table<const N: usize>(headers: [&str; N], rows: Vec<[String; N]>) {
    let limit = Term::stdout()
        .size_checked()
        .map_or(usize::MAX, |(_, cols)| cols as usize);
    let mut widths = headers.map(width);
    for row in &rows {
        for (size, cell) in widths.iter_mut().zip(row) {
            *size = (*size).max(width(cell));
        }
    }

    // Keep both addresses when there is room for a readable device name.
    let mut count = N;
    let total = |sizes: &[usize]| sizes.iter().sum::<usize>() + 2 * (sizes.len() - 1);
    if headers[N - 1] == "IPV6" && total(&widths) - widths[1].saturating_sub(20) > limit {
        count -= 1;
    }
    let sizes = &mut widths[..count];
    while total(sizes) > limit {
        let Some((_, size)) = sizes
            .iter_mut()
            .enumerate()
            .filter(|(i, size)| {
                matches!(headers[*i], "DEVICE" | "HOSTNAME" | "TAILNET")
                    && **size > headers[*i].len()
            })
            .max_by_key(|(_, size)| **size)
        else {
            // At phone widths even the headers and IPs cannot share a line.
            for row in rows {
                for (header, value) in headers.iter().zip(row).take(count) {
                    if width(header) + 2 + width(&value) > limit {
                        println!("{}\n{value}", style(header).bold());
                    } else {
                        println!("{}  {value}", style(header).bold());
                    }
                }
                println!();
            }
            return;
        };
        *size -= 1;
    }

    let line = |cells: &[String]| {
        cells
            .iter()
            .zip(sizes.iter())
            .enumerate()
            .map(|(i, (text, &size))| {
                let align = if headers[i] == "DEVICES" {
                    Alignment::Right
                } else {
                    Alignment::Left
                };
                pad_str(&truncate_str(text, size, "…"), size, align, None).into_owned()
            })
            .collect::<Vec<_>>()
            .join("  ")
            .trim_end()
            .to_owned()
    };
    println!("{}", style(line(&headers.map(String::from))).bold());
    for row in rows {
        println!("{}", line(&row));
    }
}
