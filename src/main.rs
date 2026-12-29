#![windows_subsystem = "windows"]

mod ai;
mod alerts;
mod config;
mod crypto;
mod http;
mod monitor;
mod power;
mod theme;
mod ui;
mod update;
mod weather;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, ScreenToClient, PAINTSTRUCT};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE,
    VK_TAB, VK_SHIFT, VK_LEFT, VK_RIGHT, VK_RETURN, VK_SPACE, VK_PRIOR, VK_NEXT, VK_UP, VK_DOWN,
    VK_HOME, VK_END, SetFocus, GetCapture, VIRTUAL_KEY,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW, GetMessageW, GetSystemMetrics,
    KillTimer, GetCursorPos, LoadCursorW, LoadImageW, PostMessageW, PostQuitMessage,
    RegisterClassExW, RegisterWindowMessageW, SetTimer, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    EN_CHANGE, HICON, HTCLIENT, IDC_ARROW, IDC_HAND, IMAGE_ICON, LR_SHARED, MINMAXINFO, MSG, SM_CXICON, SM_CXSMICON,
    SW_SHOWNORMAL, WA_INACTIVE, WM_ACTIVATE, WM_CLOSE, WM_CONTEXTMENU, WM_NCDESTROY, WM_COMMAND,
    WM_DESTROY, WM_ENDSESSION, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_CANCELMODE, WM_CAPTURECHANGED, WM_CTLCOLOREDIT, WM_DPICHANGED, SetWindowPos,
    SWP_NOZORDER, SWP_NOACTIVATE, WM_PAINT, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_SIZE, WM_TIMER,
    SetCursor, WM_SETCURSOR, WNDCLASSEXW,
};

use ai::{AiModule, WM_AI_DONE};
use config::{Prefs, MONITOR_KEYS, MONITOR_TABS};
use monitor::{MonitorModule, MONITOR_COLORS, MONITOR_LABELS};
use power::{PowerModule, WM_POWER_DONE};
use ui::meter::{CellContent, StripItem};
use ui::popup::{DetailPopup, PopupAction};
use ui::settings::SettingsWindow;
use ui::taskbar::{BandTooltip, HitTarget, TaskbarBand, WM_SCAN_DONE};
use ui::tray::{
    show_band_menu, show_tray_menu, sync_menu_theme, BalloonTarget, TrayIcon, CMD_BAND_DETAIL, CMD_BAND_HIDE,
    CMD_BAND_SETTINGS, CMD_CHECK_UPDATE, CMD_EXIT, CMD_NEXT_PAGE, CMD_OPEN_AI, CMD_OPEN_CONFIG, CMD_OPEN_DEVICES,
    CMD_OPEN_SETTINGS, CMD_PREV_PAGE, CMD_REFRESH_ALL, NIN_BALLOONHIDE, NIN_BALLOONTIMEOUT, NIN_BALLOONUSERCLICK, WM_TRAY_ICON,
};
use ui::{to_wide, Graphics};
use update::{apply, UpdateModule, WM_UPDATE_APPLY_DONE, WM_UPDATE_DONE, WM_UPDATE_PROGRESS};
use weather::{describe_code, WeatherModule, WM_CITY_SEARCH_DONE, WM_WEATHER_DONE};

const HOST_CLASS: &str = "StatBarRustHost";
const BAND_CLASS: &str = "StatBarRustBand";
const TOOLTIP_CLASS: &str = "StatBarRustTooltip";
const POPUP_CLASS: &str = "StatBarRustPopup";
const SETTINGS_CLASS: &str = "StatBarRustSettings";

const WM_REDRAW_DETAIL: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 16;
const TIMER_SAMPLE: usize = 1;
const TIMER_TASKBAR: usize = 2;
const TIMER_WEATHER_ANIM: usize = 3;
const TIMER_TOOLTIP: usize = 4;
const TIMER_DRAG_PAGE: usize = 5;
const TIMER_APP_PRIME: usize = 6;
const TIMER_RAIL_AUTOSCROLL: usize = 7;
const TIMER_STARTUP_CHECK: usize = 8;
const TIMER_FEEDBACK: usize = 9;
const TIMER_CHART_SLIDE: usize = 10;

struct AppState {
    prefs: Prefs,
    monitor: MonitorModule,
    alerts: alerts::Alerts,
    weather: WeatherModule,
    power: PowerModule,
    ai: AiModule,
    update: UpdateModule,
    gfx: Graphics,
    host_hwnd: HWND,
    band: TaskbarBand,
    tooltip: BandTooltip,
    popup: DetailPopup,
    settings: SettingsWindow,
    tray: Option<TrayIcon>,
    taskbar_created_msg: u32,
    show_settings_msg: u32,
    all_items: Vec<StripItem>,
    visible_items: Vec<StripItem>,
    tracking_leave: bool,
    popup_tracking_leave: bool,
    pressed_band: HitTarget,
    mouse_down_x: i32,
    dragging: bool,
    weather_anim_running: bool,
    popup_closed_key: Option<String>,
    popup_closed_at: Option<Instant>,
    drag_page_armed: bool,
    rail_autoscroll_running: bool,
    startup_space_notified: bool,
}

impl AppState {
    fn rebuild_items(&mut self) {
        let mut all = Vec::new();

        // 1. System Monitor indicators
        let disk_tip = self.monitor.latest.as_ref().and_then(|snap| snap.primary_volume())
            .map(|volume| format!("{} 已用空间", volume.name));
        let tips = [
            "CPU 使用率",
            "内存使用率",
            "GPU 使用率",
            disk_tip.as_deref().unwrap_or("磁盘已用空间"),
            "上方为上传速度，下方为下载速度",
        ];
        for i in 0..MONITOR_KEYS.len() {
            let key = MONITOR_KEYS[i].to_string();
            let content = if key == "system:NET" {
                let (up, down) = self.monitor.network_rates(self.prefs.network_all_interfaces);
                CellContent::Network { up, down }
            } else {
                CellContent::Gauge {
                    label: MONITOR_LABELS[i].to_string(),
                    reading: self.monitor.reading_for(&key),
                    percent: self.monitor.percent_for(&key),
                    accent: MONITOR_COLORS[i],
                }
            };
            all.push(StripItem {
                key,
                title: MONITOR_TABS[i].to_string(),
                hint: tips[i].to_string(),
                content,
            });
        }

        // 2. Weather indicator
        let w_cur = self.weather.data.as_ref().map(|f| &f.current);
        let w_hint = match w_cur {
            Some(c) => format!(
                "{}  {:.0}°C{}",
                describe_code(c.weather_code),
                c.temperature_2m,
                if self.weather.failed { " · 上次更新" } else { "" }
            ),
            None => if self.weather.failed {
                "天气更新失败"
            } else {
                "天气加载中"
            }
            .into(),
        };
        all.push(StripItem {
            key: "weather".into(),
            title: format!("天气 · {}", self.prefs.city),
            hint: w_hint,
            content: CellContent::Weather {
                city: self.prefs.city.clone(),
                temp: w_cur.map(|c| c.temperature_2m),
                weather_code: w_cur.map(|c| c.weather_code),
                is_day: w_cur.map_or(1, |c| c.is_day),
                stale: self.weather.failed,
            },
        });

        // 3. AI Subscription indicators
        for ind in self.ai.indicators(&self.prefs) {
            all.push(StripItem {
                key: ind.key,
                title: ind.name,
                hint: ind.hint,
                content: CellContent::Gauge {
                    label: ind.label,
                    reading: ind.reading,
                    percent: ind.level,
                    accent: ind.accent,
                },
            });
        }

        // 4. Power (PC) & Battery Hub (Peripherals) indicators
        for src in self.power.sources(&self.prefs) {
            let title = if src.id == "pc" {
                src.name.clone()
            } else {
                format!("设备电量 · {}", src.name)
            };
            all.push(StripItem {
                key: src.key,
                title,
                hint: format!("{} · {}", src.reading, src.status),
                content: CellContent::Gauge {
                    label: src.label,
                    reading: src.reading,
                    percent: src.level.map(|v| v as f64),
                    accent: src.accent,
                },
            });
        }

        all.sort_by_key(|it| self.prefs.position(&it.key));
        self.visible_items = all
            .iter()
            .filter(|it| self.prefs.shown(&it.key))
            .cloned()
            .collect();
        self.all_items = all;
    }

    fn sync_ui(&mut self) {
        self.gfx.ui_font_scale = self.prefs.ui_font_scale();
        self.rebuild_items();
        if self.popup.sync_device_selection(&self.power, &self.prefs) {
            self.band.active_key = self.popup.active_key.clone();
        }
        self.band
            .refresh(&self.gfx, &self.visible_items, &self.prefs, std::ptr::null());
        if self.popup.is_open() {
            self.redraw_popup();
        }
        if self.settings.is_open() {
            self.settings.invalidate();
        }
        self.update_weather_anim_timer();
    }

    fn update_weather_anim_timer(&mut self) {
        let should_anim = self.prefs.weather_icon_mode == 2 && self.gfx.animations_enabled
            && self.weather.data.is_some()
            && (self.band.has_visible_weather()
                || self.popup.active_key.as_deref() == Some("weather"));
        if should_anim && !self.weather_anim_running {
            self.weather_anim_running = true;
            unsafe {
                let _ = SetTimer(self.host_hwnd, TIMER_WEATHER_ANIM, 350, None);
            }
        } else if !should_anim && self.weather_anim_running {
            self.weather_anim_running = false;
            unsafe {
                let _ = KillTimer(self.host_hwnd, TIMER_WEATHER_ANIM);
            }
        }
    }

    fn tick_sample(&mut self) {
        let need_monitor = self.prefs.any_monitor_visible()
            || self.prefs.alerts.needs_monitor()
            || self.prefs.shown("power:pc")
            || self
                .popup
                .active_key
                .as_deref()
                .is_some_and(|k| k.starts_with("system:") || k.starts_with("power:"))
            || self.settings.is_open();

        if !need_monitor {
            self.monitor.clear_when_paused();
        } else {
            self.monitor.sample();
            self.monitor.save_history_if_due(Prefs::config_dir());
            if let Some(ref snap) = self.monitor.latest {
                self.power.record_watt_sample(snap.cpu_power_w, snap.gpu_power_w);
            }
            if let Some(k) = &self.popup.active_key {
                self.monitor.sample_apps(k, &self.prefs);
            }
        }
        self.check_alerts();
        self.sync_ui();
        self.update_tray_tip();
    }

    fn check_alerts(&mut self) {
        if let Some(tray) = &mut self.tray {
            let notices = self.alerts.check(&self.prefs, &self.monitor, &self.ai);
            let battery = self.power.check_low_battery_alerts(&self.prefs);
            tray.discard_resolved(&self.alerts, |id| self.power.low_battery_active(id, &self.prefs));
            for (key, title, body) in battery { tray.notify_detail(key, &title, &body); }
            for alert in notices { tray.notify_alert(alert); }
        }
    }

    fn sync_network(&mut self, force: bool, public_ip: bool) {
        self.sync_network_parts(force, force, public_ip);
    }

    fn sync_network_parts(&mut self, force_adapters: bool, force_services: bool, public_ip: bool) {
        let open = self.popup.active_key.as_deref() == Some("system:NET");
        let details = open && self.prefs.card_visible("system:NET", "interfaces");
        let quality = open && self.prefs.card_visible("system:NET", "quality");
        let network = &mut self.monitor.network;
        if !details && !quality {
            network.clear();
            return;
        }
        network.set_details_enabled(details);
        if quality {
            network.sync_services(self.host_hwnd, &self.prefs.network_services,
                &self.prefs.custom_services, force_services, self.prefs.service_interval_secs);
        } else {
            network.clear_private();
        }
        let query_public = quality && (public_ip || network.needs_auto_public());
        network.poll(self.host_hwnd, force_adapters, query_public);
    }

    fn tick_background_modules(&mut self) {
        self.sync_network(false, false);
        if let Some(tray) = &mut self.tray { tray.pump(); }
        self.update.poll_if_due(self.host_hwnd, &self.prefs);
        // Weather polling (paused if hidden and popup/settings closed)
        if self.prefs.shown("weather")
            || self.popup.active_key.as_deref() == Some("weather")
            || self.settings.is_open()
        {
            self.weather.poll_if_due(self.host_hwnd, &self.prefs, false);
        }

        // Alerts are independent of taskbar visibility.
        if self.prefs.low_battery_alert
            || self.power.data.is_none()
            || self.power.any_visible(&self.prefs)
            || self
                .popup
                .active_key
                .as_deref()
                .map_or(false, |k| k.starts_with("power:"))
            || self.settings.is_open()
        {
            self.power.poll_if_due(self.host_hwnd, false);
        }

        // An expired or hidden indicator must not prevent discovery of its next period.
        let now = ai::model::now_unix();
        if self.prefs.alerts.needs_ai()
            || self.ai.services.is_empty()
            || self.ai.services.iter().any(|s| !s.limits.is_empty() && !s.limits.iter().any(|q| q.valid(now)))
            || self.visible_items.iter().any(|it| it.key.starts_with("ai:"))
            || self.popup.active_key.as_deref().is_some_and(|k| k.starts_with("ai:"))
            || self.settings.is_open()
        {
            self.ai.poll_if_due(self.host_hwnd, false);
        }
    }

    fn update_tray_tip(&self) {
        let Some(ref tray) = self.tray else {
            return;
        };
        let mut parts = Vec::new();
        if self.prefs.shown("system:CPU") {
            parts.push(format!("CPU {}", self.monitor.reading_for("system:CPU")));
        }
        if self.prefs.shown("system:MEM") {
            parts.push(format!("内存 {}", self.monitor.reading_for("system:MEM")));
        }
        if self.prefs.shown("system:GPU") && parts.len() < 3 {
            parts.push(format!("GPU {}", self.monitor.reading_for("system:GPU")));
        }
        if self.prefs.shown("weather") && parts.len() < 4 {
            if let Some(ref f) = self.weather.data {
                parts.push(format!("{} {:.0}°C", self.prefs.city, f.current.temperature_2m));
            }
        }
        if parts.is_empty() {
            if let Some(first) = self.visible_items.first() {
                let extra = first.hint.lines().next().unwrap_or("");
                if !extra.is_empty() {
                    parts.push(format!("{} {}", first.title, extra));
                } else {
                    parts.push(first.title.clone());
                }
            }
        }
        let tip = if parts.is_empty() {
            "StatBar".to_string()
        } else {
            format!("StatBar · {}", parts.join("  "))
        };
        tray.set_tip(&tip);
    }

    fn hide_band_tooltip(&mut self) {
        unsafe {
            let _ = KillTimer(self.host_hwnd, TIMER_TOOLTIP);
        }
        self.tooltip.hide();
    }

    fn show_band_tooltip(&mut self) {
        if self.popup.is_open() || self.dragging || self.pressed_band != HitTarget::None {
            self.tooltip.hide();
            return;
        }
        match self.band.hovered.clone() {
            HitTarget::Item(key) => {
                if let (Some(item), Some(rect)) = (
                    self.visible_items.iter().find(|it| it.key == key),
                    self.band.item_screen_rect(&key),
                ) {
                    self.tooltip
                        .show(&self.gfx, &self.prefs, &item.title, &item.hint, rect);
                } else {
                    self.tooltip.hide();
                }
            }
            HitTarget::MoreButton => {
                if let Some(rect) = self.band.more_screen_rect() {
                    let (cur, total) = self.band.page_info();
                    let hint = format!("第 {cur}/{total} 页 · 点击或滚轮切换任务栏指标");
                    self.tooltip
                        .show(&self.gfx, &self.prefs, "任务栏翻页", &hint, rect);
                } else {
                    self.tooltip.hide();
                }
            }
            HitTarget::None => self.tooltip.hide(),
        }
    }

    fn disarm_drag_page(&mut self) {
        if self.drag_page_armed {
            self.drag_page_armed = false;
            unsafe {
                let _ = KillTimer(self.host_hwnd, TIMER_DRAG_PAGE);
            }
        }
    }

    fn sync_rail_autoscroll_timer(&mut self) {
        let want = self.settings.is_reordering();
        if want && !self.rail_autoscroll_running {
            self.rail_autoscroll_running = true;
            unsafe {
                let _ = SetTimer(self.host_hwnd, TIMER_RAIL_AUTOSCROLL, 60, None);
            }
        } else if !want && self.rail_autoscroll_running {
            self.rail_autoscroll_running = false;
            unsafe {
                let _ = KillTimer(self.host_hwnd, TIMER_RAIL_AUTOSCROLL);
            }
        }
    }

    fn reset_sample_timer(&self) {
        unsafe {
            let _ = KillTimer(self.host_hwnd, TIMER_SAMPLE);
            let _ = SetTimer(
                self.host_hwnd,
                TIMER_SAMPLE,
                (self.prefs.interval.max(1) as u32) * 1000,
                None,
            );
        }
    }

    fn redraw_popup(&mut self) {
        if let Some(key) = self.popup.active_key.as_deref() {
            self.ai.request_detail(key, self.host_hwnd);
        }
        self.popup.render(&self.gfx, &self.monitor, &self.weather, &self.power, &self.ai, &self.prefs);
    }

    fn close_popup(&mut self) {
        self.popup_tracking_leave = false;
        self.popup_closed_key = self.popup.active_key.clone();
        self.popup_closed_at = Some(Instant::now());
        unsafe {
            let _ = KillTimer(self.host_hwnd, TIMER_APP_PRIME);
        }
        self.popup.close();
        self.sync_network(false, false);
        self.monitor.clear_apps();
        self.band.active_key = None;
        self.band.render(&self.gfx, &self.visible_items, &self.prefs);
        self.update_weather_anim_timer();
    }

    fn open_detail_for_band(&mut self, key: String) {
        // Clicking the same indicator while its popup was open dismisses it via WA_INACTIVE right
        // before WM_LBUTTONUP arrives; debounce so the click cleanly closes instead of bouncing.
        if !self.popup.is_open()
            && self.popup_closed_key.as_deref() == Some(key.as_str())
            && self.popup_closed_at.is_some_and(|t| t.elapsed().as_millis() < 280)
        {
            self.popup_closed_key = None;
            self.popup_closed_at = None;
            return;
        }
        self.open_detail_for(key);
    }

    fn open_detail_for(&mut self, key: String) {
        self.hide_band_tooltip();
        if self.popup.active_key.as_ref() == Some(&key) && self.popup.is_open() {
            self.close_popup();
            return;
        }
        self.popup_closed_key = None;
        self.popup_closed_at = None;
        let anchor = self.band.item_screen_rect(&key).unwrap_or_else(|| {
            let mut p = windows::Win32::Foundation::POINT::default();
            let _ = unsafe { GetCursorPos(&mut p) };
            if let Some(tb) = self.band.taskbar_screen_rect() {
                let x = p.x.clamp(tb.left, tb.right);
                RECT { left: x, right: x, top: tb.top, bottom: tb.bottom }
            } else {
                RECT { left: p.x, right: p.x, top: p.y, bottom: p.y }
            }
        });
        unsafe {
            let _ = KillTimer(self.host_hwnd, TIMER_APP_PRIME);
        }
        self.monitor.clear_apps();
        if self.monitor.sample_apps(&key, &self.prefs) {
            unsafe { let _ = SetTimer(self.host_hwnd, TIMER_APP_PRIME, 350, None); }
        }
        if key.starts_with("power:") {
            self.power.poll_if_due(self.host_hwnd, true);
        } else if key.starts_with("ai:") {
            if key == ai::TOKEN_FALLBACK_KEY {
                let period = if self.prefs.token_fallback == 1 {
                    ai::magpie::MagpiePeriod::Week
                } else {
                    ai::magpie::MagpiePeriod::Today
                };
                self.ai.select_global_usage(period);
            } else {
                self.ai.sync_subscription_for_section(&key);
            }
            self.ai.poll_if_due(self.host_hwnd, false);
            self.ai.request_detail(&key, self.host_hwnd);
        }
        self.popup.open(
            key,
            anchor,
            &self.gfx,
            &self.monitor,
            &self.weather,
            &self.power,
            &self.ai,
            &self.prefs,
            std::ptr::null(),
        );
        self.sync_network(false, false);
        self.band.active_key = self.popup.active_key.clone();
        self.band.render(&self.gfx, &self.visible_items, &self.prefs);
        self.update_weather_anim_timer();
    }

    fn handle_tray_cmd(&mut self, cmd: u32) {
        match cmd {
            CMD_PREV_PAGE | CMD_NEXT_PAGE => {
                self.band.turn_page(if cmd == CMD_PREV_PAGE { -1 } else { 1 });
                self.band.refresh(&self.gfx, &self.visible_items, &self.prefs, std::ptr::null());
                self.update_weather_anim_timer();
            }
            CMD_OPEN_SETTINGS => {
                self.settings.open(None, &self.gfx, &self.prefs);
            }
            CMD_OPEN_AI => self.open_detail_for("ai:@overview".into()),
            CMD_OPEN_DEVICES => self.open_detail_for("power:@all".into()),
            CMD_REFRESH_ALL => {
                self.band.detach();
                self.weather.poll_if_due(self.host_hwnd, &self.prefs, true);
                self.power.poll_if_due(self.host_hwnd, true);
                self.ai.poll_if_due(self.host_hwnd, true);
                self.sync_network(true, false);
                self.tick_sample();
            }
            CMD_CHECK_UPDATE => {
                self.settings.open_updates(&self.gfx, &self.prefs);
                if !self.update.is_busy() && self.update.unskipped_available(&self.prefs).is_none() {
                    self.update.check_now(self.host_hwnd, &self.prefs, true);
                }
            }
            CMD_OPEN_CONFIG => {
                let dir = Prefs::config_dir();
                let _ = std::fs::create_dir_all(&dir);
                let verb = to_wide("open");
                let path = to_wide(&dir.to_string_lossy());
                unsafe {
                    ShellExecuteW(
                        HWND::default(),
                        PCWSTR(verb.as_ptr()),
                        PCWSTR(path.as_ptr()),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        SW_SHOWNORMAL,
                    );
                }
            }
            CMD_EXIT => self.quit(),
            _ => {}
        }
    }

    fn quit(&mut self) {
        self.monitor.save_history_to(&Prefs::config_dir());
        self.hide_band_tooltip();
        self.disarm_drag_page();
        self.popup.close();
        self.settings.hide();
        self.band.detach();
        self.tray.take();
        unsafe { PostQuitMessage(0) };
    }
}

thread_local! {
    // The native edit can request colors synchronously while AppState is borrowed for painting.
    static EDIT_COLORS: std::cell::Cell<(COLORREF, COLORREF)> = const { std::cell::Cell::new((COLORREF(0), COLORREF(0xffffff))) };
    static APP: RefCell<Option<Rc<RefCell<AppState>>>> = const { RefCell::new(None) };
}

fn with_app<F, R>(f: F) -> Option<R>
where
    F: FnOnce(&mut AppState) -> R,
{
    APP.with(|cell| {
        let rc = cell.borrow().as_ref().cloned()?;
        let mut state = rc.try_borrow_mut().ok()?;
        Some(f(&mut state))
    })
}

fn animations_enabled() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION};
    let mut enabled = windows::Win32::Foundation::BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(std::ptr::addr_of_mut!(enabled).cast()), Default::default());
    }
    enabled.as_bool()
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let after_update_pid = apply::parse_after_update_pid(std::env::args());
    let show_msg_name = to_wide("StatBarRust_ShowSettings");
    let show_settings_msg = unsafe { RegisterWindowMessageW(PCWSTR(show_msg_name.as_ptr())) };

    let mutex_name = to_wide("Local\\StatBarRust_SingleInstance");
    let mutex = {
        let mut acquired = None;
        let max_attempts = if after_update_pid.is_some() { 40 } else { 1 };
        for attempt in 0..max_attempts {
            let handle = unsafe { CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) };
            let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            if !already {
                acquired = handle.ok();
                break;
            }
            if let Ok(h) = handle {
                unsafe {
                    let _ = CloseHandle(h);
                }
            }
            if let Some(old_pid) = after_update_pid {
                if attempt + 1 < max_attempts {
                    apply::wait_for_process_exit(old_pid, Duration::from_millis(150));
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
            }
            let cls = to_wide(HOST_CLASS);
            if let Ok(existing) = unsafe { FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) } {
                if !existing.0.is_null() {
                    unsafe {
                        let _ = PostMessageW(existing, show_settings_msg, WPARAM(0), LPARAM(0));
                    }
                }
            }
            return;
        }
        acquired
    };

    if let Some(old_pid) = after_update_pid {
        apply::wait_for_process_exit(old_pid, Duration::from_secs(2));
    }
    if let Ok(exe) = std::env::current_exe() {
        apply::cleanup_stale_files(&exe, &Prefs::config_dir());
    }

    let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let _ = run_app(show_settings_msg, after_update_pid.is_some());

    // DestroyWindow can synchronously send focus and edit notifications during teardown.
    let state = APP.with(|cell| cell.borrow_mut().take());
    drop(state);
    if com_ok {
        unsafe { CoUninitialize() };
    }
    if let Some(handle) = mutex {
        unsafe {
            let _ = CloseHandle(handle);
        }
    }
}

fn run_app(show_settings_msg: u32, just_updated: bool) -> windows::core::Result<()> {
    let hinst = unsafe { GetModuleHandleW(None)? };
    let arrow = unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() };
    let app_icon = unsafe {
        let sz = GetSystemMetrics(SM_CXICON).max(32);
        LoadImageW(hinst, PCWSTR(1 as *const u16), IMAGE_ICON, sz, sz, LR_SHARED)
            .map(|h| HICON(h.0))
            .unwrap_or_default()
    };
    let app_icon_sm = unsafe {
        let sz = GetSystemMetrics(SM_CXSMICON).max(16);
        LoadImageW(hinst, PCWSTR(1 as *const u16), IMAGE_ICON, sz, sz, LR_SHARED)
            .map(|h| HICON(h.0))
            .unwrap_or(app_icon)
    };

    let register =
        |name: &str, proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT| {
            let wname = to_wide(name);
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(proc),
                hInstance: hinst.into(),
                hIcon: app_icon,
                hIconSm: app_icon_sm,
                hCursor: arrow,
                lpszClassName: PCWSTR(wname.as_ptr()),
                ..Default::default()
            };
            unsafe { RegisterClassExW(&wc) };
        };
    register(HOST_CLASS, host_wnd_proc);
    register(BAND_CLASS, band_wnd_proc);
    register(TOOLTIP_CLASS, tooltip_wnd_proc);
    register(POPUP_CLASS, popup_wnd_proc);
    register(SETTINGS_CLASS, settings_wnd_proc);

    let host_cls = to_wide(HOST_CLASS);
    let host_hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(host_cls.as_ptr()),
            PCWSTR::null(),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            hinst,
            None,
        )?
    };

    let tb_created_name = to_wide("TaskbarCreated");
    let taskbar_created_msg = unsafe { RegisterWindowMessageW(PCWSTR(tb_created_name.as_ptr())) };

    let first_run = !Prefs::config_dir().join("settings.json").exists();
    let prefs = Prefs::load();
    sync_menu_theme(prefs.theme_mode);
    let weather = WeatherModule::new(&prefs);
    let gfx = Graphics::new()?;
    let band = TaskbarBand::new(host_hwnd, BAND_CLASS);
    let tooltip = BandTooltip::new(TOOLTIP_CLASS);
    let popup = DetailPopup::new(POPUP_CLASS);
    let settings = SettingsWindow::new(SETTINGS_CLASS);
    let tray = TrayIcon::new(host_hwnd);

    let mut monitor = MonitorModule::new();
    monitor.load_history_from(&Prefs::config_dir());

    let state = Rc::new(RefCell::new(AppState {
        prefs,
        monitor,
        alerts: alerts::Alerts::default(),
        weather,
        power: PowerModule::new(),
        ai: AiModule::new(),
        update: UpdateModule::new(),
        gfx,
        host_hwnd,
        band,
        tooltip,
        popup,
        settings,
        tray: Some(tray),
        taskbar_created_msg,
        show_settings_msg,
        all_items: Vec::new(),
        visible_items: Vec::new(),
        tracking_leave: false,
        popup_tracking_leave: false,
        pressed_band: HitTarget::None,
        mouse_down_x: 0,
        dragging: false,
        weather_anim_running: false,
        popup_closed_key: None,
        popup_closed_at: None,
        drag_page_armed: false,
        rail_autoscroll_running: false,
        startup_space_notified: false,
    }));

    APP.with(|cell| {
        *cell.borrow_mut() = Some(Rc::clone(&state));
    });

    {
        let mut s = state.borrow_mut();
        s.tick_sample();
        s.tick_background_modules();
        s.reset_sample_timer();
        if let Some(warning) = s.prefs.load_warning().map(str::to_owned) {
            if let Some(tray) = &mut s.tray {
                tray.notify("StatBar 配置读取异常", &warning, true);
            }
        } else if just_updated {
            if let Some(ref mut tray) = s.tray {
                tray.notify_update(
                    concat!("StatBar 已更新至 v", env!("CARGO_PKG_VERSION")),
                    "新版本已启动，点击查看更新设置。",
                );
            }
        } else if first_run {
            if let Some(ref mut tray) = s.tray {
                tray.notify(
                    "StatBar 已就绪",
                    "左键点任务栏图标看详情，右键可调整设置和排序。",
                    false,
                );
            }
        }
        unsafe {
            let _ = SetTimer(s.host_hwnd, TIMER_TASKBAR, 1500, None);
            let _ = SetTimer(s.host_hwnd, TIMER_STARTUP_CHECK, 3500, None);
        }
    }

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            if msg.message == WM_KEYDOWN {
                let key = VIRTUAL_KEY(msg.wParam.0 as u16);
                if let Some(Some(parent)) = with_app(|app| {
                    let forward = match key {
                        VK_TAB | VK_ESCAPE | VK_RETURN => app.settings.edit_owns(msg.hwnd),
                        VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT => app.settings.font_edit_owns(msg.hwnd),
                        _ => false,
                    };
                    forward.then_some(app.settings.hwnd)
                }) {
                    settings_wnd_proc(parent, WM_KEYDOWN, msg.wParam, msg.lParam);
                    continue;
                }
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    Ok(())
}

fn lo_i16(lparam: LPARAM) -> i32 {
    (lparam.0 & 0xFFFF) as i16 as i32
}

fn hi_i16(lparam: LPARAM) -> i32 {
    ((lparam.0 >> 16) & 0xFFFF) as i16 as i32
}

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_TIMER {
        with_app(|app| match wparam.0 {
            TIMER_SAMPLE => app.tick_sample(),
            TIMER_TASKBAR => {
                app.band.refresh(
                    &app.gfx,
                    &app.visible_items,
                    &app.prefs,
                    std::ptr::null(),
                );
                app.tick_background_modules();
            }
            TIMER_WEATHER_ANIM => {
                if app.band.has_visible_weather() {
                    app.band
                        .render(&app.gfx, &app.visible_items, &app.prefs);
                }
                if app.popup.active_key.as_deref() == Some("weather") {
                    app.redraw_popup();
                }
            }
            TIMER_TOOLTIP => {
                let _ = KillTimer(hwnd, TIMER_TOOLTIP);
                app.show_band_tooltip();
            }
            TIMER_DRAG_PAGE => {
                if app.dragging && app.band.show_more {
                    app.band.turn_page(1);
                    app.band
                        .refresh(&app.gfx, &app.visible_items, &app.prefs, std::ptr::null());
                    app.update_weather_anim_timer();
                } else {
                    app.disarm_drag_page();
                }
            }
            TIMER_APP_PRIME => {
                let _ = KillTimer(hwnd, TIMER_APP_PRIME);
                if let Some(k) = &app.popup.active_key {
                    app.monitor.sample_apps(k, &app.prefs);
                    app.redraw_popup();
                }
            }
            TIMER_RAIL_AUTOSCROLL => {
                if app.settings.is_reordering() {
                    app.settings.step_reorder_autoscroll();
                } else {
                    app.sync_rail_autoscroll_timer();
                }
            }
            TIMER_STARTUP_CHECK => {
                let _ = KillTimer(hwnd, TIMER_STARTUP_CHECK);
                if app.band.detached_no_space
                    && !app.visible_items.is_empty()
                    && !app.startup_space_notified
                {
                    app.startup_space_notified = true;
                    if let Some(ref mut tray) = app.tray {
                        tray.notify(
                            "任务栏空间不足",
                            "任务栏剩余空间不够，暂未显示。右键托盘图标可隐藏部分项目，或移到副屏任务栏。",
                            true,
                        );
                    }
                }
            }
            _ => {}
        });
        return LRESULT(0);
    }
    if msg == WM_SCAN_DONE {
        with_app(|app| {
            app.band.on_scan_done();
            app.band
                .refresh(&app.gfx, &app.visible_items, &app.prefs, std::ptr::null());
            if app.band.is_attached() {
                app.startup_space_notified = false;
            }
            app.update_weather_anim_timer();
        });
        return LRESULT(0);
    }
    if msg == monitor::network::WM_NETWORK_DONE {
        with_app(|app| {
            app.monitor.network.on_done();
            if app.popup.active_key.as_deref() == Some("system:NET") {
                app.redraw_popup();
            }
        });
        return LRESULT(0);
    }
    if msg == WM_WEATHER_DONE {
        with_app(|app| {
            app.weather.on_fetch_done(&app.prefs, hwnd);
            app.sync_ui();
        });
        return LRESULT(0);
    }
    if msg == WM_CITY_SEARCH_DONE {
        with_app(|app| {
            app.weather.on_city_search_done();
            if app.settings.is_open() {
                app.settings.invalidate();
            }
        });
        return LRESULT(0);
    }
    if msg == WM_POWER_DONE {
        with_app(|app| {
            app.power.on_poll_done();
            app.check_alerts();
            app.sync_ui();
        });
        return LRESULT(0);
    }
    if msg == WM_AI_DONE {
        with_app(|app| {
            app.ai.on_poll_done();
            app.check_alerts();
            app.sync_ui();
        });
        return LRESULT(0);
    }
    if msg == WM_UPDATE_DONE {
        with_app(|app| {
            if let Some(notice) = app.update.on_check_done(&app.prefs) {
                if let Some(ref mut tray) = app.tray {
                    tray.notify_update(&notice.title, &notice.body);
                }
            }
            if app.settings.is_open() {
                app.settings.invalidate();
            }
        });
        return LRESULT(0);
    }
    if msg == WM_UPDATE_PROGRESS {
        with_app(|app| {
            app.update.on_progress();
            if app.settings.is_open() {
                app.settings.invalidate();
            }
        });
        return LRESULT(0);
    }
    if msg == WM_UPDATE_APPLY_DONE {
        with_app(|app| {
            let Some(staged_exe) = app.update.on_download_done() else {
                if app.settings.is_open() {
                    app.settings.invalidate();
                }
                return;
            };
            if app.settings.is_open() {
                app.settings.invalidate();
            }
            let Ok(current_exe) = std::env::current_exe() else {
                let _ = std::fs::remove_file(&staged_exe);
                app.update.mark_apply_failed(
                    "找不到当前程序位置，请前往下载页手动替换。".into(),
                );
                if app.settings.is_open() {
                    app.settings.invalidate();
                }
                return;
            };
            match apply::swap_executables(&current_exe, &staged_exe)
                .and_then(apply::spawn_updated_and_handoff)
            {
                Ok(()) => app.quit(),
                Err(err) => {
                    app.update.mark_apply_failed(err);
                    if app.settings.is_open() {
                        app.settings.invalidate();
                    }
                }
            }
        });
        return LRESULT(0);
    }
    if msg == WM_TRAY_ICON {
        let ev = (lparam.0 & 0xFFFF) as u32;
        if ev == WM_LBUTTONUP {
            with_app(|app| {
                app.settings.open(None, &app.gfx, &app.prefs);
            });
        } else if ev == WM_RBUTTONUP {
            let (paged, update_label) = with_app(|app| {
                let lbl = app
                    .update
                    .unskipped_available(&app.prefs)
                    .map(|r| format!("发现新版本 v{}…", r.version));
                (app.band.show_more, lbl)
            })
            .unwrap_or((false, None));
            let cmd = show_tray_menu(hwnd, paged, update_label.as_deref());
            with_app(|app| {
                app.handle_tray_cmd(cmd);
            });
        } else if matches!(ev, NIN_BALLOONUSERCLICK | NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT) {
            with_app(|app| {
                let Some(target) = app.tray.as_mut().and_then(TrayIcon::finish_balloon) else { return };
                if ev != NIN_BALLOONUSERCLICK { return; }
                let mut key = match target {
                    BalloonTarget::Settings => {
                        app.settings.open(None, &app.gfx, &app.prefs);
                        return;
                    }
                    BalloonTarget::Updates => {
                        app.settings.open_updates(&app.gfx, &app.prefs);
                        return;
                    }
                    BalloonTarget::Quota(id) => {
                        // A sibling can expire and renumber windows between the last tick and this click.
                        app.check_alerts();
                        app.alerts.quota_route(&id).unwrap_or("ai:@overview").to_owned()
                    }
                    BalloonTarget::Detail(key) => key,
                };
                // A daily usage alert is about the gateway total, even if another account is pinned.
                if key == "ai:@overview" {
                    app.ai.select_global_usage(ai::magpie::MagpiePeriod::Today);
                } else if key.starts_with("ai:") {
                    app.ai.sync_subscription_for_section(&key);
                }
                if let Some(luid) = key.strip_prefix("system:GPU:") {
                    if !app.monitor.select_gpu_by_luid(luid) {
                        if let Some(tray) = &mut app.tray {
                            tray.notify("找不到对应显卡", "未能找到发出提醒的显卡，请检查设备连接。", false);
                        }
                        return;
                    }
                    key = "system:GPU".into();
                    app.sync_ui();
                }
                if app.popup.active_key.as_ref() != Some(&key) {
                    app.open_detail_for(key);
                } else {
                    app.popup.set_page(0);
                    app.redraw_popup();
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(app.popup.hwnd);
                }
            });
        }
        return LRESULT(0);
    }
    if matches!(msg, WM_SETTINGCHANGE | windows::Win32::UI::WindowsAndMessaging::WM_SYSCOLORCHANGE | windows::Win32::UI::WindowsAndMessaging::WM_THEMECHANGED) {
        with_app(|app| {
            theme::refresh_system_contrast();
            sync_menu_theme(app.prefs.theme_mode);
            if let Some(ref mut tray) = app.tray {
                tray.refresh_icon();
            }
            app.gfx.animations_enabled = animations_enabled();
            app.update_weather_anim_timer();
            app.band.render(&app.gfx, &app.visible_items, &app.prefs);
            if app.popup.is_open() {
                app.redraw_popup();
            }
            if app.settings.is_open() {
                app.settings.apply_window_frame(app.prefs.theme_mode);
                app.settings.invalidate();
            }
        });
        return LRESULT(0);
    }
    if msg == WM_ENDSESSION {
        if wparam.0 != 0 {
            with_app(|app| {
                app.monitor.save_history_to(&Prefs::config_dir());
            });
        }
        return LRESULT(0);
    }
    if msg == WM_DESTROY {
        with_app(|app| {
            app.monitor.save_history_to(&Prefs::config_dir());
        });
        PostQuitMessage(0);
        return LRESULT(0);
    }

    let custom = with_app(|app| {
        if msg != 0 && msg == app.show_settings_msg {
            app.settings.open(None, &app.gfx, &app.prefs);
            return true;
        }
        if msg != 0 && msg == app.taskbar_created_msg {
            if let Some(ref mut tray) = app.tray {
                tray.refresh_icon();
                tray.add("StatBar");
            }
            app.band.detach();
            app.band
                .refresh(&app.gfx, &app.visible_items, &app.prefs, std::ptr::null());
            return true;
        }
        false
    })
    .unwrap_or(false);
    if custom {
        return LRESULT(0);
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn tooltip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn band_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let x = lo_i16(lparam);
            with_app(|app| {
                if !app.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    app.tracking_leave = true;
                }
                if let HitTarget::Item(drag_k) = app.pressed_band.clone() {
                    let scale = (app.band.dpi / 96.0).max(1.0);
                    if !app.dragging && (x - app.mouse_down_x).abs() as f32 >= 6.0 * scale {
                        app.dragging = true;
                        app.hide_band_tooltip();
                        app.band.drag_key = Some(drag_k);
                    }
                    if app.dragging {
                        if app.band.show_more && app.band.hit_test(x) == HitTarget::MoreButton {
                            if !app.drag_page_armed {
                                app.drag_page_armed = true;
                                let _ = SetTimer(app.host_hwnd, TIMER_DRAG_PAGE, 600, None);
                            }
                        } else {
                            app.disarm_drag_page();
                        }
                        app.band.drag_insert_x = app.band.drag_target(x).map(|(_, _, ix)| ix);
                        app.band.render(&app.gfx, &app.visible_items, &app.prefs);
                        return;
                    }
                }
                let hit = app.band.hit_test(x);
                if hit != app.band.hovered {
                    app.hide_band_tooltip();
                    app.band.hovered = hit.clone();
                    app.band.render(&app.gfx, &app.visible_items, &app.prefs);
                    if hit != HitTarget::None && !app.popup.is_open() && app.pressed_band == HitTarget::None {
                        let _ = SetTimer(app.host_hwnd, TIMER_TOOLTIP, 450, None);
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_app(|app| {
                app.tracking_leave = false;
                app.hide_band_tooltip();
                app.disarm_drag_page();
                if app.band.hovered != HitTarget::None {
                    app.band.hovered = HitTarget::None;
                    app.band.render(&app.gfx, &app.visible_items, &app.prefs);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = lo_i16(lparam);
            with_app(|app| {
                app.hide_band_tooltip();
                app.pressed_band = app.band.hit_test(x);
                if app.pressed_band != HitTarget::None {
                    app.mouse_down_x = x;
                    app.dragging = false;
                    let _ = SetCapture(hwnd);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = lo_i16(lparam);
            with_app(|app| {
                let was_dragging = app.dragging;
                let down = std::mem::replace(&mut app.pressed_band, HitTarget::None);
                app.dragging = false;
                app.disarm_drag_page();
                app.hide_band_tooltip();
                app.band.drag_key = None;
                app.band.drag_insert_x = None;
                let _ = ReleaseCapture();

                let mut bounds = RECT::default();
                let y = hi_i16(lparam);
                if windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut bounds).is_err()
                    || x < 0 || x >= bounds.right || y < 0 || y >= bounds.bottom {
                    app.band.render(&app.gfx, &app.visible_items, &app.prefs);
                    return;
                }
                if was_dragging {
                    if let (HitTarget::Item(key), Some((target, after, _))) = (down, app.band.drag_target(x))
                    {
                        let avail: Vec<&str> =
                            app.visible_items.iter().map(|it| it.key.as_str()).collect();
                        match app.prefs.update_and_save(|p| p.move_item(&avail, &key, &target, after)) {
                            Ok(true) => {
                                app.sync_ui();
                                return;
                            }
                            Err(e) => {
                                if let Some(ref mut tray) = app.tray {
                                    tray.notify("未保存排序", &e.to_string(), true);
                                }
                            }
                            Ok(false) => {}
                        }
                    }
                    app.band.render(&app.gfx, &app.visible_items, &app.prefs);
                    return;
                }

                if down != app.band.hit_test(x) { return; }
                match down {
                    HitTarget::Item(key) => {
                        app.open_detail_for_band(key);
                    }
                    HitTarget::MoreButton => {
                        app.band.turn_page(1);
                        app.band.refresh(
                            &app.gfx,
                            &app.visible_items,
                            &app.prefs,
                            std::ptr::null(),
                        );
                        app.update_weather_anim_timer();
                    }
                    HitTarget::None => {}
                }
            });
            LRESULT(0)
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            with_app(|app| {
                app.pressed_band = HitTarget::None;
                app.dragging = false;
                app.disarm_drag_page();
                app.hide_band_tooltip();
                app.band.drag_key = None;
                app.band.drag_insert_x = None;
                app.band.render(&app.gfx, &app.visible_items, &app.prefs);
            });
            if msg == WM_CANCELMODE && GetCapture() == hwnd { let _ = ReleaseCapture(); }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let x = lo_i16(lparam);
            let menu_info = with_app(|app| {
                app.hide_band_tooltip();
                let item_info = match app.band.hit_test(x) {
                    HitTarget::Item(k) => {
                        let title = app
                            .visible_items
                            .iter()
                            .find(|it| it.key == k)
                            .map(|it| it.title.clone())
                            .unwrap_or_else(|| k.clone());
                        Some((k, title))
                    }
                    _ => None,
                };
                (app.host_hwnd, item_info, app.band.show_more)
            });
            if let Some((owner, item_info, paged)) = menu_info {
                let title_ref = item_info.as_ref().map(|(_, t)| t.as_str());
                let cmd = show_band_menu(owner, title_ref, paged);
                with_app(|app| match cmd {
                    CMD_BAND_DETAIL => {
                        if let Some((key, _)) = item_info {
                            app.open_detail_for(key);
                        }
                    }
                    CMD_BAND_SETTINGS => {
                        let target = item_info.map(|(k, _)| k);
                        app.settings.open(target, &app.gfx, &app.prefs);
                    }
                    CMD_BAND_HIDE => {
                        if let Some((key, _)) = item_info {
                            if let Err(e) = app.prefs.update_and_save(|p| p.toggle_item(&key)) {
                                if let Some(ref mut tray) = app.tray {
                                    tray.notify("未隐藏指标", &e.to_string(), true);
                                }
                            } else {
                                app.sync_ui();
                            }
                        }
                    }
                    other => app.handle_tray_cmd(other),
                });
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as u16) as i16;
            with_app(|app| {
                app.hide_band_tooltip();
                app.band.turn_page(if delta > 0 { -1 } else { 1 });
                app.band
                    .refresh(&app.gfx, &app.visible_items, &app.prefs, std::ptr::null());
                app.update_weather_anim_timer();
            });
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// WM_SETCURSOR precedes WM_MOUSEMOVE and can also be forwarded by a child EDIT.
unsafe fn set_client_cursor(
    hwnd: HWND, wparam: WPARAM, lparam: LPARAM,
    cursor_at: impl FnOnce(&AppState, i32, i32) -> Option<PCWSTR>,
) -> bool {
    if wparam.0 != hwnd.0 as usize || lo_i16(lparam) != HTCLIENT as i32 {
        return false;
    }
    let mut pt = windows::Win32::Foundation::POINT::default();
    if GetCursorPos(&mut pt).is_err() || !ScreenToClient(hwnd, &mut pt).as_bool() {
        return false;
    }
    let Some(id) = with_app(|app| cursor_at(app, pt.x, pt.y)).flatten() else { return false };
    let Ok(cursor) = LoadCursorW(None, id) else { return false };
    SetCursor(cursor);
    true
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SETCURSOR if set_client_cursor(hwnd, wparam, lparam, |app, x, y| {
            app.popup.clickable_at(x, y).then_some(IDC_HAND)
        }) => LRESULT(1),
        WM_MOUSEMOVE => {
            let x = lo_i16(lparam);
            let y = hi_i16(lparam);
            with_app(|app| {
                if !app.popup_tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    app.popup_tracking_leave = true;
                }
                if app.popup.update_hover(x, y) {
                    app.redraw_popup();
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_app(|app| {
                app.popup_tracking_leave = false;
                if app.popup.clear_hover() && app.popup.is_open() {
                    app.redraw_popup();
                }
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            if GetCapture() == hwnd { let _ = ReleaseCapture(); }
            with_app(|app| app.close_popup());
            LRESULT(0)
        }
        WM_NCDESTROY => {
            with_app(|app| {
                if app.popup.hwnd == hwnd {
                    app.popup.hwnd = HWND::default();
                    app.close_popup();
                }
            });
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                with_app(|app| {
                    if !app.popup.pinned {
                        app.close_popup();
                    } else if app.popup.is_menu_open() {
                        app.popup.close_menu();
                        app.redraw_popup();
                    }
                });
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let _ = PostMessageW(hwnd, WM_REDRAW_DETAIL, WPARAM(0), LPARAM(0));
            LRESULT(0)
        }
        WM_REDRAW_DETAIL => {
            with_app(|app| app.redraw_popup());
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            with_app(|app| {
                if app.popup.scroll_by(-delta * 0.4) { app.redraw_popup(); }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let _ = SetCapture(hwnd);
            with_app(|app| {
                app.popup.pointer_down(lo_i16(lparam), hi_i16(lparam));
                app.redraw_popup();
            });
            LRESULT(0)
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            with_app(|app| {
                app.popup.cancel_press();
                app.redraw_popup();
            });
            if msg == WM_CANCELMODE && GetCapture() == hwnd { let _ = ReleaseCapture(); }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_CHART_SLIDE => {
            let _ = KillTimer(hwnd, TIMER_CHART_SLIDE);
            with_app(|app| {
                if app.popup.hwnd == hwnd && app.popup.is_sliding() {
                    app.popup.render(&app.gfx, &app.monitor, &app.weather, &app.power, &app.ai, &app.prefs);
                }
            });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_FEEDBACK => {
            let _ = KillTimer(hwnd, TIMER_FEEDBACK);
            with_app(|app| {
                app.popup.feedback = None;
                app.redraw_popup();
            });
            LRESULT(0)
        }
        // Let DefWindowProc translate right click, Shift+F10 and the menu key exactly once.
        WM_KEYDOWN if matches!(VIRTUAL_KEY(wparam.0 as u16),
            windows::Win32::UI::Input::KeyboardAndMouse::VK_APPS | windows::Win32::UI::Input::KeyboardAndMouse::VK_F10) => {
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_KEYDOWN | WM_LBUTTONUP | WM_CONTEXTMENU => {
            let mut shortcut = None;
            let mut removal = None;
            with_app(|app| {
                let act = if msg == WM_LBUTTONUP {
                    let action = app.popup.pointer_up(lo_i16(lparam), hi_i16(lparam));
                    if GetCapture() == hwnd { let _ = ReleaseCapture(); }
                    app.redraw_popup();
                    action
                } else if msg == WM_CONTEXTMENU {
                    let Some(request) = app.popup.process_menu(lo_i16(lparam), hi_i16(lparam)) else { return };
                    shortcut = Some(request);
                    return;
                } else if app.popup.is_menu_open() {
                    match windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(wparam.0 as u16) {
                        VK_ESCAPE if GetCapture() == hwnd => {
                            app.popup.cancel_press();
                            let _ = ReleaseCapture();
                            app.redraw_popup();
                            return;
                        }
                        VK_ESCAPE => PopupAction::CloseMenu,
                        VK_UP => {
                            app.popup.move_menu_focus(-1);
                            app.redraw_popup();
                            return;
                        }
                        VK_DOWN => {
                            app.popup.move_menu_focus(1);
                            app.redraw_popup();
                            return;
                        }
                        VK_HOME => {
                            app.popup.set_menu_focus(0);
                            app.redraw_popup();
                            return;
                        }
                        VK_END => {
                            app.popup.set_menu_focus(usize::MAX);
                            app.redraw_popup();
                            return;
                        }
                        VK_RETURN | VK_SPACE => app.popup.focused_menu_action(),
                        VK_TAB => {
                            app.popup.close_menu();
                            app.popup.focus_next(GetKeyState(VK_SHIFT.0 as i32) < 0);
                            app.redraw_popup();
                            return;
                        }
                        _ => return,
                    }
                } else {
                    match windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(wparam.0 as u16) {
                        VK_ESCAPE if GetCapture() == hwnd => {
                            app.popup.cancel_press();
                            let _ = ReleaseCapture();
                            app.redraw_popup();
                            return;
                        }
                        VK_ESCAPE => PopupAction::Close,
                        VK_RETURN | VK_SPACE => app.popup.focused_action(),
                        VK_DOWN if matches!(app.popup.focused_action(), PopupAction::ToggleMenu(_)) => {
                            app.popup.focused_action()
                        }
                        VK_TAB => {
                            app.popup.focus_next(GetKeyState(VK_SHIFT.0 as i32) < 0);
                            app.redraw_popup();
                            return;
                        }
                        VK_LEFT | VK_RIGHT => {
                            app.popup.move_chart_cursor(if wparam.0 == VK_LEFT.0 as usize { -1.0 } else { 1.0 });
                            app.redraw_popup();
                            return;
                        }
                        key @ (VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT) => {
                            let delta = match key { VK_UP => -32.0, VK_DOWN => 32.0, VK_PRIOR => -160.0, _ => 160.0 };
                            if app.popup.scroll_by(delta) { app.redraw_popup(); }
                            return;
                        }
                        _ => return,
                    }
                };
                match act {
                    PopupAction::Close => app.close_popup(),
                    PopupAction::OpenCitySearch => {
                        if !app.popup.pinned { app.close_popup(); }
                        app.settings.open_city_search(&app.gfx, &app.prefs);
                    }
                    PopupAction::OpenSettings(key) => {
                        if !app.popup.pinned { app.close_popup(); }
                        if key == ui::settings::DEVICES_KEY { app.power.poll_if_due(app.host_hwnd, false); }
                        app.settings.open(Some(key), &app.gfx, &app.prefs);
                    }
                    PopupAction::TogglePin => {
                        app.popup.pinned = !app.popup.pinned;
                        app.redraw_popup();
                    }
                    PopupAction::RefreshCurrent => {
                        match app.popup.active_key.as_deref() {
                            Some("weather") => app.weather.poll_if_due(app.host_hwnd, &app.prefs, true),
                            Some("system:NET") => {
                                app.sync_network(true, true);
                                app.redraw_popup();
                            }
                            Some(k) if k.starts_with("power:") => app.power.poll_if_due(app.host_hwnd, true),
                            Some(k) if k.starts_with("ai:") => app.ai.poll_if_due(app.host_hwnd, true),
                            _ => return,
                        }
                        app.redraw_popup();
                        app.settings.invalidate();
                    }
                    PopupAction::Page(page) => {
                        app.popup.change_device_page(page);
                        app.band.active_key = app.popup.active_key.clone();
                        app.redraw_popup();
                        app.band.render(&app.gfx, &app.visible_items, &app.prefs);
                    }
                    PopupAction::ToggleItem(key) => {
                        if let Err(e) = app.prefs.update_and_save(|p| p.toggle_item(&key)) {
                            if let Some(ref mut tray) = app.tray {
                                tray.notify("未保存显示设置", &e.to_string(), true);
                            }
                        } else {
                            app.sync_ui();
                        }
                    }
                    PopupAction::SelectDevice(key) => {
                        app.popup.toggle_device(key);
                        app.band.active_key = app.popup.active_key.clone();
                        app.redraw_popup();
                        app.band.render(&app.gfx, &app.visible_items, &app.prefs);
                    }
                    PopupAction::ToggleMenu(kind) => {
                        app.popup.toggle_menu(kind, &app.monitor, &app.ai, &app.prefs);
                        app.redraw_popup();
                    }
                    PopupAction::CloseMenu => {
                        app.popup.close_menu();
                        app.redraw_popup();
                    }
                    PopupAction::SelectHistoryPeriod(key, next) => {
                        app.popup.close_menu();
                        if let Err(e) = app.prefs.update_and_save(|p| {
                            p.history_seconds.insert(key.clone(), next);
                        }) {
                            app.redraw_popup();
                            if let Some(ref mut tray) = app.tray {
                                tray.notify("未保存趋势范围", &e.to_string(), true);
                            }
                        } else {
                            app.sync_ui();
                        }
                    }
                    PopupAction::SelectGpu(luid) => {
                        app.popup.close_menu();
                        if app.monitor.select_gpu_by_luid(&luid) {
                            app.sync_ui();
                        } else {
                            app.redraw_popup();
                        }
                    }
                    PopupAction::SelectDisk(id) => {
                        app.monitor.active_disk = id;
                        app.redraw_popup();
                    }
                    PopupAction::SelectAiSubscription(selection) => {
                        app.popup.close_menu();
                        app.ai.active_subscription = Some(selection);
                        app.popup.scroll_to_top();
                        app.redraw_popup();
                    }
                    PopupAction::SelectAiPeriod(period) => {
                        app.popup.close_menu();
                        app.ai.active_period = Some(period);
                        app.redraw_popup();
                    }
                    PopupAction::SelectAiMetric(metric) => {
                        app.popup.close_menu();
                        app.ai.active_metric = metric;
                        app.redraw_popup();
                    }
                    PopupAction::RefreshNetwork(public_ip) => {
                        app.sync_network_parts(false, !public_ip, public_ip);
                        app.redraw_popup();
                    }
                    PopupAction::SelectAdapter(luid) => {
                        if app.monitor.network.active_adapter != Some(luid) {
                            app.monitor.network.active_adapter = Some(luid);
                            app.monitor.network.show_all_addresses = false;
                        }
                        app.redraw_popup();
                    }
                    PopupAction::ToggleAdapterAddresses => {
                        app.monitor.network.show_all_addresses =
                            !app.monitor.network.show_all_addresses;
                        app.redraw_popup();
                    }
                    PopupAction::ToggleDisconnectedAdapters => {
                        app.monitor.network.show_disconnected = !app.monitor.network.show_disconnected;
                        app.redraw_popup();
                    }
                    PopupAction::OpenUrl(_) | PopupAction::Copy(_) | PopupAction::OpenVolume(_) | PopupAction::Process(..) => {
                        let mut point = windows::Win32::Foundation::POINT::default();
                        if msg == WM_KEYDOWN {
                            point = app.popup.menu_point(&act).unwrap_or_default();
                        } else {
                            let _ = GetCursorPos(&mut point);
                        }
                        shortcut = Some((act, point));
                    }
                    PopupAction::RemoveBattery(id) => {
                        if let Some(device) = app.power.data.as_ref().and_then(|data| data.devices.iter().find(|d| d.id == id)) {
                            let name = app.prefs.battery_names.get(&id).unwrap_or(&device.name);
                            removal = Some((id, name.clone(), app.popup.pinned));
                            app.popup.pinned = true;
                        }
                    }
                    PopupAction::RestoreBatteries => {
                        if let Err(e) = app.prefs.update_and_save(|p| p.restore_removed_batteries()) {
                            if let Some(ref mut tray) = app.tray {
                                tray.notify("未恢复设备", &e.to_string(), true);
                            }
                        } else {
                            app.sync_ui();
                        }
                    }
                    PopupAction::None => {}
                }
            });
            if let Some((action, point)) = shortcut {
                if let Some(feedback) = ui::popup::run_shortcut(hwnd, action, point) {
                    with_app(|app| {
                        if app.popup.is_open() {
                            app.popup.feedback = Some(feedback);
                            let _ = SetTimer(hwnd, TIMER_FEEDBACK, 1400, None);
                            app.redraw_popup();
                        }
                    });
                }
            }
            if let Some((id, name, pinned)) = removal {
                use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_OKCANCEL, MB_DEFBUTTON2, MB_ICONWARNING, IDOK};
                let question = to_wide(&format!("从设备列表移除“{name}”？可在「电池与外设」页恢复。"));
                let accepted = MessageBoxW(hwnd, PCWSTR(question.as_ptr()), windows::core::w!("StatBar · 移除设备"),
                    MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONWARNING) == IDOK;
                with_app(|app| {
                    app.popup.pinned = pinned;
                    if accepted {
                        match app.prefs.update_and_save(|p| p.remove_battery(&id)) {
                            Ok(()) => {
                                app.popup.set_page(0);
                                app.check_alerts();
                            }
                            Err(e) => if let Some(tray) = &mut app.tray { tray.notify("未移除设备", &e.to_string(), true); },
                        }
                    }
                    app.sync_ui();
                });
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn work_area(rect: &RECT) -> Option<RECT> {
    use windows::Win32::Graphics::Gdi::{MonitorFromRect, GetMonitorInfoW, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let monitor = MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).as_bool().then_some(info.rcWork)
    }
}

fn color_ref(hex: &str) -> COLORREF {
    let c = theme::hex_color(hex);
    COLORREF(u32::from_le_bytes([c.r, c.g, c.b, 0.0].map(|v| (v * 255.0).round() as u8)))
}

fn dispatch_settings(hwnd: HWND, changed: bool, action: Option<ui::settings::SettingsAction>) {
    with_app(|app| {
        let Some(act) = action else {
            if changed { app.sync_ui(); }
            return;
        };
        let prev_interval = app.prefs.interval;
        let prev_target = app.prefs.taskbar_target;
        let prev_theme = app.prefs.theme_mode;
        let update_alerts = matches!(act, ui::settings::SettingsAction::ToggleAlert(_) | ui::settings::SettingsAction::SaveAlert(..));
        let update_battery = matches!(act, ui::settings::SettingsAction::ToggleLowBatteryAlert | ui::settings::SettingsAction::SetLowBatteryThreshold(_));
        let devices_page = matches!(&act, ui::settings::SettingsAction::SelectPage(Some(k)) if k == ui::settings::DEVICES_KEY);
        if devices_page { app.power.poll_if_due(app.host_hwnd, false); }
        if let ui::settings::SettingsAction::SavePowerAlias(id) = &act {
            if !app.all_items.iter().any(|item| item.key.strip_prefix("power:") == Some(id.as_str())) {
                app.settings.invalidate();
                return;
            }
        }
        let (dirty, open_det, exit, test_alert) = app.settings.execute_action(
            act,
            &mut app.prefs,
            &mut app.weather,
            &mut app.ai,
            &mut app.update,
            app.host_hwnd,
        );
        if exit {
            app.quit();
            return;
        }
        if test_alert {
            if let Some(ref mut tray) = app.tray {
                tray.notify_detail(
                    "power:@all".into(),
                    "StatBar 低电量提醒测试",
                    &format!(
                        "当本机电池或外设电量低于 {}% 且未充电时，将在这里收到系统通知。",
                        app.prefs.low_battery_threshold
                    ),
                );
            }
        }
        if app.prefs.interval != prev_interval {
            app.reset_sample_timer();
        }
        if app.prefs.taskbar_target != prev_target {
            app.band.detach();
            app.startup_space_notified = false;
        }
        if app.prefs.theme_mode != prev_theme {
            sync_menu_theme(app.prefs.theme_mode);
        }
        if dirty {
            app.sync_network(false, false);
            if update_alerts {
                app.ai.poll_if_due(app.host_hwnd, false);
            }
            if update_alerts || update_battery {
                app.check_alerts();
            }
            app.sync_ui();
        }
        if let Some(det_key) = open_det {
            app.open_detail_for(det_key);
        }
    });
    if let Some(Some(reason)) = with_app(|app| app.settings.save_error.take()) {
        let message = to_wide(&format!("未保存修改，已保留原设置。\n{reason}"));
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
            MessageBoxW(hwnd, PCWSTR(message.as_ptr()), windows::core::w!("StatBar · 保存失败"), MB_ICONERROR);
        }
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SETCURSOR if set_client_cursor(hwnd, wparam, lparam, |app, x, y| app.settings.cursor_at(x, y)) => LRESULT(1),
        WM_ERASEBKGND => LRESULT(1),
        WM_CTLCOLOREDIT => {
            use windows::Win32::Graphics::Gdi::{GetStockObject, SetBkColor, SetDCBrushColor, SetTextColor, DC_BRUSH, HDC};
            let dc = HDC(wparam.0 as *mut _);
            let (ink, bg) = EDIT_COLORS.get();
            SetTextColor(dc, ink);
            SetBkColor(dc, bg);
            SetDCBrushColor(dc, bg);
            LRESULT(GetStockObject(DC_BRUSH).0 as isize)
        }
        WM_DPICHANGED => {
            let r = *(lparam.0 as *const RECT);
            let area = work_area(&r).unwrap_or(r);
            let w = (r.right-r.left).min(area.right-area.left);
            let h = (r.bottom-r.top).min(area.bottom-area.top);
            let _ = SetWindowPos(hwnd, None, r.left.clamp(area.left, area.right-w),
                r.top.clamp(area.top, area.bottom-h), w, h, SWP_NOACTIVATE | SWP_NOZORDER);
            with_app(|app| {
                app.settings.apply_window_frame(app.prefs.theme_mode);
                app.settings.invalidate();
            });
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                let raw_dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd);
                let scale = (if raw_dpi >= 96 { raw_dpi as f32 } else { 96.0 } / 96.0).max(1.0);
                let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                mmi.ptMinTrackSize.x = (716.0 * scale).round() as i32;
                mmi.ptMinTrackSize.y = (440.0 * scale).round() as i32;
                let mut rect = RECT::default();
                if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rect).is_ok() {
                    if let Some(area) = work_area(&rect) {
                        mmi.ptMinTrackSize.x = mmi.ptMinTrackSize.x.min(area.right-area.left);
                        mmi.ptMinTrackSize.y = mmi.ptMinTrackSize.y.min(area.bottom-area.top);
                    }
                }
            }
            LRESULT(0)
        }
        WM_SIZE => {
            with_app(|app| app.settings.invalidate());
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            with_app(|app| {
                let pal = theme::palette_with_scheme(app.prefs.theme_mode, app.prefs.color_scheme);
                EDIT_COLORS.set((color_ref(pal.ink), color_ref(pal.input)));
                app.settings.preview_height = app.band.preview_height();
                app.settings.paint(
                    hdc,
                    &app.gfx,
                    &app.all_items,
                    &app.prefs,
                    &app.weather,
                    &app.ai,
                    &app.power,
                    &app.update,
                );
            });
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as u16) as i16;
            let mut pt = windows::Win32::Foundation::POINT {
                x: lo_i16(lparam),
                y: hi_i16(lparam),
            };
            let _ = ScreenToClient(hwnd, &mut pt);
            with_app(|app| app.settings.on_mouse_wheel(pt.x, pt.y, delta));
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let _ = SetFocus(hwnd);
            let _ = SetCapture(hwnd);
            with_app(|app| {
                if app.settings.on_lbutton_down(lo_i16(lparam), hi_i16(lparam), &mut app.prefs) {
                    app.sync_ui();
                }
            });
            LRESULT(0)
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            with_app(|app| {
                if app.settings.cancel_press(&mut app.prefs) { app.sync_ui(); }
                app.sync_rail_autoscroll_timer();
            });
            if msg == WM_CANCELMODE && GetCapture() == hwnd { let _ = ReleaseCapture(); }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_app(|app| app.settings.mouse_leave());
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut track);
            with_app(|app| {
                if app.settings.on_mouse_move(lo_i16(lparam), hi_i16(lparam), &mut app.prefs) { app.sync_ui(); }
                app.sync_rail_autoscroll_timer();
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let result = with_app(|app| {
                let keys: Vec<_> = app.all_items.iter().map(|i| i.key.clone()).collect();
                let r = app.settings.on_lbutton_up(lo_i16(lparam), hi_i16(lparam), &keys, &mut app.prefs);
                app.sync_rail_autoscroll_timer();
                r
            });
            if GetCapture() == hwnd { let _ = ReleaseCapture(); }
            if let Some((dirty, action)) = result { dispatch_settings(hwnd, dirty, action); }
            LRESULT(0)
        }
        WM_COMMAND => {
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            let sender = HWND(lparam.0 as _);
            with_app(|app| {
                if !app.settings.edit_owns(sender) { return; }
                match code {
                    EN_CHANGE => app.settings.on_edit_changed(),
                    windows::Win32::UI::WindowsAndMessaging::EN_SETFOCUS => app.settings.edit_focused(sender),
                    _ => {}
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if let Some((dirty, action)) = with_app(|app| app.settings.key_down(VIRTUAL_KEY(wparam.0 as u16), &mut app.prefs, &app.all_items)) {
                dispatch_settings(hwnd, dirty, action);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if GetCapture() == hwnd { let _ = ReleaseCapture(); }
            with_app(|app| {
                app.settings.hide();
                app.sync_rail_autoscroll_timer();
            });
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
