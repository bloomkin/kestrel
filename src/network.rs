use std::{net::Ipv4Addr, time::Duration};
use tailscale::{AuthState, Config, Device, Error, keys::PersistState};
use tokio::{
    sync::watch,
    time::{Instant, sleep, timeout},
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
    mut refresh: watch::Receiver<()>,
    mut notify: impl FnMut(Status),
) {
    let mut config = Config::from(keys);
    config.requested_hostname = hostname;
    config.client_name = Some("Kestrel".into());
    let mut delay = Duration::ZERO;
    loop {
        let start = tokio::select! {
            biased;
            change = refresh.changed() => if change.is_err() {return} else {continue},
            result = Device::new_with_packet_io(&config, None) => result,
        };
        let mut connected = None;
        let (device, failure) = match start {
            Ok((device, packets)) => {
                let result = tokio::select! {
                    biased;
                    change = refresh.changed() => change.ok().map(|_| Failure::Refresh),
                    failure = monitor(&device, &packets, &session, &mut notify, &mut connected) => Some(failure),
                };
                session.unregister();
                (Some(device), result)
            }
            Err(error) => (
                None,
                Some(Failure::device(error, "Couldn’t start Tailscale")),
            ),
        };
        match failure {
            Some(Failure::Refresh) => {
                delay = Duration::ZERO;
                notify(Status::Connecting);
            }
            Some(Failure::Retry) => {
                delay = retry_delay(delay, connected.map(|start| start.elapsed()));
                notify(Status::Connecting);
            }
            Some(Failure::Failed(message)) => notify(Status::Failed(message)),
            None => {}
        }
        if let Some(device) = device {
            device.shutdown(Some(Duration::from_secs(5))).await;
        }
        if matches!(failure, Some(Failure::Refresh)) {
            continue;
        }
        if !matches!(failure, Some(Failure::Retry)) {
            return;
        }
        tokio::select! {
            change = refresh.changed() => if change.is_err() {return} else {continue},
            _ = sleep(delay) => {}
        }
    }
}

pub(crate) fn retry_delay(previous: Duration, connected: Option<Duration>) -> Duration {
    if connected.is_some_and(|uptime| uptime >= Duration::from_secs(60)) {
        return Duration::from_secs(1);
    }
    (previous * 2).clamp(Duration::from_secs(1), Duration::from_secs(60))
}

enum Failure {
    Refresh,
    Retry,
    Failed(&'static str),
}

impl Failure {
    fn device(error: Error, message: &'static str) -> Self {
        match error {
            Error::Timeout
            | Error::ConnectionReset
            | Error::DeviceShutdown
            | Error::Internal(_) => Self::Retry,
            _ => Self::Failed(message),
        }
    }
}

async fn monitor(
    device: &Device,
    packets: &tailscale::PacketIo,
    session: &crate::routing::Session,
    notify: &mut impl FnMut(Status),
    connected: &mut Option<Instant>,
) -> Failure {
    let mut previous = Status::Connecting;
    loop {
        let status = match authorization(device).await {
            // Recreating the device would invalidate an outstanding login link.
            Err(_) if matches!(previous, Status::SignIn(_)) => {
                return Failure::Failed("Couldn’t authorize this device");
            }
            Err(error) => return error,
            Ok(AuthState::NotAuthorized(url)) => {
                if url.scheme() != "https" || url.host_str() != Some("login.tailscale.com") {
                    return Failure::Failed("Unexpected sign-in address");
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
        let (node, peers) = match timeout(Duration::from_secs(30), async {
            tokio::try_join!(device.self_node(), device.watch_peers())
        })
        .await
        {
            Ok(Ok(snapshot)) => snapshot,
            Ok(Err(error)) => return Failure::device(error, "Couldn’t load the tailnet"),
            Err(_) if connected.is_some() => return Failure::Retry,
            // A registered device may still be waiting for its first approved map.
            Err(_) => return Failure::Failed("Couldn’t load the tailnet. Check device approval."),
        };
        connected.get_or_insert_with(Instant::now);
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
            _ = session.serve(packets, &node, peers) => return Failure::Retry,
            result = wait_for_change(device, &node) => {
                if let Err(error) = result { return error; }
            }
        }
    }
}

// Keep forwarding packets while the control plane responds to local queries.
async fn wait_for_change(device: &Device, node: &tailscale::NodeInfo) -> Result<(), Failure> {
    loop {
        sleep(Duration::from_secs(10)).await;
        if !matches!(authorization(device).await?, AuthState::Authorized) {
            return Err(Failure::Failed(
                "Authorization expired. Reconnect to sign in.",
            ));
        }
        let Ok(Ok(current)) = timeout(Duration::from_secs(10), device.self_node()).await else {
            return Err(Failure::Retry);
        };
        if current.tailnet_address != node.tailnet_address
            || current.hostname != node.hostname
            || current.tailnet != node.tailnet
        {
            return Ok(());
        }
    }
}

async fn authorization(device: &Device) -> Result<AuthState, Failure> {
    timeout(Duration::from_secs(30), device.is_authorized())
        .await
        .map_err(|_| Failure::Retry)?
        .map_err(|error| Failure::device(error, "Couldn’t authorize this device"))
}

#[test]
fn short_connections_back_off_until_stable() {
    let mut delay = Duration::ZERO;
    for seconds in [1, 2, 4, 8, 16, 32, 60, 60] {
        delay = retry_delay(delay, Some(Duration::from_secs(3)));
        assert_eq!(delay, Duration::from_secs(seconds));
    }
    assert_eq!(
        retry_delay(delay, Some(Duration::from_secs(60))),
        Duration::from_secs(1)
    );
}

#[test]
fn rejected_credentials_stop_recovery() {
    assert!(matches!(
        Failure::device(Error::AuthKeyRejected, "login"),
        Failure::Failed(_)
    ));
    assert!(matches!(
        Failure::device(Error::ConnectionReset, "login"),
        Failure::Retry
    ));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requests two fresh login links from Tailscale without enrolling devices"]
async fn independent_browser_logins() {
    fn start() -> (
        watch::Sender<()>,
        tokio::task::JoinHandle<()>,
        tokio::sync::mpsc::UnboundedReceiver<Status>,
    ) {
        let (stop, rx) = watch::channel(());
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
