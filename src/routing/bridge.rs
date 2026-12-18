use super::Topology;
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use std::{io, time::Duration};
use tokio::{
    net::TcpStream,
    sync::{broadcast, watch},
    time::timeout,
};
use tokio_util::codec::LengthDelimitedCodec;

const IO_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) struct Tunnel {
    pub stream: TcpStream,
    #[cfg(feature = "system-tunnel")]
    pub activation: host::Activation,
}

#[cfg(not(feature = "system-tunnel"))]
pub(super) async fn connect() -> Result<Tunnel, String> {
    Err("System routing requires the signed Kestrel app.".into())
}

#[cfg(feature = "system-tunnel")]
pub(super) use host::connect;

#[cfg(feature = "system-tunnel")]
mod host {
    use super::*;
    use std::{
        ffi::{CStr, CString, c_char},
        sync::Mutex,
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        sync::oneshot,
    };

    unsafe extern "C" {
        fn kestrel_start_tunnel(
            port: u16,
            token: *const c_char,
            callback: extern "C" fn(u16, *const c_char),
        );
        fn kestrel_stop_tunnel(port: u16);
    }

    type Callback = (u16, oneshot::Sender<Result<(), String>>);
    static PENDING: Mutex<Option<Callback>> = Mutex::new(None);

    extern "C" fn complete(port: u16, error: *const c_char) {
        let mut pending = PENDING.lock().unwrap();
        if let Some((_, tx)) = pending.take_if(|(p, _)| *p == port) {
            let _ = tx.send(if error.is_null() {
                Ok(())
            } else {
                // Swift keeps this C string alive until the callback returns.
                Err(unsafe { CStr::from_ptr(error) }
                    .to_string_lossy()
                    .into_owned())
            });
        }
    }

    pub(in crate::routing) struct Activation(u16);
    impl Drop for Activation {
        fn drop(&mut self) {
            PENDING.lock().unwrap().take_if(|(p, _)| *p == self.0);
            // The Swift host ignores superseded requests.
            unsafe { kestrel_stop_tunnel(self.0) };
        }
    }

    pub(in crate::routing) async fn connect() -> Result<Tunnel, String> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).map_err(|e| e.to_string())?;
        let token = CString::new(random.map(|byte| format!("{byte:02x}")).concat()).unwrap();
        let (tx, rx) = oneshot::channel();
        *PENDING.lock().unwrap() = Some((port, tx));
        let activation = Activation(port);
        // Swift copies token synchronously. No profile keys cross the process boundary.
        unsafe { kestrel_start_tunnel(port, token.as_ptr(), complete) };
        timeout(Duration::from_secs(180), rx)
            .await
            .map_err(|_| "Timed out waiting for macOS approval.")?
            .map_err(|_| "VPN request cancelled.")??;
        let stream = timeout(Duration::from_secs(20), async {
            loop {
                let (mut stream, _) = listener.accept().await?;
                let mut provided = [0; 32];
                if matches!(
                    timeout(Duration::from_secs(1), stream.read_exact(&mut provided)).await,
                    Ok(Ok(_))
                ) && provided == token.as_bytes()[..32]
                {
                    stream.set_nodelay(true)?;
                    stream.write_all(&token.as_bytes()[32..]).await?;
                    return Ok::<_, io::Error>(stream);
                }
            }
        })
        .await
        .map_err(|_| "Kestrel’s network extension did not connect.")?
        .map_err(|e| e.to_string())?;
        Ok(Tunnel { stream, activation })
    }
}

pub(super) enum Exit {
    Idle,
    Stopped,
}

// One length-prefixed frame per message. The first byte distinguishes settings
// (0), IP datagrams (1), settings acknowledgements (2) and deliberate stops (3).
pub(super) async fn forward(
    stream: TcpStream,
    networks: &mut watch::Receiver<Topology>,
    mut incoming: broadcast::Receiver<(usize, Vec<u8>)>,
    notify: &mut impl FnMut(bool),
) -> io::Result<Exit> {
    let mut link = LengthDelimitedCodec::builder()
        .max_frame_length(1 << 20)
        .new_framed(stream);
    let mut applied = Vec::new();
    loop {
        let (snapshot, plan) = {
            let state = networks.borrow_and_update();
            (state.networks.clone(), state.plan.clone())
        };
        if plan.routes.forward.is_empty() {
            return Ok(Exit::Idle);
        }
        let primary = plan.primary.unwrap();
        let mut settings = vec![0];
        serde_json::to_writer(
            &mut settings,
            &serde_json::json!({
                "ipv4": primary.ipv4, "ipv6": primary.ipv6,
                "dnsDomains": plan.domains,
                "peers": plan.routes.forward.keys().collect::<Vec<_>>(),
            }),
        )?;
        // A rename updates DNS records without resetting the tunnel.
        if applied != settings {
            notify(false);
            applied = settings;
            let applied_ok = timeout(IO_TIMEOUT, async {
                link.send(Bytes::copy_from_slice(&applied)).await?;
                // Discard packets from the previous configuration until the new
                // host routes and source addresses are installed together.
                while let Some(frame) = link.next().await {
                    match &frame?[..] {
                        [2] => return Ok(true),
                        [3] => return Ok(false),
                        [1, ..] => continue,
                        _ => return Err(io::ErrorKind::InvalidData.into()),
                    }
                }
                Err(io::Error::from(io::ErrorKind::UnexpectedEof))
            })
            .await??;
            if !applied_ok {
                return Ok(Exit::Stopped);
            }
        }
        notify(true);
        loop {
            let packet = tokio::select! {
                _ = networks.changed() => break,
                frame = link.next() => {
                    let frame = frame.ok_or(io::ErrorKind::UnexpectedEof)??;
                    if frame[..] == [3] { return Ok(Exit::Stopped); }
                    if frame.first() != Some(&1) { return Err(io::ErrorKind::InvalidData.into()); }
                    if frame.len() > tailscale::PacketIo::MTU + 1 { continue; }
                    let Some(reply) = plan.outbound(&snapshot, frame[1..].to_vec()) else { continue };
                    reply
                }
                received = incoming.recv() => {
                    let (id, mut packet) = match received {
                        Ok(data) => data,
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => return Ok(Exit::Idle),
                    };
                    if plan.inbound(&snapshot, id, &mut packet).is_none() { continue; }
                    packet
                }
            };
            let mut data = Vec::with_capacity(packet.len() + 1);
            data.push(1);
            data.extend(packet);
            timeout(IO_TIMEOUT, link.send(Bytes::from(data))).await??;
        }
    }
}
