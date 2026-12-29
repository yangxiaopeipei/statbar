use super::*;
use crate::config::ServiceItem;
use crate::ui::icons::draw_service_icon;
use crate::ui::{compact_address, service_label};
use crate::monitor::network::{address_text, Adapter, PublicIps, ServiceStatus};
use crate::monitor::stats::InterfaceStat;
use std::net::{IpAddr, SocketAddr};

const CARD_HEAD: f32 = 28.0;
const QUALITY_PAD_T: f32 = 0.0;
const CARD_PAD_B: f32 = 2.0;
const ROW: f32 = button::HEIGHT + 4.0;
const SUB_ROW: f32 = 18.0;
const DIVIDER_H: f32 = 10.0;
const PUBLIC_HEAD: f32 = 28.0;
const SERVICE_ROW: f32 = 28.0;
const SERVICE_ICON: f32 = 17.0;
const SERVICE_BAR_W: f32 = 52.0;
const TAB_COLS: usize = 3;
const TOGGLE_ROW: f32 = ROW + 4.0;
const DISCONNECTED_ROW: f32 = 22.0;
const ADAPTER_HEAD_H: f32 = 28.0;
const INFO_ROW: f32 = 26.0;
pub(super) const TREND_HEIGHT: f32 = 166.0;
pub(super) const TOTALS_HEIGHT: f32 = 56.0;

type AddressRows = Vec<(&'static str, String)>;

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
    fn luid(&self) -> u64 {
        self.adapter
            .map(|a| a.luid)
            .or_else(|| self.stat.map(|s| s.luid))
            .unwrap_or(0)
    }

    fn name(&self) -> &str {
        self.adapter
            .map(|a| a.name.as_str())
            .or_else(|| self.stat.map(|s| s.name.as_str()))
            .unwrap_or("网卡")
    }

    fn is_connected(&self) -> bool {
        self.stat.is_some() || self.adapter.is_none_or(|a| a.up)
    }

    fn fallback_v4(&self) -> Option<&str> {
        self.stat?.ipv4.as_deref().filter(|_| {
            self.adapter
                .is_none_or(|a| !a.addresses.iter().any(SocketAddr::is_ipv4))
        })
    }

    fn address_groups(&self) -> (AddressRows, AddressRows) {
        let mut primary = Vec::new();
        let mut extra = Vec::new();
        let Some(a) = self.adapter else {
            if let Some(ip) = self.stat.and_then(|s| s.ipv4.as_deref()) {
                primary.push(("IPv4", ip.to_string()));
            }
            return (primary, extra);
        };

        let mut v4s: Vec<String> = a
            .addresses
            .iter()
            .copied()
            .filter(SocketAddr::is_ipv4)
            .map(address_text)
            .collect();
        if v4s.is_empty() {
            if let Some(ip) = self.fallback_v4() {
                v4s.push(ip.to_string());
            }
        }
        if let Some(first) = v4s.first() {
            primary.push(("IPv4", first.clone()));
            for rest in &v4s[1..] {
                extra.push(("IPv4", rest.clone()));
            }
        }

        let mut v6s: Vec<SocketAddr> = a
            .addresses
            .iter()
            .copied()
            .filter(SocketAddr::is_ipv6)
            .collect();
        // Prefer global unicast IPv6 over link-local fe80:: for the primary row.
        v6s.sort_by_key(|addr| match addr.ip() {
            std::net::IpAddr::V6(v6) => v6.is_unicast_link_local(),
            _ => true,
        });
        if let Some(first) = v6s.first() {
            primary.push(("IPv6", address_text(*first)));
            for rest in &v6s[1..] {
                extra.push(("IPv6", address_text(*rest)));
            }
        }

        for (label, list) in [("网关", &a.gateways), ("DNS", &a.dns)] {
            let mut sorted: Vec<SocketAddr> = list.clone();
            // Prefer concise IPv4 gateway / DNS first.
            sorted.sort_by_key(|addr| !addr.is_ipv4());
            if let Some(first) = sorted.first() {
                primary.push((label, address_text(*first)));
                for rest in &sorted[1..] {
                    extra.push((label, address_text(*rest)));
                }
            }
        }
        (primary, extra)
    }

    fn visible_addresses(&self) -> (AddressRows, AddressRows) {
        let (mut primary, extra) = self.address_groups();
        if let [.., gateway, dns] = primary.as_mut_slice() {
            if gateway.0 == "网关" && dns.0 == "DNS" && gateway.1 == dns.1 {
                gateway.0 = "网关 / DNS";
                primary.pop();
            }
        }
        (primary, extra)
    }

    fn link_summary(&self) -> String {
        let Some(a) = self.adapter else { return String::new() };
        let tx = link_rate(a.tx_link_bps);
        let rx = link_rate(a.rx_link_bps);
        if !a.up {
            format!("{} · {}", a.kind, a.status)
        } else if tx == "—" && rx == "—" {
            a.kind.into()
        } else if tx == rx {
            format!("{} · {tx}", a.kind)
        } else {
            format!("{} · ↑{tx} ↓{rx}", a.kind)
        }
    }

    fn copy_text(&self) -> String {
        let mut out = self.name().to_owned();
        if let Some(a) = self.adapter {
            let status = if a.up { format!(" · {}", a.status) } else { String::new() };
            let hardware = if a.hardware { " · 物理" } else { "" };
            out.push_str(&format!("\r\n{}{status}{hardware}", self.link_summary()));
        }
        if let Some((ssid, signal)) = self.wifi_pair() {
            out.push_str(&format!("\r\nWi-Fi: {ssid}\r\n信号: {signal}"));
        }
        let (primary, extra) = self.address_groups();
        for (label, val) in primary.into_iter().chain(extra) {
            out.push_str(&format!("\r\n{label}: {val}"));
        }
        out
    }

    fn wifi_pair(&self) -> Option<(String, String)> {
        let a = self.adapter?;
        if !(a.kind == "Wi-Fi" && a.up) {
            return None;
        }
        Some(match &a.wifi {
            Some(wifi) => (
                if wifi.ssid.is_empty() {
                    "—".into()
                } else {
                    wifi.ssid.clone()
                },
                match (wifi.band, wifi.channel) {
                    (Some(b), Some(ch)) => format!("{} · {b} · 信道 {ch}", wifi.signal),
                    (Some(b), None) => format!("{} · {b}", wifi.signal),
                    (None, Some(ch)) => format!("{} · 信道 {ch}", wifi.signal),
                    (None, None) => wifi.signal.clone(),
                },
            ),
            None => ("不可用".into(), "未授权或无信息".into()),
        })
    }

    fn detail_height(&self, show_all: bool, multiple: bool) -> f32 {
        let (primary, extra) = self.visible_addresses();
        let meta_h = ROW;
        let rate_h = if multiple && self.stat.is_some() { INFO_ROW } else { 0.0 };
        let wifi_h = match self.adapter.filter(|a| a.up && a.kind == "Wi-Fi") {
            None => 0.0,
            Some(a) if a.wifi.is_none() => ROW,
            Some(_) => INFO_ROW + ROW,
        };
        let addr_rows = primary.len()
            + if extra.is_empty() {
                0
            } else if show_all {
                1 + extra.len()
            } else {
                1
            };
        meta_h + rate_h + wifi_h + addr_rows as f32 * ROW
    }
}

fn split_interfaces<'a>(
    all: &'a [Interface<'a>],
) -> (Vec<&'a Interface<'a>>, Vec<&'a Interface<'a>>) {
    let mut connected = Vec::new();
    let mut disconnected = Vec::new();
    for item in all {
        if item.is_connected() {
            connected.push(item);
        } else {
            disconnected.push(item);
        }
    }
    (connected, disconnected)
}

fn selected_interface<'a>(
    connected: &[&'a Interface<'a>],
    active_luid: Option<u64>,
) -> Option<&'a Interface<'a>> {
    if connected.is_empty() {
        return None;
    }
    active_luid
        .and_then(|id| connected.iter().copied().find(|i| i.luid() == id))
        .or_else(|| connected.first().copied())
}

fn tab_label(name: &str, count_in_row: usize) -> String {
    let cleaned = if let Some(rest) = name.strip_prefix("vEthernet (") {
        let inner = rest.strip_suffix(')').unwrap_or(rest);
        inner.split(" (").next().unwrap_or(inner).trim()
    } else {
        name.trim()
    };
    let max_chars = if count_in_row <= 2 { 19 } else { 12 };
    if cleaned.chars().count() > max_chars {
        let mut s: String = cleaned.chars().take(max_chars - 1).collect();
        s.push('…');
        s
    } else {
        cleaned.to_string()
    }
}

struct PublicRow<'a> {
    label: &'static str,
    ip: IpAddr,
    country: Option<&'a str>,
    location: Option<&'a str>,
}

impl PublicRow<'_> {
    fn height(&self) -> f32 {
        if self.country.is_some() || self.location.is_some() { ROW + SUB_ROW - 2.0 } else { ROW }
    }
}

// Label the probe, not a guessed network route. Only identical IPs share metadata.
fn public_rows(ips: Option<&PublicIps>) -> Vec<PublicRow<'_>> {
    let Some(ips) = ips else { return Vec::new() };
    let mut rows: Vec<PublicRow<'_>> = Vec::with_capacity(3);
    for (direct, endpoint) in [(true, &ips.direct), (false, &ips.v4), (false, &ips.v6)] {
        let Some(ep) = endpoint else { continue };
        let country = ep.country_code.as_deref().filter(|s| !s.is_empty());
        let location = ep.location.as_deref().filter(|s| !s.is_empty());
        if let Some(row) = rows.iter_mut().find(|r| r.ip == ep.ip) {
            row.label = if ep.ip.is_ipv4() { "公网 IPv4" } else { "公网 IPv6" };
            row.country = row.country.or(country);
            row.location = row.location.or(location);
            continue;
        }
        let label = match (direct, ep.ip.is_ipv4()) {
            (true, true) => "直连 IPv4",
            (true, false) => "直连 IPv6",
            (false, true) => "出口 IPv4",
            (false, false) => "出口 IPv6",
        };
        rows.push(PublicRow { label, ip: ep.ip, country, location });
    }
    rows
}

#[derive(Debug, PartialEq)]
enum ServiceLabel<'a> {
    Name(&'a str),
    Address(&'a str),
}

// Keep the lookup key separate from the label. Different URLs may share a name.
fn service_rows(prefs: &Prefs) -> impl Iterator<Item = (&str, ServiceLabel<'_>)> {
    prefs.ordered_services().into_iter()
        .filter(move |item| item.enabled(prefs))
        .map(|item| {
            let label = match item {
                ServiceItem::Preset(s) => ServiceLabel::Name(s.name),
                ServiceItem::Custom(s) => match s.name.trim() {
                    "" => ServiceLabel::Address(service_label(&s.url)),
                    name => ServiceLabel::Name(name),
                },
            };
            (item.key(), label)
        })
}

#[cfg(test)]
fn service_heading(prefs: &Prefs) -> &'static str {
    match prefs.service_interval_secs {
        10 => "每 10 秒测速",
        30 => "每 30 秒测速",
        60 => "每分钟测速",
        300 => "每 5 分钟测速",
        _ if prefs.custom_services.iter().any(|s| s.enabled && s.url.starts_with("http://")) => "响应时间",
        _ => "HTTPS 响应时间",
    }
}

pub(super) fn can_refresh(prefs: &Prefs) -> bool {
    prefs.card_visible("system:NET", "interfaces")
        || prefs.card_visible("system:NET", "quality")
}

fn quality_height(monitor: &MonitorModule, prefs: &Prefs) -> f32 {
    let count = service_rows(prefs).count();
    let services_h = if count == 0 {
        0.0
    } else {
        CARD_HEAD + count as f32 * SERVICE_ROW + DIVIDER_H
    };
    let results = monitor.network.public_ips();
    let addresses = public_rows(results);
    let public_rows_h: f32 = if addresses.is_empty() {
        ROW
    } else {
        addresses.iter().map(PublicRow::height).sum()
    };
    QUALITY_PAD_T + services_h + PUBLIC_HEAD + public_rows_h + CARD_PAD_B
}

fn interfaces_height(monitor: &MonitorModule) -> f32 {
    let all = interfaces(monitor);
    let (connected, disconnected) = split_interfaces(&all);
    let mut h = ADAPTER_HEAD_H;
    if connected.len() > 1 {
        let rows = connected.len().div_ceil(TAB_COLS);
        h += rows as f32 * tabs::ROW_H + 6.0;
    }
    if let Some(selected) = selected_interface(&connected, monitor.network.active_adapter) {
        h += selected.detail_height(monitor.network.show_all_addresses, connected.len() > 1);
    } else {
        h += ROW;
    }
    if !disconnected.is_empty() {
        h += 6.0 + TOGGLE_ROW;
        if monitor.network.show_disconnected {
            h += disconnected.len() as f32 * DISCONNECTED_ROW;
        }
    }
    h + CARD_PAD_B
}

pub(super) fn height(monitor: &MonitorModule, prefs: &Prefs, card: &str) -> f32 {
    match card {
        "interfaces" => interfaces_height(monitor),
        "quality" => quality_height(monitor, prefs),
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
    let h = height(monitor, prefs, card);
    if h <= 0.0 || cw <= 2.0 * CARD_PAD + 10.0 {
        return;
    }
    draw_card(gfx, pal, rect(x, y, x + cw, h));
    let mut view = View {
        gfx,
        family,
        pal,
        left: x + 2.0,
        right: x + cw - 2.0,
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
    fn width(&self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    fn action_row(&mut self, y: f32, h: f32, icon: Icon, action: PopupAction) -> D2D_RECT_F {
        let row = rect(self.left - 2.0, y + 2.0, self.right + 2.0, h - 4.0);
        let content = popup_action_row(self.gfx, self.pal, row, icon, action, self.hits);
        D2D_RECT_F { left: self.left, ..content }
    }

    fn action_pair(&mut self, left: &str, right: &str, y: f32, icon: Icon, action: PopupAction) {
        let content = self.action_row(y, ROW, icon, action);
        draw_pair_row(
            self.gfx,
            self.family,
            left,
            right,
            content.left,
            y + (ROW - 20.0) * 0.5,
            content.right - content.left,
            hex_color(self.pal.ink),
            hex_color(self.pal.accent),
            false,
        );
    }

    fn status_dot(&self, cx: f32, cy: f32, color: &str) {
        if let Ok(brush) = self.gfx.brush(hex_color(color)) {
            unsafe {
                self.gfx.dc_target.FillEllipse(
                    &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy },
                        radiusX: 3.5,
                        radiusY: 3.5,
                    },
                    &brush,
                );
            }
        }
    }

    fn draw_interfaces(&mut self, monitor: &MonitorModule, prefs: &Prefs, y: f32) {
        let all = interfaces(monitor);
        let (connected, disconnected) = split_interfaces(&all);
        let compact = self.width() - 80.0 < 158.0 * self.gfx.ui_font_scale;
        let selected = selected_interface(&connected, monitor.network.active_adapter);
        let multiple = connected.len() > 1;
        let title = match selected {
            Some(iface) if !multiple => iface.name(),
            _ => "网卡与地址",
        };
        let heading = if multiple && compact { "网卡" } else { title };
        draw_section_header(
            self.gfx,
            self.family,
            self.pal,
            prefs,
            heading,
            HeaderSlot::Empty,
            HeaderSlot::Empty,
            self.left,
            y,
            self.width(),
            self.hits,
        );

        let mut top = y + ADAPTER_HEAD_H;
        if multiple {
            let active_luid = selected.map(|i| i.luid());
            for chunk in connected.chunks(TAB_COLS) {
                let row_len = chunk.len();
                let items: Vec<_> = chunk
                    .iter()
                    .map(|i| {
                        (
                            tab_label(i.name(), row_len),
                            Some(i.luid()) == active_luid,
                            PopupAction::SelectAdapter(i.luid()),
                        )
                    })
                    .collect();
                tabs::draw_row(
                    self.gfx,
                    self.family,
                    self.pal,
                    rect(self.left, top, self.right, tabs::HEIGHT),
                    &items,
                    self.hits,
                );
                top += tabs::ROW_H;
            }
            top += 6.0;
        }

        if let Some(selected) = selected {
            self.draw_selected_adapter(selected, monitor.network.show_all_addresses, multiple, top);
            top += selected.detail_height(monitor.network.show_all_addresses, multiple);
        } else {
            let msg = if monitor.network.details_failed() {
                "网卡详情读取失败，请点击底部刷新"
            } else if monitor.network.adapters().is_none() {
                "正在读取网卡详情…"
            } else {
                "当前无已连接网卡"
            };
            self.label(msg, rect(self.left, top, self.right, ROW), false);
            top += ROW;
        }

        if !disconnected.is_empty() {
            top += 6.0;
            let expanded = monitor.network.show_disconnected;
            self.action_pair(
                &format!("未连接网卡（{} 张）", disconnected.len()),
                if expanded { "收起" } else { "展开" },
                top,
                if expanded { Icon::ChevronUp } else { Icon::ChevronDown },
                PopupAction::ToggleDisconnectedAdapters,
            );
            top += TOGGLE_ROW;
            if expanded {
                for iface in &disconnected {
                    self.status_dot(self.left + 4.0, top + DISCONNECTED_ROW * 0.5, self.pal.muted);
                    let kind = iface.adapter.map(|a| a.kind).unwrap_or("网卡");
                    let status = iface.adapter.map(|a| a.status).unwrap_or("未连接");
                    draw_pair_row(
                        self.gfx,
                        self.family,
                        iface.name(),
                        &format!("{kind} · {status}"),
                        self.left + 14.0,
                        top + 1.0,
                        self.width() - 14.0,
                        hex_color(self.pal.muted),
                        hex_color(self.pal.muted),
                        false,
                    );
                    top += DISCONNECTED_ROW;
                }
            }
        }
    }

    fn draw_selected_adapter(&mut self, iface: &Interface<'_>, show_all: bool, multiple: bool, mut top: f32) {
        let summary = if iface.adapter.is_some() {
            iface.link_summary()
        } else {
            "已连接 · 复制全部".into()
        };
        let content = self.action_row(top, ROW, Icon::Copy, PopupAction::Copy(iface.copy_text()));
        draw_label(
            self.gfx,
            self.family,
            &summary,
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            content,
            hex_color(self.pal.muted),
        );
        top += ROW;
        // The trend already shows the active adapter's speeds on single-interface systems.
        if let Some(stat) = iface.stat.filter(|_| multiple) {
            let compact = self.width() < 235.0 * self.gfx.ui_font_scale;
            let rates = if compact {
                format!("↑{} ↓{}", format_speed_compact(Some(stat.up_bps)), format_speed_compact(Some(stat.down_bps)))
            } else {
                format!("↑ {}   ↓ {}", format_speed(Some(stat.up_bps)), format_speed(Some(stat.down_bps)))
            };
            self.pair_row(if compact { "速率" } else { "实时速率" }, &rates, top, true);
            top += INFO_ROW;
        }

        if let Some((ssid, signal)) = iface.wifi_pair() {
            let wifi = iface.adapter.and_then(|a| a.wifi.as_ref());
            if wifi.is_some() {
                self.pair_row("Wi-Fi", &ssid, top, true);
                top += INFO_ROW;
            }
            if wifi.is_none_or(|w| w.band.is_none() && w.channel.is_none()) {
                let label = if wifi.is_none() { "Wi-Fi 信息".into() } else { format!("信号 {signal}") };
                self.action_pair(&label, "检查定位权限", top, Icon::ArrowUpRight,
                    PopupAction::OpenUrl("ms-settings:privacy-location"));
            } else {
                self.pair_row("信号", &signal, top + (ROW - INFO_ROW) * 0.5, false);
            }
            top += ROW;
        }

        let (primary, extra) = iface.visible_addresses();
        for (label, value) in primary {
            self.copy_address(label, &value, top, ROW, true);
            top += ROW;
        }
        if !extra.is_empty() {
            let action_label = if show_all { "收起" } else { "展开" };
            self.action_pair(
                &format!("其他地址（{} 项）", extra.len()),
                action_label,
                top,
                if show_all { Icon::ChevronUp } else { Icon::ChevronDown },
                PopupAction::ToggleAdapterAddresses,
            );
            top += ROW;
            if show_all {
                for (label, value) in extra {
                    self.copy_address(label, &value, top, ROW, false);
                    top += ROW;
                }
            }
        }
    }

    fn draw_quality(&mut self, monitor: &MonitorModule, prefs: &Prefs, y: f32) {
        let state = &monitor.network;
        let mut top = y + QUALITY_PAD_T;
        let compact = self.width() < 210.0 * self.gfx.ui_font_scale;
        let services: Vec<_> = service_rows(prefs)
            .map(|(key, label)| {
                let status = state.service_status(key);
                (key, label, status, service_text(status, compact))
            })
            .collect();
        if !services.is_empty() {
            draw_section_header(
                self.gfx,
                self.family,
                self.pal,
                prefs,
                "服务状态",
                HeaderSlot::Empty,
                HeaderSlot::IconAction {
                    icon: Icon::Reset,
                    action: Some(PopupAction::RefreshNetwork(false)),
                },
                self.left,
                top,
                self.width(),
                self.hits,
            );
            top += CARD_HEAD;
            let value_w = self.service_value_width(services.iter().map(|row| row.3.as_str()));
            for (key, label, status, text) in services {
                self.service_row(key, label, status, &text, value_w, top);
                top += SERVICE_ROW;
            }
            top += DIVIDER_H;
        }

        let pending = state.public_pending();
        let results = state.public_ips();
        let addresses = public_rows(results);
        draw_section_header(
            self.gfx,
            self.family,
            self.pal,
            prefs,
            "公网 IP",
            HeaderSlot::Empty,
            HeaderSlot::IconAction {
                icon: Icon::Reset,
                action: (!pending).then_some(PopupAction::RefreshNetwork(true)),
            },
            self.left,
            top,
            self.width(),
            self.hits,
        );
        top += PUBLIC_HEAD;
        if addresses.is_empty() {
            let msg = if pending {
                "正在查询公网 IP…"
            } else if results.is_some() {
                "未获取到公网 IP"
            } else {
                "点击刷新查询公网 IP"
            };
            draw_label(
                self.gfx,
                self.family,
                msg,
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                rect(self.left, top, self.right, ROW),
                hex_color(self.pal.muted),
            );
        } else {
            for row in &addresses {
                self.endpoint_row(row, top);
                top += row.height();
            }
        }
    }

    fn service_value_width<'a>(&self, readings: impl Iterator<Item = &'a str>) -> f32 {
        // A single column for the whole list, including failed checks and HTTP status codes.
        let fmt = self.gfx.text_format(self.family, self.gfx.ui_size(12.0, 20.0),
            DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let widest = readings.chain(["8888 ms"]).map(|s| {
            fmt.as_ref().map_or_else(|_| s.chars().count() as f32 * 8.0, |f| self.gfx.measure_tabular_width(s, f))
        }).fold(0.0f32, f32::max);
        (widest + 4.0).min((self.width() - SERVICE_ICON - 9.0).max(0.0) * 0.60)
    }

    fn service_row(&self, key: &str, label: ServiceLabel<'_>, status: ServiceStatus,
        text: &str, value_w: f32, y: f32) {
        let pal = self.pal;
        let (dot, ink, bar_info) = match status {
            ServiceStatus::Pending => (pal.muted, pal.muted, None),
            ServiceStatus::Failed => (pal.danger, pal.danger, Some((1.0f32, pal.danger))),
            ServiceStatus::Response { ms, code: 200..=399 } => {
                let col = if ms < 150 {
                    pal.success
                } else if ms < 350 {
                    pal.chart_blue
                } else {
                    pal.warning
                };
                let frac = (ms as f32 / 500.0).clamp(0.08, 1.0);
                (pal.success, pal.ink, Some((frac, col)))
            }
            ServiceStatus::Response { ms, code } => {
                let color = if code >= 500 { pal.danger } else { pal.warning };
                let frac = (ms as f32 / 500.0).clamp(0.15, 1.0);
                (color, color, Some((frac, color)))
            }
        };
        let icon = rect(self.left, y + (SERVICE_ROW - SERVICE_ICON) * 0.5, self.left + SERVICE_ICON, SERVICE_ICON);
        draw_service_icon(self.gfx, pal, key, icon);
        let badge = D2D_POINT_2F { x: icon.right - 1.0, y: icon.bottom - 1.0 };
        chart_dot(self.gfx, badge, 4.2, hex_color(chrome::surface(pal)));
        chart_dot(self.gfx, badge, 3.0, hex_color(dot));

        let text_left = icon.right + 9.0;
        let bold = !matches!(status, ServiceStatus::Pending);
        let weight = if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
        let val_left = self.right - value_w;
        let bar_r = val_left - 8.0;
        let bar_l = bar_r - SERVICE_BAR_W;
        let show_bar = self.width() >= 250.0 * self.gfx.ui_font_scale
            && bar_l - text_left >= 60.0 * self.gfx.ui_font_scale + 8.0;
        let name_right = if show_bar { bar_l - 8.0 } else { val_left - 8.0 };
        let name_max = (name_right - text_left).max(0.0);
        let compact;
        let name = match label {
            ServiceLabel::Name(name) => name,
            ServiceLabel::Address(address) => {
                compact = self.gfx.text_format(self.family, self.gfx.ui_size(12.0, 20.0), DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
                    .ok().and_then(|fmt| compact_address(address, |s| self.gfx.measure_text_width(s, &fmt) <= name_max));
                compact.as_deref().unwrap_or(address)
            }
        };
        let ry = y + (SERVICE_ROW - 20.0) * 0.5;
        draw_label(self.gfx, self.family, name, 12.0, DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING, rect(text_left, ry, name_right, 20.0), hex_color(pal.ink));
        draw_label_tabular(self.gfx, self.family, text, 12.0, weight, DWRITE_TEXT_ALIGNMENT_TRAILING,
            rect(val_left, ry, self.right, 20.0), hex_color(ink));
        if let Some((frac, col)) = bar_info.filter(|_| show_bar) {
            draw_inline_bar(
                self.gfx,
                pal,
                D2D_RECT_F {
                    left: bar_l,
                    top: ry + 7.5,
                    right: bar_r,
                    bottom: ry + 12.5,
                },
                frac,
                hex_color(col),
            );
        }
    }

    fn endpoint_row(&mut self, row: &PublicRow<'_>, y: f32) {
        let Some(location) = row.location.or(row.country) else {
            self.copy_address(row.label, &row.ip.to_string(), y, ROW, true);
            return;
        };
        let ip_text = row.ip.to_string();
        let content = self.action_row(y, row.height(), Icon::Copy, PopupAction::Copy(ip_text.clone()));
        let label_w = measure_ui_text(self.gfx, self.family, row.label, 12.0, DWRITE_FONT_WEIGHT_NORMAL, ROW);
        let value_left = content.left + label_w + 8.0;
        // Center the left label vertically so it aligns with the stacked right block and copy icon.
        self.label(row.label, D2D_RECT_F { right: value_left - 5.0, ..content }, false);

        let ip_rect = D2D_RECT_F {
            left: value_left,
            top: content.top + 1.0,
            right: content.right,
            bottom: content.top + 22.0,
        };
        self.draw_address_value(&ip_text, ip_rect, true);

        let meta_y = content.top + 20.0;
        let meta_h = (content.bottom - meta_y).max(SUB_ROW);
        let mut loc_left = value_left;
        let mut text = location.to_owned();
        if let Some(code) = row.country {
            let width = measure_ui_text(self.gfx, self.family, location, 11.5, DWRITE_FONT_WEIGHT_NORMAL, meta_h);
            let flag_w = 19.0;
            let flag_x = (content.right - width - flag_w - 7.0).max(value_left);
            if flags::draw_flag(self.gfx, code, flag_x, meta_y + (meta_h - 13.0) * 0.5, flag_w, 13.0, self.pal) {
                loc_left = flag_x + flag_w + 5.0;
            } else if row.location.is_some() {
                text = format!("{code} · {location}");
            }
        }
        draw_label(
            self.gfx,
            self.family,
            &text,
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            D2D_RECT_F { left: loc_left, top: meta_y, right: content.right, bottom: content.bottom },
            hex_color(self.pal.muted),
        );
    }

    fn draw_address_value(&self, text: &str, value: D2D_RECT_F, primary: bool) {
        let weight = if primary { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
        let color = hex_color(if primary { self.pal.ink } else { self.pal.muted });
        let draw = |line: &str, size, bounds| {
            draw_label(self.gfx, self.family, line, size, weight, DWRITE_TEXT_ALIGNMENT_TRAILING, bounds, color);
        };
        let fit = |line: &str, size: f32, h: f32| {
            let width = measure_ui_text(self.gfx, self.family, line, size, weight, h);
            size * ((value.right - value.left - 2.0) / width.max(1.0)).clamp(0.0, 1.0)
        };
        let size = fit(text, 12.0, value.bottom - value.top);
        if size < 10.0 && text.contains(':') {
            // Merged address labels leave less space. Fit both IPv6 halves to the same size.
            if let Some(split) = address_break(text) {
                let h = (value.bottom - value.top) * 0.5;
                let mid = value.top + h;
                let size = fit(&text[..split], 10.0, h).min(fit(&text[split..], 10.0, h));
                draw(&text[..split], size, D2D_RECT_F { bottom: mid, ..value });
                draw(&text[split..], size, D2D_RECT_F { top: mid, ..value });
                return;
            }
        }
        draw(text, size, value);
    }

    fn copy_address(&mut self, label: &str, text: &str, y: f32, h: f32, primary: bool) -> f32 {
        let content = self.action_row(y, h, Icon::Copy, PopupAction::Copy(text.to_owned()));
        let label_w = measure_ui_text(self.gfx, self.family, label, 12.0, DWRITE_FONT_WEIGHT_NORMAL, ROW);
        let value_left = content.left + label_w + 8.0;
        let row = D2D_RECT_F { bottom: content.top + ROW - 4.0, ..content };
        self.label(label, D2D_RECT_F { right: value_left - 5.0, ..row }, false);
        self.draw_address_value(text, D2D_RECT_F { left: value_left, ..row }, primary);
        content.right
    }

    fn pair_row(&self, left: &str, right: &str, y: f32, bold_right: bool) {
        let value_left = self.left + 8.0 + measure_ui_text(
            self.gfx, self.family, left, 12.0, DWRITE_FONT_WEIGHT_NORMAL, INFO_ROW,
        );
        draw_label(
            self.gfx,
            self.family,
            left,
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            rect(self.left, y, value_left - 8.0, INFO_ROW),
            hex_color(self.pal.muted),
        );
        draw_label_tabular(
            self.gfx,
            self.family,
            right,
            12.0,
            if bold_right { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            rect(value_left, y, self.right, INFO_ROW),
            hex_color(if bold_right {
                self.pal.ink
            } else {
                self.pal.muted
            }),
        );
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
}

fn service_text(status: ServiceStatus, compact: bool) -> String {
    match status {
        ServiceStatus::Pending => "检测中…".into(),
        ServiceStatus::Failed => "检测失败".into(),
        ServiceStatus::Response { ms, code: 200..=399 } => format!("{ms} ms"),
        ServiceStatus::Response { code, .. } if compact => format!("HTTP {code}"),
        ServiceStatus::Response { ms, code } => format!("HTTP {code} · {ms} ms"),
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

fn address_break(text: &str) -> Option<usize> {
    text.match_indices(':')
        .map(|(i, _)| i + 1)
        .filter(|&i| i < text.len() && !text[i..].starts_with(':'))
        .min_by_key(|&i| (2 * i).abs_diff(text.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::ServiceLabel::{Address, Name};
    use crate::config::CustomService;
    use crate::monitor::network::{IpEndpoint, SERVICES};

    // A 244 DIP popup leaves 220 DIP for the card. Hit regions use logical coordinates.
    fn narrow_card_hits(monitor: &MonitorModule, prefs: &Prefs, card: &str) -> Vec<PopupHit> {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};
        let mut gfx = Graphics::new().unwrap();
        gfx.ui_font_scale = 14.0 / 12.0;
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        let h = height(monitor, prefs, card);
        let pal = palette_with_scheme(1, 0);
        let mut hits = Vec::new();
        let result = gfx.paint_dc_buffered(dc, 440, (h * 2.0).ceil() as i32, 192.0, |g, _, _| {
            draw(g, None, &pal, monitor, prefs, card, 0.0, 0.0, 220.0, &mut hits);
        });
        unsafe { let _ = DeleteDC(dc); }
        result.unwrap();
        for (i, hit) in hits.iter().enumerate() {
            let r = hit.rect;
            assert!(0.0 <= r.left && r.left < r.right && r.right <= 220.0);
            assert!(0.0 <= r.top && r.top < r.bottom && r.bottom <= h);
            assert!(hits[..i].iter().all(|other| layout::intersects(r, other.rect).is_none()));
        }
        hits
    }

    #[test]
    fn public_addresses_merge_metadata_and_copy_each_unique_ip_once() {
        let v4 = "198.51.100.240".parse::<IpAddr>().unwrap();
        let v4_proxy = "203.0.113.10".parse::<IpAddr>().unwrap();
        let v6 = "2001:db8:abcd:1111:2222:3333:4444:5555".parse::<IpAddr>().unwrap();
        let bare = |ip| IpEndpoint { ip, country_code: None, location: None };
        let same_v4 = PublicIps {
            direct: Some(IpEndpoint { country_code: Some("CN".into()), ..bare(v4) }),
            v4: Some(IpEndpoint { location: Some("福建 厦门".into()), ..bare(v4) }),
            v6: Some(bare(v6)),
        };
        let rows = public_rows(Some(&same_v4));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "公网 IPv4");
        assert_eq!(rows[0].country, Some("CN"));
        assert_eq!(rows[0].location, Some("福建 厦门"));
        assert_eq!(rows[1].label, "出口 IPv6");

        let split = PublicIps {
            direct: Some(IpEndpoint { country_code: Some("CN".into()), location: Some("福建 厦门 · 联通".into()), ..bare(v4) }),
            v4: Some(IpEndpoint { country_code: Some("US".into()), location: Some("Los Angeles · DMIT".into()), ..bare(v4_proxy) }),
            v6: Some(IpEndpoint { country_code: Some("US".into()), location: Some("Los Angeles · DMIT".into()), ..bare(v6) }),
        };
        let split_rows = public_rows(Some(&split));
        assert_eq!(
            split_rows.iter().map(|r| r.label).collect::<Vec<_>>(),
            ["直连 IPv4", "出口 IPv4", "出口 IPv6"]
        );
        let same_country = PublicIps {
            v6: Some(IpEndpoint { country_code: Some("CN".into()), ..bare(v6) }),
            ..split
        };
        assert_eq!(public_rows(Some(&same_country))[2].label, "出口 IPv6");
        let dual_stack = PublicIps { direct: Some(bare(v6)), v4: Some(bare(v4)), v6: None };
        assert_eq!(public_rows(Some(&dual_stack)).iter().map(|r| r.label).collect::<Vec<_>>(),
            ["直连 IPv6", "出口 IPv4"]);

        let same_v6 = PublicIps { direct: Some(bare(v6)), v4: None, v6: Some(bare(v6)) };
        assert_eq!(public_rows(Some(&same_v6))[0].label, "公网 IPv6");
        let only_exit = PublicIps { v4: Some(bare(v4)), ..Default::default() };
        let prefs = Prefs::default();
        let mut monitor = MonitorModule::new();
        for (results, expected) in [
            (None, vec![]),
            (Some(PublicIps::default()), vec![]),
            (Some(same_v4), vec![(v4, ROW + SUB_ROW - 2.0), (v6, ROW)]),
            (Some(same_v6), vec![(v6, ROW)]),
            (Some(only_exit), vec![(v4, ROW)]),
        ] {
            if let Some(data) = results { monitor.network.set_preview_data(data); }
            let hits = narrow_card_hits(&monitor, &prefs, "quality");
            assert_eq!(hits.len(), expected.len() + 1);
            assert_eq!(hits[0].action, PopupAction::RefreshNetwork(true));
            assert!(hits[0].rect.bottom <= QUALITY_PAD_T + PUBLIC_HEAD);
            let mut y = QUALITY_PAD_T + PUBLIC_HEAD;
            if expected.is_empty() {
                y += ROW;
            } else {
                for (hit, (ip, row_h)) in hits[1..].iter().zip(expected) {
                    assert_eq!(hit.action, PopupAction::Copy(ip.to_string()));
                    assert_eq!(hit.rect.top, y + 2.0);
                    y += row_h;
                    assert_eq!(hit.rect.bottom, y - 2.0);
                }
            }
            assert_eq!(quality_height(&monitor, &prefs), y + CARD_PAD_B);
        }
    }

    #[test]
    fn adapter_switches_keep_tab_hits_and_copy_targets_in_sync() {
        let prefs = Prefs::default();
        let mut monitor = MonitorModule::new();
        monitor.sample();
        for (count, active, selected) in [(1, 1, 1), (3, 2, 2), (4, 4, 4), (1, 4, 1)] {
            monitor.latest.as_mut().unwrap().interfaces = (1..=count).map(|id| InterfaceStat {
                luid: id, name: format!("WLAN {id}"), is_hardware: id == 1,
                up_bps: 1024.0, down_bps: 2048.0, sent: 0, received: 0,
                ipv4: Some(format!("192.0.2.{id}")),
            }).collect();
            monitor.network.active_adapter = Some(active);
            let hits = narrow_card_hits(&monitor, &prefs, "interfaces");
            let tabs: Vec<_> = hits.iter().filter_map(|hit| match hit.action {
                PopupAction::SelectAdapter(id) => Some(id),
                _ => None,
            }).collect();
            let mut expected_h = ADAPTER_HEAD_H + ROW + ROW + CARD_PAD_B;
            if count == 1 {
                assert!(tabs.is_empty());
            } else {
                assert_eq!(tabs, (1..=count).collect::<Vec<_>>());
                expected_h += tabs.len().div_ceil(TAB_COLS) as f32 * tabs::ROW_H + 6.0 + INFO_ROW;
            }
            assert_eq!(interfaces_height(&monitor), expected_h);
            let ip = format!("192.0.2.{selected}");
            assert!(hits.iter().any(|h| h.action == PopupAction::Copy(format!("WLAN {selected}\r\nIPv4: {ip}"))));
            assert_eq!(hits.last().unwrap().action, PopupAction::Copy(ip));
            assert_eq!(hits.len(), tabs.len() + 2);
        }
    }

    #[test]
    fn service_heading_shows_the_active_interval_without_adding_rows() {
        let mut prefs = Prefs::default();
        prefs.toggle_service("google");
        let monitor = MonitorModule::new();
        let height = quality_height(&monitor, &prefs);
        for (secs, heading) in crate::config::SERVICE_INTERVALS.into_iter().zip([
            "HTTPS 响应时间", "每 10 秒测速", "每 30 秒测速", "每分钟测速", "每 5 分钟测速",
        ]) {
            prefs.service_interval_secs = secs;
            assert_eq!(service_heading(&prefs), heading);
            assert_eq!(quality_height(&monitor, &prefs), height);
        }
    }

    #[test]
    fn mixed_service_order_keeps_disabled_rows_hidden_and_restores_their_positions() {
        let mut prefs = Prefs::default();
        let router = "http://router.example:8080/status";
        prefs.custom_services.push(CustomService {
            url: router.into(), name: "家庭路由器".into(), enabled: true,
        });
        prefs.toggle_service("google");
        prefs.toggle_service("github");
        let monitor = MonitorModule::new();
        let h = quality_height(&monitor, &prefs);
        assert!(prefs.move_service(router, "google", true));
        assert_eq!(service_rows(&prefs).collect::<Vec<_>>(), [
            ("google", Name("Google")), (router, Name("家庭路由器")), ("github", Name("GitHub")),
        ]);
        assert_eq!(quality_height(&monitor, &prefs), h);
        prefs.custom_services[0].enabled = false;
        assert_eq!(service_rows(&prefs).map(|(key, _)| key).collect::<Vec<_>>(), ["google", "github"]);
        assert_eq!(quality_height(&monitor, &prefs), h - SERVICE_ROW);
        assert!(prefs.move_service("github", "google", false));
        prefs.custom_services[0].enabled = true;
        assert_eq!(service_rows(&prefs).map(|(key, _)| key).collect::<Vec<_>>(), ["github", "google", router]);
    }

    #[test]
    fn service_labels_keep_full_lookup_keys_and_only_hide_default_https_and_root_slash() {
        let mut prefs = Prefs::default();
        prefs.custom_services.extend([
            CustomService { url: "https://example.org/".into(), name: String::new(), enabled: true },
            CustomService { url: "http://example.org/".into(), name: "  ".into(), enabled: false },
            CustomService { url: "https://example.org:8443/Status/".into(), name: String::new(), enabled: true },
        ]);
        assert_eq!(service_heading(&prefs), "HTTPS 响应时间");
        assert_eq!(service_rows(&prefs).collect::<Vec<_>>(), [
            ("https://example.org/", Address("example.org")),
            ("https://example.org:8443/Status/", Address("example.org:8443/Status/")),
        ]);
        prefs.toggle_service("google");
        prefs.custom_services[1].enabled = true;
        assert_eq!(service_heading(&prefs), "响应时间");
        assert_eq!(service_rows(&prefs).collect::<Vec<_>>(), [
            ("google", Name("Google")),
            ("https://example.org/", Address("example.org")),
            ("http://example.org/", Address("http://example.org")),
            ("https://example.org:8443/Status/", Address("example.org:8443/Status/")),
        ]);
    }

    #[test]
    fn matching_display_names_keep_independent_results_and_http_detection() {
        let mut prefs = Prefs::default();
        let mut monitor = MonitorModule::new();
        let first = "https://example.org/health";
        let second = "http://router.example:8080/status";
        for (url, ms) in [(first, 91), (second, 7)] {
            prefs.custom_services.push(CustomService { url: url.into(), name: " 家庭网络 ".into(), enabled: true });
            monitor.network.set_service_preview(url, ServiceStatus::Response { ms, code: 200 });
        }
        assert_eq!(service_heading(&prefs), "响应时间");
        let rows = service_rows(&prefs)
            .map(|(key, label)| (label, monitor.network.service_status(key)))
            .collect::<Vec<_>>();
        assert_eq!(rows, [
            (Name("家庭网络"), ServiceStatus::Response { ms: 91, code: 200 }),
            (Name("家庭网络"), ServiceStatus::Response { ms: 7, code: 200 }),
        ]);
        prefs.custom_services[1].name.clear();
        assert_eq!(service_rows(&prefs).nth(1), Some((second, Address("http://router.example:8080/status"))));
    }

    #[test]
    fn narrow_address_labels_keep_the_scheme_and_path_ending() {
        let fits = |s: &str| s.chars().count() <= 20;
        assert!(compact_address("example.org", fits).is_none());
        let short = compact_address("http://example.org/long/path/to/health", fits).unwrap();
        assert!(fits(&short) && short.starts_with("http://") && short.ends_with("health"));
        assert!(short.contains('…'));
    }

    #[test]
    fn service_column_fits_mixed_statuses_and_copy_rows_keep_the_text_edge() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};
        let mut gfx = Graphics::new().unwrap();
        gfx.ui_font_scale = 14.0 / 12.0;
        let pal = palette_with_scheme(1, 0);
        let mut hits = Vec::new();
        let mut view = View { gfx: &gfx, family: None, pal: &pal, left: 14.0, right: 348.0, hits: &mut hits };
        let readings = [
            ServiceStatus::Response { ms: 38, code: 200 },
            ServiceStatus::Response { ms: 1248, code: 200 },
            ServiceStatus::Response { ms: 470, code: 503 },
            ServiceStatus::Failed,
        ].map(|s| service_text(s, false));
        let width = view.service_value_width(readings.iter().map(String::as_str));
        let fmt = gfx.text_format(None, gfx.ui_size(12.0, 20.0), DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER).unwrap();
        assert!(readings.iter().all(|s| gfx.measure_tabular_width(s, &fmt) <= width));
        assert_eq!(view.service_value_width(readings.iter().rev().map(String::as_str)), width);
        assert_eq!(view.service_value_width(["38 ms"].into_iter()),
            view.service_value_width(["1248 ms"].into_iter()));

        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        gfx.paint_dc_buffered(dc, 362, 48, 96.0, |_, _, _| {
            let content = view.action_row(0.0, ROW, Icon::Copy, PopupAction::Copy("192.0.2.1".into()));
            assert_eq!(content.left, view.left);
            assert!(content.right < view.right);
            assert_eq!(view.hits[0].rect.left, view.left - 2.0);
        }).unwrap();
        unsafe { let _ = DeleteDC(dc); }
    }

    #[test]
    fn service_rows_are_read_only_and_only_take_space_when_enabled() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};
        let mut monitor = MonitorModule::new();
        let mut prefs = Prefs::default();
        let base = quality_height(&monitor, &prefs);
        assert_eq!(base, QUALITY_PAD_T + PUBLIC_HEAD + ROW + CARD_PAD_B);
        let gfx = Graphics::new().unwrap();
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        let pal = palette_with_scheme(1, 0);
        let url = "https://example.org/long/path/to/health";
        prefs.custom_services.push(CustomService {
            url: url.into(), name: "家庭网络设备与服务状态检测入口".into(), enabled: false,
        });
        for (presets, custom) in [(0, false), (0, true), (1, false), (1, true), (SERVICES.len(), true)] {
            prefs.network_services = SERVICES.iter().take(presets).map(|s| s.id.to_owned()).collect();
            prefs.custom_services[0].enabled = custom;
            let count = presets + usize::from(custom);
            let h = quality_height(&monitor, &prefs);
            let extra = if count == 0 {
                0.0
            } else {
                CARD_HEAD + SERVICE_ROW * count as f32 + DIVIDER_H
            };
            assert_eq!(h, base + extra);
            monitor.network.set_service_preview("google", ServiceStatus::Response { ms: 50, code: 200 });
            monitor.network.set_service_preview(url, ServiceStatus::Response { ms: 1050, code: 403 });
            assert_eq!(quality_height(&monitor, &prefs), h);
            let mut hits = Vec::new();
            gfx.paint_dc_buffered(dc, 220, h as i32, 96.0, |g, _, _| {
                draw(g, None, &pal, &monitor, &prefs, "quality", 0.0, 0.0, 220.0, &mut hits);
            }).unwrap();
            if count == 0 {
                assert_eq!(hits.len(), 1);
                assert_eq!(hits[0].action, PopupAction::RefreshNetwork(true));
            } else {
                assert_eq!(hits.len(), 2);
                assert_eq!(hits[0].action, PopupAction::RefreshNetwork(false));
                assert_eq!(hits[1].action, PopupAction::RefreshNetwork(true));
            }
        }
        unsafe { let _ = DeleteDC(dc); }
    }

    #[test]
    fn wrapped_ipv6_keeps_groups_and_double_colons_together() {
        for (address, first) in [
            ("2001:db8:abc1:23de:45fa:678b:cdef:1234", "2001:db8:abc1:23de:"),
            ("2001:db8::abcd:1234", "2001:db8::"),
        ] {
            assert_eq!(address_break(address), Some(first.len()));
        }
    }

    #[test]
    fn link_speeds_use_decimal_bits_not_traffic_bytes() {
        assert_eq!(link_rate(0), "—");
        assert_eq!(link_rate(u64::MAX), "—");
        assert_eq!(link_rate(866_700_000), "866.7 Mbps");
        assert_eq!(link_rate(2_500_000_000), "2.50 Gbps");
    }

    #[test]
    fn tab_labels_trim_wsl_noise_and_keep_short_names() {
        assert_eq!(tab_label("WLAN", 2), "WLAN");
        assert_eq!(tab_label("FlClash", 2), "FlClash");
        assert_eq!(tab_label("FlClash Meta Tunnel", 2), "FlClash Meta Tunnel");
        assert_eq!(tab_label("vEthernet (WSL (Hyper-V firewall))", 3), "WSL");
    }

    #[test]
    fn adapter_detail_collapses_extra_addresses_and_splits_disconnected() {
        let up = Adapter {
            luid: 1,
            name: "WLAN".into(),
            kind: "Wi-Fi",
            status: "已连接",
            up: true,
            hardware: true,
            rx_link_bps: 1_441_200_000,
            tx_link_bps: 1_441_200_000,
            addresses: vec![
                "192.168.31.14:0".parse().unwrap(),
                "[fe80::1%12]:0".parse().unwrap(),
                "[2408:8248::1]:0".parse().unwrap(),
                "[2408:8248::2]:0".parse().unwrap(),
            ],
            dns: vec![
                "[fe80::2%12]:0".parse().unwrap(),
                "192.168.31.1:0".parse().unwrap(),
            ],
            gateways: vec!["192.168.31.1:0".parse().unwrap()],
            wifi: None,
        };
        let down = Adapter {
            luid: 2,
            name: "以太网".into(),
            kind: "以太网",
            status: "未连接",
            up: false,
            hardware: true,
            rx_link_bps: 0,
            tx_link_bps: 0,
            addresses: Vec::new(),
            dns: Vec::new(),
            gateways: Vec::new(),
            wifi: None,
        };
        let up_row = Interface { stat: None, adapter: Some(&up) };
        let down_row = Interface { stat: None, adapter: Some(&down) };

        let (primary, extra) = up_row.address_groups();
        assert_eq!(primary.len(), 4);
        let (visible, hidden) = up_row.visible_addresses();
        assert_eq!(hidden, extra);
        assert_eq!(visible.len(), 3);
        assert!(visible[2].0.contains("网关") && visible[2].0.contains("DNS"));
        assert_eq!(primary[1].1, "2408:8248::1");
        assert_eq!(primary[3].1, "192.168.31.1");
        assert_eq!(extra.len(), 3);
        assert_eq!(
            up_row.detail_height(true, false) - up_row.detail_height(false, false),
            3.0 * ROW
        );

        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};

        let gfx = Graphics::new().unwrap();
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        let pal = palette_with_scheme(1, 0);
        let mut hits = Vec::new();
        gfx.paint_dc_buffered(dc, 250, up_row.detail_height(true, false).ceil() as i32, 96.0, |g, _, _| {
            let mut view = View {
                gfx: g,
                family: None,
                pal: &pal,
                left: CARD_PAD,
                right: 250.0 - CARD_PAD,
                hits: &mut hits,
            };
            view.draw_selected_adapter(&up_row, true, false, 0.0);
        }).unwrap();
        unsafe { let _ = DeleteDC(dc); }
        assert!(hits.iter().any(|h| h.action == PopupAction::OpenUrl("ms-settings:privacy-location")));
        assert!(hits.iter().any(|h| h.action == PopupAction::ToggleAdapterAddresses));
        assert!(!hits.iter().any(|h| h.action == PopupAction::OpenUrl("ms-settings:network-status")));
        assert_eq!(hits.iter().filter(|h| matches!(h.action, PopupAction::Copy(_))).count(), 7);
        assert_eq!(hits.iter().filter(|h| matches!(&h.action, PopupAction::Copy(ip) if ip == "192.168.31.1")).count(), 1);
        let copy = up_row.copy_text();
        assert!(copy.contains("网关: 192.168.31.1") && copy.contains("DNS: 192.168.31.1"));
        for (i, hit) in hits.iter().enumerate() {
            assert!(hit.rect.bottom <= up_row.detail_height(true, false));
            assert!(hits[..i].iter().all(|other| layout::intersects(hit.rect, other.rect).is_none()));
        }

        let all = [up_row, down_row];
        let (connected, disconnected) = split_interfaces(&all);
        assert_eq!(connected.len(), 1);
        assert_eq!(disconnected.len(), 1);

        let mut separate = up;
        separate.dns = vec!["192.168.31.2:0".parse().unwrap()];
        let iface = Interface { stat: None, adapter: Some(&separate) };
        assert_eq!(iface.visible_addresses(), iface.address_groups());
    }
}
