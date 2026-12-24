# Changelog

All notable changes to **StatBar** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-24

### Added

- **纯原生 Windows 任务栏监控引擎**：基于 Rust + Win32 + Direct2D / DirectWrite + WinHTTP 构建，无外部运行时与 WebView 依赖；兼容 Windows 11 居中任务栏、左对齐现代任务栏（UI Automation）与经典任务栏（MSAA），支持 Per-Monitor V2 高 DPI、自动分页、滚轮翻页、直接拖拽排序与浅/深色任务栏高对比度适配。
- **系统性能监控（CPU / 内存 / GPU）**：提供 CPU 总量、用户/系统占比、核心负载、实时频率与 ACPI 热区温度；内存占用、系统提交、缓存与非分页池；多显卡独立展示引擎负载、显存与可用硬件遥测，并提供进程排行（3/5/6/8/10 条可选）及快捷右键菜单。
- **物理磁盘与卷监控**：支持总计及单物理盘读写吞吐趋势、活动时间、IOPS、平均响应时间、型号与类型；固定卷展示卷标、文件系统、剩余容量与低空间提醒，点击盘符可直达资源管理器。
- **网络速率与连通性诊断**：实时上传/下载速率与累计流量，支持优先物理网卡或汇总模式；可查看和复制 IPv4/IPv6、网关、DNS、链路及 Wi-Fi 信息；支持默认网关或自定义目标 ICMP 延迟与丢包监测，以及手动触发的 ipify 出口 IPv4/IPv6 查询（离开诊断页自动清除）。
- **实时天气与矢量图标**：接入 Open-Meteo 实时天气、逐小时与五日预报、降水概率、UV 指数、露点与离线缓存；支持中英文/拼音城市搜索，以及 Direct2D 动态/静态矢量天气图标。
- **硬件与外设电量**：支持本机电池电量/健康度/充放电功率与容量（WinRT）、蓝牙外设电量与实时 BLE 连接校验、VXE NordicMouse 1K 与 NuPhy Node 75 HP 等 HID 接收器电量、60 样本电量历史与自定义简称。
- **AI 额度与用量监控**：只读本机 Magpie 网关（`127.0.0.1:3425`）的 `/v1/magpie/quotas` 与 `/v1/magpie/usage`，展示各订阅账号额度、今日/近 7 天 Token、请求数、已计价费用趋势与模型排行。
- **通知与告警系统**：内置低电量提醒与 13 条默认关闭的监控告警规则（覆盖 CPU、内存、GPU、温度、卷剩余空间、网络延迟、网关不可用、AI 额度/恢复重置/每日 Token 与费用），支持独立阈值、持续时间、冷却时间与点击直达详情。
- **原生集中设置与详情自定义**：提供任务栏实时预览、全局字体搜索选择器、5 种图形样式、7 套配色方案、卡片拖拽/键盘排序、应用到全部、撤销、登录自启以及异常配置自动备份保护（`settings.json.bak`）。
- **版本与发布工程**：统一项目版本号为 `0.1.0`（同步嵌入 Win32 `VERSIONINFO` 资源、`app.manifest` 与 HTTP `User-Agent`），新增 GitHub Actions CI 与自动发版流水线。
