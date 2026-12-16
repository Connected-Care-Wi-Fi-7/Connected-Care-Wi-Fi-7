# Connected Care Wi-Fi 7

Connected Care Wi-Fi 7 is a UCL COMP0016 research project with Intel. It explores how changes in Wi-Fi 7 Channel State Information (CSI) can help track room occupancy and generate zone and fall alerts in care settings. Processing runs locally, and the sensing approach uses radio signals without cameras or wearables.

The current Bevy desktop viewer displays a synthetic walking scene and example alerts, so you can try it without Wi-Fi 7 hardware.

## Run the viewer

Install Rust with `rustup`. Cargo uses the toolchain pinned in `rust-toolchain.toml`.

On Debian or Ubuntu, install Bevy's system dependencies:

```sh
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  pkg-config libasound2-dev libudev-dev libwayland-dev libxkbcommon-dev
```

From the repository root, run `cargo run -p cc-viewer`. The first build can take several minutes.

To run every stage end to end on simulated CSI, run `cargo run -p cc-viewer -- --pipeline config/demo.example.toml`. See the [demo guide](docs/DEMO.md).

To run the pipeline headless with fake stages and print its latency figures, run `cargo run -p cc-pipeline -- config/plugins.example.toml`. See the [pipeline guide](docs/PIPELINE.md).

## Check your changes

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Further reading

- [Project specification](SPECIFICATION.md) for requirements and milestones
- [Architecture](docs/ARCHITECTURE.md) and [viewer guide](docs/VIEWER.md) for the system design
- [Contributing](CONTRIBUTING.md) for the workflow and repository standards
- [MIT licence](LICENSE.md)
