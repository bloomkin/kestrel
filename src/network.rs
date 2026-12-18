use std::{net::Ipv4Addr, time::Duration};
use tailscale::{AuthState, Config, Device, keys::PersistState};
use tokio::{
    sync::oneshot,
    time::{sleep, timeout},
};

#[derive(Clone, Default, PartialEq)]
pub enum Status {
    #[default]
    Disconnected,
    Connecting,
    SignIn(String),
    Connected {
        name: String,
        host: String,
        ip: Ipv4Addr,
    },
    Failed(&'static str),
}

// Dropping the sender stops only this profile, including during browser login.
pub async fn run(
    keys: PersistState,
    hostname: Option<String>,
    session: crate::routing::Session,
    stop: oneshot::Receiver<()>,
    mut notify: impl FnMut(Status),
) {
    let mut config = Config::from(keys);
    config.requested_hostname = hostname;
    config.client_name = Some("Kestrel".into());
    let Ok((device, packets)) = Device::new_with_packet_io(&config, None).await else {
        notify(Status::Failed("Couldn’t start Tailscale"));
        return;
    };
    tokio::select! {
        _ = stop => {}
        error = monitor(&device, &packets, &session, &mut notify) => notify(Status::Failed(error)),
    }
    drop(session);
    device.shutdown(Some(Duration::from_secs(5))).await;
}

async fn monitor(
    device: &Device,
    packets: &tailscale::PacketIo,
    session: &crate::routing::Session,
    notify: &mut impl FnMut(Status),
) -> &'static str {
    let mut previous = Status::Connecting;
    loop {
        let status = match authorization(device).await {
            Err(error) => return error,
            Ok(AuthState::NotAuthorized(url)) => {
                if url.scheme() != "https" || url.host_str() != Some("login.tailscale.com") {
                    return "Unexpected sign-in address";
                }
                Status::SignIn(url.into())
            }
            Ok(AuthState::Authorized) => break,
        };
        if status != previous {
            previous = status.clone();
            notify(status);
        }
        sleep(Duration::from_secs(1)).await;
    }
    loop {
        let Ok(Ok((node, peers))) = timeout(Duration::from_secs(30), async {
            tokio::try_join!(device.self_node(), device.watch_peers())
        })
        .await
        else {
            return "Couldn’t load the tailnet. Check device approval.";
        };
        let status = Status::Connected {
            name: node
                .tailnet
                .clone()
                .unwrap_or_else(|| node.hostname.clone()),
            host: node.hostname.clone(),
            ip: node.tailnet_address.ipv4.addr(),
        };
        if previous != status {
            previous = status.clone();
            notify(status);
        }
        tokio::select! {
            error = session.serve(packets, &node, peers) => return error,
            result = wait_for_change(device, &node) => {
                if let Err(error) = result { return error; }
            }
        }
    }
}

// Keep forwarding packets while the control plane responds to local queries.
async fn wait_for_change(device: &Device, node: &tailscale::NodeInfo) -> Result<(), &'static str> {
    loop {
        sleep(Duration::from_secs(10)).await;
        if !matches!(authorization(device).await?, AuthState::Authorized) {
            return Err("Authorization expired. Reconnect to sign in.");
        }
        let Ok(Ok(current)) = timeout(Duration::from_secs(10), device.self_node()).await else {
            return Err("Couldn’t refresh this device");
        };
        if current.tailnet_address != node.tailnet_address
            || current.hostname != node.hostname
            || current.tailnet != node.tailnet
        {
            return Ok(());
        }
    }
}

async fn authorization(device: &Device) -> Result<AuthState, &'static str> {
    timeout(Duration::from_secs(30), device.is_authorized())
        .await
        .map_err(|_| "Tailscale didn’t respond. Check your connection.")?
        .map_err(|_| "Couldn’t authorize this device")
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requests two fresh login links from Tailscale without enrolling devices"]
async fn independent_browser_logins() {
    fn start() -> (
        oneshot::Sender<()>,
        tokio::task::JoinHandle<()>,
        tokio::sync::mpsc::UnboundedReceiver<Status>,
    ) {
        let (stop, rx) = oneshot::channel();
        let (tx, events) = tokio::sync::mpsc::unbounded_channel();
        (
            stop,
            tokio::spawn(run(
                PersistState::default(),
                Some("kestrel-test".into()),
                crate::routing::Router::default().session(1, |_| {}),
                rx,
                move |status| {
                    let _ = tx.send(status);
                },
            )),
            events,
        )
    }
    let (a, t1, mut x) = start();
    let (b, t2, mut y) = start();
    let login = |s| match s {
        Some(Status::SignIn(url)) => url,
        Some(Status::Failed(reason)) => panic!("{reason}"),
        _ => panic!("Missing login"),
    };
    let (first, second) = tokio::join!(x.recv(), y.recv());
    assert!(login(first) != login(second));
    drop(a);
    t1.await.unwrap();
    assert!(!t2.is_finished());
    drop(b);
    t2.await.unwrap();
}
