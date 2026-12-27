# Kestrel changelog

## Unreleased

## 0.1.6 — 2026-12-27

### Changed

- Raycast now sorts devices by recent use within each connection status group, replacing the separate Recent section.

## 0.1.5 — 2026-12-23

### Fixed

- Stop repeated relay connections from consuming bandwidth and CPU after a tailnet’s packet queues close.

## 0.1.4 — 2026-12-23

### Fixed

- Prevent control reconnects from restarting relay latency checks and limit full scans to once a minute per connected tailnet.

## 0.1.3 — 2026-12-22

### Changed

- Homebrew now downloads Kestrel from the Bloomkin GitHub organization. The tap and install command are unchanged.

## 0.1.2 — 2026-12-22

### Changed

- Updated Kestrel’s Tailscale library to 0.8.1.
- GitHub releases now include notes from the Kestrel changelog.

### Fixed

- Prevent repeated relay latency checks from consuming bandwidth when Tailscale sends an unchanged relay map.

## 0.1.1 — 2026-12-21

### Fixed

- Kestrel now retries automatically if a tailnet takes too long to send its initial network map.

## 0.1.0 — 2026-12-19

### Added

- Connect a Mac to multiple Tailscale networks at once. The background service restores enabled connections at startup.
- Reach devices by IP or MagicDNS name, even when networks have overlapping addresses.
- Manage tailnets and list devices from the command line, with JSON output for scripts.
- Search devices across tailnets in Raycast, pin favorites, and start SSH sessions.
