use std::collections::BTreeMap;
use std::ffi::c_void;
use std::time::Instant;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_COMBINE_MODE_INTERSECT, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, KillTimer, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, HWND_TOPMOST,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

mod actions;
pub use actions::run_shortcut;
mod ai_detail;
mod cards;
mod chrome;
mod devices;
mod disks;
mod flags;
mod selector;
mod network;
mod tabs;
use cards::{body_layout, BodyLayout};
use chrome::{
    draw_bar_history, draw_dual_speed_hero, draw_hero_battery, draw_hero_kpi_stack, draw_hero_ring,
    draw_inline_bar, draw_mirrored_bar_history, draw_section_header, hero_split, sample_bars,
    throughput_bars, timed_bars, HeaderSlot, HeroKpi, HistoryBar,
};
mod layout;
use crate::ai::AiModule;
use super::settings::{SOURCES_KEY, DEVICES_KEY};
use crate::config::{history_period_spec, HistoryPeriod, Prefs, HISTORY_PERIODS};
use crate::monitor::history::{HistoryPoint, SeriesQuery};
use crate::monitor::stats::{Snapshot, WindowsStats};
use crate::monitor::{
    format_bytes, format_percent, format_percent_precise, format_speed, format_speed_compact,
    MonitorModule,
};
use crate::power::{BatteryState, PowerModule};
use crate::theme::rgb_contrast;
use crate::theme::{selected_colors, hex_color, hex_with_alpha, is_light, palette_with_scheme, Palette};
use crate::ui::icons::{draw_vector_icon, Icon};
use crate::ui::button::{self, ButtonStyle, Feedback};
use crate::ui::{to_wide, Graphics};
use crate::weather::icon::draw_weather_icon;
use crate::weather::{describe_code, weekday_zh, WeatherModule};

const POPUP_WIDTH_DIP: f32 = 362.0;
const SHADOW_PAD: f32 = 12.0;
const CARD_PAD: f32 = 12.0;

#[derive(Debug, Clone, PartialEq)]
pub enum PopupAction {
    None,
    TogglePin,
    OpenSettings(String),
    OpenCitySearch,
    Close,
    RefreshCurrent,
    OpenUrl(&'static str),
    RemoveBattery(String),
    RestoreBatteries,
    Page(usize),
    ToggleItem(String),
    ToggleMenu(MenuKind),
    CloseMenu,
    SelectHistoryPeriod(String, i32),
    SelectGpu(String),
    Copy(String),
    Process(u32, u64, String),
    OpenVolume(String),
    RefreshNetwork(bool),
    SelectAdapter(u64),
    SelectDevice(String),
    ToggleAdapterAddresses,
    ToggleDisconnectedAdapters,
    SelectDisk(Option<String>),
    SelectAiSubscription(crate::ai::Subscription),
    SelectAiPeriod(crate::ai::magpie::MagpiePeriod),
    SelectAiMetric(crate::ai::AiActivityMetric),
}

#[derive(Debug, Clone)]
struct PopupHit {
    rect: D2D_RECT_F,
    action: PopupAction,
}

struct Chart {
    rect: D2D_RECT_F,
    samples: usize,
}

struct ChartInput<'a> {
    motion: Option<(&'a mut chrome::BarMotion, Instant)>,
    pointer: Option<(f32, f32)>,
    focused: Option<(usize, Option<usize>)>,
    charts: &'a mut Vec<Chart>,
}

impl ChartInput<'_> {
    fn select(&mut self, rect: D2D_RECT_F, samples: usize) -> (Option<f32>, Option<usize>) {
        let index = self.charts.len();
        let pointer = self.pointer.filter(|&(x, y)| layout::contains(rect, x, y)).map(|p| p.0);
        let cursor = self.focused.filter(|(i, _)| *i == index).and_then(|(_, at)| {
            (samples > 0).then(|| at.unwrap_or(samples - 1).min(samples - 1))
        });
        self.charts.push(Chart {rect, samples});
        (pointer, if self.pointer.is_none() { cursor } else { None })
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Focus {
    Action(PopupAction, usize),
    Chart(usize),
}

impl Focus {
    // A gateway or DNS address can appear on several adapters and again in diagnostics.
    fn at(hits: &[PopupHit], index: usize) -> Self {
        let action = &hits[index].action;
        let occurrence = hits[..index].iter().filter(|hit| &hit.action == action).count();
        Self::Action(action.clone(), occurrence)
    }

    fn hit<'a>(&self, hits: &'a [PopupHit]) -> Option<(usize, &'a PopupHit)> {
        let Self::Action(action, occurrence) = self else { return None };
        hits.iter().enumerate().filter(|(_, h)| &h.action == action).nth(*occurrence)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKind {
    History,
    Gpu,
    AiProvider,
    AiPeriod,
    AiMetric,
}

impl MenuKind {
    fn in_title_bar(self) -> bool {
        matches!(self, Self::Gpu | Self::AiProvider)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuTarget {
    Item(usize),
    Trigger,
    Panel,
    Outside,
}

const HISTORY_MENU_HEADER_H: f32 = 24.0;
const HISTORY_MENU_ROW_H: f32 = button::HEIGHT;
const HISTORY_MENU_ROW_GAP: f32 = 4.0;
const HISTORY_MENU_FOOTER_H: f32 = 32.0;
const HISTORY_MENU_PAD: f32 = 6.0;
const HISTORY_MENU_TOTAL_H: f32 = HISTORY_MENU_PAD
    + HISTORY_MENU_HEADER_H
    + HISTORY_PERIODS.len() as f32 * HISTORY_MENU_ROW_H
    + (HISTORY_PERIODS.len().saturating_sub(1)) as f32 * HISTORY_MENU_ROW_GAP
    + HISTORY_MENU_FOOTER_H
    + HISTORY_MENU_PAD;

pub struct DetailPopup {
    pub hwnd: HWND,
    class_name: Vec<u16>,
    pub active_key: Option<String>,
    pub pinned: bool,
    anchor: RECT,
    pub dpi: f32,
    pub phys_w: i32,
    pub phys_h: i32,
    pub hover_dip: Option<(f32, f32)>,
    hits: Vec<PopupHit>,
    charts: Vec<Chart>,
    bar_motion: chrome::BarMotion,
    page: usize,
    focus: Option<Focus>,
    keyboard_focus: bool,
    chart_sample: Option<usize>,
    pressed: Option<usize>,
    hovered: Option<usize>,
    menu: Option<MenuKind>,
    menu_focus: usize,
    menu_rect: D2D_RECT_F,
    menu_trigger: D2D_RECT_F,
    menu_hits: Vec<PopupHit>,
    menu_hovered: Option<usize>,
    menu_pressed: Option<MenuTarget>,
    pub feedback: Option<&'static str>,
    scroll: f32,
    max_scroll: f32,
    viewport: D2D_RECT_F,
    body_hits: std::ops::Range<usize>,
    reveal_focus: bool,
    started_at: Instant,
}

impl DetailPopup {
    pub fn new(class_name: &str) -> Self {
        Self {
            hwnd: HWND::default(),
            class_name: to_wide(class_name),
            active_key: None,
            pinned: false,
            anchor: RECT::default(),
            dpi: 96.0,
            phys_w: 0,
            phys_h: 0,
            hover_dip: None,
            hits: Vec::new(),
            charts: Vec::new(),
            bar_motion: chrome::BarMotion::default(),
            page: 0,
            focus: None,
            keyboard_focus: false,
            chart_sample: None,
            pressed: None,
            hovered: None,
            menu: None,
            menu_focus: 0,
            menu_rect: D2D_RECT_F::default(),
            menu_trigger: D2D_RECT_F::default(),
            menu_hits: Vec::new(),
            menu_hovered: None,
            menu_pressed: None,
            feedback: None,
            scroll: 0.0,
            max_scroll: 0.0,
            viewport: D2D_RECT_F::default(),
            body_hits: 0..0,
            reveal_focus: false,
            started_at: Instant::now(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.active_key.is_some() && !self.hwnd.0.is_null()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open(
        &mut self,
        key: String,
        anchor: RECT,
        gfx: &Graphics,
        monitor: &MonitorModule,
        weather: &WeatherModule,
        power: &PowerModule,
        ai: &AiModule,
        prefs: &Prefs,
        wnd_param: *const c_void,
    ) {
        self.anchor = anchor;
        self.ensure_window(wnd_param);
        self.set_page(0);
        if devices::expanded_id(&key).is_some() {
            self.focus = Some(Focus::Action(PopupAction::SelectDevice(key.clone()), 0));
            self.reveal_focus = true;
        }
        self.active_key = Some(key);
        self.sync_device_selection(power, prefs);
        self.render(gfx, monitor, weather, power, ai, prefs);
        if !self.hwnd.0.is_null() {
            unsafe {
                // UpdateLayeredWindow handles position and size. Raising on every sample would
                // cover the native process menu while TrackPopupMenu pumps timer messages.
                let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                let _ = SetForegroundWindow(self.hwnd);
            }
        }
    }

    pub fn toggle_device(&mut self, key: String) {
        let collapse = self.active_key.as_ref() == Some(&key);
        self.focus = Some(Focus::Action(PopupAction::SelectDevice(key.clone()), 0));
        self.reveal_focus = true;
        self.clear_hover();
        self.chart_sample = None;
        self.active_key = Some(if collapse { "power:@all".into() } else { key });
    }

    pub fn change_device_page(&mut self, page: usize) {
        // An expanded row would otherwise force the pager back to that device's page.
        if self.active_key.as_deref().and_then(devices::expanded_id).is_some() {
            self.active_key = Some("power:@all".into());
        }
        self.set_page(page);
    }

    pub fn sync_device_selection(&mut self, power: &PowerModule, prefs: &Prefs) -> bool {
        let Some(id) = self.active_key.as_deref().and_then(devices::expanded_id) else {
            return false;
        };
        if power.data.as_ref().is_none_or(|info| {
            info.visible_devices(prefs).any(|d| d.id == id)
        }) {
            return false;
        }
        self.change_device_page(self.page);
        true
    }

    pub fn close(&mut self) {
        self.active_key = None;
        self.pinned = false;
        self.hover_dip = None;
        self.hits.clear();
        self.charts.clear();
        self.set_page(0);
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn is_sliding(&self) -> bool {
        self.bar_motion.running()
    }

    pub fn is_menu_open(&self) -> bool {
        self.menu.is_some()
    }

    pub fn toggle_menu(&mut self, menu: MenuKind, monitor: &MonitorModule, ai: &AiModule, prefs: &Prefs) {
        if self.is_menu_open() {
            self.close_menu();
            return;
        }
        let Some(key) = self.active_key.as_deref() else { return };
        if menu == MenuKind::History {
            self.open_history_menu(prefs.period_seconds(key));
        } else {
            let options = menu.options(monitor, ai, key);
            if let Some(index) = options.iter().position(|item| item.selected) {
                self.open_menu(menu, index);
            }
        }
    }

    fn open_history_menu(&mut self, current_secs: u64) {
        let index = HISTORY_PERIODS
            .iter()
            .position(|p| p.secs == current_secs)
            .unwrap_or(2);
        self.open_menu(MenuKind::History, index);
    }

    fn open_menu(&mut self, menu: MenuKind, index: usize) {
        self.menu = Some(menu);
        self.menu_focus = index;
        self.menu_hits.clear();
        self.hover_dip = None;
        self.hovered = None;
        self.pressed = None;
        self.menu_hovered = None;
        self.menu_pressed = None;
    }

    pub fn close_menu(&mut self) {
        let Some(menu) = self.menu.take() else { return };
        self.menu_hits.clear();
        self.menu_hovered = None;
        self.menu_pressed = None;
        let trigger = PopupAction::ToggleMenu(menu);
        if self.keyboard_focus && !matches!(&self.focus, Some(Focus::Action(action, _)) if action == &trigger) {
            self.focus = Some(Focus::Action(trigger, 0));
        }
    }

    pub fn move_menu_focus(&mut self, delta: isize) {
        let len = self.menu_hits.len() as isize;
        if len == 0 {
            return;
        }
        let next = (self.menu_focus as isize + delta).rem_euclid(len) as usize;
        self.set_menu_focus(next);
    }

    pub fn set_menu_focus(&mut self, idx: usize) {
        if !self.menu_hits.is_empty() {
            self.menu_focus = idx.min(self.menu_hits.len() - 1);
            self.keyboard_focus = true;
            self.menu_hovered = None;
            self.menu_pressed = None;
        }
    }

    pub fn focused_menu_action(&self) -> PopupAction {
        self.menu_hits.get(self.menu_focus)
            .map_or(PopupAction::CloseMenu, |hit| hit.action.clone())
    }

    fn menu_target(&self, x: i32, y: i32) -> MenuTarget {
        let (dx, dy) = self.dip_point(x, y);
        if let Some(i) = self
            .menu_hits
            .iter()
            .position(|h| layout::contains(h.rect, dx, dy))
        {
            return MenuTarget::Item(i);
        }
        if layout::contains(self.menu_trigger, dx, dy) {
            return MenuTarget::Trigger;
        }
        if layout::contains(self.menu_rect, dx, dy) {
            return MenuTarget::Panel;
        }
        MenuTarget::Outside
    }

    fn dip_point(&self, x: i32, y: i32) -> (f32, f32) {
        let scale = self.dpi / 96.0;
        (x as f32 / scale, y as f32 / scale)
    }

    pub fn update_hover(&mut self, x: i32, y: i32) -> bool {
        if self.is_menu_open() {
            let next_menu_hover = match self.menu_target(x, y) {
                MenuTarget::Item(i) => Some(i),
                _ => None,
            };
            let changed = self.menu_hovered != next_menu_hover
                || self.hover_dip.is_some()
                || self.hovered.is_some();
            self.menu_hovered = next_menu_hover;
            self.hover_dip = None;
            self.hovered = None;
            return changed;
        }
        let p = self.dip_point(x, y);
        let inside = layout::contains(self.viewport, p.0, p.1)
            && self.charts.iter().any(|c| layout::contains(c.rect, p.0, p.1));
        let old = self.hover_dip;
        let old_control = self.hovered;
        self.hover_dip = inside.then_some(p);
        self.hovered = self.hit_index(x, y);
        old != self.hover_dip || old_control != self.hovered
    }

    pub fn clear_hover(&mut self) -> bool {
        self.hover_dip.take().is_some()
            | self.hovered.take().is_some()
            | self.menu_hovered.take().is_some()
    }

    pub fn scroll_to_top(&mut self) {
        self.scroll = 0.0;
        self.clear_hover();
        self.cancel_press();
    }

    pub fn scroll_by(&mut self, dip: f32) -> bool {
        if self.is_menu_open() && dip != 0.0 && self.menu_hits.iter().any(|h| h.rect == D2D_RECT_F::default()) {
            self.move_menu_focus(if dip > 0.0 { 1 } else { -1 });
            return true;
        }
        if self.is_menu_open() {
            return false;
        }
        let next = (self.scroll + dip).clamp(0.0, self.max_scroll);
        let changed = self.scroll != next;
        if changed {
            self.scroll = next;
            self.hover_dip = None;
            self.pressed = None;
            self.hovered = None;
        }
        changed
    }

    pub fn set_page(&mut self, page: usize) {
        if self.is_sliding() && !self.hwnd.0.is_null() {
            unsafe { let _ = KillTimer(self.hwnd, crate::TIMER_CHART_SLIDE); }
        }
        self.bar_motion = chrome::BarMotion::default();
        self.page = page;
        self.feedback = None;
        self.focus = None;
        self.keyboard_focus = false;
        self.chart_sample = None;
        self.hover_dip = None;
        self.pressed = None;
        self.hovered = None;
        self.menu = None;
        self.menu_hits.clear();
        self.menu_hovered = None;
        self.menu_pressed = None;
        self.scroll = 0.0;
        self.reveal_focus = false;
    }

    pub fn focus_next(&mut self, backwards: bool) {
        let stops = self.focus_stops();
        let n = stops.len();
        if n == 0 { return; }
        let current = stops.iter().position(|(focus, ..)| Some(focus) == self.focus.as_ref());
        let next = match (current, backwards) {
            (Some(i), true) => (i + n - 1) % n,
            (Some(i), false) => (i + 1) % n,
            (None, true) => n - 1,
            (None, false) => 0,
        };
        self.focus = Some(stops[next].0.clone());
        self.keyboard_focus = true;
        self.chart_sample = None;
        self.hover_dip = None;
        self.hovered = None;
        self.reveal_focus = true;
    }

    pub fn focused_action(&self) -> PopupAction {
        let Some((i, hit)) = self.focus.as_ref().and_then(|f| f.hit(&self.hits)) else { return PopupAction::None };
        if !self.body_hits.contains(&i) || layout::intersects(self.viewport, hit.rect).is_some() {
            hit.action.clone()
        } else {
            PopupAction::None
        }
    }

    pub fn move_chart_cursor(&mut self, direction: f32) {
        let step = if direction < 0.0 { -1 } else { 1 };
        let Some(Focus::Chart(i)) = self.focus else { return };
        if let Some(chart) = self.charts.get(i).filter(|c| c.samples > 0) {
            let last = chart.samples - 1;
            let index = self.chart_sample.unwrap_or(last).min(last);
            self.chart_sample = Some((index as i32 + step).clamp(0, last as i32) as usize);
            self.keyboard_focus = true;
            self.hover_dip = None;
            self.hovered = None;
            self.reveal_focus = true;
        }
    }

    fn focus_stops(&self) -> Vec<(Focus, D2D_RECT_F, bool)> {
        let mut stops: Vec<_> = self.hits.iter().enumerate().map(|(i, hit)| {
            (Focus::at(&self.hits, i), hit.rect, self.body_hits.contains(&i))
        }).collect();
        stops.extend(self.charts.iter().enumerate().map(|(i, chart)| (Focus::Chart(i), chart.rect, true)));
        stops.sort_by(|a, b| {
            let group = |rect: D2D_RECT_F, body| if body { 1 } else if rect.top < self.viewport.top { 0 } else { 2 };
            group(a.1, a.2).cmp(&group(b.1, b.2))
                .then(a.1.top.total_cmp(&b.1.top)).then(a.1.left.total_cmp(&b.1.left))
        });
        stops
    }

    fn hit_index(&self, phys_x: i32, phys_y: i32) -> Option<usize> {
        let (x, y) = self.dip_point(phys_x, phys_y);
        self.hits.iter().enumerate().rev().find(|(i, hit)| {
            layout::contains(hit.rect, x, y)
                && (!self.body_hits.contains(i) || layout::contains(self.viewport, x, y))
        }).map(|(i, _)| i)
    }

    pub fn clickable_at(&self, x: i32, y: i32) -> bool {
        if self.is_menu_open() {
            return matches!(self.menu_target(x, y), MenuTarget::Item(_) | MenuTarget::Trigger);
        }
        self.hit_index(x, y).is_some_and(|i| self.hits[i].action != PopupAction::None)
    }

    pub fn pointer_down(&mut self, x: i32, y: i32) {
        self.keyboard_focus = false;
        if self.is_menu_open() {
            let target = self.menu_target(x, y);
            self.menu_pressed = Some(target);
            self.menu_hovered = match target {
                MenuTarget::Item(i) => Some(i),
                _ => None,
            };
            return;
        }
        self.update_hover(x, y);
        self.pressed = self.hovered;
    }

    pub fn pointer_up(&mut self, x: i32, y: i32) -> PopupAction {
        if self.is_menu_open() {
            let pressed = self.menu_pressed.take();
            let target = self.menu_target(x, y);
            self.keyboard_focus = false;
            self.menu_hovered = match target {
                MenuTarget::Item(i) => Some(i),
                _ => None,
            };
            return match (pressed, target) {
                (Some(MenuTarget::Item(i)), MenuTarget::Item(j)) if i == j => {
                    self.menu_hits
                        .get(i)
                        .map_or(PopupAction::CloseMenu, |h| h.action.clone())
                }
                (Some(MenuTarget::Trigger), MenuTarget::Trigger) => PopupAction::CloseMenu,
                (Some(MenuTarget::Outside), _) => PopupAction::CloseMenu,
                _ => PopupAction::None,
            };
        }
        let pressed = self.pressed.take();
        self.keyboard_focus = false;
        self.update_hover(x, y);
        if let Some(i) = pressed.filter(|i| Some(*i) == self.hovered) {
            let action = self.hits[i].action.clone();
            self.focus = Some(Focus::at(&self.hits, i));
            action
        } else {
            PopupAction::None
        }
    }

    pub fn cancel_press(&mut self) {
        self.pressed = None;
        self.menu_pressed = None;
    }

    fn ensure_window(&mut self, wnd_param: *const c_void) {
        if !self.hwnd.0.is_null() && unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(self.hwnd) }.as_bool() {
            return;
        }
        self.hwnd = HWND::default();
        let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        if let Ok(hwnd) = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                PCWSTR(self.class_name.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                hinst,
                Some(wnd_param),
            )
        } {
            self.hwnd = hwnd;
        }
    }

    pub fn render(
        &mut self,
        gfx: &Graphics,
        monitor: &MonitorModule,
        weather: &WeatherModule,
        power: &PowerModule,
        ai: &AiModule,
        prefs: &Prefs,
    ) {
        let Some(ref key) = self.active_key else {
            return;
        };
        if self.hwnd.0.is_null() {
            return;
        }

        let key = key.clone();
        let target = POINT {
            x: self.anchor.left + (self.anchor.right - self.anchor.left) / 2,
            y: self.anchor.top + (self.anchor.bottom - self.anchor.top) / 2,
        };
        let monitor_handle = unsafe { MonitorFromPoint(target, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !unsafe { GetMonitorInfoW(monitor_handle, &mut mi) }.as_bool() { return; }
        let (mut dx, mut dy) = (0, 0);
        let _ = unsafe { GetDpiForMonitor(monitor_handle, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
        let dpi = if dx > 0 { dx } else { unsafe { GetDpiForWindow(self.hwnd) }.max(96) } as f32;
        let scale = dpi / 96.0;
        let (footer, page) = footer_layout(&key, power, prefs, self.page);
        self.page = page;
        let layout = body_layout(&key, monitor, weather, power, ai, prefs, page);
        let body_height = layout.height;
        let options = self.menu.map(|m| m.options(monitor, ai, &key)).unwrap_or_default();
        if self.menu == Some(MenuKind::History) {
            if !key.starts_with("system:") {
                self.close_menu();
            }
        } else if self.is_menu_open() {
            // Never commit a pending press on a new occupant after a device or account refresh.
            if options.is_empty() || (!self.menu_hits.is_empty() &&
                !self.menu_hits.iter().map(|h| &h.action).eq(options.iter().map(|o| &o.action))) {
                self.close_menu();
            }
        }
        let history_open = self.menu == Some(MenuKind::History);
        let min_for_menu = if history_open {
            layout::HEADER + TREND_HEADER_H + HISTORY_MENU_TOTAL_H + 14.0
        } else {
            0.0
        };
        let frame = layout::fit(
            self.anchor,
            mi.rcWork,
            scale,
            (layout::HEADER + body_height + footer).max(min_for_menu),
        );
        let p = frame.pad;
        let bottom = p + frame.shell_height;
        let available = frame.shell_height.max(0.0);
        let header = layout::HEADER.min(available * 0.4);
        let footer = footer.min((available - header - 1.0).max(0.0));
        let viewport = D2D_RECT_F { left: p, top: p + header, right: p + frame.shell_width, bottom: bottom - footer };
        let max_scroll = (body_height - (viewport.bottom - viewport.top)).max(0.0);
        if self.dpi != dpi || self.viewport != viewport {
            self.clear_hover();
            self.cancel_press();
            self.reveal_focus = true;
        }
        self.dpi = dpi;
        self.phys_w = frame.width;
        self.phys_h = frame.height;
        self.viewport = viewport;
        self.max_scroll = max_scroll;
        self.scroll = self.scroll.clamp(0.0, max_scroll);

        // The empty-state shortcut disappears on activation. Keep the keyboard at
        // the period selector so the next Tab continues through the usage section.
        if matches!(self.focus, Some(Focus::Action(PopupAction::SelectAiPeriod(period), _))
            if period == ai.resolved_period())
        {
            self.focus = Some(Focus::Action(PopupAction::ToggleMenu(MenuKind::AiPeriod), 0));
            self.reveal_focus = true;
        }

        let pal = palette_with_scheme(prefs.theme_mode, prefs.color_scheme);
        let light = is_light(prefs.theme_mode);
        let anim = self.started_at.elapsed().as_secs_f32();
        let focus = self.focus.clone();
        let focused_chart = match focus { Some(Focus::Chart(i)) => Some((i, self.chart_sample)), _ => None };
        // Settle at the actual data positions before showing a pointer or keyboard tooltip.
        let animate = gfx.animations_enabled && self.menu.is_none() && self.pressed.is_none()
            && self.hover_dip.is_none() && focused_chart.is_none();
        let frame_time = Instant::now();
        let mut motion = std::mem::take(&mut self.bar_motion);
        let mut hits = Vec::new();
        let mut charts = Vec::new();
        let mut body_hits = 0..0;
        let mut menu_rect = D2D_RECT_F::default();
        let mut menu_trigger = D2D_RECT_F::default();
        let mut menu_hits = Vec::new();
        let origin = frame.origin;
        // First layout obtains the measured hit rectangles. A focus move that reveals a clipped
        // target needs one more paint with the same layout, translated to its new scroll offset.
        for attempt in 0..2 {
            hits.clear();
            charts.clear();
            menu_hits.clear();
            menu_rect = D2D_RECT_F::default();
            menu_trigger = D2D_RECT_F::default();
            let header_extras = header_extras(&key, monitor, weather, power, ai, prefs);
            let _ = gfx.paint_layered(self.hwnd, frame.width, frame.height, dpi, Some(origin), |g, _, _| {
                draw_popup_shell(g, prefs, &key, self.menu, header_extras, &pal, light, p, p, frame.shell_width,
                    frame.shell_height, self.pinned, &mut hits);
                let start = hits.len();
                let mut chart_input = ChartInput {
                    motion: animate.then_some((&mut motion, frame_time)),
                    pointer: self.menu.is_none()
                        .then_some(self.hover_dip)
                        .flatten()
                        .filter(|&(x, y)| layout::contains(viewport, x, y)),
                    focused: if self.is_menu_open() { None } else { focused_chart },
                    charts: &mut charts,
                };
                let x = p + CARD_PAD;
                // A fixed gutter keeps content from shifting when the scroll indicator appears.
                let cw = frame.shell_width - CARD_PAD * 2.0;
                unsafe { g.dc_target.PushAxisAlignedClip(&viewport, D2D1_ANTIALIAS_MODE_ALIASED); }
                let y = viewport.top - self.scroll;
                draw_popup_contents(g, &key, monitor, weather, power, ai, prefs, &pal, light,
                    x, y, cw, &layout, anim, self.menu, &mut hits, &mut chart_input, page);
                draw_scroll_fades(g, &pal, viewport, self.scroll, max_scroll, footer > 0.0);
                unsafe { g.dc_target.PopAxisAlignedClip(); }
                body_hits = start..hits.len();
                if let Some(menu) = self.menu {
                    let trigger = PopupAction::ToggleMenu(menu);
                    let index = match &focus {
                        Some(Focus::Action(action, n)) if action == &trigger => *n,
                        _ => 0,
                    };
                    menu_trigger = hits.iter().filter(|hit| hit.action == trigger).nth(index)
                        .and_then(|hit| if menu.in_title_bar() {
                            Some(hit.rect)
                        } else {
                            layout::intersects(hit.rect, viewport)
                        }).unwrap_or_default();
                }
                draw_popup_footer(g, &key, weather, power, ai, prefs, &pal, x, viewport.bottom, cw, bottom, page, &mut hits);
                draw_scroll_indicator(g, &pal, viewport, self.scroll, max_scroll);
                let focused = match &focus {
                    Some(f @ Focus::Action(..)) => f.hit(&hits).map(|(i, hit)| (hit.rect, body_hits.contains(&i))),
                    Some(Focus::Chart(i)) => chart_input.charts.get(*i).map(|c| (c.rect, true)),
                    _ => None,
                };
                if !self.is_menu_open() {
                    let control = |i: usize| {
                        hits.get(i).map(|hit| (hit, body_hits.contains(&i).then_some(viewport)))
                    };
                    if let Some((hit, clip)) = self.hovered.and_then(control) {
                        let outline = matches!(hit.action, PopupAction::SelectAdapter(_) | PopupAction::SelectDisk(_)
                            | PopupAction::TogglePin | PopupAction::ToggleItem(_));
                        let state = Feedback::pointer(self.pressed == self.hovered, outline);
                        button::draw_feedback(g, &pal, hit.rect, state, clip);
                    }
                    if self.keyboard_focus {
                        if let Some((rect, body)) = focused {
                            button::draw_feedback(g, &pal, rect, Feedback::Focus, body.then_some(viewport));
                        }
                    }
                    if let Some(hit) = self.hovered.and_then(|i| hits.get(i)) {
                        if let Some(rect) = layout::intersects(hit.rect, viewport) {
                            let label = match &hit.action {
                                PopupAction::SelectDevice(key) => {
                                    devices::name_hint(g, power, prefs, key, hit)
                                }
                                _ => None,
                            };
                            if let Some(text) = label {
                                if self.feedback.is_none() {
                                    let top = if rect.top >= viewport.top + 28.0 { rect.top - 26.0 } else { rect.bottom + 3.0 };
                                    if top + 24.0 <= viewport.bottom {
                                        draw_feedback(g, prefs, &pal, text, viewport, top);
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(text) = self.feedback {
                    let top = focused.filter(|(_, body)| *body)
                        .and_then(|(r, _)| layout::intersects(viewport, r))
                        .map_or(viewport.top + 4.0, |r| r.top.max(viewport.top + 2.0));
                    draw_feedback(g, prefs, &pal, text, viewport, top.min(viewport.bottom - 26.0));
                }
                if let Some(menu) = self.menu.filter(|_| menu_trigger.right > menu_trigger.left) {
                    let pressed_item = match self.menu_pressed {
                        Some(MenuTarget::Item(i)) => Some(i),
                        _ => None,
                    };
                    let shell = D2D_RECT_F { left: p, top: p, right: p + frame.shell_width, bottom };
                    let focused = self.keyboard_focus.then_some(self.menu_focus);
                    menu_rect = match menu {
                        MenuKind::History => draw_history_dropdown(
                            g, prefs, &key, monitor.recorded_span_ms(), &pal, light, shell, menu_trigger,
                            self.menu_hovered, pressed_item, focused, &mut menu_hits,
                        ),
                        _ => self.draw_selector(
                            g, prefs, &options, &pal, light, shell, menu_trigger, &mut menu_hits,
                        ),
                    };
                }
            });
            if attempt > 0 || !self.reveal_focus { break; }
            let target = match self.focus.as_ref() {
                Some(Focus::Chart(i)) => charts.get(*i).map(|c| c.rect),
                Some(f @ Focus::Action(..)) => f.hit(&hits)
                    .filter(|(i, _)| body_hits.contains(i))
                    .map(|(i, h)| devices::reveal_rect(h, &hits[i + 1..])),
                _ => None,
            };
            let next = target.map_or(self.scroll, |r| layout::scroll_into_view(r, viewport, self.scroll, max_scroll));
            if self.scroll == next { break; }
            self.scroll = next;
        }
        self.reveal_focus = false;
        let same_hit = |i: usize| self.hits.get(i).zip(hits.get(i))
            .is_some_and(|(a, b)| a.rect == b.rect && a.action == b.action);
        self.pressed = self.pressed.filter(|&i| same_hit(i));
        self.hovered = self.hovered.filter(|&i| same_hit(i));
        self.hits = hits;
        if animate && charts.iter().any(|chart| layout::intersects(chart.rect, viewport).is_some()) {
            self.bar_motion = motion;
            if self.is_sliding() {
                unsafe { SetTimer(self.hwnd, crate::TIMER_CHART_SLIDE, 16, None); }
            }
        }
        self.charts = charts;
        self.body_hits = body_hits;
        self.menu_rect = menu_rect;
        self.menu_trigger = menu_trigger;
        self.menu_hits = menu_hits;
        if self.is_menu_open() && self.menu_hits.is_empty() {
            self.close_menu();
        }
        if self.focus.as_ref().is_some_and(|f| match f {
            Focus::Action(..) => f.hit(&self.hits).is_none(),
            Focus::Chart(i) => *i >= self.charts.len(),
        }) {
            self.focus = None;
        }
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::*;

    #[test]
    fn system_close_preserves_window_and_context_menu_uses_the_selected_row() {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{IsWindow, RegisterClassW, SendMessageW, WNDCLASSW, WM_CLOSE};
        let mut popup = DetailPopup::new("StatBarCloseTest");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(crate::popup_wnd_proc),
            hInstance: unsafe { GetModuleHandleW(None).unwrap().into() },
            lpszClassName: PCWSTR(popup.class_name.as_ptr()),
            ..Default::default()
        };
        assert_ne!(unsafe { RegisterClassW(&wc) }, 0);
        popup.ensure_window(std::ptr::null());
        let old = popup.hwnd;
        assert!(unsafe { IsWindow(old) }.as_bool());
        unsafe { SendMessageW(old, WM_CLOSE, WPARAM(0), LPARAM(0)); }
        assert!(unsafe { IsWindow(old) }.as_bool());
        popup.ensure_window(std::ptr::null());
        assert_eq!(popup.hwnd, old);
        popup.viewport = D2D_RECT_F { left: 0.0, top: 40.0, right: 360.0, bottom: 150.0 };
        let row = D2D_RECT_F { left: 10.0, top: 45.0, right: 220.0, bottom: 69.0 };
        let act = PopupAction::Process(27, 100, "demo".into());
        popup.hits.push(PopupHit { rect: row, action: act.clone() });
        popup.body_hits = 0..1;
        assert!(popup.process_menu(-1, -1).is_none());
        popup.focus_next(false);
        let (action, pt) = popup.process_menu(-1, -1).unwrap();
        assert_eq!(action, act);
        assert_eq!(popup.process_menu(pt.x, pt.y - 1).unwrap().0, act);
        popup.viewport.top = 80.0;
        assert!(popup.process_menu(-1, -1).is_none());
        unsafe { DestroyWindow(popup.hwnd).unwrap(); }
        popup.ensure_window(std::ptr::null());
        assert!(unsafe { IsWindow(popup.hwnd) }.as_bool());
    }

    #[test]
    fn detail_redraw_preserves_the_window_above_it() {
        use windows::Win32::UI::WindowsAndMessaging::{GetWindow, GetWindowRect, GW_HWNDPREV};

        // Two hidden topmost windows exercise native stacking without opening a modal menu.
        let mut popup = DetailPopup::new("STATIC");
        popup.ensure_window(std::ptr::null());
        popup.active_key = Some("system:CPU".into());
        let mut menu = DetailPopup::new("STATIC");
        menu.ensure_window(std::ptr::null());
        let above = |hwnd| std::iter::successors(Some(hwnd), |&w| unsafe { GetWindow(w, GW_HWNDPREV) }.ok())
            .any(|w| w == menu.hwnd);
        assert!(above(popup.hwnd));

        let prefs = Prefs::default();
        popup.render(&Graphics::new().unwrap(), &MonitorModule::new(), &WeatherModule::new(&prefs),
            &PowerModule::new(), &AiModule::new(), &prefs);
        let mut bounds = RECT::default();
        unsafe { GetWindowRect(popup.hwnd, &mut bounds).unwrap() };
        assert!(bounds.right - bounds.left > 1 && bounds.bottom - bounds.top > 1);
        assert!(above(popup.hwnd), "redraw raised the popup over its menu");
    }

    #[test]
    fn missing_gpu_samples_do_not_borrow_primary_card_or_switch_on_reorder() {
        use crate::monitor::stats::GpuAdapterSnap;
        use crate::alerts::{AlertKind, Alerts};
        let mut monitor = MonitorModule::new();
        monitor.sample();
        let gpu = |id: &str, load, temp_c| GpuAdapterSnap {
            luid: id.into(), name: id.into(), vendor_id: 0,
            load, temp_c, power_w: None, video_memory: None,
            video_memory_total: None, shared_video: None, engines: Default::default(),
        };
        let snap = monitor.latest.as_mut().unwrap();
        snap.gpu = Some(93.0);
        snap.gpu_temp_c = Some(86.0);
        snap.gpus = vec![gpu("primary", snap.gpu, snap.gpu_temp_c), gpu("second", None, None)];
        assert_eq!(gpu_readings(snap, Some("second")), (None, None));
        assert_eq!(gpu_readings(snap, Some("removed")), (None, None));
        snap.video_memory = Some(1024.0);
        snap.video_memory_total = Some(4096.0);
        assert_eq!(GpuMemory::for_adapter(snap, 1).height(), 0.0);
        snap.gpus[1].shared_video = Some(256.0);
        let integrated = GpuMemory::for_adapter(snap, 1);
        assert_eq!((integrated.dedicated, integrated.shared), (None, Some(256.0)));
        assert_eq!(integrated.proportions(), None);
        assert_eq!(integrated.height(), GPU_VRAM_HEIGHT);
        assert!(monitor.select_gpu_by_luid("second"));
        assert_eq!(monitor.percent_for("system:GPU"), None);
        let snap = monitor.latest.as_mut().unwrap();
        snap.gpus[1].load = Some(99.0);
        snap.gpus.swap(0, 1);
        assert_eq!(gpu_readings(snap, Some("second")), (Some(99.0), None));
        let mut prefs = Prefs::default();
        let rule = prefs.alerts.rule_mut(AlertKind::GpuLoad);
        rule.enabled = true;
        rule.threshold = 90.0;
        rule.duration_secs = 0;
        let notices = Alerts::default().check(&prefs, &monitor, &AiModule::new());
        assert_eq!(notices.len(), 2);
        assert_ne!(notices[0].key, notices[1].key);
        assert!(monitor.select_gpu_by_luid(notices[0].key.strip_prefix("system:GPU:").unwrap()));
        assert_eq!(monitor.percent_for("system:GPU"), Some(99.0));
        assert!(!monitor.select_gpu_by_luid("removed"));
        let snap = monitor.latest.as_mut().unwrap();
        snap.gpus.clear();
        assert_eq!(gpu_readings(snap, None), (Some(93.0), Some(86.0)));
        assert_eq!(GpuMemory::for_adapter(snap, 0).proportions(), Some((0.25, 0.0)));
    }

    #[test]
    fn keyboard_and_pointer_share_actions_and_reset_on_page_change() {
        let mut popup = DetailPopup::new("test");
        popup.dpi = 168.0;
        popup.viewport = D2D_RECT_F { left: 0.0, right: 160.0, top: 24.0, bottom: 50.0 };
        popup.hits = [PopupAction::Page(1), PopupAction::ToggleItem("power:mouse".into())]
            .into_iter().enumerate().map(|(i, action)| {
                let left = i as f32 * 80.0;
                PopupHit { rect: D2D_RECT_F { left, right: left + 76.0, top: 20.0, bottom: 44.0 }, action }
            }).collect();
        popup.body_hits = 0..2;
        popup.focus_next(true);
        assert!(popup.keyboard_focus);
        assert_eq!(popup.focused_action(), PopupAction::ToggleItem("power:mouse".into()));
        popup.focus_next(false);
        assert_eq!(popup.focused_action(), PopupAction::Page(1));
        assert!(popup.clickable_at(175, 56));
        assert!(!popup.clickable_at(150, 36)); // clipped control
        assert!(!popup.clickable_at(137, 56)); // gap between controls at 175% DPI
        popup.pointer_down(175, 56);
        assert!(!popup.keyboard_focus);
        assert_eq!((popup.pressed, popup.hovered), (Some(1), Some(1)));
        assert!(popup.update_hover(150, 36)); // clipped above the viewport
        assert_eq!((popup.pressed, popup.hovered), (Some(1), None));
        assert_eq!(popup.pointer_up(150, 36), PopupAction::None);
        popup.pointer_down(175, 56);
        assert_eq!(popup.pointer_up(175, 56), PopupAction::ToggleItem("power:mouse".into()));
        popup.pointer_down(175, 56);
        popup.cancel_press();
        assert_eq!(popup.pointer_up(175, 56), PopupAction::None);
        popup.set_page(1);
        assert_eq!(popup.focused_action(), PopupAction::None);
        assert!(popup.hit_index(300, 56).is_none());
    }

    #[test]
    fn repeated_gateway_rows_have_independent_focus_and_clipping() {
        let mut popup = DetailPopup::new("test");
        popup.viewport = D2D_RECT_F { left: 0.0, top: 46.0, right: 360.0, bottom: 128.0 };
        let action = PopupAction::Copy("192.168.1.1".into());
        for top in [50.0, 260.0] {
            popup.hits.push(PopupHit {
                rect: D2D_RECT_F { left: 12.0, top, right: 348.0, bottom: top + 24.0 },
                action: action.clone(),
            });
        }
        popup.body_hits = 0..2;
        popup.focus_next(false);
        assert_eq!(popup.focused_action(), action);
        popup.focus_next(false);
        assert_eq!(popup.focus.as_ref().unwrap().hit(&popup.hits).unwrap().0, 1);
        assert_eq!(popup.focused_action(), PopupAction::None);
        popup.focus_next(false);
        assert_eq!(popup.focused_action(), action);
    }

    #[test]
    fn process_actions_follow_visible_rows_and_support_keyboard_selection() {
        let mut popup = DetailPopup::new("test");
        let action = PopupAction::Process(91, 100, "example".into());
        popup.dpi = 144.0;
        popup.viewport = D2D_RECT_F { left: 0.0, top: 46.0, right: 362.0, bottom: 400.0 };
        popup.hits.push(PopupHit {
            rect: D2D_RECT_F { left: 18.0, top: 34.0, right: 344.0, bottom: 58.0 },
            action: action.clone(),
        });
        popup.body_hits = 0..1;
        assert_eq!(popup.process_at(45, 60), PopupAction::None);
        assert_eq!(popup.process_at(45, 75), action);
        popup.focus_next(false);
        assert_eq!(popup.focused_action(), action);
        popup.hits[0].action = PopupAction::Process(91, 200, "example".into());
        assert_eq!(popup.focused_action(), PopupAction::None);
        popup.feedback = Some("已复制");
        popup.set_page(1);
        assert!(popup.feedback.is_none());
    }

    #[test]
    fn each_chart_has_its_own_sample_cursor_and_can_reveal_offscreen_focus() {
        let mut popup = DetailPopup::new("test");
        popup.charts = [100.0, 180.0].into_iter().map(|top| Chart {
            rect: D2D_RECT_F { left: 12.0, right: 320.0, top, bottom: top + 40.0 }, samples: 7,
        }).collect();
        popup.focus_next(false);
        assert!(matches!(popup.focus, Some(Focus::Chart(0))));
        popup.move_chart_cursor(-1.0);
        assert_eq!(popup.chart_sample, Some(5));
        popup.focus_next(false);
        assert!(matches!(popup.focus, Some(Focus::Chart(1))));
        assert_eq!(popup.chart_sample, None);
        popup.move_chart_cursor(-1.0);
        popup.move_chart_cursor(-1.0);
        assert_eq!(popup.chart_sample, Some(4));
        assert!(popup.reveal_focus);
        let viewport = D2D_RECT_F { left: 0.0, right: 350.0, top: 46.0, bottom: 160.0 };
        assert_eq!(layout::scroll_into_view(popup.charts[1].rect, viewport, 0.0, 90.0), 60.0);
    }

    fn five_devices() -> PowerModule {
        use crate::power::{Peripheral, PowerInfo};

        let mut power = PowerModule::new();
        power.data = Some(PowerInfo {
            valid: true, ac_line: 1, reported_state: BatteryState::Absent, battery_percent: 255,
            devices: (0..5).map(|i| Peripheral {
                id: i.to_string(), name: format!("外设 {i} · 名称较长的蓝牙设备"), receiver: None,
                level: Some(i * 20), connected: Some(true),
                charging: i == 2, unavailable: false, offline: false, cached: false,
            }).collect(),
            ..Default::default()
        });
        power
    }

    #[test]
    fn power_links_follow_the_available_hardware() {
        let mut power = five_devices();
        power.data.as_mut().unwrap().devices[0].receiver = Some("USB".into());
        assert_eq!(devices::system_link(&power, "power:0"), None);
        for key in ["power:1", "power:@all"] {
            assert_eq!(devices::system_link(&power, key), Some("ms-settings:bluetooth"));
        }
        power.data.as_mut().unwrap().reported_state = BatteryState::Idle;
        for key in ["power:pc", "power:@all", "power:0", "power:1"] {
            assert_eq!(devices::system_link(&power, key), Some("ms-settings:powersleep"));
        }
    }

    #[test]
    fn device_rows_skip_offline_and_removed_devices_and_keep_their_identity() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};

        let mut power = five_devices();
        power.data.as_mut().unwrap().devices[4].offline = true;
        power.data.as_mut().unwrap().devices.reverse();
        let mut prefs = Prefs::default();
        prefs.remove_battery("1");
        prefs.remove_battery("3");
        prefs.battery_names.insert("0".into(), "鼠标".into());
        let monitor = MonitorModule::new();
        let weather = WeatherModule::new(&prefs);
        let ai = AiModule::new();
        let gfx = Graphics::new().unwrap();
        let pal = palette_with_scheme(1, 0);
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        let mut popup = DetailPopup::new("fixture");
        popup.dpi = 168.0;
        let key = "power:0";
        let layout = body_layout(key, &monitor, &weather, &power, &ai, &prefs, 0);
        popup.viewport = D2D_RECT_F { left: 0.0, top: 0.0, right: 250.0, bottom: layout.height };
        gfx.paint_dc_buffered(dc, 438, 480, popup.dpi, |g, _, _| {
            let mut input = ChartInput { motion: None, pointer: None, focused: None, charts: &mut popup.charts };
            draw_popup_contents(g, key, &monitor, &weather, &power, &ai, &prefs, &pal, true,
                0.0, 0.0, 250.0, &layout, 0.0, None, &mut popup.hits, &mut input, 0);
        }).unwrap();
        let mut no_info = prefs.clone();
        no_info.toggle_card(key, "info");
        let hidden = body_layout(key, &monitor, &weather, &power, &ai, &no_info, 0);
        let mut hidden_hits = Vec::new();
        gfx.paint_dc_buffered(dc, 438, 480, popup.dpi, |g, _, _| {
            devices::draw_devices(g, None, &pal, &power, &no_info, 0.0, 0.0, 250.0,
                &mut hidden_hits, 0, Some("0"));
        }).unwrap();
        unsafe { let _ = DeleteDC(dc); }
        let shift = layout.height - hidden.height;
        assert_eq!(shift, 2.0 * 22.0 + 4.0);
        assert_eq!(popup.hits.len(), hidden_hits.len());
        for (old, new) in popup.hits.iter().zip(&hidden_hits).skip(1) {
            assert_eq!(old.action, new.action);
            assert_eq!(old.rect.top - new.rect.top, shift);
            assert!(new.rect.bottom <= hidden.height);
        }
        popup.body_hits = 0..popup.hits.len();
        let targets: Vec<_> = popup.hits.iter().filter_map(|hit| match &hit.action {
            PopupAction::SelectDevice(key) => Some(key.as_str()),
            _ => None,
        }).collect();
        assert_eq!(targets, ["power:0", "power:2"]);
        let second = popup.hits[3].rect;
        assert_eq!(devices::name_hint(&gfx, &power, &prefs, "power:2", &popup.hits[3]),
            Some("外设 2 · 名称较长的蓝牙设备"));
        assert_eq!(devices::name_hint(&gfx, &power, &prefs, "power:0", &popup.hits[0]), None);
        assert_eq!(popup.hits.len(), 4);
        assert_eq!(popup.hits[1].action, PopupAction::ToggleItem("power:0".into()));
        assert_eq!(popup.hits[2].action, PopupAction::RemoveBattery("0".into()));
        let expanded = devices::reveal_rect(&popup.hits[0], &popup.hits[1..]);
        assert_eq!(expanded.top, popup.hits[0].rect.top);
        assert!(expanded.bottom >= popup.hits[2].rect.bottom && expanded.bottom <= second.top);
        assert_eq!(devices::reveal_rect(&popup.hits[3], &[]), second);
        let (x, y) = ((second.left * 1.75) as i32 + 4, (second.top * 1.75) as i32 + 4);
        popup.pointer_down(x, y);
        assert_eq!(popup.pointer_up(x, y), PopupAction::SelectDevice("power:2".into()));
        assert_eq!(popup.focused_action(), PopupAction::SelectDevice("power:2".into()));
        popup.toggle_device("power:0".into());
        assert_eq!(popup.active_key.as_deref(), Some("power:0"));

        prefs.remove_battery("2");
        let single = body_layout(key, &monitor, &weather, &power, &ai, &prefs, 0);
        assert_eq!(layout.height - single.height, 48.0);
        assert!(!popup.sync_device_selection(&power, &prefs));
        power.data.as_mut().unwrap().devices.last_mut().unwrap().connected = Some(false);
        assert!(popup.sync_device_selection(&power, &prefs));
        assert_eq!(popup.active_key.as_deref(), Some("power:@all"));
        assert!(popup.focus.is_none());
    }

    #[test]
    fn battery_and_devices_share_one_panel_and_keep_per_device_preferences() {
        let mut power = five_devices();
        let info = power.data.as_mut().unwrap();
        info.reported_state = BatteryState::Idle;
        info.battery_percent = 78;
        info.rate_mw = Some(0);
        let mut prefs = Prefs::default();
        let monitor = MonitorModule::new();
        let weather = WeatherModule::new(&prefs);
        let ai = AiModule::new();
        let layout = |key, power: &PowerModule, prefs: &Prefs| body_layout(key, &monitor, &weather, power, &ai, prefs, 0);
        let pc = layout("power:pc", &power, &prefs);
        assert_eq!(pc.top("battery", 0.0), Some(0.0));
        assert!(pc.top("devices", 0.0).unwrap() > 0.0);
        assert!(pc.top("devices", 0.0).unwrap() < pc.top("watts", 0.0).unwrap());
        assert!(pc.top("processes", 0.0).is_none());
        let collapsed = layout("power:@all", &power, &prefs);
        assert_eq!(pc.height, collapsed.height);
        assert_eq!(pc.top("devices", 0.0), collapsed.top("devices", 0.0));
        let before = layout("power:0", &power, &prefs);
        assert!(before.height > collapsed.height);
        assert_eq!(before.top("battery", 0.0), Some(0.0));
        assert_eq!(before.top("watts", 0.0).unwrap() - pc.top("watts", 0.0).unwrap(),
            before.height - collapsed.height);
        prefs.battery_names.insert("0".into(), "鼠标".into());
        power.sampled_at = Some(chrono::Local::now());
        let full = layout("power:0", &power, &prefs);
        assert_eq!(full.height - before.height, 44.0);
        let other = layout("power:1", &power, &prefs);
        prefs.toggle_card("power:0", "info");
        let hidden = layout("power:0", &power, &prefs);
        // Three detail rows and their gap disappear, while both device actions remain.
        assert_eq!(full.height - hidden.height, 3.0 * 22.0 + 4.0);
        assert!(hidden.height >= collapsed.height + 2.0 * button::HEIGHT);
        assert_eq!(layout("power:1", &power, &prefs).height, other.height);
        prefs.toggle_card("power:0", "info");
        assert_eq!(layout("power:0", &power, &prefs).height, full.height);

        prefs.toggle_card("power:pc", "watts");
        for key in ["power:pc", "power:@all", "power:0"] {
            let panel = layout(key, &power, &prefs);
            assert_eq!(panel.top("watts", 0.0), None);
            assert!(panel.top("devices", 0.0).is_some());
            assert!(panel.top("capacity", 0.0).is_some());
        }
        prefs.move_card("power:pc", "devices", "capacity", true);
        for key in ["power:pc", "power:@all", "power:0"] {
            let panel = layout(key, &power, &prefs);
            assert!(panel.top("devices", 0.0).unwrap() > panel.top("capacity", 0.0).unwrap());
        }
        prefs.toggle_card("power:pc", "devices");
        assert_eq!(layout("power:pc", &power, &prefs).top("devices", 0.0), None);
        assert_eq!(footer_layout("power:pc", &power, &prefs, 0), (0.0, 0));
        for key in ["power:@all", "power:0"] {
            let panel = layout(key, &power, &prefs);
            assert!(panel.top("devices", 0.0).unwrap() > panel.top("capacity", 0.0).unwrap());
            assert_eq!(footer_layout(key, &power, &prefs, 0), (layout::FOOTER, 0));
        }
        prefs.toggle_card("power:pc", "devices");
        prefs.move_card("power:pc", "devices", "watts", false);

        power.data.as_mut().unwrap().devices.clear();
        let battery_only = layout("power:@all", &power, &prefs);
        assert_eq!(battery_only.top("devices", 0.0), None);
        assert_eq!(battery_only.top("capacity", 0.0), pc.top("devices", 0.0));
        power.data.as_mut().unwrap().scan_failed = true;
        assert!(layout("power:pc", &power, &prefs).top("devices", 0.0).is_some());
    }

    #[test]
    fn expanding_collapsing_and_paging_devices_keeps_the_selected_row_reachable() {
        let mut power = five_devices();
        power.data.as_mut().unwrap().reported_state = BatteryState::Idle;
        let prefs = Prefs::default();
        let mut popup = DetailPopup::new("fixture");
        popup.active_key = Some("power:pc".into());
        assert_eq!(footer_layout("power:pc", &power, &prefs, 0), (layout::FOOTER, 0));
        popup.change_device_page(1);
        popup.keyboard_focus = true;
        popup.toggle_device("power:4".into());
        assert_eq!(footer_layout("power:4", &power, &prefs, 0).1, 1);
        popup.toggle_device("power:4".into());
        assert_eq!(popup.page, 1);
        assert_eq!(popup.active_key.as_deref(), Some("power:@all"));
        assert!(popup.keyboard_focus && popup.reveal_focus);
        assert_eq!(popup.focus, Some(Focus::Action(PopupAction::SelectDevice("power:4".into()), 0)));
        popup.toggle_device("power:4".into());
        popup.change_device_page(0);
        let key = popup.active_key.as_deref().unwrap();
        assert_eq!(key, "power:@all");
        assert_eq!(footer_layout(key, &power, &prefs, popup.page).1, 0);
    }

    #[test]
    fn charging_watts_are_not_component_consumption() {
        let mut power = five_devices();
        let base = power_capacity_height(&power);
        power.watt_history.push_back(crate::power::PowerWattSample {
            time: chrono::Local::now(),
            total_w: 12.0,
            battery_w: Some(12.0),
            cpu_w: Some(20.0),
            gpu_w: Some(8.0),
            charging: true,
            on_ac: true,
        });
        assert_eq!(component_power_rows(&power).last(), Some(("CPU + GPU 合计", 28.0)));
        assert_eq!(power_capacity_height(&power), base + 60.0);
        power.watt_history.back_mut().unwrap().gpu_w = None;
        assert_eq!(component_power_rows(&power).collect::<Vec<_>>(), [("CPU 功耗", 20.0)]);
        assert_eq!(power_capacity_height(&power), base + 20.0);
    }

    #[test]
    fn desktop_power_and_overview_can_switch_without_a_battery_or_peripherals() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};

        let mut power = five_devices();
        power.data.as_mut().unwrap().devices.clear();
        let prefs = Prefs::default();
        let monitor = MonitorModule::new();
        let weather = WeatherModule::new(&prefs);
        let ai = AiModule::new();
        let gfx = Graphics::new().unwrap();
        let pal = palette_with_scheme(2, 0);
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        for key in ["power:@all", "power:pc"] {
            let layout = body_layout(key, &monitor, &weather, &power, &ai, &prefs, 0);
            let mut hits = Vec::new();
            gfx.paint_dc_buffered(dc, 338, layout.height as i32, 96.0, |g, _, _| {
                let mut input = ChartInput { motion: None, pointer: None, focused: None, charts: &mut Vec::new() };
                draw_popup_contents(g, key, &monitor, &weather, &power, &ai, &prefs, &pal, false,
                    0.0, 0.0, 338.0, &layout, 0.0, None, &mut hits, &mut input, 0);
            }).unwrap();
            assert!(hits.is_empty());
        }
        unsafe { let _ = DeleteDC(dc); }
    }

    #[test]
    fn network_footer_only_refreshes_visible_details() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};
        let mut prefs = Prefs::default();
        let monitor = MonitorModule::new();
        let weather = WeatherModule::new(&prefs);
        let ai = AiModule::new();
        let power = PowerModule::new();
        let gfx = Graphics::new().unwrap();
        let pal = palette_with_scheme(1, 0);
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        let check = |prefs: &Prefs, refresh: bool| {
            let mut hits = Vec::new();
            let extras = header_extras("system:NET", &monitor, &weather, &power, &ai, prefs);
            gfx.paint_dc_buffered(dc, 362, 48, 96.0, |g, _, _| {
                draw_popup_shell(g, prefs, "system:NET", None, extras, &pal, true,
                    0.0, 0.0, 362.0, 48.0, false, &mut hits);
            }).unwrap();
            assert_eq!(hits.iter().any(|hit| hit.action == PopupAction::RefreshCurrent), refresh);
            assert!(hits.iter().any(|hit| hit.action == PopupAction::OpenUrl("ms-settings:network-status")));
        };
        prefs.toggle_card("system:NET", "quality");
        check(&prefs, true);
        prefs.toggle_card("system:NET", "interfaces");
        check(&prefs, false);
        prefs.toggle_card("system:NET", "quality");
        check(&prefs, true);
        prefs.toggle_service("google");
        check(&prefs, true);
        prefs.toggle_card("system:NET", "quality");
        check(&prefs, false);
        unsafe { let _ = DeleteDC(dc); }
    }

    #[test]
    fn five_device_fixture_renders_two_pages_with_fixed_footer_at_175_percent() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};

        let monitor = MonitorModule::new();
        let power = five_devices();
        let mut prefs = Prefs::default();
        prefs.ui_font_size = 14;
        let weather = WeatherModule::new(&prefs);
        let ai = AiModule::new();
        let anchor = RECT { left: 100, right: 140, top: 440, bottom: 480 };
        let work = RECT { left: 0, right: 1366, top: 0, bottom: 440 };
        let mut gfx = Graphics::new().unwrap();
        gfx.ui_font_scale = prefs.ui_font_scale();
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        assert!(!dc.0.is_null());
        for mode in [1, 2] {
            prefs.theme_mode = mode;
            let pal = palette_with_scheme(mode, 0);
            let (footer, _) = footer_layout("power:@all", &power, &prefs, 0);
            let body = devices::devices_height(&power, &prefs, 0, None);
            let frame = layout::fit(anchor, work, 1.75, layout::HEADER + body + footer);
            let p = frame.pad;
            let x = p + CARD_PAD;
            let w = frame.shell_width - 24.0;
            let bottom = p + frame.shell_height;
            let viewport = D2D_RECT_F { left: p, right: p + frame.shell_width, top: p + layout::HEADER, bottom: bottom - footer };
            let max = body - (viewport.bottom - viewport.top);
            assert!(max > 0.0);
            for (page, scroll) in [(0, 0.0), (0, max), (1, 0.0)] {
                let mut popup = DetailPopup::new("fixture");
                popup.dpi = 168.0;
                popup.viewport = viewport;
                gfx.paint_dc_buffered(dc, frame.width, frame.height, popup.dpi, |g, _, _| {
                    unsafe { g.dc_target.Clear(Some(&hex_color(pal.rail))); }
                    let extras = header_extras("power:@all", &monitor, &weather, &power, &ai, &prefs);
                    draw_popup_shell(g, &prefs, "power:@all", None, extras, &pal, mode == 1, p, p,
                        frame.shell_width, frame.shell_height, false, &mut popup.hits);
                    let start = popup.hits.len();
                    unsafe { g.dc_target.PushAxisAlignedClip(&viewport, D2D1_ANTIALIAS_MODE_ALIASED); }
                    devices::draw_devices(g, None, &pal, &power, &prefs, x, viewport.top - scroll,
                        w, &mut popup.hits, page, None);
                    unsafe { g.dc_target.PopAxisAlignedClip(); }
                    popup.body_hits = start..popup.hits.len();
                    draw_popup_footer(g, "power:@all", &weather, &power, &ai, &prefs, &pal,
                        x, viewport.bottom, w, bottom, page, &mut popup.hits);
                    draw_scroll_indicator(g, &pal, viewport, scroll, max);
                }).unwrap();
                assert!(popup.hits.iter().any(|h| h.action == PopupAction::Page(1 - page) && h.rect.top >= viewport.bottom));
                assert!(popup.hits.iter().any(|h| h.action == PopupAction::RefreshCurrent && h.rect.bottom <= bottom));
                for (i, hit) in popup.hits.iter().enumerate() {
                    if popup.body_hits.contains(&i) && layout::intersects(hit.rect, viewport).is_none() {
                        let at = |dip: f32| (dip * 1.75).round() as i32;
                        assert_ne!(popup.hit_index(at((hit.rect.left + hit.rect.right) * 0.5),
                            at((hit.rect.top + hit.rect.bottom) * 0.5)), Some(i));
                    }
                }
                let action = PopupAction::SelectDevice(format!("power:{}", if page == 1 { 4 } else if scroll == 0.0 { 1 } else { 3 }));
                assert!(popup.hits.iter().any(|h| h.action == action && layout::intersects(h.rect, viewport).is_some()));
            }
        }
        unsafe { let _ = DeleteDC(dc); }
    }

    fn fixture_bars(first: &[f64], second: &[f64]) -> Vec<HistoryBar> {
        sample_bars(first.len(), first.iter().enumerate().map(|(i, &value)| {
            (i as i64, value.is_finite().then_some(value), second.get(i).copied().filter(|v| v.is_finite()))
        }))
    }

    #[test]
    fn popup_charts_preserve_sample_selection_and_continuous_segmented_bars() {
        use crate::ai::model::{Quota, Service};
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetPixel, SelectObject,
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HGDIOBJ,
        };

        let dpi = 168.0;
        let (width, height) = (637, 1008);
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        assert!(!dc.0.is_null());
        let bmi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: width,
            biHeight: -height, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0,
            ..Default::default()
        }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let bitmap = unsafe { CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }.unwrap();
        let old = unsafe { SelectObject(dc, HGDIOBJ(bitmap.0)) };
        let bounds = |left, top, right, bottom| D2D_RECT_F { left, top, right, bottom };
        let at = |x: f32, y: f32| unsafe { GetPixel(dc, (x * 1.75) as i32, (y * 1.75) as i32).0 };
        let gfx = Graphics::new().unwrap();
        let mut prefs = Prefs::default();
        let mut ai = AiModule::new();
        ai.services.push(Service {
            name: "Statbar".into(),
            limits: vec![Quota { window_minutes: 300, used_percent: Some(62.0), resets_at: crate::ai::model::now_unix() + 3600,
                ..Default::default() }],
            ..Default::default()
        });
        ai.week = Some(crate::ai::magpie::GatewayUsage {
            series: [320, 480, -1, 504, 412, 820, 768].map(|n| crate::ai::magpie::UsagePoint {
                input: Some(n), output: Some(0), ..Default::default()
            }).to_vec(),
            ..Default::default()
        });
        ai.set_preview_report("ai:@overview", ai.week.clone().unwrap());
        prefs.toggle_card("ai:@overview", "summary");
        let samples = [256.0, 285.0, 610.0, 520.0, 1100.0, f64::NAN, 710.0, 390.0, 560.0];
        let other = [120.0, 260.0, 228.0, 510.0, 340.0, 510.0, 434.0, 620.0, 389.0];
        for mode in [1, 2] {
            prefs.theme_mode = mode;
            let pal = palette_with_scheme(mode, 0);
            let mut hits = Vec::new();
            let mut charts = Vec::new();
            let mut input = ChartInput { motion: None, pointer: None, focused: Some((0, Some(3))), charts: &mut charts };
            gfx.paint_dc_buffered(dc, width, height, dpi, |g, _, _| {
                unsafe { g.dc_target.Clear(Some(&hex_color(chrome::surface(&pal)))); }
                draw_mirrored_bar_history(
                    g,
                    None,
                    &pal,
                    bounds(12.0, 8.0, 352.0, 120.0),
                    &fixture_bars(&other, &samples),
                    1024.0,
                    1200.0,
                    hex_color(pal.chart_pink),
                    hex_color(pal.chart_blue),
                    |bar| format!("样本 {}", bar.range.start + 1),
                    &mut input,
                );
                draw_pair_row(g, None, "存储组成", "50% · 25%", 24.0, 194.0, 316.0,
                    hex_color(pal.ink), hex_color(pal.ink), true);
                draw_segmented_bar(g, bounds(24.0, 216.0, 339.0, 221.0), hex_color(pal.track),
                    &[(0.5, hex_color(pal.chart_mint)), (0.25, hex_color(pal.chart_amber))]);
                ai_detail::draw_ai_detail(g, None, &pal, &ai, &prefs, "ai:@overview", 12.0, 238.0,
                    340.0, None, &mut hits, &mut input);
            }).unwrap();
            assert_eq!(charts.iter().map(|chart| chart.samples).collect::<Vec<_>>(), [9, 7]);
            assert!(!hits.iter().any(|hit| matches!(hit.action, PopupAction::Copy(_))));
            let filled = at(25.0, 218.0);
            assert_eq!(filled, at(27.5, 218.0));
            assert_eq!(filled, at(29.0, 218.0));
        }
        unsafe {
            SelectObject(dc, old);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(dc);
        }
    }

    #[test]
    fn peak_uses_samples_not_the_axis_floor_and_invalid_is_not_zero() {
        assert_eq!(observed_peak([0.0, 3.0, 17.0]), Some(17.0));
        assert_eq!(observed_peak([f64::NAN, -2.0]), None);
        assert_eq!(observed_peak([0.0, f64::NAN]), Some(0.0));
    }

    #[test]
    fn mouse_and_keyboard_tooltips_receive_the_plotted_bin_in_both_directions() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};

        let gfx = Graphics::new().unwrap();
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        let pal = palette_with_scheme(1, 0);
        let rect = D2D_RECT_F { left: 0.0, top: 0.0, right: 336.0, bottom: 56.0 };
        // Samples at 22s and 24s fall inside the same clock-aligned column, with different peaks.
        let mut store = crate::monitor::history::HistoryStore::new();
        for i in 1..=45 {
            let mut point = history_point(i * 2_000);
            (point.net_up_hw, point.net_down_hw) = match i {
                11 => (18.1, 2.0),
                12 => (13.5, 4.0),
                _ => (0.0, 0.0),
            };
            store.push_point(point);
        }
        let query = store.query(90, 90_001, 2);
        let peaks = throughput_bars(&query, |p| p.network_peaks(false));
        let averages = timed_bars(&query, |points| (
            mean(points.iter().map(|p| p.net_up_hw)), mean(points.iter().map(|p| p.net_down_hw)),
        ));
        for pointer in [None, Some((84.0, 20.0))] {
            let seen = std::cell::Cell::new(0);
            gfx.paint_dc_buffered(dc, 336, 56, 96.0, |g, _, _| {
                let mut charts = Vec::new();
                let mut input = ChartInput { motion: None, pointer, focused: Some((0, Some(10))), charts: &mut charts };
                let colors = (hex_color(pal.chart_pink), hex_color(pal.chart_blue));
                draw_mirrored_bar_history(g, None, &pal, rect, &peaks, 20.0, 4.0,
                    colors.0, colors.1, |bar| {
                        assert_eq!(bar.range, 10..12);
                        assert_eq!((bar.first, bar.second), (Some(18.1), Some(4.0)));
                        seen.set(seen.get() + 1);
                        String::new()
                    }, &mut input);
                input.focused = Some((1, Some(10)));
                draw_bar_history(g, None, &pal, rect, &averages, 100.0,
                    colors.0, colors.1, |bar| {
                        assert_eq!(bar.range, 10..12);
                        assert_eq!((bar.first, bar.second), (Some(15.8), Some(3.0)));
                        seen.set(seen.get() + 1);
                        String::new()
                    }, &mut input, true);
                assert!(charts.iter().all(|chart| chart.samples == 42));
            }).unwrap();
            assert_eq!(seen.get(), 2);
        }
        unsafe { let _ = DeleteDC(dc); }
    }

    #[test]
    fn chart_marks_and_control_foregrounds_contrast_in_all_palettes() {
        for mode in 0..=2 {
            for scheme in &crate::theme::SCHEMES {
                let pal = palette_with_scheme(mode, scheme.id);
                for color in [pal.chart_blue, pal.chart_mint, pal.chart_pink, pal.chart_purple, pal.chart_amber, pal.chart_coral] {
                    assert!(rgb_contrast(hex_color(chart_mark(color, &pal)), hex_color(pal.card)) >= 3.0);
                }
                for color in [pal.accent, pal.ink, pal.muted, pal.success, pal.warning, pal.danger] {
                    assert!(rgb_contrast(hex_color(color), hex_color(pal.card)) >= 4.5);
                }
                assert!(rgb_contrast(hex_color(pal.accent), hex_color(pal.selected)) >= 4.5);
            }
        }
    }

    #[test]
    fn cpu_dual_trend_renders_continuous_second_series_without_slope_breaks() {
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetPixel, SelectObject,
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HGDIOBJ,
        };

        let (width, height) = (360, 120);
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        assert!(!dc.0.is_null());
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = unsafe { CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }.unwrap();
        let old = unsafe { SelectObject(dc, HGDIOBJ(bitmap.0)) };
        let gfx = Graphics::new().unwrap();
        let pal = palette_with_scheme(1, 0);
        // High contrast intentionally uses a dashed secondary stroke.
        let check_solid = !crate::theme::system_high_contrast();
        let user = vec![10.0; 20];
        let kernel: Vec<f64> = (0..20)
            .map(|i| if i % 2 == 0 { 20.0 } else { 85.0 })
            .collect();
        let chart = D2D_RECT_F {
            left: 20.0,
            top: 10.0,
            right: 340.0,
            bottom: 110.0,
        };
        let mut charts = Vec::new();
        let mut input = ChartInput {
            motion: None,
            pointer: None,
            focused: None,
            charts: &mut charts,
        };
        gfx.paint_dc_buffered(dc, width, height, 96.0, |g, _, _| {
            unsafe { g.dc_target.Clear(Some(&hex_color(chrome::surface(&pal)))); }
            draw_bar_history(
                g,
                None,
                &pal,
                chart,
                &fixture_bars(&user, &kernel),
                100.0,
                hex_color(pal.chart_blue),
                hex_color(pal.chart_pink),
                |_| String::new(),
                &mut input,
                true,
            );
        })
        .unwrap();

        if check_solid {
            // Match the composited series colors, allowing Direct2D channel rounding.
            let expected = |ink| {
                let c = crate::ui::meter::blend(hex_color(pal.card), hex_color(ink), pal.history_opacity);
                [c.r, c.g, c.b].map(|v| (v * 255.0).round() as u8)
            };
            let user_ink = expected(pal.chart_blue);
            let kernel_ink = expected(pal.chart_pink);
            let mut has_user = false;
            let mut has_kernel = false;
            for px in 25..335 {
                for py in 12..106 {
                    let [r, g, b, _] = unsafe { GetPixel(dc, px, py).0 }.to_le_bytes();
                    let matches = |ink: [u8; 3]| [r, g, b].into_iter().zip(ink).all(|(a, b)| a.abs_diff(b) <= 2);
                    has_user |= matches(user_ink);
                    has_kernel |= matches(kernel_ink);
                }
            }
            assert!(has_user, "missing user bar series");
            assert!(has_kernel, "missing stacked kernel bar series");
        }

        unsafe {
            SelectObject(dc, old);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(dc);
        }
    }

    #[test]
    fn gpu_engine_formatter_hides_zero_obscure_engines_but_keeps_active_ones() {
        let mut raw = BTreeMap::new();
        raw.insert("3D".into(), 12.0);
        raw.insert("Copy".into(), 0.0);
        raw.insert("GSC".into(), 0.0);
        raw.insert("HighPriority3D".into(), 0.0);
        raw.insert("Overlay".into(), 2.5);
        let list = format_gpu_engines(&raw);
        let names: Vec<_> = list.iter().map(|e| e.0.as_str()).collect();
        assert!(names.contains(&"3D 渲染"));
        assert!(names.contains(&"显存传输"));
        assert!(names.contains(&"硬件调度"));
        assert!(!names.contains(&"安全引擎"));
    }

    #[test]
    fn percent_trend_reserves_stable_right_axis_for_all_scales() {
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject,
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HGDIOBJ,
        };

        let (width, height) = (360, 120);
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = unsafe { CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }.unwrap();
        let old = unsafe { SelectObject(dc, HGDIOBJ(bitmap.0)) };
        let gfx = Graphics::new().unwrap();
        let pal = palette_with_scheme(1, 0);
        let full = D2D_RECT_F { left: 12.0, top: 20.0, right: 326.0, bottom: 90.0 };
        let samples = [12.0, 24.0, 35.0];

        let mut auto_charts = Vec::new();
        let mut full_charts = Vec::new();
        let mut empty_charts = Vec::new();
        gfx.paint_dc_buffered(dc, width, height, 96.0, |g, _, _| {
            let mut input = ChartInput { motion: None, pointer: None, focused: None, charts: &mut auto_charts };
            draw_bar_history(
                g, None, &pal, full, &fixture_bars(&samples, &[]), 40.0,
                hex_color(pal.chart_blue), hex_color(pal.chart_pink), |_| String::new(), &mut input, false,
            );
            let mut input = ChartInput { motion: None, pointer: None, focused: None, charts: &mut full_charts };
            draw_bar_history(
                g, None, &pal, full, &fixture_bars(&samples, &[]), 100.0,
                hex_color(pal.chart_blue), hex_color(pal.chart_pink), |_| String::new(), &mut input, false,
            );
            let empty = [f64::NAN, f64::NAN];
            let mut input = ChartInput { motion: None, pointer: None, focused: None, charts: &mut empty_charts };
            draw_bar_history(
                g, None, &pal, full, &fixture_bars(&empty, &[]), 100.0,
                hex_color(pal.chart_blue), hex_color(pal.chart_pink), |_| String::new(), &mut input, false,
            );
        }).unwrap();

        assert_eq!(auto_charts.len(), 1);
        assert_eq!(full_charts.len(), 1);
        assert!(empty_charts.is_empty());
        assert!((auto_charts[0].rect.right - full_charts[0].rect.right).abs() < 0.01);

        unsafe {
            SelectObject(dc, old);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(dc);
        }
    }

    #[test]
    fn history_dropdown_intercepts_input_and_supports_keyboard_navigation() {
        let mut popup = DetailPopup::new("dropdown_test");
        popup.dpi = 96.0;
        popup.active_key = Some("system:CPU".into());
        popup.viewport = D2D_RECT_F { left: 12.0, top: 58.0, right: 374.0, bottom: 420.0 };
        popup.max_scroll = 100.0;
        popup.hits.push(PopupHit {
            rect: D2D_RECT_F { left: 24.0, top: 70.0, right: 350.0, bottom: 110.0 },
            action: PopupAction::Copy("underlying".into()),
        });
        popup.body_hits = 0..1;

        popup.open_history_menu(900);
        assert!(popup.is_menu_open());
        assert_eq!(popup.menu_focus, 3);
        assert!(!popup.scroll_by(20.0));

        popup.menu_trigger = D2D_RECT_F { left: 110.0, top: 23.0, right: 196.0, bottom: 47.0 };
        popup.menu_rect = D2D_RECT_F { left: 110.0, top: 51.0, right: 316.0, bottom: 300.0 };
        popup.menu_hits = HISTORY_PERIODS
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let top = 80.0 + i as f32 * 32.0;
                PopupHit {
                    rect: D2D_RECT_F { left: 116.0, top, right: 310.0, bottom: top + 30.0 },
                    action: PopupAction::SelectHistoryPeriod("system:CPU".into(), p.secs as i32),
                }
            })
            .collect();

        // Clicking an item selects that period.
        assert!(popup.clickable_at(140, 245));
        assert!(popup.clickable_at(140, 35)); // trigger
        assert!(!popup.clickable_at(140, 65)); // panel header
        assert!(!popup.clickable_at(40, 90)); // masked control
        popup.pointer_down(140, 245); // index 5 (1h: top=240..270)
        assert_eq!(
            popup.pointer_up(140, 245),
            PopupAction::SelectHistoryPeriod("system:CPU".into(), 3600)
        );

        // Clicking outside closes the dropdown without triggering the underlying hit.
        popup.pointer_down(40, 90);
        assert_eq!(popup.pointer_up(40, 90), PopupAction::CloseMenu);

        // Clicking the trigger closes the open dropdown.
        popup.pointer_down(140, 35);
        assert_eq!(popup.pointer_up(140, 35), PopupAction::CloseMenu);

        // Keyboard navigation wraps cleanly across all 6 options.
        popup.move_menu_focus(1);
        assert_eq!(popup.focused_menu_action(), PopupAction::SelectHistoryPeriod("system:CPU".into(), 1800));
        popup.set_menu_focus(usize::MAX);
        assert_eq!(popup.focused_menu_action(), PopupAction::SelectHistoryPeriod("system:CPU".into(), 3600));
        popup.move_menu_focus(1);
        assert_eq!(popup.focused_menu_action(), PopupAction::SelectHistoryPeriod("system:CPU".into(), 30));

        popup.close_menu();
        assert!(!popup.is_menu_open());
        assert!(popup.clickable_at(40, 90));
        assert_eq!(popup.focus, Some(Focus::Action(PopupAction::ToggleMenu(MenuKind::History), 0)));
    }

    #[test]
    fn compact_history_dropdown_keeps_every_period_visible() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};

        let mut gfx = Graphics::new().unwrap();
        gfx.ui_font_scale = 14.0 / 12.0;
        let prefs = Prefs::default();
        let pal = palette_with_scheme(1, 0);
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        for (w, h) in [(244.0, 334.0), (208.0, 286.0), (184.0, 248.0)] {
            let shell = D2D_RECT_F { left: 0.0, top: 0.0, right: w, bottom: h };
            let mut hits = Vec::new();
            let mut items = Vec::new();
            gfx.paint_dc_buffered(dc, 500, 680, 192.0, |g, _, _| {
                draw_popup_shell(g, &prefs, "system:CPU", None, HeaderExtras::default(), &pal, true,
                    0.0, 0.0, w, h, false, &mut hits);
                draw_section_header(
                    g, None, &pal, &prefs, "负载历史", HeaderSlot::Empty,
                    HeaderSlot::PeriodPill { key: "system:CPU", open: true },
                    CARD_PAD + 2.0, layout::HEADER + 8.0, w - CARD_PAD * 2.0 - 4.0, &mut hits,
                );
                let trigger = hits.iter().find(|h| h.action == PopupAction::ToggleMenu(MenuKind::History)).unwrap().rect;
                assert!(hits.iter().all(|hit| hit.action == PopupAction::ToggleMenu(MenuKind::History)
                    || layout::intersects(trigger, hit.rect).is_none()));
                let menu = draw_history_dropdown(g, &prefs, "system:CPU", None, &pal, true,
                    shell, trigger, None, None, Some(5), &mut items);
                assert_eq!(layout::intersects(menu, shell), Some(menu));
                assert!(menu.top > trigger.bottom);
                assert_eq!(items.len(), HISTORY_PERIODS.len());
                assert!(items.iter().all(|item| layout::intersects(menu, item.rect) == Some(item.rect)
                    && item.rect.bottom - item.rect.top >= 20.0));
                assert!(items.windows(2).all(|pair| pair[0].rect.bottom < pair[1].rect.top));
            }).unwrap();
        }
        // Bottom-card trigger (such as MEM trend) flips upward cleanly within the shell.
        let shell = D2D_RECT_F { left: 0.0, top: 0.0, right: POPUP_WIDTH_DIP, bottom: 420.0 };
        let mut hits = Vec::new();
        let mut items = Vec::new();
        gfx.paint_dc_buffered(dc, 760, 880, 192.0, |g, _, _| {
            draw_section_header(
                g, None, &pal, &prefs, "占用历史", HeaderSlot::Meta("峰值 75.8%"),
                HeaderSlot::PeriodPill { key: "system:MEM", open: true },
                CARD_PAD + 2.0, 320.0, POPUP_WIDTH_DIP - CARD_PAD * 2.0 - 4.0, &mut hits,
            );
            let trigger = hits.iter().find(|h| h.action == PopupAction::ToggleMenu(MenuKind::History)).unwrap().rect;
            let menu = draw_history_dropdown(g, &prefs, "system:MEM", None, &pal, true,
                shell, trigger, None, None, Some(2), &mut items);
            assert_eq!(layout::intersects(menu, shell), Some(menu));
            assert!(menu.bottom < trigger.top);
            assert_eq!(items.len(), HISTORY_PERIODS.len());
        }).unwrap();
        unsafe { let _ = DeleteDC(dc); }
    }

    fn history_point(ts: i64) -> HistoryPoint {
        HistoryPoint {
            ts,
            cpu: Some(30.0),
            cpu_max: None,
            user: Some(20.0),
            kernel: Some(10.0),
            mem_pct: None,
            mem_pct_max: None,
            mem_bytes: None,
            gpu: None,
            gpu_max: None,
            gpu_temp: None,
            gpus: Vec::new(),
            disk_read: None,
            disk_write: None,
            disk_read_max: None,
            disk_write_max: None,
            disks: Vec::new(),
            net_up_hw: 0.0,
            net_down_hw: 0.0,
            net_up_hw_max: None,
            net_down_hw_max: None,
            net_up_all: 0.0,
            net_down_all: 0.0,
            net_up_all_max: None,
            net_down_all_max: None,
        }
    }

    #[test]
    fn history_starts_on_the_right_and_completed_columns_do_not_regroup() {
        use crate::monitor::history::HistoryStore;
        for period in HISTORY_PERIODS {
            for interval in [1, 2, 5] {
                let mut history = HistoryStore::new();
                let bars = |h: &HistoryStore, now| {
                    throughput_bars(&h.query(period.secs, now, interval), |p| p.network_peaks(false))
                };
                history.push_point(history_point(0));
                let start = bars(&history, 0);
                let last = start.len() - 1;
                assert!(start[..last].iter().all(|bar| bar.range.is_empty()));
                assert_eq!(start[last].range, 0..1);
                let step = start[last - 1].span_ms.unwrap().0.abs();
                let mut point = history_point(step - 1);
                point.net_up_hw = 45.0;
                history.push_point(point);
                assert_eq!(bars(&history, step - 1)[last].range, 0..2);
                history.push_point(history_point(step));
                let moved = bars(&history, step);
                assert_eq!(moved.len(), start.len());
                assert_eq!(moved[last - 1].range, 0..2);
                assert_eq!(moved[last - 1].first, Some(45.0));
                assert_eq!(moved[last].range, 2..3);
                history.push_point(history_point(step + 1));
                assert_eq!(bars(&history, step + 1)[last - 1].range, 0..2);
                history.push_point(history_point(period.secs as i64 * 1000));
                assert_eq!(bars(&history, period.secs as i64 * 1000).len(), start.len());
            }
        }
    }

    #[test]
    fn popup_slides_only_while_visible_and_not_reading_a_value() {
        let mut gfx = Graphics::new().unwrap();
        gfx.animations_enabled = true;
        let mut monitor = MonitorModule::new();
        monitor.sample();
        let mut snap = monitor.latest.take().unwrap();
        snap.cpu = Some(35.0);
        snap.user = 30.0;
        snap.kernel = 5.0;
        monitor.history = crate::monitor::history::HistoryStore::new();
        let mut prefs = Prefs::default();
        prefs.history_seconds.insert("system:CPU".into(), 30);
        let weather = WeatherModule::new(&prefs);
        let power = PowerModule::new();
        let ai = AiModule::new();
        let mut popup = DetailPopup::new("STATIC");
        popup.ensure_window(std::ptr::null());
        popup.active_key = Some("system:CPU".into());
        let mut sample = |popup: &mut DetailPopup, g: &Graphics, ts| {
            monitor.push_test_snapshot(snap.clone(), ts);
            popup.render(g, &monitor, &weather, &power, &ai, &prefs);
        };
        sample(&mut popup, &gfx, 0);
        assert!(!popup.is_sliding());
        sample(&mut popup, &gfx, 2000);
        assert!(popup.is_sliding());
        let rect = popup.charts[0].rect;
        popup.hover_dip = Some((rect.right - 2.0, rect.top + 2.0));
        sample(&mut popup, &gfx, 4000);
        assert!(!popup.is_sliding());
        popup.clear_hover();
        sample(&mut popup, &gfx, 6000);
        gfx.animations_enabled = false;
        sample(&mut popup, &gfx, 8000);
        assert!(!popup.is_sliding());
        gfx.animations_enabled = true;
        sample(&mut popup, &gfx, 10000);
        sample(&mut popup, &gfx, 12000);
        assert!(popup.is_sliding());
        popup.close();
        assert!(!popup.is_sliding());
    }

    #[test]
    fn hourly_bars_keep_sleep_gaps_and_the_time_under_the_cursor() {
        let now = 1_750_000_000_000i64;
        let mut history = crate::monitor::history::HistoryStore::new();
        for i in 0..=360 {
            if !(140..=215).contains(&i) {
                history.push_point(history_point(now - (360 - i) * 10_000));
            }
        }
        let query = history.query(3600, now, 2);
        let bars = timed_bars(&query, |pts| (mean(pts.iter().filter_map(HistoryPoint::user_avg)), None));
        assert_eq!(bars.len(), 42);
        assert_eq!(bars[16].first, Some(20.0));
        assert!(bars[17..25].iter().all(|bar| bar.first.is_none() && bar.range.is_empty()));
        assert_eq!(bars[25].first, Some(20.0));
        let (start, end) = bars[21].span_ms.unwrap();
        assert!((start..end).contains(&(now - 1_800_000)));
        assert!(bars[21].time(&query, "均值").contains("无采样"));
        assert_eq!(bars[0].range.start, 0);
        assert_eq!(bars.last().unwrap().range.end, query.points.len());
        assert!(bars.windows(2).all(|pair| pair[0].range.end == pair[1].range.start));

        assert_eq!(format_sample_time(now, now, 300), "现在");
        assert_eq!(format_sample_time(now, now - 18_000, 300), "18秒前");
        assert_eq!(format_recorded_span(None), "刚开始记录");
        assert_eq!(format_recorded_span(Some(42 * 60 * 1000)), "已记录 42 分钟");
        assert_eq!(format_recorded_span(Some(3600 * 1000)), "已记录 1 小时");
    }

    #[test]
    fn partial_history_axes_and_bins_use_the_same_window() {
        let mut history = crate::monitor::history::HistoryStore::new();
        history.push_point(history_point(0));
        history.push_point(history_point(88_000));
        let query = history.query(300, 88_000, 2);
        assert_eq!(history_period_spec(query.window_secs).axis_start, "5 分钟前");
        let bars = throughput_bars(&query, |p| p.network_peaks(false));
        assert_eq!(bars[0].span_ms.unwrap().0, -212_000);
        assert!(bars[..29].iter().all(|bar| bar.range.is_empty()));
        assert_eq!(bars.last().unwrap().span_ms.unwrap().1, 88_000);
        assert_eq!(bars.last().unwrap().time(&query, "峰值"), "现在");
        assert_eq!(dropdown_period_hint("system:NET", history_period_spec(900), None), "区间峰值");
        assert_eq!(dropdown_period_hint("system:CPU", history_period_spec(900), None), "10秒均值");
    }

    #[test]
    fn throughput_bars_use_the_recorded_peaks_instead_of_ten_second_averages() {
        use crate::monitor::history::{DiskPoint, HistoryStore};
        let mut history = HistoryStore::new();
        for i in 0..10 {
            let mut p = history_point(i * 1000);
            let burst = if i == 4 { 100.0 } else { 0.0 };
            p.net_down_hw = burst;
            p.net_down_all = burst * 2.0;
            p.disk_read = Some(burst);
            p.disks.push(DiskPoint {
                id: "disk".into(), read: None, write: Some(burst * 0.5), read_max: None, write_max: None,
            });
            history.push_point(p);
        }
        history.push_point(history_point(900_000));
        let query = history.query(900, 900_000, 1);
        assert!(query.is_aggregated);
        assert_eq!(query.points[0].net_down_hw, 10.0);
        assert_eq!(query.points[0].disk_read, Some(10.0));
        let network = throughput_bars(&query, |p| p.network_peaks(false));
        assert_eq!(network[0].second, Some(100.0));
        assert_eq!(network[1].second, None);
        assert_eq!(network.last().unwrap().second, Some(0.0));
        assert!(network[0].time(&query, "峰值").contains("峰值"));
        assert_eq!(throughput_bars(&query, |p| p.network_peaks(true))[0].second, Some(200.0));
        assert_eq!(throughput_bars(&query, |p| p.disk_peaks(None))[0].first, Some(100.0));
        let selected = throughput_bars(&query, |p| p.disk_peaks(Some("disk")));
        assert_eq!((selected[0].first, selected[0].second), (None, Some(50.0)));
    }

    #[test]
    fn history_dropdown_renders_cleanly_in_light_and_dark_themes() {
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject,
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HGDIOBJ,
        };
        let now = std::time::Instant::now();
        let now_ms = crate::monitor::history::now_unix_ms();
        let mut monitor = MonitorModule::new();
        for i in 0..40 {
            let t = i as f64;
            let user = 16.0 + 18.0 * (t * 0.3).sin().abs();
            let kernel = 4.0 + 6.0 * (t * 0.5).cos().abs();
            let snap = Snapshot {
                at: now,
                cpu: Some(user + kernel),
                user,
                kernel,
                memory: 11.2 * 1024.0 * 1024.0 * 1024.0,
                total_memory: 16.0 * 1024.0 * 1024.0 * 1024.0,
                committed: None,
                commit_limit: None,
                cache: None,
                nonpaged: None,
                frequency_mhz: Some(2480.0),
                cpu_temp_c: Some(54.0),
                cpu_power_w: Some(18.5),
                gpu: None,
                gpu_temp_c: None,
                gpu_power_w: None,
                video_memory: None,
                video_memory_total: None,
                shared_video: None,
                disk_read_bps: None,
                disk_write_bps: None,
                disk_sample_at: None,
                net_down_bps: 0.0,
                net_up_bps: 0.0,
                threads: BTreeMap::new(),
                engines: BTreeMap::new(),
                gpus: Vec::new(),
                volumes: Vec::new(),
                volumes_at: None,
                disks: Vec::new(),
                interfaces: Vec::new(),
            };
            monitor.push_test_snapshot(snap, now_ms - (39 - i) * 5000);
        }

        let mut prefs = Prefs::default();
        prefs.history_seconds.insert("system:CPU".into(), 300);
        let weather = WeatherModule::new(&prefs);
        let power = PowerModule::new();
        let ai = AiModule::new();
        let gfx = Graphics::new().unwrap();
        let scale = 1.5f32;
        let dpi = 96.0 * scale;
        let pad = SHADOW_PAD;
        let shell_w = POPUP_WIDTH_DIP;
        let cw = shell_w - CARD_PAD * 2.0;
        let layout = body_layout("system:CPU", &monitor, &weather, &power, &ai, &prefs, 0);
        let shell_h = (layout::HEADER + layout.height).max(layout::HEADER + HISTORY_MENU_TOTAL_H + 14.0);
        let phys_w = ((shell_w + 2.0 * pad) * scale).ceil() as i32;
        let phys_h = ((shell_h + 2.0 * pad) * scale).ceil() as i32;
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: phys_w,
                biHeight: -phys_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dump_dir = std::env::var("STATBAR_DROPDOWN_DUMP_DIR").ok();
        for (mode, name) in [(1, "light"), (2, "dark")] {
            prefs.theme_mode = mode;
            let light = mode == 1;
            let pal = palette_with_scheme(mode, 0);
            let mut bits = std::ptr::null_mut();
            let hbm = unsafe { CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }.unwrap();
            let old = unsafe { SelectObject(dc, HGDIOBJ(hbm.0)) };
            let mut hits = Vec::new();
            let mut menu_hits = Vec::new();
            let mut charts = Vec::new();
            let mut menu_rect = D2D_RECT_F::default();
            let viewport = D2D_RECT_F {
                left: pad,
                top: pad + layout::HEADER,
                right: pad + shell_w,
                bottom: pad + shell_h,
            };
            gfx.paint_dc_buffered(dc, phys_w, phys_h, dpi, |g, _, _| {
                unsafe { g.dc_target.Clear(Some(&hex_color(if light { "#E0E4EC" } else { "#111318" }))); }
                draw_popup_shell(
                    g, &prefs, "system:CPU", None, HeaderExtras::default(), &pal, light, pad, pad, shell_w, shell_h,
                    false, &mut hits,
                );
                let mut input = ChartInput { motion: None, pointer: None, focused: None, charts: &mut charts };
                unsafe { g.dc_target.PushAxisAlignedClip(&viewport, D2D1_ANTIALIAS_MODE_ALIASED); }
                draw_popup_contents(
                    g, "system:CPU", &monitor, &weather, &power, &ai, &prefs, &pal, light,
                    pad + CARD_PAD, viewport.top, cw, &layout, 0.0, Some(MenuKind::History), &mut hits, &mut input, 0,
                );
                unsafe { g.dc_target.PopAxisAlignedClip(); }
                let trigger = hits
                    .iter()
                    .find(|hit| hit.action == PopupAction::ToggleMenu(MenuKind::History))
                    .map(|hit| hit.rect)
                    .expect("system:CPU trend card must render history trigger pill");
                menu_rect = draw_history_dropdown(
                    g, &prefs, "system:CPU", Some(42 * 60 * 1000), &pal, light,
                    D2D_RECT_F { left: pad, top: pad, right: pad + shell_w, bottom: pad + shell_h },
                    trigger, Some(3), None, None, &mut menu_hits,
                );
            }).unwrap();

            assert_eq!(menu_hits.len(), HISTORY_PERIODS.len());
            assert!(menu_rect.left >= pad && menu_rect.right <= pad + shell_w);
            assert!(menu_rect.top >= pad + layout::HEADER - 12.0 && menu_rect.bottom <= pad + shell_h);
            for pair in menu_hits.windows(2) {
                assert!(pair[0].rect.bottom <= pair[1].rect.top);
            }

            if let Some(ref dir) = dump_dir {
                let _ = std::fs::create_dir_all(dir);
                let slice = unsafe { std::slice::from_raw_parts(bits as *const u8, (phys_w * phys_h * 4) as usize) };
                let mut bmp = Vec::with_capacity(54 + slice.len());
                bmp.extend_from_slice(b"BM");
                bmp.extend_from_slice(&((54 + slice.len()) as u32).to_le_bytes());
                bmp.extend_from_slice(&0u32.to_le_bytes());
                bmp.extend_from_slice(&54u32.to_le_bytes());
                bmp.extend_from_slice(&40u32.to_le_bytes());
                bmp.extend_from_slice(&phys_w.to_le_bytes());
                bmp.extend_from_slice(&(-phys_h).to_le_bytes());
                bmp.extend_from_slice(&1u16.to_le_bytes());
                bmp.extend_from_slice(&32u16.to_le_bytes());
                bmp.extend_from_slice(&0u32.to_le_bytes());
                bmp.extend_from_slice(&(slice.len() as u32).to_le_bytes());
                bmp.extend_from_slice(&[0u8; 16]);
                bmp.extend_from_slice(slice);
                std::fs::write(format!("{dir}/dropdown_{name}.bmp"), bmp).unwrap();
            }
            unsafe {
                SelectObject(dc, old);
                let _ = DeleteObject(HGDIOBJ(hbm.0));
            }
        }

        // Long-window fixtures include a sleep gap and short CPU and network spikes.
        if let Some(ref dir) = dump_dir {
            let mut long_mon = MonitorModule::new();
            let base = now_ms - 3600 * 1000;
            for sample in 0..=360 {
                // Simulate a sleep gap in the middle of an hour of 10-second samples.
                if (140..=215).contains(&sample) {
                    continue;
                }
                let ts = base + sample * 10_000;
                let wave = ((sample as f64) * 0.12).sin().abs();
                let spike = if sample == 70 || sample == 290 { 82.0 } else { 0.0 };
                let user = (8.0 + wave * 14.0 + spike * 0.8).min(80.0);
                let kernel = (3.0 + wave * 4.0 + spike * 0.2).min(18.0);
                let down = if sample == 95 {
                    82.0 * 1024.0 * 1024.0
                } else {
                    (400.0 + wave * 1800.0) * 1024.0
                };
                let up = if sample == 260 {
                    16.0 * 1024.0 * 1024.0
                } else {
                    (80.0 + wave * 320.0) * 1024.0
                };
                let snap = Snapshot {
                    at: now,
                    cpu: Some(user + kernel),
                    user,
                    kernel,
                    memory: (10.5 + wave * 1.4) * 1024.0 * 1024.0 * 1024.0,
                    total_memory: 16.0 * 1024.0 * 1024.0 * 1024.0,
                    committed: None,
                    commit_limit: None,
                    cache: None,
                    nonpaged: None,
                    frequency_mhz: Some(2650.0),
                    cpu_temp_c: Some(56.0),
                    cpu_power_w: Some(19.2),
                    gpu: None,
                    gpu_temp_c: None,
                    gpu_power_w: None,
                    video_memory: None,
                    video_memory_total: None,
                    shared_video: None,
                    disk_read_bps: None,
                    disk_write_bps: None,
                    disk_sample_at: None,
                    net_down_bps: down,
                    net_up_bps: up,
                    threads: BTreeMap::new(),
                    engines: BTreeMap::new(),
                    gpus: Vec::new(),
                    volumes: Vec::new(),
                    volumes_at: None,
                    disks: Vec::new(),
                    interfaces: Vec::new(),
                };
                long_mon.push_test_snapshot(snap, ts);
            }
            prefs.history_seconds.insert("system:CPU".into(), 3600);
            prefs.history_seconds.insert("system:NET".into(), 3600);
            for (key, tag) in [("system:CPU", "cpu_1h"), ("system:NET", "net_1h")] {
                prefs.theme_mode = 1;
                let pal = palette_with_scheme(1, 0);
                let ly = body_layout(key, &long_mon, &weather, &power, &ai, &prefs, 0);
                let sh = layout::HEADER + ly.height;
                let ph = ((sh + 2.0 * pad) * scale).ceil() as i32;
                let bmi2 = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: phys_w,
                        biHeight: -ph,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                let hbm = unsafe { CreateDIBSection(dc, &bmi2, DIB_RGB_COLORS, &mut bits, None, 0) }.unwrap();
                let old = unsafe { SelectObject(dc, HGDIOBJ(hbm.0)) };
                let mut hits = Vec::new();
                let mut charts = Vec::new();
                let vp = D2D_RECT_F { left: pad, top: pad + layout::HEADER, right: pad + shell_w, bottom: pad + sh };
                gfx.paint_dc_buffered(dc, phys_w, ph, dpi, |g, _, _| {
                    unsafe { g.dc_target.Clear(Some(&hex_color("#E0E4EC"))); }
                    draw_popup_shell(g, &prefs, key, None, HeaderExtras::default(), &pal, true, pad, pad, shell_w, sh, false, &mut hits);
                    let mut input = ChartInput { motion: None, pointer: None, focused: None, charts: &mut charts };
                    unsafe { g.dc_target.PushAxisAlignedClip(&vp, D2D1_ANTIALIAS_MODE_ALIASED); }
                    draw_popup_contents(g, key, &long_mon, &weather, &power, &ai, &prefs, &pal, true,
                        pad + CARD_PAD, vp.top, cw, &ly, 0.0, None, &mut hits, &mut input, 0);
                    unsafe { g.dc_target.PopAxisAlignedClip(); }
                }).unwrap();
                let slice = unsafe { std::slice::from_raw_parts(bits as *const u8, (phys_w * ph * 4) as usize) };
                let mut bmp = Vec::with_capacity(54 + slice.len());
                bmp.extend_from_slice(b"BM");
                bmp.extend_from_slice(&((54 + slice.len()) as u32).to_le_bytes());
                bmp.extend_from_slice(&0u32.to_le_bytes());
                bmp.extend_from_slice(&54u32.to_le_bytes());
                bmp.extend_from_slice(&40u32.to_le_bytes());
                bmp.extend_from_slice(&phys_w.to_le_bytes());
                bmp.extend_from_slice(&(-ph).to_le_bytes());
                bmp.extend_from_slice(&1u16.to_le_bytes());
                bmp.extend_from_slice(&32u16.to_le_bytes());
                bmp.extend_from_slice(&0u32.to_le_bytes());
                bmp.extend_from_slice(&(slice.len() as u32).to_le_bytes());
                bmp.extend_from_slice(&[0u8; 16]);
                bmp.extend_from_slice(slice);
                std::fs::write(format!("{dir}/opt_{tag}.bmp"), bmp).unwrap();
                unsafe {
                    SelectObject(dc, old);
                    let _ = DeleteObject(HGDIOBJ(hbm.0));
                }
            }
        }
        unsafe { let _ = DeleteDC(dc); }
    }

    #[test]
    fn cpu_popup_keeps_user_and_system_in_one_chart() {
        use std::collections::VecDeque;
        use std::time::{Duration, Instant};
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject,
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HGDIOBJ,
        };
        let now = Instant::now();
        let mut monitor = MonitorModule::new();
        let mut history = VecDeque::new();
        for i in 0..16 {
            let user = 15.0 + (i % 4) as f64 * 12.0;
            let kernel = 6.0 + (i % 3) as f64 * 5.0;
            history.push_back(Snapshot {
                at: now - Duration::from_secs((15 - i) as u64 * 2),
                cpu: Some(user + kernel),
                user,
                kernel,
                memory: 8.0 * 1024.0 * 1024.0 * 1024.0,
                total_memory: 16.0 * 1024.0 * 1024.0 * 1024.0,
                committed: None,
                commit_limit: None,
                cache: None,
                nonpaged: None,
                frequency_mhz: Some(2400.0),
                cpu_temp_c: None,
                cpu_power_w: None,
                gpu: None,
                gpu_temp_c: None,
                gpu_power_w: None,
                video_memory: None,
                video_memory_total: None,
                shared_video: None,
                disk_read_bps: None,
                disk_write_bps: None,
                net_down_bps: 0.0,
                net_up_bps: 0.0,
                threads: BTreeMap::new(),
                engines: BTreeMap::new(),
                gpus: Vec::new(),
                disks: Vec::new(),
                disk_sample_at: None,
                volumes_at: None,
                volumes: Vec::new(),
                interfaces: Vec::new(),
            });
        }
        let now_ms = crate::monitor::history::now_unix_ms();
        let len = history.len();
        for (i, snap) in history.into_iter().enumerate() {
            monitor.push_test_snapshot(snap, now_ms - ((len - 1 - i) as i64) * 2000);
        }

        let mut prefs = Prefs::default();
        prefs.theme_mode = 1;
        let weather = WeatherModule::new(&prefs);
        let power = PowerModule::new();
        let ai = AiModule::new();
        let gfx = Graphics::new().unwrap();
        let (width, height) = (362, 560);
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = unsafe { CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }.unwrap();
        let old = unsafe { SelectObject(dc, HGDIOBJ(bitmap.0)) };

        let light_h = body_layout("system:CPU", &monitor, &weather, &power, &ai, &prefs, 0);
        let mut light_charts = Vec::new();
        let mut hits = Vec::new();
        let pal_light = palette_with_scheme(1, 0);
        gfx.paint_dc_buffered(dc, width, height, 96.0, |g, _, _| {
            unsafe { g.dc_target.Clear(Some(&hex_color(pal_light.canvas))); }
            let mut input = ChartInput { motion: None, pointer: None, focused: None, charts: &mut light_charts };
            draw_popup_contents(g, "system:CPU", &monitor, &weather, &power, &ai, &prefs, &pal_light,
                true, 12.0, 0.0, 338.0, &light_h, 0.0, None, &mut hits, &mut input, 0);
        }).unwrap();
        assert_eq!(light_charts.len(), 1);

        unsafe {
            SelectObject(dc, old);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            let _ = DeleteDC(dc);
        }
    }

    #[test]
    #[ignore]
    fn dump_popup_visual_previews() {
        use std::collections::VecDeque;
        use std::time::{Duration, Instant};
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject,
            BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HGDIOBJ,
        };
        use crate::ai::model::{Quota, Service};
        use crate::monitor::apps::AppEntry;
        use crate::monitor::stats::{GpuAdapterSnap, InterfaceStat, Snapshot, VolumeInfo};
        use crate::power::{Peripheral, PowerInfo, PowerWattSample};
        use crate::weather::{Conditions, Daily, Forecast, Hourly};

        let out_dir = std::env::var("STATBAR_POPUP_DUMP_DIR").unwrap();
        std::fs::create_dir_all(&out_dir).unwrap();

        let now = Instant::now();
        let mut monitor = MonitorModule::new();
        let mut history = VecDeque::new();
        for i in 0..45 {
            let t = i as f64;
            let user = (18.0 + 14.0 * (t * 0.35).sin().abs() + (i % 5) as f64 * 3.0).min(82.0);
            let kernel = (4.0 + 12.0 * (t * 0.55).cos().abs()).min(35.0);
            let mut threads = BTreeMap::new();
            for c in 0..12 {
                threads.insert(c, ((c as f64 * 9.0 + t * 5.0) % 88.0).max(4.0));
            }
            let mut engines = BTreeMap::new();
            engines.insert("3D".into(), 1.4);
            engines.insert("VideoDecode".into(), 5.1);
            engines.insert("Copy".into(), 0.0);
            engines.insert("Compute_0".into(), 0.0);
            engines.insert("GSC".into(), 0.0);
            history.push_back(Snapshot {
                at: now - Duration::from_secs((44 - i) as u64 * 2),
                cpu: Some(user + kernel),
                user,
                kernel,
                memory: (11.57 + 0.12 * (t * 0.2).sin()) * 1024.0 * 1024.0 * 1024.0,
                total_memory: 15.43 * 1024.0 * 1024.0 * 1024.0,
                committed: Some(19.76 * 1024.0 * 1024.0 * 1024.0),
                commit_limit: Some(32.43 * 1024.0 * 1024.0 * 1024.0),
                cache: Some(3.40 * 1024.0 * 1024.0 * 1024.0),
                nonpaged: Some(0.69 * 1024.0 * 1024.0 * 1024.0),
                frequency_mhz: Some(3480.0),
                cpu_temp_c: Some(64.0),
                cpu_power_w: Some(24.6),
                gpu: Some(4.0 + 2.0 * (t * 0.3).sin().abs()),
                gpu_temp_c: Some(43.0),
                gpu_power_w: Some(12.6),
                video_memory: Some(2.3 * 1024.0 * 1024.0 * 1024.0),
                video_memory_total: Some(8.0 * 1024.0 * 1024.0 * 1024.0),
                shared_video: Some(208.0 * 1024.0 * 1024.0),
                disk_read_bps: Some(18.4 * 1024.0 * 1024.0 * ((t * 0.4).sin().abs() + 0.1)),
                disk_write_bps: Some(6.2 * 1024.0 * 1024.0 * ((t * 0.3).cos().abs() + 0.05)),
                net_down_bps: 4.8 * 1024.0 * 1024.0 * ((t * 0.45).sin().abs() + 0.1),
                net_up_bps: 640.0 * 1024.0 * ((t * 0.5).cos().abs() + 0.08),
                threads,
                engines,
                gpus: Vec::new(),
                disk_sample_at: Some(now - Duration::from_secs((44 - i) as u64 * 2)),
                disks: vec![crate::monitor::disks::PhysicalDiskInfo {
                    id: "demo-0".into(), sample_at: Some(now - Duration::from_secs((44 - i) as u64 * 2)),
                    number: 0, model: Some("NVMe SSD 1TB".into()), kind: crate::monitor::disks::DiskKind::Nvme,
                    read_bps: Some(18.4 * 1024.0 * 1024.0 * ((t * 0.4).sin().abs() + 0.1)),
                    write_bps: Some(6.2 * 1024.0 * 1024.0 * ((t * 0.3).cos().abs() + 0.05)),
                    active_percent: Some(24.3), iops: Some(186.5), response_ms: Some(1.8),
                }],
                volumes_at: Some(now),
                volumes: vec![
                    VolumeInfo { name: "C:".into(), volume_id: "vol-c".into(), sampled_at: now, label: Some("Windows".into()), file_system: Some("NTFS".into()), is_system: true, disk_numbers: vec![0], used: 185 * 1024 * 1024 * 1024, total: 256 * 1024 * 1024 * 1024 },
                    VolumeInfo { name: "D:".into(), volume_id: "vol-d".into(), sampled_at: now, label: Some("数据".into()), file_system: Some("NTFS".into()), is_system: false, disk_numbers: vec![0], used: 420 * 1024 * 1024 * 1024, total: 1000 * 1024 * 1024 * 1024 },
                ],
                interfaces: vec![
                    InterfaceStat {
                        luid: 12,
                        name: "WLAN".into(),
                        is_hardware: true,
                        up_bps: 312.0 * 1024.0,
                        down_bps: 2.6 * 1024.0 * 1024.0,
                        sent: 1_240_000_000,
                        received: 9_850_000_000,
                        ipv4: Some("192.168.1.105".into()),
                    },
                    InterfaceStat {
                        luid: 26,
                        name: "FlClash".into(),
                        is_hardware: false,
                        up_bps: 305.0 * 1024.0,
                        down_bps: 2.5 * 1024.0 * 1024.0,
                        sent: 980_000_000,
                        received: 7_420_000_000,
                        ipv4: Some("198.18.0.1".into()),
                    },
                    InterfaceStat {
                        luid: 35,
                        name: "vEthernet (WSL)".into(),
                        is_hardware: false,
                        up_bps: 0.0,
                        down_bps: 0.0,
                        sent: 0,
                        received: 0,
                        ipv4: Some("172.20.0.1".into()),
                    },
                ],
            });
            monitor.network.set_preview_data(
                crate::monitor::network::PublicIps {
                    direct: Some(crate::monitor::network::IpEndpoint {
                        ip: std::net::Ipv4Addr::new(203, 0, 113, 10).into(),
                        country_code: Some("CN".into()),
                        location: Some("福建 厦门 · 联通".into()),
                    }),
                    v4: Some(crate::monitor::network::IpEndpoint {
                        ip: std::net::Ipv4Addr::new(198, 51, 100, 42).into(),
                        country_code: Some("US".into()),
                        location: Some("Los Angeles · ExampleNet".into()),
                    }),
                    v6: Some(crate::monitor::network::IpEndpoint {
                        ip: "2001:db8:abc1:23de:45fa:678b:cdef:1234".parse().unwrap(),
                        country_code: Some("US".into()),
                        location: Some("Los Angeles · ExampleNet".into()),
                    }),
                },
            );
        }
        monitor.network.set_preview_adapters(vec![crate::monitor::network::Adapter {
            luid: 12, name: "WLAN".into(), kind: "Wi-Fi", status: "已连接", hardware: true, up: true,
            rx_link_bps: 1_441_200_000, tx_link_bps: 1_441_200_000,
            addresses: vec!["192.168.1.105:0".parse().unwrap()],
            gateways: vec!["192.168.1.1:0".parse().unwrap()],
            dns: vec!["192.168.1.1:0".parse().unwrap()],
            wifi: Some(crate::monitor::network::Wifi {
                ssid: "Home".into(), signal: "86%".into(), band: Some("5 GHz"), channel: Some(48),
            }),
        }]);
        let now_ms = crate::monitor::history::now_unix_ms();
        let len = history.len();
        for (i, mut snap) in history.into_iter().enumerate() {
            let integrated = 8.0 + 12.0 * (i as f64 * 0.4).sin().abs();
            snap.gpus = vec![
                GpuAdapterSnap {
                    luid: "discrete".into(), name: "NVIDIA GeForce RTX 5060 Laptop GPU".into(),
                    vendor_id: 0x10de, load: snap.gpu, temp_c: snap.gpu_temp_c, power_w: snap.gpu_power_w,
                    video_memory: snap.video_memory, video_memory_total: snap.video_memory_total,
                    shared_video: snap.shared_video, engines: snap.engines.clone(),
                },
                GpuAdapterSnap {
                    luid: "integrated".into(), name: "Intel(R) Graphics".into(),
                    vendor_id: 0x8086, load: Some(integrated), temp_c: None, power_w: None,
                    video_memory: None, video_memory_total: None, shared_video: Some(476.0 * 1024.0 * 1024.0),
                    engines: BTreeMap::from([("3D".into(), integrated), ("Copy".into(), 1.3)]),
                },
            ];
            monitor.push_test_snapshot(snap, now_ms - ((len - 1 - i) as i64) * 2000);
        }
        monitor.ranked_apps = vec![
            AppEntry { pid: 1, created: 100, name: "chrome".into(), cpu_pct: Some(12.4), memory_bytes: 1_850_000_000, read_bps: Some(5_200_000.0), write_bps: Some(1_100_000.0), icon_bgra: None },
            AppEntry { pid: 2, created: 100, name: "Code".into(), cpu_pct: Some(6.8), memory_bytes: 1_240_000_000, read_bps: Some(2_400_000.0), write_bps: Some(420_000.0), icon_bgra: None },
            AppEntry { pid: 3, created: 100, name: "rust-analyzer".into(), cpu_pct: Some(4.2), memory_bytes: 890_000_000, read_bps: Some(800_000.0), write_bps: None, icon_bgra: None },
        ];

        let mut prefs = Prefs::default();
        prefs.city = "厦门市".into();
        prefs.service_interval_secs = 30;
        use crate::monitor::network::ServiceStatus::{Pending, Response};
        for (id, status) in [
            ("google", Response { ms: 176, code: 200 }),
            ("github", Response { ms: 248, code: 200 }),
            ("chatgpt", Response { ms: 470, code: 302 }),
            ("bilibili", Pending),
            ("baidu", Response { ms: 38, code: 200 }),
        ] {
            prefs.toggle_service(id);
            monitor.network.set_service_preview(id, status);
        }
        let mut weather = WeatherModule::new(&prefs);
        weather.data = Some(Forecast {
            updated: chrono::Local::now().timestamp(),
            lat: 24.48,
            lon: 118.08,
            current: Conditions {
                time: "2026-12-21T10:00".into(),
                temperature_2m: 22.4,
                apparent_temperature: 21.8,
                relative_humidity_2m: 64,
                wind_speed_10m: 3.6,
                weather_code: 2,
                is_day: 1,
            },
            hourly: Hourly {
                time: (0..10).map(|h| format!("2026-12-21T{:02}:00", (10 + h) % 24)).collect(),
                temperature_2m: vec![22.0, 23.0, 23.5, 24.0, 23.2, 22.1, 20.8, 19.5, 18.8, 18.2],
                weather_code: vec![2, 1, 0, 1, 2, 3, 61, 2, 1, 0],
                is_day: vec![1, 1, 1, 1, 1, 1, 1, 0, 0, 0],
                precipitation_probability: vec![Some(10), Some(15), Some(5), Some(10), Some(25), Some(40), Some(65), Some(20), Some(10), Some(5)],
                uv_index: vec![Some(5.2); 10],
                dew_point_2m: vec![Some(15.3); 10],
            },
            daily: Daily {
                time: vec!["2026-12-21".into(), "2026-12-22".into(), "2026-12-23".into(), "2026-12-24".into(), "2026-12-25".into()],
                weather_code: vec![2, 0, 61, 3, 1],
                temperature_2m_max: vec![24.0, 25.0, 21.0, 22.0, 23.0],
                temperature_2m_min: vec![16.0, 15.0, 14.0, 15.0, 16.0],
                precipitation_probability_max: vec![Some(25), Some(5), Some(80), Some(30), Some(10)],
            },
        });

        let mut power = PowerModule::new();
        power.sampled_at = Some(chrono::Local::now());
        power.data = Some(PowerInfo {
            valid: true,
            scan_failed: false,
            ac_line: 1,
            reported_state: BatteryState::Idle,
            battery_percent: 80,
            remaining_seconds: u32::MAX,
            design_mwh: Some(80000),
            full_mwh: Some(74200),
            remaining_mwh: Some(59360),
            rate_mw: Some(0),
            cycle_count: Some(23),
            voltage_mv: Some(16098),
            temperature_c: Some(32.0),
            devices: vec![
                Peripheral {
                    id: "vxe-3554-f58a".into(),
                    name: "VXE 鼠标".into(),
                    receiver: Some("2.4G".into()),
                    level: Some(85),
                    connected: Some(true),
                    charging: false,
                    unavailable: false,
                    offline: false,
                    cached: false,
                },
                Peripheral {
                    id: "node75hp-19f5-2620".into(),
                    name: "Node 75 HP".into(),
                    receiver: Some("USB".into()),
                    level: Some(62),
                    connected: Some(true),
                    charging: true,
                    unavailable: false,
                    offline: false,
                    cached: false,
                },
            ],
            ..Default::default()
        });
        for i in 0..36 {
            let pct = (72 + ((i as f32 * 0.22).sin() * 4.0 + i as f32 * 0.25) as i32).clamp(10, 100) as u8;
            power.level_history.push_back((
                chrono::Local::now() - chrono::Duration::minutes((36 - i) as i64),
                pct,
                if i < 18 { BatteryState::Discharging } else { BatteryState::Charging },
            ));
        }
        for i in 0..24 {
            power.watt_history.push_back(PowerWattSample {
                time: chrono::Local::now(),
                total_w: 22.0 + (i as f64 * 0.4).sin().abs() * 18.0,
                cpu_w: Some(18.0),
                gpu_w: Some(11.4),
                battery_w: None,
                charging: false,
                on_ac: true,
            });
        }

        let mut ai = AiModule::new();
        use crate::ai::magpie::{GatewayUsage, UsagePoint};
        ai.connected = true;
        ai.services.push(Service {
            provider: "Codex".into(),
            name: "Codex".into(),
            usage_provider: "codex".into(),
            user: Some("demo@example.com".into()),
            plan: Some("Plus".into()),
            until: crate::ai::model::now_unix() + 86400 * 18,
            reset_count: Some(1),
            limits: vec![Quota {
                window_minutes: 10080,
                used_percent: Some(36.0),
                resets_at: crate::ai::model::now_unix() + 86_390,
                ..Default::default()
            }],
            ..Default::default()
        });
        ai.services.push(Service {
            provider: "Antigravity".into(),
            name: "Antigravity".into(),
            usage_provider: "agy-cli".into(),
            limits: vec![Quota {
                label: Some("Gemini Pro".into()),
                used_percent: Some(54.0),
                resets_at: crate::ai::model::now_unix() + 10800,
                ..Default::default()
            }],
            ..Default::default()
        });
        let local_now = chrono::Local::now();
        ai.today = Some(GatewayUsage {
            requested_day: Some(local_now.date_naive()),
            period: Some("today".into()),
            bucket: Some("hour".into()),
            input: Some(420_000),
            output: Some(8_500),
            cache_read: Some(185_000),
            cache_write: Some(12_400),
            cost: Some(1.02),
            calls: Some(17),
            decode_ms: Some(12_000.0),
            decode_out: Some(1_020),
            decode_n: Some(10),
            series: (0..8)
                .map(|h| UsagePoint {
                    time: Some((local_now - chrono::Duration::hours(7 - h)).to_rfc3339()),
                    input: Some([28_000, 62_000, 14_000, 95_000, 48_000, 74_000, 39_000, 60_000][h as usize]),
                    output: Some([600, 1_200, 300, 1_900, 900, 1_500, 800, 1_300][h as usize]),
                    calls: Some([1, 3, 1, 4, 2, 3, 1, 2][h as usize]),
                    cost: Some([0.07, 0.16, 0.04, 0.24, 0.12, 0.18, 0.09, 0.12][h as usize]),
                    decode_ms: Some(1500.0),
                    decode_out: Some(128),
                    decode_n: Some(1),
                    ..Default::default()
                })
                .collect(),
            models: vec![
                UsagePoint {
                    provider: Some("codex".into()),
                    model: Some("gpt-5.3-codex".into()),
                    input: Some(320_000),
                    output: Some(6_200),
                    ..Default::default()
                },
                UsagePoint {
                    provider: Some("agy-cli".into()),
                    model: Some("gemini-pro".into()),
                    input: Some(100_000),
                    output: Some(2_300),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        for i in 0..2 {
            ai.active_subscription = Some(crate::ai::Subscription::Account(ai.services[i].selection_id()));
            let mut report = ai.today.clone().unwrap();
            let model = report.models.remove(i);
            report.input = model.input;
            report.output = model.output;
            report.calls = Some([12, 5][i]);
            report.cost = Some([0.76, 0.26][i]);
            report.cache_read = Some([135_000, 50_000][i]);
            report.cache_write = Some([9_800, 2_600][i]);
            report.decode_out = Some([810, 210][i]);
            report.decode_ms = Some([9_000.0, 3_000.0][i]);
            for (h, pt) in report.series.iter_mut().enumerate() {
                let input = [8_000, 14_000, 0, 30_000, 0, 22_000, 0, 26_000][h];
                let output = [200, 300, 0, 800, 0, 400, 0, 600][h];
                pt.input = if i == 0 { pt.input.map(|n| n - input) } else { Some(input) };
                pt.output = if i == 0 { pt.output.map(|n| n - output) } else { Some(output) };
            }
            report.models = vec![model];
            ai.set_preview_report("ai:@overview", report);
        }
        ai.active_subscription = None;
        // A long plan and a quiet day used to consume two headers before the quota.
        let mut quiet = AiModule::new();
        let mut business = ai.services[0].clone();
        business.plan = Some("self_serve_business_prolite".into());
        business.until = local_now.timestamp() + 14 * 86400;
        business.reset_count = None;
        business.limits[0].used_percent = Some(46.0);
        business.limits[0].resets_at = local_now.timestamp() + 6 * 86400 + 10 * 3600 + 60;
        let quota = |name: &str, used: f64, days: i64| Quota {
            label: Some(name.into()),
            used_percent: Some(used),
            resets_at: local_now.timestamp() + days * 86400 + 9 * 3600,
            ..Default::default()
        };
        quiet.services = vec![
            business,
            Service {
                name: "Cursor".into(), plan: Some("Pro+".into()), user: Some("demo@example.com".into()),
                limits: vec![quota("Cursor Models", 12.0, 17), quota("Other Models", 28.6, 17),
                    quota("Grok Bot", 92.5, 9), quota("Total", 36.9, 17)],
                ..Default::default()
            },
            Service {
                name: "OpenRouter".into(), balance: Some("$9.84".into()),
                limits: vec![quota("Free models", 9.4, 0)], ..Default::default()
            },
        ];
        quiet.set_preview_report("ai:@overview", GatewayUsage {
            requested_day: Some(local_now.date_naive()), period: Some("today".into()),
            calls: Some(0), input: Some(0), output: Some(0), ..Default::default()
        });
        ai.week = Some(GatewayUsage {
            period: Some("7d".into()),
            bucket: Some("day".into()),
            input: Some(2_728_500),
            output: Some(110_000),
            cache_read: Some(920_000),
            cache_write: Some(84_000),
            cost: Some(6.43),
            calls: Some(420),
            series: [220_000, 380_000, 510_000, 310_000, 620_000, 370_000, 428_500]
                .map(|n| UsagePoint {
                    input: Some(n),
                    output: Some(0),
                    ..Default::default()
                })
                .to_vec(),
            models: vec![UsagePoint {
                provider: Some("openai".into()),
                model: Some("Example".into()),
                input: Some(2_728_500),
                output: Some(110_000),
                ..Default::default()
            }],
            ..Default::default()
        });
        quiet.set_preview_report("ai:OPENROUTER:0:1", GatewayUsage {
            requested_day: Some(local_now.date_naive()), calls: Some(0), ..Default::default()
        });
        let mut multi = ai.week.clone().unwrap();
        multi.requested_day = Some(local_now.date_naive());
        multi.period = Some("today".into());
        multi.bucket = Some("hour".into());
        multi.models = [("gpt-5.3-codex", 1_138_500), ("claude-opus-4-6", 960_000),
            ("gemini-3.1-pro-preview", 740_000)].map(|(name, amount)| UsagePoint {
                model: Some(name.into()), input: Some(amount), output: Some(0), ..Default::default()
            }).to_vec();
        for (i, point) in multi.series.iter_mut().enumerate() {
            point.time = Some((local_now - chrono::Duration::hours(6 - i as i64)).to_rfc3339());
        }
        quiet.set_preview_report("ai:CURSOR:0:2", multi);

        let mut gfx = Graphics::new().unwrap();
        if let Ok(size) = std::env::var("STATBAR_PREVIEW_FONT") {
            prefs.ui_font_size = size.parse::<i32>().unwrap().clamp(10, 14);
            gfx.ui_font_scale = prefs.ui_font_scale();
        }
        if let Ok(id) = std::env::var("STATBAR_PREVIEW_SCHEME") {
            prefs.color_scheme = id.parse().unwrap();
        }
        let dpi = std::env::var("STATBAR_PREVIEW_DPI")
            .map_or(144.0, |v| v.parse::<f32>().unwrap().clamp(96.0, 288.0));
        let shell_w = std::env::var("STATBAR_PREVIEW_WIDTH")
            .map_or(POPUP_WIDTH_DIP, |v| v.parse::<f32>().unwrap().clamp(244.0, POPUP_WIDTH_DIP));
        let scale = dpi / 96.0;
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        let pages = [
            ("cpu", "system:CPU"),
            ("mem", "system:MEM"),
            ("gpu", "system:GPU"),
            ("gpu_menu", "system:GPU"),
            ("gpu_integrated", "system:GPU"),
            ("disk", "system:DISK"),
            ("net", "system:NET"),
            ("weather", "weather"),
            ("power_pc", "power:pc"),
            ("devices", "power:@all"),
            ("peripheral", "power:vxe-3554-f58a"),
            ("ai", "ai:@overview"),
            ("ai_providers", "ai:@overview"),
            ("ai_periods", "ai:@overview"),
            ("ai_metrics", "ai:@overview"),
            ("ai_alternate", "ai:@overview"),
            ("ai_total", "ai:@overview"),
            ("ai_empty", "ai:CODEX:10080:1"),
            ("ai_empty_periods", "ai:CODEX:10080:1"),
            ("ai_multi", "ai:CURSOR:0:2"),
            ("ai_balance", "ai:OPENROUTER:0:1"),
        ];
        for (mode, mode_name) in [(1, "light"), (2, "dark")] {
            prefs.theme_mode = mode;
            let pal = palette_with_scheme(mode, prefs.color_scheme);
            let light = is_light(mode);
            for (tag, key) in pages {
                if key == "system:GPU" {
                    let id = if tag == "gpu_integrated" { "integrated" } else { "discrete" };
                    assert!(monitor.select_gpu_by_luid(id));
                }
                let open = match tag {
                    "gpu_menu" => Some(MenuKind::Gpu),
                    "ai_providers" => Some(MenuKind::AiProvider),
                    "ai_periods" | "ai_empty_periods" => Some(MenuKind::AiPeriod),
                    "ai_metrics" => Some(MenuKind::AiMetric),
                    _ => None,
                };
                ai.active_subscription = match tag {
                    "ai_alternate" => Some(crate::ai::Subscription::Account(ai.services[1].selection_id())),
                    "ai_total" => Some(crate::ai::Subscription::All),
                    _ => None,
                };
                let ai = if tag.starts_with("ai_empty") || matches!(tag, "ai_multi" | "ai_balance") { &quiet } else { &ai };
                let (footer, page) = footer_layout(key, &power, &prefs, 0);
                let cw = shell_w - CARD_PAD * 2.0;
                let body_h = body_layout(key, &monitor, &weather, &power, ai, &prefs, page);
                let shell_h = layout::HEADER + body_h.height + footer;
                let pad = SHADOW_PAD;
                let phys_w = ((shell_w + 2.0 * pad) * scale).ceil() as i32;
                let phys_h = ((shell_h + 2.0 * pad) * scale).ceil() as i32;
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: phys_w,
                        biHeight: -phys_h,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                let hbm = unsafe { CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }.unwrap();
                let old = unsafe { SelectObject(dc, HGDIOBJ(hbm.0)) };
                let mut hits = Vec::new();
                let mut charts = Vec::new();
                let mut input = ChartInput { motion: None, pointer: None, focused: None, charts: &mut charts };
                let bottom = pad + shell_h;
                let viewport = D2D_RECT_F { left: pad, top: pad + layout::HEADER, right: pad + shell_w, bottom: bottom - footer };
                let extras = header_extras(key, &monitor, &weather, &power, ai, &prefs);
                gfx.paint_dc_buffered(dc, phys_w, phys_h, dpi, |g, _, _| {
                    unsafe { g.dc_target.Clear(Some(&hex_color(if light { "#E0E4EC" } else { "#111318" }))); }
                    draw_popup_shell(g, &prefs, key, open, extras, &pal, light, pad, pad, shell_w, shell_h, tag == "cpu", &mut hits);
                    unsafe { g.dc_target.PushAxisAlignedClip(&viewport, D2D1_ANTIALIAS_MODE_ALIASED); }
                    draw_popup_contents(g, key, &monitor, &weather, &power, ai, &prefs, &pal, light,
                        pad + CARD_PAD, viewport.top, cw, &body_h, 0.0, open, &mut hits, &mut input, page);
                    unsafe { g.dc_target.PopAxisAlignedClip(); }
                    draw_popup_footer(g, key, &weather, &power, ai, &prefs, &pal, pad + CARD_PAD, viewport.bottom, cw, bottom, page, &mut hits);
                    if let Some(kind) = open {
                        let trigger = hits.iter().find(|h| h.action == PopupAction::ToggleMenu(kind)).unwrap().rect;
                        let shell = D2D_RECT_F { left: pad, top: pad, right: pad + shell_w, bottom };
                        let items = kind.options(&monitor, ai, key);
                        let mut options = Vec::new();
                        let menu = DetailPopup::new("preview").draw_selector(
                            g, &prefs, &items, &pal, light, shell, trigger, &mut options,
                        );
                        assert_eq!(options.len(), match kind { MenuKind::Gpu => 2, MenuKind::AiProvider => 3, _ => 4 });
                        assert!(menu.top > trigger.bottom || menu.bottom < trigger.top);
                        if tag == "ai_empty_periods" {
                            assert!(menu.top >= pad + layout::HEADER_BAR);
                            assert!(options.iter().all(|o| o.rect.bottom > o.rect.top));
                        }
                        assert_eq!(layout::intersects(menu, shell), Some(menu));
                        assert!(options.iter().all(|o| layout::intersects(o.rect, menu) == Some(o.rect)));
                    }
                }).unwrap();
                assert!(hits.iter().all(|h| h.rect.bottom <= bottom && h.rect.right <= pad + shell_w
                    && h.rect.left >= pad && h.rect.top >= pad && h.rect.top < h.rect.bottom), "{mode_name} {tag}");
                for (i, hit) in hits.iter().enumerate() {
                    assert!(hits[..i].iter().all(|other| layout::intersects(hit.rect, other.rect).is_none()),
                        "{mode_name} {tag}: overlapping control {:?}", hit.action);
                }
                let has = |f: fn(&PopupAction) -> bool| hits.iter().any(|h| f(&h.action));
                if matches!(key, "system:CPU" | "system:MEM" | "system:GPU" | "system:DISK") {
                    let trigger = hits.iter().find(|h| h.action == PopupAction::ToggleMenu(MenuKind::History)).unwrap();
                    assert_eq!(trigger.rect.top, viewport.top + RING_TREND_TOP, "{tag}");
                    assert_eq!(charts[0].rect.top, trigger.rect.bottom + 4.0, "{tag}");
                    assert_eq!(charts[0].rect.bottom, viewport.top + 198.0, "{tag}");
                }
                if matches!(tag, "cpu" | "mem" | "disk") {
                    assert!(has(|a| matches!(a, PopupAction::Process(..))), "{tag}");
                }
                if key.starts_with("power:") {
                    assert!(!has(|a| matches!(a, PopupAction::Process(..))));
                    assert_eq!(charts.len(), 1);
                    assert!(has(|a| matches!(a, PopupAction::OpenUrl("ms-settings:powersleep"))));
                    assert!(has(|a| matches!(a, PopupAction::OpenUrl("ms-settings:bluetooth"))));
                    assert!(has(|a| matches!(a, PopupAction::OpenSettings(key) if key == DEVICES_KEY)));
                    let targets: Vec<_> = hits.iter().filter_map(|h| match &h.action {
                        PopupAction::SelectDevice(key) => Some(key.as_str()),
                        _ => None,
                    }).collect();
                    assert_eq!(targets, ["power:node75hp-19f5-2620", "power:vxe-3554-f58a"]);
                    assert_eq!(has(|a| matches!(a, PopupAction::RemoveBattery(_))), tag == "peripheral");
                    assert!(hits.iter().filter(|h| matches!(h.action, PopupAction::SelectDevice(_)))
                        .all(|h| h.rect.bottom <= charts[0].rect.top));
                }
                if tag == "net" || (tag == "cpu" && monitor.processor_name() != "CPU") {
                    assert!(has(|a| matches!(a, PopupAction::Copy(_))), "{tag}");
                }
                if tag == "ai" {
                    assert!(!has(|a| matches!(a, PopupAction::Copy(_))));
                    for kind in [MenuKind::AiProvider, MenuKind::AiMetric, MenuKind::AiPeriod] {
                        let trigger = hits.iter().find(|h| h.action == PopupAction::ToggleMenu(kind)).unwrap();
                        assert_eq!(trigger.rect.bottom < viewport.top, kind.in_title_bar());
                    }
                    assert!(has(|a| matches!(a, PopupAction::RefreshCurrent)));
                }
                if key.starts_with("ai:") {
                    let mut periods = hits.iter().filter(|h| h.action == PopupAction::ToggleMenu(MenuKind::AiPeriod));
                    let period = periods.next().unwrap().rect;
                    assert!(periods.next().is_none(), "{tag} has duplicate period selectors");
                    if matches!(tag, "ai_empty" | "ai_empty_periods" | "ai_balance" | "ai_alternate") {
                        assert_eq!(period.top, viewport.top + RING_TREND_TOP, "{tag}");
                    }
                    assert_eq!(has(|a| matches!(a, PopupAction::SelectAiPeriod(crate::ai::magpie::MagpiePeriod::Week))),
                        matches!(tag, "ai_empty" | "ai_empty_periods" | "ai_balance"));
                }
                if tag == "disk" {
                    assert!(!has(|a| matches!(a, PopupAction::SelectDisk(_))));
                    assert!(has(|a| matches!(a, PopupAction::OpenVolume(v) if v == "C:")));
                }
                if tag == "weather" { assert!(has(|a| matches!(a, PopupAction::OpenCitySearch))); }
                if tag == "net" {
                    assert!(has(|a| matches!(a, PopupAction::RefreshCurrent)));
                    let mut previous_bottom = 0.0f32;
                    for address in ["203.0.113.10", "198.51.100.42", "2001:db8:abc1:23de:45fa:678b:cdef:1234"] {
                        let row = hits.iter()
                            .find(|h| matches!(&h.action, PopupAction::Copy(ip) if ip == address))
                            .unwrap();
                        assert!(previous_bottom <= row.rect.top, "{mode_name} {address}");
                        previous_bottom = row.rect.bottom;
                    }
                }
                let slice = unsafe { std::slice::from_raw_parts(bits as *const u8, (phys_w * phys_h * 4) as usize) };
                let mut bmp = Vec::with_capacity(54 + slice.len());
                bmp.extend_from_slice(b"BM");
                bmp.extend_from_slice(&((54 + slice.len()) as u32).to_le_bytes());
                bmp.extend_from_slice(&0u32.to_le_bytes());
                bmp.extend_from_slice(&54u32.to_le_bytes());
                bmp.extend_from_slice(&40u32.to_le_bytes());
                bmp.extend_from_slice(&phys_w.to_le_bytes());
                bmp.extend_from_slice(&(-phys_h).to_le_bytes());
                bmp.extend_from_slice(&1u16.to_le_bytes());
                bmp.extend_from_slice(&32u16.to_le_bytes());
                bmp.extend_from_slice(&0u32.to_le_bytes());
                bmp.extend_from_slice(&(slice.len() as u32).to_le_bytes());
                bmp.extend_from_slice(&[0u8; 16]);
                bmp.extend_from_slice(slice);
                std::fs::write(format!("{out_dir}/{mode_name}_{tag}.bmp"), bmp).unwrap();
                unsafe {
                    SelectObject(dc, old);
                    let _ = DeleteObject(HGDIOBJ(hbm.0));
                }
                if tag == "ai" {
                    let clip_shell_h = 540.0f32.min(shell_h);
                    let phys_h = ((clip_shell_h + 2.0 * pad) * scale).ceil() as i32;
                    let bmi = BITMAPINFO {
                        bmiHeader: BITMAPINFOHEADER {
                            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: phys_w,
                            biHeight: -phys_h,
                            biPlanes: 1,
                            biBitCount: 32,
                            biCompression: BI_RGB.0,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    let mut bits = std::ptr::null_mut();
                    let hbm = unsafe { CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }.unwrap();
                    let old = unsafe { SelectObject(dc, HGDIOBJ(hbm.0)) };
                    let bottom = pad + clip_shell_h;
                    let viewport = D2D_RECT_F { left: pad, top: pad + layout::HEADER, right: pad + shell_w, bottom: bottom - footer };
                    let max_scroll = (body_h.height - (viewport.bottom - viewport.top)).max(0.0);
                    for (state, scroll) in [("scrolled", (max_scroll * 0.45).min(64.0)), ("bottom", max_scroll)] {
                        let mut hits = Vec::new();
                        let mut charts = Vec::new();
                        let mut input = ChartInput { motion: None, pointer: None, focused: None, charts: &mut charts };
                        let extras = header_extras(key, &monitor, &weather, &power, ai, &prefs);
                        gfx.paint_dc_buffered(dc, phys_w, phys_h, dpi, |g, _, _| {
                            unsafe { g.dc_target.Clear(Some(&hex_color(if light { "#E0E4EC" } else { "#111318" }))); }
                            draw_popup_shell(g, &prefs, key, None, extras, &pal, light, pad, pad, shell_w, clip_shell_h, false, &mut hits);
                            unsafe { g.dc_target.PushAxisAlignedClip(&viewport, D2D1_ANTIALIAS_MODE_ALIASED); }
                            draw_popup_contents(g, key, &monitor, &weather, &power, ai, &prefs, &pal, light,
                                pad + CARD_PAD, viewport.top - scroll, cw, &body_h, 0.0, None, &mut hits, &mut input, page);
                            draw_scroll_fades(g, &pal, viewport, scroll, max_scroll, footer > 0.0);
                            unsafe { g.dc_target.PopAxisAlignedClip(); }
                            draw_popup_footer(g, key, &weather, &power, ai, &prefs, &pal, pad + CARD_PAD, viewport.bottom, cw, bottom, page, &mut hits);
                            draw_scroll_indicator(g, &pal, viewport, scroll, max_scroll);
                        }).unwrap();
                        let slice = unsafe { std::slice::from_raw_parts(bits as *const u8, (phys_w * phys_h * 4) as usize) };
                        if state == "bottom" && footer > 0.0 {
                            // The left gutter must flow uninterrupted into the fixed footer.
                            let pixel = |y: f32| {
                                let x = ((viewport.left + 5.0) * scale) as usize;
                                let offset = ((y * scale) as usize * phys_w as usize + x) * 4;
                                &slice[offset..offset + 3]
                            };
                            assert_eq!(pixel(viewport.bottom - 0.5), pixel(viewport.bottom + 2.0));
                        }
                        let mut bmp = Vec::with_capacity(54 + slice.len());
                        bmp.extend_from_slice(b"BM");
                        bmp.extend_from_slice(&((54 + slice.len()) as u32).to_le_bytes());
                        bmp.extend_from_slice(&0u32.to_le_bytes());
                        bmp.extend_from_slice(&54u32.to_le_bytes());
                        bmp.extend_from_slice(&40u32.to_le_bytes());
                        bmp.extend_from_slice(&phys_w.to_le_bytes());
                        bmp.extend_from_slice(&(-phys_h).to_le_bytes());
                        bmp.extend_from_slice(&1u16.to_le_bytes());
                        bmp.extend_from_slice(&32u16.to_le_bytes());
                        bmp.extend_from_slice(&0u32.to_le_bytes());
                        bmp.extend_from_slice(&(slice.len() as u32).to_le_bytes());
                        bmp.extend_from_slice(&[0u8; 16]);
                        bmp.extend_from_slice(slice);
                        std::fs::write(format!("{out_dir}/{mode_name}_ai_{state}.bmp"), bmp).unwrap();
                    }
                    unsafe {
                        SelectObject(dc, old);
                        let _ = DeleteObject(HGDIOBJ(hbm.0));
                    }
                }
            }
        }
        unsafe { let _ = DeleteDC(dc); }
    }
}

impl Drop for DetailPopup {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
    }
}

const PROCESS_ROW_H: f32 = button::HEIGHT + 2.0;

fn process_card_height(monitor: &MonitorModule, count: usize) -> f32 {
    if !monitor.ranked_apps.is_empty() {
        28.0 + monitor.ranked_apps.len().min(count) as f32 * PROCESS_ROW_H
    } else if monitor.apps_loading {
        60.0
    } else {
        0.0
    }
}

const TREND_HEADER_H: f32 = 34.0;
const RING_OVERVIEW_H: f32 = 108.0;
const RING_OVERVIEW_GAP: f32 = 6.0;
const RING_TREND_TOP: f32 = RING_OVERVIEW_H + RING_OVERVIEW_GAP;
const TREND_PLOT_OFFSET: f32 = chrome::SECTION_HEADER_H + 4.0;
const TREND_PLOT_H: f32 = 56.0;
const TREND_HEIGHT: f32 = TREND_PLOT_OFFSET + TREND_PLOT_H + 20.0;
const CPU_TREND_CARD_HEIGHT: f32 = RING_TREND_TOP + TREND_HEIGHT + 22.0;
const CPU_HARDWARE_HEIGHT: f32 = 76.0;
const MEM_COMPOSITION_HEIGHT: f32 = 100.0;
const MEM_COMMIT_HEIGHT: f32 = 66.0;
const GPU_TREND_CARD_HEIGHT: f32 = RING_TREND_TOP + TREND_HEIGHT;
const GPU_VRAM_HEIGHT: f32 = 54.0;
const GPU_VRAM_BAR_HEIGHT: f32 = 20.0;
const GPU_HARDWARE_HEIGHT: f32 = 56.0;

#[derive(Default)]
struct HeaderExtras {
    refresh: Option<bool>,
    link: Option<&'static str>,
    selector: Option<(MenuKind, String)>,
    settings_target: Option<String>,
}

fn header_extras(
    key: &str,
    monitor: &MonitorModule,
    weather: &WeatherModule,
    power: &PowerModule,
    ai: &AiModule,
    prefs: &Prefs,
) -> HeaderExtras {
    match key {
        "system:GPU" => HeaderExtras {
            selector: selector::active_label(monitor).map(|name| (MenuKind::Gpu, name)),
            ..Default::default()
        },
        "system:NET" => HeaderExtras {
            refresh: network::can_refresh(prefs).then_some(monitor.network.public_pending()),
            link: Some("ms-settings:network-status"),
            ..Default::default()
        },
        "weather" => HeaderExtras {
            refresh: Some(weather.loading),
            ..Default::default()
        },
        k if k.starts_with("power:") => HeaderExtras {
            refresh: Some(power.is_loading()),
            link: devices::system_link(power, k),
            settings_target: Some(DEVICES_KEY.into()),
            ..Default::default()
        },
        k if k.starts_with("ai:") => HeaderExtras {
            refresh: Some(ai.is_loading()),
            selector: ai_detail::provider_label(ai, key).map(|name| (MenuKind::AiProvider, name)),
            settings_target: Some(ai_detail::settings_target(ai, key)),
            ..Default::default()
        },
        _ => HeaderExtras::default(),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_popup_shell(
    gfx: &Graphics,
    prefs: &Prefs,
    key: &str,
    menu: Option<MenuKind>,
    extras: HeaderExtras,
    pal: &Palette,
    light: bool,
    ox: f32,
    oy: f32,
    w: f32,
    h: f32,
    pinned: bool,
    hits: &mut Vec<PopupHit>,
) {
    let family = prefs.typeface.as_deref();
    let hc = crate::theme::system_high_contrast();

    let shell = D2D_RECT_F { left: ox, top: oy, right: ox + w, bottom: oy + h };
    let surf = chrome::surface(pal);
    if hc {
        gfx.contrast_panel(shell, pal.shell_border, surf);
    } else {
        for step in 1..=10 {
            let spread = step as f32;
            let alpha = (11.0 - spread) * 0.0025;
            let shadow = D2D_RECT_F { left: ox - spread, top: oy - spread + 2.0,
                right: ox + w + spread, bottom: oy + h + spread + 2.0 };
            if let Ok(b) = gfx.brush(hex_with_alpha("#000000", alpha * if light { 1.0 } else { 1.4 })) {
                unsafe { gfx.dc_target.FillRoundedRectangle(&round_rect(shadow, 9.0 + spread), &b); }
            }
        }
        // Unified single surface across top bar, body sections, and footer.
        if let Ok(b) = gfx.brush(hex_color(surf)) {
            unsafe { gfx.dc_target.FillRoundedRectangle(&round_rect(shell, 9.0), &b); }
        }
        if let Ok(bd) = gfx.brush(hex_color(pal.shell_border)) {
            unsafe { gfx.dc_target.DrawRoundedRectangle(&round_rect(shell, 9.0), &bd, 1.0, None); }
        }
    }

    let refresh_right = extras.selector.is_some() && extras.refresh.is_some();
    let compact = refresh_right && w < 296.0;
    let icon_rect = |index: f32| {
        let (edge, step, size) = if compact { (8.0, 24.0, 24.0) } else { (12.0, 30.0, 26.0) };
        let right = ox + w - edge - index * step;
        D2D_RECT_F { left: right - size, top: oy + 9.0, right, bottom: oy + 35.0 }
    };
    let gear_rect = icon_rect(2.0);
    let pin_rect = icon_rect(1.0);
    let close_rect = icon_rect(0.0);

    // Actions at the leading edge of the title bar.
    let mut left_x = ox + CARD_PAD;
    if let Some(loading) = extras.refresh {
        let r = if refresh_right { icon_rect(3.0) } else { D2D_RECT_F {
            left: left_x,
            top: oy + 9.0,
            right: left_x + 26.0,
            bottom: oy + 35.0,
        }};
        let fg = if loading { pal.dim } else if hc { pal.ink } else { pal.muted };
        draw_vector_icon(gfx, Icon::Reset, 14.0, r, hex_color(fg));
        if !loading {
            hits.push(PopupHit { rect: r, action: PopupAction::RefreshCurrent });
        }
        if !refresh_right { left_x = r.right + 4.0; }
    }
    if let Some(url) = extras.link {
        let r = D2D_RECT_F {
            left: left_x,
            top: oy + 9.0,
            right: left_x + 26.0,
            bottom: oy + 35.0,
        };
        draw_vector_icon(gfx, Icon::ArrowUpRight, 13.5, r, hex_color(if hc { pal.ink } else { pal.muted }));
        hits.push(PopupHit { rect: r, action: PopupAction::OpenUrl(url) });
        left_x = r.right + 4.0;
    }
    let left_end = if key == "weather" {
        let loc_rect = D2D_RECT_F {
            left: left_x,
            top: oy + 9.0,
            right: left_x + 26.0,
            bottom: oy + 35.0,
        };
        if hc {
            button::icon(gfx, pal, loc_rect, Icon::Location, ButtonStyle::Normal);
        } else {
            draw_vector_icon(gfx, Icon::Location, 14.0, loc_rect, hex_color(pal.muted));
        }
        hits.push(PopupHit { rect: loc_rect, action: PopupAction::OpenCitySearch });
        loc_rect.right
    } else if (extras.refresh.is_some() && !refresh_right) || extras.link.is_some() {
        left_x - 4.0
    } else {
        ox + CARD_PAD
    };

    // Centered top bar title with safe clamping against both side slots.
    let title_size = 14.5;
    let safe_left = left_end + 8.0;
    let safe_right = if refresh_right { icon_rect(3.0).left } else { gear_rect.left } - 8.0;
    let measure_title = |text| measure_ui_text(gfx, family, text, title_size, DWRITE_FONT_WEIGHT_SEMI_BOLD, 30.0) + 4.0;
    let mut title = match key {
        "system:CPU" => "CPU",
        "system:MEM" => "RAM",
        "system:GPU" => "GPU",
        "system:DISK" => "Disk",
        "system:NET" => "Network",
        "weather" if !prefs.city.trim().is_empty() => &prefs.city,
        "weather" => "Weather",
        k if k.starts_with("power:") => "Power",
        k if k.starts_with("ai:") => "AI",
        _ => "Details",
    };
    let mut title_w = measure_title(title);
    if key == "system:NET" && title_w > safe_right - safe_left {
        title = "网络";
        title_w = measure_title(title);
    }
    let title_rect = super::section::centered(
        D2D_RECT_F { top: oy + 7.0, bottom: oy + 37.0, ..shell }, title_w, safe_left, safe_right,
    );
    if let Some((kind, name)) = extras.selector {
        // Fit the selector into the remaining space without moving the centered title.
        let bounds = D2D_RECT_F { left: ox + 8.0, right: title_rect.left - 8.0, ..title_rect };
        selector::draw_trigger(gfx, family, pal, &name, bounds, kind, menu == Some(kind), hits);
    }
    draw_label(
        gfx,
        family,
        title,
        title_size,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        title_rect,
        hex_color(pal.ink),
    );

    let settings_target = extras.settings_target.unwrap_or_else(|| key.to_owned());
    let pin_icon = if pinned { Icon::PinFilled } else { Icon::Pin };
    for (rect, icon, action, active) in [
        (gear_rect, Icon::General, PopupAction::OpenSettings(settings_target), false),
        (pin_rect, pin_icon, PopupAction::TogglePin, pinned),
        (close_rect, Icon::Close, PopupAction::Close, false),
    ] {
        let fg = if active {
            button::segment(gfx, pal, rect, true)
        } else if hc {
            pal.ink
        } else {
            pal.muted
        };
        draw_vector_icon(gfx, icon, 14.0, rect, hex_color(fg));
        hits.push(PopupHit { rect, action });
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_period_pill(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    prefs: &Prefs,
    key: &str,
    right: f32,
    top: f32,
    max_w: f32,
    open: bool,
    hits: &mut Vec<PopupHit>,
) -> D2D_RECT_F {
    let period = history_period_spec(prefs.period_seconds(key)).pill_label;
    let text_w = measure_ui_text(gfx, family, period, 11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 22.0);
    let compact = max_w < text_w + 18.0;
    let width = if compact { 22.0 } else { (text_w + 18.0).min(max_w) };
    let pill = D2D_RECT_F { left: right - width, top, right, bottom: top + 24.0 };
    let arrow = if open { Icon::ChevronUp } else { Icon::ChevronDown };
    let hc = crate::theme::system_high_contrast();
    let fg_hex = if hc {
        button::face(gfx, pal, pill, ButtonStyle::choice(open))
    } else if open {
        super::meter::fill_shape(gfx, &pill, 6.0, hex_color(pal.selected));
        pal.accent
    } else {
        pal.muted
    };
    if compact {
        draw_vector_icon(gfx, arrow, 9.5, pill, hex_color(fg_hex));
    } else {
        let weight = if open { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
        draw_label(
            gfx,
            family,
            period,
            11.0,
            weight,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            D2D_RECT_F { left: pill.left + 2.0, right: pill.right - 13.0, ..pill },
            hex_color(fg_hex),
        );
        draw_vector_icon(
            gfx,
            arrow,
            8.5,
            D2D_RECT_F { left: pill.right - 12.0, right: pill.right - 2.0, ..pill },
            hex_color(fg_hex),
        );
    }
    hits.push(PopupHit { rect: pill, action: PopupAction::ToggleMenu(MenuKind::History) });
    pill
}

fn format_recorded_span(span_ms: Option<i64>) -> String {
    let Some(ms) = span_ms else {
        return "刚开始记录".into();
    };
    let secs = (ms / 1000).max(0);
    if secs < 5 {
        return "刚开始记录".into();
    }
    if secs < 60 {
        return format!("已记录 {secs} 秒");
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("已记录 {mins} 分钟");
    }
    let hours = mins / 60;
    if hours >= 1 {
        "已记录 1 小时".into()
    } else {
        format!("已记录 {mins} 分钟")
    }
}

fn dropdown_period_hint(key: &str, period: HistoryPeriod, recorded_span_ms: Option<i64>) -> String {
    if period.secs > 60 {
        if let Some(ms) = recorded_span_ms {
            if ms * 10 < (period.secs as i64) * 8000 {
                if ms < 60_000 {
                    return "积累中".into();
                }
                if ms < 3_600_000 {
                    return format!("已有 {} 分", (ms / 60_000).max(1));
                }
                return format!("已有 {} 时", (ms / 3_600_000).max(1));
            }
        }
    }
    if matches!(key, "system:NET" | "system:DISK") && period.secs > 300 {
        "区间峰值".into()
    } else {
        period.resolution_hint.to_string()
    }
}

fn draw_menu_surface(gfx: &Graphics, pal: &Palette, light: bool, menu_rect: D2D_RECT_F) {
    if crate::theme::system_high_contrast() {
        gfx.contrast_panel(menu_rect, pal.ink, pal.canvas);
    } else {
        for step in 1..=6 {
            let spread = step as f32;
            let alpha = (7.0 - spread) * if light { 0.012 } else { 0.022 };
            let shadow = D2D_RECT_F {
                left: menu_rect.left - spread * 0.7,
                top: menu_rect.top - spread * 0.3 + 2.5,
                right: menu_rect.right + spread * 0.7,
                bottom: menu_rect.bottom + spread + 2.5,
            };
            if let Ok(b) = gfx.brush(hex_with_alpha("#000000", alpha)) {
                unsafe {
                    gfx.dc_target
                        .FillRoundedRectangle(&round_rect(shadow, 8.0 + spread * 0.6), &b);
                }
            }
        }
        let shape = round_rect(menu_rect, 8.0);
        if let Ok(bg) = gfx.brush(hex_color(pal.card)) {
            unsafe {
                gfx.dc_target.FillRoundedRectangle(&shape, &bg);
            }
        }
        if let Ok(bd) = gfx.brush(hex_color(pal.shell_border)) {
            unsafe {
                gfx.dc_target.DrawRoundedRectangle(&shape, &bd, 1.0, None);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_history_dropdown(
    gfx: &Graphics,
    prefs: &Prefs,
    key: &str,
    recorded_span_ms: Option<i64>,
    pal: &Palette,
    light: bool,
    shell: D2D_RECT_F,
    trigger: D2D_RECT_F,
    hovered_idx: Option<usize>,
    pressed_idx: Option<usize>,
    focused_idx: Option<usize>,
    menu_hits: &mut Vec<PopupHit>,
) -> D2D_RECT_F {
    let family = prefs.typeface.as_deref();
    let current_secs = prefs.period_seconds(key);
    let footer_text = format!(
        "每 {} 秒采集 · {}",
        prefs.interval.max(1),
        format_recorded_span(recorded_span_ms)
    );
    let row_hints: Vec<String> = HISTORY_PERIODS
        .iter()
        .map(|&p| dropdown_period_hint(key, p, recorded_span_ms))
        .collect();

    let max_row_w = HISTORY_PERIODS
        .iter()
        .zip(&row_hints)
        .map(|(p, hint)| {
            let lw = measure_ui_text(gfx, family, p.pill_label, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 24.0);
            let rw = measure_ui_text(gfx, family, hint, 11.0, DWRITE_FONT_WEIGHT_NORMAL, 24.0);
            26.0 + lw + 18.0 + rw + 20.0
        })
        .fold(0.0f32, f32::max);
    let footer_w = measure_ui_text(gfx, family, &footer_text, 11.0, DWRITE_FONT_WEIGHT_NORMAL, 20.0) + 24.0;
    let max_avail_w = (shell.right - shell.left - 16.0).max(0.0);
    let menu_w = max_row_w.max(footer_w).max(204.0).min(max_avail_w);
    let below = (shell.bottom - trigger.bottom - 10.0).max(0.0);
    let above = (trigger.top - shell.top - 10.0).max(0.0);
    let open_above = below < HISTORY_MENU_TOTAL_H && above > below;
    let menu_h = HISTORY_MENU_TOTAL_H.min(if open_above { above } else { below });
    let left = (trigger.right - menu_w)
        .clamp(shell.left + 8.0, (shell.right - menu_w - 8.0).max(shell.left + 8.0));
    let top = if open_above {
        (trigger.top - 4.0 - menu_h).max(shell.top + 6.0)
    } else {
        (trigger.bottom + 4.0).min((shell.bottom - menu_h - 6.0).max(shell.top + 4.0))
    };
    let menu_rect = D2D_RECT_F {
        left,
        top,
        right: left + menu_w,
        bottom: top + menu_h,
    };

    draw_menu_surface(gfx, pal, light, menu_rect);

    let inner_l = menu_rect.left + HISTORY_MENU_PAD;
    let inner_r = menu_rect.right - HISTORY_MENU_PAD;
    let mut y = menu_rect.top + HISTORY_MENU_PAD;

    // Keep every keyboard target visible before allocating space for optional text.
    let count = HISTORY_PERIODS.len() as f32;
    let gap = HISTORY_MENU_ROW_GAP.min(menu_h / (count * 6.0));
    let available = menu_h - 2.0 * HISTORY_MENU_PAD - (count - 1.0) * gap;
    let header_h = if available >= count * 20.0 + HISTORY_MENU_HEADER_H { HISTORY_MENU_HEADER_H } else { 0.0 };
    let footer_h = if available - header_h >= count * 24.0 + HISTORY_MENU_FOOTER_H { HISTORY_MENU_FOOTER_H } else { 0.0 };
    let row_h = (available - header_h - footer_h) / count;
    if row_h <= 0.0 { return menu_rect; }
    draw_label(
        gfx,
        family,
        "趋势时间范围",
        11.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F {
            left: inner_l + 6.0,
            top: y,
            right: inner_r - 6.0,
            bottom: y + header_h,
        },
        hex_color(pal.muted),
    );
    y += header_h;

    for (idx, period) in HISTORY_PERIODS.iter().enumerate() {
        let row = D2D_RECT_F {
            left: inner_l,
            top: y,
            right: inner_r,
            bottom: y + row_h,
        };
        let selected = period.secs == current_secs;
        let hovered = hovered_idx == Some(idx);
        let pressed = pressed_idx == Some(idx);
        let focused = focused_idx == Some(idx);

        let fg = button::segment(gfx, pal, row, selected);
        if hovered {
            let state = Feedback::pointer(pressed, selected);
            button::draw_feedback(gfx, pal, row, state, None);
        }
        if focused {
            button::draw_feedback(gfx, pal, row, Feedback::Focus, None);
        }
        let hint_fg = if selected { fg } else { pal.muted };
        if selected {
            draw_vector_icon(gfx, Icon::Check, 11.5,
                D2D_RECT_F { left: row.left + 6.0, right: row.left + 20.0, ..row }, hex_color(fg));
        }
        let hint_text = &row_hints[idx];
        let hint_w = (measure_ui_text(
            gfx,
            family,
            hint_text,
            11.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            row.bottom - row.top,
        ) + 4.0)
            .min((row.right - row.left) * 0.44);
        let hint_left = (row.right - 8.0 - hint_w).max(row.left + 24.0);
        draw_label(
            gfx,
            family,
            period.pill_label,
            12.0,
            if selected {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            },
            DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F {
                left: row.left + 24.0,
                right: (hint_left - 6.0).max(row.left + 24.0),
                ..row
            },
            hex_color(fg),
        );
        draw_label(
            gfx,
            family,
            hint_text,
            11.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            D2D_RECT_F {
                left: hint_left,
                right: row.right - 8.0,
                ..row
            },
            hex_color(hint_fg),
        );
        menu_hits.push(PopupHit {
            rect: row,
            action: PopupAction::SelectHistoryPeriod(key.to_owned(), period.secs as i32),
        });
        y += row_h + gap;
    }

    if footer_h == 0.0 { return menu_rect; }
    let div_y = menu_rect.bottom - footer_h - HISTORY_MENU_PAD + 4.0;
    if let Ok(line) = gfx.brush(hex_color(pal.line)) {
        unsafe {
            gfx.dc_target.DrawLine(
                D2D_POINT_2F { x: inner_l + 4.0, y: div_y },
                D2D_POINT_2F { x: inner_r - 4.0, y: div_y },
                &line,
                1.0,
                None,
            );
        }
    }
    draw_label(
        gfx,
        family,
        &footer_text,
        11.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F {
            left: inner_l + 6.0,
            top: div_y + 4.0,
            right: inner_r - 6.0,
            bottom: menu_rect.bottom - HISTORY_MENU_PAD,
        },
        hex_color(pal.muted),
    );

    menu_rect
}

#[allow(clippy::too_many_arguments)]
fn draw_popup_contents(
    gfx: &Graphics, key: &str, monitor: &MonitorModule, weather: &WeatherModule,
    power: &PowerModule, ai: &AiModule, prefs: &Prefs, pal: &Palette, light: bool,
    x: f32, y: f32, cw: f32, layout: &BodyLayout, anim_secs: f32,
    menu: Option<MenuKind>, hits: &mut Vec<PopupHit>, charts: &mut ChartInput<'_>, page: usize,
) {
    let family = prefs.typeface.as_deref();
    if key == "weather" {
        draw_weather_detail(gfx, family, pal, light, weather, prefs, x, y, cw, layout, anim_secs, hits);
    } else if key.starts_with("ai:") {
        ai_detail::draw_ai_detail(gfx, family, pal, ai, prefs, key, x, y, cw, menu, hits, charts);
    } else if key.starts_with("power:") {
        draw_power_detail(gfx, family, pal, power, prefs, key, layout, x, y, cw, hits, charts, page);
    } else {
        draw_monitor_detail(gfx, family, pal, monitor, prefs, key, x, y, cw, layout, menu == Some(MenuKind::History), hits, charts);
    }
    if let Some(y) = layout.top("processes", y) {
        draw_process_table_card(gfx, family, pal, prefs, monitor, key, prefs.process_count(key), x, y, cw, hits);
    }
}

fn footer_layout(key: &str, power: &PowerModule, prefs: &Prefs, page: usize) -> (f32, usize) {
    if key.starts_with("power:") && devices::show_devices(key, prefs) {
        devices::footer_layout(power, prefs, page, devices::expanded_id(key))
    } else {
        (0.0, 0)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_popup_footer(gfx: &Graphics, key: &str, _weather: &WeatherModule, power: &PowerModule,
    _ai: &AiModule, prefs: &Prefs, pal: &Palette, x: f32, top: f32, cw: f32, bottom: f32,
    page: usize, hits: &mut Vec<PopupHit>,
) {
    if !key.starts_with("power:") || bottom - top < 30.0 { return; }
    let family = prefs.typeface.as_deref();
    if !crate::theme::system_high_contrast() {
        let rule = D2D_RECT_F {
            left: x + 2.0,
            right: x + cw - 2.0,
            top: top + 2.0,
            bottom: top + 3.0,
        };
        super::meter::fill_shape(gfx, &rule, 0.0, hex_with_alpha(pal.line, 0.65));
    }
    devices::draw_footer(gfx, family, pal, power, prefs, x, bottom - 38.0, cw, hits, page);
}

fn round_rect(rect: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect, radiusX: radius, radiusY: radius }
}

fn draw_scroll_fades(
    g: &Graphics,
    pal: &Palette,
    viewport: D2D_RECT_F,
    scroll: f32,
    max_scroll: f32,
    has_footer: bool,
) {
    use super::section::{fade, Edge};

    if max_scroll <= 0.5 || crate::theme::system_high_contrast() {
        return;
    }
    let view_h = viewport.bottom - viewport.top;
    let left = viewport.left + 1.0;
    let right = viewport.right - 1.0;
    if right <= left || view_h <= 0.0 { return; }

    // Fade only the edge with hidden content onto the unified popup surface.
    let surf = chrome::surface(pal);
    if scroll > 1.0 {
        let top = viewport.top;
        let bottom = top + 26.0f32.min(view_h * 0.25);
        fade(g, D2D_RECT_F { left, top, right, bottom }, surf, Edge::Top);
    }
    if max_scroll - scroll > 1.0 {
        let bottom = if has_footer { viewport.bottom } else { (viewport.bottom - 4.0).max(viewport.top) };
        let top = (bottom - 30.0f32.min(view_h * 0.28)).max(viewport.top);
        fade(g, D2D_RECT_F { left, top, right, bottom }, surf, Edge::Bottom);
    }
}

fn draw_feedback(g: &Graphics, prefs: &Prefs, pal: &Palette, text: &str, viewport: D2D_RECT_F, top: f32) {
    let (bg, fg) = selected_colors(pal);
    let family = prefs.typeface.as_deref();
    let width = measure_ui_text(g, family, text, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 24.0) + 20.0;
    let right = viewport.right - CARD_PAD;
    let rect = D2D_RECT_F { left: (right - width).max(viewport.left), top, right, bottom: top + 24.0 };
    if !crate::theme::system_high_contrast() {
        let shadow = D2D_RECT_F { top: rect.top + 1.5, bottom: rect.bottom + 1.5, ..rect };
        if let Ok(sh) = g.brush(hex_with_alpha("#000000", 0.12)) {
            unsafe { g.dc_target.FillRoundedRectangle(&round_rect(shadow, 6.0), &sh); }
        }
    }
    let shape = round_rect(rect, 6.0);
    if let Ok(b) = g.brush(hex_color(bg)) {
        unsafe { g.dc_target.FillRoundedRectangle(&shape, &b); }
    }
    if let Ok(bd) = g.brush(hex_with_alpha(pal.accent, if crate::theme::system_high_contrast() { 1.0 } else { 0.45 })) {
        unsafe { g.dc_target.DrawRoundedRectangle(&shape, &bd, 1.0, None); }
    }
    draw_label(g, family, text, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, rect, hex_color(fg));
}

fn draw_scroll_indicator(g: &Graphics, pal: &Palette, viewport: D2D_RECT_F, scroll: f32, max: f32) {
    if max <= 0.5 || viewport.bottom - viewport.top < 16.0 { return; }
    let height = viewport.bottom - viewport.top - 8.0;
    let thumb = (height * height / (height + max)).max(12.0).min(height);
    let y = viewport.top + 4.0 + (height - thumb) * scroll / max;
    let rect = D2D_RECT_F { left: viewport.right - 7.0, top: y, right: viewport.right - 4.0, bottom: y + thumb };
    if let Ok(b) = g.brush(hex_color(pal.muted)) {
        unsafe { g.dc_target.FillRoundedRectangle(&round_rect(rect, 1.5), &b); }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_weather_detail(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    light: bool,
    weather: &WeatherModule,
    prefs: &Prefs,
    x: f32,
    y: f32,
    cw: f32,
    layout: &BodyLayout,
    anim_secs: f32,
    hits: &mut Vec<PopupHit>,
) {
    let left = x + 2.0;
    let right = x + cw - 2.0;
    let inner_w = (right - left).max(1.0);
    if let Some(ref f) = weather.data {
        let c = &f.current;
        let hour_idx = f.current_hour_index();
        let uv = hour_idx.and_then(|i| f.hourly.uv_index.get(i).copied().flatten());
        let dew = hour_idx.and_then(|i| f.hourly.dew_point_2m.get(i).copied().flatten());

        // Hero Overview: Big Temperature + Weather Icon + 4-Column KPI Strip
        draw_label_tabular(
            gfx,
            family,
            &format!("{:.1}°", c.temperature_2m),
            34.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F {
                left,
                top: y + 2.0,
                right: right - 70.0,
                bottom: y + 46.0,
            },
            hex_color(pal.ink),
        );
        draw_label(
            gfx,
            family,
            &format!("{} · 体感 {:.1}°", describe_code(c.weather_code), c.apparent_temperature),
            12.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F {
                left,
                top: y + 46.0,
                right: right - 70.0,
                bottom: y + 66.0,
            },
            hex_color(pal.muted),
        );
        let anim = if prefs.weather_icon_mode == 2 && gfx.animations_enabled {
            Some(anim_secs)
        } else {
            None
        };
        draw_weather_icon(
            gfx,
            c.weather_code,
            c.is_day,
            right - 58.0,
            y + 6.0,
            54.0,
            light,
            prefs.color_scheme,
            anim,
        );
        if let Ok(line) = gfx.brush(hex_with_alpha(pal.line, 0.85)) {
            unsafe {
                gfx.dc_target.DrawLine(
                    D2D_POINT_2F { x: left, y: y + 74.0 },
                    D2D_POINT_2F { x: right, y: y + 74.0 },
                    &line,
                    1.0,
                    None,
                );
            }
        }
        let uv_val = uv.map_or_else(
            || format!("{:.0}°", f.daily.temperature_2m_max.first().copied().unwrap_or(0.0)),
            |v| format!("{v:.1}"),
        );
        let uv_cap = if uv.is_some() { "紫外线" } else { "最高温" };
        let dew_val = dew.map_or_else(
            || format!("{:.0}°", f.daily.temperature_2m_min.first().copied().unwrap_or(0.0)),
            |v| format!("{v:.1}°"),
        );
        let dew_cap = if dew.is_some() { "露点" } else { "最低温" };
        let kpis = [
            (format!("{}%", c.relative_humidity_2m), "湿度"),
            (format!("{:.1} m/s", c.wind_speed_10m), "风速"),
            (uv_val, uv_cap),
            (dew_val, dew_cap),
        ];
        let col_w = inner_w / 4.0;
        for (i, (val, cap)) in kpis.iter().enumerate() {
            let cx = left + i as f32 * col_w;
            draw_label_tabular(
                gfx,
                family,
                val,
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F {
                    left: cx,
                    top: y + 82.0,
                    right: cx + col_w,
                    bottom: y + 102.0,
                },
                hex_color(pal.ink),
            );
            draw_label(
                gfx,
                family,
                cap,
                10.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F {
                    left: cx,
                    top: y + 102.0,
                    right: cx + col_w,
                    bottom: y + 120.0,
                },
                hex_color(pal.muted),
            );
        }

        let start = hour_idx.map(|i| i + 1).unwrap_or(0);
        let compact = cw < 288.0;
        if let Some(y) = layout.top("hourly", y) {
            draw_section_header(
                gfx,
                family,
                pal,
                prefs,
                "逐小时预报",
                HeaderSlot::Empty,
                HeaderSlot::Empty,
                left,
                y,
                inner_w,
                hits,
            );
            let count = (f.hourly.time.len() - start).min(7);
            let slot_w = inner_w / count.max(1) as f32;
            let row_top = y + 26.0;
            let time_end = if compact { 13 } else { 16 };
            for k in 0..count {
                let idx = start + k;
                let sx = left + k as f32 * slot_w;
                if k == 0 && !crate::theme::system_high_contrast() {
                    let hi = D2D_RECT_F {
                        left: sx + 1.0,
                        top: row_top + 1.0,
                        right: sx + slot_w - 1.0,
                        bottom: row_top + 90.0,
                    };
                    super::meter::fill_shape(gfx, &hi, 6.0, hex_with_alpha(pal.ink, 0.045));
                }
                let hour = f.hourly.time[idx].get(11..time_end).unwrap_or("");
                draw_label(
                    gfx,
                    family,
                    hour,
                    11.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    D2D_RECT_F {
                        left: sx,
                        top: row_top + 4.0,
                        right: sx + slot_w,
                        bottom: row_top + 22.0,
                    },
                    hex_color(pal.muted),
                );
                let prob = f
                    .hourly
                    .precipitation_probability
                    .get(idx)
                    .copied()
                    .flatten()
                    .map(|p| if compact { p.to_string() } else { format!("{p}%") })
                    .unwrap_or_else(|| "—".into());
                draw_label_tabular(
                    gfx,
                    family,
                    &prob,
                    11.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    D2D_RECT_F {
                        left: sx,
                        top: row_top + 22.0,
                        right: sx + slot_w,
                        bottom: row_top + 38.0,
                    },
                    hex_color(pal.accent),
                );
                draw_weather_icon(
                    gfx,
                    f.hourly.weather_code[idx],
                    f.hourly.is_day[idx],
                    sx + (slot_w - 20.0) * 0.5,
                    row_top + 43.0,
                    20.0,
                    light,
                    prefs.color_scheme,
                    None,
                );
                draw_label_tabular(
                    gfx,
                    family,
                    &format!("{:.0}°", f.hourly.temperature_2m[idx]),
                    if compact { 11.0 } else { 12.5 },
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    D2D_RECT_F {
                        left: sx,
                        top: row_top + 68.0,
                        right: sx + slot_w,
                        bottom: row_top + 88.0,
                    },
                    hex_color(pal.ink),
                );
            }
        }

        if let Some(y) = layout.top("daily", y) {
            let days = f.daily.time.len().min(5);
            draw_section_header(
                gfx,
                family,
                pal,
                prefs,
                "五日预报",
                HeaderSlot::Empty,
                HeaderSlot::Empty,
                left,
                y,
                inner_w,
                hits,
            );
            let global_min = f.daily.temperature_2m_min[..days]
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min);
            let global_max = f.daily.temperature_2m_max[..days]
                .iter()
                .copied()
                .fold(f64::NEG_INFINITY, f64::max);
            let temp_span = (global_max - global_min).max(1.0);
            let show_range_bar = inner_w >= 260.0 * gfx.ui_font_scale;

            for i in 0..days {
                let dy = y + 28.0 + i as f32 * 28.0;
                let lbl = weekday_zh(&f.daily.time[i], i);
                draw_label(
                    gfx,
                    family,
                    &lbl,
                    if compact { 11.0 } else { 12.0 },
                    if i == 0 { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    D2D_RECT_F {
                        left,
                        top: dy,
                        right: left + 46.0,
                        bottom: dy + 24.0,
                    },
                    hex_color(pal.ink),
                );
                if !compact {
                    draw_weather_icon(
                        gfx,
                        f.daily.weather_code[i],
                        1,
                        left + 48.0,
                        dy + 3.0,
                        18.0,
                        light,
                        prefs.color_scheme,
                        None,
                    );
                }
                let rain = f
                    .daily
                    .precipitation_probability_max
                    .get(i)
                    .copied()
                    .flatten()
                    .map(|p| format!("{p}%"))
                    .unwrap_or_else(|| "—".into());
                let rain_l = left + if compact { 50.0 } else { 70.0 };
                draw_label_tabular(
                    gfx,
                    family,
                    &rain,
                    11.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    D2D_RECT_F {
                        left: rain_l,
                        top: dy,
                        right: rain_l + 36.0,
                        bottom: dy + 24.0,
                    },
                    hex_color(pal.accent),
                );

                let lo = f.daily.temperature_2m_min[i];
                let hi = f.daily.temperature_2m_max[i];
                if show_range_bar {
                    let lo_l = rain_l + 40.0;
                    let hi_r = right;
                    let hi_l = hi_r - 34.0;
                    let bar_l = lo_l + 34.0;
                    let bar_r = hi_l - 6.0;
                    draw_label_tabular(
                        gfx,
                        family,
                        &format!("{lo:.0}°"),
                        11.5,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        DWRITE_TEXT_ALIGNMENT_TRAILING,
                        D2D_RECT_F { left: lo_l, top: dy, right: bar_l - 6.0, bottom: dy + 24.0 },
                        hex_color(pal.muted),
                    );
                    if bar_r - bar_l >= 24.0 {
                        let tr = D2D_RECT_F { left: bar_l, top: dy + 9.0, right: bar_r, bottom: dy + 15.0 };
                        super::meter::fill_shape(gfx, &tr, 3.0, hex_color(pal.track));
                        let f0 = ((lo - global_min) / temp_span).clamp(0.0, 1.0) as f32;
                        let f1 = ((hi - global_min) / temp_span).clamp(f0 as f64, 1.0) as f32;
                        let bw = bar_r - bar_l;
                        let seg = D2D_RECT_F {
                            left: bar_l + bw * f0,
                            top: tr.top,
                            right: (bar_l + bw * f1).max(bar_l + bw * f0 + 4.0).min(bar_r),
                            bottom: tr.bottom,
                        };
                        let col = if hi >= 26.0 {
                            pal.warm
                        } else if lo <= 10.0 {
                            pal.chart_blue
                        } else {
                            pal.chart_pink
                        };
                        super::meter::fill_shape(gfx, &seg, 3.0, hex_color(chart_mark(col, pal)));
                    }
                    draw_label_tabular(
                        gfx,
                        family,
                        &format!("{hi:.0}°"),
                        12.0,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        DWRITE_TEXT_ALIGNMENT_TRAILING,
                        D2D_RECT_F { left: hi_l, top: dy, right: hi_r, bottom: dy + 24.0 },
                        hex_color(pal.ink),
                    );
                } else {
                    draw_label_tabular(
                        gfx,
                        family,
                        &format!("{lo:.0}°/{hi:.0}°"),
                        11.5,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        DWRITE_TEXT_ALIGNMENT_TRAILING,
                        D2D_RECT_F { left: rain_l + 36.0, top: dy, right, bottom: dy + 24.0 },
                        hex_color(pal.ink),
                    );
                }
            }
        }
    } else {
        draw_label(
            gfx,
            family,
            if weather.failed {
                "天气更新失败，请检查网络后重试。"
            } else {
                "正在加载天气…"
            },
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            D2D_RECT_F { left, top: y, right, bottom: y + 60.0 },
            hex_color(if weather.failed { pal.danger } else { pal.muted }),
        );
    }

    if weather.failed && weather.data.is_some() {
        let y = y + layout.height - 20.0;
        draw_label(
            gfx,
            family,
            "当前无网络，显示上次保存的天气。",
            11.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F { left, top: y, right, bottom: y + 18.0 },
            hex_color(pal.warning),
        );
    }
}

fn component_power_rows(power: &PowerModule) -> impl Iterator<Item = (&'static str, f64)> {
    let latest = power.watt_history.back();
    let cpu = latest.and_then(|s| s.cpu_w);
    let gpu = latest.and_then(|s| s.gpu_w);
    // Battery wattage can be charging input, so it is not a measure of system consumption.
    [
        ("CPU 功耗", cpu),
        ("GPU 功耗", gpu),
        ("CPU + GPU 合计", cpu.zip(gpu).map(|(c, g)| c + g)),
    ]
    .into_iter()
    .filter_map(|(label, watts)| watts.map(|w| (label, w)))
}

fn power_capacity_height(power: &PowerModule) -> f32 {
    let Some(info) = power.data.as_ref() else { return 0.0 };
    let detail_rows = 2 + usize::from(info.saver == 1 && info.ac_line == 0)
        + component_power_rows(power).count();
    let mut h = 26.0 + detail_rows as f32 * 20.0;

    if !info.no_battery() {
        let mut batt_rows = 0usize;
        if info.health().is_some() { batt_rows += 1; }
        if info.cycle_count.is_some() { batt_rows += 1; }
        if info.temperature_c.is_some() { batt_rows += 1; }
        if info.remaining_mwh.is_some() { batt_rows += 1; }
        if info.rate_mw.is_some() { batt_rows += 1; }
        if info.current_ma().is_some() { batt_rows += 1; }
        if info.voltage_mv.is_some() { batt_rows += 1; }
        let has_bar = info.full_mwh.is_some() && info.design_mwh.is_some_and(|d| d > 0);
        if has_bar || batt_rows > 0 {
            h += 10.0 + 26.0;
            if has_bar { h += 48.0; }
            h += batt_rows as f32 * 20.0;
        }
    }

    h
}

#[allow(clippy::too_many_arguments)]
fn draw_power_detail(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    power: &PowerModule,
    prefs: &Prefs,
    key: &str,
    layout: &BodyLayout,
    x: f32,
    y: f32,
    cw: f32,
    hits: &mut Vec<PopupHit>,
    charts: &mut ChartInput<'_>,
    page: usize,
) {
    let left = x + 2.0;
    let right = x + cw - 2.0;
    let inner_w = (right - left).max(1.0);
    let Some(ref info) = power.data else {
        draw_label(
            gfx,
            family,
            "正在读取电源与设备电量…",
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            D2D_RECT_F { left, top: y, right, bottom: y + 60.0 },
            hex_color(pal.muted),
        );
        return;
    };

    let expanded = devices::expanded_id(key);
    let origin = y;
    if let Some(y) = layout.top("battery", origin) {
        let level = info.level();
        let state = info.charge_state();
        let status = info.charge_status_text();
        let plugged_in = info.ac_line == 1;
        let low = state != BatteryState::Charging && level.is_some_and(|v| v <= prefs.low_battery_threshold);
        let batt_col = if low {
            pal.warning
        } else if state == BatteryState::Charging || plugged_in {
            pal.success
        } else {
            chart_mark(pal.chart_mint, pal)
        };
        let compact = inner_w < 252.0 * gfx.ui_font_scale;
        let half = inner_w * 0.5;

        // Section 1: 50/50 Symmetrical Large Horizontal Battery Hero (exact macOS Stats replica)
        let batt_w = if compact { 96.0 } else { 124.0 };
        let batt_h = if compact { 44.0 } else { 54.0 };
        let batt_cx = left + half * 0.5;
        let batt_cy = y + 44.0;
        let batt_rect = D2D_RECT_F {
            left: (batt_cx - batt_w * 0.5).max(left + 2.0),
            top: batt_cy - batt_h * 0.5,
            right: (batt_cx + batt_w * 0.5).max(left + 2.0 + batt_w),
            bottom: batt_cy + batt_h * 0.5,
        };
        let right_l = (left + half).max(batt_rect.right + 8.0);
        if info.no_battery() {
            draw_hero_battery(gfx, pal, batt_rect, None, plugged_in, pal.muted);
            draw_label_tabular(
                gfx,
                family,
                info.supply_text(),
                20.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F { left: right_l, top: batt_cy - 22.0, right, bottom: batt_cy + 6.0 },
                hex_color(pal.ink),
            );
            draw_label(
                gfx,
                family,
                "未检测到内置电池",
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F { left: right_l, top: batt_cy + 6.0, right, bottom: batt_cy + 24.0 },
                hex_color(pal.muted),
            );
        } else {
            draw_hero_battery(gfx, pal, batt_rect, level, plugged_in, batt_col);
            let pct_txt = level.map_or("—".into(), |v| format!("{v}%"));
            draw_label_tabular(
                gfx,
                family,
                &pct_txt,
                26.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F { left: right_l, top: batt_cy - 25.0, right, bottom: batt_cy + 8.0 },
                hex_color(if low { pal.warning } else { pal.ink }),
            );
            draw_label_tabular(
                gfx,
                family,
                &status,
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F { left: right_l, top: batt_cy + 8.0, right, bottom: batt_cy + 26.0 },
                hex_color(pal.muted),
            );
        }

        if let Some(top) = layout.top("devices", origin) {
            let header = draw_section_header(
                gfx, family, pal, prefs, "外设电量", HeaderSlot::Empty,
                HeaderSlot::IconAction {
                    icon: Icon::ArrowUpRight,
                    action: Some(PopupAction::OpenUrl("ms-settings:bluetooth")),
                },
                left, top, inner_w, hits,
            );
            devices::draw_devices(gfx, family, pal, power, prefs, x, top + header, cw, hits, page, expanded);
        }

        // Battery history on laptops, power draw on desktops.
        if let Some(y) = layout.top("watts", origin) {
            if info.no_battery() {
                let latest = power.watt_history.back();
                let src_lbl = latest.map_or("实时功率", |s| s.source_label());
                let cur_w_text = latest.map_or_else(|| "—".into(), |s| format!("{:.1} W", s.total_w));
                draw_section_header(
                    gfx,
                    family,
                    pal,
                    prefs,
                    &format!("{src_lbl} · {cur_w_text}"),
                    HeaderSlot::Empty,
                    HeaderSlot::Empty,
                    left,
                    y,
                    inner_w,
                    hits,
                );
                let chart_rect = D2D_RECT_F { left, top: y + 28.0, right, bottom: y + 84.0 };
                draw_power_trend(gfx, family, pal, chart_rect, &power.watt_history, charts);
                let col_w = (inner_w - 12.0) * 0.5;
                let cpu_v = latest.and_then(|s| s.cpu_w).map_or("—".into(), |w| format!("{w:.1} W"));
                let gpu_v = latest.and_then(|s| s.gpu_w).map_or("—".into(), |w| format!("{w:.1} W"));
                draw_stat_dot(gfx, family, "CPU 功耗", &cpu_v, left, y + 90.0, col_w, hex_color(pal.chart_blue), pal);
                draw_stat_dot(gfx, family, "GPU 功耗", &gpu_v, right - col_w, y + 90.0, col_w, hex_color(pal.chart_amber), pal);
            } else {
                draw_section_header(
                    gfx,
                    family,
                    pal,
                    prefs,
                    "本机电量历史",
                    HeaderSlot::Empty,
                    HeaderSlot::Empty,
                    left,
                    y,
                    inner_w,
                    hits,
                );
                let chart_rect = D2D_RECT_F { left, top: y + 28.0, right, bottom: y + 92.0 };
                draw_battery_usage_history(gfx, family, pal, chart_rect, info, &power.level_history, charts);
            }
        }

        if let Some(mut top) = layout.top("capacity", origin) {
            draw_section_header(
                gfx,
                family,
                pal,
                prefs,
                "电源与功耗",
                HeaderSlot::Empty,
                HeaderSlot::Empty,
                left,
                top,
                inner_w,
                hits,
            );
            top += 26.0;
            draw_pair_row(gfx, family, "供电来源", info.supply_text(), left, top, inner_w, hex_color(pal.muted), hex_color(pal.ink), true);
            top += 20.0;
            let (status_lbl, detail) = if info.runtime().is_some() {
                ("预计续航", status.as_str())
            } else if matches!(state, BatteryState::Charging | BatteryState::Full) {
                ("充电状态", state.label())
            } else {
                ("电池状态", state.label())
            };
            draw_pair_row(gfx, family, status_lbl, detail, left, top, inner_w, hex_color(pal.muted), hex_color(pal.ink), true);
            top += 20.0;
            if info.saver == 1 && info.ac_line == 0 {
                draw_pair_row(gfx, family, "节电模式", "已开启", left, top, inner_w, hex_color(pal.muted), hex_color(pal.warning), true);
                top += 20.0;
            }

            for (label, watts) in component_power_rows(power) {
                draw_pair_row(gfx, family, label, &format!("{watts:.1} W"), left, top, inner_w,
                    hex_color(pal.muted), hex_color(pal.ink), true);
                top += 20.0;
            }

            if !info.no_battery() {
                let mut rows: Vec<(&'static str, String)> = Vec::new();
                if let Some(health) = info.health() {
                    rows.push(("健康度", format_percent(Some(health))));
                }
                if let Some(cycles) = info.cycle_count {
                    rows.push(("循环次数", cycles.to_string()));
                }
                if let Some(temp) = info.temperature_c {
                    rows.push(("温度", format!("{temp:.0}°C")));
                }
                if let Some(rem) = info.remaining_mwh {
                    rows.push(("当前电量", format!("{:.1} Wh", rem as f64 / 1000.0)));
                }
                if let Some(mw) = info.rate_mw {
                    rows.push(("电池功率", format!("{:.2} W", mw as f64 / 1000.0)));
                }
                if let Some(ma) = info.current_ma() {
                    rows.push(("电流", format!("{ma} mA")));
                }
                if let Some(mv) = info.voltage_mv {
                    rows.push(("电压", format!("{:.2} V", mv as f64 / 1000.0)));
                }
                let has_bar = info.full_mwh.is_some() && info.design_mwh.is_some_and(|d| d > 0);
                if has_bar || !rows.is_empty() {
                    top += 10.0;
                    draw_section_header(
                        gfx,
                        family,
                        pal,
                        prefs,
                        "本机电池",
                        HeaderSlot::Empty,
                        HeaderSlot::Empty,
                        left,
                        top,
                        inner_w,
                        hits,
                    );
                    top += 26.0;
                    if let (Some(full), Some(des)) = (info.full_mwh, info.design_mwh.filter(|&d| d > 0)) {
                        let col_h = (inner_w - 8.0) * 0.5;
                        draw_label(
                            gfx, family, "满充容量", 10.5, DWRITE_FONT_WEIGHT_NORMAL,
                            DWRITE_TEXT_ALIGNMENT_LEADING,
                            D2D_RECT_F { left, top, right: left + col_h, bottom: top + 14.0 },
                            hex_color(pal.muted),
                        );
                        draw_label(
                            gfx, family, "设计容量", 10.5, DWRITE_FONT_WEIGHT_NORMAL,
                            DWRITE_TEXT_ALIGNMENT_TRAILING,
                            D2D_RECT_F { left: right - col_h, top, right, bottom: top + 14.0 },
                            hex_color(pal.muted),
                        );
                        draw_label_tabular(
                            gfx, family, &format!("{:.1} Wh", full as f64 / 1000.0), 12.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING,
                            D2D_RECT_F { left, top: top + 14.0, right: left + col_h, bottom: top + 32.0 },
                            hex_color(pal.ink),
                        );
                        draw_label_tabular(
                            gfx, family, &format!("{:.1} Wh", des as f64 / 1000.0), 12.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING,
                            D2D_RECT_F { left: right - col_h, top: top + 14.0, right, bottom: top + 32.0 },
                            hex_color(pal.ink),
                        );
                        let health_frac = (full.max(0) as f32 / des as f32).clamp(0.0, 1.0);
                        draw_segmented_bar(
                            gfx,
                            D2D_RECT_F { left, top: top + 35.0, right, bottom: top + 41.0 },
                            hex_color(pal.track),
                            &[(health_frac, hex_color(pal.success))],
                        );
                        top += 48.0;
                    }
                    for (k, v) in &rows {
                        draw_pair_row(
                            gfx, family, k, v, left, top, inner_w,
                            hex_color(pal.muted), hex_color(pal.ink), true,
                        );
                        top += 20.0;
                    }
                }
            }
        }
    } else {
        devices::draw_devices(gfx, family, pal, power, prefs, x, y, cw, hits, page, expanded);
    }
}

/// macOS Stats-style green vertical battery level bar chart (0–100%).
#[allow(clippy::too_many_arguments)]
fn draw_battery_usage_history(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    info: &crate::power::PowerInfo,
    history: &std::collections::VecDeque<(chrono::DateTime<chrono::Local>, u8, BatteryState)>,
    charts: &mut ChartInput<'_>,
) {
    let mut bars = sample_bars(crate::power::LEVEL_HISTORY_LEN, history.iter().map(|(time, pct, _)| {
        (time.timestamp_millis(), Some(f64::from(*pct)), None)
    }));
    if history.is_empty() {
        bars.last_mut().unwrap().first = info.level().map(f64::from);
    }
    draw_bar_history(
        gfx,
        family,
        pal,
        rect,
        &bars,
        100.0,
        hex_color(pal.success),
        hex_color(pal.chart_mint),
        |bar| {
            let pct = format_percent_precise(bar.first);
            let Some((time, _, state)) = history.get(bar.range.start) else {
                return format!("当前 · {pct}");
            };
            format!("{} · {pct} · {}", time.format("%H:%M"), state.label())
        },
        charts,
        false,
    );
}


#[allow(clippy::too_many_arguments)]
fn draw_monitor_detail(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    monitor: &MonitorModule,
    prefs: &Prefs,
    key: &str,
    x: f32,
    y: f32,
    cw: f32,
    layout: &BodyLayout,
    history_menu_open: bool,
    hits: &mut Vec<PopupHit>,
    charts: &mut ChartInput<'_>,
) {
    let Some(snap) = &monitor.latest else {
        draw_card(
            gfx,
            pal,
            D2D_RECT_F {
                left: x,
                top: y,
                right: x + cw,
                bottom: y + layout.height - 12.0,
            },
        );
        draw_label(
            gfx,
            family,
            "正在采集系统数据…",
            12.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            D2D_RECT_F {
                left: x,
                top: y,
                right: x + cw,
                bottom: y + layout.height - 12.0,
            },
            hex_color(pal.muted),
        );
        return;
    };

    if key == "system:DISK" {
        for id in ["trend", "disks", "volumes"] {
            if let Some(top) = layout.top(id, y) {
                disks::draw(gfx, family, pal, monitor, prefs, id, x, top, cw, history_menu_open, hits, charts);
            }
        }
        return;
    }
    let style = prefs.style_for(key);
    let data_color = |automatic: &'static str| {
        if crate::theme::system_high_contrast() {
            hex_color(pal.ink)
        } else {
            checked_mark(hex_color(style.color(automatic)), pal.card, pal.ink)
        }
    };
    let period = prefs.period_seconds(key);
    let query = monitor.series_for_window(period, prefs.interval.max(1) as u64);
    let axis_start_text = history_period_spec(query.window_secs).axis_start;
    let fixed_scale = prefs.fixed_scale.iter().any(|k| k == key);
    let percent_ceiling = |peak: Option<f64>| {
        if fixed_scale { 100.0 } else { ((peak.unwrap_or(0.0) / 10.0).ceil() * 10.0).clamp(10.0, 100.0) }
    };

    let left = x + 2.0;
    let right = x + cw - 2.0;
    let inner_w = (right - left).max(1.0);

    match key {
        "system:CPU" => {
            let peak = observed_peak(query.points.iter().filter_map(|p| p.cpu_peak()));
            let user_color = data_color(pal.chart_blue);
            let kern_color = hex_color(pal.chart_pink);
            let compact = inner_w < 252.0 * gfx.ui_font_scale;

            // Hero Overview: Multi-segment Ring (User + System) + 3 Stacked KPIs
            let ring_d = if compact { 84.0 } else { 104.0 };
            let (ring_cx, kpi_left) = hero_split(left, right, ring_d);
            let ring_cy = y + RING_OVERVIEW_H * 0.5;
            let ring_segs = snap.cpu.map_or_else(Vec::new, |_| {
                vec![
                    ((snap.user / 100.0) as f32, user_color),
                    ((snap.kernel / 100.0) as f32, kern_color),
                ]
            });
            draw_hero_ring(
                gfx,
                family,
                pal,
                ring_cx,
                ring_cy,
                ring_d,
                10.5,
                &ring_segs,
                &format_percent(snap.cpu),
                "总占用",
            );

            let (kpi1_val, kpi1_cap, kpi1_ink) = match (snap.cpu_temp_c, snap.cpu_power_w) {
                (Some(t), Some(w)) => {
                    let ink = if t >= 78.0 { Some(pal.danger) } else if t >= 58.0 { Some(pal.warning) } else { None };
                    (format!("{t:.0}°C · {w:.1} W"), "温度与封装功耗", ink)
                }
                (Some(t), None) => {
                    let ink = if t >= 78.0 { Some(pal.danger) } else if t >= 58.0 { Some(pal.warning) } else { None };
                    (format!("{t:.0}°C"), "系统温度", ink)
                }
                (None, Some(w)) => (format!("{w:.1} W"), "CPU 封装功耗", None),
                (None, None) => (format_percent_precise(peak), "周期峰值", None),
            };
            let freq_val = snap
                .frequency_mhz
                .filter(|&f| f > 0.0)
                .map_or_else(|| "—".into(), |f| format!("{:.2} GHz", f / 1000.0));
            let uptime_val = format_uptime(WindowsStats::uptime_duration().as_secs());
            let kpis = [
                HeroKpi {
                    value: kpi1_val,
                    caption: kpi1_cap,
                    accent: hex_color(kpi1_ink.unwrap_or(pal.muted)),
                    value_ink: kpi1_ink,
                },
                HeroKpi {
                    value: freq_val,
                    caption: "当前主频",
                    accent: hex_color(pal.muted),
                    value_ink: None,
                },
                HeroKpi {
                    value: uptime_val,
                    caption: "已开机时间",
                    accent: hex_color(pal.muted),
                    value_ink: None,
                },
            ];
            draw_hero_kpi_stack(
                gfx,
                family,
                pal,
                D2D_RECT_F {
                    left: kpi_left,
                    top: y + 8.0,
                    right,
                    bottom: y + RING_OVERVIEW_H - 8.0,
                },
                &kpis,
            );

            let plot = draw_history_header(gfx, family, pal, prefs, key, "负载历史",
                left, y + RING_TREND_TOP, right, history_menu_open, hits);

            let bars = timed_bars(&query, |points| (
                mean(points.iter().filter_map(HistoryPoint::user_avg)),
                mean(points.iter().filter_map(HistoryPoint::kernel_avg)),
            ));
            draw_bar_history(
                gfx,
                family,
                pal,
                plot,
                &bars,
                percent_ceiling(peak),
                user_color,
                kern_color,
                |bar| {
                    let avg = bar.first.unwrap_or_default() + bar.second.unwrap_or_default();
                    let peak = observed_peak(query.points[bar.range.clone()].iter().filter_map(HistoryPoint::cpu_peak));
                    let note = peak_note(&query, peak, avg, 2.0);
                    format!("{} · 程序 {} · 系统 {}{note}", bar.time(&query, "均值"),
                        format_percent_precise(bar.first), format_percent_precise(bar.second))
                },
                charts,
                true,
            );
            draw_history_axis(gfx, family, pal, plot, axis_start_text,
                &format!("峰值 {}", format_percent_precise(peak)));

            let legend_y = y + RING_TREND_TOP + TREND_HEIGHT;
            let idle = snap.cpu.map(|c| (100.0 - c).max(0.0));
            if compact {
                let half = (inner_w - 10.0) * 0.5;
                draw_stat_dot(
                    gfx,
                    family,
                    "程序",
                    &format_percent_precise(snap.cpu.map(|_| snap.user)),
                    left,
                    legend_y,
                    half,
                    user_color,
                    pal,
                );
                draw_stat_dot(
                    gfx,
                    family,
                    "系统",
                    &format_percent_precise(snap.cpu.map(|_| snap.kernel)),
                    left + half + 10.0,
                    legend_y,
                    half,
                    kern_color,
                    pal,
                );
            } else {
                let third = (inner_w - 16.0) / 3.0;
                draw_stat_dot(
                    gfx,
                    family,
                    "程序",
                    &format_percent_precise(snap.cpu.map(|_| snap.user)),
                    left,
                    legend_y,
                    third,
                    user_color,
                    pal,
                );
                draw_stat_dot(
                    gfx,
                    family,
                    "系统",
                    &format_percent_precise(snap.cpu.map(|_| snap.kernel)),
                    left + third + 8.0,
                    legend_y,
                    third,
                    kern_color,
                    pal,
                );
                draw_stat_swatch(
                    gfx,
                    family,
                    "空闲",
                    &format_percent_precise(idle),
                    left + (third + 8.0) * 2.0,
                    legend_y,
                    third,
                    hex_color(pal.track),
                    Some(hex_color(pal.muted)),
                    pal,
                );
            }

            if let Some(y) = layout.top("cores", y) {
                // Section 2: Categorized Core Load Vertical Bars (P-Core / E-Core)
                let cores = aggregate_cores(snap, monitor.core_topology());
                let mut by_class: BTreeMap<u8, Vec<f64>> = BTreeMap::new();
                for &(_, cls, load) in &cores {
                    by_class.entry(cls).or_default().push(load);
                }
                let max_class = by_class.keys().copied().max().unwrap_or(0);
                let hybrid = by_class.len() > 1;
                draw_section_header(
                    gfx,
                    family,
                    pal,
                    prefs,
                    "核心负载",
                    HeaderSlot::Empty,
                    HeaderSlot::Empty,
                    left,
                    y,
                    inner_w,
                    hits,
                );
                if cores.is_empty() {
                    draw_label(
                        gfx,
                        family,
                        "正在读取核心负载…",
                        12.0,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                        D2D_RECT_F {
                            left,
                            top: y + 28.0,
                            right,
                            bottom: y + 66.0,
                        },
                        hex_color(pal.muted),
                    );
                } else {
                    let n = cores.len() as f32;
                    let group_sep = if hybrid { (inner_w / n * 0.65).min(6.0) } else { 0.0 };
                    let used = group_sep * by_class.len().saturating_sub(1) as f32;
                    let bw = (inner_w - used).max(0.0) / (n + (n - 1.0) / 3.0);
                    let gap = bw / 3.0;
                    let top_y = y + 30.0;
                    let bar_h = 38.0;
                    let mut cur_x = left;
                    let mut prev_cls: Option<u8> = None;
                    let p_core_col = data_color(pal.chart_blue);
                    let e_core_col = hex_color(pal.chart_coral);
                    for &(_, cls, load) in &cores {
                        if let Some(pc) = prev_cls {
                            if pc != cls {
                                cur_x += group_sep;
                            }
                        }
                        prev_cls = Some(cls);
                        let track_rect = D2D_RECT_F {
                            left: cur_x,
                            top: top_y,
                            right: cur_x + bw,
                            bottom: top_y + bar_h,
                        };
                        let fraction = (load as f32 / 100.0).clamp(0.0, 1.0);
                        let fh = bar_h * fraction;
                        let col = if !hybrid || cls == max_class { p_core_col } else { e_core_col };
                        let rad = 2.5f32.min(bw * 0.5);
                        if let Ok(tb) = gfx.brush(hex_with_alpha(pal.track, 0.72)) {
                            unsafe {
                                gfx.dc_target
                                    .FillRoundedRectangle(&round_rect(track_rect, rad), &tb);
                            }
                        }
                        if fh >= 1.5 {
                            if let Ok(fb) = gfx.brush(col) {
                                unsafe {
                                    gfx.dc_target.FillRoundedRectangle(
                                        &round_rect(
                                            D2D_RECT_F {
                                                left: cur_x,
                                                top: top_y + bar_h - fh,
                                                right: cur_x + bw,
                                                bottom: top_y + bar_h,
                                            },
                                            rad.min(fh * 0.5),
                                        ),
                                        &fb,
                                    );
                                }
                            }
                        }
                        cur_x += bw + gap;
                    }
                }
                let mut gy = y + 74.0;
                let p_core_col = data_color(pal.chart_blue);
                let e_core_col = hex_color(pal.chart_coral);
                for (&cls, loads) in by_class.iter().rev() {
                    let fast = cls == max_class;
                    let avg = loads.iter().sum::<f64>() / loads.len().max(1) as f64;
                    let lbl = if !hybrid {
                        format!("物理核心 × {}", loads.len())
                    } else if fast {
                        format!("性能核心 × {}", loads.len())
                    } else {
                        format!("能效核心 × {}", loads.len())
                    };
                    draw_stat_dot(
                        gfx,
                        family,
                        &lbl,
                        &format_percent_precise(Some(avg)),
                        left,
                        gy,
                        inner_w,
                        if !hybrid || fast { p_core_col } else { e_core_col },
                        pal,
                    );
                    gy += 22.0;
                }
            }
            if let Some(y) = layout.top("hardware", y) {
                // Section 4: Hardware Info Footer
                let model = monitor.processor_name();
                draw_section_header(
                    gfx,
                    family,
                    pal,
                    prefs,
                    "处理器信息",
                    HeaderSlot::Empty,
                    HeaderSlot::Empty,
                    left,
                    y,
                    inner_w,
                    hits,
                );
                let model_rect = D2D_RECT_F {
                    left: left - 6.0,
                    top: y + 26.0,
                    right: right + 2.0,
                    bottom: y + 26.0 + button::HEIGHT,
                };
                draw_model_name(gfx, family, pal, model, model_rect, hits);
                let (extra_lbl, extra_val) = match (snap.cpu_temp_c, snap.cpu_power_w) {
                    (Some(_), Some(_)) => ("周期峰值", format_percent_precise(peak)),
                    (Some(t), None) => ("系统温度", format!("{t:.0}°C")),
                    (None, Some(w)) => ("封装功耗", format!("{w:.1} W")),
                    (None, None) => ("传感器", "系统未提供数据".into()),
                };
                draw_pair_row(
                    gfx,
                    family,
                    extra_lbl,
                    &extra_val,
                    left,
                    y + 56.0,
                    inner_w,
                    hex_color(pal.muted),
                    hex_color(pal.ink),
                    false,
                );
            }
        }
        "system:MEM" => {
            let mem_pct = snap.memory_percent();
            let commit_pct = match (snap.committed, snap.commit_limit) {
                (Some(c), Some(l)) if l > 0.0 => Some((c * 100.0 / l).clamp(0.0, 100.0)),
                _ => None,
            };
            let compact = inner_w < 252.0 * gfx.ui_font_scale;
            let bytes = |value: Option<f64>| value.map_or_else(|| "—".into(), |v| format_bytes(v, compact));
            let total_str = bytes(mem_pct.map(|_| snap.total_memory));
            let track = hex_color(pal.track);
            let used_col = bar_mark(data_color(pal.chart_purple), track);
            let commit_col = bar_mark(hex_color(pal.chart_blue), track);
            let used_frac = mem_pct.unwrap_or_default() as f32 / 100.0;

            // Commit has its own limit and is not a slice of physical RAM.
            let ring_d = if compact { 84.0 } else { 104.0 };
            let (ring_cx, kpi_left) = hero_split(left, right, ring_d);
            let ring_cy = y + RING_OVERVIEW_H * 0.5;
            draw_hero_ring(
                gfx,
                family,
                pal,
                ring_cx,
                ring_cy,
                ring_d,
                10.5,
                &[(used_frac, used_col)],
                &format_percent(mem_pct),
                &format!("共 {total_str}"),
            );
            let commit_kpi = match (commit_pct, snap.committed) {
                (Some(p), Some(c)) => format!("{} · {}", format_percent(Some(p)), format_bytes(c, compact)),
                _ => "—".into(),
            };
            let kpis = [
                HeroKpi {
                    value: bytes(mem_pct.map(|_| snap.memory)),
                    caption: "物理内存已用",
                    accent: used_col,
                    value_ink: None,
                },
                HeroKpi {
                    value: bytes(mem_pct.map(|_| (snap.total_memory - snap.memory).max(0.0))),
                    caption: "立即可用",
                    accent: hex_color(pal.muted),
                    value_ink: None,
                },
                HeroKpi {
                    value: commit_kpi,
                    caption: "已提交内存",
                    accent: commit_col,
                    value_ink: None,
                },
            ];
            draw_hero_kpi_stack(
                gfx,
                family,
                pal,
                D2D_RECT_F {
                    left: kpi_left,
                    top: y + 8.0,
                    right,
                    bottom: y + RING_OVERVIEW_H - 8.0,
                },
                &kpis,
            );

            // Categorized Memory Composition Bar (standalone reorderable section)
            if let Some(y) = layout.top("composition", y) {
                draw_section_header(
                    gfx,
                    family,
                    pal,
                    prefs,
                    "内存构成",
                    HeaderSlot::Empty,
                    HeaderSlot::Empty,
                    left,
                    y,
                    inner_w,
                    hits,
                );
                let pool_col = bar_mark(hex_color(pal.chart_pink), track);
                let pool = snap.nonpaged.filter(|v| (0.0..=snap.memory).contains(v));
                let other = mem_pct.map(|_| snap.memory - pool.unwrap_or_default());
                if let Some(other) = other {
                    let other_frac = (other / snap.total_memory) as f32;
                    draw_segmented_bar_styled(
                        gfx,
                        D2D_RECT_F {
                            left,
                            top: y + 30.0,
                            right,
                            bottom: y + 40.0,
                        },
                        track,
                        hex_color(chrome::surface(pal)),
                        &[(other_frac, used_col), (used_frac - other_frac, pool_col)],
                    );
                }
                let half = (inner_w - 12.0) * 0.5;
                let second = left + half + 12.0;
                draw_stat_dot(
                    gfx,
                    family,
                    if pool.is_none() { "已用" } else if compact { "其他" } else { "其他已用" },
                    &bytes(other),
                    left,
                    y + 48.0,
                    half,
                    used_col,
                    pal,
                );
                draw_stat_dot(
                    gfx,
                    family,
                    if compact { "非分页" } else { "非分页池" },
                    &bytes(pool),
                    second,
                    y + 48.0,
                    half,
                    pool_col,
                    pal,
                );
                draw_stat_swatch(
                    gfx,
                    family,
                    if compact { "缓存" } else { "系统缓存" },
                    &bytes(snap.cache),
                    left,
                    y + 72.0,
                    half,
                    hex_color(chrome::surface(pal)),
                    Some(hex_color(pal.muted)),
                    pal,
                );
                draw_stat_swatch(
                    gfx,
                    family,
                    if compact { "可用" } else { "可用余量" },
                    &bytes(mem_pct.map(|_| (snap.total_memory - snap.memory).max(0.0))),
                    second,
                    y + 72.0,
                    half,
                    track,
                    Some(hex_color(pal.muted)),
                    pal,
                );
            }

            if let Some(y) = layout.top("commit", y) {
                draw_section_header(
                    gfx,
                    family,
                    pal,
                    prefs,
                    if compact { "已提交" } else { "已提交内存" },
                    HeaderSlot::Empty,
                    HeaderSlot::Empty,
                    left,
                    y,
                    inner_w,
                    hits,
                );
                if let Some(pct) = commit_pct {
                    draw_segmented_bar(
                        gfx,
                        D2D_RECT_F {
                            left,
                            top: y + 30.0,
                            right,
                            bottom: y + 38.0,
                        },
                        track,
                        &[(pct as f32 / 100.0, commit_col)],
                    );
                }
                let comm_used = match (snap.committed, snap.commit_limit) {
                    (Some(c), Some(l)) => format!(
                        "{} · {} / {}",
                        format_percent(commit_pct),
                        format_bytes(c, compact),
                        format_bytes(l, compact)
                    ),
                    _ => "—".into(),
                };
                let comm_avail = match (snap.committed, snap.commit_limit) {
                    (Some(c), Some(l)) if compact => format!("余 {}", format_bytes((l - c).max(0.0), true)),
                    (Some(c), Some(l)) => format!("剩余 {}", format_bytes((l - c).max(0.0), false)),
                    _ => "—".into(),
                };
                draw_pair_row(
                    gfx,
                    family,
                    &comm_used,
                    &comm_avail,
                    left,
                    y + 44.0,
                    inner_w,
                    hex_color(pal.ink),
                    hex_color(pal.muted),
                    false,
                );
            }
            if let Some(y) = layout.top("trend", y) {
                let bars = timed_bars(&query, |points| (mean(points.iter().filter_map(HistoryPoint::mem_pct_avg)), None));
                let mem_peak = observed_peak(query.points.iter().filter_map(HistoryPoint::mem_pct_peak));
                let y_max = percent_ceiling(mem_peak);
                let plot = draw_history_header(gfx, family, pal, prefs, key, "占用历史",
                    left, y, right, history_menu_open, hits);
                draw_bar_history(
                    gfx,
                    family,
                    pal,
                    plot,
                    &bars,
                    y_max,
                    used_col,
                    used_col,
                    |bar| {
                        let points = &query.points[bar.range.clone()];
                        let bytes = mean(points.iter().filter_map(|p| p.mem_bytes));
                        let pct = format_percent_precise(bar.first);
                        let reading = bytes.map(|v| format!("{} ({pct})", format_bytes(v, false))).unwrap_or(pct);
                        let peak = observed_peak(points.iter().filter_map(HistoryPoint::mem_pct_peak));
                        let note = peak_note(&query, peak, bar.first.unwrap_or_default(), 1.0);
                        format!("{} · 内存 {reading}{note}", bar.time(&query, "均值"))
                    },
                    charts,
                    false,
                );
                draw_history_axis(gfx, family, pal, plot, axis_start_text,
                    &format!("峰值 {} · 0%–{y_max:.0}%", format_percent_precise(mem_peak)));
            }
        }
        "system:GPU" => {
            let gpu_idx = monitor.active_gpu.min(snap.gpus.len().saturating_sub(1));
            let active_gpu = snap.gpu_at(gpu_idx);
            let gpu_load = active_gpu.map(|g| g.load).unwrap_or(snap.gpu);
            let gpu_temp = active_gpu.map_or(snap.gpu_temp_c, |g| g.temp_c);
            let gpu_power = active_gpu.map_or(snap.gpu_power_w, |g| g.power_w);
            let memory = GpuMemory::for_adapter(snap, gpu_idx);
            let gpu_engines = active_gpu.map(|g| &g.engines).unwrap_or(&snap.engines);
            let gpu_model = active_gpu
                .map(|g| g.name.as_str())
                .or_else(|| monitor.gpu_name())
                .unwrap_or("显卡");

            let luid = active_gpu.map(|g| g.luid.as_str());
            let bars = timed_bars(&query, |points| (mean(points.iter().filter_map(|p| p.gpu_readings(luid).0)), None));
            let peak = observed_peak(query.points.iter().filter_map(|p| p.gpu_readings(luid).1));

            let compact = inner_w < 252.0 * gfx.ui_font_scale;
            let gpu_col = data_color(pal.chart_amber);

            let engines = format_gpu_engines(gpu_engines);
            let mut kpis = Vec::with_capacity(3);
            if let Some(t) = gpu_temp {
                let ink = if t >= 78.0 { Some(pal.danger) } else if t >= 58.0 { Some(pal.warning) } else { None };
                kpis.push(HeroKpi {
                    value: format!("{t:.0}°C"), caption: "核心温度",
                    accent: hex_color(ink.unwrap_or(pal.muted)), value_ink: ink,
                });
            }
            if let Some(w) = gpu_power {
                kpis.push(HeroKpi {
                    value: format!("{w:.1} W"), caption: "实时功耗",
                    accent: hex_color(pal.muted), value_ink: None,
                });
            }
            if let Some(used) = memory.dedicated {
                let mut value = format_bytes(used, compact);
                if let Some(total) = memory.total {
                    value.push_str(&format!(" / {}", format_bytes(total, compact)));
                }
                kpis.push(HeroKpi { value, caption: "专用显存", accent: gpu_col, value_ink: None });
            }
            if let Some(shared) = memory.shared.filter(|_| kpis.len() < 3) {
                kpis.push(HeroKpi {
                    value: format_bytes(shared, compact), caption: "共享显存",
                    accent: hex_color(pal.chart_purple), value_ink: None,
                });
            }
            if let Some((engine, _, load)) = engines.first().filter(|_| kpis.len() < 3) {
                kpis.push(HeroKpi {
                    value: format_percent_precise(Some(*load)), caption: engine,
                    accent: hex_color(pal.muted), value_ink: None,
                });
            }
            if let Some(value) = peak.filter(|_| kpis.len() < 3) {
                kpis.push(HeroKpi {
                    value: format_percent_precise(Some(value)), caption: "周期峰值",
                    accent: gpu_col, value_ink: None,
                });
            }
            let ring_d = if compact { 84.0 } else { 104.0 };
            let (ring_cx, kpi_left) = hero_split(left, right, ring_d);
            let ring_cx = if kpis.is_empty() { (left + right) * 0.5 } else { ring_cx };
            let ring_cy = y + RING_OVERVIEW_H * 0.5;
            let segs = gpu_load.map_or_else(Vec::new, |v| vec![((v / 100.0) as f32, gpu_col)]);
            draw_hero_ring(
                gfx,
                family,
                pal,
                ring_cx,
                ring_cy,
                ring_d,
                10.5,
                &segs,
                &format_percent(gpu_load),
                "GPU 负载",
            );
            draw_hero_kpi_stack(
                gfx,
                family,
                pal,
                D2D_RECT_F {
                    left: kpi_left,
                    top: y + 8.0,
                    right,
                    bottom: y + RING_OVERVIEW_H - 8.0,
                },
                &kpis,
            );

            let plot = draw_history_header(gfx, family, pal, prefs, key, "负载历史",
                left, y + RING_TREND_TOP, right, history_menu_open, hits);
            draw_bar_history(
                gfx,
                family,
                pal,
                plot,
                &bars,
                percent_ceiling(peak),
                gpu_col,
                gpu_col,
                |bar| {
                    let points = &query.points[bar.range.clone()];
                    let temp = mean(points.iter().filter_map(|p| p.gpu_readings(luid).2));
                    let temp = temp.map(|t| format!(" · {t:.0}°C")).unwrap_or_default();
                    let peak = observed_peak(points.iter().filter_map(|p| p.gpu_readings(luid).1));
                    let note = peak_note(&query, peak, bar.first.unwrap_or_default(), 2.0);
                    format!("{} · GPU {}{temp}{note}", bar.time(&query, "均值"),
                        format_percent_precise(bar.first))
                },
                charts,
                false,
            );
            draw_history_axis(gfx, family, pal, plot, axis_start_text,
                &format!("峰值 {}", format_percent_precise(peak)));

            if let Some(y) = layout.top("vram", y) {
                let shared_col = hex_color(pal.chart_purple);
                let bar = memory.proportions();
                let title = if bar.is_some() && memory.total.is_none() { "显存分布" } else { "显存使用" };
                draw_section_header(
                    gfx,
                    family,
                    pal,
                    prefs,
                    title,
                    HeaderSlot::Empty,
                    HeaderSlot::Empty,
                    left,
                    y,
                    inner_w,
                    hits,
                );
                let mut row_y = y + 28.0;
                if let Some((dedicated, shared)) = bar {
                    draw_segmented_bar_styled(
                        gfx,
                        D2D_RECT_F { left, top: y + 30.0, right, bottom: y + 39.0 },
                        hex_color(pal.track),
                        hex_color(chrome::surface(pal)),
                        &[(dedicated, gpu_col), (shared, shared_col)],
                    );
                    row_y += GPU_VRAM_BAR_HEIGHT;
                }
                let both = memory.dedicated.is_some() && memory.shared.is_some();
                let width = if both { (inner_w - 12.0) * 0.5 } else { inner_w };
                if let Some(used) = memory.dedicated {
                    draw_stat_dot(gfx, family, if both && compact { "专用" } else { "专用显存" },
                        &format_bytes(used, compact), left, row_y, width, gpu_col, pal);
                }
                if let Some(shared) = memory.shared {
                    draw_stat_dot(gfx, family, if both && compact { "共享" } else { "共享显存" },
                        &format_bytes(shared, compact), right - width, row_y, width, shared_col, pal);
                }
            }

            if let Some(y) = layout.top("engines", y) {
                draw_section_header(
                    gfx,
                    family,
                    pal,
                    prefs,
                    "图形引擎",
                    HeaderSlot::Empty,
                    HeaderSlot::Empty,
                    left,
                    y,
                    inner_w,
                    hits,
                );
                if engines.is_empty() {
                    draw_label(
                        gfx,
                        family,
                        "暂无数据",
                        12.0,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                        D2D_RECT_F {
                            left,
                            top: y + 28.0,
                            right,
                            bottom: y + 52.0,
                        },
                        hex_color(pal.muted),
                    );
                } else {
                    for (i, (label, col_kind, val)) in engines.iter().enumerate() {
                        let ey = y + 28.0 + i as f32 * 24.0;
                        let col = match col_kind {
                            0 => pal.chart_blue,
                            1 => pal.chart_purple,
                            2 => pal.chart_mint,
                            3 => pal.chart_coral,
                            4 => pal.chart_pink,
                            _ => pal.chart_amber,
                        };
                        chart_dot(gfx, D2D_POINT_2F { x: left + 3.5, y: ey + 10.0 }, 3.0, hex_color(col));
                        draw_label(
                            gfx,
                            family,
                            label,
                            12.0,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            DWRITE_TEXT_ALIGNMENT_LEADING,
                            D2D_RECT_F {
                                left: left + 11.0,
                                top: ey,
                                right: left + 92.0,
                                bottom: ey + 20.0,
                            },
                            hex_color(if *val >= 0.5 { pal.ink } else { pal.muted }),
                        );
                        let bar_l = left + 96.0;
                        let bar_r = right - 48.0;
                        draw_inline_bar(
                            gfx,
                            pal,
                            D2D_RECT_F {
                                left: bar_l,
                                top: ey + 6.5,
                                right: bar_r,
                                bottom: ey + 13.5,
                            },
                            (*val as f32 / 100.0).clamp(0.0, 1.0),
                            hex_color(col),
                        );
                        draw_label_tabular(
                            gfx,
                            family,
                            &format_percent_precise(Some(*val)),
                            12.0,
                            if *val >= 0.5 {
                                DWRITE_FONT_WEIGHT_SEMI_BOLD
                            } else {
                                DWRITE_FONT_WEIGHT_NORMAL
                            },
                            DWRITE_TEXT_ALIGNMENT_TRAILING,
                            D2D_RECT_F {
                                left: bar_r + 4.0,
                                top: ey,
                                right,
                                bottom: ey + 20.0,
                            },
                            hex_color(if *val >= 0.5 { pal.ink } else { pal.muted }),
                        );
                    }
                }
            }

            if let Some(y) = layout.top("hardware", y) {
                draw_section_header(
                    gfx,
                    family,
                    pal,
                    prefs,
                    "显卡信息",
                    HeaderSlot::Empty,
                    HeaderSlot::Empty,
                    left,
                    y,
                    inner_w,
                    hits,
                );
                let model_rect = D2D_RECT_F {
                    left: left - 6.0,
                    top: y + 26.0,
                    right: right + 2.0,
                    bottom: y + 26.0 + button::HEIGHT,
                };
                draw_model_name(gfx, family, pal, gpu_model, model_rect, hits);
            }
        }
        _ => {
            // Network Popup: Hero Dual Speed + iStat Bidirectional Mirrored Bars
            let include_virtual = prefs.network_all_interfaces;
            let bars = throughput_bars(&query, |p| p.network_peaks(include_virtual));
            let up_peak = observed_peak(bars.iter().filter_map(|bar| bar.first));
            let down_peak = observed_peak(bars.iter().filter_map(|bar| bar.second));

            let compact = inner_w < 244.0 * gfx.ui_font_scale;
            let fmt_spd = if compact { format_speed_compact } else { format_speed };
            let up_col = hex_color(pal.chart_pink);
            let dn_col = hex_color(pal.chart_blue);
            draw_dual_speed_hero(
                gfx,
                family,
                pal,
                D2D_RECT_F {
                    left,
                    top: y,
                    right,
                    bottom: y + 50.0,
                },
                "↑ 上传",
                &fmt_spd(Some(snap.effective_net_up(include_virtual))),
                up_col,
                "↓ 下载",
                &fmt_spd(Some(snap.effective_net_down(include_virtual))),
                dn_col,
            );

            let plot = draw_history_header(gfx, family, pal, prefs, key, "速率峰值",
                left, y + 56.0, right, history_menu_open, hits);

            draw_mirrored_bar_history(
                gfx,
                family,
                pal,
                plot,
                &bars,
                up_peak.unwrap_or_default(),
                down_peak.unwrap_or_default(),
                up_col,
                dn_col,
                |bar| format!("{} · ↑ {} · ↓ {}", bar.time(&query, "峰值"),
                    fmt_spd(bar.first), fmt_spd(bar.second)),
                charts,
            );
            draw_history_axis(gfx, family, pal, plot, axis_start_text,
                &format!("↑{} · ↓{}", format_speed_compact(up_peak), format_speed_compact(down_peak)));

            for id in ["interfaces", "quality"] {
                if let Some(top) = layout.top(id, y) {
                    network::draw(gfx, family, pal, monitor, prefs, id, x, top, cw, hits);
                }
            }
            if let Some(y) = layout.top("totals", y) {
                let (recv, sent) = snap.effective_net_totals(include_virtual);
                draw_section_header(
                    gfx,
                    family,
                    pal,
                    prefs,
                    "累计流量",
                    HeaderSlot::Empty,
                    HeaderSlot::Empty,
                    left,
                    y,
                    inner_w,
                    hits,
                );
                let sum = (sent + recv).max(1.0);
                draw_segmented_bar_styled(
                    gfx,
                    D2D_RECT_F {
                        left,
                        top: y + 28.0,
                        right,
                        bottom: y + 34.0,
                    },
                    hex_color(pal.track),
                    hex_color(chrome::surface(pal)),
                    &[((sent / sum) as f32, up_col), ((recv / sum) as f32, dn_col)],
                );
                let half = (inner_w - 12.0) * 0.5;
                let tot_compact = half < 124.0 * gfx.ui_font_scale;
                draw_stat_dot(
                    gfx,
                    family,
                    if tot_compact { "上传" } else { "累计上传" },
                    &format_bytes(sent, tot_compact),
                    left,
                    y + 38.0,
                    half,
                    up_col,
                    pal,
                );
                draw_stat_dot(
                    gfx,
                    family,
                    if tot_compact { "下载" } else { "累计下载" },
                    &format_bytes(recv, tot_compact),
                    left + half + 12.0,
                    y + 38.0,
                    half,
                    dn_col,
                    pal,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_process_table_card(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    prefs: &Prefs,
    monitor: &MonitorModule,
    key: &str,
    count: usize,
    x: f32,
    y: f32,
    cw: f32,
    hits: &mut Vec<PopupHit>,
) {
    let mode = match key { "system:MEM" => 1, "system:DISK" => 2, _ => 0 };
    let left = x + 2.0;
    let right = x + cw - 2.0;
    let inner_w = (right - left).max(1.0);
    let (head, bar_hex) = match mode {
        1 => ("内存占用排行", pal.chart_purple),
        2 => ("磁盘读写排行", pal.chart_coral),
        _ => ("CPU 占用排行", pal.chart_blue),
    };
    draw_section_header(
        gfx,
        family,
        pal,
        prefs,
        head,
        HeaderSlot::Empty,
        HeaderSlot::Empty,
        left,
        y,
        inner_w,
        hits,
    );
    if monitor.ranked_apps.is_empty() {
        draw_label(
            gfx,
            family,
            "正在统计程序占用…",
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            D2D_RECT_F {
                left,
                top: y + 28.0,
                right,
                bottom: y + 54.0,
            },
            hex_color(pal.muted),
        );
        return;
    }

    let visible: Vec<_> = monitor.ranked_apps.iter().take(count).collect();
    let max_val: f64 = match mode {
        1 => visible.iter().map(|a| a.memory_bytes as f64).fold(1.0, f64::max),
        2 => visible
            .iter()
            .map(|a| a.read_bps.unwrap_or(0.0) + a.write_bps.unwrap_or(0.0))
            .fold(1024.0, f64::max),
        _ => visible
            .iter()
            .filter_map(|a| a.cpu_pct)
            .fold(10.0, f64::max),
    };
    let bar_col = hex_color(chart_mark(bar_hex, pal));
    let show_bar = inner_w >= if mode == 2 { 278.0 } else { 236.0 } * gfx.ui_font_scale;
    let bar_w = if mode == 2 { 38.0 } else { 48.0 };

    // Pre-format all row values so the inline proportion bars share one vertical column.
    let rows: Vec<_> = visible
        .iter()
        .map(|app| {
            let (val, frac) = match mode {
                1 => (
                    format_bytes(app.memory_bytes as f64, false),
                    (app.memory_bytes as f64 / max_val) as f32,
                ),
                2 => {
                    let fmt_io = |bps: Option<f64>| match bps {
                        Some(v) if v >= 512.0 && cw < 245.0 * gfx.ui_font_scale => {
                            format!("{}/s", format_bytes(v, true))
                        }
                        Some(v) if v >= 512.0 => format_speed(Some(v)),
                        _ => "—".into(),
                    };
                    let io = app.read_bps.unwrap_or(0.0) + app.write_bps.unwrap_or(0.0);
                    (
                        format!("{} / {}", fmt_io(app.read_bps), fmt_io(app.write_bps)),
                        (io / max_val) as f32,
                    )
                }
                _ => (
                    app.cpu_pct.map_or("—".into(), |c| format!("{c:.1}%")),
                    (app.cpu_pct.unwrap_or(0.0) / max_val) as f32,
                ),
            };
            (*app, val, frac)
        })
        .collect();
    let max_val_w = rows
        .iter()
        .map(|(_, val, _)| measure_ui_text(gfx, family, val, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 20.0) + 4.0)
        .fold(0.0f32, f32::max);

    for (i, (app, val, frac)) in rows.iter().enumerate() {
        let top = y + 28.0 + i as f32 * PROCESS_ROW_H;
        let rect = D2D_RECT_F {
            left: x,
            top,
            right: x + cw,
            bottom: top + button::HEIGHT,
        };
        let inner = popup_action_row(
            gfx,
            pal,
            rect,
            Icon::ChevronRight,
            PopupAction::Process(app.pid, app.created, app.name.clone()),
            hits,
        );
        let ry = top + 5.0;
        let icon_rect = D2D_RECT_F {
            top: ry + 3.0,
            bottom: ry + 17.0,
            right: inner.left + 14.0,
            ..inner
        };
        if let Some(ref bgra) = app.icon_bgra {
            gfx.draw_bgra_icon(bgra, 16, 16, icon_rect);
        } else {
            draw_vector_icon(gfx, Icon::AppDefault, 13.0, icon_rect, hex_color(pal.muted));
        }

        let text_left = inner.left + 20.0;
        if show_bar {
            let val_w = max_val_w.min((inner.right - text_left) * 0.48);
            let val_left = inner.right - val_w;
            let bar_r = val_left - 8.0;
            let bar_l = bar_r - bar_w;
            draw_label(
                gfx,
                family,
                &app.name,
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F {
                    left: text_left,
                    top: ry,
                    right: (bar_l - 8.0).max(text_left + 20.0),
                    bottom: ry + 20.0,
                },
                hex_color(pal.ink),
            );
            if bar_l > text_left + 24.0 {
                draw_inline_bar(
                    gfx,
                    pal,
                    D2D_RECT_F {
                        left: bar_l,
                        top: ry + 7.5,
                        right: bar_r,
                        bottom: ry + 12.5,
                    },
                    frac.clamp(0.0, 1.0),
                    bar_col,
                );
            }
            draw_label_tabular(
                gfx,
                family,
                val,
                12.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                D2D_RECT_F {
                    left: val_left,
                    top: ry,
                    right: inner.right,
                    bottom: ry + 20.0,
                },
                hex_color(pal.ink),
            );
        } else {
            draw_pair_row(
                gfx,
                family,
                &app.name,
                val,
                text_left,
                ry,
                inner.right - text_left,
                hex_color(pal.ink),
                hex_color(pal.ink),
                true,
            );
        }
    }
}

fn aggregate_cores(
    snap: &Snapshot,
    topology: &std::collections::HashMap<usize, (usize, u8)>,
) -> Vec<(usize, u8, f64)> {
    let known = !topology.is_empty() && snap.threads.keys().all(|k| topology.contains_key(k));
    // Sort by (Reverse(class), core) so P-cores (higher efficiency class) appear on the LEFT
    // and E-cores appear on the RIGHT — matching the legend below!
    let mut grouped: BTreeMap<(std::cmp::Reverse<u8>, usize), (f64, usize)> = BTreeMap::new();
    if known {
        for (&logical, &(core, cls)) in topology {
            if let Some(&v) = snap.threads.get(&logical) {
                let entry = grouped.entry((std::cmp::Reverse(cls), core)).or_insert((0.0, 0));
                entry.0 += v;
                entry.1 += 1;
            }
        }
    } else {
        for (&idx, &v) in &snap.threads {
            grouped.insert((std::cmp::Reverse(0), idx), (v, 1));
        }
    }
    grouped
        .into_iter()
        .map(|((std::cmp::Reverse(cls), core), (sum, cnt))| {
            (
                core,
                cls,
                sum / cnt as f64,
            )
        })
        .collect()
}

struct GpuMemory {
    dedicated: Option<f64>,
    total: Option<f64>,
    shared: Option<f64>,
}

impl GpuMemory {
    fn for_adapter(snap: &Snapshot, index: usize) -> Self {
        let (dedicated, total, shared) = match snap.gpu_at(index) {
            Some(gpu) => (gpu.video_memory, gpu.video_memory_total, gpu.shared_video),
            None if snap.gpus.is_empty() => (snap.video_memory, snap.video_memory_total, snap.shared_video),
            None => (None, None, None),
        };
        Self { dedicated, total: total.filter(|&v| v > 0.0), shared }
    }

    fn proportions(&self) -> Option<(f32, f32)> {
        let used = self.dedicated?;
        if let Some(limit) = self.total {
            return Some(((used / limit) as f32, 0.0));
        }
        let shared = self.shared?;
        let sum = used + shared;
        (sum > 0.0).then(|| ((used / sum) as f32, (shared / sum) as f32))
    }

    fn height(&self) -> f32 {
        if self.dedicated.is_none() && self.shared.is_none() {
            0.0
        } else if self.proportions().is_some() {
            GPU_VRAM_HEIGHT + GPU_VRAM_BAR_HEIGHT
        } else {
            GPU_VRAM_HEIGHT
        }
    }
}

/// Normalizes raw Windows PDH GPU engine names into clear Chinese labels, merges duplicates
/// (e.g. `Copy` + `Copy_1`), filters empty names, and hides 0% obscure vendor-internal engines.
/// Returns `(label, color_kind, percent)`.
fn format_gpu_engines(raw: &BTreeMap<String, f64>) -> Vec<(String, u8, f64)> {
    let mut merged: BTreeMap<(u8, String, u8), (f64, bool)> = BTreeMap::new();
    for (name, &val) in raw {
        let trimmed = name.trim();
        if trimmed.is_empty() || !val.is_finite() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        let (label, color_kind, prio, obscure) = if lower == "3d" || lower.starts_with("3d_") {
            ("3D 渲染".to_string(), 0u8, 1u8, false)
        } else if lower.starts_with("compute") || lower.contains("cuda") {
            ("通用计算".to_string(), 1, 2, false)
        } else if lower.starts_with("videodecode") || lower.contains("decode") {
            ("视频解码".to_string(), 3, 3, false)
        } else if lower.starts_with("videoencode") || lower.contains("encode") {
            ("视频编码".to_string(), 4, 4, false)
        } else if lower.starts_with("videoprocessing") {
            ("视频处理".to_string(), 5, 5, false)
        } else if lower.starts_with("copy") {
            ("显存传输".to_string(), 2, 6, false)
        } else if lower.starts_with("vr") {
            ("VR 渲染".to_string(), 0, 7, false)
        } else if lower.starts_with("gsc") || lower.contains("security") {
            ("安全引擎".to_string(), 5, 20, true)
        } else if lower.contains("highpriority") || lower.contains("overlay") {
            ("硬件调度".to_string(), 5, 21, true)
        } else {
            (trimmed.to_string(), 5, 15, true)
        };
        let entry = merged.entry((prio, label, color_kind)).or_insert((0.0, obscure));
        entry.0 = entry.0.max(val);
        entry.1 &= obscure;
    }
    let has_standard = merged.values().any(|&(v, obs)| !obs || v >= 0.5);
    let mut out: Vec<(u8, String, u8, f64)> = merged
        .into_iter()
        .filter(|(_, (v, obs))| !has_standard || !obs || *v >= 0.5)
        .map(|((prio, lbl, col), (v, _))| (prio, lbl, col, v))
        .collect();
    out.sort_by(|a, b| {
        b.3.partial_cmp(&a.3)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    out.into_iter()
        .map(|(_, lbl, col, v)| (lbl, col, v))
        .collect()
}

fn measure_ui_text(
    gfx: &Graphics,
    family: Option<&str>,
    text: &str,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    box_h: f32,
) -> f32 {
    let px = gfx.ui_size(size, box_h);
    gfx.text_format(
        family,
        px,
        weight,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    )
    .map_or(text.chars().count() as f32 * px, |fmt| {
        gfx.measure_text_width(text, &fmt)
    })
}

fn measure_tabular(
    gfx: &Graphics,
    family: Option<&str>,
    text: &str,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    height: f32,
) -> f32 {
    let size = gfx.ui_size(size, height);
    gfx.text_format(family, size, weight, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
        .map_or(text.chars().count() as f32 * size, |fmt| gfx.measure_tabular_width(text, &fmt))
}

#[allow(clippy::too_many_arguments)]
fn draw_card_header(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    title: &str,
    meta: &str,
    x: f32,
    y: f32,
    w: f32,
) {
    if w <= 0.0 {
        return;
    }
    let mut left_w = w;
    if !meta.is_empty() {
        // Tabular digits can be wider than the measured text. Use the space after short titles.
        let title_w = measure_ui_text(gfx, family, title, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 20.0) + 4.0;
        let rw = if title_w + 8.0 <= w * 0.35 {
            w * 0.65
        } else {
            (measure_ui_text(gfx, family, meta, 11.5, DWRITE_FONT_WEIGHT_NORMAL, 20.0) + 4.0)
                .min(w * 0.65)
        };
        let right_rect = D2D_RECT_F {
            left: (x + w - rw).max(x),
            top: y,
            right: x + w,
            bottom: y + 20.0,
        };
        draw_label_tabular(
            gfx,
            family,
            meta,
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            right_rect,
            hex_color(pal.muted),
        );
        left_w = (w - rw - 8.0).max(0.0);
    }
    draw_label(
        gfx,
        family,
        title,
        13.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F {
            left: x,
            top: y,
            right: x + left_w,
            bottom: y + 20.0,
        },
        hex_color(pal.ink),
    );
}

#[allow(clippy::too_many_arguments)]
fn popup_button(gfx: &Graphics, family: Option<&str>, pal: &Palette, text: &str,
    rect: D2D_RECT_F, action: PopupAction, selected: bool, hits: &mut Vec<PopupHit>) {
    if rect.right <= rect.left || rect.bottom <= rect.top { return; }
    let style = match action {
        PopupAction::RemoveBattery(_) => ButtonStyle::Danger,
        PopupAction::OpenUrl(_) | PopupAction::OpenVolume(_) => ButtonStyle::Link,
        _ => ButtonStyle::choice(selected),
    };
    if crate::theme::system_high_contrast() {
        button::text(gfx, family, pal, rect, text, style);
    } else {
        // Borderless, unified-surface flat controls (hover/focus feedback stays crisp via draw_feedback).
        let (fill, fg) = match (&action, style) {
            (PopupAction::OpenVolume(_), _) => (Some(hex_with_alpha(pal.ink, 0.055)), pal.accent),
            (_, ButtonStyle::Primary) => (Some(hex_with_alpha(pal.ink, 0.12)), pal.accent),
            (_, ButtonStyle::Danger) => (None, pal.danger),
            (_, ButtonStyle::Link) => (None, pal.muted),
            (_, ButtonStyle::Disabled) => (None, pal.dim),
            (_, ButtonStyle::Normal) => (None, pal.muted),
        };
        if let Some(bg) = fill {
            super::meter::fill_shape(gfx, &rect, button::radius(), bg);
        }
        let fg_col = hex_color(fg);
        let weight = if matches!(style, ButtonStyle::Primary) || matches!(action, PopupAction::OpenVolume(_)) {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };
        if let Ok(fmt) = gfx.text_format(
            family,
            gfx.ui_size(12.0, rect.bottom - rect.top),
            weight,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ) {
            let mut content = D2D_RECT_F { left: rect.left + 4.0, right: rect.right - 4.0, ..rect };
            if style == ButtonStyle::Link {
                let group_w = (gfx.measure_text_width(text, &fmt) + 15.0).min(content.right - content.left);
                let start = (rect.left + rect.right - group_w) * 0.5;
                content.left = start;
                content.right = start + group_w - 13.0;
                let arrow = D2D_RECT_F { left: content.right + 3.0, right: content.right + 13.0, ..rect };
                draw_vector_icon(gfx, Icon::ArrowUpRight, 11.0, arrow, fg_col);
            }
            gfx.draw_text(text, &fmt, content, fg_col);
        }
    }
    hits.push(PopupHit { rect, action });
}

fn popup_icon_button(gfx: &Graphics, pal: &Palette, icon: Icon, rect: D2D_RECT_F,
    action: PopupAction, hits: &mut Vec<PopupHit>) {
    if crate::theme::system_high_contrast() {
        button::icon(gfx, pal, rect, icon, ButtonStyle::Normal);
    } else {
        draw_vector_icon(gfx, icon, 14.0, rect, hex_color(pal.muted));
    }
    hits.push(PopupHit { rect, action });
}

fn popup_action_row(gfx: &Graphics, pal: &Palette, rect: D2D_RECT_F, icon: Icon,
    action: PopupAction, hits: &mut Vec<PopupHit>) -> D2D_RECT_F {
    let glyph = D2D_RECT_F { left: rect.right - 22.0, right: rect.right - 4.0, ..rect };
    draw_vector_icon(gfx, icon, 13.0, glyph, hex_color(pal.muted));
    hits.push(PopupHit { rect, action });
    D2D_RECT_F { left: rect.left + 6.0, right: rect.right - 24.0, ..rect }
}

fn draw_model_name(gfx: &Graphics, family: Option<&str>, pal: &Palette, model: &str,
    rect: D2D_RECT_F, hits: &mut Vec<PopupHit>) {
    let label = if matches!(model, "" | "CPU" | "显卡") {
        D2D_RECT_F { left: rect.left + 6.0, ..rect }
    } else {
        popup_action_row(gfx, pal, rect, Icon::Copy, PopupAction::Copy(model.to_owned()), hits)
    };
    draw_label(gfx, family, model, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING, label, hex_color(pal.ink));
}

/// Sections share one unified clean surface (no nested bordered card boxes).
fn draw_card(_gfx: &Graphics, _pal: &Palette, _rect: D2D_RECT_F) {}

fn chart_dot(gfx: &Graphics, p: D2D_POINT_2F, radius: f32, color: D2D1_COLOR_F) {
    if let Ok(brush) = gfx.brush(color) {
        unsafe { gfx.dc_target.FillEllipse(&D2D1_ELLIPSE { point: p, radiusX: radius, radiusY: radius }, &brush); }
    }
}

fn format_uptime(secs: u64) -> String {
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{days} 天 {hours} 小时 {mins} 分钟")
    } else if hours > 0 {
        format!("{hours} 小时 {mins} 分钟")
    } else {
        format!("{mins} 分钟")
    }
}

#[cfg(test)]
fn gpu_readings(snap: &Snapshot, luid: Option<&str>) -> (Option<f64>, Option<f64>) {
    match luid {
        Some(id) => snap.gpus.iter().find(|g| g.luid == id)
            .map_or((None, None), |g| (g.load, g.temp_c)),
        None if snap.gpus.is_empty() => (snap.gpu, snap.gpu_temp_c),
        None => (None, None),
    }
}

fn bar_mark(col: D2D1_COLOR_F, track: D2D1_COLOR_F) -> D2D1_COLOR_F {
    if rgb_contrast(col, track) >= 3.0 { col }
    else if rgb_contrast(hex_color("#FFFFFF"), track) >= 3.0 { hex_color("#FFFFFF") }
    else { hex_color("#000000") }
}

fn draw_segmented_bar(
    gfx: &Graphics,
    rect: D2D_RECT_F,
    track_color: D2D1_COLOR_F,
    segments: &[(f32, D2D1_COLOR_F)],
) {
    draw_segmented_bar_styled(gfx, rect, track_color, track_color, segments);
}

fn draw_segmented_bar_styled(
    gfx: &Graphics,
    rect: D2D_RECT_F,
    track_color: D2D1_COLOR_F,
    separator_color: D2D1_COLOR_F,
    segments: &[(f32, D2D1_COLOR_F)],
) {
    if rect.right <= rect.left || rect.bottom <= rect.top { return; }
    let r = (rect.bottom - rect.top) * 0.5;
    let capsule_rr = round_rect(rect, r);
    if let Ok(tb) = gfx.brush(track_color) {
        unsafe {
            gfx.dc_target.FillRoundedRectangle(&capsule_rr, &tb);
        }
    }
    let total_w = (rect.right - rect.left).max(1.0);
    let active: Vec<(f32, D2D1_COLOR_F)> = segments
        .iter()
        .copied()
        .filter(|&(f, _)| f.is_finite() && f > 0.0)
        .collect();
    if active.is_empty() {
        return;
    }
    if active.len() == 1 {
        let (frac, col) = active[0];
        let w = (total_w * frac.clamp(0.0, 1.0)).min(total_w);
        if w >= 1.0 {
            if let Ok(b) = gfx.brush(bar_mark(col, track_color)) {
                unsafe {
                    gfx.dc_target.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: rect.left,
                                top: rect.top,
                                right: rect.left + w,
                                bottom: rect.bottom,
                            },
                            radiusX: r.min(w * 0.5),
                            radiusY: r,
                        },
                        &b,
                    );
                }
            }
        }
        return;
    }
    // Multi-segment composition bar: intersect each proportional slice with the rounded track capsule
    // and paint crisp 1.5 DIP vertical separators between adjacent segments (no pill-notch gaps).
    let Ok(capsule_geo) = (unsafe { gfx.d2d.CreateRoundedRectangleGeometry(&capsule_rr) }) else {
        return;
    };
    let mut cum_frac = 0.0f32;
    let mut prev_x = rect.left;
    let mut dividers: Vec<f32> = Vec::new();
    for (idx, &(frac, col)) in active.iter().enumerate() {
        cum_frac = (cum_frac + frac.clamp(0.0, 1.0)).min(1.0);
        let target_x = (rect.left + total_w * cum_frac).min(rect.right);
        let seg_r = if target_x - prev_x < 2.0 && rect.right - prev_x >= 2.0 {
            (prev_x + 2.0).min(rect.right)
        } else {
            target_x
        };
        if seg_r - prev_x >= 1.0 {
            if idx > 0 && prev_x > rect.left + 1.0 {
                dividers.push(prev_x);
            }
            let seg_rect = D2D_RECT_F {
                left: prev_x,
                top: rect.top,
                right: seg_r,
                bottom: rect.bottom,
            };
            if let (Ok(seg_geo), Ok(path), Ok(brush)) = (
                unsafe { gfx.d2d.CreateRectangleGeometry(&seg_rect) },
                unsafe { gfx.d2d.CreatePathGeometry() },
                gfx.brush(bar_mark(col, track_color)),
            ) {
                if let Ok(sink) = unsafe { path.Open() } {
                    let combined = unsafe {
                        capsule_geo.CombineWithGeometry(
                            &seg_geo,
                            D2D1_COMBINE_MODE_INTERSECT,
                            None,
                            0.25,
                            &sink,
                        )
                    };
                    if combined.is_ok() && unsafe { sink.Close() }.is_ok() {
                        unsafe { gfx.dc_target.FillGeometry(&path, &brush, None); }
                    }
                }
            }
            prev_x = seg_r;
        }
    }
    if !dividers.is_empty() {
        if let Ok(sep) = gfx.brush(separator_color) {
            for dx in dividers {
                let slit = D2D_RECT_F {
                    left: (dx - 0.75).max(rect.left),
                    top: rect.top,
                    right: (dx + 0.75).min(rect.right),
                    bottom: rect.bottom,
                };
                unsafe { gfx.dc_target.FillRectangle(&slit, &sep); }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_label(
    gfx: &Graphics,
    family: Option<&str>,
    text: &str,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
    rect: D2D_RECT_F,
    color: D2D1_COLOR_F,
) {
    if let Ok(fmt) = gfx.text_format(family, gfx.ui_size(size, rect.bottom - rect.top), weight, align, DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
    {
        gfx.draw_text(text, &fmt, rect, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_label_tabular(
    gfx: &Graphics,
    family: Option<&str>,
    text: &str,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
    rect: D2D_RECT_F,
    color: D2D1_COLOR_F,
) {
    if let Ok(fmt) = gfx.text_format(family, gfx.ui_size(size, rect.bottom - rect.top), weight, align, DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
    {
        gfx.draw_text_tabular(text, &fmt, rect, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pair_row(
    gfx: &Graphics,
    family: Option<&str>,
    left: &str,
    right: &str,
    x: f32,
    y: f32,
    w: f32,
    left_color: D2D1_COLOR_F,
    right_color: D2D1_COLOR_F,
    bold_right: bool,
) {
    if w <= 0.0 { return; }
    let row_h = 20.0;
    let mut left_w = w;
    if !right.is_empty() {
        let right_weight = if bold_right {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };
        if let Ok(rfmt) = gfx.text_format(
            family,
            gfx.ui_size(12.0, row_h),
            right_weight,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ) {
            let right_rect = D2D_RECT_F {
                left: x + w * 0.28,
                top: y,
                right: x + w,
                bottom: y + row_h,
            };
            let rw = gfx.draw_text_tabular(right, &rfmt, right_rect, right_color);
            left_w = (w - rw - 8.0).max(0.0);
        }
    }
    let left_rect = D2D_RECT_F {
        left: x,
        top: y,
        right: x + left_w,
        bottom: y + row_h,
    };
    draw_label(
        gfx,
        family,
        left,
        12.0,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        left_rect,
        left_color,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_stat_dot(
    gfx: &Graphics,
    family: Option<&str>,
    name: &str,
    value: &str,
    x: f32,
    y: f32,
    w: f32,
    dot_color: D2D1_COLOR_F,
    pal: &Palette,
) {
    draw_stat_swatch(gfx, family, name, value, x, y, w, dot_color, None, pal);
}

#[allow(clippy::too_many_arguments)]
fn draw_stat_swatch(
    gfx: &Graphics,
    family: Option<&str>,
    name: &str,
    value: &str,
    x: f32,
    y: f32,
    w: f32,
    fill_color: D2D1_COLOR_F,
    border_color: Option<D2D1_COLOR_F>,
    pal: &Palette,
) {
    let rad = 3.5;
    let dot_rect = D2D_RECT_F {
        left: x,
        top: y + 6.5,
        right: x + 7.0,
        bottom: y + 13.5,
    };
    let rr = round_rect(dot_rect, rad);
    if let Ok(b) = gfx.brush(fill_color) {
        unsafe { gfx.dc_target.FillRoundedRectangle(&rr, &b); }
    }
    if let Some(bc) = border_color {
        if let Ok(bd) = gfx.brush(bc) {
            unsafe { gfx.dc_target.DrawRoundedRectangle(&rr, &bd, 1.0, None); }
        }
    }
    draw_pair_row(
        gfx,
        family,
        name,
        value,
        x + 12.0,
        y,
        (w - 12.0).max(20.0),
        hex_color(pal.muted),
        hex_color(pal.ink),
        true,
    );
}

fn observed_peak(values: impl IntoIterator<Item = f64>) -> Option<f64> {
    values.into_iter().filter(|v| v.is_finite() && *v >= 0.0).reduce(f64::max)
}

fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, count) = values.filter(|v| v.is_finite()).fold((0.0, 0usize), |(s, n), v| (s + v, n + 1));
    (count > 0).then(|| sum / count as f64)
}

fn peak_note(query: &SeriesQuery, peak: Option<f64>, average: f64, threshold: f64) -> String {
    match peak {
        Some(v) if query.is_aggregated && v > average + threshold => {
            format!(" · 峰 {}", format_percent_precise(peak))
        }
        _ => String::new(),
    }
}

fn bar_span(start: chrono::DateTime<chrono::Local>, end: chrono::DateTime<chrono::Local>, stat: &str) -> String {
    format!("{}–{} {stat}", start.format("%H:%M:%S"), end.format("%H:%M:%S"))
}

#[allow(clippy::too_many_arguments)]
fn draw_power_trend(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    samples: &std::collections::VecDeque<crate::power::PowerWattSample>,
    charts: &mut ChartInput<'_>,
) {
    let split = samples.back().is_some_and(|s| s.cpu_w.is_some() && s.gpu_w.is_some()
        && s.battery_w.is_none_or(|b| b.abs() <= 0.2));
    let bars = sample_bars(crate::power::WATT_HISTORY_LEN, samples.iter().map(|s| {
        let (first, second) = if split { (s.cpu_w, s.gpu_w) } else { (Some(s.total_w), None) };
        (s.time.timestamp_millis(), first, second)
    }));
    let peak = observed_peak(samples.iter().map(|s| s.total_w)).unwrap_or_default();
    let charging = !split && samples.back().is_some_and(|s| s.charging);
    draw_bar_history(
        gfx, family, pal, rect, &bars, ((peak / 10.0).ceil() * 10.0).max(10.0),
        hex_color(chart_mark(if charging { pal.chart_mint } else { pal.chart_blue }, pal)),
        hex_color(chart_mark(pal.chart_amber, pal)),
        |bar| {
            let s = &samples[bar.range.start];
            let state = if s.charging { "充电" } else if s.on_ac { "交流供电" } else { "电池供电" };
            format!("{} · {state} · {} {:.1} W", s.time.format("%H:%M:%S"), s.source_label(), s.total_w)
        },
        charts, split,
    );
}

impl HistoryBar {
    fn time(&self, query: &SeriesQuery, stat: &str) -> String {
        use chrono::{Local, TimeZone};
        if !query.is_aggregated && self.range.len() == 1 {
            return format_sample_time(query.now_ms, query.points[self.range.start].ts, query.window_secs);
        }
        let Some((left, right)) = self.span_ms else { return String::new() };
        let stat = if self.first.is_none() && self.second.is_none() { "无采样" } else { stat };
        match (Local.timestamp_millis_opt(left).single(), Local.timestamp_millis_opt(right).single()) {
            (Some(start), Some(end)) => bar_span(start, end, stat),
            _ => stat.to_owned(),
        }
    }
}

fn format_sample_time(now_ms: i64, ts_ms: i64, window_secs: u64) -> String {
    use chrono::{Local, TimeZone};
    let age_secs = ((now_ms - ts_ms).max(0)) / 1000;
    if age_secs < 2 {
        return "现在".into();
    }
    if age_secs < 60 {
        return format!("{age_secs}秒前");
    }
    if let (Some(dt), Some(now_dt)) = (
        Local.timestamp_millis_opt(ts_ms).single(),
        Local.timestamp_millis_opt(now_ms).single(),
    ) {
        if dt.date_naive() == now_dt.date_naive() {
            if window_secs <= 300 {
                return dt.format("%H:%M:%S").to_string();
            }
            return dt.format("%H:%M").to_string();
        }
        if now_dt.date_naive().pred_opt() == Some(dt.date_naive()) {
            return format!("昨天 {}", dt.format("%H:%M"));
        }
        return dt.format("%m-%d %H:%M").to_string();
    }
    let mins = age_secs / 60;
    if mins < 60 {
        format!("{mins}分钟前")
    } else {
        format!("{}小时前", mins / 60)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_history_header(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    prefs: &Prefs,
    key: &str,
    title: &str,
    left: f32,
    y: f32,
    right: f32,
    open: bool,
    hits: &mut Vec<PopupHit>,
) -> D2D_RECT_F {
    draw_section_header(
        gfx, family, pal, prefs, title, HeaderSlot::Empty, HeaderSlot::PeriodPill { key, open },
        left, y, right - left, hits,
    );
    let top = y + TREND_PLOT_OFFSET;
    let height = if key == "system:NET" { 64.0 } else { TREND_PLOT_H };
    D2D_RECT_F { left, top, right, bottom: top + height }
}

fn draw_history_axis(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    plot: D2D_RECT_F,
    start_label: &str,
    peak_label: &str,
) {
    if plot.right - plot.left < 60.0 {
        return;
    }
    let top = plot.bottom + 3.0;
    let row = D2D_RECT_F { top, bottom: top + 14.0, ..plot };
    let color = hex_color(pal.muted);
    let format = |align| gfx.text_format(family, gfx.ui_size(10.5, 14.0), DWRITE_FONT_WEIGHT_NORMAL,
        align, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    let edge = |label, align| format(align).map_or(0.0, |fmt| gfx.draw_text_tabular(label, &fmt, row, color));
    let left = row.left + edge(start_label, DWRITE_TEXT_ALIGNMENT_LEADING) + 5.0;
    let right = row.right - edge("现在", DWRITE_TEXT_ALIGNMENT_TRAILING) - 5.0;
    if let Ok(fmt) = format(DWRITE_TEXT_ALIGNMENT_CENTER) {
        let width = gfx.measure_tabular_width(peak_label, &fmt) + 2.0;
        if width <= right - left {
            let center = super::section::centered(row, width, left, right);
            gfx.draw_text_tabular(peak_label, &fmt, center, color);
        }
    }
}

fn checked_mark(color: D2D1_COLOR_F, bg: &str, fallback: &str) -> D2D1_COLOR_F {
    if rgb_contrast(color, hex_color(bg)) >= 3.0 { color } else { hex_color(fallback) }
}

fn chart_mark(color: &'static str, pal: &Palette) -> &'static str {
    if rgb_contrast(hex_color(color), hex_color(pal.card)) >= 3.0 { color } else { pal.ink }
}

fn draw_chart_tooltip(
    gfx: &Graphics, family: Option<&str>, pal: &Palette, rect: D2D_RECT_F,
    px: f32, py: Option<f32>, dot_color: D2D1_COLOR_F, label: &str,
) {
    if label.is_empty() {
        return;
    }
    if let Ok(fmt) = gfx.text_format(
        family,
        gfx.ui_size(11.5, 20.0),
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    ) {
        let available = rect.right - rect.left;
        let width = gfx.measure_tabular_width(label, &fmt);
        let split = if width + 28.0 > available && rect.bottom - rect.top >= 44.0 {
            label.split_once(" · ")
        } else {
            None
        };
        let (tw, height) = if let Some((time, values)) = split {
            let widest = gfx.measure_tabular_width(time, &fmt).max(gfx.measure_tabular_width(values, &fmt));
            ((widest + 32.0).min(available), 42.0)
        } else {
            ((width + 32.0).min(available), 22.0)
        };
        let left = (px - tw * 0.5).clamp(rect.left, (rect.right - tw).max(rect.left));
        let mid_y = (rect.top + rect.bottom) * 0.5;
        let place_bottom = py.is_some_and(|y| y < mid_y) && (rect.bottom - rect.top) >= 48.0;
        let top = if place_bottom { rect.bottom - height - 2.0 } else { rect.top + 1.0 };
        let pill = D2D_RECT_F {
            left,
            top,
            right: left + tw,
            bottom: top + height,
        };
        let shape = round_rect(pill, 6.0);
        if let Ok(bg) = gfx.brush(hex_color(pal.card)) {
            unsafe { gfx.dc_target.FillRoundedRectangle(&shape, &bg); }
        }
        if let Ok(bd) = gfx.brush(hex_color(pal.card_border)) {
            unsafe { gfx.dc_target.DrawRoundedRectangle(&shape, &bd, 1.0, None); }
        }
        chart_dot(gfx, D2D_POINT_2F { x: left + 10.0, y: top + height * 0.5 }, 3.0, dot_color);
        let text = D2D_RECT_F { left: left + 18.0, right: pill.right - 4.0, ..pill };
        if let Some((time, values)) = split {
            let middle = top + height * 0.5;
            gfx.draw_text_tabular(time, &fmt, D2D_RECT_F { bottom: middle, ..text }, hex_color(pal.muted));
            gfx.draw_text_tabular(values, &fmt, D2D_RECT_F { top: middle, ..text }, hex_color(pal.ink));
        } else {
            gfx.draw_text_tabular(label, &fmt, text, hex_color(pal.ink));
        }
    }
}
