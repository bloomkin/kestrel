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
    stop: oneshot::Receiver<()>,
    mut notify: impl FnMut(Status, Option<Device>),
) {
    let mut config = Config::from(keys);
    config.requested_hostname = hostname;
    config.client_name = Some("Kestrel".into());
    let Ok(device) = Device::new(&config, None).await else {
        notify(Status::Failed("Couldn’t start Tailscale"), None);
        return;
    };
    let mut report = |status| {
        let session = matches!(status, Status::Connected { .. }).then(|| device.clone());
        notify(status, session);
    };
    tokio::select! {
        _ = stop => {}
        error = monitor(&device, &mut report) => report(Status::Failed(error)),
    }
    device.force_shutdown(Some(Duration::from_secs(5))).await;
}

async fn monitor(device: &Device, notify: &mut impl FnMut(Status)) -> &'static str {
    let mut previous = Status::Connecting;
    loop {
        let status = match timeout(Duration::from_secs(30), device.is_authorized()).await {
            Err(_) => return "Tailscale didn’t respond. Check your connection.",
            Ok(Err(_)) => return "Couldn’t authorize this device",
            Ok(Ok(AuthState::NotAuthorized(url))) => {
                if url.scheme() != "https" || url.host_str() != Some("login.tailscale.com") {
                    return "Unexpected sign-in address";
                }
                Status::SignIn(url.into())
            }
            Ok(Ok(AuthState::Authorized)) => {
                let Ok(Ok(node)) = timeout(Duration::from_secs(30), device.self_node()).await
                else {
                    return "Couldn’t load the tailnet. Check device approval.";
                };
                Status::Connected {
                    name: node.tailnet.unwrap_or_else(|| node.hostname.clone()),
                    host: node.hostname,
                    ip: node.tailnet_address.ipv4.addr(),
                }
            }
        };
        let signed_in = matches!(status, Status::Connected { .. });
        if status != previous {
            previous = status.clone();
            notify(status);
        }
        // The library long-polls the browser flow. These are local actor queries.
        sleep(Duration::from_secs(if signed_in { 10 } else { 1 })).await;
    }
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
                rx,
                move |status, _| {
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
