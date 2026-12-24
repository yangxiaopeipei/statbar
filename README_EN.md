<div align="center">

# StatBar

**Lightweight native Windows taskbar monitor**

Built in pure **Rust + Win32 + Direct2D / DirectWrite + WinHTTP**.<br/>
No external runtime, no WebView, single portable executable transparently embedded into the Windows taskbar.

[![CI](https://github.com/yangxiaopeipei/statbar/actions/workflows/ci.yml/badge.svg)](https://github.com/yangxiaopeipei/statbar/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/yangxiaopeipei/statbar?include_prereleases&label=Release)](https://github.com/yangxiaopeipei/statbar/releases)
[![License: MITNC-1.0](https://img.shields.io/badge/License-MITNC--1.0-red.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D6.svg)](#download--usage)

[简体中文](README.md) | English

</div>

---

## Screenshots

<div align="center">
  <img src="docs/images/preview-system.png" alt="StatBar System Monitoring (CPU / Memory / GPU)" width="840" />
</div>

| Physical Disks & Volumes (Dark / Light) | Laptop Power & Wireless Peripherals |
| :---: | :---: |
| ![Physical Disks and Volumes](docs/images/preview-disk.png) | ![Laptop Power and Wireless Peripherals](docs/images/preview-power.png) |

| Live Weather & Direct2D Vector Icons | AI Quotas & Magpie Gateway Usage |
| :---: | :---: |
| ![Live Weather and Vector Icons](docs/images/preview-weather.png) | ![AI Quotas and Usage](docs/images/preview-ai.png) |

<!--
Optional live taskbar screenshot & demo GIF (drop into docs/images/, see docs/images/README.md):

<div align="center">
  <img src="docs/images/hero-taskbar.png" alt="StatBar Taskbar Overview" width="840" />
</div>

<br/>

<div align="center">
  <img src="docs/images/demo.gif" alt="StatBar Demo" width="760" />
</div>
-->

## Highlights

| Module | Details |
| --- | --- |
| **Native Taskbar Embedding** | Supports Windows 11 centered taskbar, left-aligned modern taskbar (UI Automation), and classic taskbar (MSAA); Per-Monitor V2 high-DPI, automatic pagination, mouse-wheel paging, drag-to-reorder directly on the taskbar, and high-contrast light/dark taskbar adaptation |
| **CPU / Memory / GPU** | Total/user/kernel CPU usage, per-core load, frequency, and ACPI thermal-zone temperature (distinct from core die temperature); memory usage, commit charge, cache, and non-paged pool; multi-GPU engines, VRAM, and available hardware telemetry without fabricating missing values across adapters |
| **Disks** | Aggregate and per-physical-disk read/write throughput, active time, IOPS, average response time, model, and media type; fixed volumes with labels, filesystem, free space alerts, and click-to-open in Explorer |
| **Network & Diagnostics** | Real-time upload/download throughput and totals (preferred physical adapter or aggregate); inspect and copy IPv4/IPv6, gateway, DNS, link speed, and Wi-Fi info; ICMP latency & packet-loss probing for the default gateway or custom hosts; manual-only ipify public IPv4/IPv6 lookup cleared upon leaving diagnostics |
| **Weather** | Real-time Open-Meteo conditions, hourly & 5-day forecast with precipitation probability, UV index, dew point, offline caching, city search (Chinese/Pinyin/English), and Direct2D vector animated/static weather icons |
| **Device Power** | System battery level, health, charge/discharge wattage, and capacity (WinRT `Battery.AggregateBattery`), Bluetooth peripheral battery with live BLE connection verification, 2.4G/USB HID receiver telemetry (e.g., VXE NordicMouse 1K, NuPhy Node 75 HP), 60-sample battery history, and custom short labels |
| **AI Quotas & Usage** | Read-only integration with local Magpie gateway (`127.0.0.1:3425`, `/v1/magpie/quotas` & `/v1/magpie/usage`) showing subscription quotas, today/7-day token usage, metered cost, request trends, and model ranking; never reads credentials, switches accounts, or scans session logs |
| **Alerts & Notifications** | Low-battery alerts plus 13 opt-in alert rules (CPU, memory, GPU, temperature, low volume space, latency, gateway unreachable, AI short/long window quota, quota recovery/reset, daily tokens, and metered cost) with independent thresholds, sustain durations, and cooldowns |
| **Detail Popups & Settings** | Drag or use `Ctrl+Up/Down` to reorder detail cards; top process list (3/5/6/8/10 rows) with context-menu quick actions (`Shift+F10` / right-click); centralized native settings window with live taskbar preview, DirectWrite font picker, 5 gauge styles, 7 color palettes, undo, and start-on-login |

## Download & Usage

System requirements: **Windows 10 / 11 (x64)**. No external runtime or administrator privileges required.

Download the latest release from [GitHub Releases](https://github.com/yangxiaopeipei/statbar/releases):

- **Portable ZIP**: `StatBar_<version>_x64-portable.zip` — extract and run `StatBar.exe`.
- **Checksums**: `SHA256SUMS.txt` to verify package integrity.

> **Windows SmartScreen notice**: Because this independent project does not currently purchase a commercial code-signing certificate, Windows SmartScreen may show a warning on first launch. All official builds are compiled directly from public source via [GitHub Actions](https://github.com/yangxiaopeipei/statbar/actions/workflows/release.yml). You can verify `SHA256SUMS.txt` and click **More info → Run anyway**, or build from source below:
>
> ```powershell
> Get-FileHash .\StatBar_0.1.0_x64-portable.zip -Algorithm SHA256
> ```

### Configuration & Data

- Settings and weather cache are stored in `%LOCALAPPDATA%\DockP\` (`settings.json` and `weather.json`). Set `STATBAR_CONFIG_DIR` to isolate configuration in a custom directory.
- Invalid alert rules, diagnostic targets, or popup layouts are handled safely without discarding valid settings, and the original `settings.json` is automatically backed up to `settings.json.bak` before saving repairs.
- For the **AI Usage** module, run the local Magpie gateway on `127.0.0.1:3425` and click refresh in StatBar.

## Building from Source

### Prerequisites

- **Rust** (stable, `x86_64-pc-windows-msvc` target)
- **Visual Studio C++ Build Tools** with **Windows 10/11 SDK** (`rc.exe` for embedding icons and Win32 version resources)

### Build, Test & Package

```powershell
# Run full tests in an isolated temp config directory and create a portable ZIP
.\build.ps1 -Test -Package

# Launch the built executable
.\dist\StatBar.exe
```

Or run Cargo directly:

```powershell
cargo check --locked --all-targets
cargo test --locked -- --include-ignored
cargo build --release --locked
```

> When `-Package` is passed or the default release executable is currently running, `build.ps1` builds into `target\package-build` without terminating your active instance. Exit the running instance from the system tray before replacing `dist\StatBar.exe`.

## Documentation

- [Changelog](CHANGELOG.md)
- [Contributing Guide](CONTRIBUTING.md)
- [Security & Privacy Policy](SECURITY.md)

## License

This project is licensed under the **[MIT + NO CLAUDE License (MITNC-1.0)](LICENSE)** (a source-available license, not an OSI-approved open-source license). Everyone other than Excluded Parties may freely use, modify, distribute, and commercially use the software, while all rights including text-and-data-mining (TDM) rights are reserved against Excluded Parties. See [LICENSE](LICENSE) for full terms.
