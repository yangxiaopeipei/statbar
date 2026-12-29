# Security Policy

## 本地数据、隐私与安全说明

**StatBar** 是一款本地优先（Local-First）的纯原生 Windows 任务栏监控工具，不包含广告、统计埋点或云同步：

- **运行权限**：清单声明 `asInvoker`（`uiAccess="false"`），默认以普通用户权限运行，不申请管理员提权。
- **本地存储**使用 `%LOCALAPPDATA%\StatBar\`，可通过环境变量 `STATBAR_CONFIG_DIR` 指定独立目录。该目录保存设置 `settings.json`、天气缓存 `weather.json` 和更新检查状态 `update.json`。性能历史 `history.json` 包含带时间戳的 CPU、内存、GPU、磁盘和网速采样，以及 GPU 和磁盘标识。异常配置在首次写入修复值前会自动备份为 `settings.json.bak`。若原文件不可读或备份失败，不会覆盖原件。
- **网络访问边界**：
  - **天气**：向 Open-Meteo（`api.open-meteo.com`、`geocoding-api.open-meteo.com`）请求城市地理编码与天气预报数据。
  - **公网 IP 查询**在打开网络详情且「网络诊断」卡片可见时执行一次，也可手动重新查询。「直连」查询绕过 Windows 系统代理请求 `myip.ipip.net/json`，未取得 IPv4 时再尝试 `ddns.oray.com/checkip`。「出口」查询遵循系统设置，分别请求 `api-ipv4.ip.sb/geoip` 和 `api-ipv6.ip.sb/geoip`，失败时回退至 `api.ipify.org` 和 `api6.ipify.org`。标签表示查询方式，不代表流量一定经过或绕过 VPN、TUN 或代理。归属地仅取自同一 IP 的查询结果，不将直连 IP 另行发送给归属地服务。关闭详情或隐藏卡片后清除结果。
  - **服务状态**的预设站点默认关闭，使用 HTTPS。预设为 `www.google.com`、`github.com`、`chatgpt.com`、`claude.ai`、`gemini.google.com`、`www.bilibili.com`、`www.baidu.com`、`www.taobao.com` 和 `www.jd.com`。
  - **自定义地址**保存在本机 `settings.json`，添加后默认启用。地址默认使用 HTTPS，显式输入 `http://` 时使用明文 HTTP。不接受含账号密码、查询参数或片段的地址。请勿在路径中放入密钥等敏感信息。
  - 「网络诊断」卡片可见时，打开网络详情、启用或更改测速地址、手动刷新会触发对应的 HEAD 请求。自动测速默认关闭，选择间隔后会按设定周期重复请求已启用的服务。服务检测遵循系统代理设置，不跟随重定向，不读取网页正文。关闭详情或隐藏卡片后停止定时请求并清除结果。
  - **AI 用量**：仅以只读方式请求本机回环地址 `http://127.0.0.1:3425` 上的 Magpie 网关 `/v1/magpie/quotas` 与 `/v1/magpie/usage`，绕过系统代理且不跟随重定向。按订阅查询时，StatBar 将网关返回的服务商和账号标识作为筛选参数发回本机网关，不读取登录凭据、不切换登录账号，也不扫描本地会话日志。
  - **软件更新**：默认每天通过 HTTPS 请求一次 GitHub Releases API（`api.github.com/repos/yangxiaopeipei/statbar/releases`），可在「通用设置 → 软件更新」中关闭自动检查或选择是否包含预发布版。应用内更新仅允许从 `github.com` / `*.githubusercontent.com` 通过 HTTPS（禁止 HTTPS→HTTP 降级）下载官方便携版压缩包与 `SHA256SUMS.txt`，强制校验 SHA-256、ZIP CRC-32 与 x64 PE 文件头后再同目录安全替换并重启；若安装目录不可写或缺少校验文件，提供前往官方 Releases 页面的手动下载入口。
- **系统与外设遥测**：仅通过标准 Windows Win32 / PDH / WinRT / HID API 以只读方式读取硬件状态，不会修改系统注册表中的非自启项（登录自启仅读写当前用户 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 下的 StatBar 条目）。

## 报告安全漏洞

如果你发现了安全漏洞（例如路径穿越、命令/链接注入、配置备份绕过、权限异常或敏感信息泄露等），请**不要**直接在公开 Issue 中披露利用细节。

请通过以下方式私下反馈：

- 优先使用 GitHub 仓库的 **Security → Advisories → Report a vulnerability**（[私密漏洞报告入口](https://github.com/yangxiaopeipei/statbar/security/advisories/new)）。
- 如果该入口暂未开启，可先提交一个不含具体利用细节的 Issue 联系维护者获取私密沟通渠道。

我们会在确认问题后尽快排查、发布修复版本并致谢报告者。
