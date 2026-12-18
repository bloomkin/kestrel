use futures_util::StreamExt;
use std::time::Duration;
use tokio::{
    net::TcpStream,
    time::{sleep, timeout},
};
use ts_netmon::{Event, Netmon, PlatformMon};

// One check per Mac, independent of the number of tailnets. Route events catch
// Wi-Fi changes; the timer catches upstream outages with an intact local route.
pub async fn watch(notify: impl FnMut(bool)) {
    let endpoint = tailscale::Config::default().control_server_url;
    let host = endpoint.host_str().unwrap();
    let port = endpoint.port_or_known_default().unwrap();
    monitor(host, port, notify).await;
}

async fn monitor(host: &str, port: u16, mut notify: impl FnMut(bool)) {
    let mut routes = (&PlatformMon as &dyn Netmon)
        .with_default_route_events()
        .ok()
        .map(|events| {
            Box::pin(events.filter(|event| {
                std::future::ready(matches!(event, Ok(Event::DefaultRouteInterface(..))))
            }))
        });
    let mut previous = true;
    loop {
        let reachable = matches!(
            timeout(Duration::from_secs(5), TcpStream::connect((host, port))).await,
            Ok(Ok(_))
        );
        if previous != reachable {
            notify(reachable);
            previous = reachable;
        }
        let delay = Duration::from_secs(if reachable { 30 } else { 5 });
        let Some(stream) = &mut routes else {
            sleep(delay).await;
            continue;
        };
        if let Ok(event) = timeout(delay, stream.next()).await {
            if event.is_none() {
                routes = None;
            }
            // Coalesce the IPv4 and IPv6 changes during a handoff.
            sleep(Duration::from_millis(300)).await;
        }
    }
}

#[tokio::test]
async fn reports_loss_then_recovery() {
    use tokio::{net::TcpListener, sync::mpsc};
    let address = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(monitor("127.0.0.1", address.port(), move |online| {
        let _ = tx.send(online);
    }));
    assert_eq!(
        timeout(Duration::from_secs(8), rx.recv()).await.unwrap(),
        Some(false)
    );
    let _listener = TcpListener::bind(address).await.unwrap();
    assert_eq!(
        timeout(Duration::from_secs(8), rx.recv()).await.unwrap(),
        Some(true)
    );
    task.abort();
}
