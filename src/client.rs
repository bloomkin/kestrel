mod protocol;

use clap::{Parser, Subcommand};
use protocol::{Request, Response, SOCKET};
use serde_json::json;
use std::{
    io,
    process::{Command, ExitCode},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    signal::unix::{SignalKind, signal},
    time::{sleep, timeout},
};
use url::Url;

#[derive(Parser)]
#[command(version, about = "Manage Kestrel tailnets")]
struct Cli {
    /// Print machine-readable output
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Sign in to a new tailnet in your browser
    Add {
        name: String,
        /// Name of this device on the tailnet (defaults to the short hostname)
        #[arg(long)]
        hostname: Option<String>,
    },
    /// Remove a saved tailnet
    Remove { name: String },
    /// Change the local name of a tailnet
    Rename { name: String, new: String },
    /// Connect a saved tailnet
    Connect { name: String },
    /// Disconnect a tailnet without removing it
    Disconnect { name: String },
    /// Show daemon and tailnet status
    Status,
    /// List devices on connected tailnets
    Devices {
        #[arg(long)]
        tailnet: Option<String>,
    },
    /// Show the CLI version
    Version,
}

fn short_hostname() -> io::Result<String> {
    let hostname = gethostname::gethostname();
    hostname
        .to_str()
        .and_then(|host| host.split('.').next())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other("Could not determine hostname. Specify --hostname."))
}

async fn query(request: Request) -> io::Result<Response> {
    timeout(Duration::from_secs(5), async {
        let mut stream = UnixStream::connect(SOCKET).await.map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("Cannot connect to kestreld at {SOCKET}: {e}"),
            )
        })?;
        if stream.peer_cred()?.uid() != 0 {
            return Err(io::Error::other("Refusing to trust a non-root daemon"));
        }
        let mut bytes = serde_json::to_vec(&request)?;
        bytes.push(b'\n');
        stream.write_all(&bytes).await?;
        let mut line = String::new();
        BufReader::new(stream.take(16 * 1024 * 1024))
            .read_line(&mut line)
            .await?;
        if !line.ends_with('\n') {
            return Err(io::Error::other("Incomplete or oversized daemon response"));
        }
        match serde_json::from_str(&line)? {
            Response::Error(message) => Err(io::Error::other(message)),
            reply => Ok(reply),
        }
    })
    .await?
}

fn login_url(raw: &str) -> io::Result<Url> {
    Url::parse(raw)
        .ok()
        .filter(|url| {
            url.scheme() == "https"
                && url.host_str() == Some("login.tailscale.com")
                && url.username().is_empty()
                && url.password().is_none()
                && url.port().is_none()
        })
        .ok_or_else(|| io::Error::other("Refusing an unexpected login URL"))
}

async fn execute(request: Request) -> io::Result<Response> {
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut reply = query(request).await?;
    let mut opened = None;
    while let Response::Pending { id, url } = reply {
        if let Some(raw) = url
            && opened.as_ref() != Some(&raw)
        {
            let url = match login_url(&raw) {
                Ok(url) => url,
                Err(error) => {
                    query(Request::Cancel { id }).await?;
                    return Err(error);
                }
            };
            eprintln!("Complete sign-in in your browser. Press Ctrl-C to cancel.");
            if !Command::new("/usr/bin/open")
                .arg(url.as_str())
                .status()
                .is_ok_and(|s| s.success())
            {
                eprintln!("Open this link to continue: {url}");
            }
            opened = Some(raw);
        }
        tokio::select! {
            _ = interrupt.recv() => {
                query(Request::Cancel { id }).await?;
                return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"));
            }
            _ = sleep(Duration::from_millis(500)) => {
                reply = query(Request::Poll { id }).await?;
            }
        }
    }
    Ok(reply)
}

async fn run(cli: Cli) -> io::Result<()> {
    let request = match cli.command {
        Action::Add { name, hostname } => Request::Add {
            name,
            hostname: hostname.map_or_else(short_hostname, Ok)?,
        },
        Action::Remove { name } => Request::Remove { name },
        Action::Rename { name, new } => Request::Rename { name, new },
        Action::Connect { name } => Request::Connect { name },
        Action::Disconnect { name } => Request::Disconnect { name },
        Action::Status => Request::Status,
        Action::Devices { tailnet } => Request::Devices { tailnet },
        Action::Version => {
            let version = env!("CARGO_PKG_VERSION");
            if cli.json {
                println!("{}", json!({"version": version}));
            } else {
                println!("kestrel {version}");
            }
            return Ok(());
        }
    };
    match execute(request).await? {
        Response::Ok if cli.json => println!("{}", json!({"ok": true})),
        Response::Ok => println!("OK"),
        Response::Status(status) if cli.json => println!("{}", serde_json::to_string(&status)?),
        Response::Status(status) => {
            let routing = if status.offline {
                "offline"
            } else if status.routed {
                "routing enabled"
            } else {
                "routing disabled"
            };
            println!("kestreld {} ({routing})", status.version);
            if status.tailnets.is_empty() {
                println!("No tailnets. Run `kestrel add <NAME>` to sign in.");
            }
            for t in status.tailnets {
                print!("{}\t{}\t{} devices", t.name, t.status, t.devices);
                if let Some(host) = t.host {
                    print!("\t{host}");
                }
                if let Some(ip) = t.ip {
                    print!("\t{ip}");
                }
                if let Some(error) = t.error {
                    print!("\t{error}");
                }
                println!();
            }
        }
        Response::Devices(devices) if cli.json => println!("{}", serde_json::to_string(&devices)?),
        Response::Devices(devices) => {
            println!("TAILNET\tDEVICE\tIPV4\tIPV6\tSTATUS\tROUTED");
            for d in devices {
                let state = match d.online {
                    Some(true) => "online",
                    Some(false) => "offline",
                    None => "unknown",
                };
                println!(
                    "{}\t{}\t{}\t{}\t{state}\t{}",
                    d.tailnet, d.name, d.ipv4, d.ipv6, d.routed
                );
            }
        }
        Response::Error(_) | Response::Pending { .. } => unreachable!(),
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let json = cli.json;
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if json {
                eprintln!("{}", json!({"error": error.to_string()}));
            } else {
                eprintln!("kestrel: {error}");
            }
            if error.kind() == io::ErrorKind::Interrupted {
                ExitCode::from(130)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_open_browser_links_on_the_expected_login_origin() {
        assert!(login_url("https://login.tailscale.com/a/token").is_ok());
        for raw in [
            "http://login.tailscale.com/a/token",
            "https://login.tailscale.com.evil.example/a/token",
            "https://login.tailscale.com@evil.example/a/token",
            "https://login.tailscale.com:8443/a/token",
            "file:///etc/hosts",
        ] {
            assert!(login_url(raw).is_err());
        }
    }
}
