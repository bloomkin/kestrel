<p align="center">
  <img src="assets/banner.webp" alt="Kestrel" width="100%">
</p>

<p align="center">
  A lightweight client for multiple Tailscale networks on macOS.
</p>

## Install

Install the Homebrew formula and register the system service once. The private tap requires GitHub SSH access. See the [Homebrew guide](packaging/homebrew/README.md) for local builds and upgrades.

```sh
brew tap timwedde/kestrel git@github.com:timwedde/kestrel.git
brew install --HEAD timwedde/kestrel/kestrel
sudo brew services start timwedde/kestrel/kestrel
```

## Connect

Run the CLI as a local Mac administrator. Each new tailnet opens a browser sign-in and registers the Mac as a separate device.

```sh
kestrel add Personal
kestrel add Work --hostname studio
kestrel status
kestrel devices --tailnet Work
```

The daemon starts at boot and restores enabled connections without a logged-in user. `kestrel disconnect Work` stays in effect until `kestrel connect Work`. Use `kestrel rename Work Office` to change the local label and `kestrel remove Office` to delete the local identity. For scripts, use `kestrel status --json` and `kestrel devices --json`.

Connect by IP or MagicDNS name from any app. If a short name is ambiguous, use its full name. Kestrel assigns deterministic local addresses to overlapping peers and leaves the default route alone. Services listening on the Mac can receive connections from each tailnet, subject to its access policy and the Mac’s firewall.

## Raycast

Run `cd integrations/raycast && npm ci && npm run dev` and press Control-C once the extension builds. **Add Tailnet** and **Manage Tailnets** use the same local daemon as the CLI.

In Raycast, run **Search Devices** to find peers across all connected tailnets. Press Return to SSH or Command-K for other actions, including **SSH As…**, opening a browser and copying addresses. Choose Terminal, Ghostty or iTerm in extension preferences.

Use Command-E to set a local alias or choose an icon. Command-Shift-P pins a device above the list when the search field is empty. Search matches aliases and original hostnames, with online devices first.
