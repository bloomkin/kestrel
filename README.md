<p align="center">
  <img src="assets/banner.webp" alt="Kestrel" width="100%">
</p>

<p align="center">
  A lightweight client for multiple Tailscale networks on macOS.
</p>

## Install

Kestrel is in early development. The current build opens the app but cannot connect to tailnets yet.

1. Follow the [build instructions](packaging/macos/RELEASING.md) to create the installer.
2. Open the DMG in `target/macos` and drag **Kestrel** into **Applications**.
3. Open **Kestrel** from Applications.

Kestrel requires a Mac with Apple silicon running macOS 12 or later. To run it directly from the repository, use `cargo run --locked --release`.

## Planned features

- **Simultaneous connections** to personal and work tailnets without switching accounts.
- **Direct access by IP** to use SSH, open web dashboards and reach other services from your usual apps.
- **Incoming connections** to share selected services on your Mac with each tailnet independently.
