<div align="center">

# StatBar

**轻量级 Windows 原生任务栏实时监控工具**

基于 **Rust + Win32 + Direct2D / DirectWrite + WinHTTP** 纯原生构建。<br/>
无外部运行时、无 WebView、单文件便携运行，直接透明嵌入 Windows 任务栏。

[![CI](https://github.com/yangxiaopeipei/statbar/actions/workflows/ci.yml/badge.svg)](https://github.com/yangxiaopeipei/statbar/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/yangxiaopeipei/statbar?include_prereleases&label=Release)](https://github.com/yangxiaopeipei/statbar/releases)
[![License: MITNC-1.1](https://img.shields.io/badge/License-MITNC--1.1-red.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11%20x64-0078D6.svg)](#下载与使用)

简体中文 | [English](README_EN.md)

</div>

---

## 界面预览

<div align="center">
  <img src="docs/images/preview-system.png" alt="StatBar 系统监控详情（CPU / 内存 / GPU）" width="840" />
</div>

| 物理磁盘与卷监控（深 / 浅色主题） | 电池与无线外设电量 |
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
| **磁盘监控** | 任务栏优先显示系统卷的已用空间比例，系统卷不可读时使用首个可读卷。详情支持汇总与单物理盘读写吞吐趋势、活动时间、IOPS、平均响应时间、盘型与型号；固定卷展示卷标、文件系统、剩余容量与低空间提醒，点击盘符直达资源管理器 |
| **网络与诊断** | 实时上传/下载速率与累计流量（可选优先物理网卡或汇总全部网卡）；自动过滤系统隐藏网卡与失效地址，按分段标签切换查看并整行点击复制 IPv4/IPv6、网关、DNS、链路及 Wi-Fi 信息（默认折叠未连接网卡与冗余地址）；支持按需检测预设服务和自定义网址的 HTTP/HTTPS 响应时间，以及对比绕过系统代理查询的直连 IP（优先 IPv4）与按系统设置查询的出口 IPv4/IPv6。打开网络诊断时查询一次，关闭即清除；仅显示查询结果自带的归属地与运营商，不另行提交直连 IP |
| **实时天气** | 接入 Open-Meteo 实时天气、逐小时预报、五日预报与降水概率、UV 指数、露点与离线缓存；支持中英文/拼音城市搜索与 Direct2D 矢量动态/静态天气图标 |
| **电池与外设** | 同一弹窗显示本机电池和在线外设电量。点击设备行可展开详情，点击任务栏上的外设可直接展开该设备。电脑显示充放电状态、使用历史、健康度、实时功率和容量。外设支持自定义简称、自动去重、离线隐藏、蓝牙电量与实时 BLE 连接校验，以及 VXE NordicMouse 1K、NuPhy Node 75 HP 等 2.4G/USB HID 接收器的电量读取。 |
| **AI 额度与用量** | 只读本机 Magpie 网关（`127.0.0.1:3425`）的 `/v1/magpie/quotas` 与 `/v1/magpie/usage`，自动过滤无有效额度或报错的订阅。按当前订阅查看额度、Token、费用、请求、速度、走势和模型用量，也可选择「全部服务」查看汇总。不读取凭据、不切换登录账号、不扫描会话日志 |
| **通知与告警** | 内置低电量提醒及 12 条可按需启用的监控规则（CPU、内存、GPU、温度、卷剩余空间、Magpie 网关不可用、AI 短/长周期额度、额度恢复/重置、每日 Token 与已计价费用），各规则独立配置阈值、持续时间与冷却时间 |
| **详情弹窗与原生设置** | 卡片顺序支持拖拽与 `Ctrl+↑/↓` 调整；进程排行可选 3/5/6/8/10 条并支持右键或 `Shift+F10` 快捷复制与打开位置；集中设置窗口提供任务栏实时预览、全局字体搜索选择器、5 种图形样式、3 套配色方案、撤销与登录自启 |
| **应用内更新** | 默认每天静默检查 GitHub Releases（设置中可关闭、可选包含预发布版、支持忽略指定版本）；下载官方便携包后强制按 `SHA256SUMS.txt` 校验 SHA-256、验证 x64 PE 并安全替换重启，目录只读时提供手动下载入口 |

## 下载与使用

系统要求：**Windows 10 / 11 (x64)**，无需安装任何运行时依赖，无需管理员权限。

前往 [GitHub Releases](https://github.com/yangxiaopeipei/statbar/releases) 下载最新版本：

- **便携版**：`StatBar_<version>_x64-portable.zip`，解压后直接运行 `StatBar.exe`。
- **校验文件**：`SHA256SUMS.txt`，可用于核验压缩包完整性。

> **Windows SmartScreen 提示**：由于本项目暂未购买商业代码签名证书，首次运行可执行文件时 Windows 可能提示「Windows 已保护你的电脑」。所有正式发行包均由本仓库 [GitHub Actions](https://github.com/yangxiaopeipei/statbar/actions/workflows/release.yml) 从公开源码自动编译，你可以核对 `SHA256SUMS.txt` 后选择「更多信息 → 仍要运行」，或直接按下方步骤从源码自行编译：
>
> ```powershell
> Get-FileHash .\StatBar_0.1.2_x64-portable.zip -Algorithm SHA256
> ```

### 常用交互

- **配色**可在「通用设置 → 配色方案」切换：多彩（默认）、单色。多彩使用 7 个互不重叠的基础色区分各指标（网络红上传/蓝下载、CPU 橙、内存紫、GPU 金黄、磁盘樱花粉、电池绿），任务栏指标名称与进度图同色，网速数字跟随方向箭头颜色，详情页次色采用本项深浅同色双阶；单色为全界面无彩色黑白灰方案，依靠明暗层次区分图表数据。切换方案不改变底色或手动指定的单项颜色。任务栏按 Windows 任务栏明暗自动适配，详情和设置跟随「界面主题」。
- **趋势图**可在 CPU、内存、GPU、磁盘和网络详情中分别选择近 30 秒、1 分钟、5 分钟、15 分钟、30 分钟或 1 小时。默认显示近 5 分钟，重启后会恢复近期记录。柱宽从第一条记录起保持不变，新柱从右侧进入，旧柱向左移动，未采样时留空。关闭 Windows 动画后直接更新。CPU、内存和 GPU 显示区间均值，网络和磁盘分别显示两个方向的区间峰值。
- **GPU 详情**可在左上角切换显卡，菜单同时显示各卡负载。
- **AI 详情**从任务栏额度打开时会选中对应的订阅。左上角可切换账号或查看「全部服务」。网关未提供账号标识时标注「服务商合计」。统计仅覆盖 Magpie 记录的用量，任务栏的备用 Token 读数和每日用量告警始终按全部服务统计。
- 点击「活动走势」左侧切换指标，右侧选择今天、7 天、30 天或累计。没有用量时可在「Token 用量」标题右侧切换周期。
- **任务栏点击**：单击任意指标打开对应详情弹窗；右键指标可快速进入详情、定位该项设置或隐藏指标。
- **任务栏排序与翻页**：按住指标左右拖拽即可调整顺序；空间不足时自动分页，鼠标滚轮或托盘菜单可切换页面。
- **系统托盘**：单击或右键托盘图标打开设置、AI 详情、电池与外设、手动刷新、检查更新、配置目录或退出程序。

### 配置与数据目录

- 默认配置目录为 `%LOCALAPPDATA%\StatBar\`，保存设置 `settings.json`、天气缓存 `weather.json`、性能趋势 `history.json` 和更新检查状态 `update.json`。可通过环境变量 `STATBAR_CONFIG_DIR` 指定独立配置目录。自 v0.1.1 起，程序不再读取旧版的默认目录。
- 若检测到告警参数、服务地址或弹窗卡片布局异常，StatBar 会保留可用设置并暂停不安全告警；首次保存修复值前会自动将原配置备份为 `settings.json.bak`（重名自动递增编号）。
- 如需启用 **AI 用量** 模块，请在本地启动 Magpie 网关（`127.0.0.1:3425`）并登录所需订阅后，在 StatBar「AI 服务」中点击刷新。
- 在「设置 → 网络 → 服务状态」中可分别开启 Google、GitHub、ChatGPT、Claude、Gemini、哔哩哔哩、百度、淘宝和京东。打开含「网络诊断」卡片的网络详情时检测一次，点击「刷新」可重测。
- 「自动测速间隔」默认关闭，可选 10 秒、30 秒、1 分钟或 5 分钟。仅在网络详情打开且「网络诊断」卡片启用时定期检测已启用的服务。关闭详情后停止。公网 IP 查询独立运行。
- 在「服务状态」点「添加服务」可保存最多 10 个自定义测速地址。输入域名或 IP 时默认使用 HTTPS，也可指定端口和路径，如 `http://router.example:8080/status`。新地址默认启用，可单独开关，点「编辑」可修改或移除。结果显示收到 HTTP 响应头的耗时。
- 添加或编辑地址时可填「显示名称」，例如“家庭路由器”。名称最多 64 个字符，留空时网络详情显示地址。改名不影响测速目标和开关状态。
- 拖动服务行左侧的六点手柄可混排预设服务和自定义地址，也可以聚焦开关后按 `Ctrl+↑` 或 `Ctrl+↓`。网络详情按保存的顺序显示启用项，暂时停用的服务会保留原位置。服务图标内置在程序中，无需联网获取。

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
cargo test --locked
cargo build --release --locked
```

> 使用 `.\build.ps1 -Package` 或默认 Release 产物正在运行时，构建脚本会自动切换至独立的 `target\package-build` 目录，不会强行终止当前运行实例；若需替换为新版，请先从系统托盘退出旧实例。

## 相关文档

- [更新日志 (CHANGELOG.md)](CHANGELOG.md)
- [贡献指南 (CONTRIBUTING.md)](CONTRIBUTING.md)
- [隐私与安全说明 (SECURITY.md)](SECURITY.md)

## 许可协议

本项目采用 **[MIT + No Capture License (MITNC-1.1)](LICENSE)**，属于源代码可用协议，不符合 OSI 的开源定义。`NC` 指 No Capture，并非禁止商用。除协议界定的排除方外，个人和企业均可按协议免费使用、修改、分发、再许可和销售本软件。

第 2 条按行为而非公司名称界定排除方，涵盖使用公开的第三方作品训练 AI 模型后，对合法研究或前沿模型访问施加不对等限制的情形。具体范围、例外及文本与数据挖掘（TDM）权利详见 [LICENSE](LICENSE)。
