<p align="center">
  <img src="assets/banner.webp" alt="Kestrel" width="100%">
</p>

<p align="center">
  A lightweight client for multiple Tailscale networks on macOS.
</p>

## Install

1. Follow the [build instructions](packaging/macos/RELEASING.md) to create the installer.
2. Open the DMG in `target/macos` and drag **Kestrel** into **Applications**.
3. Open **Kestrel** and choose **Add Tailnet…** from the menu bar. Confirm your device name, optionally name the tailnet and sign in through your browser. Repeat for each tailnet.
4. Approve the network extension and VPN configuration when macOS asks. Routing starts automatically as soon as a peer is available.

Kestrel requires Apple silicon and macOS 12 or later. **Launch at Login** is available on macOS 13 and later. For development, `cargo run` supports account management and device discovery. System routing requires the [signed app](packaging/macos/RELEASING.md#provision-the-system-tunnel).

## Using Kestrel

Kestrel lives in the menu bar and restores your connected tailnets on launch. Each tailnet sees this Mac as a separate device. Use a tailnet’s submenu to rename, disconnect, reconnect or forget it.

Use SSH, browsers and other apps with a peer’s IP or MagicDNS name. If two devices share a short name, use the full name, such as `home-server.example.ts.net`. For overlapping IPs, Kestrel assigns deterministic addresses and returns them through MagicDNS, Raycast and the CLI. The default route and advertised subnets stay unchanged.

## Raycast and CLI

To install the local Raycast extension, run `cd integrations/raycast && npm ci && npm run dev`. Once it builds, press Control-C. In Raycast, run **Search Devices** to find peers across all connected tailnets. Press Return to SSH or Command-K for other actions, including **SSH As…**, opening a browser and copying addresses. Choose Terminal, Ghostty or iTerm in extension preferences.

Use Command-E to set a local alias or choose an icon. Command-Shift-P pins a device above the list when the search field is empty. Search matches aliases and original hostnames, with online devices first.

For scripts, query the running app directly.

```sh
/Applications/Kestrel.app/Contents/MacOS/kestrel devices --json
/Applications/Kestrel.app/Contents/MacOS/kestrel status --json
```
