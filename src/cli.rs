use crate::{Handle, Kestrel, Status};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt, PermissionsExt},
        net::UnixStream,
    },
    path::{Path, PathBuf},
    process,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixListener,
    sync::oneshot,
    time::timeout,
};

const USAGE: &str = "Usage: kestrel [devices --json | status --json]";
const TIMEOUT: Duration = Duration::from_secs(3);

fn socket_path() -> io::Result<PathBuf> {
    let home = env::home_dir().ok_or_else(|| io::Error::other("Missing home directory"))?;
    Ok(home.join("Library/Application Support/Kestrel/cli.sock"))
}

pub fn run_if_requested() {
    let mut args = env::args().skip(1);
    let Some(command) = args.next() else { return };
    if command.starts_with("-psn_") {
        return;
    }
    if matches!(command.as_str(), "-h" | "--help") {
        println!("{USAGE}");
        process::exit(0);
    }
    let request = match (command.as_str(), args.next().as_deref(), args.next()) {
        ("devices", Some("--json"), None) => b'd',
        ("status", Some("--json"), None) => b's',
        _ => {
            eprintln!("{USAGE}");
            process::exit(2);
        }
    };
    if let Err(error) = socket_path()
        .and_then(|path| query(&path, request))
        .and_then(|reply| io::stdout().write_all(&reply))
    {
        eprintln!("Kestrel: {error}");
        process::exit(1);
    }
    process::exit(0);
}

fn query(path: &Path, request: u8) -> io::Result<Vec<u8>> {
    let mut stream = UnixStream::connect(path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
            io::Error::other("Open Kestrel before running this command.")
        }
        _ => error,
    })?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.write_all(&[request])?;
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply)?;
    if !reply.ends_with(b"\n") {
        return Err(io::Error::other("Incomplete response from Kestrel"));
    }
    Ok(reply)
}

// Store::open holds the exclusive lock on this private directory for the app's lifetime.
fn bind(path: &Path) -> io::Result<UnixListener> {
    if path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_socket())
    {
        fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

pub fn serve(handle: Handle) -> io::Result<()> {
    serve_at(&socket_path()?, handle)
}

fn serve_at(path: &Path, handle: Handle) -> io::Result<()> {
    let listener = bind(path)?;
    let owner = path.metadata()?.uid();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            if !stream.peer_cred().is_ok_and(|cred| cred.uid() == owner) {
                continue;
            }
            let handle = handle.clone();
            tokio::spawn(timeout(TIMEOUT, async move {
                let snapshot = match stream.read_u8().await {
                    Ok(b'd') => devices,
                    Ok(b's') => status,
                    _ => return,
                };
                let (tx, rx) = oneshot::channel();
                handle.update(move |app| {
                    let _ = tx.send(snapshot(app));
                });
                if let Ok(value) = rx.await {
                    let _ = stream.write_all(format!("{value}\n").as_bytes()).await;
                }
            }));
        }
    });
    Ok(())
}

fn devices(app: &Kestrel) -> Value {
    let mut devices = Vec::new();
    for profile in &app.profiles {
        let Status::Connected { name, .. } = &profile.status else {
            continue;
        };
        for peer in profile.peers.iter() {
            let route = app.router.routed_addresses(profile.id, peer);
            let [ipv4, ipv6] = route.unwrap_or_else(|| peer.addresses());
            devices.push(json!({
                "id": format!("{name}:{}", peer.stable_id),
                "tailnet": profile.alias.as_ref().unwrap_or(name),
                "name": peer.name,
                "ipv4": ipv4,
                "ipv6": ipv6,
                "fqdn": peer.fqdn,
                "online": peer.online,
                "os": peer.host.os,
                "osVersion": peer.host.os_version,
                "distro": peer.host.distro,
                "deviceModel": peer.host.device_model,
                "container": peer.host.container,
                "desktop": peer.host.desktop,
                "routed": app.routed && !app.offline && route.is_some(),
            }));
        }
    }
    Value::Array(devices)
}

fn status(app: &Kestrel) -> Value {
    let tailnets: Vec<_> = app
        .profiles
        .iter()
        .map(|p| {
            let status = match p.status {
                Status::Disconnected => "disconnected",
                Status::Connecting => "connecting",
                Status::SignIn(_) => "sign_in",
                Status::Connected { .. } => "connected",
                Status::Failed(_) => "failed",
            };
            json!({"name": p.name, "alias": p.alias, "status": status, "devices": p.peers.len()})
        })
        .collect();
    json!({"offline": app.offline, "routed": app.routed && !app.offline, "tailnets": tailnets})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Profile, peers::Peer};

    #[tokio::test]
    async fn private_socket_returns_live_devices_without_exposing_login_urls() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cli.sock");
        drop(bind(&path).unwrap()); // Stale listener from a previous launch.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        serve_at(&path, Handle(tx.clone())).unwrap();
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);

        let mut app = Kestrel::new(Handle(tx));
        app.profiles.push(Profile {
            status: Status::SignIn("https://secret".into()),
            ..Default::default()
        });
        let client = tokio::task::spawn_blocking(move || {
            let status = query(&path, b's').unwrap();
            assert!(!String::from_utf8(status).unwrap().contains("secret"));
            serde_json::from_slice::<Value>(&query(&path, b'd').unwrap()).unwrap()
        });
        timeout(TIMEOUT, rx.recv()).await.unwrap().unwrap()(&mut app);
        app.profiles[0].status = Status::Connected {
            name: "work.ts.net".into(),
            host: "mac".into(),
            ip: [100, 64, 0, 1].into(),
        };
        app.profiles[0].alias = Some("Office".into());
        app.profiles[0].peers = [Peer {
            stable_id: "node".into(),
            name: "server".into(),
            fqdn: None,
            online: None,
            host: Default::default(),
            ipv4: [100, 64, 0, 2].into(),
            ipv6: "fd7a:115c:a1e0::2".parse().unwrap(),
        }]
        .into();
        timeout(TIMEOUT, rx.recv()).await.unwrap().unwrap()(&mut app);
        let reply = client.await.unwrap();
        app.profiles[0].alias = None;
        assert_eq!(reply[0]["id"], devices(&app)[0]["id"]);
        assert_eq!(reply[0]["tailnet"], "Office");
        assert_eq!(reply[0]["routed"], false);
    }
}
