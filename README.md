# SigmaOS-app-launcher

freedesktop application launcher for SigmaOS — parses `.desktop` files and launches applications (`desktop.rs`).

- **Category:** Desktop/UI
- **Engine:** desktop
- **Language:** Rust

## Usage

```sh
sigmaos-app-launcher <command>
```

Implements the freedesktop Desktop Entry spec subset used by the SigmaOS shell.

## Build & Test

```sh
cargo build
cargo test
```

Tests follow AAA pattern (`tests/integration_test.rs`).

Part of the SigmaOS multi-repository component ecosystem.

## See Also

- [SigmaOS](https://github.com/AaryanSinghChauhan09/SigmaOS) — fleet connector and registry
