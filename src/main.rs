mod daemon;
mod dns_config;
mod ipc;
mod network;
mod peers;
mod profiles;
mod protocol;
mod reachability;
mod routing;

use clap::Parser;
use std::{io, os::unix::net::UnixStream, path::Path, process::ExitCode};
use tokio::signal::unix::{SignalKind, signal};

#[derive(Parser)]
#[command(
    name = "kestreld",
    version,
    about = "Run the Kestrel networking daemon in the foreground (requires root).",
    after_help = "Manage tailnets with `kestrel`. Check connections with `kestrel status`.\n\nHomebrew service:\n  sudo brew services start kestrel\n  sudo brew services stop kestrel\n  sudo brew services restart kestrel"
)]
struct Args {}

fn main() -> ExitCode {
    Args::parse();
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        if UnixStream::connect(protocol::SOCKET).is_ok() {
            eprintln!("kestreld: {}", profiles::ALREADY_RUNNING);
        } else {
            eprintln!(
                "kestreld: Starting the daemon requires root.\nRun `sudo brew services start kestrel` to start it at boot."
            );
        }
        return ExitCode::FAILURE;
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kestreld: {error}");
            ExitCode::FAILURE
        }
    }
}

#[tokio::main]
async fn run() -> io::Result<()> {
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
