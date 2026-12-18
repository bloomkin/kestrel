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

Kestrel currently connects within the app. System-wide access from Terminal and browsers and forwarding incoming connections to local services are still in development.
