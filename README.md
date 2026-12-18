<p align="center">
  <img src="assets/banner.webp" alt="Kestrel" width="100%">
</p>

<p align="center">
  A lightweight client for multiple Tailscale networks on macOS.
</p>

## Install

1. Follow the [build instructions](packaging/macos/RELEASING.md) to create the installer.
2. Open the DMG in `target/macos` and drag **Kestrel** into **Applications**.
3. Open **Kestrel** from Applications.

Kestrel requires a Mac with Apple silicon running macOS 12 or later. To run it directly from the repository, use `cargo run`.

## Features

- **Multiple tailnets** — Choose **Add Tailnet**, confirm the device name and sign in through your browser. Repeat for each network. Each tailnet sees this Mac as a separate Tailscale device.
- **Tailnet names** — Give each network a local name like Personal or Work. Choose **Rename** to change it without signing in again.
- **Connection management** — See the hostname and Tailscale IP for each connection. Disconnect and reconnect independently. Kestrel restores active connections when you reopen the app.
- **Forget a tailnet** — Disconnect and choose **Forget…** to delete its saved identity from this Mac. To remove the device from the tailnet, use the Tailscale admin console.

## TCP forwarding

Open **Ports** on a connected tailnet. Each forward lasts until you stop it, the session disconnects, or Kestrel quits.

- **Outgoing** — Enter a peer’s Tailscale IP and target port. **Test** measures TCP connection time. Choose a free local port and click **Start listener**. For SSH, forward local port `2222` to peer port `22` and run `ssh -p 2222 user@127.0.0.1`. For a web server, forward local port `8080` to its HTTP port and open `http://127.0.0.1:8080`.
- **Incoming** — Choose a tailnet port and a local service port, then click **Share**. Permitted peers can connect to this Mac’s Tailscale IPv4 address on that tailnet port. The service receives connections from `127.0.0.1`, so only share services that authenticate remote users appropriately.
