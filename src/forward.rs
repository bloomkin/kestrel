use crate::ports::{Event, Rule};
use futures_util::{StreamExt, stream::FuturesUnordered};
use std::{
    net::{Ipv4Addr, SocketAddr},
    time::{Duration, Instant},
};
use tailscale::{Device, netstack};
use tokio::{
    io::{AsyncRead, AsyncWrite, copy_bidirectional},
    net::{TcpListener, TcpStream},
    time::timeout,
};

const TIMEOUT: Duration = Duration::from_secs(10);

async fn check_peer(device: &Device, remote: SocketAddr) -> Result<(), String> {
    let ip = remote.ip();
    // Exact peer index excludes this device and addresses behind subnet routers.
    timeout(TIMEOUT, device.peer_by_tailnet_ip(ip))
        .await
        .map_err(|_| format!("Lookup timed out for {ip}"))?
        .map_err(|e| format!("Couldn’t look up {ip}: {e}"))?
        .ok_or_else(|| format!("{ip} isn’t a peer on this tailnet"))?;
    Ok(())
}

async fn dial(device: &Device, remote: SocketAddr) -> Result<netstack::TcpStream, String> {
    check_peer(device, remote).await?;
    timeout(TIMEOUT, device.tcp_connect(remote))
        .await
        .map_err(|_| format!("Connection to {remote} timed out"))?
        .map_err(|e| format!("Couldn’t connect to {remote}: {e}"))
}

pub async fn probe(device: &Device, remote: SocketAddr) -> Result<Duration, String> {
    let start = Instant::now();
    let _stream = dial(device, remote).await?;
    Ok(start.elapsed())
}

pub async fn serve(
    device: Device,
    rule: Rule,
    report: impl Fn(Event) + Send + Sync + 'static,
) -> Result<(), String> {
    match rule {
        Rule::Outgoing { local, remote } => {
            check_peer(&device, remote).await?;
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, local))
                .await
                .map_err(|e| format!("Couldn’t listen on 127.0.0.1:{local}: {e}"))?;
            relay(
                || async {
                    let (stream, _) = listener.accept().await.map_err(|e| e.to_string())?;
                    Ok((stream, remote))
                },
                || dial(&device, remote),
                report,
            )
            .await
        }
        Rule::Incoming { port, local } => {
            let listener = timeout(TIMEOUT, async {
                let ip = device.ipv4_addr().await?;
                device.tcp_listen((ip, port).into()).await
            })
            .await
            .map_err(|_| format!("Timed out opening tailnet port {port}"))?
            .map_err(|e| format!("Couldn’t listen on tailnet port {port}: {e}"))?;
            let target = SocketAddr::from((Ipv4Addr::LOCALHOST, local));
            relay(
                || async {
                    let stream = listener.accept().await.map_err(|e| e.to_string())?;
                    let peer = stream.remote_addr();
                    Ok((stream, peer))
                },
                || async {
                    timeout(TIMEOUT, TcpStream::connect(target))
                        .await
                        .map_err(|_| format!("Connection to {target} timed out"))?
                        .map_err(|e| format!("Couldn’t connect to {target}: {e}"))
                },
                report,
            )
            .await
        }
    }
}

async fn relay<A, B, Accept, Connect>(
    accept: impl Fn() -> Accept,
    connect: impl Fn() -> Connect,
    report: impl Fn(Event),
) -> Result<(), String>
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
    Accept: Future<Output = Result<(A, SocketAddr), String>>,
    Connect: Future<Output = Result<B, String>>,
{
    // Own all transfers here so dropping the listener task also drops both ends.
    let mut transfers = FuturesUnordered::new();
    report(Event::Listening);
    loop {
        // Keep the netstack accept request alive when another transfer ends.
        let mut pending = std::pin::pin!(accept());
        let (mut source, peer) = loop {
            tokio::select! {
                result = &mut pending => break result?,
                _ = transfers.next(), if !transfers.is_empty() => {}
            }
        };
        let report = &report;
        let start = Instant::now();
        let connection = connect();
        transfers.push(async move {
            let mut target = match connection.await {
                Ok(stream) => stream,
                Err(error) => return report(Event::Failed(error)),
            };
            report(Event::Opened {
                peer,
                latency: start.elapsed(),
            });
            let result = copy_bidirectional(&mut source, &mut target).await;
            report(Event::Closed);
            if let Err(e) = result {
                report(Event::Failed(format!("Transfer with {peer} failed: {e}")));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn concurrent_transfers_preserve_half_close_and_stop_together() {
        let listen = || TcpListener::bind((Ipv4Addr::LOCALHOST, 0));
        let listener = listen().await.unwrap();
        let backend = listen().await.unwrap();
        let address = listener.local_addr().unwrap();
        let target = backend.local_addr().unwrap();
        let task = tokio::spawn(async move {
            relay(
                || async { listener.accept().await.map_err(|e| e.to_string()) },
                || async { TcpStream::connect(target).await.map_err(|e| e.to_string()) },
                |_| {},
            )
            .await
        });

        timeout(Duration::from_secs(5), async {
            let mut idle = TcpStream::connect(address).await.unwrap();
            let (mut idle_target, _) = backend.accept().await.unwrap();
            let mut client = TcpStream::connect(address).await.unwrap();
            let (mut server, _) = backend.accept().await.unwrap();
            client.write_all(b"request").await.unwrap();
            client.shutdown().await.unwrap();
            let mut request = Vec::new();
            server.read_to_end(&mut request).await.unwrap();
            assert_eq!(request, b"request");
            server.write_all(b"reply").await.unwrap();
            server.shutdown().await.unwrap();
            let mut response = Vec::new();
            client.read_to_end(&mut response).await.unwrap();
            assert_eq!(response, b"reply");

            task.abort();
            assert!(task.await.unwrap_err().is_cancelled());
            assert_eq!(idle.read(&mut [0]).await.unwrap(), 0);
            assert_eq!(idle_target.read(&mut [0]).await.unwrap(), 0);
        })
        .await
        .unwrap();
    }
}
