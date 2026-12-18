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

## System routing

In the [signed app](packaging/macos/RELEASING.md#provision-the-system-tunnel), choose **Start VPN** and approve the macOS prompts. You can then use SSH, your browser and other apps with peers’ Tailscale IPs. Incoming connections can reach services listening on this Mac, subject to tailnet policies and the Mac’s firewall. **Stop VPN** stops routing while keeping your tailnets connected.

Kestrel routes individual IPv4 and IPv6 peer addresses. It leaves DNS and the default route alone, skips conflicting addresses and doesn’t route advertised subnets. Start the VPN again after relaunching Kestrel. Plain `cargo run` supports account management only.
