<div align="center">

# StatBar

**轻量级 Windows 原生任务栏实时监控工具**

基于 **Rust + Win32 + Direct2D / DirectWrite + WinHTTP** 纯原生构建。<br/>
无外部运行时、无 WebView、单文件便携运行，直接透明嵌入 Windows 任务栏。

[![CI](https://github.com/yangxiaopeipei/statbar/actions/workflows/ci.yml/badge.svg)](https://github.com/yangxiaopeipei/statbar/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/yangxiaopeipei/statbar?include_prereleases&label=Release)](https://github.com/yangxiaopeipei/statbar/releases)
[![License: MITNC-1.0](https://img.shields.io/badge/License-MITNC--1.0-red.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D6.svg)](#下载与使用)

简体中文 | [English](README_EN.md)

</div>

---

## 界面预览

<div align="center">
  <img src="docs/images/preview-system.png" alt="StatBar 系统监控详情（CPU / 内存 / GPU）" width="840" />
</div>

| 物理磁盘与卷监控（深 / 浅色主题） | 电脑电源与无线外设电量 |
| :---: | :---: |
| ![物理磁盘与卷监控](docs/images/preview-disk.png) | ![电源与外设电量](docs/images/preview-power.png) |

| 实时天气与 Direct2D 矢量图标 | AI 额度与 Magpie 网关用量 |
| :---: | :---: |
| ![实时天气与矢量图标](docs/images/preview-weather.png) | ![AI 额度与用量](docs/images/preview-ai.png) |

<!--
如需补充实机任务栏截图或交互 GIF，放入 docs/images/（详见 docs/images/README.md）后取消本段注释即可：

<div align="center">
  <img src="docs/images/hero-taskbar.png" alt="StatBar 任务栏嵌入效果" width="840" />
</div>

<br/>

<div align="center">
  <img src="docs/images/demo.gif" alt="StatBar 交互演示" width="760" />
</div>
-->

## 核心特性

| 模块 | 说明 |
| --- | --- |
| **任务栏透明嵌入** | 兼容 Windows 11 居中任务栏、左对齐现代任务栏（UI Automation）与经典任务栏（MSAA）；支持 Per-Monitor V2 高 DPI、自动分页、滚轮翻页、任务栏直接拖拽排序，以及浅/深色任务栏高对比度自适应 |
| **CPU / 内存 / GPU** | CPU 总占用、用户/系统占比、单核负载、实时频率与 ACPI 热区温度（非核心二极管温度）；内存占用、系统提交、缓存与非分页池；多显卡独立展示引擎负载、显存与可用硬件遥测，不用主卡数值填补其他卡缺失项 |
| **磁盘监控** | 支持汇总与单物理盘读写吞吐趋势、活动时间、IOPS、平均响应时间、盘型与型号；固定卷展示卷标、文件系统、剩余容量与低空间提醒，点击盘符直达资源管理器 |
| **网络与诊断** | 实时上传/下载速率与累计流量（可选优先物理网卡或汇总符合条件的网卡）；查看与复制 IPv4/IPv6、网关、DNS、链路及可用 Wi-Fi 信息；支持默认网关或自定义目标 ICMP 延迟与丢包监测，以及手动触发的 ipify 出口 IP 查询（离开诊断页自动清除） |
| **实时天气** | 接入 Open-Meteo 实时天气、逐小时预报、五日预报与降水概率、UV 指数、露点与离线缓存；支持中英文/拼音城市搜索与 Direct2D 矢量动态/静态天气图标 |
| **硬件电量** | 本机电池电量/健康度/充放电功率与容量（WinRT `Battery.AggregateBattery`）、蓝牙外设电量与实时 BLE 连接状态校验、特定 2.4G/USB HID 接收器（如 VXE NordicMouse 1K、NuPhy Node 75 HP）电量、60 样本电量历史与自定义简称 |
| **AI 额度与用量** | 只读本机 Magpie 网关（`127.0.0.1:3425`）的 `/v1/magpie/quotas` 与 `/v1/magpie/usage`，同页展示账号剩余额度、今日与近 7 天 Token/请求数/已计价费用趋势及模型排行；不读取凭据、不切换账号、不扫描会话日志 |
| **通知与告警** | 内置低电量提醒及 13 条可按需启用的监控规则（CPU、内存、GPU、温度、卷剩余空间、网络延迟、网关不可用、AI 短/长周期额度、额度恢复/重置、每日 Token 与已计价费用），各规则独立配置阈值、持续时间与冷却时间 |
| **详情弹窗与原生设置** | 卡片顺序支持拖拽与 `Ctrl+↑/↓` 调整；进程排行可选 3/5/6/8/10 条并支持右键或 `Shift+F10` 快捷复制与打开位置；集中设置窗口提供任务栏实时预览、全局字体搜索选择器、5 种图形样式、7 套配色方案、撤销与登录自启 |

## 下载与使用

系统要求：**Windows 10 / 11 (x64)**，无需安装任何运行时依赖，无需管理员权限。

前往 [GitHub Releases](https://github.com/yangxiaopeipei/statbar/releases) 下载最新版本：

- **便携版**：`StatBar_<version>_x64-portable.zip`，解压后直接运行 `StatBar.exe`。
- **校验文件**：`SHA256SUMS.txt`，可用于核验压缩包完整性。

> **Windows SmartScreen 提示**：由于个人开源项目暂未购买商业代码签名证书，首次运行可执行文件时 Windows 可能提示「Windows 已保护你的电脑」。所有正式发行包均由本仓库 [GitHub Actions](https://github.com/yangxiaopeipei/statbar/actions/workflows/release.yml) 从公开源码自动编译，你可以核对 `SHA256SUMS.txt` 后选择「更多信息 → 仍要运行」，或直接按下方步骤从源码自行编译：
>
> ```powershell
> Get-FileHash .\StatBar_0.1.0_x64-portable.zip -Algorithm SHA256
> ```

### 常用交互

- **任务栏点击**：单击任意指标打开对应详情弹窗；右键指标可快速进入详情、定位该项设置或隐藏指标。
- **任务栏排序与翻页**：按住指标左右拖拽即可调整顺序；空间不足时自动分页，鼠标滚轮或托盘菜单可切换页面。
- **系统托盘**：单击或右键托盘图标打开设置、AI 详情、设备电量、手动刷新、配置目录或退出程序。

### 配置与数据目录

- 默认配置目录为 `%LOCALAPPDATA%\DockP\`（包含 `settings.json` 与 `weather.json`），可通过环境变量 `STATBAR_CONFIG_DIR` 指定独立配置目录。
- 若检测到告警参数、诊断目标或弹窗卡片布局异常，StatBar 会保留可用设置并暂停不安全告警；首次保存修复值前会自动将原配置备份为 `settings.json.bak`（重名自动递增编号）。
- 如需启用 **AI 用量** 模块，请在本地启动 Magpie 网关（`127.0.0.1:3425`）并登录所需订阅后，在 StatBar「AI 服务」中点击刷新。

## 从源码构建

### 环境要求

- **Rust**（stable，`x86_64-pc-windows-msvc` 工具链）
- **Visual Studio C++ Build Tools** 与 **Windows 10/11 SDK**（包含 `rc.exe`，用于嵌入图标与版本资源）

### 构建、测试与打包

```powershell
# 运行完整测试（自动使用临时隔离配置目录）并构建便携版 ZIP
.\build.ps1 -Test -Package

# 直接运行产物
.\dist\StatBar.exe
```

也可直接使用 Cargo 命令：

```powershell
cargo check --locked --all-targets
cargo test --locked -- --include-ignored
cargo build --release --locked
```

> 使用 `.\build.ps1 -Package` 或默认 Release 产物正在运行时，构建脚本会自动切换至独立的 `target\package-build` 目录，不会强行终止当前运行实例；若需替换为新版，请先从系统托盘退出旧实例。

## 相关文档

- [更新日志 (CHANGELOG.md)](CHANGELOG.md)
- [贡献指南 (CONTRIBUTING.md)](CONTRIBUTING.md)
- [隐私与安全说明 (SECURITY.md)](SECURITY.md)

## 许可协议

本项目采用 **[MIT + NO CLAUDE License (MITNC-1.0)](LICENSE)** 协议发布（源代码可用协议，非 OSI 定义的开源协议）。非排除方（包括个人、企业与商业用途）可免费使用、修改、分发与再许可，但对排除方保留一切权利与文本数据挖掘（TDM）权利。详见 [LICENSE](LICENSE)。
