use super::*;
use crate::monitor::network::{address_text, Adapter, Probe, ProbeResult, Probes};
use crate::monitor::stats::InterfaceStat;
use std::net::SocketAddr;

const ROW: f32 = 22.0;
const IP_ROW: f32 = 28.0;
const INTERFACE_TOP: f32 = 84.0;
const QUALITY_HEIGHT: f32 = 304.0;

struct Interface<'a> {
    stat: Option<&'a InterfaceStat>,
    adapter: Option<&'a Adapter>,
}

fn interfaces(monitor: &MonitorModule) -> Vec<Interface<'_>> {
    let stats = monitor
        .latest
        .as_ref()
        .map_or(&[][..], |s| s.interfaces.as_slice());
    let adapters = monitor.network.adapters().unwrap_or_default();
    stats
        .iter()
        .map(|stat| Interface {
            stat: Some(stat),
            adapter: adapters.iter().find(|a| a.luid == stat.luid),
        })
        .chain(
            adapters
                .iter()
                .filter(|a| !stats.iter().any(|s| s.luid == a.luid))
                .map(|adapter| Interface {
                    stat: None,
                    adapter: Some(adapter),
                }),
        )
        .collect()
}

impl Interface<'_> {
    fn fallback_v4(&self) -> Option<&str> {
        self.stat?.ipv4.as_deref().filter(|_| {
            self.adapter
                .is_none_or(|a| !a.addresses.iter().any(SocketAddr::is_ipv4))
        })
    }

    fn height(&self) -> f32 {
        let extra = self.adapter.map_or(0.0, |a| {
            (a.addresses.len() + a.dns.len() + a.gateways.len()) as f32 * IP_ROW
                + if self.fallback_v4().is_some() {
                    IP_ROW
                } else {
                    0.0
                }
                + if a.kind == "Wi-Fi" && a.up {
                    2.0 * ROW
                } else {
                    0.0
                }
        });
        3.0 * ROW + extra + 12.0
    }
}

pub(super) const TREND_HEIGHT: f32 = 184.0;
pub(super) const TOTALS_HEIGHT: f32 = 38.0;

pub(super) fn height(monitor: &MonitorModule, card: &str) -> f32 {
    match card {
        "interfaces" => {
            INTERFACE_TOP
                + 10.0
                + interfaces(monitor)
                    .iter()
                    .map(Interface::height)
                    .sum::<f32>()
                    .max(ROW)
        }
        "quality" => QUALITY_HEIGHT,
        _ => 0.0,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    monitor: &MonitorModule,
    prefs: &Prefs,
    card: &str,
    x: f32,
    y: f32,
    cw: f32,
    hits: &mut Vec<PopupHit>,
) {
    let height = height(monitor, card);
    if height <= 0.0 || cw <= 2.0 * CARD_PAD + 10.0 {
        return;
    }
    draw_card(gfx, pal, rect(x, y, x + cw, height));
    let mut view = View {
        gfx,
        family,
        pal,
        left: x + CARD_PAD,
        right: x + cw - CARD_PAD,
        hits,
    };
    if card == "interfaces" {
        view.draw_interfaces(monitor, prefs, y);
    } else {
        view.draw_quality(monitor, prefs, y);
    }
}

struct View<'a, 'b> {
    gfx: &'a Graphics,
    family: Option<&'a str>,
    pal: &'a Palette,
    left: f32,
    right: f32,
    hits: &'b mut Vec<PopupHit>,
}

impl View<'_, '_> {
    fn draw_interfaces(&mut self, monitor: &MonitorModule, prefs: &Prefs, y: f32) {
        let stats = monitor
            .latest
            .as_ref()
            .map_or(&[][..], |s| s.interfaces.as_slice());
        let interfaces = interfaces(monitor);
        let summary = if !prefs.network_all_interfaces
            && stats.iter().any(|n| n.is_hardware)
            && stats.iter().any(|n| !n.is_hardware)
        {
            "按物理网卡汇总"
        } else if prefs.network_all_interfaces {
            "汇总含虚拟网卡"
        } else {
            "接口流量"
        };
        draw_card_header(
            self.gfx,
            self.family,
            self.pal,
            "网卡与地址",
            &format!("{} 个接口", interfaces.len()),
            self.left,
            y + 10.0,
            self.right - self.left,
        );
        let summary = if monitor.network.details_failed() {
            "网卡详情读取失败，请刷新"
        } else if monitor.network.adapters().is_none() {
            "正在读取网卡详情…"
        } else {
            summary
        };
        self.label(summary, rect(self.left, y + 32.0, self.right, ROW), false);
        let mid = (self.left + self.right) * 0.5;
        self.button(
            "网络设置",
            rect(self.left, y + 54.0, mid - 3.0, 26.0),
            PopupAction::OpenUrl("ms-settings:network-status"),
        );
        self.button(
            "刷新",
            rect(mid + 3.0, y + 54.0, self.right, 26.0),
            PopupAction::RefreshNetwork(false),
        );

        let mut top = y + INTERFACE_TOP;
        if interfaces.is_empty() && monitor.network.adapters().is_some() {
            self.label(
                "没有检测到网卡",
                rect(self.left, top, self.right, ROW),
                false,
            );
        }
        for interface in &interfaces {
            self.draw_interface(interface, top);
            top += interface.height();
        }
    }

    fn draw_interface(&mut self, interface: &Interface<'_>, y: f32) {
        let stat = interface.stat;
        let adapter = interface.adapter;
        let name = adapter
            .map(|a| a.name.as_str())
            .or_else(|| stat.map(|s| s.name.as_str()))
            .unwrap_or("网卡");
        let mut identity = adapter
            .map(|a| {
                format!(
                    "{} · {}{}",
                    a.kind,
                    a.status,
                    if a.hardware { " · 物理" } else { "" }
                )
            })
            .unwrap_or_else(|| "详情暂不可用".into());
        let rates = stat
            .map(|s| {
                format!(
                    "上传 {}  下载 {}",
                    format_speed(Some(s.up_bps)),
                    format_speed(Some(s.down_bps))
                )
            })
            .unwrap_or_else(|| "上传 —  下载 —".into());
        let mut lines: Vec<(&str, String)> = Vec::new();
        let mut wifi_lines = None;
        if let Some(a) = adapter {
            let tx = link_rate(a.tx_link_bps);
            let rx = link_rate(a.rx_link_bps);
            if a.up && (a.tx_link_bps != 0 || a.rx_link_bps != 0) {
                identity.push_str(&if tx == rx {
                    format!(" · 链路 {tx}")
                } else {
                    format!(" · 链路 ↑{tx} ↓{rx}")
                });
            }
            for (label, items) in [
                ("IPv4", &a.addresses),
                ("IPv6", &a.addresses),
                ("DNS", &a.dns),
                ("网关", &a.gateways),
            ] {
                lines.extend(
                    items
                        .iter()
                        .copied()
                        .filter(|ip| match label {
                            "IPv4" => ip.is_ipv4(),
                            "IPv6" => ip.is_ipv6(),
                            _ => true,
                        })
                        .map(|ip| (label, address_text(ip))),
                );
            }
            // A newer rate snapshot can already have IPv4 while details are one refresh behind.
            if let Some(ip) = interface.fallback_v4() {
                lines.insert(0, ("IPv4", ip.into()));
            }
            if a.kind == "Wi-Fi" && a.up {
                wifi_lines = Some(match &a.wifi {
                    Some(wifi) => (
                        format!(
                            "SSID: {}",
                            if wifi.ssid.is_empty() {
                                "—"
                            } else {
                                &wifi.ssid
                            }
                        ),
                        format!(
                            "信号 {} · {} · 信道 {}",
                            wifi.signal,
                            wifi.band.unwrap_or("频段未知"),
                            wifi.channel.map_or_else(|| "—".into(), |ch| ch.to_string())
                        ),
                    ),
                    None => (
                        "Wi-Fi 详情不可用".into(),
                        "系统权限或驱动未提供连接信息".into(),
                    ),
                });
            }
        } else if let Some(ip) = stat.and_then(|s| s.ipv4.as_deref()) {
            identity = format!("IPv4: {ip}");
        }

        let mut copy = format!("{name}\r\n{identity}");
        if let Some((ssid, signal)) = &wifi_lines {
            copy.push_str(&format!("\r\n{ssid}\r\n{signal}"));
        }
        for (label, ip) in &lines {
            copy.push_str(&format!("\r\n{label}: {ip}"));
        }
        let button_w = ((self.right - self.left) * 0.43).min(76.0);
        let name_rect = rect(self.left, y + 2.0, self.right - button_w - 6.0, 27.0);
        self.label(name, name_rect, true);
        self.hits.push(PopupHit {
            rect: name_rect,
            action: PopupAction::OpenUrl("ms-settings:network-status"),
        });
        self.button(
            "复制信息",
            rect(self.right - button_w, y + 3.0, self.right, 25.0),
            PopupAction::Copy(copy),
        );
        let mut top = y + 29.0;
        if adapter.is_none() {
            if let Some(ip) = stat.and_then(|s| s.ipv4.as_deref()) {
                self.copy_line(&identity, ip, top, ROW);
            } else {
                self.label(&identity, rect(self.left, top, self.right, ROW), false);
            }
        } else {
            self.label(&identity, rect(self.left, top, self.right, ROW), false);
        }
        top += ROW;
        self.label(&rates, rect(self.left, top, self.right, ROW), true);
        top += ROW;
        if let Some((ssid, signal)) = &wifi_lines {
            self.label(ssid, rect(self.left, top, self.right, ROW), false);
            top += ROW;
            let line = rect(self.left, top, self.right, ROW);
            if adapter
                .and_then(|a| a.wifi.as_ref())
                .is_none_or(|wifi| wifi.band.is_none() && wifi.channel.is_none())
            {
                let signal = adapter
                    .and_then(|a| a.wifi.as_ref())
                    .map_or("信号不可用".into(), |w| format!("信号 {}", w.signal));
                draw_pair_row(
                    self.gfx,
                    self.family,
                    &signal,
                    "检查定位权限",
                    self.left,
                    top,
                    self.right - self.left,
                    hex_color(self.pal.muted),
                    hex_color(self.pal.accent),
                    false,
                );
                self.hits.push(PopupHit {
                    rect: line,
                    action: PopupAction::OpenUrl("ms-settings:privacy-location"),
                });
            } else {
                self.label(signal, line, false);
            }
            top += ROW;
        }
        for (label, ip) in lines {
            self.copy_line(&format!("{label}: {ip}"), &ip, top, IP_ROW);
            top += IP_ROW;
        }
        let line = y + interface.height() - 1.0;
        if let Ok(brush) = self.gfx.brush(hex_color(self.pal.card_border)) {
            unsafe {
                self.gfx.dc_target.DrawLine(
                    D2D_POINT_2F {
                        x: self.left,
                        y: line,
                    },
                    D2D_POINT_2F {
                        x: self.right,
                        y: line,
                    },
                    &brush,
                    1.0,
                    None,
                );
            }
        }
    }

    fn draw_quality(&mut self, monitor: &MonitorModule, prefs: &Prefs, y: f32) {
        let state = &monitor.network;
        let probes = state.probes();
        draw_card_header(
            self.gfx,
            self.family,
            self.pal,
            "连接质量",
            "ICMP",
            self.left,
            y + 10.0,
            self.right - self.left,
        );
        self.probe_row("默认网关", probes.and_then(Probes::gateway), true, y + 34.0);
        let target = prefs.ping_target.trim();
        let hostname = !target.is_empty() && target.parse::<std::net::IpAddr>().is_err();
        if hostname {
            self.label(
                &format!("自定义目标 · {target}"),
                rect(self.left, y + 84.0, self.right, IP_ROW),
                true,
            );
        }
        let target_probe = probes.and_then(Probes::target);
        self.probe_row(
            if hostname {
                "测量地址"
            } else {
                "自定义目标"
            },
            target_probe,
            !target.is_empty(),
            y + if hostname { 112.0 } else { 84.0 },
        );
        let y = y + 28.0;
        draw_card_header(
            self.gfx,
            self.family,
            self.pal,
            "公网 IP",
            "仅手动查询",
            self.left,
            y + 138.0,
            self.right - self.left,
        );
        let pending = state.public_pending();
        let results = state.public_ips();
        for (index, (family, ip)) in [
            ("IPv4", results.and_then(|p| p.v4)),
            ("IPv6", results.and_then(|p| p.v6)),
        ]
        .into_iter()
        .enumerate()
        {
            let top = y + 159.0 + index as f32 * IP_ROW;
            if let Some(ip) = ip {
                self.copy_line(&format!("{family}: {ip}"), &ip.to_string(), top, IP_ROW);
            } else {
                let status = if pending {
                    "正在查询…"
                } else if results.is_some() {
                    "查询失败或不可用"
                } else {
                    "未查询或已过期"
                };
                self.label(
                    &format!("{family}: {status}"),
                    rect(self.left, top, self.right, IP_ROW),
                    false,
                );
            }
        }
        self.label(
            "ipify 所见出口（可经系统代理）",
            rect(self.left, y + 215.0, self.right, ROW),
            false,
        );
        if !pending {
            self.button(
                "查询公网 IPv4 / IPv6",
                rect(self.left, y + 239.0, self.right, 27.0),
                PopupAction::RefreshNetwork(true),
            );
        }
    }

    fn probe_row(&mut self, name: &str, probe: Option<&Probe>, measuring: bool, y: f32) {
        if let Some(address) = probe.and_then(|p| p.address) {
            let address = address_text(address);
            let label = if name == "测量地址" {
                address.clone()
            } else {
                format!("{name} · {address}")
            };
            self.copy_line(&label, &address, y, IP_ROW);
        } else {
            self.label(name, rect(self.left, y, self.right, IP_ROW), true);
        }
        let status = match probe.map(|p| &p.result) {
            None if !measuring => "未设置（仅检测网关）".to_string(),
            None => "等待检测或结果已过期".to_string(),
            Some(ProbeResult::NoGateway) => "没有可探测的默认网关".to_string(),
            Some(ProbeResult::InvalidTarget) => "目标格式无效".to_string(),
            Some(ProbeResult::Unresolved) => "无法解析目标".to_string(),
            Some(ProbeResult::Unavailable) => "ICMP 检测不可用".to_string(),
            Some(ProbeResult::Measured { rtt_ms, lost, sent }) => {
                let latency =
                    rtt_ms.map_or_else(|| "无回包".to_string(), |ms| format!("{ms:.1} ms"));
                let loss = f64::from(*lost) / f64::from(*sent) * 100.0;
                format!("{latency} · 丢包 {loss:.0}% ({lost}/{sent})")
            }
        };
        self.label(&status, rect(self.left, y + IP_ROW, self.right, ROW), true);
    }

    fn label(&self, text: &str, rect: D2D_RECT_F, primary: bool) {
        draw_label(
            self.gfx,
            self.family,
            text,
            12.0,
            if primary {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            },
            DWRITE_TEXT_ALIGNMENT_LEADING,
            rect,
            hex_color(if primary {
                self.pal.ink
            } else {
                self.pal.muted
            }),
        );
    }

    fn button(&mut self, text: &str, rect: D2D_RECT_F, action: PopupAction) {
        popup_button(
            self.gfx,
            self.family,
            self.pal,
            text,
            rect,
            action,
            false,
            self.hits,
        );
    }

    fn copy_line(&mut self, text: &str, ip: &str, y: f32, h: f32) {
        let width = ((self.right - self.left) * 0.40).min(30.0);
        self.label(text, rect(self.left, y, self.right - width - 4.0, h), false);
        self.label("复制", rect(self.right - width, y, self.right, h), false);
        self.hits.push(PopupHit {
            rect: rect(self.left, y, self.right, h),
            action: PopupAction::Copy(ip.into()),
        });
    }
}

fn rect(left: f32, top: f32, right: f32, height: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom: top + height,
    }
}

fn link_rate(bps: u64) -> String {
    match bps {
        0 | u64::MAX => "—".into(),
        1..=999 => format!("{bps} bps"),
        1_000..=999_999 => format!("{:.0} Kbps", bps as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1} Mbps", bps as f64 / 1e6),
        _ => format!("{:.2} Gbps", bps as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_speeds_use_decimal_bits_not_traffic_bytes() {
        assert_eq!(link_rate(0), "—");
        assert_eq!(link_rate(u64::MAX), "—");
        assert_eq!(link_rate(866_700_000), "866.7 Mbps");
        assert_eq!(link_rate(2_500_000_000), "2.50 Gbps");
    }
}
