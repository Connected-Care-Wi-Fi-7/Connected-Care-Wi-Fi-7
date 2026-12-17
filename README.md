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

## Download and run

Ready-to-run builds for Windows (x64), macOS (Apple silicon) and Linux (x64, and ARM64 for a Raspberry Pi 4 or 5 with a 64-bit OS) are on the [Releases page](https://github.com/Connected-Care-Wi-Fi-7/Connected-Care-Wi-Fi-7/releases). They are pre-releases of a research demonstrator, not a finished product. Each archive holds the viewer (`cc-viewer`, or `Connected Care.app` on macOS), the headless `cc-pipeline` and the example configs in `config/`.

- **Windows:** unzip and double-click `cc-viewer.exe`. The app is unsigned, so SmartScreen may say "Windows protected your PC": click **More info**, then **Run anyway**. To avoid this, unblock the zip before extracting it: right-click it, choose **Properties**, tick **Unblock**, then **OK**, or run `Unblock-File .\connected-care-*.zip` in PowerShell. Some managed or university PCs block unsigned apps completely; use your own machine for those.
- **macOS:** unzip and double-click `Connected Care.app` (move it to Applications first if you like). macOS says it cannot check the app for malicious software. Open it once, then go to **System Settings, Privacy & Security** and click **Open Anyway**. Or remove the quarantine flag in Terminal: `xattr -dr com.apple.quarantine "Connected Care.app"`.
- **Linux:** pick `linux-x64` for a PC or `linux-arm64` for a Raspberry Pi. It needs Debian 12, Ubuntu 23.04, Raspberry Pi OS 12 (bookworm) or newer. Extract and run `./cc-viewer`. If the files lost their execute bit, run `chmod +x cc-viewer cc-pipeline`.

Run the headless pipeline from the extracted folder, for example `./cc-pipeline config/plugins.example.toml`.

To check a download, compare its checksum with the release's `SHA256SUMS` file: `certutil -hashfile <file> SHA256` on Windows, `shasum -a 256 <file>` on macOS, `sha256sum <file>` on Linux.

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
