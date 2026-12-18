<p align="center">
  <img src="assets/banner.webp" alt="Kestrel" width="100%">
</p>

Kestrel is a macOS app for working across multiple Tailscale networks. The current build opens the Rune interface. Tailnet connectivity is still in development.

## Run

On an Apple silicon Mac with Rust and Xcode installed, run the following from the repository root.

```sh
cargo run --locked --release
```

See the [macOS build guide](packaging/macos/RELEASING.md) to create a drag-to-install disk image.
