use std::collections::BTreeMap;
use std::ffi::c_void;
use std::time::Instant;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_COMBINE_MODE_INTERSECT, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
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
    CreateWindowExW, DestroyWindow, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_TOPMOST,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

mod actions;
pub use actions::run_shortcut;
mod ai_detail;
mod cards;
mod devices;
mod disks;
mod flags;
mod network;
mod tabs;
use cards::{body_layout, BodyLayout};
mod layout;
use crate::ai::AiModule;
use super::settings::{SOURCES_KEY, DEVICES_KEY};
use crate::config::{history_period_spec, HistoryPeriod, MeterKind, MeterStyle, Prefs, HISTORY_PERIODS};
use crate::monitor::history::{HistoryPoint, SeriesQuery};
use crate::monitor::stats::{Snapshot, WindowsStats};
use crate::monitor::{
    format_bytes, format_percent, format_percent_precise, format_speed, format_speed_compact,
    MonitorModule,
};
use crate::power::{BatteryState, PowerModule};
use crate::theme::rgb_contrast;
use crate::theme::{selected_colors, hex_color, hex_with_alpha, is_light, palette_with_scheme, Palette};
use crate::ui::icons::{draw_vector_icon, item_icon, Icon};
use crate::ui::meter::draw_meter;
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
    OpenSection(String),
    OpenUrl(&'static str),
    RemoveBattery(String),
    RestoreBatteries,
    Page(usize),
    ToggleItem(String),
    ToggleHistoryMenu,
    CloseHistoryMenu,
    SelectHistoryPeriod(String, i32),
    SelectGpu(usize),
    Copy(String),
    Process(u32, u64, String),
    OpenVolume(String),
    RefreshNetwork(bool),
    SelectAdapter(u64),
    SelectDevice(String),
    ToggleAdapterAddresses,
    ToggleDisconnectedAdapters,
    SelectDisk(Option<String>),
    SelectAiProvider(String),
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
    page: usize,
    focus: Option<Focus>,
    keyboard_focus: bool,
    chart_sample: Option<usize>,
    pressed: Option<usize>,
    hovered: Option<usize>,
    history_menu_open: bool,
    history_menu_focus: usize,
    history_menu_rect: D2D_RECT_F,
    history_menu_trigger: D2D_RECT_F,
    history_menu_hits: Vec<PopupHit>,
    history_menu_hovered: Option<usize>,
    history_menu_pressed: Option<MenuTarget>,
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
            page: 0,
            focus: None,
            keyboard_focus: false,
            chart_sample: None,
            pressed: None,
            hovered: None,
            history_menu_open: false,
            history_menu_focus: 2,
            history_menu_rect: D2D_RECT_F::default(),
            history_menu_trigger: D2D_RECT_F::default(),
            history_menu_hits: Vec::new(),
            history_menu_hovered: None,
            history_menu_pressed: None,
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
        self.switch_section(key, gfx, monitor, weather, power, ai, prefs);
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

    pub fn switch_section(
        &mut self,
        key: String,
        gfx: &Graphics,
        monitor: &MonitorModule,
        weather: &WeatherModule,
        power: &PowerModule,
        ai: &AiModule,
        prefs: &Prefs,
    ) {
        let keep_tab_focus = self.keyboard_focus
            && matches!(&self.focus, Some(Focus::Action(PopupAction::SelectDevice(k), _)) if k == &key);
        self.set_page(0);
        if keep_tab_focus {
            self.focus = Some(Focus::Action(PopupAction::SelectDevice(key.clone()), 0));
            self.keyboard_focus = true;
            self.reveal_focus = true;
        }
        self.active_key = Some(key);
        self.sync_device_selection(power, prefs);
        self.render(gfx, monitor, weather, power, ai, prefs);
    }

    pub fn sync_device_selection(&mut self, power: &PowerModule, prefs: &Prefs) -> bool {
        let Some(id) = self.active_key.as_deref().and_then(|k| k.strip_prefix("power:")) else {
            return false;
        };
        if matches!(id, "pc" | "@all") || power.data.as_ref().is_none_or(|info| {
            info.visible_devices(prefs).any(|d| d.id == id)
        }) {
            return false;
        }
        self.set_page(0);
        self.active_key = Some("power:@all".into());
        true
    }

    pub fn close(&mut self) {
        self.active_key = None;
        self.pinned = false;
        self.hover_dip = None;
        self.hits.clear();
        self.charts.clear();
        self.history_menu_open = false;
        self.history_menu_hits.clear();
        self.history_menu_hovered = None;
        self.history_menu_pressed = None;
        self.set_page(0);
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn is_history_menu_open(&self) -> bool {
        self.history_menu_open
    }

    pub fn toggle_history_menu(&mut self, current_secs: u64) {
        if self.history_menu_open {
            self.close_history_menu();
        } else {
            self.open_history_menu(current_secs);
        }
    }

    pub fn open_history_menu(&mut self, current_secs: u64) {
        self.history_menu_open = true;
        self.history_menu_focus = HISTORY_PERIODS
            .iter()
            .position(|p| p.secs == current_secs)
            .unwrap_or(2);
        self.hover_dip = None;
        self.hovered = None;
        self.pressed = None;
        self.history_menu_hovered = None;
        self.history_menu_pressed = None;
    }

    pub fn close_history_menu(&mut self) {
        if !self.history_menu_open {
            return;
        }
        self.history_menu_open = false;
        self.history_menu_hovered = None;
        self.history_menu_pressed = None;
        if self.keyboard_focus {
            self.focus = Some(Focus::Action(PopupAction::ToggleHistoryMenu, 0));
        }
    }

    pub fn move_history_menu_focus(&mut self, delta: isize) {
        let len = HISTORY_PERIODS.len() as isize;
        if len == 0 {
            return;
        }
        let next = (self.history_menu_focus as isize + delta).rem_euclid(len) as usize;
        self.history_menu_focus = next;
        self.keyboard_focus = true;
        self.history_menu_hovered = None;
    }

    pub fn set_history_menu_focus(&mut self, idx: usize) {
        if !HISTORY_PERIODS.is_empty() {
            self.history_menu_focus = idx.min(HISTORY_PERIODS.len() - 1);
            self.keyboard_focus = true;
            self.history_menu_hovered = None;
        }
    }

    pub fn focused_history_menu_action(&self) -> PopupAction {
        if let Some(hit) = self.history_menu_hits.get(self.history_menu_focus) {
            hit.action.clone()
        } else if let (Some(key), Some(spec)) = (
            self.active_key.as_deref(),
            HISTORY_PERIODS.get(self.history_menu_focus),
        ) {
            PopupAction::SelectHistoryPeriod(key.to_owned(), spec.secs as i32)
        } else {
            PopupAction::CloseHistoryMenu
        }
    }

    fn menu_target(&self, x: i32, y: i32) -> MenuTarget {
        let (dx, dy) = self.dip_point(x, y);
        if let Some(i) = self
            .history_menu_hits
            .iter()
            .position(|h| layout::contains(h.rect, dx, dy))
        {
            return MenuTarget::Item(i);
        }
        if layout::contains(self.history_menu_trigger, dx, dy) {
            return MenuTarget::Trigger;
        }
        if layout::contains(self.history_menu_rect, dx, dy) {
            return MenuTarget::Panel;
        }
        MenuTarget::Outside
    }

    fn dip_point(&self, x: i32, y: i32) -> (f32, f32) {
        let scale = self.dpi / 96.0;
        (x as f32 / scale, y as f32 / scale)
    }

    pub fn update_hover(&mut self, x: i32, y: i32) -> bool {
        if self.history_menu_open {
            let next_menu_hover = match self.menu_target(x, y) {
                MenuTarget::Item(i) => Some(i),
                _ => None,
            };
            let changed = self.history_menu_hovered != next_menu_hover
                || self.hover_dip.is_some()
                || self.hovered.is_some();
            self.history_menu_hovered = next_menu_hover;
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
            | self.history_menu_hovered.take().is_some()
    }

    pub fn scroll_by(&mut self, dip: f32) -> bool {
        if self.history_menu_open {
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
        self.page = page;
        self.feedback = None;
        self.focus = None;
        self.keyboard_focus = false;
        self.chart_sample = None;
        self.hover_dip = None;
        self.pressed = None;
        self.hovered = None;
        self.history_menu_open = false;
        self.history_menu_hovered = None;
        self.history_menu_pressed = None;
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
        if self.history_menu_open {
            return matches!(self.menu_target(x, y), MenuTarget::Item(_) | MenuTarget::Trigger);
        }
        self.hit_index(x, y).is_some_and(|i| self.hits[i].action != PopupAction::None)
    }

    pub fn pointer_down(&mut self, x: i32, y: i32) {
        self.keyboard_focus = false;
        if self.history_menu_open {
            let target = self.menu_target(x, y);
            self.history_menu_pressed = Some(target);
            self.history_menu_hovered = match target {
                MenuTarget::Item(i) => Some(i),
                _ => None,
            };
            return;
        }
        self.update_hover(x, y);
        self.pressed = self.hovered;
    }

    pub fn pointer_up(&mut self, x: i32, y: i32) -> PopupAction {
        if self.history_menu_open {
            let pressed = self.history_menu_pressed.take();
            let target = self.menu_target(x, y);
            self.keyboard_focus = false;
            self.history_menu_hovered = match target {
                MenuTarget::Item(i) => Some(i),
                _ => None,
            };
            return match (pressed, target) {
                (Some(MenuTarget::Item(i)), MenuTarget::Item(j)) if i == j => {
                    self.history_menu_hits
                        .get(i)
                        .map_or(PopupAction::CloseHistoryMenu, |h| h.action.clone())
                }
                (Some(MenuTarget::Trigger), MenuTarget::Trigger) => PopupAction::CloseHistoryMenu,
                (Some(MenuTarget::Outside), _) => PopupAction::CloseHistoryMenu,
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
        self.history_menu_pressed = None;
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
        if !key.starts_with("system:") {
            self.history_menu_open = false;
        }
        let min_for_menu = if self.history_menu_open {
            layout::HEADER + HISTORY_MENU_TOTAL_H + 14.0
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

        let pal = palette_with_scheme(prefs.theme_mode, prefs.color_scheme);
        let light = is_light(prefs.theme_mode);
        let anim = self.started_at.elapsed().as_secs_f32();
        let focus = self.focus.clone();
        let focused_chart = match focus { Some(Focus::Chart(i)) => Some((i, self.chart_sample)), _ => None };
        let mut hits = Vec::new();
        let mut charts = Vec::new();
        let mut body_hits = 0..0;
        let mut menu_rect = D2D_RECT_F::default();
        let mut menu_trigger = D2D_RECT_F::default();
        let mut menu_hits = Vec::new();
        let origin = frame.origin;
        let header_icon = popup_icon(&key);
        // First layout obtains the measured hit rectangles. A focus move that reveals a clipped
        // target needs one more paint with the same layout, translated to its new scroll offset.
        for attempt in 0..2 {
            hits.clear();
            charts.clear();
            menu_hits.clear();
            menu_rect = D2D_RECT_F::default();
            menu_trigger = D2D_RECT_F::default();
            let _ = gfx.paint_layered(self.hwnd, frame.width, frame.height, dpi, Some(origin), |g, _, _| {
                menu_trigger = draw_popup_shell(g, prefs, &key, header_icon, &pal, light, p, p, frame.shell_width,
                    frame.shell_height, self.pinned, self.history_menu_open, &mut hits).unwrap_or_default();
                let start = hits.len();
                let mut chart_input = ChartInput {
                    pointer: (!self.history_menu_open)
                        .then_some(self.hover_dip)
                        .flatten()
                        .filter(|&(x, y)| layout::contains(viewport, x, y)),
                    focused: if self.history_menu_open { None } else { focused_chart },
                    charts: &mut charts,
                };
                let x = p + CARD_PAD;
                // A fixed gutter keeps content from shifting when the scroll indicator appears.
                let cw = frame.shell_width - CARD_PAD * 2.0;
                unsafe { g.dc_target.PushAxisAlignedClip(&viewport, D2D1_ANTIALIAS_MODE_ALIASED); }
                let y = viewport.top - self.scroll;
                draw_popup_contents(g, &key, monitor, weather, power, ai, prefs, &pal, light,
                    x, y, cw, &layout, anim, &mut hits, &mut chart_input, page);
                draw_scroll_fades(g, &pal, viewport, self.scroll, max_scroll, footer > 0.0);
                unsafe { g.dc_target.PopAxisAlignedClip(); }
                body_hits = start..hits.len();
                draw_popup_footer(g, &key, weather, power, ai, prefs, &pal, x, viewport.bottom, cw, bottom, page, &mut hits);
                draw_scroll_indicator(g, &pal, viewport, self.scroll, max_scroll);
                let focused = match &focus {
                    Some(f @ Focus::Action(..)) => f.hit(&hits).map(|(i, hit)| (hit.rect, body_hits.contains(&i))),
                    Some(Focus::Chart(i)) => chart_input.charts.get(*i).map(|c| (c.rect, true)),
                    _ => None,
                };
                if !self.history_menu_open {
                    let control = |i: usize| {
                        hits.get(i).map(|hit| (hit.rect, body_hits.contains(&i).then_some(viewport)))
                    };
                    if let Some((rect, clip)) = self.hovered.and_then(control) {
                        let state = if self.pressed == self.hovered { Feedback::Pressed } else { Feedback::Hover };
                        button::draw_feedback(g, &pal, rect, state, clip);
                    }
                    if self.keyboard_focus {
                        if let Some((rect, body)) = focused {
                            button::draw_feedback(g, &pal, rect, Feedback::Focus, body.then_some(viewport));
                        }
                    }
                    if let Some(hit) = self.hovered.and_then(|i| hits.get(i)) {
                        if let Some(rect) = layout::intersects(hit.rect, viewport) {
                            let label = match &hit.action {
                                PopupAction::SelectDevice(key) | PopupAction::OpenSection(key) => {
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
                if self.history_menu_open && menu_trigger.right > menu_trigger.left {
                    let pressed_item = match self.history_menu_pressed {
                        Some(MenuTarget::Item(i)) => Some(i),
                        _ => None,
                    };
                    menu_rect = draw_history_dropdown(
                        g,
                        prefs,
                        &key,
                        monitor.recorded_span_ms(),
                        &pal,
                        light,
                        D2D_RECT_F {
                            left: p,
                            top: p,
                            right: p + frame.shell_width,
                            bottom: p + frame.shell_height,
                        },
                        menu_trigger,
                        self.history_menu_hovered,
                        pressed_item,
                        self.keyboard_focus.then_some(self.history_menu_focus),
                        &mut menu_hits,
                    );
                }
            });
            if attempt > 0 || !self.reveal_focus { break; }
            let target = match self.focus.as_ref() {
                Some(Focus::Chart(i)) => charts.get(*i).map(|c| c.rect),
                Some(f @ Focus::Action(..)) => f.hit(&hits).filter(|(i, _)| body_hits.contains(i)).map(|(_, h)| h.rect),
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
        self.charts = charts;
        self.body_hits = body_hits;
        self.history_menu_rect = menu_rect;
        self.history_menu_trigger = menu_trigger;
        self.history_menu_hits = menu_hits;
        if self.history_menu_open && self.history_menu_hits.is_empty() {
            self.history_menu_open = false;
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
    fn device_footer_uses_the_active_connection_and_short_labels() {
        let mut power = five_devices();
        power.data.as_mut().unwrap().devices[0].receiver = Some("USB".into());
        let receiver = devices::footer_actions(&power, "0", false);
        assert_eq!(receiver, [("管理设备", PopupAction::OpenSettings(DEVICES_KEY.into()))]);
        for id in ["1", "@all"] {
            let actions = devices::footer_actions(&power, id, true);
            assert_eq!(actions[0].0, "管理");
            assert_eq!(actions[1], ("蓝牙", PopupAction::OpenUrl("ms-settings:bluetooth")));
        }
        assert_eq!(devices::footer_actions(&power, "pc", false)[1],
            ("电源设置", PopupAction::OpenUrl("ms-settings:powersleep")));
    }

    #[test]
    fn device_tabs_skip_offline_and_removed_devices_and_stay_in_one_row() {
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
            let mut input = ChartInput { pointer: None, focused: None, charts: &mut popup.charts };
            draw_popup_contents(g, key, &monitor, &weather, &power, &ai, &prefs, &pal, true,
                0.0, 0.0, 250.0, &layout, 0.0, &mut popup.hits, &mut input, 0);
        }).unwrap();
        unsafe { let _ = DeleteDC(dc); }
        popup.body_hits = 0..popup.hits.len();
        let targets: Vec<_> = popup.hits.iter().filter_map(|hit| match &hit.action {
            PopupAction::SelectDevice(key) => Some(key.as_str()),
            _ => None,
        }).collect();
        assert_eq!(targets, ["power:@all", "power:pc", "power:0", "power:2"]);
        let last = popup.hits[3].rect;
        assert!(last.top >= 3.0 && last.bottom <= devices::TABS_HEIGHT - 3.0);
        assert_eq!(devices::name_hint(&gfx, &power, &prefs, "power:2", &popup.hits[3]),
            Some("外设 2 · 名称较长的蓝牙设备"));
        assert_eq!(devices::name_hint(&gfx, &power, &prefs, "power:0", &popup.hits[2]), None);
        assert_eq!(popup.hits.len(), 4);
        assert_eq!(last.top, popup.hits[1].rect.top);
        let (x, y) = ((last.left * 1.75) as i32 + 4, (last.top * 1.75) as i32 + 4);
        popup.pointer_down(x, y);
        assert_eq!(popup.pointer_up(x, y), PopupAction::SelectDevice("power:2".into()));
        popup.focus_next(true);
        let next = PopupAction::SelectDevice("power:0".into());
        assert_eq!(popup.focused_action(), next);
        popup.switch_section("power:0".into(), &gfx, &monitor, &weather, &power, &ai, &prefs);
        assert!(popup.keyboard_focus);
        assert_eq!(popup.focused_action(), next);

        prefs.remove_battery("2");
        let single = body_layout(key, &monitor, &weather, &power, &ai, &prefs, 0);
        assert_eq!(layout.height, single.height);
        assert!(!popup.sync_device_selection(&power, &prefs));
        power.data.as_mut().unwrap().devices.last_mut().unwrap().connected = Some(false);
        assert!(popup.sync_device_selection(&power, &prefs));
        assert_eq!(popup.active_key.as_deref(), Some("power:@all"));
        assert!(popup.focus.is_none());
    }

    #[test]
    fn battery_layout_omits_utilization_and_peripheral_history() {
        let mut power = five_devices();
        let mut prefs = Prefs::default();
        let monitor = MonitorModule::new();
        let weather = WeatherModule::new(&prefs);
        let ai = AiModule::new();
        let layout = |key, power: &PowerModule, prefs: &Prefs| body_layout(key, &monitor, &weather, power, &ai, prefs, 0);
        let pc = layout("power:pc", &power, &prefs);
        assert!(pc.top("watts", 0.0).is_some());
        assert!(pc.top("processes", 0.0).is_none());
        let before = layout("power:0", &power, &prefs);
        assert!(before.top("trend", 0.0).is_none());
        prefs.battery_names.insert("0".into(), "鼠标".into());
        power.sampled_at = Some(chrono::Local::now());
        let full = layout("power:0", &power, &prefs);
        assert_eq!(full.height - before.height, 48.0);
        prefs.toggle_card("power:0", "info");
        let summary = layout("power:0", &power, &prefs);
        assert!(summary.top("info", 0.0).is_none());
        assert_eq!(summary.height, devices::TABS_HEIGHT + devices::SUMMARY_HEIGHT + 12.0);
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
                let mut input = ChartInput { pointer: None, focused: None, charts: &mut Vec::new() };
                draw_popup_contents(g, key, &monitor, &weather, &power, &ai, &prefs, &pal, false,
                    0.0, 0.0, 338.0, &layout, 0.0, &mut hits, &mut input, 0);
            }).unwrap();
            assert_eq!(hits[0].action, PopupAction::SelectDevice("power:@all".into()));
            assert_eq!(hits[1].action, PopupAction::SelectDevice("power:pc".into()));
            if key == "power:pc" {
                assert_eq!(hits.len(), 2);
            }
        }
        unsafe { let _ = DeleteDC(dc); }
    }

    #[test]
    fn network_footer_only_refreshes_visible_details() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};
        let mut prefs = Prefs::default();
        let weather = WeatherModule::new(&prefs);
        let ai = AiModule::new();
        let power = PowerModule::new();
        let gfx = Graphics::new().unwrap();
        let pal = palette_with_scheme(1, 0);
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        let check = |prefs: &Prefs, refresh: bool| {
            let mut hits = Vec::new();
            gfx.paint_dc_buffered(dc, 338, 48, 96.0, |g, _, _| {
                draw_popup_footer(g, "system:NET", &weather, &power, &ai, prefs, &pal,
                    0.0, 0.0, 338.0, 48.0, 0, &mut hits);
            }).unwrap();
            assert_eq!(hits.iter().any(|hit| hit.action == PopupAction::RefreshCurrent), refresh);
            assert!(hits.iter().any(|hit| hit.action == PopupAction::OpenUrl("ms-settings:network-status")));
        };
        prefs.toggle_card("system:NET", "quality");
        check(&prefs, true);
        prefs.toggle_card("system:NET", "interfaces");
        check(&prefs, false);
        prefs.toggle_card("system:NET", "quality");
        check(&prefs, false); // Public IPs have a dedicated query action.
        prefs.toggle_service("google");
        check(&prefs, true);
        prefs.toggle_card("system:NET", "quality");
        check(&prefs, false);
        unsafe { let _ = DeleteDC(dc); }
    }

    #[test]
    fn five_device_fixture_renders_two_pages_with_fixed_footer_at_175_percent() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};

        let power = five_devices();
        let mut prefs = Prefs::default();
        prefs.ui_font_size = 14;
        let weather = WeatherModule::new(&prefs);
        let ai = AiModule::new();
        let anchor = RECT { left: 100, right: 140, top: 728, bottom: 768 };
        let work = RECT { left: 0, right: 1366, top: 0, bottom: 728 };
        let mut gfx = Graphics::new().unwrap();
        gfx.ui_font_scale = prefs.ui_font_scale();
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        assert!(!dc.0.is_null());
        for mode in [1, 2] {
            prefs.theme_mode = mode;
            let pal = palette_with_scheme(mode, 0);
            let (footer, _) = footer_layout("power:@all", &power, &prefs, 0);
            let body = devices::devices_height(&power, &prefs, 0);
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
                    draw_popup_shell(g, &prefs, "power:@all", Icon::Devices, &pal, mode == 1, p, p,
                        frame.shell_width, frame.shell_height, false, false, &mut popup.hits);
                    let start = popup.hits.len();
                    unsafe { g.dc_target.PushAxisAlignedClip(&viewport, D2D1_ANTIALIAS_MODE_ALIASED); }
                    devices::draw_devices(g, None, &pal, &power, &prefs, x, viewport.top - scroll,
                        w, &mut popup.hits, page);
                    unsafe { g.dc_target.PopAxisAlignedClip(); }
                    popup.body_hits = start..popup.hits.len();
                    draw_popup_footer(g, "power:@all", &weather, &power, &ai, &prefs, &pal,
                        x, viewport.bottom, w, bottom, page, &mut popup.hits);
                    draw_scroll_indicator(g, &pal, viewport, scroll, max);
                }).unwrap();
                assert!(popup.hits.iter().any(|h| h.action == PopupAction::Page(1 - page) && h.rect.top >= viewport.bottom));
                let tabs: Vec<_> = popup.hits.iter().filter(|h| matches!(h.action, PopupAction::SelectDevice(_))).collect();
                assert!(tabs.iter().all(|hit| hit.rect.top == tabs[0].rect.top));
                assert_eq!(tabs.last().unwrap().action, PopupAction::SelectDevice("power:3".into()));
                assert!(popup.hits.iter().any(|h| h.action == PopupAction::RefreshCurrent && h.rect.bottom <= bottom));
                for (i, hit) in popup.hits.iter().enumerate() {
                    if popup.body_hits.contains(&i) && layout::intersects(hit.rect, viewport).is_none() {
                        let at = |dip: f32| (dip * 1.75).round() as i32;
                        assert_ne!(popup.hit_index(at((hit.rect.left + hit.rect.right) * 0.5),
                            at((hit.rect.top + hit.rect.bottom) * 0.5)), Some(i));
                    }
                }
                let action = PopupAction::RemoveBattery((if page == 1 { 4 } else if scroll == 0.0 { 1 } else { 3 }).to_string());
                assert!(popup.hits.iter().any(|h| h.action == action && layout::intersects(h.rect, viewport).is_some()));
            }
        }
        unsafe { let _ = DeleteDC(dc); }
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
        prefs.toggle_card("ai:@overview", "summary");
        let samples = [256.0, 285.0, 610.0, 520.0, 1100.0, f64::NAN, 710.0, 390.0, 560.0];
        let other = [120.0, 260.0, 228.0, 510.0, 340.0, 510.0, 434.0, 620.0, 389.0];
        let labels = (0..samples.len()).map(|i| format!("样本 {}", i + 1)).collect::<Vec<_>>();
        for mode in [1, 2] {
            prefs.theme_mode = mode;
            let pal = palette_with_scheme(mode, 0);
            let mut hits = Vec::new();
            let mut charts = Vec::new();
            let mut input = ChartInput { pointer: None, focused: Some((0, Some(3))), charts: &mut charts };
            gfx.paint_dc_buffered(dc, width, height, dpi, |g, _, _| {
                unsafe { g.dc_target.Clear(Some(&hex_color(pal.canvas))); }
                draw_dual_lane_card(g, None, &pal, bounds(12.0, 8.0, 352.0, 180.0),
                    "下载", 560.0, &samples, None, None, &labels, hex_color(pal.chart_blue),
                    "上传", 389.0, &other, None, None, &labels, hex_color(pal.chart_pink),
                    &[], &[], "-5 分钟", &mut input);
                draw_card(g, &pal, bounds(12.0, 188.0, 352.0, 230.0));
                draw_pair_row(g, None, "存储组成", "50% · 25%", 24.0, 194.0, 316.0,
                    hex_color(pal.ink), hex_color(pal.ink), true);
                draw_segmented_bar(g, bounds(24.0, 216.0, 339.0, 221.0), hex_color(pal.track),
                    &[(0.5, hex_color(pal.chart_mint)), (0.25, hex_color(pal.chart_amber))]);
                ai_detail::draw_ai_detail(g, None, &pal, &ai, &prefs, "ai:@overview", 12.0, 238.0,
                    340.0, &mut hits, &mut input);
            }).unwrap();
            assert_eq!(charts.iter().map(|chart| chart.samples).collect::<Vec<_>>(), [9, 9, 7]);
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
        let labels = vec![String::new(); 20];
        let chart = D2D_RECT_F {
            left: 20.0,
            top: 10.0,
            right: 340.0,
            bottom: 110.0,
        };
        let mut charts = Vec::new();
        let mut input = ChartInput {
            pointer: None,
            focused: None,
            charts: &mut charts,
        };
        gfx.paint_dc_buffered(dc, width, height, 96.0, |g, _, _| {
            unsafe { g.dc_target.Clear(Some(&hex_color(pal.card))); }
            draw_trend(
                g,
                None,
                &pal,
                chart,
                &user,
                Some(&kernel),
                0.0,
                100.0,
                hex_color(pal.chart_blue),
                hex_color(pal.chart_pink),
                &labels,
                &mut input,
            );
        })
        .unwrap();

        if check_solid {
            // Only count the system color, including antialiased edges, not gridlines.
            for px in 25..335 {
                assert!((20..94).any(|py| {
                    let [_, g, b, _] = unsafe { GetPixel(dc, px, py).0 }.to_le_bytes();
                    b.saturating_sub(g) > 40
                }), "missing system curve at x={px}");
            }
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
        let labels = vec![String::new(); samples.len()];

        let mut auto_charts = Vec::new();
        let mut full_charts = Vec::new();
        let mut empty_charts = Vec::new();
        gfx.paint_dc_buffered(dc, width, height, 96.0, |g, _, _| {
            let mut input = ChartInput { pointer: None, focused: None, charts: &mut auto_charts };
            draw_percent_trend(
                g, None, &pal, full, &samples, None, 0.0, 40.0,
                hex_color(pal.chart_blue), hex_color(pal.chart_pink), &labels, &mut input,
                TrendStyle::default(), Some("-5 分钟"),
            );
            let mut input = ChartInput { pointer: None, focused: None, charts: &mut full_charts };
            draw_percent_trend(
                g, None, &pal, full, &samples, None, 0.0, 100.0,
                hex_color(pal.chart_blue), hex_color(pal.chart_pink), &labels, &mut input,
                TrendStyle::default(), Some("-5 分钟"),
            );
            let empty = [f64::NAN, f64::NAN];
            let mut input = ChartInput { pointer: None, focused: None, charts: &mut empty_charts };
            draw_percent_trend(
                g, None, &pal, full, &empty, None, 0.0, 100.0,
                hex_color(pal.chart_blue), hex_color(pal.chart_pink), &labels, &mut input,
                TrendStyle::default(), Some("-5 分钟"),
            );
        }).unwrap();

        assert_eq!(auto_charts.len(), 1);
        assert_eq!(full_charts.len(), 1);
        assert!(empty_charts.is_empty());
        assert!(auto_charts[0].rect.right < full.right - 24.0);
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
        assert!(popup.is_history_menu_open());
        assert_eq!(popup.history_menu_focus, 3);
        assert!(!popup.scroll_by(20.0));

        popup.history_menu_trigger = D2D_RECT_F { left: 110.0, top: 23.0, right: 196.0, bottom: 47.0 };
        popup.history_menu_rect = D2D_RECT_F { left: 110.0, top: 51.0, right: 316.0, bottom: 300.0 };
        popup.history_menu_hits = HISTORY_PERIODS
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
        assert_eq!(popup.pointer_up(40, 90), PopupAction::CloseHistoryMenu);

        // Clicking the trigger closes the open dropdown.
        popup.pointer_down(140, 35);
        assert_eq!(popup.pointer_up(140, 35), PopupAction::CloseHistoryMenu);

        // Keyboard navigation wraps cleanly across all 6 options.
        popup.move_history_menu_focus(1);
        assert_eq!(popup.focused_history_menu_action(), PopupAction::SelectHistoryPeriod("system:CPU".into(), 1800));
        popup.set_history_menu_focus(usize::MAX);
        assert_eq!(popup.focused_history_menu_action(), PopupAction::SelectHistoryPeriod("system:CPU".into(), 3600));
        popup.move_history_menu_focus(1);
        assert_eq!(popup.focused_history_menu_action(), PopupAction::SelectHistoryPeriod("system:CPU".into(), 30));

        popup.close_history_menu();
        assert!(!popup.is_history_menu_open());
        assert!(popup.clickable_at(40, 90));
        assert_eq!(popup.focus, Some(Focus::Action(PopupAction::ToggleHistoryMenu, 0)));
    }

    #[test]
    fn compact_history_dropdown_keeps_every_period_visible() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, HDC};

        let mut gfx = Graphics::new().unwrap();
        gfx.ui_font_scale = 14.0 / 12.0;
        let prefs = Prefs::default();
        let pal = palette_with_scheme(1, 0);
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        for (w, h) in [(244.0, 288.0), (208.0, 240.0), (184.0, 202.0)] {
            let shell = D2D_RECT_F { left: 0.0, top: 0.0, right: w, bottom: h };
            let mut hits = Vec::new();
            let mut items = Vec::new();
            gfx.paint_dc_buffered(dc, 500, 600, 192.0, |g, _, _| {
                let trigger = draw_popup_shell(g, &prefs, "system:CPU", Icon::Cpu, &pal, true,
                    0.0, 0.0, w, h, false, true, &mut hits).unwrap();
                assert!(hits.iter().all(|hit| hit.action == PopupAction::ToggleHistoryMenu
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
        unsafe { let _ = DeleteDC(dc); }
    }

    #[test]
    fn timed_slots_insert_gap_breaks_and_format_span_labels() {
        let now = 1_750_000_000_000i64;
        let mk = |ts| HistoryPoint {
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
        };
        let pts = vec![mk(now - 240_000), mk(now - 238_000), mk(now - 10_000), mk(now)];
        let timed = build_timed_slots(&pts, now, 300, 15_000);
        assert_eq!(timed.slots.len(), 5);
        assert_eq!(timed.times.len(), 5);
        assert_eq!(timed.gaps.len(), 1);
        assert!(timed.slots[2].is_none(), "expected synthetic gap break between distant points");
        assert!((timed.times[0] - 0.2).abs() < 0.01);
        assert!((timed.times[4] - 1.0).abs() < 0.01);

        assert_eq!(format_sample_time(now, now, 300), "现在");
        assert_eq!(format_sample_time(now, now - 18_000, 300), "18秒前");
        assert_eq!(format_recorded_span(None), "刚开始记录");
        assert_eq!(format_recorded_span(Some(42 * 60 * 1000)), "已记录 42 分钟");
        assert_eq!(format_recorded_span(Some(3600 * 1000)), "已记录 1 小时");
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
                let trigger = draw_popup_shell(
                    g, &prefs, "system:CPU", Icon::Cpu, &pal, light, pad, pad, shell_w, shell_h,
                    false, true, &mut hits,
                ).expect("system:CPU header must render history trigger pill");
                let mut input = ChartInput { pointer: None, focused: None, charts: &mut charts };
                unsafe { g.dc_target.PushAxisAlignedClip(&viewport, D2D1_ANTIALIAS_MODE_ALIASED); }
                draw_popup_contents(
                    g, "system:CPU", &monitor, &weather, &power, &ai, &prefs, &pal, light,
                    pad + CARD_PAD, viewport.top, cw, &layout, 0.0, &mut hits, &mut input, 0,
                );
                unsafe { g.dc_target.PopAxisAlignedClip(); }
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

        // Also verify long-window visualizations (sleep gap + peak envelope + sqrt network scale)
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
                    draw_popup_shell(g, &prefs, key, popup_icon(key), &pal, true, pad, pad, shell_w, sh, false, false, &mut hits);
                    let mut input = ChartInput { pointer: None, focused: None, charts: &mut charts };
                    unsafe { g.dc_target.PushAxisAlignedClip(&vp, D2D1_ANTIALIAS_MODE_ALIASED); }
                    draw_popup_contents(g, key, &long_mon, &weather, &power, &ai, &prefs, &pal, true,
                        pad + CARD_PAD, vp.top, cw, &ly, 0.0, &mut hits, &mut input, 0);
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
            let mut input = ChartInput { pointer: None, focused: None, charts: &mut light_charts };
            draw_popup_contents(g, "system:CPU", &monitor, &weather, &power, &ai, &prefs, &pal_light,
                true, 12.0, 0.0, 338.0, &light_h, 0.0, &mut hits, &mut input, 0);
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
        use crate::monitor::stats::{InterfaceStat, Snapshot, VolumeInfo};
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
            engines.insert("3D".into(), 28.4);
            engines.insert("VideoDecode".into(), 9.2);
            engines.insert("Copy".into(), 3.1);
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
                gpu: Some(28.0 + 18.0 * (t * 0.3).sin().abs()),
                gpu_temp_c: Some(52.0),
                gpu_power_w: Some(18.2),
                video_memory: Some(2.4 * 1024.0 * 1024.0 * 1024.0),
                video_memory_total: Some(8.0 * 1024.0 * 1024.0 * 1024.0),
                shared_video: Some(0.8 * 1024.0 * 1024.0 * 1024.0),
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
        for (i, snap) in history.into_iter().enumerate() {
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
                charging: true,
                on_ac: true,
            });
        }

        let mut ai = AiModule::new();
        use crate::ai::magpie::{GatewayUsage, UsagePoint};
        ai.connected = true;
        ai.services.push(Service {
            provider: "Codex".into(),
            name: "Codex".into(),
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
                    provider: Some("openai".into()),
                    model: Some("gpt-5.3-codex".into()),
                    input: Some(320_000),
                    output: Some(6_200),
                    ..Default::default()
                },
                UsagePoint {
                    provider: Some("anthropic".into()),
                    model: Some("claude-sonnet-4".into()),
                    input: Some(100_000),
                    output: Some(2_300),
                    ..Default::default()
                },
            ],
            ..Default::default()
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

        let mut gfx = Graphics::new().unwrap();
        if let Ok(size) = std::env::var("STATBAR_PREVIEW_FONT") {
            prefs.ui_font_size = size.parse::<i32>().unwrap().clamp(10, 14);
            gfx.ui_font_scale = prefs.ui_font_scale();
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
            ("disk", "system:DISK"),
            ("net", "system:NET"),
            ("weather", "weather"),
            ("power_pc", "power:pc"),
            ("devices", "power:@all"),
            ("peripheral", "power:vxe-3554-f58a"),
            ("ai", "ai:@overview"),
        ];
        for (mode, mode_name) in [(1, "light"), (2, "dark")] {
            prefs.theme_mode = mode;
            let pal = palette_with_scheme(mode, 0);
            let light = is_light(mode);
            for (tag, key) in pages {
                let (footer, page) = footer_layout(key, &power, &prefs, 0);
                let cw = shell_w - CARD_PAD * 2.0;
                let body_h = body_layout(key, &monitor, &weather, &power, &ai, &prefs, page);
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
                let mut input = ChartInput { pointer: None, focused: None, charts: &mut charts };
                let header_icon = popup_icon(key);
                let bottom = pad + shell_h;
                let viewport = D2D_RECT_F { left: pad, top: pad + layout::HEADER, right: pad + shell_w, bottom: bottom - footer };
                gfx.paint_dc_buffered(dc, phys_w, phys_h, dpi, |g, _, _| {
                    unsafe { g.dc_target.Clear(Some(&hex_color(if light { "#E0E4EC" } else { "#111318" }))); }
                    draw_popup_shell(g, &prefs, key, header_icon, &pal, light, pad, pad, shell_w, shell_h, tag == "cpu", false, &mut hits);
                    unsafe { g.dc_target.PushAxisAlignedClip(&viewport, D2D1_ANTIALIAS_MODE_ALIASED); }
                    draw_popup_contents(g, key, &monitor, &weather, &power, &ai, &prefs, &pal, light,
                        pad + CARD_PAD, viewport.top, cw, &body_h, 0.0, &mut hits, &mut input, page);
                    unsafe { g.dc_target.PopAxisAlignedClip(); }
                    draw_popup_footer(g, key, &weather, &power, &ai, &prefs, &pal, pad + CARD_PAD, viewport.bottom, cw, bottom, page, &mut hits);
                }).unwrap();
                assert!(hits.iter().all(|h| h.rect.bottom <= bottom && h.rect.right <= pad + shell_w
                    && h.rect.left >= pad && h.rect.top >= pad && h.rect.top < h.rect.bottom), "{mode_name} {tag}");
                for (i, hit) in hits.iter().enumerate() {
                    assert!(hits[..i].iter().all(|other| layout::intersects(hit.rect, other.rect).is_none()),
                        "{mode_name} {tag}: overlapping control {:?}", hit.action);
                }
                let has = |f: fn(&PopupAction) -> bool| hits.iter().any(|h| f(&h.action));
                if matches!(tag, "cpu" | "mem" | "disk") {
                    assert!(has(|a| matches!(a, PopupAction::Process(..))), "{tag}");
                }
                if key.starts_with("power:") {
                    assert!(!has(|a| matches!(a, PopupAction::Process(..))));
                    if tag == "peripheral" { assert!(charts.is_empty()); }
                    let tabs: Vec<_> = hits.iter().filter_map(|h| match &h.action {
                        PopupAction::SelectDevice(key) => Some(key.as_str()),
                        _ => None,
                    }).collect();
                    assert_eq!(tabs, ["power:@all", "power:pc", "power:node75hp-19f5-2620", "power:vxe-3554-f58a"]);
                }
                if tag == "net" || (tag == "cpu" && monitor.processor_name() != "CPU") {
                    assert!(has(|a| matches!(a, PopupAction::Copy(_))), "{tag}");
                }
                if tag == "ai" {
                    assert!(!has(|a| matches!(a, PopupAction::Copy(_))));
                    assert!(has(|a| matches!(a, PopupAction::SelectAiProvider(p) if p == "Codex")));
                    assert!(has(|a| matches!(a, PopupAction::SelectAiProvider(p) if p == "Antigravity")));
                    assert!(has(|a| matches!(a, PopupAction::SelectAiPeriod(crate::ai::magpie::MagpiePeriod::Month))));
                    assert!(has(|a| matches!(a, PopupAction::SelectAiMetric(crate::ai::AiActivityMetric::Speed))));
                }
                if tag == "disk" {
                    assert!(has(|a| matches!(a, PopupAction::SelectDisk(None))));
                    assert!(has(|a| matches!(a, PopupAction::SelectDisk(Some(id)) if id == "demo-0")));
                    assert!(has(|a| matches!(a, PopupAction::OpenVolume(v) if v == "C:")));
                }
                if tag == "weather" { assert!(has(|a| matches!(a, PopupAction::OpenCitySearch))); }
                if tag == "net" {
                    let query = hits.iter()
                        .find(|h| matches!(h.action, PopupAction::RefreshNetwork(true)))
                        .unwrap();
                    let mut previous = query.rect;
                    for address in ["203.0.113.10", "198.51.100.42", "2001:db8:abc1:23de:45fa:678b:cdef:1234"] {
                        let row = hits.iter()
                            .find(|h| matches!(&h.action, PopupAction::Copy(ip) if ip == address))
                            .unwrap();
                        assert!(previous.bottom <= row.rect.top, "{mode_name} {address}");
                        previous = row.rect;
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
                        let mut input = ChartInput { pointer: None, focused: None, charts: &mut charts };
                        gfx.paint_dc_buffered(dc, phys_w, phys_h, dpi, |g, _, _| {
                            unsafe { g.dc_target.Clear(Some(&hex_color(if light { "#E0E4EC" } else { "#111318" }))); }
                            draw_popup_shell(g, &prefs, key, header_icon, &pal, light, pad, pad, shell_w, clip_shell_h, false, false, &mut hits);
                            unsafe { g.dc_target.PushAxisAlignedClip(&viewport, D2D1_ANTIALIAS_MODE_ALIASED); }
                            draw_popup_contents(g, key, &monitor, &weather, &power, &ai, &prefs, &pal, light,
                                pad + CARD_PAD, viewport.top - scroll, cw, &body_h, 0.0, &mut hits, &mut input, page);
                            draw_scroll_fades(g, &pal, viewport, scroll, max_scroll, footer > 0.0);
                            unsafe { g.dc_target.PopAxisAlignedClip(); }
                            draw_popup_footer(g, key, &weather, &power, &ai, &prefs, &pal, pad + CARD_PAD, viewport.bottom, cw, bottom, page, &mut hits);
                            draw_scroll_indicator(g, &pal, viewport, scroll, max_scroll);
                        }).unwrap();
                        let slice = unsafe { std::slice::from_raw_parts(bits as *const u8, (phys_w * phys_h * 4) as usize) };
                        if state == "bottom" {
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

fn popup_icon(key: &str) -> Icon {
    if key.starts_with("power:") { Icon::Devices } else { item_icon(key, "") }
}

fn gpu_switcher_height(snap: &Snapshot) -> f32 {
    if snap.gpus.len() > 1 { snap.gpus.len().div_ceil(3) as f32 * tabs::ROW_H } else { 0.0 }
}

const PROCESS_ROW_H: f32 = button::HEIGHT + 4.0;

fn process_card_height(monitor: &MonitorModule, count: usize) -> f32 {
    if !monitor.ranked_apps.is_empty() {
        40.0 + monitor.ranked_apps.len().min(count) as f32 * PROCESS_ROW_H
    } else if monitor.apps_loading {
        72.0
    } else {
        0.0
    }
}

const CPU_TREND_CARD_HEIGHT: f32 = 172.0;
const CPU_HARDWARE_HEIGHT: f32 = button::HEIGHT + 78.0;
const GPU_TREND_CARD_HEIGHT: f32 = 144.0 + button::HEIGHT + 4.0;

#[allow(clippy::too_many_arguments)]
fn draw_popup_shell(
    gfx: &Graphics,
    prefs: &Prefs,
    key: &str,
    icon: Icon,
    pal: &Palette,
    light: bool,
    ox: f32,
    oy: f32,
    w: f32,
    h: f32,
    pinned: bool,
    history_menu_open: bool,
    hits: &mut Vec<PopupHit>,
) -> Option<D2D_RECT_F> {
    let family = prefs.typeface.as_deref();

    let shell = D2D_RECT_F { left: ox, top: oy, right: ox + w, bottom: oy + h };
    if crate::theme::system_high_contrast() {
        gfx.contrast_panel(shell, pal.shell_border, pal.canvas);
    } else {
        for step in 1..=10 {
            let spread = step as f32;
            let alpha = (11.0 - spread) * 0.0025;
            let shadow = D2D_RECT_F { left: ox - spread, top: oy - spread + 2.0,
                right: ox + w + spread, bottom: oy + h + spread + 2.0 };
            if let Ok(b) = gfx.brush(hex_with_alpha("#000000", alpha * if light { 1.0 } else { 1.4 })) {
                unsafe { gfx.dc_target.FillRoundedRectangle(&round_rect(shadow, 8.0 + spread), &b); }
            }
        }
        if let Ok(b) = gfx.brush(hex_color(pal.canvas)) {
            unsafe { gfx.dc_target.FillRoundedRectangle(&round_rect(shell, 8.0), &b); }
        }
        if let Ok(bd) = gfx.brush(hex_color(pal.shell_border)) {
            unsafe { gfx.dc_target.DrawRoundedRectangle(&round_rect(shell, 8.0), &bd, 1.0, None); }
        }
    }

    let badge_rect = D2D_RECT_F {
        left: ox + CARD_PAD, top: oy + 9.0, right: ox + CARD_PAD + 28.0, bottom: oy + 37.0,
    };
    let mut title_left = badge_rect.right + 4.0;
    let mut title_right = ox + w - 108.0;
    let title = match key {
        "system:CPU" => "处理器".into(),
        "system:MEM" => "内存".into(),
        "system:GPU" => "GPU".into(),
        "system:DISK" => "磁盘".into(),
        "system:NET" => "网络".into(),
        "weather" => {
            let rect = D2D_RECT_F { left: badge_rect.left, top: oy + 8.0, right: title_right, bottom: oy + 38.0 };
            let inner = popup_action_row(gfx, pal, rect, Icon::ChevronRight, PopupAction::OpenCitySearch, hits);
            let label_w = measure_ui_text(gfx, family, "切换", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 30.0);
            let title = format!("天气 · {}", prefs.city);
            let title_w = |s: &str| measure_ui_text(gfx, family, s, 18.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 30.0);
            title_right = inner.right - label_w - 8.0;
            if title_w(&title) <= title_right - title_left {
                draw_label(gfx, family, "切换", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING,
                    D2D_RECT_F { left: title_right + 4.0, ..inner }, hex_color(pal.accent));
                title
            } else {
                title_right = inner.right;
                if title_w(&prefs.city) > title_right - title_left { title_left = inner.left; }
                prefs.city.clone()
            }
        }
        k if k.starts_with("power:") => "设备电量".into(),
        k if k.starts_with("ai:") => "AI 用量".into(),
        _ => "详情".into(),
    };
    let mut trigger_rect = None;
    if key.starts_with("system:") && title_right - badge_rect.left >= 28.0 {
        let period = history_period_spec(prefs.period_seconds(key)).pill_label;
        let left = title_left + 8.0
            + measure_ui_text(gfx, family, &title, 18.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 30.0);
        let text_w = measure_ui_text(gfx, family, period, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 30.0);
        let compact = title_right - left < text_w + 30.0;
        let width = if compact { 28.0 } else { text_w + 30.0 };
        if left + width > title_right {
            title_left = badge_rect.left;
        }
        let left = left.min(title_right - width);
        let pill = D2D_RECT_F { left, top: oy + 8.0, right: left + width, bottom: oy + 38.0 };
        let arrow = if history_menu_open { Icon::ChevronUp } else { Icon::ChevronDown };
        let style = ButtonStyle::choice(history_menu_open);
        if compact {
            button::icon(gfx, pal, pill, arrow, style);
        } else {
            let fg_hex = button::face(gfx, pal, pill, style);
            draw_label(
                gfx,
                family,
                period,
                12.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F { left: pill.left + 8.0, right: pill.right - 18.0, ..pill },
                hex_color(fg_hex),
            );
            draw_vector_icon(
                gfx,
                arrow,
                9.5,
                D2D_RECT_F { left: pill.right - 17.0, right: pill.right - 5.0, ..pill },
                hex_color(fg_hex),
            );
        }
        title_right = left - 4.0;
        hits.push(PopupHit { rect: pill, action: PopupAction::ToggleHistoryMenu });
        trigger_rect = Some(pill);
    }
    if badge_rect.right < title_left {
        draw_vector_icon(gfx, icon, 17.0, badge_rect, hex_color(pal.accent));
    }
    draw_label(
        gfx,
        family,
        &title,
        18.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F {
            left: title_left,
            top: oy + 8.0,
            right: title_right,
            bottom: oy + 38.0,
        },
        hex_color(pal.ink),
    );

    let gear_rect = D2D_RECT_F {
        left: ox + w - 104.0,
        top: oy + 9.0,
        right: ox + w - 76.0,
        bottom: oy + 37.0,
    };
    let pin_rect = D2D_RECT_F {
        left: ox + w - 72.0,
        top: oy + 9.0,
        right: ox + w - 44.0,
        bottom: oy + 37.0,
    };
    let close_rect = D2D_RECT_F {
        left: ox + w - 40.0,
        top: oy + 9.0,
        right: ox + w - 12.0,
        bottom: oy + 37.0,
    };

    let settings_target = match key {
        "power:@all" => DEVICES_KEY,
        "ai:@overview" => SOURCES_KEY,
        _ => key,
    }.to_owned();
    let pin_icon = if pinned { Icon::PinFilled } else { Icon::Pin };
    for (rect, icon, action, active) in [
        (gear_rect, Icon::General, PopupAction::OpenSettings(settings_target), false),
        (pin_rect, pin_icon, PopupAction::TogglePin, pinned),
        (close_rect, Icon::Close, PopupAction::Close, false),
    ] {
        let fg = button::segment(gfx, pal, rect, active);
        draw_vector_icon(gfx, icon, 14.0, rect, hex_color(fg));
        hits.push(PopupHit { rect, action });
    }
    trigger_rect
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

fn dropdown_period_hint(period: HistoryPeriod, recorded_span_ms: Option<i64>) -> String {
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
    period.resolution_hint.to_string()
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
    let hc = crate::theme::system_high_contrast();
    let current_secs = prefs.period_seconds(key);
    let footer_text = format!(
        "每 {} 秒采集 · {}",
        prefs.interval.max(1),
        format_recorded_span(recorded_span_ms)
    );
    let row_hints: Vec<String> = HISTORY_PERIODS
        .iter()
        .map(|&p| dropdown_period_hint(p, recorded_span_ms))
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
    let menu_h = HISTORY_MENU_TOTAL_H.min((shell.bottom - trigger.bottom - 10.0).max(0.0));
    let left = trigger
        .left
        .clamp(shell.left + 8.0, (shell.right - menu_w - 8.0).max(shell.left + 8.0));
    let top = (trigger.bottom + 4.0).min((shell.bottom - menu_h - 6.0).max(shell.top + 4.0));
    let menu_rect = D2D_RECT_F {
        left,
        top,
        right: left + menu_w,
        bottom: top + menu_h,
    };

    if hc {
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
            let state = if pressed { Feedback::Pressed } else { Feedback::Hover };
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
    hits: &mut Vec<PopupHit>, charts: &mut ChartInput<'_>, page: usize,
) {
    let family = prefs.typeface.as_deref();
    if key == "weather" {
        draw_weather_detail(gfx, family, pal, light, weather, prefs, x, y, cw, layout, anim_secs);
    } else if key == "power:@all" {
        devices::draw_devices(gfx, family, pal, power, prefs, x, y, cw, hits, page);
    } else if key.starts_with("ai:") {
        ai_detail::draw_ai_detail(gfx, family, pal, ai, prefs, key, x, y, cw, hits, charts);
    } else if let Some(id) = key.strip_prefix("power:") {
        draw_power_detail(gfx, family, pal, power, prefs, id, layout, x, y, cw, hits, charts);
    } else {
        draw_monitor_detail(gfx, family, pal, monitor, prefs, key, x, y, cw, layout, hits, charts);
    }
    if let Some(y) = layout.top("processes", y) {
        draw_process_table_card(gfx, family, pal, monitor, key, prefs.process_count(key), x, y, cw, hits);
    }
}

fn footer_layout(key: &str, power: &PowerModule, prefs: &Prefs, page: usize) -> (f32, usize) {
    if key == "power:@all" {
        devices::footer_layout(power, prefs, page)
    } else if key == "weather"
        || key == "system:NET"
        || key.starts_with("power:")
        || key.starts_with("ai:")
    {
        (layout::FOOTER, 0)
    } else {
        (0.0, 0)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_popup_footer(gfx: &Graphics, key: &str, weather: &WeatherModule, power: &PowerModule,
    ai: &AiModule, prefs: &Prefs, pal: &Palette, x: f32, top: f32, cw: f32, bottom: f32,
    page: usize, hits: &mut Vec<PopupHit>,
) {
    if bottom - top < 30.0 { return; }
    let family = prefs.typeface.as_deref();
    if key == "power:@all" && bottom - top >= layout::PAGING_FOOTER - 1.0 {
        devices::draw_footer(gfx, family, pal, power, prefs, x, top + 3.0, cw, hits, page);
    }
    let refresh_w = (measure_ui_text(gfx, family, "刷新中…", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 30.0) + 16.0).clamp(72.0, 92.0);
    let (items, loading): (Vec<(&str, PopupAction)>, _) = match key {
        "weather" => (vec![("Open-Meteo", PopupAction::OpenUrl("https://open-meteo.com/"))], weather.loading),
        k if k.starts_with("power:") => {
            let link_w = measure_ui_text(gfx, family, "蓝牙设置", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 30.0) + 26.0;
            let compact = (cw - refresh_w) * 0.5 - 8.0 < link_w;
            (devices::footer_actions(power, k.trim_start_matches("power:"), compact), power.is_loading())
        }
        k if k.starts_with("ai:") => (vec![("AI 服务", PopupAction::OpenSettings(SOURCES_KEY.into()))], ai.is_loading()),
        "system:NET" => (vec![("网络设置", PopupAction::OpenUrl("ms-settings:network-status"))], false),
        _ => return,
    };
    let y = bottom - 39.0;
    let per_max = ((cw - refresh_w) / items.len() as f32 - 8.0).max(0.0);
    let mut left = x;
    for (text, action) in items {
        let extra = if matches!(action, PopupAction::OpenUrl(_)) { 38.0 } else { 24.0 };
        let w_btn = (measure_ui_text(gfx, family, text, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 30.0) + extra)
            .clamp(78.0, 132.0)
            .min(per_max);
        let btn_rect = D2D_RECT_F { left, top: y, right: left + w_btn, bottom: y + 30.0 };
        popup_button(gfx, family, pal, text, btn_rect, action, false, hits);
        left += w_btn + 8.0;
    }
    if key == "system:NET" && !network::can_refresh(prefs) {
        return;
    }
    let rect = D2D_RECT_F { left: x + cw - refresh_w, top: y, right: x + cw, bottom: y + button::HEIGHT };
    if key == "weather" {
        if let Some(data) = &weather.data {
            let status_rect = D2D_RECT_F {
                left,
                top: y,
                right: rect.left - 8.0,
                bottom: y + 30.0,
            };
            if status_rect.right - status_rect.left >= 40.0 {
                let status = data.updated_hhmm();
                draw_label_tabular(
                    gfx,
                    family,
                    &status,
                    11.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                    status_rect,
                    hex_color(pal.muted),
                );
            }
        }
    }
    if loading {
        button::text(gfx, family, pal, rect, "刷新中…", ButtonStyle::Disabled);
    } else {
        popup_button(gfx, family, pal, "刷新", rect, PopupAction::RefreshCurrent, true, hits);
    }
}

fn round_rect(rect: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect, radiusX: radius, radiusY: radius }
}

fn draw_vertical_fade(g: &Graphics, rect: D2D_RECT_F, color_hex: &str, top_to_bottom: bool) {
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return;
    }
    let stops = if top_to_bottom {
        [
            D2D1_GRADIENT_STOP { position: 0.0, color: hex_with_alpha(color_hex, 1.0) },
            D2D1_GRADIENT_STOP { position: 0.42, color: hex_with_alpha(color_hex, 0.78) },
            D2D1_GRADIENT_STOP { position: 1.0, color: hex_with_alpha(color_hex, 0.0) },
        ]
    } else {
        [
            D2D1_GRADIENT_STOP { position: 0.0, color: hex_with_alpha(color_hex, 0.0) },
            D2D1_GRADIENT_STOP { position: 0.58, color: hex_with_alpha(color_hex, 0.78) },
            D2D1_GRADIENT_STOP { position: 1.0, color: hex_with_alpha(color_hex, 1.0) },
        ]
    };
    let Ok(collection) = (unsafe {
        g.dc_target
            .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
    }) else {
        return;
    };
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: D2D_POINT_2F { x: rect.left, y: rect.top },
        endPoint: D2D_POINT_2F { x: rect.left, y: rect.bottom },
    };
    if let Ok(brush) = unsafe { g.dc_target.CreateLinearGradientBrush(&props, None, &collection) } {
        unsafe {
            g.dc_target.FillRectangle(&rect, &brush);
        }
    }
}

fn draw_scroll_fades(
    g: &Graphics,
    pal: &Palette,
    viewport: D2D_RECT_F,
    scroll: f32,
    max_scroll: f32,
    has_footer: bool,
) {
    if max_scroll <= 0.5 || crate::theme::system_high_contrast() {
        return;
    }
    let view_h = viewport.bottom - viewport.top;
    let left = viewport.left + 1.0;
    let right = viewport.right - 1.0;
    if right <= left || view_h <= 0.0 { return; }

    // Fade only the edge with hidden content. The fixed footer needs no separator.
    if scroll > 1.0 {
        let top = viewport.top;
        let bottom = top + 26.0f32.min(view_h * 0.25);
        draw_vertical_fade(g, D2D_RECT_F { left, top, right, bottom }, pal.canvas, true);
    }
    if max_scroll - scroll > 1.0 {
        let bottom = if has_footer { viewport.bottom } else { (viewport.bottom - 4.0).max(viewport.top) };
        let top = (bottom - 30.0f32.min(view_h * 0.28)).max(viewport.top);
        draw_vertical_fade(g, D2D_RECT_F { left, top, right, bottom }, pal.canvas, false);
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
) {
    if let Some(ref f) = weather.data {
        let c = &f.current;
        let hour_idx = f.current_hour_index();
        let uv = hour_idx.and_then(|i| f.hourly.uv_index.get(i).copied().flatten());
        let dew = hour_idx.and_then(|i| f.hourly.dew_point_2m.get(i).copied().flatten());

        let hero_h = 140.0;
        draw_card(
            gfx,
            pal,
            D2D_RECT_F {
                left: x,
                top: y,
                right: x + cw,
                bottom: y + hero_h,
            },
        );
        draw_label_tabular(
            gfx,
            family,
            &format!("{:.1}°", c.temperature_2m),
            36.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F {
                left: x + CARD_PAD,
                top: y + 8.0,
                right: x + cw - 82.0,
                bottom: y + 58.0,
            },
            hex_color(pal.ink),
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
            x + cw - 70.0,
            y + 10.0,
            56.0,
            light,
            prefs.color_scheme,
            anim,
        );
        draw_card_header(
            gfx,
            family,
            pal,
            describe_code(c.weather_code),
            &format!("体感 {:.1}°", c.apparent_temperature),
            x + CARD_PAD,
            y + 64.0,
            cw - CARD_PAD * 2.0,
        );
        let uv_text = uv
            .map(|v| format!("紫外线指数 {:.1}", v))
            .unwrap_or_else(|| {
                format!(
                    "最高 {:.0}°",
                    f.daily.temperature_2m_max.first().copied().unwrap_or(0.0)
                )
            });
        draw_pair_row(
            gfx,
            family,
            &format!("风速 {:.1} m/s", c.wind_speed_10m),
            &uv_text,
            x + CARD_PAD,
            y + 88.0,
            cw - CARD_PAD * 2.0,
            hex_color(pal.muted),
            hex_color(pal.muted),
            false,
        );
        let dew_text = dew.map(|v| format!("露点 {:.1}°", v)).unwrap_or_else(|| {
            format!(
                "最低 {:.0}°",
                f.daily.temperature_2m_min.first().copied().unwrap_or(0.0)
            )
        });
        draw_pair_row(
            gfx,
            family,
            &dew_text,
            &format!("湿度 {}%", c.relative_humidity_2m),
            x + CARD_PAD,
            y + 112.0,
            cw - CARD_PAD * 2.0,
            hex_color(pal.muted),
            hex_color(pal.muted),
            false,
        );

        let start = hour_idx.map(|i| i + 1).unwrap_or(0);
        let compact = cw < 288.0;
        if let Some(y) = layout.top("hourly", y) {
            let hourly_h = 124.0;
            draw_card(
                gfx,
                pal,
                D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + cw,
                    bottom: y + hourly_h,
                },
            );
            draw_card_header(
                gfx,
                family,
                pal,
                "逐小时预报",
                if compact { "降水概率 (%)" } else { "百分比为降水概率" },
                x + CARD_PAD,
                y + 8.0,
                cw - CARD_PAD * 2.0,
            );
            let count = (f.hourly.time.len() - start).min(7);
            let slot_w = (cw - 16.0) / count.max(1) as f32;
            let row_top = y + 26.0;
            let time_end = if compact { 13 } else { 16 };
            for k in 0..count {
                let idx = start + k;
                let sx = x + 8.0 + k as f32 * slot_w;
                let hour = f.hourly.time[idx].get(11..time_end).unwrap_or("");
                draw_label(
                    gfx,
                    family,
                    hour,
                    11.5,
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
                    11.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    D2D_RECT_F {
                        left: sx,
                        top: row_top + 22.0,
                        right: sx + slot_w,
                        bottom: row_top + 40.0,
                    },
                    hex_color(pal.accent),
                );
                draw_weather_icon(
                    gfx,
                    f.hourly.weather_code[idx],
                    f.hourly.is_day[idx],
                    sx + (slot_w - 20.0) * 0.5,
                    row_top + 45.0,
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
                        top: row_top + 70.0,
                        right: sx + slot_w,
                        bottom: row_top + 92.0,
                    },
                    hex_color(pal.ink),
                );
            }
        }

        if let Some(y) = layout.top("daily", y) {
            let days = f.daily.time.len().min(5);
            let daily_h = 42.0 + days as f32 * 28.0;
            draw_card(
                gfx,
                pal,
                D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + cw,
                    bottom: y + daily_h,
                },
            );
            let rain_left = x + cw * if compact { 0.50 } else { 0.52 };
            let range_left = x + cw * 0.67;
            let condition_left = x + if compact { 54.0 } else { 88.0 };
            draw_label(
                gfx,
                family,
                "五日预报",
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F {
                    left: x + CARD_PAD,
                    top: y + 10.0,
                    right: rain_left - 4.0,
                    bottom: y + 30.0,
                },
                hex_color(pal.ink),
            );
            draw_label(
                gfx,
                family,
                "降水",
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                D2D_RECT_F {
                    left: rain_left,
                    top: y + 10.0,
                    right: range_left - 4.0,
                    bottom: y + 30.0,
                },
                hex_color(pal.muted),
            );
            draw_label(
                gfx,
                family,
                if compact { "低 / 高" } else { "最低 / 最高" },
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                D2D_RECT_F {
                    left: range_left,
                    top: y + 10.0,
                    right: x + cw - CARD_PAD,
                    bottom: y + 30.0,
                },
                hex_color(pal.muted),
            );
            for i in 0..days {
                let dy = y + 36.0 + i as f32 * 28.0;
                let lbl = weekday_zh(&f.daily.time[i], i);
                draw_label(
                    gfx,
                    family,
                    &lbl,
                    if compact { 11.0 } else { 12.5 },
                    if i == 0 {
                        DWRITE_FONT_WEIGHT_SEMI_BOLD
                    } else {
                        DWRITE_FONT_WEIGHT_NORMAL
                    },
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    D2D_RECT_F {
                        left: x + CARD_PAD,
                        top: dy,
                        right: if compact { condition_left - 4.0 } else { x + 64.0 },
                        bottom: dy + 24.0,
                    },
                    hex_color(pal.ink),
                );
                if !compact {
                    draw_weather_icon(gfx, f.daily.weather_code[i], 1, x + 64.0, dy + 3.0, 18.0,
                        light, prefs.color_scheme, None);
                }
                draw_label(
                    gfx,
                    family,
                    describe_code(f.daily.weather_code[i]),
                    if compact { 10.5 } else { 12.0 },
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    D2D_RECT_F {
                        left: condition_left,
                        top: dy,
                        right: rain_left - 4.0,
                        bottom: dy + 24.0,
                    },
                    hex_color(pal.muted),
                );
                let rain = f
                    .daily
                    .precipitation_probability_max
                    .get(i)
                    .copied()
                    .flatten()
                    .map(|p| format!("{p}%"))
                    .unwrap_or_else(|| "—".into());
                draw_label_tabular(
                    gfx,
                    family,
                    &rain,
                    if compact { 10.5 } else { 12.0 },
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                    D2D_RECT_F {
                        left: rain_left,
                        top: dy,
                        right: range_left - 4.0,
                        bottom: dy + 24.0,
                    },
                    hex_color(pal.accent),
                );
                draw_label_tabular(
                    gfx,
                    family,
                    &format!(
                        "{:.0}°{}{:.0}°",
                        f.daily.temperature_2m_min[i], if compact { "/" } else { " / " }, f.daily.temperature_2m_max[i]
                    ),
                    if compact { 11.0 } else { 12.5 },
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                    D2D_RECT_F {
                        left: range_left,
                        top: dy,
                        right: x + cw - CARD_PAD,
                        bottom: dy + 24.0,
                    },
                    hex_color(pal.ink),
                );
            }
        }
    } else {
        draw_card(
            gfx,
            pal,
            D2D_RECT_F {
                left: x,
                top: y,
                right: x + cw,
                bottom: y + 60.0,
            },
        );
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
            D2D_RECT_F {
                left: x,
                top: y,
                right: x + cw,
                bottom: y + 60.0,
            },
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
            D2D_RECT_F {
                left: x + 4.0,
                top: y,
                right: x + cw - 4.0,
                bottom: y + 18.0,
            },
            hex_color(pal.warning),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_power_detail(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    power: &PowerModule,
    prefs: &Prefs,
    dev_id: &str,
    layout: &BodyLayout,
    x: f32,
    y: f32,
    cw: f32,
    hits: &mut Vec<PopupHit>,
    charts: &mut ChartInput<'_>,
) {
    let Some(ref info) = power.data else {
        draw_card(
            gfx,
            pal,
            D2D_RECT_F {
                left: x,
                top: y,
                right: x + cw,
                bottom: y + 60.0,
            },
        );
        draw_label(
            gfx,
            family,
            "正在读取电源与设备电量…",
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            D2D_RECT_F {
                left: x,
                top: y,
                right: x + cw,
                bottom: y + 60.0,
            },
            hex_color(pal.muted),
        );
        return;
    };

    let origin = y;
    let devices = info.ordered_devices(prefs);
    devices::draw_tabs(gfx, pal, prefs, &devices, dev_id, x, origin, cw, hits);
    let y = origin + devices::TABS_HEIGHT;
    if dev_id == "pc" {
        let level = info.level();
        let low = !info.charging() && level.is_some_and(|v| v <= prefs.low_battery_threshold);
        let ring_col = if low { pal.warning } else if info.charging() { pal.success } else { chart_mark(pal.chart_mint, pal) };
        let big_ring = MeterStyle {
            shape: MeterKind::Ring as i32,
            weight: 2,
            diameter: Some(74),
            ..Default::default()
        };

        let inner = D2D_RECT_F { left: x, top: y, right: x + cw, bottom: y + 116.0 };
        draw_card(gfx, pal, inner);
        let compact = cw < 256.0 * gfx.ui_font_scale;
        if info.no_battery() {
            let supply = info.supply_text();
            draw_label_tabular(
                gfx,
                family,
                supply,
                22.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F {
                    left: inner.left + CARD_PAD,
                    top: y + 20.0,
                    right: inner.right - CARD_PAD,
                    bottom: y + 54.0,
                },
                hex_color(pal.ink),
            );
            draw_label(
                gfx,
                family,
                "未检测到内置电池",
                12.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F {
                    left: inner.left + CARD_PAD,
                    top: y + 60.0,
                    right: inner.right - CARD_PAD,
                    bottom: y + 84.0,
                },
                hex_color(pal.muted),
            );
        } else if info.health().is_some() {
            let lx = inner.left + cw * 0.25 - 37.0;
            let rx = inner.left + cw * 0.75 - 37.0;
            draw_meter(
                gfx,
                &big_ring,
                ring_col,
                level.map(|v| v as f64),
                lx,
                y + 10.0,
                74.0,
                74.0,
                is_light(prefs.theme_mode),
                false,
            );
            draw_meter(
                gfx,
                &big_ring,
                pal.chart_blue,
                info.health(),
                rx,
                y + 10.0,
                74.0,
                74.0,
                is_light(prefs.theme_mode),
                false,
            );
            draw_label_tabular(
                gfx,
                family,
                &level.map_or("—".into(), |v| format!("{v}%")),
                16.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F {
                    left: lx,
                    top: y + 23.0,
                    right: lx + 74.0,
                    bottom: y + 46.0,
                },
                hex_color(pal.ink),
            );
            draw_label(
                gfx,
                family,
                "电量",
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F {
                    left: lx,
                    top: y + 46.0,
                    right: lx + 74.0,
                    bottom: y + 62.0,
                },
                hex_color(pal.muted),
            );
            draw_label_tabular(
                gfx,
                family,
                &format_percent(info.health()),
                16.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F {
                    left: rx,
                    top: y + 23.0,
                    right: rx + 74.0,
                    bottom: y + 46.0,
                },
                hex_color(pal.ink),
            );
            draw_label(
                gfx,
                family,
                "健康度",
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F {
                    left: rx,
                    top: y + 46.0,
                    right: rx + 74.0,
                    bottom: y + 62.0,
                },
                hex_color(pal.muted),
            );
            draw_label(
                gfx,
                family,
                info.supply_text(),
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F {
                    left: inner.left,
                    top: y + 90.0,
                    right: inner.left + cw * 0.5,
                    bottom: y + 110.0,
                },
                hex_color(pal.muted),
            );
            let cap_sub = match (info.full_mwh, info.design_mwh) {
                (Some(f), Some(d)) => {
                    format!("{:.1} / {:.1} Wh", f as f64 / 1000.0, d as f64 / 1000.0)
                }
                _ => "电池健康度".into(),
            };
            draw_label_tabular(
                gfx,
                family,
                &cap_sub,
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F {
                    left: inner.left + cw * 0.5,
                    top: y + 90.0,
                    right: inner.right,
                    bottom: y + 110.0,
                },
                hex_color(pal.muted),
            );
        } else {
            draw_meter(
                gfx,
                &big_ring,
                ring_col,
                level.map(|v| v as f64),
                inner.left + 22.0,
                y + 21.0,
                74.0,
                74.0,
                is_light(prefs.theme_mode),
                false,
            );
            draw_label_tabular(
                gfx,
                family,
                &level.map_or("—".into(), |v| format!("{v}%")),
                16.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F {
                    left: inner.left + 22.0,
                    top: y + 21.0,
                    right: inner.left + 96.0,
                    bottom: y + 95.0,
                },
                hex_color(pal.ink),
            );
            draw_label(
                gfx,
                family,
                "本机电池",
                14.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F {
                    left: inner.left + 114.0,
                    top: y + 32.0,
                    right: inner.right - CARD_PAD,
                    bottom: y + 56.0,
                },
                hex_color(pal.ink),
            );
            draw_label(
                gfx,
                family,
                info.supply_text(),
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F {
                    left: inner.left + 114.0,
                    top: y + 58.0,
                    right: inner.right - CARD_PAD,
                    bottom: y + 80.0,
                },
                hex_color(pal.muted),
            );
        }

        if let Some(y) = layout.top("watts", origin) {
            // Card 2: Current Power + Power History
            let card2_h = 128.0;
            draw_card(
                gfx,
                pal,
                D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + cw,
                    bottom: y + card2_h,
                },
            );
            let latest = power.watt_history.back();
            let src_lbl = latest.map_or("功率", |s| s.source_label());
            let cur_w_text = latest.map_or_else(|| "—".into(), |sample| format!("{:.1} W", sample.total_w));
            let peak_w = observed_peak(power.watt_history.iter().map(|s| s.total_w));
            let peak_label = if compact { "峰" } else { "峰值" };
            let header_right = peak_w.map_or_else(|| format!("{peak_label} —"), |peak| format!("{peak_label} {peak:.1} W"));
            let inner_w = cw - CARD_PAD * 2.0;
            let lbl_w = measure_ui_text(gfx, family, src_lbl, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 22.0)
                .min(inner_w * 0.36);
            let peak_w_dip = (measure_ui_text(gfx, family, &header_right, 11.5, DWRITE_FONT_WEIGHT_NORMAL, 22.0) + 3.0)
                .min(inner_w * 0.38);
            let val_left = x + CARD_PAD + lbl_w + if compact { 4.0 } else { 8.0 };
            let peak_left = (x + cw - CARD_PAD - peak_w_dip).max(val_left + 44.0);
            draw_label(
                gfx,
                family,
                src_lbl,
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F {
                    left: x + CARD_PAD,
                    top: y + 8.0,
                    right: x + CARD_PAD + lbl_w + 2.0,
                    bottom: y + 30.0,
                },
                hex_color(pal.ink),
            );
            draw_label_tabular(
                gfx,
                family,
                &cur_w_text,
                if compact { 13.0 } else { 16.0 },
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F {
                    left: val_left,
                    top: y + 6.0,
                    right: (peak_left - 6.0).max(val_left + 12.0),
                    bottom: y + 32.0,
                },
                hex_color(pal.ink),
            );
            draw_label_tabular(
                gfx,
                family,
                &header_right,
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                D2D_RECT_F {
                    left: peak_left,
                    top: y + 8.0,
                    right: x + cw - CARD_PAD,
                    bottom: y + 30.0,
                },
                hex_color(pal.muted),
            );

            let chart_rect = D2D_RECT_F {
                left: x + CARD_PAD,
                top: y + 36.0,
                right: x + cw - CARD_PAD,
                bottom: y + if compact { 80.0 } else { 94.0 },
            };
            draw_power_trend(gfx, family, pal, chart_rect, &power.watt_history, charts);

            let col_w = if compact { inner_w } else { (inner_w - 12.0) * 0.5 };
            let (left_lbl, left_val, left_col, right_lbl, right_val, right_col) = match latest {
                Some(s) if s.battery_w.map_or(false, |b| b < -0.2) => {
                    let rem = if info.remaining_seconds > 0 && info.remaining_seconds != u32::MAX {
                        format!(
                            "{}h {}m",
                            info.remaining_seconds / 3600,
                            (info.remaining_seconds % 3600) / 60
                        )
                    } else {
                        "—".into()
                    };
                    (
                        "电池放电",
                        format!("{:.1} W", s.battery_w.unwrap().abs()),
                        pal.chart_blue,
                        "预计可用",
                        rem,
                        pal.chart_mint,
                    )
                }
                Some(s) if s.battery_w.map_or(false, |b| b > 0.2) => {
                    let comp = match (s.cpu_w, s.gpu_w) {
                        (Some(c), Some(g)) => format!("{:.1} W", c + g),
                        (Some(c), None) => format!("{c:.1} W"),
                        (None, Some(g)) => format!("{g:.1} W"),
                        _ => "—".into(),
                    };
                    (
                        "电池充电",
                        format!("{:.1} W", s.battery_w.unwrap()),
                        pal.chart_mint,
                        "CPU+GPU",
                        comp,
                        pal.chart_blue,
                    )
                }
                Some(s) => (
                    "CPU 功耗",
                    s.cpu_w.map_or("—".into(), |w| format!("{w:.1} W")),
                    pal.chart_blue,
                    "GPU 功耗",
                    s.gpu_w.map_or("—".into(), |w| format!("{w:.1} W")),
                    pal.chart_amber,
                ),
                None => ("CPU 功耗", "—".into(), pal.chart_blue, "GPU 功耗", "—".into(), pal.chart_amber),
            };
            draw_stat_dot(
                gfx,
                family,
                left_lbl,
                &left_val,
                x + CARD_PAD,
                y + if compact { 82.0 } else { 100.0 },
                col_w,
                hex_color(left_col),
                pal,
            );
            draw_stat_dot(
                gfx,
                family,
                right_lbl,
                &right_val,
                x + cw - CARD_PAD - col_w,
                y + if compact { 102.0 } else { 100.0 },
                col_w,
                hex_color(right_col),
                pal,
            );
        }

        if let Some(y) = layout.top("capacity", origin) {
            // Card 3: Energy Mode & Battery Capacity Bar
            let cap_h = if info.no_battery() {
                64.0
            } else if info.health().is_some() {
                120.0
            } else {
                64.0
            };
            draw_card(
                gfx,
                pal,
                D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + cw,
                    bottom: y + cap_h,
                },
            );
            draw_pair_row(
                gfx,
                family,
                "供电状态",
                if low {
                    "电池供电 · 低电量"
                } else if info.saver == 1 && info.ac_line == 0 {
                    "电池供电 · 节电模式"
                } else {
                    info.supply_text()
                },
                x + CARD_PAD,
                y + 10.0,
                cw - CARD_PAD * 2.0,
                hex_color(pal.muted),
                hex_color(pal.ink),
                true,
            );
            if !info.no_battery() {
                let cap_right = match (info.remaining_mwh, info.full_mwh) {
                    (Some(r), Some(f)) if f > 0 => {
                        format!("{:.1} / {:.1} Wh", r as f64 / 1000.0, f as f64 / 1000.0)
                    }
                    _ => info.supply_text().into(),
                };
                draw_pair_row(
                    gfx,
                    family,
                    "当前 / 满充容量",
                    &cap_right,
                    x + CARD_PAD,
                    y + 34.0,
                    cw - CARD_PAD * 2.0,
                    hex_color(pal.muted),
                    hex_color(pal.ink),
                    false,
                );
                if let (Some(rem), Some(full), Some(des)) =
                    (info.remaining_mwh, info.full_mwh, info.design_mwh)
                {
                    if des > 0 {
                        let rem_f = (rem.max(0) as f32 / des as f32).clamp(0.0, 1.0);
                        let full_extra = ((full - rem).max(0) as f32 / des as f32).clamp(0.0, 1.0);
                        draw_segmented_bar(
                            gfx,
                            D2D_RECT_F {
                                left: x + CARD_PAD,
                                top: y + 60.0,
                                right: x + cw - CARD_PAD,
                                bottom: y + 68.0,
                            },
                            hex_color(pal.track),
                            &[
                                (rem_f, hex_color(pal.chart_mint)),
                                (full_extra, hex_color(pal.chart_blue)),
                            ],
                        );
                        draw_pair_row(
                            gfx,
                            family,
                            &format!("设计容量 {:.1} Wh", des as f64 / 1000.0),
                            &format!("损耗 {:.1}%", (100.0 - info.health().unwrap_or(100.0)).max(0.0)),
                            x + CARD_PAD,
                            y + 73.0,
                            cw - CARD_PAD * 2.0,
                            hex_color(pal.muted),
                            hex_color(pal.muted),
                            false,
                        );
                        let third = (cw - CARD_PAD * 2.0 - 12.0) / 3.0;
                        for (idx, (lbl, fill, border)) in [
                            (if compact { "当前" } else { "当前电量" }, hex_color(pal.chart_mint), None),
                            (if compact { "可充" } else { "可充余量" }, hex_color(pal.chart_blue), None),
                            (if compact { "损耗" } else { "容量损耗" }, hex_color(pal.track), Some(hex_color(pal.muted))),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let lx = x + CARD_PAD + idx as f32 * (third + 6.0);
                            draw_stat_swatch(gfx, family, lbl, "", lx, y + 95.0, third, fill, border, pal);
                        }
                    }
                }
            } else {
                draw_pair_row(
                    gfx,
                    family,
                    "内置电池",
                    "未检测到内置电池",
                    x + CARD_PAD,
                    y + 34.0,
                    cw - CARD_PAD * 2.0,
                    hex_color(pal.muted),
                    hex_color(pal.muted),
                    false,
                );
            }
        }

        // Card 4: Peripheral Battery Quick Preview
        if let Some(y) = layout.top("devices", origin) {
            let ph = 38.0 + devices.len().min(2) as f32 * 34.0;
            draw_card(
                gfx,
                pal,
                D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + cw,
                    bottom: y + ph,
                },
            );
            let count = format!("共 {} 台", devices.len());
            draw_card_header(gfx, family, pal, "外设电量", &count, x + CARD_PAD, y + 8.0, cw - CARD_PAD * 2.0);
            for (i, d) in devices.iter().take(2).enumerate() {
                let ry = y + 34.0 + i as f32 * 34.0;
                let rect = D2D_RECT_F { left: x + 6.0, top: ry - 2.0, right: x + cw - 6.0, bottom: ry + 28.0 };
                let inner = popup_action_row(gfx, pal, rect, Icon::ChevronRight,
                    PopupAction::OpenSection(format!("power:{}", d.id)), hits);
                draw_compact_device_bar(gfx, prefs, pal, inner.left, ry, inner.right - inner.left, d);
            }
        }
        return;
    }

    if let Some(dev) = devices.into_iter().find(|d| d.id == dev_id) {
        devices::draw_detail(gfx, pal, power, prefs, dev, x, y, cw, layout.top("info", origin));
    }
}

fn draw_compact_device_bar(
    gfx: &Graphics,
    prefs: &Prefs,
    pal: &Palette,
    x: f32,
    y: f32,
    w: f32,
    dev: &crate::power::Peripheral,
) {
    let (ink, col, _) = devices::level_colors(pal, prefs, dev.level, dev.charging, dev.cached);
    let right_txt = match (dev.level, dev.charging) {
        (Some(v), _) if dev.cached => format!("上次记录 · {v}%"),
        (Some(v), true) => format!("{} · 充电 {v}%", dev.link_badge()),
        (Some(v), false) => format!("{} · {v}%", dev.link_badge()),
        _ => dev.state_text(),
    };
    draw_pair_row(
        gfx,
        prefs.typeface.as_deref(),
        devices::display_name(dev, prefs),
        &right_txt,
        x,
        y,
        w,
        hex_color(pal.ink),
        hex_color(ink),
        true,
    );
    let Some(level) = dev.level else { return };
    draw_segmented_bar(
        gfx,
        D2D_RECT_F {
            left: x,
            top: y + 20.0,
            right: x + w,
            bottom: y + 25.0,
        },
        hex_color(pal.track),
        &[(
            (level as f32 / 100.0).clamp(0.0, 1.0),
            hex_color(col),
        )],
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
    let timed = build_timed_slots(&query.points, query.now_ms, query.effective_window_secs, query.gap_ms);
    let axis_start_text = format_axis_start(&query);
    let axis_start = Some(axis_start_text.as_str());
    let fixed_scale = prefs.fixed_scale.iter().any(|k| k == key);
    let time_of = |pt: &HistoryPoint| format_sample_time(query.now_ms, pt.ts, query.effective_window_secs);

    match key {
        "system:CPU" => {
            let peak = observed_peak(query.points.iter().filter_map(|p| p.cpu_peak()));
            let max_y = if fixed_scale {
                100.0
            } else {
                ((peak.unwrap_or(0.0) / 10.0).ceil() * 10.0).clamp(10.0, 100.0)
            };

            // Card 1: load, temperature and trend
            draw_card(
                gfx,
                pal,
                D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + cw,
                    bottom: y + CPU_TREND_CARD_HEIGHT,
                },
            );
            let meta_left = draw_load_reading(gfx, family, pal, x + CARD_PAD, y, snap.cpu, snap.cpu_temp_c, "系统 ");
            if let Some(f) = snap.frequency_mhz.filter(|&f| f > 0.0) {
                let ghz = f / 1000.0;
                let label = if x + cw - CARD_PAD - meta_left < 90.0 * gfx.ui_font_scale {
                    format!("{ghz:.2}GHz")
                } else {
                    format!("频率 {ghz:.2} GHz")
                };
                draw_label_tabular(
                    gfx,
                    family,
                    &label,
                    11.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                    D2D_RECT_F {
                        left: meta_left,
                        top: y + 12.0,
                        right: x + cw - CARD_PAD,
                        bottom: y + 32.0,
                    },
                    hex_color(pal.muted),
                );
            }
            let mut user_vals = Vec::with_capacity(timed.slots.len());
            let mut kern_vals = Vec::with_capacity(timed.slots.len());
            let mut cpu_peaks = Vec::with_capacity(timed.slots.len());
            let mut labels = Vec::with_capacity(timed.slots.len());
            for slot in &timed.slots {
                if let Some(p) = slot {
                    let u = p.user_avg();
                    let k = p.kernel_avg();
                    let pk = p.cpu_peak();
                    user_vals.push(u.unwrap_or(f64::NAN));
                    kern_vals.push(k.unwrap_or(f64::NAN));
                    cpu_peaks.push(pk.unwrap_or(f64::NAN));
                    let avg_total = u.unwrap_or(0.0) + k.unwrap_or(0.0);
                    let pk_note = match (query.is_aggregated, pk) {
                        (true, Some(mx)) if mx > avg_total + 2.0 => format!(" · 峰 {}", format_percent_precise(Some(mx))),
                        _ => String::new(),
                    };
                    labels.push(format!(
                        "{} · 程序 {} · 系统 {}{pk_note}",
                        time_of(p),
                        format_percent_precise(u),
                        format_percent_precise(k)
                    ));
                } else {
                    user_vals.push(f64::NAN);
                    kern_vals.push(f64::NAN);
                    cpu_peaks.push(f64::NAN);
                    labels.push(String::new());
                }
            }
            let user_color = data_color(pal.chart_blue);
            let kern_color = hex_color(pal.chart_pink);
            draw_percent_trend(
                gfx,
                family,
                pal,
                D2D_RECT_F {
                    left: x + CARD_PAD,
                    top: y + 42.0,
                    right: x + cw - CARD_PAD,
                    bottom: y + 134.0,
                },
                &user_vals,
                Some(&kern_vals),
                0.0,
                max_y,
                user_color,
                kern_color,
                &labels,
                charts,
                TrendStyle {
                    times: &timed.times,
                    gaps: &timed.gaps,
                    peak_upper: query.is_aggregated.then_some(cpu_peaks.as_slice()),
                    fill_area: true,
                    mid_guide: true,
                },
                axis_start,
            );
            let half = (cw - CARD_PAD * 2.0 - 12.0) * 0.5;
            draw_stat_dot(
                gfx,
                family,
                "程序",
                &format_percent_precise(snap.cpu.map(|_| snap.user)),
                x + CARD_PAD,
                y + 142.0,
                half,
                user_color,
                pal,
            );
            draw_stat_dot(
                gfx,
                family,
                "系统",
                &format_percent_precise(snap.cpu.map(|_| snap.kernel)),
                x + CARD_PAD + half + 12.0,
                y + 142.0,
                half,
                kern_color,
                pal,
            );

            if let Some(y) = layout.top("cores", y) {
                // Card 2: P-Core (left) / E-Core (right) Vertical Load Bars
                let cores = aggregate_cores(snap, monitor.core_topology());
                let mut by_class: BTreeMap<u8, Vec<f64>> = BTreeMap::new();
                for &(_, cls, load) in &cores {
                    by_class.entry(cls).or_default().push(load);
                }
                let max_class = by_class.keys().copied().max().unwrap_or(0);
                let hybrid = by_class.len() > 1;
                let core_h = 84.0 + by_class.len().max(1) as f32 * 22.0;
                draw_card(
                    gfx,
                    pal,
                    D2D_RECT_F {
                        left: x,
                        top: y,
                        right: x + cw,
                        bottom: y + core_h,
                    },
                );
                draw_card_header(
                    gfx,
                    family,
                    pal,
                    "核心占用",
                    &format!("{} 核心", cores.len()),
                    x + CARD_PAD,
                    y + 10.0,
                    cw - CARD_PAD * 2.0,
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
                            left: x + CARD_PAD,
                            top: y + 36.0,
                            right: x + cw - CARD_PAD,
                            bottom: y + 70.0,
                        },
                        hex_color(pal.muted),
                    );
                } else {
                    let bar_area_w = cw - CARD_PAD * 2.0;
                    let n = cores.len() as f32;
                    let group_sep = if hybrid { (bar_area_w / n * 0.6).min(5.0) } else { 0.0 };
                    let used = group_sep * by_class.len().saturating_sub(1) as f32;
                    let bw = (bar_area_w - used).max(0.0) / (n + (n - 1.0) / 3.0);
                    let gap = bw / 3.0;
                    let top_y = y + 36.0;
                    let bar_h = 34.0;
                    let mut cur_x = x + CARD_PAD;
                    let mut prev_cls: Option<u8> = None;
                    let p_core_col = data_color(pal.chart_blue);
                    let e_core_col = checked_mark(hex_color(pal.chart_mint), pal.card, pal.ink);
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
                        let rad = 2.0f32.min(bw * 0.5);
                        if let Ok(tb) = gfx.brush(hex_with_alpha(pal.track, 0.55)) {
                            unsafe {
                                gfx.dc_target
                                    .FillRoundedRectangle(&round_rect(track_rect, rad), &tb);
                            }
                        }
                        if fh >= 1.0 {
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
                let mut gy = y + 78.0;
                let p_core_col = data_color(pal.chart_blue);
                let e_core_col = checked_mark(hex_color(pal.chart_mint), pal.card, pal.ink);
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
                        x + CARD_PAD,
                        gy,
                        cw - CARD_PAD * 2.0,
                        if !hybrid || fast { p_core_col } else { e_core_col },
                        pal,
                    );
                    gy += 22.0;
                }
            }
            if let Some(y) = layout.top("hardware", y) {
                // Card 4: Hardware Info Footer
                draw_card(
                    gfx,
                    pal,
                    D2D_RECT_F {
                        left: x,
                        top: y,
                        right: x + cw,
                        bottom: y + CPU_HARDWARE_HEIGHT,
                    },
                );
                let rect = D2D_RECT_F { left: x + 6.0, top: y + 5.0, right: x + cw - 6.0, bottom: y + 5.0 + button::HEIGHT };
                draw_model_name(gfx, family, pal, monitor.processor_name(), rect, hits);
                let (sensor_lbl, sensor_val) = match (snap.cpu_temp_c, snap.cpu_power_w) {
                    (Some(_), Some(w)) => ("CPU 功耗", format!("{w:.1} W")),
                    (Some(t), None) => ("系统温度", format!("{t:.0}°C")),
                    (None, Some(w)) => ("CPU 功耗", format!("{w:.1} W")),
                    (None, None) => ("传感器", "系统未提供数据".into()),
                };
                draw_pair_row(
                    gfx,
                    family,
                    sensor_lbl,
                    &sensor_val,
                    x + CARD_PAD,
                    rect.bottom + 3.0,
                    cw - CARD_PAD * 2.0,
                    hex_color(pal.muted),
                    hex_color(pal.ink),
                    false,
                );
                let up = WindowsStats::uptime_duration().as_secs();
                draw_pair_row(
                    gfx,
                    family,
                    "近期最高",
                    &format_percent_precise(peak),
                    x + CARD_PAD,
                    rect.bottom + 25.0,
                    cw - CARD_PAD * 2.0,
                    hex_color(pal.muted),
                    hex_color(pal.ink),
                    false,
                );
                draw_pair_row(
                    gfx,
                    family,
                    "已开机时间",
                    &format_uptime(up),
                    x + CARD_PAD,
                    rect.bottom + 47.0,
                    cw - CARD_PAD * 2.0,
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

            // Cache and nonpaged pool are not additional slices of physical RAM.
            let card1_h = 136.0;
            draw_card(
                gfx,
                pal,
                D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + cw,
                    bottom: y + card1_h,
                },
            );
            let left = x + CARD_PAD;
            let right = x + cw - CARD_PAD;
            let half = (right - left - 12.0) * 0.5;
            let second = left + half + 12.0;
            let compact = cw < 256.0 * gfx.ui_font_scale;
            let bytes = |value: Option<f64>| value.map_or_else(|| "—".into(), |v| format_bytes(v, compact));
            let total = bytes(mem_pct.map(|_| snap.total_memory));
            draw_label_tabular(gfx, family, &format_percent(mem_pct), 20.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F { left, top: y + 6.0, right: left + 78.0, bottom: y + 38.0 }, hex_color(pal.ink));
            let total_label = if compact { format!("共 {total}") } else { format!("内存 · 共 {total}") };
            draw_label_tabular(gfx, family, &total_label, 13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING,
                D2D_RECT_F { left: left + 82.0, top: y + 10.0, right, bottom: y + 34.0 }, hex_color(pal.ink));

            let track = hex_color(pal.track);
            let used = bar_mark(data_color(pal.chart_purple), track);
            if let Some(pct) = mem_pct {
                draw_segmented_bar(gfx, D2D_RECT_F { left, top: y + 44.0, right, bottom: y + 56.0 },
                    track, &[(pct as f32 / 100.0, used)]);
            }
            draw_stat_dot(gfx, family, "已用", &bytes(mem_pct.map(|_| snap.memory)),
                left, y + 64.0, half, used, pal);
            draw_stat_swatch(gfx, family, "可用", &bytes(mem_pct.map(|_| snap.total_memory - snap.memory)),
                second, y + 64.0, half, track, Some(hex_color(pal.muted)), pal);
            if let Ok(line) = gfx.brush(hex_color(pal.line)) {
                unsafe { gfx.dc_target.DrawLine(D2D_POINT_2F { x: left, y: y + 94.0 },
                    D2D_POINT_2F { x: right, y: y + 94.0 }, &line, 1.0, None); }
            }
            for (xx, label, value) in [
                (left, if compact { "缓存" } else { "系统缓存" }, snap.cache),
                (second, if compact { "非分页" } else { "内核常驻" }, snap.nonpaged),
            ] {
                draw_pair_row(gfx, family, label, &bytes(value), xx, y + 104.0, half,
                    hex_color(pal.muted), hex_color(pal.ink), true);
            }

            if let Some(y) = layout.top("commit", y) {
                // Card 2: Dedicated System Commit Card (Physical RAM + Pagefile)
                let card2_h = 74.0;
                draw_card(
                    gfx,
                    pal,
                    D2D_RECT_F {
                        left: x,
                        top: y,
                        right: x + cw,
                        bottom: y + card2_h,
                    },
                );
                let comm_right = match (snap.committed, snap.commit_limit) {
                    (Some(c), Some(l)) => format!(
                        "{} · {} / {}",
                        format_percent(commit_pct),
                        format_bytes(c, compact),
                        format_bytes(l, compact)
                    ),
                    _ => "—".into(),
                };
                draw_card_header(
                    gfx,
                    family,
                    pal,
                    if compact { "已提交" } else { "已提交内存" },
                    &comm_right,
                    x + CARD_PAD,
                    y + 10.0,
                    cw - CARD_PAD * 2.0,
                );
                if let Some(pct) = commit_pct {
                    draw_segmented_bar(gfx, D2D_RECT_F { left, top: y + 36.0, right, bottom: y + 43.0 },
                        track, &[(pct as f32 / 100.0, hex_color(pal.chart_pink))]);
                }
                let comm_avail = match (snap.committed, snap.commit_limit) {
                    (Some(c), Some(l)) if compact => format!("可用 {}", format_bytes((l - c).max(0.0), true)),
                    (Some(c), Some(l)) => format!("剩余可用 {}", format_bytes((l - c).max(0.0), false)),
                    _ => "—".into(),
                };
                draw_pair_row(
                    gfx,
                    family,
                    "已分配 / 上限",
                    &comm_avail,
                    x + CARD_PAD,
                    y + 48.0,
                    cw - CARD_PAD * 2.0,
                    hex_color(pal.muted),
                    hex_color(pal.muted),
                    false,
                );
            }
            if let Some(y) = layout.top("trend", y) {
                // Card 4: Dynamic Memory Trend
                let trend_h = 136.0;
                draw_card(
                    gfx,
                    pal,
                    D2D_RECT_F {
                        left: x,
                        top: y,
                        right: x + cw,
                        bottom: y + trend_h,
                    },
                );
                let mut mem_vals = Vec::with_capacity(timed.slots.len());
                let mut mem_peaks = Vec::with_capacity(timed.slots.len());
                let mut labels = Vec::with_capacity(timed.slots.len());
                for slot in &timed.slots {
                    if let Some(p) = slot {
                        let pct = p.mem_pct_avg();
                        let pk = p.mem_pct_peak();
                        mem_vals.push(pct.unwrap_or(f64::NAN));
                        mem_peaks.push(pk.unwrap_or(f64::NAN));
                        let reading = match (pct, p.mem_bytes) {
                            (Some(pct), Some(bytes)) => format!(
                                "{} ({})",
                                format_bytes(bytes, false),
                                format_percent_precise(Some(pct))
                            ),
                            (Some(pct), None) => format_percent_precise(Some(pct)),
                            _ => "暂无数据".into(),
                        };
                        let pk_note = match (query.is_aggregated, pct, pk) {
                            (true, Some(avg), Some(mx)) if mx > avg + 1.0 => format!(" · 峰 {}", format_percent_precise(Some(mx))),
                            _ => String::new(),
                        };
                        labels.push(format!("{} · 内存 {reading}{pk_note}", time_of(p)));
                    } else {
                        mem_vals.push(f64::NAN);
                        mem_peaks.push(f64::NAN);
                        labels.push(String::new());
                    }
                }
                let mem_peak = observed_peak(query.points.iter().filter_map(|p| p.mem_pct_peak()));
                let (y_min, y_max) = if fixed_scale || mem_peak.is_none() {
                    (0.0, 100.0)
                } else {
                    let raw_min = mem_vals.iter().copied().filter(|v| v.is_finite()).fold(100.0f64, f64::min);
                    let raw_max = mem_vals.iter().copied().filter(|v| v.is_finite()).fold(0.0f64, f64::max)
                        .max(mem_peak.unwrap_or(0.0));
                    let span = (raw_max - raw_min).max(2.0);
                    let pad = (span * 0.35).max(0.8);
                    let mut lo = (raw_min - pad).floor().max(0.0);
                    let mut hi = (raw_max + pad).ceil().min(100.0);
                    if hi - lo < 4.0 {
                        let mid = ((raw_min + raw_max) * 0.5).clamp(2.0, 98.0);
                        lo = (mid - 2.0).floor().max(0.0);
                        hi = (lo + 4.0).min(100.0);
                    }
                    (lo, hi)
                };
                let peak_lbl = format!("峰值 {}", format_percent_precise(mem_peak));
                draw_card_header(
                    gfx,
                    family,
                    pal,
                    "内存趋势",
                    &peak_lbl,
                    x + CARD_PAD,
                    y + 10.0,
                    cw - CARD_PAD * 2.0,
                );
                draw_percent_trend(
                    gfx,
                    family,
                    pal,
                    D2D_RECT_F {
                        left: x + CARD_PAD,
                        top: y + 36.0,
                        right: x + cw - CARD_PAD,
                        bottom: y + trend_h - 8.0,
                    },
                    &mem_vals,
                    None,
                    y_min,
                    y_max,
                    data_color(pal.chart_purple),
                    hex_color(pal.chart_pink),
                    &labels,
                    charts,
                    TrendStyle {
                        times: &timed.times,
                        gaps: &timed.gaps,
                        peak_upper: query.is_aggregated.then_some(mem_peaks.as_slice()),
                        fill_area: true,
                        mid_guide: true,
                    },
                    axis_start,
                );
            }
        }
        "system:GPU" => {
            let gpu_idx = monitor.active_gpu.min(snap.gpus.len().saturating_sub(1));
            let active_gpu = snap.gpu_at(gpu_idx);
            let gpu_load = active_gpu.map(|g| g.load).unwrap_or(snap.gpu);
            let gpu_temp = active_gpu.map(|g| g.temp_c).unwrap_or(snap.gpu_temp_c);
            let gpu_power = active_gpu.map(|g| g.power_w).unwrap_or(snap.gpu_power_w);
            let gpu_vram = active_gpu.map(|g| g.video_memory).unwrap_or(snap.video_memory);
            let gpu_vram_total = active_gpu
                .map(|g| g.video_memory_total)
                .unwrap_or(snap.video_memory_total);
            let gpu_shared = active_gpu.map(|g| g.shared_video).unwrap_or(snap.shared_video);
            let gpu_engines = active_gpu.map(|g| &g.engines).unwrap_or(&snap.engines);
            let gpu_model = active_gpu
                .map(|g| g.name.as_str())
                .or_else(|| monitor.gpu_name())
                .unwrap_or("显卡");

            let luid = active_gpu.map(|g| g.luid.as_str());
            let mut gpu_vals = Vec::with_capacity(timed.slots.len());
            let mut gpu_peaks = Vec::with_capacity(timed.slots.len());
            let mut labels = Vec::with_capacity(timed.slots.len());
            let mut peak: Option<f64> = None;
            for slot in &timed.slots {
                if let Some(sample) = slot {
                    let (load, load_max, temp) = sample.gpu_readings(luid);
                    gpu_vals.push(load.unwrap_or(f64::NAN));
                    gpu_peaks.push(load_max.unwrap_or(f64::NAN));
                    if let Some(v) = load_max.filter(|v| v.is_finite() && *v >= 0.0) {
                        peak = Some(peak.map_or(v, |m| m.max(v)));
                    }
                    let t_part = temp.map(|t| format!(" · {t:.0}°C")).unwrap_or_default();
                    let pk_note = match (query.is_aggregated, load, load_max) {
                        (true, Some(avg), Some(mx)) if mx > avg + 2.0 => format!(" · 峰 {}", format_percent_precise(Some(mx))),
                        _ => String::new(),
                    };
                    labels.push(format!("{} · GPU {}{t_part}{pk_note}", time_of(sample), format_percent_precise(load)));
                } else {
                    gpu_vals.push(f64::NAN);
                    gpu_peaks.push(f64::NAN);
                    labels.push(String::new());
                }
            }
            let max_y = if fixed_scale {
                100.0
            } else {
                ((peak.unwrap_or(0.0) / 10.0).ceil() * 10.0).clamp(10.0, 100.0)
            };

            // Card 1: Optional multi-GPU switcher + GPU Utilization + Temp + Power + Model Name
            let multi_gpu = snap.gpus.len() > 1;
            let switcher_h = gpu_switcher_height(snap);
            let card1_h = GPU_TREND_CARD_HEIGHT + switcher_h;
            draw_card(
                gfx,
                pal,
                D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + cw,
                    bottom: y + card1_h,
                },
            );
            if multi_gpu {
                let count = snap.gpus.len().min(3);
                let width = (cw - CARD_PAD * 2.0) / count as f32;
                for (row, adapters) in snap.gpus.chunks(count).enumerate() {
                    let top = y + 8.0 + row as f32 * tabs::ROW_H;
                    let left = x + CARD_PAD;
                    let r = D2D_RECT_F { left, top, right: left + adapters.len() as f32 * width,
                        bottom: top + tabs::HEIGHT };
                    let mut group = button::Tabs::new(gfx, family, pal, r);
                    for (col, adapter) in adapters.iter().enumerate() {
                        let i = row * count + col;
                        let rect = group.item(left + (col + 1) as f32 * width,
                            &short_gpu_name(&adapter.name), i == gpu_idx);
                        hits.push(PopupHit { rect, action: PopupAction::SelectGpu(i) });
                    }
                }
            }
            let body_y = y + switcher_h;
            let meta_left = draw_load_reading(gfx, family, pal, x + CARD_PAD, body_y, gpu_load, gpu_temp, "");
            draw_label_tabular(
                gfx,
                family,
                &format!("峰值 {}", format_percent_precise(peak)),
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                D2D_RECT_F {
                    left: meta_left,
                    top: body_y + 12.0,
                    right: x + cw - CARD_PAD,
                    bottom: body_y + 32.0,
                },
                hex_color(pal.muted),
            );
            draw_percent_trend(
                gfx,
                family,
                pal,
                D2D_RECT_F {
                    left: x + CARD_PAD,
                    top: body_y + 42.0,
                    right: x + cw - CARD_PAD,
                    bottom: body_y + 140.0,
                },
                &gpu_vals,
                None,
                0.0,
                max_y,
                data_color(pal.chart_amber),
                hex_color(pal.chart_pink),
                &labels,
                charts,
                TrendStyle {
                    times: &timed.times,
                    gaps: &timed.gaps,
                    peak_upper: query.is_aggregated.then_some(gpu_peaks.as_slice()),
                    fill_area: true,
                    mid_guide: true,
                },
                axis_start,
            );
            let mut model_rect = D2D_RECT_F {
                left: x + 6.0, top: body_y + 144.0, right: x + cw - 6.0,
                bottom: body_y + 144.0 + button::HEIGHT,
            };
            if let Some(watts) = gpu_power {
                let power = format!("{watts:.1} W");
                let width = measure_ui_text(gfx, family, &power, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, button::HEIGHT);
                let right = x + cw - CARD_PAD;
                let power_rect = D2D_RECT_F { left: right - width - 4.0, right, ..model_rect };
                draw_label_tabular(gfx, family, &power, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_TEXT_ALIGNMENT_TRAILING, power_rect, hex_color(pal.ink));
                model_rect.right = power_rect.left - 4.0;
            }
            draw_model_name(gfx, family, pal, gpu_model, model_rect, hits);

            if let Some(y) = layout.top("vram", y) {
                // Card 2: Dedicated / Shared VRAM Card
                let card2_h = 90.0;
                draw_card(
                    gfx,
                    pal,
                    D2D_RECT_F {
                        left: x,
                        top: y,
                        right: x + cw,
                        bottom: y + card2_h,
                    },
                );
                let dedicated = data_color(pal.chart_amber);
                let shared = hex_color(pal.chart_purple);
                let total = gpu_vram_total.filter(|&t| t > 0.0);
                let compact = cw < 256.0 * gfx.ui_font_scale;
                let (title, summary, segments) = match (gpu_vram, total, gpu_shared) {
                    (Some(used), Some(limit), _) => (
                        "专用显存",
                        format!("{} · {} / {}", format_percent(Some(used * 100.0 / limit)),
                            format_bytes(used, compact), format_bytes(limit, compact)),
                        vec![((used / limit) as f32, dedicated)],
                    ),
                    (Some(d), None, Some(s)) if d + s > 0.0 => (
                        "显存分布", format!("共 {}", format_bytes(d + s, false)),
                        vec![((d / (d + s)) as f32, dedicated), ((s / (d + s)) as f32, shared)],
                    ),
                    (Some(_), None, Some(_)) => ("显存使用", "共 0 B".into(), vec![]),
                    (None, _, None) => ("显存使用", "暂无数据".into(), vec![]),
                    _ => ("显存使用", "部分数据不可用".into(), vec![]),
                };
                draw_card_header(gfx, family, pal, title, &summary, x + CARD_PAD, y + 10.0, cw - CARD_PAD * 2.0);
                if !segments.is_empty() {
                    draw_segmented_bar_styled(gfx, D2D_RECT_F {
                        left: x + CARD_PAD, top: y + 36.0, right: x + cw - CARD_PAD, bottom: y + 45.0,
                    }, hex_color(pal.track), hex_color(pal.card), &segments);
                }
                let half = (cw - CARD_PAD * 2.0 - 12.0) * 0.5;
                draw_stat_dot(
                    gfx,
                    family,
                    if compact { "专用" } else { "专用显存" },
                    &gpu_vram.map_or("—".into(), |v| format_bytes(v, compact)),
                    x + CARD_PAD,
                    y + 56.0,
                    half,
                    data_color(pal.chart_amber),
                    pal,
                );
                draw_stat_dot(
                    gfx,
                    family,
                    if compact { "共享" } else { "共享显存" },
                    &gpu_shared.map_or("—".into(), |v| format_bytes(v, compact)),
                    x + CARD_PAD + half + 12.0,
                    y + 56.0,
                    half,
                    hex_color(pal.chart_purple),
                    pal,
                );
            }

            if let Some(y) = layout.top("engines", y) {
                // Card 3: Human-Readable GPU Engines with Inline Load Bars
                let engines = format_gpu_engines(gpu_engines);
                let eng_h = if engines.is_empty() {
                    66.0
                } else {
                    42.0 + engines.len() as f32 * 24.0
                };
                draw_card(
                    gfx,
                    pal,
                    D2D_RECT_F {
                        left: x,
                        top: y,
                        right: x + cw,
                        bottom: y + eng_h,
                    },
                );
                let active_eng = engines.iter().filter(|e| e.2 >= 0.5).count();
                draw_card_header(
                    gfx,
                    family,
                    pal,
                    "图形引擎",
                    &if engines.is_empty() {
                        String::new()
                    } else if active_eng > 0 {
                        format!("{active_eng} 项活跃")
                    } else {
                        "空闲".into()
                    },
                    x + CARD_PAD,
                    y + 10.0,
                    cw - CARD_PAD * 2.0,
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
                            left: x + CARD_PAD,
                            top: y + 32.0,
                            right: x + cw - CARD_PAD,
                            bottom: y + eng_h - 8.0,
                        },
                        hex_color(pal.muted),
                    );
                } else {
                    let dot_rad = 3.0;
                    for (i, (label, col_kind, val)) in engines.iter().enumerate() {
                        let ey = y + 34.0 + i as f32 * 24.0;
                        let col = match col_kind {
                            0 => pal.chart_blue,
                            1 => pal.chart_purple,
                            2 => pal.chart_mint,
                            3 => pal.chart_coral,
                            4 => pal.chart_pink,
                            _ => pal.chart_amber,
                        };
                        if let Ok(b) = gfx.brush(hex_color(col)) {
                            unsafe {
                                gfx.dc_target.FillRoundedRectangle(
                                    &round_rect(
                                        D2D_RECT_F {
                                            left: x + CARD_PAD,
                                            top: ey + 7.0,
                                            right: x + CARD_PAD + 6.0,
                                            bottom: ey + 13.0,
                                        },
                                        dot_rad,
                                    ),
                                    &b,
                                );
                            }
                        }
                        draw_label(
                            gfx,
                            family,
                            label,
                            12.0,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            DWRITE_TEXT_ALIGNMENT_LEADING,
                            D2D_RECT_F {
                                left: x + CARD_PAD + 11.0,
                                top: ey,
                                right: x + CARD_PAD + 94.0,
                                bottom: ey + 20.0,
                            },
                            hex_color(if *val >= 0.5 { pal.ink } else { pal.muted }),
                        );
                        let bar_l = x + CARD_PAD + 98.0;
                        let bar_r = x + cw - CARD_PAD - 48.0;
                        draw_segmented_bar(
                            gfx,
                            D2D_RECT_F {
                                left: bar_l,
                                top: ey + 7.0,
                                right: bar_r,
                                bottom: ey + 13.0,
                            },
                            hex_color(pal.track),
                            &[((*val as f32 / 100.0).clamp(0.0, 1.0), hex_color(col))],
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
                                right: x + cw - CARD_PAD,
                                bottom: ey + 20.0,
                            },
                            hex_color(if *val >= 0.5 { pal.ink } else { pal.muted }),
                        );
                    }
                }
            }
        }
        "system:DISK" => {
            for id in ["trend", "disks", "volumes"] {
                if let Some(top) = layout.top(id, y) {
                    disks::draw(gfx, family, pal, monitor, prefs, id, x, top, cw, hits, charts);
                }
            }
        }
        _ => {
            // Network Popup: Upload top / Download bottom (matching taskbar), hardware-priority totals
            let include_virtual = prefs.network_all_interfaces;
            let mut up_vals = Vec::with_capacity(timed.slots.len());
            let mut down_vals = Vec::with_capacity(timed.slots.len());
            let mut up_peaks = Vec::with_capacity(timed.slots.len());
            let mut down_peaks = Vec::with_capacity(timed.slots.len());
            let mut up_labels = Vec::with_capacity(timed.slots.len());
            let mut down_labels = Vec::with_capacity(timed.slots.len());
            let mut up_peak: Option<f64> = None;
            let mut down_peak: Option<f64> = None;
            for slot in &timed.slots {
                if let Some(p) = slot {
                    let (u_avg, u_max) = p.net_up(include_virtual);
                    let (d_avg, d_max) = p.net_down(include_virtual);
                    up_vals.push(u_avg);
                    down_vals.push(d_avg);
                    up_peaks.push(u_max);
                    down_peaks.push(d_max);
                    if u_max.is_finite() && u_max >= 0.0 {
                        up_peak = Some(up_peak.map_or(u_max, |m| m.max(u_max)));
                    }
                    if d_max.is_finite() && d_max >= 0.0 {
                        down_peak = Some(down_peak.map_or(d_max, |m| m.max(d_max)));
                    }
                    let ts_lbl = time_of(p);
                    let u_pk_note = if query.is_aggregated && u_max > u_avg * 1.2 + 1024.0 {
                        format!(" (峰 {})", format_speed(Some(u_max)))
                    } else {
                        String::new()
                    };
                    let d_pk_note = if query.is_aggregated && d_max > d_avg * 1.2 + 1024.0 {
                        format!(" (峰 {})", format_speed(Some(d_max)))
                    } else {
                        String::new()
                    };
                    up_labels.push(format!("{ts_lbl} · 上传 {}{u_pk_note}", format_speed(Some(u_avg))));
                    down_labels.push(format!("{ts_lbl} · 下载 {}{d_pk_note}", format_speed(Some(d_avg))));
                } else {
                    up_vals.push(f64::NAN);
                    down_vals.push(f64::NAN);
                    up_peaks.push(f64::NAN);
                    down_peaks.push(f64::NAN);
                    up_labels.push(String::new());
                    down_labels.push(String::new());
                }
            }

            let card1_h = network::TREND_HEIGHT;
            draw_dual_lane_card(
                gfx,
                family,
                pal,
                D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + cw,
                    bottom: y + card1_h,
                },
                "上传",
                snap.effective_net_up(include_virtual),
                &up_vals,
                up_peak,
                query.is_aggregated.then_some(up_peaks.as_slice()),
                &up_labels,
                hex_color(pal.chart_pink),
                "下载",
                snap.effective_net_down(include_virtual),
                &down_vals,
                down_peak,
                query.is_aggregated.then_some(down_peaks.as_slice()),
                &down_labels,
                hex_color(pal.chart_blue),
                &timed.times,
                &timed.gaps,
                &axis_start_text,
                charts,
            );
            for id in ["interfaces", "quality"] {
                if let Some(top) = layout.top(id, y) {
                    network::draw(gfx, family, pal, monitor, prefs, id, x, top, cw, hits);
                }
            }
            if let Some(y) = layout.top("totals", y) {
                // Match the upload/download order and colors of the two trend lanes.
                let (recv, sent) = snap.effective_net_totals(include_virtual);
                let half = (cw - CARD_PAD * 2.0 - 12.0) * 0.5;
                let compact = half < 124.0 * gfx.ui_font_scale;
                let tot_h = network::TOTALS_HEIGHT;
                draw_card(
                    gfx,
                    pal,
                    D2D_RECT_F {
                        left: x,
                        top: y,
                        right: x + cw,
                        bottom: y + tot_h,
                    },
                );
                draw_stat_dot(
                    gfx,
                    family,
                    if compact { "上传" } else { "累计上传" },
                    &format_bytes(sent, compact),
                    x + CARD_PAD,
                    y + (tot_h - 20.0) * 0.5,
                    half,
                    hex_color(pal.chart_pink),
                    pal,
                );
                draw_stat_dot(
                    gfx,
                    family,
                    if compact { "下载" } else { "累计下载" },
                    &format_bytes(recv, compact),
                    x + CARD_PAD + half + 12.0,
                    y + (tot_h - 20.0) * 0.5,
                    half,
                    hex_color(pal.chart_blue),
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
    monitor: &MonitorModule,
    key: &str,
    count: usize,
    x: f32,
    y: f32,
    cw: f32,
    hits: &mut Vec<PopupHit>,
) {
    let mode = match key { "system:MEM" => 1, "system:DISK" => 2, _ => 0 };
    let ch = process_card_height(monitor, count);
    draw_card(
        gfx,
        pal,
        D2D_RECT_F {
            left: x,
            top: y,
            right: x + cw,
            bottom: y + ch,
        },
    );
    let (head, col_lbl) = match mode {
        1 => ("内存占用排行", "内存"),
        2 => ("磁盘读写排行", "读 / 写"),
        _ => ("CPU 占用排行", "CPU"),
    };
    draw_card_header(
        gfx,
        family,
        pal,
        head,
        col_lbl,
        x + CARD_PAD,
        y + 10.0,
        cw - CARD_PAD * 2.0,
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
                left: x + CARD_PAD,
                top: y + 34.0,
                right: x + cw - CARD_PAD,
                bottom: y + ch - 8.0,
            },
            hex_color(pal.muted),
        );
        return;
    }
    for (i, app) in monitor.ranked_apps.iter().take(count).enumerate() {
        let top = y + 34.0 + i as f32 * PROCESS_ROW_H;
        let rect = D2D_RECT_F { left: x + 6.0, top, right: x + cw - 6.0, bottom: top + 30.0 };
        let inner = popup_action_row(gfx, pal, rect, Icon::ChevronRight,
            PopupAction::Process(app.pid, app.created, app.name.clone()), hits);
        let ry = top + 5.0;
        let icon_rect = D2D_RECT_F { top: ry + 3.0, bottom: ry + 17.0, right: inner.left + 14.0, ..inner };
        if let Some(ref bgra) = app.icon_bgra {
            gfx.draw_bgra_icon(bgra, 16, 16, icon_rect);
        } else {
            draw_vector_icon(gfx, Icon::AppDefault, 13.0, icon_rect, hex_color(pal.muted));
        }

        let val = match mode {
            1 => format_bytes(app.memory_bytes as f64, false),
            2 => {
                let fmt_io = |bps: Option<f64>| match bps {
                    Some(v) if v >= 512.0 && cw < 245.0 * gfx.ui_font_scale => format!("{}/s", format_bytes(v, true)),
                    Some(v) if v >= 512.0 => format_speed(Some(v)),
                    _ => "—".into(),
                };
                format!("{} / {}", fmt_io(app.read_bps), fmt_io(app.write_bps))
            }
            _ => app.cpu_pct.map_or("—".into(), |c| format!("{:.1}%", c)),
        };
        draw_pair_row(
            gfx,
            family,
            &app.name,
            &val,
            inner.left + 20.0,
            ry,
            inner.right - inner.left - 20.0,
            hex_color(pal.ink),
            hex_color(pal.ink),
            true,
        );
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

fn draw_load_reading(gfx: &Graphics, family: Option<&str>, pal: &Palette, left: f32, y: f32,
    load: Option<f64>, temperature: Option<f64>, prefix: &str) -> f32 {
    // Reserve three digits so the adjacent temperature stays still as load changes.
    let right = left + measure_ui_text(gfx, family, "888%", 20.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 32.0) + 3.0;
    draw_label_tabular(gfx, family, &format_percent(load), 20.0, DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING, D2D_RECT_F { left, right, top: y + 6.0, bottom: y + 38.0 },
        hex_color(pal.ink));
    let end = temperature.map_or(right, |t| right + 4.0 + draw_temperature(gfx, family, pal, right + 4.0, y + 12.0, t, prefix));
    end + 8.0
}

fn draw_temperature(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    x: f32,
    y: f32,
    temp_c: f64,
    prefix: &str,
) -> f32 {
    let col = if temp_c >= 78.0 {
        pal.danger
    } else if temp_c >= 58.0 {
        pal.warning
    } else {
        pal.muted
    };
    let label = format!("{prefix}{temp_c:.0}°C");
    let w = (measure_ui_text(gfx, family, &label, 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, 20.0) + 4.0)
        .clamp(42.0, 104.0);
    let rect = D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + 20.0,
    };
    draw_label_tabular(
        gfx,
        family,
        &label,
        11.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        rect,
        hex_color(col),
    );
    w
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
    button::text(gfx, family, pal, rect, text, style);
    hits.push(PopupHit { rect, action });
}

fn popup_icon_button(gfx: &Graphics, pal: &Palette, icon: Icon, rect: D2D_RECT_F,
    action: PopupAction, hits: &mut Vec<PopupHit>) {
    button::icon(gfx, pal, rect, icon, ButtonStyle::Normal);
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
        let width = measure_ui_text(gfx, family, model, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, button::HEIGHT);
        let hit = D2D_RECT_F { right: rect.right.min(rect.left + width + 30.0), ..rect };
        popup_action_row(gfx, pal, hit, Icon::Copy, PopupAction::Copy(model.to_owned()), hits)
    };
    draw_label(gfx, family, model, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING, label, hex_color(pal.ink));
}

fn draw_card(gfx: &Graphics, pal: &Palette, rect: D2D_RECT_F) {
    let rr = round_rect(rect, 8.0);
    if let Ok(bg) = gfx.brush(hex_color(pal.card)) {
        unsafe {
            gfx.dc_target.FillRoundedRectangle(&rr, &bg);
        }
    }
    if let Ok(bd) = gfx.brush(hex_color(pal.card_border)) {
        unsafe {
            gfx.dc_target.DrawRoundedRectangle(&rr, &bd, 1.0, None);
        }
    }
}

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

fn short_gpu_name(name: &str) -> String {
    let cleaned = name
        .replace("NVIDIA GeForce ", "")
        .replace("NVIDIA ", "")
        .replace("AMD Radeon(TM) ", "Radeon ")
        .replace("AMD Radeon ", "Radeon ")
        .replace("Intel(R) ", "Intel ")
        .replace("(TM)", "")
        .replace(" Laptop GPU", "");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        name.to_string()
    } else {
        trimmed.to_string()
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

/// Two independently focusable trends use their own sqrt-scaled ranges and show the measured peaks.
#[allow(clippy::too_many_arguments)]
fn draw_dual_lane_card(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    top_name: &str,
    top_cur: f64,
    top_vals: &[f64],
    top_peak: Option<f64>,
    top_peak_line: Option<&[f64]>,
    top_labels: &[String],
    top_color: D2D1_COLOR_F,
    bot_name: &str,
    bot_cur: f64,
    bot_vals: &[f64],
    bot_peak: Option<f64>,
    bot_peak_line: Option<&[f64]>,
    bot_labels: &[String],
    bot_color: D2D1_COLOR_F,
    times: &[f32],
    gaps: &[(f32, f32)],
    axis_start: &str,
    charts: &mut ChartInput<'_>,
) {
    draw_card(gfx, pal, rect);
    let x = rect.left + CARD_PAD;
    let w = rect.right - rect.left - CARD_PAD * 2.0;

    // Lane 1 (Top: Upload)
    let top_peak = top_peak.or_else(|| observed_peak(top_vals.iter().copied()));
    draw_lane_header(
        gfx,
        family,
        pal,
        x,
        rect.top + 10.0,
        w,
        top_name,
        Some(top_cur),
        top_peak,
        top_color,
    );
    let top_chart = D2D_RECT_F {
        left: x,
        top: rect.top + 34.0,
        right: x + w,
        bottom: (rect.top + rect.bottom) * 0.5 - 14.0,
    };
    draw_timed_trend_styled(
        gfx,
        family,
        pal,
        top_chart,
        top_vals,
        None,
        0.0,
        top_peak.unwrap_or(0.0).max(1024.0),
        top_color,
        top_color,
        top_labels,
        charts,
        TrendStyle {
            times,
            gaps,
            peak_upper: top_peak_line,
            fill_area: true,
            mid_guide: true,
        },
    );

    // Lane 2 (Bottom: Download)
    let bot_peak = bot_peak.or_else(|| observed_peak(bot_vals.iter().copied()));
    draw_lane_header(
        gfx,
        family,
        pal,
        x,
        top_chart.bottom + 14.0,
        w,
        bot_name,
        Some(bot_cur),
        bot_peak,
        bot_color,
    );
    let bot_chart = D2D_RECT_F {
        left: x,
        top: top_chart.bottom + 38.0,
        right: x + w,
        bottom: rect.bottom - 24.0,
    };
    draw_timed_trend_styled(
        gfx,
        family,
        pal,
        bot_chart,
        bot_vals,
        None,
        0.0,
        bot_peak.unwrap_or(0.0).max(1024.0),
        bot_color,
        bot_color,
        bot_labels,
        charts,
        TrendStyle {
            times,
            gaps,
            peak_upper: bot_peak_line,
            fill_area: true,
            mid_guide: true,
        },
    );
    draw_time_axis_pair(gfx, family, pal, x, x + w, bot_chart.bottom + 2.0, axis_start);
}

#[allow(clippy::too_many_arguments)]
fn draw_lane_header(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    x: f32,
    y: f32,
    w: f32,
    name: &str,
    current: Option<f64>,
    peak: Option<f64>,
    color: D2D1_COLOR_F,
) {
    let rad = 3.5;
    if let Ok(b) = gfx.brush(color) {
        unsafe {
            gfx.dc_target.FillRoundedRectangle(
                &round_rect(
                    D2D_RECT_F {
                        left: x,
                        top: y + 6.5,
                        right: x + 7.0,
                        bottom: y + 13.5,
                    },
                    rad,
                ),
                &b,
            );
        }
    }
    let name_left = x + 12.0;
    let name_w = (measure_ui_text(gfx, family, name, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, 20.0) + 2.0)
        .min(w * 0.25);
    // Reserve the live value and its unit before allocating the peak column.
    let compact = w < 205.0 * gfx.ui_font_scale;
    let speed = if compact { format_speed_compact } else { format_speed };
    let live_val = speed(current);
    let peak_txt = if compact { format!("峰 {}", speed(peak)) } else { format!("峰值 {}", speed(peak)) };
    let peak_w = (measure_ui_text(gfx, family, &peak_txt, 11.5, DWRITE_FONT_WEIGHT_NORMAL, 20.0) + 4.0)
        .min(w * 0.44);
    let val_left = name_left + name_w + if compact { 4.0 } else { 8.0 };
    let live_w = measure_ui_text(gfx, family, &live_val, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 20.0);
    let peak_left = (x + w - peak_w).max(val_left + live_w + 9.0).min(x + w);
    draw_label(
        gfx,
        family,
        name,
        12.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F {
            left: name_left,
            top: y,
            right: name_left + name_w + 2.0,
            bottom: y + 20.0,
        },
        hex_color(pal.ink),
    );
    draw_label_tabular(
        gfx,
        family,
        &live_val,
        13.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F {
            left: val_left,
            top: y,
            right: (peak_left - 6.0).max(val_left + 12.0),
            bottom: y + 20.0,
        },
        hex_color(pal.ink),
    );
    draw_label_tabular(
        gfx,
        family,
        &peak_txt,
        11.5,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_TRAILING,
        D2D_RECT_F {
            left: peak_left,
            top: y,
            right: x + w,
            bottom: y + 20.0,
        },
        hex_color(pal.muted),
    );
}

fn observed_peak(values: impl IntoIterator<Item = f64>) -> Option<f64> {
    values.into_iter().filter(|v| v.is_finite() && *v >= 0.0).reduce(f64::max)
}

#[allow(clippy::too_many_arguments)]
fn draw_power_trend(
    gfx: &Graphics, family: Option<&str>, pal: &Palette, rect: D2D_RECT_F,
    samples: &std::collections::VecDeque<crate::power::PowerWattSample>, charts: &mut ChartInput<'_>,
) {
    let values: Vec<_> = samples.iter().map(|s| s.total_w).collect();
    let labels: Vec<_> = samples.iter().map(|s| {
        let state = if s.charging { "充电" } else if s.on_ac { "交流供电" } else { "电池供电" };
        format!("{} · {state} · {} {:.1} W", s.time.format("%H:%M:%S"), s.source_label(), s.total_w)
    }).collect();
    let peak = observed_peak(values.iter().copied()).unwrap_or(0.0);
    let color = hex_color(chart_mark(pal.chart_blue, pal));
    draw_trend(gfx, family, pal, rect, &values, None, 0.0, ((peak / 10.0).ceil() * 10.0).max(10.0), color, color, &labels, charts);
}

pub(super) fn draw_trend_polyline(
    gfx: &Graphics,
    points: &[Option<D2D_POINT_2F>],
    color: D2D1_COLOR_F,
    width: f32,
    dashed: bool,
) {
    let Ok(brush) = gfx.brush(color) else { return };
    let stroke = if dashed {
        &gfx.dashed_stroke
    } else {
        &gfx.round_stroke
    };
    let mut i = 0;
    while i < points.len() {
        let Some(first) = points[i] else {
            i += 1;
            continue;
        };
        let mut end = i + 1;
        while end < points.len() && points[end].is_some() {
            end += 1;
        }
        if end - i == 1 {
            unsafe {
                gfx.dc_target.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: first,
                        radiusX: width,
                        radiusY: width,
                    },
                    &brush,
                );
            }
        } else if let Ok(geo) = unsafe { gfx.d2d.CreatePathGeometry() } {
            if let Ok(sink) = unsafe { geo.Open() } {
                unsafe {
                    sink.BeginFigure(first, D2D1_FIGURE_BEGIN_HOLLOW);
                    for p in points[i + 1..end].iter().flatten() {
                        sink.AddLine(*p);
                    }
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok() {
                        gfx.dc_target
                            .DrawGeometry(&geo, &brush, width, Some(stroke));
                    }
                }
            }
        }
        i = end;
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct TrendStyle<'a> {
    pub times: &'a [f32],
    pub gaps: &'a [(f32, f32)],
    pub peak_upper: Option<&'a [f64]>,
    pub fill_area: bool,
    pub mid_guide: bool,
}

pub(super) struct TimedSlots<'a> {
    pub slots: Vec<Option<&'a HistoryPoint>>,
    pub times: Vec<f32>,
    pub gaps: Vec<(f32, f32)>,
}

pub(super) fn build_timed_slots<'a>(
    points: &'a [HistoryPoint],
    now_ms: i64,
    window_secs: u64,
    gap_ms: i64,
) -> TimedSlots<'a> {
    let window_ms = (window_secs.max(1) as f32) * 1000.0;
    let mut slots = Vec::with_capacity(points.len());
    let mut times = Vec::with_capacity(points.len());
    let mut gaps = Vec::new();
    let mut prev: Option<(i64, f32)> = None;
    for pt in points {
        let t = (1.0 - (now_ms - pt.ts) as f32 / window_ms).clamp(0.0, 1.0);
        if let Some((prev_ts, prev_t)) = prev {
            if pt.ts - prev_ts > gap_ms {
                slots.push(None);
                times.push(((prev_t + t) * 0.5).clamp(0.0, 1.0));
                if t > prev_t {
                    gaps.push((prev_t, t));
                }
            }
        }
        slots.push(Some(pt));
        times.push(t);
        prev = Some((pt.ts, t));
    }
    TimedSlots { slots, times, gaps }
}

pub(super) fn format_axis_start(query: &SeriesQuery) -> String {
    if !query.is_partial {
        return history_period_spec(query.target_window_secs)
            .axis_start
            .to_string();
    }
    let secs = query.effective_window_secs;
    if secs <= 45 {
        "-30 秒 · 积累中".into()
    } else if secs < 90 {
        "-1 分钟 · 积累中".into()
    } else {
        format!("-{} 分钟 · 积累中", (secs + 30) / 60)
    }
}

pub(super) fn format_sample_time(now_ms: i64, ts_ms: i64, window_secs: u64) -> String {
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

pub(super) fn draw_time_axis_pair(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    left: f32,
    right: f32,
    top: f32,
    start_label: &str,
) {
    if right - left < 60.0 {
        return;
    }
    let rect = D2D_RECT_F {
        left,
        top,
        right,
        bottom: top + 14.0,
    };
    draw_label_tabular(
        gfx,
        family,
        start_label,
        10.5,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        rect,
        hex_color(pal.muted),
    );
    draw_label_tabular(
        gfx,
        family,
        "现在",
        10.5,
        DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_TRAILING,
        rect,
        hex_color(pal.muted),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_percent_trend(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    first: &[f64],
    second: Option<&[f64]>,
    min_val: f64,
    max_val: f64,
    first_color: D2D1_COLOR_F,
    second_color: D2D1_COLOR_F,
    hover_labels: &[String],
    charts: &mut ChartInput<'_>,
    style: TrendStyle<'_>,
    axis_start: Option<&str>,
) {
    let x_axis_h = if axis_start.is_some() { 15.0 } else { 0.0 };
    let plot_outer = D2D_RECT_F {
        bottom: (rect.bottom - x_axis_h).max(rect.top + 8.0),
        ..rect
    };
    let has_data = observed_peak(first.iter().copied()).is_some()
        || second.is_some_and(|s| observed_peak(s.iter().copied()).is_some());
    if !has_data {
        draw_timed_trend_styled(
            gfx,
            family,
            pal,
            plot_outer,
            first,
            second,
            min_val,
            max_val,
            first_color,
            second_color,
            hover_labels,
            charts,
            style,
        );
        if let Some(start_label) = axis_start {
            draw_time_axis_pair(
                gfx,
                family,
                pal,
                plot_outer.left,
                plot_outer.right,
                plot_outer.bottom + 1.0,
                start_label,
            );
        }
        return;
    }

    let top_lbl = format!("{max_val:.0}%");
    let bot_lbl = format!("{min_val:.0}%");
    let tick_size = 10.5;
    let tick_h = 15.0;
    let axis_w = measure_ui_text(gfx, family, "100%", tick_size, DWRITE_FONT_WEIGHT_NORMAL, tick_h)
        .max(measure_ui_text(gfx, family, &top_lbl, tick_size, DWRITE_FONT_WEIGHT_NORMAL, tick_h))
        .max(measure_ui_text(gfx, family, &bot_lbl, tick_size, DWRITE_FONT_WEIGHT_NORMAL, tick_h))
        .ceil()
        + 2.0;
    let axis_gap = 6.0;
    let show_axis = plot_outer.right - plot_outer.left >= axis_w + axis_gap + 40.0;
    let chart_rect = if show_axis {
        D2D_RECT_F {
            right: plot_outer.right - axis_w - axis_gap,
            ..plot_outer
        }
    } else {
        plot_outer
    };

    if show_axis {
        if let Ok(guide) = gfx.brush(hex_color(pal.line)) {
            let top_y = chart_rect.top + 1.0;
            unsafe {
                gfx.dc_target.DrawLine(
                    D2D_POINT_2F { x: chart_rect.left, y: top_y },
                    D2D_POINT_2F { x: chart_rect.right, y: top_y },
                    &guide,
                    1.0,
                    Some(&gfx.dashed_stroke),
                );
            }
        }
    }

    draw_timed_trend_styled(
        gfx,
        family,
        pal,
        chart_rect,
        first,
        second,
        min_val,
        max_val,
        first_color,
        second_color,
        hover_labels,
        charts,
        style,
    );

    if let Some(start_label) = axis_start {
        draw_time_axis_pair(
            gfx,
            family,
            pal,
            chart_rect.left,
            chart_rect.right,
            chart_rect.bottom + 1.0,
            start_label,
        );
    }

    if show_axis {
        let (plot_top, plot_bottom) = (chart_rect.top + 1.0, chart_rect.bottom - 1.0);
        let axis_left = chart_rect.right + axis_gap;
        let axis_right = plot_outer.right;
        let top_rect = D2D_RECT_F {
            left: axis_left,
            top: plot_top - 2.0,
            right: axis_right,
            bottom: plot_top - 2.0 + tick_h,
        };
        let bot_rect = D2D_RECT_F {
            left: axis_left,
            top: plot_bottom + 2.0 - tick_h,
            right: axis_right,
            bottom: plot_bottom + 2.0,
        };
        let (top_rect, bot_rect) = if top_rect.bottom > bot_rect.top {
            let mid = (plot_top + plot_bottom) * 0.5;
            (
                D2D_RECT_F { top: mid - tick_h, bottom: mid, ..top_rect },
                D2D_RECT_F { top: mid, bottom: mid + tick_h, ..bot_rect },
            )
        } else {
            (top_rect, bot_rect)
        };
        draw_label_tabular(
            gfx,
            family,
            &top_lbl,
            tick_size,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            top_rect,
            hex_color(pal.muted),
        );
        draw_label_tabular(
            gfx,
            family,
            &bot_lbl,
            tick_size,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            bot_rect,
            hex_color(pal.muted),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_trend(
    gfx: &Graphics, family: Option<&str>, pal: &Palette, rect: D2D_RECT_F, first: &[f64],
    second: Option<&[f64]>, min_val: f64, max_val: f64, first_color: D2D1_COLOR_F,
    second_color: D2D1_COLOR_F, hover_labels: &[String], charts: &mut ChartInput<'_>,
) {
    draw_timed_trend_styled(
        gfx,
        family,
        pal,
        rect,
        first,
        second,
        min_val,
        max_val,
        first_color,
        second_color,
        hover_labels,
        charts,
        TrendStyle::default(),
    );
}

fn draw_area_fill(
    gfx: &Graphics,
    points: &[Option<D2D_POINT_2F>],
    top: f32,
    bottom: f32,
    color: D2D1_COLOR_F,
) {
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: D2D1_COLOR_F { a: 0.16, ..color },
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: D2D1_COLOR_F { a: 0.01, ..color },
        },
    ];
    let Ok(collection) = (unsafe {
        gfx.dc_target
            .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
    }) else {
        return;
    };
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: D2D_POINT_2F { x: 0.0, y: top },
        endPoint: D2D_POINT_2F { x: 0.0, y: bottom },
    };
    let Ok(brush) = (unsafe { gfx.dc_target.CreateLinearGradientBrush(&props, None, &collection) }) else {
        return;
    };

    let mut i = 0;
    while i < points.len() {
        let Some(first) = points[i] else {
            i += 1;
            continue;
        };
        let mut end = i + 1;
        while end < points.len() && points[end].is_some() {
            end += 1;
        }
        if end - i >= 2 {
            let last = points[end - 1].unwrap();
            if let Ok(geo) = unsafe { gfx.d2d.CreatePathGeometry() } {
                if let Ok(sink) = unsafe { geo.Open() } {
                    unsafe {
                        sink.BeginFigure(D2D_POINT_2F { x: first.x, y: bottom }, D2D1_FIGURE_BEGIN_FILLED);
                        for p in points[i..end].iter().flatten() {
                            sink.AddLine(*p);
                        }
                        sink.AddLine(D2D_POINT_2F { x: last.x, y: bottom });
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        if sink.Close().is_ok() {
                            gfx.dc_target.FillGeometry(&geo, &brush, None);
                        }
                    }
                }
            }
        }
        i = end;
    }
}

fn draw_peak_envelope(
    gfx: &Graphics,
    lower_pts: &[Option<D2D_POINT_2F>],
    upper_pts: &[Option<D2D_POINT_2F>],
    color: D2D1_COLOR_F,
) {
    let Ok(fill) = gfx.brush(D2D1_COLOR_F { a: 0.14, ..color }) else { return };
    let Ok(ridge) = gfx.brush(D2D1_COLOR_F { a: 0.36, ..color }) else { return };
    let n = lower_pts.len().min(upper_pts.len());
    let mut i = 0;
    while i < n {
        let (Some(lo0), Some(hi0)) = (lower_pts[i], upper_pts[i]) else {
            i += 1;
            continue;
        };
        let mut end = i + 1;
        while end < n && lower_pts[end].is_some() && upper_pts[end].is_some() {
            end += 1;
        }
        if end - i == 1 {
            if hi0.y < lo0.y - 0.5 {
                unsafe {
                    gfx.dc_target.DrawLine(lo0, hi0, &ridge, 1.5, Some(&gfx.round_stroke));
                }
            }
        } else {
            if let Ok(geo) = unsafe { gfx.d2d.CreatePathGeometry() } {
                if let Ok(sink) = unsafe { geo.Open() } {
                    unsafe {
                        sink.BeginFigure(hi0, D2D1_FIGURE_BEGIN_FILLED);
                        for k in (i + 1)..end {
                            sink.AddLine(upper_pts[k].unwrap());
                        }
                        for k in (i..end).rev() {
                            sink.AddLine(lower_pts[k].unwrap());
                        }
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        if sink.Close().is_ok() {
                            gfx.dc_target.FillGeometry(&geo, &fill, None);
                        }
                    }
                }
            }
            let slice = &upper_pts[i..end];
            draw_trend_polyline(gfx, slice, D2D1_COLOR_F { a: 0.36, ..color }, 0.9, false);
        }
        i = end;
    }
}

fn draw_gap_bands(
    gfx: &Graphics,
    pal: &Palette,
    rect: D2D_RECT_F,
    bottom: f32,
    gaps: &[(f32, f32)],
    high_contrast: bool,
) {
    let plot_w = (rect.right - rect.left).max(1.0);
    for &(t0, t1) in gaps {
        let x0 = rect.left + plot_w * t0.clamp(0.0, 1.0);
        let x1 = rect.left + plot_w * t1.clamp(0.0, 1.0);
        if x1 - x0 < 4.0 {
            continue;
        }
        if high_contrast {
            if let Ok(b) = gfx.brush(hex_color(pal.muted)) {
                unsafe {
                    gfx.dc_target.DrawLine(
                        D2D_POINT_2F { x: x0, y: bottom },
                        D2D_POINT_2F { x: x1, y: bottom },
                        &b,
                        1.5,
                        Some(&gfx.dashed_stroke),
                    );
                }
            }
        } else {
            if let Ok(b) = gfx.brush(hex_with_alpha(pal.track, 0.36)) {
                unsafe {
                    gfx.dc_target.FillRectangle(
                        &D2D_RECT_F {
                            left: x0,
                            top: rect.top + 1.0,
                            right: x1,
                            bottom,
                        },
                        &b,
                    );
                }
            }
            if let Ok(edge) = gfx.brush(hex_with_alpha(pal.line, 0.7)) {
                for &ex in &[x0, x1] {
                    unsafe {
                        gfx.dc_target.DrawLine(
                            D2D_POINT_2F { x: ex, y: rect.top + 2.0 },
                            D2D_POINT_2F { x: ex, y: bottom },
                            &edge,
                            0.75,
                            Some(&gfx.dashed_stroke),
                        );
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_timed_trend_styled(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    first: &[f64],
    second: Option<&[f64]>,
    min_val: f64,
    max_val: f64,
    first_color: D2D1_COLOR_F,
    second_color: D2D1_COLOR_F,
    hover_labels: &[String],
    charts: &mut ChartInput<'_>,
    style: TrendStyle<'_>,
) {
    debug_assert!(style.times.is_empty() || style.times.len() == first.len());
    if rect.right <= rect.left || rect.bottom <= rect.top { return; }
    if observed_peak(first.iter().copied()).is_none()
        && !second.is_some_and(|s| observed_peak(s.iter().copied()).is_some())
    {
        draw_label(gfx, family, "暂无趋势数据", 12.0, DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER, rect, hex_color(pal.muted));
        return;
    }
    let positions: Vec<_> = (0..first.len()).map(|i| {
        let t = if !style.times.is_empty() { style.times[i].clamp(0.0, 1.0) }
            else if first.len() > 1 { i as f32 / (first.len() - 1) as f32 }
            else { 0.5 };
        rect.left + (rect.right - rect.left) * t
    }).collect();
    let first_color = checked_mark(first_color, pal.card, pal.ink);
    let second_color = checked_mark(second_color, pal.card, pal.muted);
    let (hover_x, keyboard) = charts.select(rect, positions.len());
    let has_value = |i: usize| {
        first.get(i).is_some_and(|v| v.is_finite())
            || second.and_then(|s| s.get(i)).is_some_and(|v| v.is_finite())
    };
    let selected = keyboard.or_else(|| {
        hover_x.and_then(|x| {
            positions
                .iter()
                .enumerate()
                .filter(|&(i, _)| has_value(i))
                .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
                .map(|(i, _)| i)
        })
    });
    let bottom = rect.bottom - 1.0;
    let high_contrast = crate::theme::system_high_contrast();

    if !style.gaps.is_empty() {
        draw_gap_bands(gfx, pal, rect, bottom, style.gaps, high_contrast);
    }
    if style.mid_guide && !high_contrast && bottom - rect.top >= 32.0 {
        let mid_y = (rect.top + 1.0 + bottom) * 0.5;
        if let Ok(guide) = gfx.brush(hex_with_alpha(pal.line, 0.55)) {
            unsafe {
                gfx.dc_target.DrawLine(
                    D2D_POINT_2F { x: rect.left, y: mid_y },
                    D2D_POINT_2F { x: rect.right, y: mid_y },
                    &guide,
                    0.85,
                    Some(&gfx.dashed_stroke),
                );
            }
        }
    }
    if let Ok(axis) = gfx.brush(hex_color(pal.line)) {
        unsafe {
            gfx.dc_target.DrawLine(D2D_POINT_2F { x: rect.left, y: bottom },
                D2D_POINT_2F { x: rect.right, y: bottom }, &axis, 1.0, None);
        }
    }

    let to_y = |v: f64| {
        let norm = ((v - min_val) / (max_val - min_val).max(0.001)).clamp(0.0, 1.0);
        bottom - (bottom - rect.top - 1.0) * norm as f32
    };

    let first_pts: Vec<Option<D2D_POINT_2F>> = first
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            (v.is_finite() && i < positions.len()).then(|| D2D_POINT_2F {
                x: positions[i],
                y: to_y(v),
            })
        })
        .collect();

    // Subtle gradient fill beneath the primary average series
    if style.fill_area && !high_contrast {
        draw_area_fill(gfx, &first_pts, rect.top + 1.0, bottom, first_color);
    }

    // Translucent peak envelope above the average series on aggregated long windows
    if let Some(upper_vals) = style.peak_upper.filter(|_| !high_contrast) {
        let lower_pts: Vec<Option<D2D_POINT_2F>> = (0..positions.len())
            .map(|i| {
                let a = first.get(i).copied().filter(|v| v.is_finite());
                let b = second.and_then(|s| s.get(i).copied()).filter(|v| v.is_finite());
                let base = match (a, b) {
                    (Some(x), Some(y)) => Some(x.max(y)),
                    (Some(x), None) => Some(x),
                    (None, Some(y)) => Some(y),
                    (None, None) => None,
                };
                base.map(|v| D2D_POINT_2F { x: positions[i], y: to_y(v) })
            })
            .collect();
        let upper_pts: Vec<Option<D2D_POINT_2F>> = (0..positions.len())
            .map(|i| {
                let u = upper_vals.get(i).copied().filter(|v| v.is_finite())?;
                let lo = first.get(i).copied().filter(|v| v.is_finite()).unwrap_or(u);
                Some(D2D_POINT_2F { x: positions[i], y: to_y(u.max(lo)) })
            })
            .collect();
        draw_peak_envelope(gfx, &lower_pts, &upper_pts, first_color);
    }

    // Draw secondary series first (continuous solid PathGeometry in color schemes; continuous
    // dashed PathGeometry only in High Contrast where all series share one foreground ink),
    // then draw the primary series cleanly on top.
    if let Some(values) = second {
        let pts: Vec<Option<D2D_POINT_2F>> = values
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                (v.is_finite() && i < positions.len()).then(|| D2D_POINT_2F {
                    x: positions[i],
                    y: to_y(v),
                })
            })
            .collect();
        draw_trend_polyline(gfx, &pts, second_color, 2.0, high_contrast);
    }
    draw_trend_polyline(gfx, &first_pts, first_color, 2.0, false);

    if let Some(i) = selected {
        let y = first[i].is_finite().then(|| to_y(first[i]));
        draw_hover_crosshair(gfx, family, pal, rect, positions[i], y, first_color,
            hover_labels.get(i).map_or("", String::as_str));
        if let Some(v) = second.and_then(|values| values.get(i)).filter(|v| v.is_finite()) {
            chart_dot(gfx, D2D_POINT_2F { x: positions[i], y: to_y(*v) }, 2.8, second_color);
        }
        if let Some(pk) = style.peak_upper.and_then(|u| u.get(i)).copied().filter(|v| v.is_finite()) {
            if !first[i].is_finite() || pk > first[i] + 0.5 {
                chart_dot(
                    gfx,
                    D2D_POINT_2F { x: positions[i], y: to_y(pk) },
                    2.4,
                    D2D1_COLOR_F { a: 0.65, ..first_color },
                );
            }
        }
    }
}

fn checked_mark(color: D2D1_COLOR_F, bg: &str, fallback: &str) -> D2D1_COLOR_F {
    if rgb_contrast(color, hex_color(bg)) >= 3.0 { color } else { hex_color(fallback) }
}

fn chart_mark(color: &'static str, pal: &Palette) -> &'static str {
    if rgb_contrast(hex_color(color), hex_color(pal.card)) >= 3.0 { color } else { pal.ink }
}

#[allow(clippy::too_many_arguments)]
fn draw_hover_crosshair(
    gfx: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    px: f32,
    py: Option<f32>,
    dot_color: D2D1_COLOR_F,
    label: &str,
) {
    let crosshair = if crate::theme::system_high_contrast() { hex_color(pal.ink) } else { hex_color(pal.muted) };
    if let Ok(lb) = gfx.brush(crosshair) {
        unsafe {
            gfx.dc_target.DrawLine(
                D2D_POINT_2F { x: px, y: rect.top },
                D2D_POINT_2F { x: px, y: rect.bottom },
                &lb, 1.0, None,
            );
        }
    }
    if let Some(y) = py {
        chart_dot(gfx, D2D_POINT_2F { x: px, y }, 3.2, dot_color);
    }
    draw_chart_tooltip(gfx, family, pal, rect, px, py, dot_color, label);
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
        let tw = (gfx.measure_text_width(label, &fmt) + 32.0).min(rect.right - rect.left);
        let left = (px - tw * 0.5).clamp(rect.left, (rect.right - tw).max(rect.left));
        // Auto-avoid hiding the curve peak: place tooltip at bottom if hovered point sits in upper half.
        let mid_y = (rect.top + rect.bottom) * 0.5;
        let place_bottom = py.is_some_and(|y| y < mid_y) && (rect.bottom - rect.top) >= 48.0;
        let top = if place_bottom { rect.bottom - 24.0 } else { rect.top + 1.0 };
        let pill = D2D_RECT_F {
            left,
            top,
            right: left + tw,
            bottom: top + 22.0,
        };
        let shape = round_rect(pill, 6.0);
        if let Ok(bg) = gfx.brush(hex_color(pal.card)) {
            unsafe { gfx.dc_target.FillRoundedRectangle(&shape, &bg); }
        }
        if let Ok(bd) = gfx.brush(hex_color(pal.card_border)) {
            unsafe { gfx.dc_target.DrawRoundedRectangle(&shape, &bd, 1.0, None); }
        }
        chart_dot(gfx, D2D_POINT_2F { x: left + 10.0, y: pill.top + 11.0 }, 3.0, dot_color);
        let text = D2D_RECT_F { left: left + 18.0, right: pill.right - 4.0, ..pill };
        gfx.draw_text_tabular(label, &fmt, text, hex_color(pal.ink));
    }
}
