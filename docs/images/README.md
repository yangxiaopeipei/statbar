# Screenshots & Demo Assets

本目录存放 [README.md](../../README.md) 与 [README_EN.md](../../README_EN.md) 使用的界面预览图。

## 当前已启用展示图

| 文件名 | 展示内容 | 尺寸 |
| --- | --- | --- |
| `preview-system.png` | CPU（深色）、内存（浅色）、GPU（深色）三联详情预览 | `1845×989` |
| `preview-disk.png` | 物理磁盘读写趋势、卷空间与进程 I/O（深 / 浅色主题对比） | `1260×1260` |
| `preview-power.png` | 本机电源健康度/功耗 + 全部无线外设及单个外设详情 | `1260×1260` |
| `preview-weather.png` | 实时天气、逐小时与五日预报、Direct2D 矢量图标（深 / 浅色对比） | `1260×1180` |
| `preview-ai.png` | AI 订阅额度、Magpie 网关用量与近 7 天趋势（深 / 浅色对比） | `1260×1180` |

## 可选补充实机素材

如需进一步补充实机任务栏或交互动图，放入以下文件并取消 README 中的对应注释即可：

| 文件名 | 展示内容 | 建议尺寸 / 要点 |
| --- | --- | --- |
| `hero-taskbar.png` | Windows 任务栏透明嵌入总览（浅/深色任务栏实拍） | 约 `1280×240`（1.5x–2x DPI） |
| `demo.gif` | 核心交互演示（拖拽排序、滚轮翻页、单击弹窗与实时预览） | 宽度 `960px` 左右，10–15 fps，3–5 MB 内 |

## 重新导出离线示例弹窗图

项目内置了基于脱敏演示数据的离线弹窗渲染测试，会向指定目录导出 20 张深/浅色 BMP 原图：

```powershell
$env:STATBAR_POPUP_DUMP_DIR = "$env:TEMP\statbar-previews"
cargo test --locked dump_popup_visual_previews -- --ignored
```

## 实机截图自查

- 避免露出真实公网 IP、家庭/公司内网网段、Wi-Fi 名称（SSID）、个人账号邮箱或隐私进程路径。
- 如截取网络诊断页，请勿暴露真实出口 IPv4/IPv6，或对敏感字段做马赛克打码。
