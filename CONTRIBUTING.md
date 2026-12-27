# Contributing to StatBar

感谢你关注并为 **StatBar** 做出贡献！无论是反馈 Bug、提出功能建议、完善文档还是提交 Pull Request，都非常欢迎。

## 开发环境要求

本项目面向 Windows 10 / 11 (x64)，本地开发需要：

- **Rust**（stable，`x86_64-pc-windows-msvc` 工具链）
- **Visual Studio C++ Build Tools** 与 **Windows 10/11 SDK**（包含 `rc.exe`，用于编译 `app.rc` 图标与版本信息资源）

## 本地开发流程

```powershell
# 1. Fork 并克隆仓库
git clone https://github.com/yangxiaopeipei/statbar.git
cd statbar

# 2. 编译检查
cargo check --locked --all-targets

# 3. 运行单元测试（建议使用独立临时目录隔离本地配置）
.\build.ps1 -Test
```

如需构建发布版便携包（含 Release 校验与 ZIP 打包）：

```powershell
.\build.ps1 -Test -Package
```

> 若本机已有 `dist\StatBar.exe` 正在运行，请先从系统托盘退出旧实例，再运行 `build.ps1` 替换产物。

## 项目结构速览

- `src/main.rs`：程序入口、消息循环、托盘与窗口生命周期协调。
- `src/config.rs`、`src/config/`：配置模型、持久化、向后兼容迁移与安全备份。
- `src/monitor/` 负责 CPU、内存、GPU、进程排行、物理磁盘和卷、网卡信息、服务响应时间及公网 IP 查询。
- `src/weather/`：Open-Meteo 天气拉取、城市搜索与 Direct2D 矢量天气图标绘制。
- `src/power/`：本机电池（WinRT）、蓝牙 BLE 外设与 2.4G/USB HID 接收器电量采集。
- `src/ai/`：本机 Magpie 网关只读额度与用量接口接入。
- `src/update/` 负责检查 GitHub Releases、校验便携包、替换程序与重启。
- `src/alerts.rs`：告警规则评估、冷却/持续时间状态机与通知触发。
- `src/ui/`：任务栏嵌入条、详情弹窗、设置窗口、Direct2D 仪表与托盘菜单。
- `build.rs`、`app.rc`、`app.manifest`：Windows 清单（Per-Monitor V2 DPI）、图标与 `VERSIONINFO` 资源嵌入。

## 提交与发版规范

- 请基于 `main` 分支新建特性或修复分支，每个 PR 尽量聚焦单一改动。
- 涉及采样解析、配置校验、告警状态机或 UI 布局的核心逻辑，请同步补充 Rust 单元测试（`#[test]`）。
- 提交 PR 前请确认以下检查全部通过：
  - `cargo check --locked --all-targets`
  - `.\build.ps1 -Test`（完整测试会使用独立的 `STATBAR_CONFIG_DIR` 和 `STATBAR_POPUP_DUMP_DIR`）
  - `cargo clippy --locked --all-targets`
- 如需升级版本号，请确保以下位置保持一致：
  - `Cargo.toml`（并更新 `Cargo.lock`）
  - `app.manifest`（`assemblyIdentity version="X.Y.Z.0"`）和 `app.rc` 中的备用版本号
  - `CHANGELOG.md`（包含对应的 `## [X.Y.Z]` 变更说明）

## 许可协议

本项目基于 [MIT + NO CLAUDE License (MITNC-1.0)](LICENSE) 发布。你提交的贡献将遵循相同协议。
