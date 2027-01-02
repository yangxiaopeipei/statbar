<div align="center">

# StatBar

**Lightweight native Windows taskbar monitor**

Built in pure **Rust + Win32 + Direct2D / DirectWrite + WinHTTP**.<br/>
No external runtime, no WebView, single portable executable transparently embedded into the Windows taskbar.

[![CI](https://github.com/yangxiaopeipei/statbar/actions/workflows/ci.yml/badge.svg)](https://github.com/yangxiaopeipei/statbar/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/yangxiaopeipei/statbar?include_prereleases&label=Release)](https://github.com/yangxiaopeipei/statbar/releases)
[![License: MITNC-1.1](https://img.shields.io/badge/License-MITNC--1.1-red.svg)](LICENSE)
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
| **Disks** | The taskbar shows the percentage of space used on the system volume, falling back to the first readable volume. Details include aggregate and per-physical-disk read/write throughput, active time, IOPS, average response time, model, and media type; fixed volumes with labels, filesystem, free space alerts, and click-to-open in Explorer |
| **Network & Diagnostics** | Real-time upload/download throughput and totals (preferred physical adapter or aggregate); filters hidden OS adapters and stale addresses, with segmented adapter tabs and single-click row copy for IPv4/IPv6, gateway, DNS, link speed, and Wi-Fi info (collapsing disconnected NICs and extra addresses by default); HTTP/HTTPS response times for selected services and custom URLs; compares a direct lookup (system proxy bypassed, IPv4 preferred) with IPv4/IPv6 egress lookups using system settings. Queries run once when diagnostics open and results are cleared on close. Location and ISP details come only from the lookup responses; the direct IP is not submitted for a separate lookup. |
| **Weather** | Real-time Open-Meteo conditions, hourly & 5-day forecast with precipitation probability, UV index, dew point, offline caching, city search (Chinese/Pinyin/English), and Direct2D vector animated/static weather icons |
| **Battery & Peripherals** | See the PC battery and connected peripherals in one popup. Click a device row or its taskbar indicator to expand its details. The popup shows the PC's charge status, usage history, battery health, live wattage, and capacity. Duplicate entries are merged, offline devices are hidden, and you can set custom short labels. Peripheral battery readings support Bluetooth with live BLE connection checks and select 2.4 GHz/USB HID receivers, including VXE NordicMouse 1K and NuPhy Node 75 HP. |
| **AI Quotas & Usage** | Reads the local Magpie gateway (`127.0.0.1:3425`, `/v1/magpie/quotas` and `/v1/magpie/usage`) and skips empty or failed subscriptions. View quotas, tokens, costs, requests, speed, trends and model usage for the selected subscription or all services. StatBar never reads credentials, changes the signed-in account or scans session logs. |
| **Alerts & Notifications** | Low-battery alerts plus 12 opt-in alert rules (CPU, memory, GPU, temperature, low volume space, Magpie gateway unavailable, AI short/long window quota, quota recovery/reset, daily tokens, and metered cost) with independent thresholds, sustain durations, and cooldowns |
| **Detail Popups & Settings** | Drag or use `Ctrl+Up/Down` to reorder detail cards; top process list (3/5/6/8/10 rows) with context-menu quick actions (`Shift+F10` / right-click); centralized native settings window with live taskbar preview, DirectWrite font picker, 5 gauge styles, 3 color palettes, undo, and start-on-login |
| **In-App Updates** | Daily silent GitHub Releases check (toggleable in Settings, optional pre-release channel, and per-version skip); verifies official portable ZIP against `SHA256SUMS.txt` (SHA-256 + CRC-32 + x64 PE check) before safely replacing and restarting, with a manual download link for read-only folders |

## Download & Usage

System requirements: **Windows 10 / 11 (x64)**. No external runtime or administrator privileges required.

Download the latest release from [GitHub Releases](https://github.com/yangxiaopeipei/statbar/releases):

- **Portable ZIP**: `StatBar_<version>_x64-portable.zip` — extract and run `StatBar.exe`.
- **Checksums**: `SHA256SUMS.txt` to verify package integrity.

> **Windows SmartScreen notice**: Because this independent project does not currently purchase a commercial code-signing certificate, Windows SmartScreen may show a warning on first launch. All official builds are compiled directly from public source via [GitHub Actions](https://github.com/yangxiaopeipei/statbar/actions/workflows/release.yml). You can verify `SHA256SUMS.txt` and click **More info → Run anyway**, or build from source below:
>
> ```powershell
> Get-FileHash .\StatBar_0.1.2_x64-portable.zip -Algorithm SHA256
> ```

### Configuration & Data

- Under **General Settings → Color scheme**, choose Colorful (default) or Monochrome. Colorful assigns seven distinct chromatic basic colors across taskbar categories (red upload / blue download, orange CPU, purple memory, bright gold GPU, pink disk, green battery) with matching taskbar labels and same-hue two-tone secondary chart tones; Monochrome removes chromatic accents across the UI and uses luminance contrast to separate chart series. Switching palettes preserves backgrounds and manual per-item colors. Taskbar colors follow the Windows taskbar light or dark setting independently of the app theme.
- StatBar stores settings, weather data, performance history, and update status in `%LOCALAPPDATA%\StatBar\` (`settings.json`, `weather.json`, `history.json`, and `update.json`). Set `STATBAR_CONFIG_DIR` to use a different directory. Starting with v0.1.1, StatBar does not import data from the previous default directory.
- Choose a separate time range for each CPU, memory, GPU, disk, and network chart. Options are 30 seconds, 1 minute, 5 minutes (default), 15 minutes, 30 minutes, and 1 hour. Recent data is restored on restart. Bars keep a fixed width from the first sample. New bars enter from the right as older bars slide left, leaving gaps where no samples were collected. With Windows animations off, charts update immediately. CPU, memory and GPU bars show averages; disk and network bars show peaks for each direction.
- In GPU details, select the adapter at the top left. The menu shows each adapter’s live load.
- Clicking a taskbar quota opens the corresponding subscription. Use the top-left menu to switch accounts or view all services. If Magpie supplies no account identifier, StatBar labels the values as provider totals. Only usage recorded by Magpie is included. Daily alerts and the fallback taskbar token count always use totals across all services.
- In the activity chart header, choose the metric on the left and the period (today, 7 days, 30 days or all time) on the right. For an empty period, use the period selector in the token usage header.
- Invalid alert rules, service URLs, or popup layouts are handled safely without discarding valid settings, and the original `settings.json` is automatically backed up to `settings.json.bak` before saving repairs.
- For the **AI Usage** module, run the local Magpie gateway on `127.0.0.1:3425` and click refresh in StatBar.
- In **Settings → Network → Service status**, enable individual checks for Google, GitHub, ChatGPT, Claude, Gemini, Bilibili, Baidu, Taobao, and JD.com. Opening Network details with the diagnostics card visible checks each enabled service once. Select **Refresh** to repeat.
- Automatic service checks are off by default. Select a 10-second, 30-second, 1-minute, or 5-minute interval to repeat checks while Network details is open with the diagnostics card enabled. Closing the popup stops the checks. Public IP lookups run independently.
- Under **Service status**, select **Add service** to save up to 10 custom destinations. A host or IP defaults to HTTPS. A full URL can specify a port and path, such as `http://router.example:8080/status`. New entries are enabled immediately. Use the switch to pause checks or **Edit** to change or remove an address. The measurement ends when the HTTP response headers arrive.
- When adding or editing an address, you can set a **Display name** of up to 64 characters. Leave it blank to show the address in Network details. Renaming a destination preserves its URL and enabled state.
- Drag the six-dot handle beside a service or focus its switch and press `Ctrl+↑` or `Ctrl+↓` to reorder presets and custom addresses together. Network details show enabled services in the saved order. Disabled entries keep their positions. Service icons are built in and work offline.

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
cargo test --locked
cargo build --release --locked
```

> When `-Package` is passed or the default release executable is currently running, `build.ps1` builds into `target\package-build` without terminating your active instance. Exit the running instance from the system tray before replacing `dist\StatBar.exe`.

## Documentation

- [Changelog](CHANGELOG.md)
- [Contributing Guide](CONTRIBUTING.md)
- [Security & Privacy Policy](SECURITY.md)

## License

StatBar uses the **[MIT + No Capture License (MITNC-1.1)](LICENSE)**, a source-available license that is not OSI-approved. `NC` means No Capture, not NonCommercial. Subject to the license terms, anyone other than an Excluded Party may use, modify, distribute, sublicense, and sell the software without paying license fees.

Section 2 defines Excluded Parties by conduct rather than by company name. It covers certain groups that train AI models on publicly available third-party works and then impose asymmetric restrictions on lawful research or access to frontier models. See [LICENSE](LICENSE) for the full scope, exceptions, and text and data mining (TDM) rights.
