# Security Policy

## 本地数据、隐私与安全说明

**StatBar** 是一款本地优先（Local-First）的纯原生 Windows 任务栏监控工具，不包含广告、统计埋点或云同步：

- **运行权限**：清单声明 `asInvoker`（`uiAccess="false"`），默认以普通用户权限运行，不申请管理员提权。
- **本地存储**：配置与天气离线缓存保存在 `%LOCALAPPDATA%\DockP\`（`settings.json` 与 `weather.json`），可通过环境变量 `STATBAR_CONFIG_DIR` 隔离目录。异常配置在首次写入修复值前会自动备份为 `settings.json.bak`；若原文件不可读或备份失败，不会覆盖原件。
- **网络访问边界**：
  - **天气**：向 Open-Meteo（`api.open-meteo.com`、`geocoding-api.open-meteo.com`）请求城市地理编码与天气预报数据。
  - **网络诊断**：默认仅向本机默认网关发送 ICMP Ping；只有当用户配置了额外诊断目标时才探测对应主机；只有当用户手动点击公网 IP 查询时才向 `api.ipify.org` / `api6.ipify.org` 发起请求，且离开诊断页面后立即清除结果。
  - **AI 用量**：仅以只读方式请求本机回环地址 `http://127.0.0.1:3425` 上的 Magpie 网关 `/v1/magpie/quotas` 与 `/v1/magpie/usage`（明确绕过系统代理）。StatBar 不读取任何登录凭据、不切换账号，也不扫描本地会话日志。
- **系统与外设遥测**：仅通过标准 Windows Win32 / PDH / WinRT / HID API 以只读方式读取硬件状态，不会修改系统注册表中的非自启项（登录自启仅读写当前用户 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 下的 StatBar 条目）。

## 报告安全漏洞

如果你发现了安全漏洞（例如路径穿越、命令/链接注入、配置备份绕过、权限异常或敏感信息泄露等），请**不要**直接在公开 Issue 中披露利用细节。

请通过以下方式私下反馈：

- 优先使用 GitHub 仓库的 **Security → Advisories → Report a vulnerability**（[私密漏洞报告入口](https://github.com/yangxiaopeipei/statbar/security/advisories/new)）。
- 如果该入口暂未开启，可先提交一个不含具体利用细节的 Issue 联系维护者获取私密沟通渠道。

我们会在确认问题后尽快排查、发布修复版本并致谢报告者。
