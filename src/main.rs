mod daemon;
mod dns_config;
mod ipc;
mod network;
mod peers;
mod profiles;
mod protocol;
mod reachability;
mod routing;

use std::{io, path::Path};
use tokio::signal::unix::{SignalKind, signal};

#[tokio::main]
async fn main() -> io::Result<()> {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        return Err(io::Error::other(
            "Start kestreld with sudo brew services start kestrel",
        ));
    }
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let (store, profiles) =
        profiles::Store::open(Path::new("/Library/Application Support/Kestrel"))?;
    let socket = ipc::Socket::bind(Path::new(protocol::SOCKET))?;
    dns_config::Resolvers::default().apply(&Default::default())?;
    // Dropping the routing future removes DNS and routes and closes utun.
    tokio::select! {
        result = daemon::run(store, profiles, &socket) => result,
        _ = term.recv() => Ok(()),
        _ = interrupt.recv() => Ok(()),
    }
}
