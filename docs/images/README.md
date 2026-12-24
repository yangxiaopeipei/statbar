# Screenshots & Demo Assets

将界面截图或 GIF 演示放到本目录后，取消 [README.md](../../README.md) 与 [README_EN.md](../../README_EN.md) 中「界面预览 / Screenshots」区块的 HTML 注释即可在 GitHub 主页生效。

## 推荐素材清单

| 文件名 | 展示内容 | 建议尺寸 / 截取要点 |
| --- | --- | --- |
| `hero-taskbar.png` | Windows 任务栏透明嵌入总览（展示多指标实时数值与圆环/柱状/文字样式，可拼合浅/深色任务栏对比） | 约 `1280×240`（1.5x–2x DPI 截取，保留清晰任务栏上下文） |
| `demo.gif` | 核心交互动效演示（任务栏拖拽排序 / 滚轮翻页 → 单击指标展开详情弹窗 → 设置窗口实时预览） | 宽度 `960px` 左右，10–15 fps，体积控制在 3–5 MB 内 |
| `popup-system.png` | CPU / 内存 / GPU / 磁盘详情弹窗（含双曲线趋势图、核心或显存分布与进程排行） | 约 `960×720` |
| `popup-network.png` | 网络速率详情与 ICMP 延迟/丢包诊断卡片 | 约 `960×720` |
| `popup-weather-power.png` | 实时天气五日预报矢量图标，或本机电池/蓝牙外设电量详情弹窗 | 约 `960×720` |
| `popup-ai-settings.png` | 原生集中设置窗口（含顶部任务栏实时预览、外观样式与色板）或 Magpie AI 用量详情 | 约 `1100×720` |

## 快速生成示例弹窗参考图（可选）

项目内置了基于演示数据的离线弹窗渲染测试，可直接导出各页面预览 PNG 到临时目录用于核对排版：

```powershell
$env:STATBAR_POPUP_DUMP_DIR = "$env:TEMP\statbar-previews"
cargo test --locked dump_popup_visual_previews -- --ignored
```

## 截图前自查

- 避免露出真实公网 IP、家庭宽带/公司内网网段、Wi-Fi 名称（SSID）、个人账号邮箱或隐私进程路径。
- 如截取网络诊断页，请勿在截图时展示真实出口 IPv4/IPv6，或对敏感字段做马赛克打码。
