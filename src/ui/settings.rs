use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows::Win32::Graphics::Gdi::{CreateFontIndirectW, DeleteObject, InvalidateRect, DEFAULT_CHARSET, HDC, HFONT, HGDIOBJ, LOGFONTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageW, ICON_BIG, ICON_SMALL, SM_CXICON, SM_CXSMICON, WM_SETFONT, WM_SETICON,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetClientRect, GetWindowTextLengthW, GetWindowTextW,
    IsWindowVisible, MoveWindow, SetForegroundWindow, SetWindowTextW, ShowWindow,
    SystemParametersInfoW, HMENU, SPI_GETWORKAREA, SW_HIDE, SW_RESTORE, SW_SHOW,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WS_CHILD, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW,
    WS_TABSTOP, WS_VISIBLE,
};

use crate::ai::AiModule;
use crate::alerts::AlertKind;
use crate::config::{
    set_starts_on_login, starts_on_login, MeterKind, MeterStyle, Prefs, StyleSnapshot,
    PALETTE_COLORS,
};
use crate::theme::{selected_colors, hex_color, hex_with_alpha, is_light, Palette, BLUE, MINT, PURPLE};
use crate::ui::fonts::{enumerate_system_fonts, FontChoice};
use crate::ui::meter::{
    draw_band_cell_with_style, draw_strip_sample, draw_strip_item, gauge_cell_width, CellContent,
    StripItem,
};
use crate::ui::{to_wide, Graphics};
use crate::weather::{City, WeatherModule};

pub const SOURCES_KEY: &str = "@sources";
pub const DEVICES_KEY: &str = "@devices";
const SOURCES_TITLE: &str = "AI 服务";
const DEVICES_TITLE: &str = "电池与外设";
const RAIL_W: f32 = 248.0;
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const ES_AUTOHSCROLL: u32 = 0x0080;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const EM_SETCUEBANNER: u32 = 0x1501;
const FONT_LIST_MAX_H: f32 = 224.0;
const FONT_ROW_H: f32 = 32.0;
mod alert_settings;
mod input;
mod popup_cards;

pub use alert_settings::AlertField;

use crate::ui::icons::{draw_brand_emblem, draw_vector_icon, item_icon, Icon};

#[derive(Debug, Clone, PartialEq)]
pub enum SettingsAction {
    SelectPage(Option<String>),
    ToggleItem(String),
    ResetOrder,
    ViewDetail(String),
    SetTheme(i32),
    SetColorScheme(i32),
    SetDarkGaugeTrack(bool),
    SetTaskbarTarget(i32),
    ToggleLogin,
    SetInterval(i32),
    ToggleLowBatteryAlert,
    SetLowBatteryThreshold(i32),
    TestLowBatteryAlert,
    SelectAlertGroup(bool),
    OpenAiAlerts,
    ToggleAlert(AlertKind),
    EditAlert(AlertKind, AlertField),
    SaveAlert(AlertKind, AlertField),
    CancelAlertEdit,
    SavePingTarget,
    TogglePopupCard(String, &'static str),
    MovePopupCard(String, &'static str, &'static str, bool),
    StepPopupCard(String, &'static str, bool),
    ResetPopupCards(String),
    SetProcessCount(String, usize),
    ToggleFontDropdown,
    ChooseFont(Option<String>),
    SetStripWeight(i32),
    ToggleUniformFont,
    SetShape(String, MeterKind),
    SetRingWeight(String, i32),
    SetColor(String, i32),
    SetTextMode(String, i32),
    SetHistoryPeriod(String, i32),
    SetFixedScale(String, bool),
    SetNetworkMode(i32),
    SetNetworkAllInterfaces(bool),
    ToggleNetworkArrows,
    SetNetworkArrowWeight(i32),
    SetNetworkArrowColorMode(i32),
    SetNetworkUpColor(i32),
    SetNetworkDownColor(i32),
    SetWeatherIconMode(i32),
    SetWeatherTextMode(i32),
    SearchCity,
    PickCity(City),
    SavePowerAlias(String),
    RestoreRemovedBatteries,
    RevertItem(String),
    ApplyAll(String),
    ResetAllStyles,
    UndoStyles,
    ToggleShowUsedQuota,
    SetTokenFallback(i32),
    RefreshAi,
    ResetSlider(SliderId),
    ScrollPreview(i32),
    RequestExitApp,
    CancelExitApp,
    ExitApp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SliderId {
    DefaultFont,
    UiFont,
    DefaultGap,
    GlobalDiameter,
    GlobalColW,
    GlobalColH,
    GlobalHorizW,
    GlobalHorizH,
    ItemFont(String),
    ItemGap(String),
    ItemDiameter(String),
    ItemColW(String),
    ItemColH(String),
    ItemHorizW(String),
    ItemHorizH(String),
    WeatherIconSize,
    WeatherIconGap,
}

#[derive(Debug, Clone)]
struct HitRegion {
    rect: D2D_RECT_F,
    action: SettingsAction,
}

#[derive(Debug, Clone)]
struct SliderHit {
    value: i32,
    track_rect: D2D_RECT_F,
    id: SliderId,
    min: i32,
    max: i32,
}

#[derive(Debug, Clone)]
struct RailRowHit {
    rect: D2D_RECT_F,
    key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditPurpose {
    None,
    FontSearch,
    CitySearch,
    PowerAlias,
    PingTarget,
    AlertValue(AlertKind, AlertField),
}

const ALERTS_KEY: &str = "@alerts";
const ALERTS_TITLE: &str = "通知与告警";
const PING_TARGET_MAX: usize = 254;

struct StyleUndo {
    before: StyleSnapshot,
}

pub struct SettingsWindow {
    pub preview_height: Option<f32>,
    input: input::Interaction,
    pub hwnd: HWND,
    class_name: Vec<u16>,
    edit_hwnd: HWND,
    edit_font: Option<(String, i32, HFONT)>,
    edit_purpose: EditPurpose,
    pub selected: Option<String>,
    scroll_y: f32,
    max_scroll: f32,
    rail_scroll_y: f32,
    rail_max_scroll: f32,
    rail_list_clip: D2D_RECT_F,
    all_rail_focus: Vec<(D2D_RECT_F, input::Target, Option<D2D_RECT_F>)>,
    painted_rail_scroll: f32,
    body_view_rect: D2D_RECT_F,
    all_body_focus: Vec<(D2D_RECT_F, input::Target)>,
    painted_body_scroll: f32,
    selected_title: Option<String>,
    unavailable_scroll: Option<f32>,
    fonts: Vec<FontChoice>,
    font_dropdown_open: bool,
    font_query: String,
    font_scroll_y: f32,
    font_max_scroll: f32,
    font_list_rect: Option<D2D_RECT_F>,
    font_cursor: Option<usize>,
    font_choice_count: usize,
    font_list_layout: Option<D2D_RECT_F>,
    preview_scroll_x: f32,
    preview_max_scroll: f32,
    preview_rect: Option<D2D_RECT_F>,
    focus_edit_pending: bool,
    reveal_edit_pending: bool,
    reveal_focus_pending: bool,
    pending_exit_confirm: bool,
    city_query: String,
    alias_drafts: HashMap<String, String>,
    ping_draft: Option<String>,
    ping_feedback: Option<String>,
    alert_ai: bool,
    alert_edit: Option<alert_settings::Draft>,
    parked_alert_edits: HashMap<(AlertKind, AlertField), alert_settings::Draft>,
    parked_alert_group: [Option<(AlertKind, AlertField)>; 2],
    card_rows: Vec<popup_cards::Row>,
    card_drag: Option<popup_cards::Drag>,
    pub feedback: Option<String>,
    pub save_error: Option<String>,
    hits: Vec<HitRegion>,
    sliders: Vec<SliderHit>,
    rail_rows: Vec<RailRowHit>,
    tooltips: Vec<(D2D_RECT_F, String)>,
    active_slider: Option<SliderHit>,
    rail_drag_key: Option<String>,
    rail_drag_start_y: f32,
    rail_drag_last_y: f32,
    rail_dragging: bool,
    rail_insert_y: Option<f32>,
    undo: Option<StyleUndo>,
    batch_keys: Vec<String>,
    style_feedback: Option<String>,
    pub dpi: f32,
    pub client_w: i32,
    pub client_h: i32,
}

impl SettingsWindow {
    pub fn new(class_name: &str) -> Self {
        Self {
            hwnd: HWND::default(),
            class_name: to_wide(class_name),
            preview_height: None,
            input: input::Interaction::default(),
            edit_hwnd: HWND::default(),
            edit_font: None,
            edit_purpose: EditPurpose::None,
            selected: None,
            scroll_y: 0.0,
            max_scroll: 0.0,
            rail_scroll_y: 0.0,
            rail_max_scroll: 0.0,
            rail_list_clip: D2D_RECT_F::default(),
            all_rail_focus: Vec::new(),
            painted_rail_scroll: 0.0,
            body_view_rect: D2D_RECT_F::default(),
            all_body_focus: Vec::new(),
            painted_body_scroll: 0.0,
            selected_title: None,
            unavailable_scroll: None,
            fonts: Vec::new(),
            font_dropdown_open: false,
            font_query: String::new(),
            font_scroll_y: 0.0,
            font_max_scroll: 0.0,
            font_list_rect: None,
            font_cursor: None,
            font_choice_count: 0,
            font_list_layout: None,
            preview_scroll_x: -1.0,
            preview_max_scroll: 0.0,
            preview_rect: None,
            focus_edit_pending: false,
            reveal_edit_pending: false,
            reveal_focus_pending: false,
            pending_exit_confirm: false,
            city_query: String::new(),
            alias_drafts: HashMap::new(),
            ping_draft: None,
            ping_feedback: None,
            alert_ai: false,
            alert_edit: None,
            parked_alert_edits: HashMap::new(),
            parked_alert_group: [None; 2],
            card_rows: Vec::new(),
            card_drag: None,
            feedback: None,
            save_error: None,
            hits: Vec::new(),
            sliders: Vec::new(),
            rail_rows: Vec::new(),
            tooltips: Vec::new(),
            active_slider: None,
            rail_drag_key: None,
            rail_drag_start_y: 0.0,
            rail_drag_last_y: 0.0,
            rail_dragging: false,
            rail_insert_y: None,
            undo: None,
            batch_keys: Vec::new(),
            style_feedback: None,
            dpi: 96.0,
            client_w: 888,
            client_h: 744,
        }
    }

    pub fn is_open(&self) -> bool {
        !self.hwnd.0.is_null() && unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    pub fn open(&mut self, key: Option<String>, gfx: &Graphics, prefs: &Prefs) {
        if self.fonts.is_empty() {
            self.fonts = enumerate_system_fonts(&gfx.dwrite);
        }
        self.input = input::Interaction::default();
        if self.selected != key || !self.is_open() {
            self.select_page(key, prefs);
        }
        self.ensure_window(prefs);
        if !self.hwnd.0.is_null() {
            self.apply_window_frame(prefs.theme_mode);
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
                let _ = ShowWindow(self.hwnd, SW_SHOW);
                let _ = SetForegroundWindow(self.hwnd);
            }
            self.invalidate();
        }
    }

    pub fn open_city_search(&mut self, gfx: &Graphics, prefs: &Prefs) {
        self.open(Some("weather".into()), gfx, prefs);
        self.reveal_edit_pending = true;
        self.invalidate();
    }

    fn select_page(&mut self, page: Option<String>, prefs: &Prefs) {
        if self.selected != page {
            self.selected_title = None;
            self.unavailable_scroll = None;
        }
        self.park_alert_edit();
        self.input.focus = self.input.focus.take().filter(|target| {
            matches!(target, input::Target::Button(SettingsAction::SelectPage(key)) if key == &page)
                && self.all_rail_focus.iter().any(|(_, rail, _)| rail == target)
        });
        self.selected = page;
        self.scroll_y = 0.0;
        self.font_dropdown_open = false;
        self.font_scroll_y = 0.0;
        self.font_cursor = None;
        self.preview_scroll_x = -1.0;
        self.focus_edit_pending = false;
        self.reveal_edit_pending = false;
        self.reveal_focus_pending = false;
        self.pending_exit_confirm = false;
        self.feedback = None;
        self.style_feedback = None;
        self.card_drag = None;
        self.card_rows.clear();
        self.all_body_focus.clear();
        self.hits.retain(|hit| hit.rect.left < RAIL_W);
        self.sliders.clear();

        self.hide_edit();
        match self.selected.as_deref() {
            Some("weather") => self.city_query = prefs.city.clone(),
            Some(ALERTS_KEY) => self.resume_alert_group(),
            _ => {}
        }
    }

    pub fn hide(&mut self) {
        self.input = input::Interaction::default();
        self.active_slider = None;
        self.rail_drag_key = None;
        self.rail_dragging = false;
        self.rail_insert_y = None;
        self.card_drag = None;
        self.park_alert_edit();

        self.pending_exit_confirm = false;
        self.focus_edit_pending = false;
        self.reveal_edit_pending = false;
        self.reveal_focus_pending = false;
        self.hide_edit();
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn is_reordering(&self) -> bool {
        self.rail_dragging || self.card_drag.as_ref().is_some_and(|drag| drag.active)
    }

    pub fn step_reorder_autoscroll(&mut self) -> bool {
        if self.card_drag.as_ref().is_some_and(|drag| drag.active) {
            return self.step_card_autoscroll();
        }
        if !self.rail_dragging || self.rail_max_scroll <= 0.5 {
            return false;
        }
        let y = self.rail_drag_last_y;
        let top_zone = self.rail_list_clip.top + 26.0;
        let bot_zone = self.rail_list_clip.bottom - 26.0;
        let delta = if y < top_zone {
            -16.0
        } else if y > bot_zone {
            16.0
        } else {
            0.0
        };
        if delta == 0.0 {
            return false;
        }
        let next = (self.rail_scroll_y + delta).clamp(0.0, self.rail_max_scroll);
        if (next - self.rail_scroll_y).abs() < 0.1 {
            return false;
        }
        self.rail_scroll_y = next;
        self.rail_insert_y = self.find_rail_drop(y).map(|(_, _, iy)| iy);
        self.invalidate();
        true
    }

    pub fn invalidate(&self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
        }
    }

    pub fn apply_window_frame(&self, theme_mode: i32) {
        if self.hwnd.0.is_null() {
            return;
        }
        let light = is_light(theme_mode);
        let dark = i32::from(!light);
        unsafe {
            let _ = DwmSetWindowAttribute(
                self.hwnd,
                windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(DWMWA_USE_IMMERSIVE_DARK_MODE as i32),
                (&dark as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
            let dpi = GetDpiForWindow(self.hwnd);
            // The caption follows the settings theme; the taskbar can have the opposite background.
            for (kind, metric, light_bg) in [
                (ICON_SMALL, SM_CXSMICON, light),
                (ICON_BIG, SM_CXICON, crate::theme::system_taskbar_light()),
            ] {
                let size = GetSystemMetricsForDpi(metric, dpi);
                if let Some(icon) = super::tray::load_brand_icon(light_bg, size) {
                    SendMessageW(self.hwnd, WM_SETICON, WPARAM(kind as usize), LPARAM(icon.0 as isize));
                }
            }
        }
    }

    fn ensure_window(&mut self, prefs: &Prefs) {
        if !self.hwnd.0.is_null() {
            return;
        }
        let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        let title = to_wide("StatBar · 设置");
        let sys_dpi = unsafe { GetDpiForSystem() };
        let scale = (if sys_dpi >= 96 { sys_dpi as f32 } else { 96.0 } / 96.0).max(1.0);
        let mut wa = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        unsafe {
            let _ = SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&mut wa as *mut RECT).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
        }
        let wa_w = (wa.right - wa.left).max(600);
        let wa_h = (wa.bottom - wa.top).max(400);
        let win_w = ((888.0 * scale).round() as i32).min(wa_w - 24);
        let win_h = ((744.0 * scale).round() as i32).min(wa_h - 24);
        let x = wa.left + (wa_w - win_w) / 2;
        let y = wa.top + (wa_h - win_h) / 2;

        match unsafe {
            CreateWindowExW(
                Default::default(),
                PCWSTR(self.class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                x,
                y,
                win_w,
                win_h,
                None,
                None,
                hinst,
                None,
            )
        } {
            Ok(hwnd) => {
                self.hwnd = hwnd;
                self.apply_window_frame(prefs.theme_mode);
            }
            Err(_e) => {}
        }
    }

    fn ensure_edit(
        &mut self,
        purpose: EditPurpose,
        rect_dip: D2D_RECT_F,
        initial_text: &str,
        font_dip: f32,
    ) {
        if self.hwnd.0.is_null() {
            return;
        }
        let scale = (self.dpi / 96.0).max(1.0);
        let pad_x = 8.0f32;
        let outer_h = (rect_dip.bottom - rect_dip.top).max(20.0);
        let inner_h = (font_dip * 1.4).ceil().clamp(16.0, (outer_h - 4.0).max(16.0));
        let pad_y = ((outer_h - inner_h) * 0.5).max(2.0);
        let x = ((rect_dip.left + pad_x) * scale).round() as i32;
        let y = ((rect_dip.top + pad_y) * scale).round() as i32;
        let w = ((rect_dip.right - rect_dip.left - pad_x * 2.0) * scale)
            .round()
            .max(24.0) as i32;
        let h = (inner_h * scale).round().max(16.0) as i32;

        if self.edit_hwnd.0.is_null() {
            let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
            let cls = to_wide("EDIT");
            if let Ok(eh) = unsafe {
                CreateWindowExW(
                    Default::default(),
                    PCWSTR(cls.as_ptr()),
                    PCWSTR::null(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP
                        | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(ES_AUTOHSCROLL),
                    x,
                    y,
                    w,
                    h,
                    self.hwnd,
                    HMENU(9001 as *mut std::ffi::c_void),
                    hinst,
                    None,
                )
            } {
                self.edit_hwnd = eh;
            }
        }
        if !self.edit_hwnd.0.is_null() {
            if self.edit_purpose != purpose {
                self.edit_purpose = purpose;
                let wtxt = to_wide(initial_text);
                let cue = match purpose {
                    EditPurpose::FontSearch => "输入中英文名称筛选字体…",
                    EditPurpose::CitySearch => "输入城市名或拼音，如 厦门 / Shanghai",
                    EditPurpose::PowerAlias => "建议 3 个汉字或 6 个字母，留空恢复默认",
                    EditPurpose::PingTarget => "IP 地址或域名，留空仅检测网关",
                    EditPurpose::AlertValue(..) | EditPurpose::None => "",
                };
                let wcue = to_wide(cue);
                let limit: usize = match purpose {
                    EditPurpose::PowerAlias => 16,
                    EditPurpose::CitySearch => 64,
                    EditPurpose::FontSearch => 64,
                    EditPurpose::PingTarget => PING_TARGET_MAX + 1,
                    EditPurpose::AlertValue(..) => 32,
                    EditPurpose::None => 0,
                };
                unsafe {
                    SendMessageW(
                        self.edit_hwnd,
                        EM_SETLIMITTEXT,
                        windows::Win32::Foundation::WPARAM(limit),
                        windows::Win32::Foundation::LPARAM(0),
                    );
                    SendMessageW(
                        self.edit_hwnd,
                        EM_SETCUEBANNER,
                        windows::Win32::Foundation::WPARAM(1),
                        windows::Win32::Foundation::LPARAM(wcue.as_ptr() as isize),
                    );
                    let _ = SetWindowTextW(self.edit_hwnd, PCWSTR(wtxt.as_ptr()));
                }
            }
            unsafe {
                let _ = MoveWindow(self.edit_hwnd, x, y, w, h, true);
                let _ = ShowWindow(self.edit_hwnd, SW_SHOW);
                if self.focus_edit_pending {
                    self.focus_edit_pending = false;
                    self.input.focus = Some(input::Target::Edit);
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(self.edit_hwnd);
                    self.invalidate();
                }
            }
        }
    }

    fn sync_edit_font(&mut self, family: Option<&str>, size: f32) {
        if self.edit_hwnd.0.is_null() { return; }
        let name = family.filter(|s| !s.trim().is_empty()).unwrap_or("Segoe UI Variable Text");
        let height = -(size * self.dpi / 96.0).round() as i32;
        if self.edit_font.as_ref().is_some_and(|(n,h,_)| n == name && *h == height) { return; }
        let mut lf = LOGFONTW { lfHeight: height, lfWeight: 400, lfCharSet: DEFAULT_CHARSET, ..Default::default() };
        for (dst, unit) in lf.lfFaceName.iter_mut().take(31).zip(name.encode_utf16()) {
            *dst = unit;
        }
        unsafe {
            let font = CreateFontIndirectW(&lf);
            if font.0.is_null() { return; }
            SendMessageW(self.edit_hwnd, WM_SETFONT, windows::Win32::Foundation::WPARAM(font.0 as usize), windows::Win32::Foundation::LPARAM(1));
            if let Some((_, _, old)) = self.edit_font.replace((name.to_owned(), height, font)) {
                let _ = DeleteObject(HGDIOBJ(old.0));
            }
        }
    }

    fn hide_edit(&mut self) {
        if !self.edit_hwnd.0.is_null() {
            unsafe {
                if windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() == self.edit_hwnd {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(self.hwnd);
                }
                let _ = ShowWindow(self.edit_hwnd, SW_HIDE);
            }
        }
        self.edit_purpose = EditPurpose::None;
        self.input.edit_rect = None;
    }

    pub fn read_edit_text(&self) -> String {
        if self.edit_hwnd.0.is_null() {
            return String::new();
        }
        let len = unsafe { GetWindowTextLengthW(self.edit_hwnd) };
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = unsafe { GetWindowTextW(self.edit_hwnd, &mut buf) } as usize;
        OsString::from_wide(&buf[..copied])
            .to_string_lossy()
            .to_string()
    }

    pub fn on_edit_changed(&mut self) {
        let text = self.read_edit_text();
        match self.edit_purpose {
            EditPurpose::FontSearch => {
                self.font_query = text;
                self.font_scroll_y = 0.0;
                self.font_cursor = None;
                self.invalidate();
            }
            EditPurpose::CitySearch => {
                self.city_query = text;
            }
            EditPurpose::PowerAlias => {
                if let Some(id) = self.selected.as_deref().and_then(|key| key.strip_prefix("power:")) {
                    self.alias_drafts.insert(id.into(), text);
                }
            }
            EditPurpose::PingTarget => {
                self.ping_draft = Some(text);
                self.ping_feedback = None;
                self.invalidate();
            }
            EditPurpose::AlertValue(..) => {
                if let Some(draft) = &mut self.alert_edit {
                    draft.text = text;
                    draft.error = None;
                    self.invalidate();
                }
            }
            EditPurpose::None => {}
        }
    }

    pub fn on_mouse_wheel(&mut self, phys_x: i32, phys_y: i32, delta: i16) {
        let scale = (self.dpi / 96.0).max(1.0);
        let dip_x = phys_x as f32 / scale;
        let dip_y = phys_y as f32 / scale;
        let step = if delta > 0 { -48.0 } else { 48.0 };
        if let Some(pr) = self.preview_rect {
            if inside(pr, dip_x, dip_y) && self.preview_max_scroll > 0.5 {
                self.preview_scroll_x =
                    (self.preview_scroll_x.max(0.0) + step).clamp(0.0, self.preview_max_scroll);
                self.invalidate();
                return;
            }
        }
        if let Some(fr) = self.font_list_rect {
            if self.font_dropdown_open && inside(fr, dip_x, dip_y) && self.font_max_scroll > 0.5 {
                self.font_scroll_y = (self.font_scroll_y + step).clamp(0.0, self.font_max_scroll);
                self.font_cursor = None;
                self.invalidate();
                return;
            }
        }
        if dip_x < RAIL_W {
            self.rail_scroll_y = (self.rail_scroll_y + step).clamp(0.0, self.rail_max_scroll);
        } else {
            self.scroll_y = (self.scroll_y + step).clamp(0.0, self.max_scroll);
        }
        self.invalidate();
    }

    pub fn on_lbutton_down(
        &mut self,
        phys_x: i32,
        phys_y: i32,
        prefs: &mut Prefs,
    ) -> bool {
        let scale = (self.dpi / 96.0).max(1.0);
        let x = phys_x as f32 / scale;
        let y = phys_y as f32 / scale;

        self.input.focus = None;
        self.focus_edit_pending = false;
        self.input.pressed = None;
        self.input.hover = Some((x, y));
        self.invalidate();
        // Clicking anywhere inside the rounded edit frame (including padding) focuses the child EDIT.
        if let Some(edit_rect) = self.input.edit_rect {
            if inside(edit_rect, x, y) && !self.edit_hwnd.0.is_null() {
                self.input.focus = Some(input::Target::Edit);
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(self.edit_hwnd);
                }
                return false;
            }
        }
        // Check sliders first
        for sl in &self.sliders {
            if inside(expand_y(sl.track_rect, 8.0), x, y) {
                let sl_clone = sl.clone();
                self.input.before_slide = Some(prefs.clone());
                apply_slider_value(&sl_clone, x, prefs);
                self.active_slider = Some(sl_clone);
                return true;
            }
        }

        if self.start_card_drag(x, y) {
            return false;
        }

        // Check rail rows for drag-start (only on left 182px of row, leaving toggle switch clickable)
        if x < RAIL_W - 52.0 {
            for row in &self.rail_rows {
                if inside(row.rect, x, y) {
                    self.rail_drag_key = Some(row.key.clone());
                    self.rail_drag_start_y = y;
                    self.rail_dragging = false;
                    return false;
                }
            }
        }

        // Check hit buttons
        for hit in self.hits.iter().rev() {
            if inside(hit.rect, x, y) {
                self.input.pressed = Some(hit.clone());
                break;
            }
        }
        false
    }

    pub fn on_mouse_move(&mut self, phys_x: i32, phys_y: i32, prefs: &mut Prefs) -> bool {
        let scale = (self.dpi / 96.0).max(1.0);
        let x = phys_x as f32 / scale;
        let y = phys_y as f32 / scale;

        let hovered = |point: Option<(f32, f32)>| point.and_then(|(px, py)| self.hits.iter().rposition(|hit| inside(hit.rect, px, py)));
        let tipped = |point: Option<(f32, f32)>| point.and_then(|(px, py)| self.tooltips.iter().rposition(|(r, _)| inside(*r, px, py)));
        let next = Some((x, y));
        if hovered(self.input.hover) != hovered(next) || tipped(self.input.hover) != tipped(next) {
            self.invalidate();
        }
        self.input.hover = next;
        if let Some(ref sl) = self.active_slider {
            apply_slider_value(sl, x, prefs);
            return true;
        }
        if let Some(drag) = &mut self.card_drag {
            drag.pointer = (x, y);
            drag.active |= (y - drag.start_y).abs() >= 6.0;
            self.invalidate();
        }
        if self.rail_drag_key.is_some() {
            self.rail_drag_last_y = y;
            if !self.rail_dragging && (y - self.rail_drag_start_y).abs() >= 6.0 {
                self.rail_dragging = true;
            }
            if self.rail_dragging {
                self.rail_insert_y = self.find_rail_drop(y).map(|(_, _, iy)| iy);
                self.invalidate();
            }
        }
        false
    }

    pub fn on_lbutton_up(
        &mut self,
        phys_x: i32,
        phys_y: i32,
        all_keys: &[String],
        prefs: &mut Prefs,
    ) -> (bool, Option<SettingsAction>) {
        let scale = (self.dpi / 96.0).max(1.0);
        let x = phys_x as f32 / scale;
        let y = phys_y as f32 / scale;

        self.invalidate();
        if self.active_slider.is_some() {
            if let Err(error) = prefs.save() {
                self.cancel_press(prefs);
                self.save_error = Some(error.to_string());
            } else if let Some(slider) = self.active_slider.take() {
                self.input.before_slide = None;
                self.invalidate_slider_undo(&slider.id);
            }
            return (true, None);
        }

        if let Some(drag_key) = self.rail_drag_key.take() {
            let was_drag = self.rail_dragging;
            self.rail_dragging = false;
            self.rail_insert_y = None;
            if was_drag {
                // Allow dropping anywhere inside the rail list container, including the 4 DIP gaps
                // between rows where the blue insertion indicator is drawn.
                if self.can_drop_in_rail(x, y) {
                    if let Some((target, after, _)) = self.find_rail_drop(y) {
                        let avail: Vec<&str> = all_keys.iter().map(|s| s.as_str()).collect();
                        match prefs.update_and_save(|next| next.move_item(&avail, &drag_key, &target, after)) {
                            Ok(true) => return (true, None),
                            Err(error) => self.save_error = Some(error.to_string()),
                            Ok(false) => {}
                        }
                    }
                }
                self.invalidate();
                return (false, None);
            } else {
                if !self.rail_rows.iter().any(|r| r.key == drag_key && inside(r.rect, x, y)) {
                    return (false, None);
                }
                return (false, Some(SettingsAction::SelectPage(Some(drag_key))));
            }
        }

        if let Some(drag) = self.card_drag.take() {
            return (false, self.card_drop_action(drag, x, y));
        }

        let action = self.input.pressed.take().filter(|down| {
            inside(down.rect, x, y) && self.hits.iter().rev().find(|h| inside(h.rect, x, y))
                .is_some_and(|h| h.action == down.action)
        });
        (false, action.map(|hit| hit.action))
    }

    fn save_ping_target(&mut self, prefs: &mut Prefs) -> bool {
        if !self.can_submit_edit(EditPurpose::PingTarget) { return false; }
        let raw = self.read_edit_text();
        let target = raw.trim();
        if target.len() > PING_TARGET_MAX || !crate::monitor::network::valid_target(target) {
            self.ping_feedback = Some("无效目标。请输入 IP 地址或 ASCII 域名，不含端口、网址路径或空格。".into());
            self.focus_edit_pending = true;
            return false;
        }
        let changed = prefs.ping_target != target;
        if changed && !self.commit_setting(prefs, |p| p.ping_target = target.into()) {
            return false;
        }
        self.ping_draft = None;
        if raw != target {
            let text = to_wide(target);
            unsafe { let _ = SetWindowTextW(self.edit_hwnd, PCWSTR(text.as_ptr())); }
        }
        self.ping_feedback = Some(if target.is_empty() { "已保存：仅检测默认网关。" } else { "已保存自定义目标。" }.into());
        changed
    }

    fn commit_setting(&mut self, prefs: &mut Prefs, change: impl FnOnce(&mut Prefs)) -> bool {
        match prefs.update_and_save(change) {
            Ok(()) => true,
            Err(e) => {
                self.save_error = Some(e.to_string());
                false
            }
        }
    }

    fn invalidate_slider_undo(&mut self, id: &SliderId) {
        let reset = self.undo.as_ref().is_some_and(|u| u.before.includes_reset_fields());
        let invalidates = match id {
            SliderId::ItemFont(key) | SliderId::ItemDiameter(key) | SliderId::ItemColW(key)
            | SliderId::ItemColH(key) | SliderId::ItemHorizW(key) | SliderId::ItemHorizH(key) => {
                !Prefs::is_readout(key)
            }
            SliderId::ItemGap(key) => reset && !Prefs::is_readout(key),
            SliderId::GlobalDiameter | SliderId::GlobalColW | SliderId::GlobalColH
            | SliderId::GlobalHorizW | SliderId::GlobalHorizH => reset,
            _ => false,
        };
        if invalidates {
            self.style_feedback = None;
            self.undo = None;
        }
    }

    fn can_drop_in_rail(&self, x: f32, y: f32) -> bool {
        !self.rail_rows.is_empty()
            && x >= 0.0
            && x < RAIL_W
            && y >= self.rail_list_clip.top - 8.0
            && y <= self.rail_list_clip.bottom + 8.0
    }

    fn find_rail_drop(&self, y: f32) -> Option<(String, bool, f32)> {
        for row in &self.rail_rows {
            let mid = (row.rect.top + row.rect.bottom) * 0.5;
            if y < mid {
                return Some((row.key.clone(), false, row.rect.top));
            }
        }
        let last = self.rail_rows.last()?;
        Some((last.key.clone(), true, last.rect.bottom))
    }

    /// Applies a clicked action and returns `(strip_needs_refresh, detail_to_open, should_exit, send_test_alert)`.
    pub fn execute_action(
        &mut self,
        action: SettingsAction,
        prefs: &mut Prefs,
        weather: &mut WeatherModule,
        ai: &mut AiModule,
        host_hwnd: HWND,
    ) -> (bool, Option<String>, bool, bool) {
        let mut strip_dirty = false;
        let mut open_detail = None;
        let mut exit = false;
        let mut send_test_alert = false;
        self.style_feedback = None;
        match action {
            SettingsAction::SelectPage(page) => self.select_page(page, prefs),
            SettingsAction::SelectAlertGroup(ai) => self.select_alert_group(ai),
            SettingsAction::OpenAiAlerts => {
                self.select_page(Some(ALERTS_KEY.into()), prefs);
                self.select_alert_group(true);
            }
            SettingsAction::ToggleAlert(kind) => {
                strip_dirty = self.commit_setting(prefs, |p| {
                    let rule = p.alerts.rule_mut(kind);
                    rule.enabled = !rule.enabled;
                });
            }
            SettingsAction::EditAlert(kind, field) => self.begin_alert_edit(kind, field, prefs),
            SettingsAction::SaveAlert(kind, field) => strip_dirty = self.save_alert_edit(kind, field, prefs),
            SettingsAction::CancelAlertEdit => self.end_alert_edit(),
            SettingsAction::SavePingTarget => strip_dirty = self.save_ping_target(prefs),
            SettingsAction::TogglePopupCard(key, card) => {
                if popup_cards::optional_card(&key, card) {
                    strip_dirty = self.commit_setting(prefs, |p| p.toggle_card(&key, card));
                }
            }
            SettingsAction::MovePopupCard(key, card, target, after) => {
                strip_dirty = self.move_popup_card(&key, card, target, after, prefs);
            }
            SettingsAction::StepPopupCard(key, card, down) => {
                if let Some(target) = popup_cards::move_neighbor(&prefs.card_order(&key), card, down) {
                    strip_dirty = self.move_popup_card(&key, card, target, down, prefs);
                    if strip_dirty {
                        self.retain_card_focus(&key, card, down);
                    }
                }
            }
            SettingsAction::ResetPopupCards(key) => {
                strip_dirty = self.commit_setting(prefs, |p| p.reset_cards(&key));
            }
            SettingsAction::SetProcessCount(key, count) => {
                if popup_cards::PROCESS_COUNTS.contains(&count) && prefs.process_count(&key) != count {
                    strip_dirty = self.commit_setting(prefs, |p| p.set_process_count(&key, count));
                }
            }
            SettingsAction::ToggleItem(key) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.toggle_item(&key));
            }
            SettingsAction::ResetOrder => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.item_order.clear());
            }
            SettingsAction::ViewDetail(key) => {
                open_detail = Some(key);
            }
            SettingsAction::SetTheme(mode) => {
                strip_dirty = self.commit_setting(prefs, |p| p.theme_mode = mode);
                if strip_dirty { self.apply_window_frame(mode); }
            }
            SettingsAction::SetColorScheme(scheme) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.color_scheme = scheme);
            }
            SettingsAction::SetDarkGaugeTrack(dark) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.dark_gauge_track = dark);
            }
            SettingsAction::SetTaskbarTarget(target) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.taskbar_target = target.clamp(0, 1));
            }
            SettingsAction::ToggleLogin => {
                let next = !starts_on_login();
                if !set_starts_on_login(next) {
                    self.save_error = Some("无法修改开机启动项，请检查系统权限或安全软件拦截。".into());
                }
            }
            SettingsAction::SetInterval(sec) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.interval = sec);
            }
            SettingsAction::ToggleLowBatteryAlert => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.low_battery_alert = !prefs.low_battery_alert);
            }
            SettingsAction::SetLowBatteryThreshold(pct) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.low_battery_threshold = pct.clamp(10, 30));
            }
            SettingsAction::TestLowBatteryAlert => {
                send_test_alert = true;
                self.feedback = Some("已发送低电量测试通知".into());
            }
            SettingsAction::ToggleFontDropdown => {
                if self.font_dropdown_open {
                    self.close_font_dropdown();
                } else {
                    self.font_dropdown_open = true;
                    self.font_scroll_y = 0.0;
                    self.font_cursor = None;
                    self.font_query.clear();
                    self.reveal_edit_pending = true;
                }
            }
            SettingsAction::ChooseFont(key) => {
                strip_dirty = self.commit_setting(prefs, |p| p.typeface = key);
                if strip_dirty && self.font_dropdown_open {
                    self.close_font_dropdown();
                }
            }
            SettingsAction::ToggleUniformFont => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.uniform_strip_font = !prefs.uniform_strip_font);
            }
            SettingsAction::SetStripWeight(w) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.strip_weight = w);
            }
            SettingsAction::SetShape(key, kind) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.set_meter_kind(&key, kind));
                if strip_dirty && !Prefs::is_readout(&key) { self.undo = None; }
            }
            SettingsAction::SetRingWeight(key, w) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.edit_style(&key, |s| s.weight = Some(w)));
                if strip_dirty && !Prefs::is_readout(&key) { self.undo = None; }
            }
            SettingsAction::SetColor(key, pal_idx) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.edit_style(&key, |s| s.palette = Some(pal_idx)));
                if strip_dirty && !Prefs::is_readout(&key) { self.undo = None; }
            }
            SettingsAction::SetTextMode(key, mode) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.edit_style(&key, |s| s.text_mode = Some(mode)));
                if strip_dirty && !Prefs::is_readout(&key) { self.undo = None; }
            }
            SettingsAction::SetHistoryPeriod(key, sec) => {
                strip_dirty = self.commit_setting(prefs, |prefs| {
                    prefs.history_seconds.insert(key, sec);
                });
            }
            SettingsAction::SetFixedScale(key, fixed) => {
                strip_dirty = self.commit_setting(prefs, |prefs| {
                    prefs.fixed_scale.retain(|k| k != &key);
                    if fixed {
                        prefs.fixed_scale.push(key);
                    }
                });
            }
            SettingsAction::SetNetworkMode(mode) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.network_mode = mode);
            }
            SettingsAction::SetNetworkAllInterfaces(all) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.network_all_interfaces = all);
            }
            SettingsAction::ToggleNetworkArrows => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.hide_network_arrows = !prefs.hide_network_arrows);
            }
            SettingsAction::SetNetworkArrowWeight(weight) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.network_arrow_weight = weight);
            }
            SettingsAction::SetNetworkArrowColorMode(mode) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.network_arrow_color_mode = mode);
            }
            SettingsAction::SetNetworkUpColor(palette) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.network_up_palette = palette);
            }
            SettingsAction::SetNetworkDownColor(palette) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.network_down_palette = palette);
            }
            SettingsAction::SetWeatherIconMode(mode) => {
                strip_dirty = self.commit_setting(prefs, |prefs| prefs.weather_icon_mode = mode);
            }
            SettingsAction::SetWeatherTextMode(idx) => {
                strip_dirty = self.commit_setting(prefs, |prefs| {
                    prefs.temperature_only = idx == 2;
                    prefs.weather_condition = idx == 1;
                });
            }
            SettingsAction::SearchCity => {
                if !weather.searching && self.can_submit_edit(EditPurpose::CitySearch) {
                    let q = self.read_edit_text();
                    self.city_query = q.clone();
                    weather.start_city_search(host_hwnd, &q);
                }
            }
            SettingsAction::PickCity(city) => {
                match weather.select_city(prefs, &city, host_hwnd) {
                    Ok(()) => {
                        self.city_query = prefs.city.clone();
                        self.hide_edit();
                        strip_dirty = true;
                    }
                    Err(e) => {
                        self.save_error = Some(e.to_string());
                    }
                }
            }
            SettingsAction::SavePowerAlias(id) => {
                if self.can_submit_edit(EditPurpose::PowerAlias)
                    && self.selected.as_deref().and_then(|key| key.strip_prefix("power:")) == Some(id.as_str())
                {
                    let raw = self.read_edit_text();
                    let alias = raw.trim().to_owned();
                    let res = prefs.update_and_save(|next| {
                        if alias.is_empty() {
                            next.battery_names.remove(&id);
                        } else {
                            next.battery_names.insert(id.clone(), alias.clone());
                        }
                    });
                    self.feedback = Some(match res {
                        Ok(()) => {
                            self.alias_drafts.remove(&id);
                            if raw != alias {
                                let text = to_wide(&alias);
                                unsafe { let _ = SetWindowTextW(self.edit_hwnd, PCWSTR(text.as_ptr())); }
                            }
                            strip_dirty = true;
                            "已保存任务栏简称".into()
                        }
                        Err(e) => format!("无法保存任务栏简称：{e}"),
                    });
                }
            }
            SettingsAction::RestoreRemovedBatteries => {
                let removed = prefs.removed_batteries.len();
                if removed > 0 {
                    let res = prefs.update_and_save(|next| next.restore_removed_batteries());
                    self.feedback = Some(match res {
                        Ok(()) => {
                            strip_dirty = true;
                            format!("已恢复 {removed} 台设备；设备连接后会重新出现。")
                        }
                        Err(e) => format!("无法恢复设备：{e}"),
                    });
                }
            }
            SettingsAction::RevertItem(key) => {
                self.style_feedback = Some(match prefs.update_and_save(|next| next.revert_item(&key)) {
                    Ok(true) => {
                        if !Prefs::is_readout(&key) { self.undo = None; }
                        strip_dirty = true;
                        "已还原 1 项的样式；采集设置不变。".into()
                    }
                    Ok(false) => "此项没有样式覆盖；影响 0 项。".into(),
                    Err(e) => format!("还原此项失败，已保留原设置：{e}"),
                });
            }
            batch @ (SettingsAction::ApplyAll(_) | SettingsAction::ResetAllStyles) => {
                let reset = matches!(batch, SettingsAction::ResetAllStyles);
                let before = StyleSnapshot::capture(prefs, reset);
                let original = prefs.clone();
                let result = prefs.update_and_save(|next| {
                    match batch {
                        SettingsAction::ApplyAll(key) => next.apply_all_style(&key),
                        _ => next.reset_all_styles(),
                    }
                    next.style_impact(&original, &self.batch_keys)
                });
                self.style_feedback = Some(match result {
                    Ok(count) => {
                        if before != StyleSnapshot::capture(prefs, reset) {
                            self.undo = Some(StyleUndo { before });
                            strip_dirty = true;
                        }
                        if reset { format!("已恢复仪表默认样式；影响 {count} 项。") }
                        else { format!("已应用仪表样式；影响 {count} 项。") }
                    }
                    Err(e) => format!("保存批量样式失败，已保留原设置：{e}"),
                });
            }
            SettingsAction::UndoStyles => {
                if let Some(undo) = &self.undo {
                    let original = prefs.clone();
                    let result = prefs.update_and_save(|next| {
                        undo.before.restore(next);
                        next.style_impact(&original, &self.batch_keys)
                    });
                    self.style_feedback = Some(match result {
                        Ok(count) => {
                            self.undo = None;
                            strip_dirty = true;
                            format!("已撤销批量样式；影响 {count} 项。")
                        }
                        Err(e) => format!("撤销保存失败，已保留原设置，可重试：{e}"),
                    });
                }
            }
            SettingsAction::ToggleShowUsedQuota => {
                strip_dirty = self.commit_setting(prefs, |p| p.show_used_quota = !p.show_used_quota);
            }
            SettingsAction::SetTokenFallback(v) => {
                strip_dirty = self.commit_setting(prefs, |p| p.token_fallback = v);
            }
            SettingsAction::RefreshAi => {
                ai.poll_if_due(host_hwnd, true);
            }
            SettingsAction::ResetSlider(id) => {
                match prefs.update_and_save(|next| reset_slider_value(&id, next)) {
                    Ok(()) => {
                        self.invalidate_slider_undo(&id);
                        strip_dirty = true;
                    }
                    Err(e) => {
                        self.save_error = Some(e.to_string());
                    }
                }
            }
            SettingsAction::ScrollPreview(dir) => {
                self.preview_scroll_x = (self.preview_scroll_x.max(0.0) + dir as f32 * 120.0)
                    .clamp(0.0, self.preview_max_scroll);
            }
            SettingsAction::RequestExitApp => {
                self.pending_exit_confirm = true;
                self.input.focus = Some(input::Target::Button(SettingsAction::CancelExitApp));
            }
            SettingsAction::CancelExitApp => {
                self.pending_exit_confirm = false;
            }
            SettingsAction::ExitApp => {
                self.pending_exit_confirm = false;
                exit = true;
            }
        }

        self.invalidate();
        (strip_dirty, open_detail, exit, send_test_alert)
    }

    pub fn paint(
        &mut self,
        hdc: HDC,
        gfx: &Graphics,
        all_items: &[StripItem],
        prefs: &Prefs,
        weather: &WeatherModule,
        ai: &AiModule,
        power: &crate::power::PowerModule,
    ) {
        if self.hwnd.0.is_null() {
            return;
        }
        let mut rc = RECT::default();
        if unsafe { GetClientRect(self.hwnd, &mut rc) }.is_err() {
            return;
        }
        let phys_w = (rc.right - rc.left).max(1);
        let phys_h = (rc.bottom - rc.top).max(1);
        let raw_dpi = unsafe { GetDpiForWindow(self.hwnd) };
        let dpi = if raw_dpi >= 96 { raw_dpi as f32 } else { 96.0 };
        self.dpi = dpi;
        self.client_w = phys_w;
        self.client_h = phys_h;

        self.hits.clear();
        self.sliders.clear();
        self.rail_rows.clear();
        self.tooltips.clear();
        self.all_body_focus.clear();

        let pal = crate::theme::palette(prefs.theme_mode);
        let light = crate::theme::system_taskbar_light();
        let preview_height = self.preview_height.unwrap_or(42.0);
        let mut desired_edit: Option<(EditPurpose, D2D_RECT_F, String)> = None;

        let mut hits = Vec::new();
        let mut sliders = Vec::new();
        let mut rail_rows = Vec::new();
        let mut card_rows = Vec::new();
        let mut tooltips: Vec<(D2D_RECT_F, String)> = Vec::new();
        let mut all_body_focus: Vec<(D2D_RECT_F, input::Target)> = Vec::new();
        let mut content_max_scroll = 0.0f32;
        let mut rail_max = 0.0f32;
        let mut rail_list_clip = D2D_RECT_F::default();
        let mut all_rail_focus = Vec::new();
        let mut painted_rail_scroll = 0.0;
        let mut body_view_rect = D2D_RECT_F::default();
        let mut font_max = 0.0f32;
        let mut font_list_layout = None;
        let mut font_choice_count = 0;
        let mut preview_max = 0.0f32;
        let mut preview_rect: Option<D2D_RECT_F> = None;
        let mut preview_eff = self.preview_scroll_x.max(0.0);

        let selected = self.selected.clone();
        let sel_item = selected.as_deref().and_then(|key| all_items.iter().find(|item| item.key == key));
        let unavailable = sel_item.is_none() && selected.as_deref().is_some_and(|key| {
            !matches!(key, SOURCES_KEY | DEVICES_KEY | ALERTS_KEY | "power:pc")
        });
        if let Some(item) = sel_item {
            self.selected_title = Some(page_item_title(&item.key, &item.title));
        }
        if unavailable {
            if self.unavailable_scroll.is_none() {
                self.unavailable_scroll = Some(self.scroll_y);
                self.scroll_y = 0.0;
                self.focus_edit_pending = false;
                self.reveal_edit_pending = false;
                self.input.focus = self.input.focus.take().filter(|focus| {
                    self.all_rail_focus.iter().any(|(_, rail, _)| rail == focus)
                });
                self.hide_edit();
            }
        } else if let Some(saved_scroll) = self.unavailable_scroll.take() {
            self.scroll_y = saved_scroll;
        }
        let scroll_y = self.scroll_y;
        let rail_scroll_y = self.rail_scroll_y;
        let font_dropdown_open = self.font_dropdown_open;
        let font_query = self.font_query.clone();
        let font_scroll_y = self.font_scroll_y;
        let preview_scroll_x = self.preview_scroll_x;
        let pending_exit_confirm = self.pending_exit_confirm;
        let city_query = self.city_query.clone();
        let alias_draft = selected.as_deref().and_then(|key| key.strip_prefix("power:")).map(|id| {
            self.alias_drafts.get(id).or_else(|| prefs.battery_names.get(id)).map_or("", String::as_str)
        }).unwrap_or_default();
        let feedback = self.feedback.as_deref();

        self.batch_keys = all_items.iter().map(|item| item.key.clone()).collect();
        let has_undo = self.undo.is_some();
        let style_feedback = self.style_feedback.as_deref();
        let fonts = &self.fonts;
        let rail_insert_y = self.rail_insert_y;
        let hover_pt = self.input.hover;

        let _ = gfx.paint_dc_buffered(hdc, phys_w, phys_h, dpi, |g, w, h| {
            let family = prefs.typeface.as_deref();

            // Window background & left rail
            fill_rect(g, D2D_RECT_F { left: 0.0, top: 0.0, right: w, bottom: h }, hex_color(pal.canvas));
            fill_rect(g, D2D_RECT_F { left: 0.0, top: 0.0, right: RAIL_W, bottom: h }, hex_color(pal.rail));
            fill_rect(g, D2D_RECT_F { left: RAIL_W, top: 0.0, right: RAIL_W + 1.0, bottom: h }, hex_color(pal.line));

            // Brand header aligned horizontally with the rail icon grid and vertically with the right header
            let brand_emblem_rect = D2D_RECT_F { left: 17.0, top: 21.0, right: 41.0, bottom: 45.0 };
            draw_brand_emblem(g, is_light(prefs.theme_mode), brand_emblem_rect);
            draw_text_line(
                g,
                family,
                "StatBar",
                18.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F { left: 48.0, top: 18.0, right: RAIL_W - 62.0, bottom: 48.0 },
                hex_color(pal.ink),
            );
            let ver_text = concat!("v", env!("CARGO_PKG_VERSION"));
            let ver_w = (text_width(g, family, ver_text, 10.5, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 14.0).clamp(40.0, 60.0);
            let ver_pill = D2D_RECT_F { left: RAIL_W - 16.0 - ver_w, top: 24.0, right: RAIL_W - 16.0, bottom: 42.0 };
            fill_round(g, ver_pill, 9.0, hex_with_alpha(pal.accent, 0.14));
            draw_text_line(
                g,
                family,
                ver_text,
                10.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                ver_pill,
                hex_color(pal.accent),
            );

            // At short/high-DPI sizes, scroll categories, indicators and footer together below the brand.
            // At normal sizes, retain the fixed categories/footer and scroll only the indicators.
            let list_start = 262.0;
            let footer_h = 72.0;
            let row_h = 38.0;
            let list_height = h - list_start - footer_h;
            let compact = list_height < 2.0 * row_h;
            let total_rail_h = all_items.len() as f32 * row_h;
            let rail_end = if compact { list_start + total_rail_h + footer_h } else { h };
            let rail_view_rect = D2D_RECT_F { left: 0.0, top: 56.0, right: RAIL_W, bottom: h.max(56.0) };
            rail_max = (total_rail_h - list_height).max(0.0);
            let rail_scroll_y = rail_scroll_y.min(rail_max);
            painted_rail_scroll = rail_scroll_y;
            let offset = if compact { rail_scroll_y } else { 0.0 };
            unsafe { g.dc_target.PushAxisAlignedClip(&rail_view_rect, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE); }

            // Left rail categories (top aligned with right body_top = 60.0)
            let cat_general = D2D_RECT_F { left: 10.0, top: 60.0 - offset, right: RAIL_W - 10.0, bottom: 96.0 - offset };
            draw_rail_cat(
                g,
                family,
                &pal,
                cat_general,
                Icon::General,
                pal.accent,
                "通用设置",
                selected.is_none(),
            );
            add_rail_control(cat_general, SettingsAction::SelectPage(None), compact, rail_view_rect, &mut all_rail_focus, &mut hits);

            let cat_sources = D2D_RECT_F { top: 100.0 - offset, bottom: 136.0 - offset, ..cat_general };
            draw_rail_cat(
                g,
                family,
                &pal,
                cat_sources,
                Icon::AiService,
                pal.accent,
                SOURCES_TITLE,
                selected.as_deref() == Some(SOURCES_KEY),
            );
            add_rail_control(cat_sources, SettingsAction::SelectPage(Some(SOURCES_KEY.into())), compact, rail_view_rect, &mut all_rail_focus, &mut hits);

            let cat_devices = D2D_RECT_F { top: 140.0 - offset, bottom: 176.0 - offset, ..cat_general };
            draw_rail_cat(
                g,
                family,
                &pal,
                cat_devices,
                Icon::Devices,
                pal.accent,
                DEVICES_TITLE,
                selected.as_deref() == Some(DEVICES_KEY),
            );
            add_rail_control(cat_devices, SettingsAction::SelectPage(Some(DEVICES_KEY.into())), compact, rail_view_rect, &mut all_rail_focus, &mut hits);

            let is_alerts = selected.as_deref() == Some(ALERTS_KEY);
            let cat_alerts = D2D_RECT_F { top: 180.0 - offset, bottom: 216.0 - offset, ..cat_general };
            draw_rail_cat(g, family, &pal, cat_alerts, Icon::General, pal.accent, ALERTS_TITLE, is_alerts);
            add_rail_control(cat_alerts, SettingsAction::SelectPage(Some(ALERTS_KEY.into())), compact, rail_view_rect, &mut all_rail_focus, &mut hits);

            fill_rect(
                g,
                D2D_RECT_F { left: 17.0, top: 226.0 - offset, right: RAIL_W - 16.0, bottom: 227.0 - offset },
                hex_color(pal.line),
            );

            let shown_cnt = all_items.iter().filter(|it| prefs.shown(&it.key)).count();
            let label_top = 236.0 - offset;
            draw_text_line(
                g,
                family,
                "任务栏指标",
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F { left: 17.0, top: label_top, right: RAIL_W - 64.0, bottom: label_top + 18.0 },
                hex_color(pal.muted),
            );
            let cnt_pill = D2D_RECT_F { left: RAIL_W - 56.0, top: label_top, right: RAIL_W - 16.0, bottom: label_top + 18.0 };
            fill_round(g, cnt_pill, 9.0, hex_color(pal.tile));
            draw_text_line(
                g,
                family,
                &format!("{shown_cnt}/{}", all_items.len()),
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                cnt_pill,
                hex_color(pal.muted),
            );

            // Rail scrollable indicator list
            let list_top = list_start - rail_scroll_y;
            let list_end = if compact { list_top + total_rail_h } else { h - footer_h };
            let clip_top = if compact { list_top.clamp(rail_view_rect.top, rail_view_rect.bottom) } else { list_start };
            let list_clip = D2D_RECT_F {
                top: clip_top,
                bottom: list_end.clamp(clip_top, rail_view_rect.bottom),
                ..rail_view_rect
            };
            rail_list_clip = list_clip;

            unsafe {
                g.dc_target.PushAxisAlignedClip(
                    &list_clip,
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
            }
            for (idx, item) in all_items.iter().enumerate() {
                let ry = list_top + idx as f32 * row_h;
                let row_rect = D2D_RECT_F { left: 10.0, top: ry, right: RAIL_W - 10.0, bottom: ry + 34.0 };
                let select_rect = D2D_RECT_F { right: RAIL_W - 54.0, ..row_rect };
                let tog_rect = D2D_RECT_F { left: RAIL_W - 50.0, top: ry + 7.0, right: RAIL_W - 16.0, bottom: ry + 27.0 };
                let reveal_clip = if compact { rail_view_rect } else { list_clip };
                all_rail_focus.push((select_rect, input::Target::Button(SettingsAction::SelectPage(Some(item.key.clone()))), Some(reveal_clip)));
                all_rail_focus.push((tog_rect, input::Target::Button(SettingsAction::ToggleItem(item.key.clone())), Some(reveal_clip)));
                let Some(visible_row) = clip_rect(select_rect, list_clip) else { continue; };
                rail_rows.push(RailRowHit { rect: visible_row, key: item.key.clone() });
                hits.push(HitRegion { rect: visible_row, action: SettingsAction::SelectPage(Some(item.key.clone())) });
                let chosen = selected.as_deref() == Some(item.key.as_str());
                let shown = prefs.shown(&item.key);
                let icon = item_icon(&item.key, &item.title);
                let (selected_bg, selected_fg) = selected_colors(&pal);
                let badge_hex = if chosen { selected_fg } else { pal.muted };
                if chosen {
                    fill_round(g, row_rect, 8.0, hex_color(selected_bg));
                    fill_round(
                        g,
                        D2D_RECT_F {
                            left: row_rect.left,
                            top: row_rect.top + 7.0,
                            right: row_rect.left + 3.0,
                            bottom: row_rect.bottom - 7.0,
                        },
                        1.5,
                        hex_color(badge_hex),
                    );
                }
                // Subtle 6-dot drag grip indicating vertical reorderability
                let grip_col = hex_with_alpha(if chosen { selected_fg } else { pal.dim }, 0.65);
                for dy in [12.0, 16.0, 20.0] {
                    for dx in [14.0, 17.5] {
                        fill_rect(
                            g,
                            D2D_RECT_F { left: dx, top: ry + dy, right: dx + 1.8, bottom: ry + dy + 1.8 },
                            grip_col,
                        );
                    }
                }
                // Unified 24x24 rounded icon badge
                let icon_box = D2D_RECT_F {
                    left: 23.0,
                    top: ry + 5.0,
                    right: 47.0,
                    bottom: ry + 29.0,
                };
                fill_round(g, icon_box, 6.0, hex_color(if chosen { selected_bg } else { pal.card }));
                draw_vector_icon(g, icon, 14.0, icon_box, hex_color(badge_hex));
                let caption = rail_item_caption(&item.key, &item.title);
                draw_text_line(
                    g,
                    family,
                    &caption,
                    13.0,
                    if chosen { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    D2D_RECT_F { left: 53.0, top: ry, right: RAIL_W - 56.0, bottom: ry + 34.0 },
                    hex_color(if chosen { selected_fg } else if shown { pal.ink } else { pal.muted }),
                );

                // Toggle switch on right
                draw_toggle(g, &pal, tog_rect, shown);
                if let Some(rect) = clip_rect(tog_rect, list_clip) {
                    hits.push(HitRegion { rect, action: SettingsAction::ToggleItem(item.key.clone()) });
                }
            }
            if let Some(iy) = rail_insert_y {
                fill_rect(
                    g,
                    D2D_RECT_F { left: 14.0, top: iy - 1.5, right: RAIL_W - 14.0, bottom: iy + 1.5 },
                    hex_color(pal.accent),
                );
            }
            unsafe {
                g.dc_target.PopAxisAlignedClip();
            }

            // Rail footer
            let footer_end = rail_end - offset;
            draw_text_line(
                g,
                family,
                "上下拖动指标可调整顺序",
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F { left: 10.0, top: footer_end - 66.0, right: RAIL_W - 10.0, bottom: footer_end - 46.0 },
                hex_color(pal.dim),
            );
            let reset_ord = D2D_RECT_F { left: 14.0, top: footer_end - 42.0, right: RAIL_W - 14.0, bottom: footer_end - 12.0 };
            if prefs.item_order.is_empty() {
                draw_disabled_button(g, family, &pal, reset_ord, "恢复默认顺序");
            } else {
                draw_button(g, family, &pal, reset_ord, "恢复默认顺序", pal.card, pal.ink);
                add_rail_control(reset_ord, SettingsAction::ResetOrder, compact, rail_view_rect, &mut all_rail_focus, &mut hits);
            }
            if rail_max > 0.5 {
                let track = if compact { rail_view_rect } else { list_clip };
                let vh = track.bottom - track.top;
                let thumb_h = (vh * vh / (vh + rail_max)).clamp(vh.min(24.0), vh);
                let thumb_y = track.top + rail_scroll_y / rail_max * (vh - thumb_h);
                fill_round(g, D2D_RECT_F { left: RAIL_W - 6.0, top: thumb_y, right: RAIL_W - 3.0, bottom: thumb_y + thumb_h }, 1.5, hex_with_alpha(pal.muted, 0.5));
            }
            unsafe { g.dc_target.PopAxisAlignedClip(); }

            // Right main header with colored icon badge
            let mx = RAIL_W + 20.0;
            let mw = (w - mx - 20.0).max(0.0);
            let is_sources = selected.as_deref() == Some(SOURCES_KEY);
            let is_devices = selected.as_deref() == Some(DEVICES_KEY);
            let is_pc_layout_only = selected.as_deref() == Some("power:pc") && sel_item.is_none();
            let has_taskbar_preview = !is_sources && !is_devices && !is_alerts && !is_pc_layout_only && !unavailable;
            let (page_title, head_icon) = if is_sources {
                (SOURCES_TITLE.to_string(), Icon::AiService)
            } else if is_devices {
                (DEVICES_TITLE.to_string(), Icon::Devices)
            } else if is_alerts {
                (ALERTS_TITLE.to_string(), Icon::General)
            } else if is_pc_layout_only {
                ("电脑电源".into(), Icon::PowerPc)
            } else if let Some(it) = sel_item {
                (page_item_title(&it.key, &it.title), item_icon(&it.key, &it.title))
            } else if let Some(key) = selected.as_deref() {
                let fallback = if key.starts_with("power:") { "外设电量" }
                    else if key.starts_with("ai:") { "AI 指标" } else { "指标设置" };
                (self.selected_title.clone().unwrap_or_else(|| fallback.into()), item_icon(key, fallback))
            } else {
                ("通用设置".to_string(), Icon::General)
            };

            let head_badge = D2D_RECT_F { left: mx, top: 18.0, right: mx + 30.0, bottom: 48.0 };
            let (selected_bg, selected_fg) = selected_colors(&pal);
            fill_round(g, head_badge, 6.0, hex_color(selected_bg));
            draw_vector_icon(g, head_icon, 16.5, head_badge, hex_color(selected_fg));

            let detail = if is_sources {
                Some(("用量总览", "ai:@overview"))
            } else if is_devices {
                Some(("电量总览", "power:@all"))
            } else if is_pc_layout_only {
                Some(("查看详情", "power:pc"))
            } else {
                sel_item.map(|it| ("查看详情", it.key.as_str()))
            };
            let title_right = if let Some((label, key)) = detail {
                let label = if popup_cards::configurable(key) { "预览详情" } else { label };
                let det_w = (text_width(g, family, label, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 38.0).clamp(92.0, 140.0);
                let det_btn = D2D_RECT_F { left: mx + mw - det_w, top: 18.0, right: mx + mw, bottom: 48.0 };
                draw_detail_button(g, family, &pal, det_btn, label);
                hits.push(HitRegion { rect: det_btn, action: SettingsAction::ViewDetail(key.into()) });
                if key.starts_with("ai:") {
                    let alerts = D2D_RECT_F { left: det_btn.left - 90.0, right: det_btn.left - 8.0, ..det_btn };
                    draw_button(g, family, &pal, alerts, "AI 告警", pal.card, pal.accent);
                    hits.push(HitRegion { rect: alerts, action: SettingsAction::OpenAiAlerts });
                    alerts.left - 12.0
                } else {
                    det_btn.left - 12.0
                }
            } else if selected.is_none() {
                let rect = D2D_RECT_F { left: mx + mw - 118.0, top: 18.0, right: mx + mw, bottom: 48.0 };
                draw_button(g, family, &pal, rect, ALERTS_TITLE, pal.card, pal.accent);
                hits.push(HitRegion { rect, action: SettingsAction::SelectPage(Some(ALERTS_KEY.into())) });
                rect.left - 12.0
            } else if unavailable {
                mx + mw
            } else {
                draw_text_line(
                    g,
                    family,
                    "Native Rust · Direct2D",
                    11.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                    D2D_RECT_F { left: mx + mw - 160.0, top: 18.0, right: mx + mw, bottom: 48.0 },
                    hex_color(pal.dim),
                );
                mx + mw - 166.0
            };

            draw_text_line(
                g,
                family,
                &page_title,
                18.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F { left: mx + 40.0, top: 18.0, right: title_right.max(mx + 60.0), bottom: 48.0 },
                hex_color(pal.ink),
            );

            let mut body_top = 60.0;
            if has_taskbar_preview && mw > 32.0 {
                let title = if self.preview_height.is_some() { "任务栏预览" } else { "任务栏模拟预览" };
                let (next_y, p_rect, p_max, p_eff) = draw_taskbar_preview(
                    g, family, &pal, prefs, all_items, selected.as_deref(), title,
                    mx, mw, body_top, preview_height, light, preview_scroll_x, &mut hits,
                );
                body_top = next_y;
                preview_rect = Some(p_rect);
                preview_max = p_max;
                preview_eff = p_eff;
            }
            // Sticky batch-undo banner so Undo stays immediately reachable even after switching tabs
            if has_undo && has_taskbar_preview && mw > 120.0 {
                let banner = D2D_RECT_F { left: mx, top: body_top - 10.0, right: mx + mw, bottom: body_top + 28.0 };
                let (selected_bg, selected_fg) = selected_colors(&pal);
                fill_round(g, banner, 7.0, hex_color(selected_bg));
                stroke_round(g, banner, 7.0, hex_color(pal.accent));
                let undo_w = (text_width(g, family, "撤销批量操作", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 22.0).max(102.0);
                let undo_btn = D2D_RECT_F { left: banner.right - 8.0 - undo_w, top: banner.top + 5.0, right: banner.right - 8.0, bottom: banner.bottom - 5.0 };
                let msg = style_feedback.unwrap_or("已执行批量样式操作，可随时撤销");
                draw_text_line(
                    g, family, msg, 12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
                    D2D_RECT_F { left: banner.left + 12.0, top: banner.top, right: undo_btn.left - 8.0, bottom: banner.bottom },
                    hex_color(selected_fg),
                );
                draw_button(g, family, &pal, undo_btn, "撤销批量操作", pal.card, pal.accent);
                hits.push(HitRegion { rect: undo_btn, action: SettingsAction::UndoStyles });
                body_top = banner.bottom + 14.0;
            }

            // Scrollable right body (clip slightly wider horizontally so 1px card/button borders at mx..mx+mw are never half-clipped)
            let view_rect = D2D_RECT_F { left: mx, top: body_top, right: (mx + mw).min(w), bottom: (h - 14.0).max(body_top) };
            body_view_rect = view_rect;
            let paint_clip = D2D_RECT_F {
                left: (mx - 4.0).max(RAIL_W + 1.0),
                top: body_top,
                right: (mx + mw + 4.0).min(w - 10.0),
                bottom: (h - 12.0).max(body_top),
            };
            unsafe {
                g.dc_target.PushAxisAlignedClip(
                    &paint_clip,
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
            }

            let fixed_hits = hits.len();
            let mut cy = body_top + 2.0 - scroll_y;

            if let Some((_, key)) = detail {
                if key == "system:NET" {
                    cy = draw_ping_settings(g, family, &pal, mx, mw, cy, self.ping_draft.as_deref().unwrap_or(&prefs.ping_target),
                        self.ping_feedback.as_deref(), &mut hits, &mut desired_edit);
                }
                cy = popup_cards::draw(g, family, &pal, prefs, key, mx, mw, cy,
                    &mut hits, &mut card_rows, &mut tooltips);
                popup_cards::draw_drop_indicator(g, &pal, &card_rows, self.card_drag.as_ref(), view_rect);
            }

            if is_alerts {
                cy = alert_settings::draw(g, family, &pal, prefs, self.alert_ai, self.alert_edit.as_ref(),
                    mx, mw, cy, feedback, &mut hits, &mut desired_edit);
            } else if is_sources {
                cy = draw_ai_sources_page(
                    g, family, &pal, prefs, ai, mx, mw, cy, &mut hits, &mut tooltips,
                );
            } else if is_devices {
                cy = draw_devices_page(g, family, &pal, prefs, power, mx, mw, cy, feedback, &mut hits, &mut tooltips);
            } else if let Some(item) = sel_item {
                cy = draw_item_settings_page(
                    g,
                    family,
                    &pal,
                    light,
                    prefs,
                    item,
                    weather,
                    mx,
                    mw,
                    cy,
                    view_rect,
                    has_undo,
                    style_feedback,
                    &city_query,
                    alias_draft,
                    feedback,
                    &mut hits,
                    &mut sliders,
                    &mut tooltips,
                    &mut desired_edit,
                );
            } else if unavailable {
                let key = selected.as_deref().unwrap_or_default();
                let (message, hint) = if key.starts_with("power:") {
                    ("设备已离线", "设备重新连接并返回电量数据后，可以继续编辑。未提交的简称会保留。")
                } else if key.starts_with("ai:") {
                    ("AI 指标暂不可用", "服务或指标可能已停用，或暂时没有数据。指标恢复时，此页会自动恢复。")
                } else {
                    ("指标暂不可用", "指标重新出现时，此页会自动恢复。")
                };
                let status = D2D_RECT_F { left: mx, top: cy, right: mx + mw, bottom: cy + 104.0 };
                draw_card(g, &pal, status);
                draw_text_line(g, family, message, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING,
                    D2D_RECT_F { left: mx + 14.0, right: mx + mw - 14.0, top: cy + 8.0, bottom: cy + 36.0 }, hex_color(pal.warning));
                draw_wrapped_text(g, family, hint, 12.0,
                    D2D_RECT_F { left: mx + 14.0, right: mx + mw - 14.0, top: cy + 38.0, bottom: status.bottom - 8.0 }, pal.muted);
                cy = status.bottom;
            } else if selected.is_none() {
                let (next_y, f_rect, f_max, f_count) = draw_general_settings_page(
                    g,
                    family,
                    &pal,
                    light,
                    prefs,
                    fonts,
                    font_dropdown_open,
                    &font_query,
                    font_scroll_y,
                    (self.input.focus == Some(input::Target::FontList)).then_some(self.font_cursor).flatten(),
                    pending_exit_confirm,
                    mx,
                    mw,
                    cy,
                    view_rect,
                    &mut hits,
                    &mut sliders,
                    &mut tooltips,
                    &mut desired_edit,
                );
                cy = next_y;
                font_list_layout = f_rect;
                font_max = f_max;
                font_choice_count = f_count;
                if let Some(list) = f_rect.filter(|_| f_count != 0) {
                    all_body_focus.push((D2D_RECT_F { bottom: list.top + FONT_ROW_H, ..list }, input::Target::FontList));
                }
            }

            if let Some((_, rect, _)) = &desired_edit {
                all_body_focus.push((*rect, input::Target::Edit));
            }
            let edit_visible = desired_edit.as_ref().is_some_and(|(_, rect, _)| rect_fits(*rect, view_rect));
            if !edit_visible {
                desired_edit = None;
            } else if let Some((_, rect, _)) = desired_edit {
                let focused = !self.edit_hwnd.0.is_null()
                    && unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() == self.edit_hwnd };
                fill_round(g, rect, 6.0, hex_color(pal.input));
                stroke_round_w(
                    g,
                    rect,
                    6.0,
                    hex_color(if focused { pal.accent } else { pal.input_border }),
                    if focused { 1.5 } else { 1.0 },
                );
            }
            // Capture unclipped body targets before clipping so keyboard Tab can auto-scroll to offscreen controls.
            for hit in &hits[fixed_hits..] {
                if font_list_layout.is_some_and(|list| rect_fits(hit.rect, list))
                    && matches!(hit.action, SettingsAction::ChooseFont(_))
                {
                    continue; // The dropdown's candidates share one Tab stop.
                }
                let rect = if input::needs_edit(&hit.action) {
                    all_body_focus.iter().find(|(_, target)| *target == input::Target::Edit)
                        .map_or(hit.rect, |(edit, _)| D2D_RECT_F {
                            top: hit.rect.top.min(edit.top),
                            bottom: hit.rect.bottom.max(edit.bottom),
                            ..hit.rect
                        })
                } else { hit.rect };
                all_body_focus.push((rect, input::Target::Button(hit.action.clone())));
            }
            for sl in &sliders {
                all_body_focus.push((expand_y(sl.track_rect, 8.0), input::Target::Slider(sl.id.clone())));
            }
            for hit in &mut hits[fixed_hits..] {
                if input::needs_edit(&hit.action) && !edit_visible {
                    hit.rect = D2D_RECT_F::default();
                } else {
                    hit.rect = clip_rect(hit.rect, view_rect).unwrap_or_default();
                }
            }
            for (r, _) in &mut tooltips {
                *r = clip_rect(*r, view_rect).unwrap_or_default();
            }
            tooltips.retain(|(r, _)| r.top < r.bottom && r.left < r.right);
            hits.retain(|hit| hit.rect.top < hit.rect.bottom && hit.rect.left < hit.rect.right);
            sliders.retain(|s| rect_fits(expand_y(s.track_rect, 8.0), view_rect));
            let total_h = (cy + scroll_y) - body_top + 44.0;
            content_max_scroll = (total_h - (view_rect.bottom - view_rect.top)).max(0.0);

            unsafe {
                g.dc_target.PopAxisAlignedClip();
            }
            if scroll_y > 1.0 && mw > 0.0 {
                fill_rect(
                    g,
                    D2D_RECT_F { left: mx, top: view_rect.top, right: mx + mw, bottom: view_rect.top + 1.0 },
                    hex_color(pal.line),
                );
            }

            // Subtle scroll indicator on right edge
            if content_max_scroll > 1.0 && view_rect.bottom > view_rect.top {
                let vh = view_rect.bottom - view_rect.top;
                let thumb_h = (vh * vh / total_h).clamp(vh.min(28.0), vh);
                let thumb_y = view_rect.top + (scroll_y.min(content_max_scroll) / content_max_scroll) * (vh - thumb_h);
                fill_round(
                    g,
                    D2D_RECT_F {
                        left: w - 9.0,
                        top: thumb_y,
                        right: w - 4.0,
                        bottom: thumb_y + thumb_h,
                    },
                    2.5,
                    hex_with_alpha(pal.muted, 0.45),
                );
            }
            self.input.draw(g, &pal, &hits, &sliders, desired_edit.as_ref().map(|(_, r, _)| *r));
            // Floating hover tooltip bar for icon buttons and long truncated hints
            if let Some((hx, hy)) = hover_pt {
                if let Some((tr, tip)) = tooltips.iter().rev().find(|(r, _)| inside(*r, hx, hy)) {
                    let tw = (text_width(g, family, tip, 11.5, DWRITE_FONT_WEIGHT_NORMAL) + 18.0).min((w - 28.0).max(80.0));
                    let th = 26.0;
                    let tx = ((tr.left + tr.right - tw) * 0.5).clamp(RAIL_W + 12.0, (w - tw - 12.0).max(RAIL_W + 12.0));
                    let above = tr.top - th - 6.0;
                    let ty = if above >= 12.0 { above } else { (tr.bottom + 6.0).min(h - th - 8.0) };
                    let pill = D2D_RECT_F { left: tx, top: ty, right: tx + tw, bottom: ty + th };
                    fill_round(g, pill, 6.0, hex_color(pal.card));
                    stroke_round(g, pill, 6.0, hex_color(pal.shell_border));
                    draw_text_line(
                        g, family, tip, 11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER,
                        D2D_RECT_F { left: pill.left + 8.0, right: pill.right - 8.0, ..pill },
                        hex_color(pal.ink),
                    );
                }
            }
        });

        self.hits = hits;
        self.sliders = sliders;
        self.rail_rows = rail_rows;
        self.card_rows = card_rows;
        self.tooltips = tooltips;
        self.all_body_focus = all_body_focus;
        self.rail_list_clip = rail_list_clip;
        self.all_rail_focus = all_rail_focus;
        self.painted_rail_scroll = painted_rail_scroll;
        self.body_view_rect = body_view_rect;
        self.painted_body_scroll = scroll_y;
        self.font_list_layout = font_list_layout;
        self.font_list_rect = font_list_layout.and_then(|list| clip_rect(list, body_view_rect));
        self.font_choice_count = font_choice_count;
        if self.font_cursor.is_some_and(|index| index >= font_choice_count) {
            self.font_cursor = None;
        }
        self.font_max_scroll = font_max;
        self.font_scroll_y = self.font_scroll_y.min(font_max);
        self.preview_rect = preview_rect;
        self.preview_max_scroll = preview_max;
        self.preview_scroll_x = preview_eff.min(preview_max);
        let reveal_feedback = self.style_feedback.is_some() && content_max_scroll > self.max_scroll;
        self.max_scroll = content_max_scroll;
        self.rail_max_scroll = rail_max;
        self.rail_scroll_y = self.rail_scroll_y.min(rail_max);
        if reveal_feedback || self.scroll_y > content_max_scroll {
            self.scroll_y = content_max_scroll;
            self.invalidate();
        }

        if std::mem::take(&mut self.reveal_focus_pending) {
            if let Some((rect, _)) = self.all_body_focus.iter().find(|(_, target)| self.input.focus.as_ref() == Some(target)) {
                self.reveal_body_rect(*rect);
                self.invalidate();
            }
        }
        if std::mem::take(&mut self.reveal_edit_pending) {
            if let Some((rect, _)) = self.all_body_focus.iter().find(|(_, t)| *t == input::Target::Edit) {
                let before = self.scroll_y;
                let extra = if self.alert_edit.is_some() {
                    alert_settings::edit_feedback_height(self.body_view_rect.right - self.body_view_rect.left)
                } else if self.font_dropdown_open { FONT_ROW_H + 6.0 } else { 0.0 };
                self.reveal_body_rect(D2D_RECT_F { bottom: rect.bottom + extra, ..*rect });
                self.focus_edit_pending = true;
                if self.scroll_y != before { self.invalidate(); }
            }
        }

        // Position or hide the native Win32 EDIT control outside D2D BeginDraw/EndDraw
        if let Some((purpose, rect, init_text)) = desired_edit.filter(|_| self.scroll_y == scroll_y) {
            let font_dip = gfx.ui_size(13.0, rect.bottom - rect.top);
            self.ensure_edit(purpose, rect, &init_text, font_dip);
            self.sync_edit_font(prefs.typeface.as_deref(), font_dip);
            if !self.edit_hwnd.0.is_null() {
                unsafe { let _ = InvalidateRect(self.edit_hwnd, None, true); }
            }
        } else {
            self.hide_edit();
        }
    }
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
                if let Some((_, _, font)) = self.edit_font.take() {
                    let _ = DeleteObject(HGDIOBJ(font.0));
                }
            }
            self.hwnd = HWND::default();
        }
    }
}

fn add_rail_control(
    rect: D2D_RECT_F,
    action: SettingsAction,
    scrolls: bool,
    clip: D2D_RECT_F,
    focus: &mut Vec<(D2D_RECT_F, input::Target, Option<D2D_RECT_F>)>,
    hits: &mut Vec<HitRegion>,
) {
    focus.push((rect, input::Target::Button(action.clone()), scrolls.then_some(clip)));
    if let Some(rect) = clip_rect(rect, clip) {
        hits.push(HitRegion { rect, action });
    }
}

#[allow(clippy::too_many_arguments)]
fn preview_offset(selected_cell: Option<(f32, f32)>, available: f32) -> f32 {
    selected_cell.map_or(0.0, |(start, width)| {
        (start + width - available).clamp(0.0, start)
    })
}

#[allow(clippy::too_many_arguments)]
fn draw_taskbar_preview(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    prefs: &Prefs,
    items: &[StripItem],
    selected: Option<&str>,
    title: &str,
    x: f32,
    w: f32,
    y: f32,
    bar_h: f32,
    light: bool,
    preview_scroll_x: f32,
    hits: &mut Vec<HitRegion>,
) -> (f32, D2D_RECT_F, f32, f32) {
    let pad_y = 3.0;
    let dock = D2D_RECT_F { left: x + 12.0, top: y + 36.0, right: x + w - 12.0, bottom: y + 36.0 + bar_h + pad_y * 2.0 };
    draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: dock.bottom + 12.0 });
    let title_rect = D2D_RECT_F { top: y + 8.0, bottom: dock.top - 4.0, ..dock };
    let bar_pal = crate::theme::palette(if light { 1 } else { 2 });
    fill_round(g, dock, 6.0, hex_color(bar_pal.preview_bg));
    stroke_round(g, dock, 6.0, hex_color(bar_pal.card_border));
    let clip = D2D_RECT_F { left: dock.left + 4.0, right: dock.right - 4.0, ..dock };
    let mut pos = 0.0;
    let mut selected_cell = None;
    let mut cells = Vec::new();
    for item in items {
        let chosen = selected == Some(item.key.as_str());
        if !chosen && !prefs.shown(&item.key) {
            continue;
        }
        let width = item.measured_cell_width(g, prefs, bar_h);
        if chosen {
            selected_cell = Some((pos, width));
        }
        cells.push((item, pos, width, chosen));
        pos += width + prefs.gap_after(&item.key) as f32;
    }
    let total_w = cells.last().map_or(0.0, |(_, p, width, _)| p + width);
    let avail = (clip.right - clip.left).max(1.0);
    let max_scroll = (total_w - avail).max(0.0);
    let eff_offset = if preview_scroll_x < 0.0 {
        preview_offset(selected_cell, avail).min(max_scroll)
    } else {
        preview_scroll_x.clamp(0.0, max_scroll)
    };

    let mut header_right = dock.right;
    if max_scroll > 0.5 {
        let btn_w = 24.0;
        let next_btn = D2D_RECT_F { left: dock.right - btn_w, top: y + 7.0, right: dock.right, bottom: dock.top - 5.0 };
        let prev_btn = D2D_RECT_F { left: next_btn.left - 4.0 - btn_w, top: next_btn.top, right: next_btn.left - 4.0, bottom: next_btn.bottom };
        if eff_offset > 0.5 {
            draw_button(g, family, pal, prev_btn, "‹", pal.tile, pal.ink);
            hits.push(HitRegion { rect: prev_btn, action: SettingsAction::ScrollPreview(-1) });
        } else {
            draw_disabled_button(g, family, pal, prev_btn, "‹");
        }
        if eff_offset + 0.5 < max_scroll {
            draw_button(g, family, pal, next_btn, "›", pal.tile, pal.ink);
            hits.push(HitRegion { rect: next_btn, action: SettingsAction::ScrollPreview(1) });
        } else {
            draw_disabled_button(g, family, pal, next_btn, "›");
        }
        header_right = prev_btn.left - 8.0;
    }

    draw_text_line(g, family, title, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING, D2D_RECT_F { right: header_right.max(title_rect.left + 80.0), ..title_rect }, hex_color(pal.ink));
    if selected.is_some_and(|key| !prefs.shown(key)) {
        draw_text_line(g, family, "此项已隐藏", 11.5, DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_TRAILING, D2D_RECT_F { left: (header_right - 96.0).max(x + w * 0.45), right: header_right, ..title_rect }, hex_color(pal.warning));
    }

    let start = clip.left - eff_offset;
    unsafe {
        g.dc_target.PushAxisAlignedClip(&clip, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    let cell_top = dock.top + pad_y;
    for (item, pos, width, chosen) in cells {
        let px = start + pos;
        let cell = D2D_RECT_F { left: px, top: cell_top, right: px + width, bottom: cell_top + bar_h };
        if let Some(rect) = clip_rect(cell, clip) {
            draw_strip_item(g, item, prefs, px, cell_top, width, bar_h, light, false, false, 0.0);
            if chosen {
                fill_round(
                    g,
                    D2D_RECT_F {
                        left: cell.left + 2.0,
                        top: dock.bottom - 2.5,
                        right: (cell.right - 2.0).max(cell.left + 4.0),
                        bottom: dock.bottom - 0.5,
                    },
                    1.0,
                    hex_color(bar_pal.accent),
                );
            }
            hits.push(HitRegion { rect, action: SettingsAction::SelectPage(Some(item.key.clone())) });
        }
    }
    unsafe { g.dc_target.PopAxisAlignedClip(); }
    (dock.bottom + 24.0, dock, max_scroll, eff_offset)
}

fn matching_fonts<'a>(fonts: &'a [FontChoice], query: &str) -> Vec<&'a FontChoice> {
    let query = query.trim().to_lowercase();
    fonts.iter().filter(|f| {
        query.is_empty() || f.display.to_lowercase().contains(&query) || f.key.to_lowercase().contains(&query)
    }).collect()
}

#[allow(clippy::too_many_arguments)]
fn draw_general_settings_page(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    light: bool,
    prefs: &Prefs,
    fonts: &[FontChoice],
    dropdown_open: bool,
    font_query: &str,
    font_scroll_y: f32,
    font_cursor: Option<usize>,
    pending_exit_confirm: bool,
    x: f32,
    w: f32,
    mut y: f32,
    viewport: D2D_RECT_F,
    hits: &mut Vec<HitRegion>,
    sliders: &mut Vec<SliderHit>,
    tooltips: &mut Vec<(D2D_RECT_F, String)>,
    desired_edit: &mut Option<(EditPurpose, D2D_RECT_F, String)>,
) -> (f32, Option<D2D_RECT_F>, f32, usize) {
    y = section_label(g, family, pal, "外观与启动", x, y);
    let card1_h = 296.0;
    draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + card1_h });
    draw_choice_setting(
        g, family, pal, "界面主题", &["跟随系统", "浅色", "深色"], prefs.theme_mode as usize,
        x + 14.0, y + 10.0, w - 28.0, hits, |i| SettingsAction::SetTheme(i as i32),
    );
    draw_row_divider(g, pal, x + 14.0, y + 52.0, w - 28.0);
    draw_choice_setting(
        g, family, pal, "数据配色", &["经典", "海洋蓝", "莫兰迪", "极简"], prefs.color_scheme as usize,
        x + 14.0, y + 58.0, w - 28.0, hits, |i| SettingsAction::SetColorScheme(i as i32),
    );
    draw_row_divider(g, pal, x + 14.0, y + 100.0, w - 28.0);
    draw_choice_setting(
        g,
        family,
        pal,
        "任务栏图形底色",
        &["经典黑底", "柔和浅底"],
        usize::from(!prefs.dark_gauge_track),
        x + 14.0,
        y + 106.0,
        w - 28.0,
        hits,
        |i| SettingsAction::SetDarkGaugeTrack(i == 0),
    );
    draw_row_divider(g, pal, x + 14.0, y + 148.0, w - 28.0);
    draw_choice_setting(
        g,
        family,
        pal,
        "显示位置",
        &["主任务栏", "副屏任务栏"],
        prefs.taskbar_target.clamp(0, 1) as usize,
        x + 14.0,
        y + 154.0,
        w - 28.0,
        hits,
        |i| SettingsAction::SetTaskbarTarget(i as i32),
    );
    draw_row_divider(g, pal, x + 14.0, y + 196.0, w - 28.0);
    draw_toggle_setting(
        g, family, pal, "登录 Windows 时自动启动", starts_on_login(),
        x + 14.0, y + 202.0, w - 28.0, hits, SettingsAction::ToggleLogin,
    );
    draw_row_divider(g, pal, x + 14.0, y + 244.0, w - 28.0);
    let iv_idx = match prefs.interval { 1 => 0, 5 => 2, _ => 1 };
    draw_choice_setting(
        g, family, pal, "系统采样间隔", &["1 秒", "2 秒", "5 秒"], iv_idx,
        x + 14.0, y + 250.0, w - 28.0, hits, |i| SettingsAction::SetInterval([1, 2, 5][i]),
    );
    y += card1_h + 16.0;

    // Font section with bounded scrollable list
    y = section_label(g, family, pal, "字体", x, y);
    let filtered = if dropdown_open { matching_fonts(fonts, font_query) } else { Vec::new() };
    let show_default_row = dropdown_open && font_query.trim().is_empty();
    let total_rows = usize::from(show_default_row) + filtered.len();
    let list_content_h = total_rows.max(1) as f32 * FONT_ROW_H;
    let max_list_rows = ((viewport.bottom - viewport.top - 58.0) / FONT_ROW_H).floor().max(1.0);
    let list_h = if dropdown_open {
        list_content_h.min(FONT_LIST_MAX_H).min(max_list_rows * FONT_ROW_H)
    } else { 0.0 };
    let font_max_scroll = if dropdown_open { (list_content_h - list_h).max(0.0) } else { 0.0 };
    let drop_h = if dropdown_open { 54.0 + list_h } else { 0.0 };
    let mut font_list_rect = None;
    let card2_h = 236.0 + drop_h;
    draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + card2_h });
    draw_text_line(
        g, family, "全局字体", 13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F { left: x + 14.0, top: y + 10.0, right: x + 120.0, bottom: y + 42.0 },
        hex_color(pal.ink),
    );
    let chosen_label = prefs
        .typeface
        .as_deref()
        .and_then(|k| fonts.iter().find(|f| f.key == k).map(|f| f.display.as_str()))
        .unwrap_or("系统默认");
    let picker_rect = D2D_RECT_F { left: (x + w - 270.0).max(x + 128.0), top: y + 10.0, right: x + w - 50.0, bottom: y + 42.0 };
    draw_button_face(g, picker_rect, pal.input,
        if dropdown_open { pal.accent } else { pal.input_border });
    draw_text_line(
        g, family, chosen_label, 13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F { left: picker_rect.left + 10.0, right: picker_rect.right - 26.0, ..picker_rect },
        hex_color(pal.ink),
    );
    draw_vector_icon(
        g, Icon::ChevronDown, 12.0,
        D2D_RECT_F { left: picker_rect.right - 24.0, right: picker_rect.right - 4.0, ..picker_rect },
        hex_color(pal.muted),
    );
    hits.push(HitRegion { rect: picker_rect, action: SettingsAction::ToggleFontDropdown });

    let reset_font = D2D_RECT_F { left: x + w - 42.0, top: y + 11.0, right: x + w - 14.0, bottom: y + 41.0 };
    let font_modified = prefs.typeface.is_some();
    draw_reset_button(g, pal, reset_font, font_modified, tooltips);
    if font_modified {
        hits.push(HitRegion { rect: reset_font, action: SettingsAction::ChooseFont(None) });
    }

    if dropdown_open {
        let box_rect = D2D_RECT_F { left: x + 14.0, top: y + 48.0, right: x + w - 14.0, bottom: y + 48.0 + drop_h - 4.0 };
        fill_round(g, box_rect, 7.0, hex_color(pal.input));
        stroke_round(g, box_rect, 7.0, hex_color(pal.input_border));
        *desired_edit = Some((
            EditPurpose::FontSearch,
            D2D_RECT_F { left: box_rect.left + 8.0, top: box_rect.top + 8.0, right: box_rect.right - 84.0, bottom: box_rect.top + 36.0 },
            font_query.to_string(),
        ));
        let count_lbl = format!("共 {} 款", total_rows);
        draw_text_line(
            g, family, &count_lbl, 11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING,
            D2D_RECT_F { left: box_rect.right - 78.0, top: box_rect.top + 8.0, right: box_rect.right - 10.0, bottom: box_rect.top + 36.0 },
            hex_color(pal.muted),
        );
        let list_rect = D2D_RECT_F {
            left: box_rect.left + 4.0,
            top: box_rect.top + 42.0,
            right: box_rect.right - 4.0,
            bottom: box_rect.top + 42.0 + list_h,
        };
        font_list_rect = Some(list_rect);
        let clamped_scroll = font_scroll_y.clamp(0.0, font_max_scroll);
        let row_right_pad = if font_max_scroll > 0.5 { 14.0 } else { 4.0 };

        unsafe {
            g.dc_target.PushAxisAlignedClip(
                &list_rect,
                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }
        if total_rows == 0 {
            draw_text_line(
                g, family, "未找到匹配的字体", 12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F { left: list_rect.left + 8.0, top: list_rect.top, right: list_rect.right - 8.0, bottom: list_rect.top + 30.0 },
                hex_color(pal.muted),
            );
        } else {
            let (selected_bg, selected_fg) = selected_colors(pal);
            let mut draw_font_row = |idx: usize, key: Option<&str>, display: &str, preview_txt: &str, is_sel: bool| {
                let fy = list_rect.top + idx as f32 * FONT_ROW_H - clamped_scroll;
                let row = D2D_RECT_F { left: list_rect.left + 4.0, top: fy, right: list_rect.right - row_right_pad, bottom: fy + 30.0 };
                if row.bottom <= list_rect.top || row.top >= list_rect.bottom
                    || row.bottom <= viewport.top || row.top >= viewport.bottom
                {
                    return;
                }
                if is_sel {
                    fill_round(g, row, 6.0, hex_color(selected_bg));
                }
                draw_text_line(
                    g, key, display, 13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
                    D2D_RECT_F { left: row.left + 8.0, top: row.top, right: row.right - 120.0, bottom: row.bottom },
                    hex_color(if is_sel { selected_fg } else { pal.ink }),
                );
                draw_text_line(
                    g, key, preview_txt, 11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING,
                    D2D_RECT_F { left: row.right - 118.0, right: row.right - 8.0, ..row },
                    hex_color(if is_sel { selected_fg } else { pal.muted }),
                );
                if font_cursor == Some(idx) {
                    stroke_round_w(g, D2D_RECT_F { top: row.top + 1.0, bottom: row.bottom - 1.0, ..row },
                        6.0, hex_color(pal.accent), 2.0);
                }
                if let Some(clipped) = clip_rect(row, list_rect) {
                    hits.push(HitRegion {
                        rect: clipped,
                        action: SettingsAction::ChooseFont(key.map(str::to_string)),
                    });
                }
            };
            let mut row_idx = 0usize;
            if show_default_row {
                draw_font_row(row_idx, None, "系统默认（Segoe UI Variable）", "电量 CPU 78%", prefs.typeface.is_none());
                row_idx += 1;
            }
            for fc in &filtered {
                let is_sel = prefs.typeface.as_deref() == Some(fc.key.as_str());
                let sample = if fc.has_cjk { "电量 CPU 78%" } else { "ABC 78%" };
                draw_font_row(row_idx, Some(&fc.key), &fc.display, sample, is_sel);
                row_idx += 1;
            }
        }
        unsafe { g.dc_target.PopAxisAlignedClip(); }

        if font_max_scroll > 0.5 {
            let thumb_h = (list_h * list_h / list_content_h).clamp(24.0, list_h);
            let thumb_y = list_rect.top + (clamped_scroll / font_max_scroll) * (list_h - thumb_h);
            fill_round(
                g,
                D2D_RECT_F {
                    left: list_rect.right - 7.0,
                    top: thumb_y + 1.0,
                    right: list_rect.right - 2.0,
                    bottom: thumb_y + thumb_h - 1.0,
                },
                2.5,
                hex_with_alpha(pal.muted, 0.5),
            );
        }
    }

    let fy = y + 48.0 + drop_h;
    draw_row_divider(g, pal, x + 14.0, fy, w - 28.0);
    draw_choice_setting(
        g, family, pal, "任务栏字重", &["常规", "半粗", "粗体"], prefs.strip_weight as usize,
        x + 14.0, fy + 6.0, w - 28.0, hits, |i| SettingsAction::SetStripWeight(i as i32),
    );
    draw_row_divider(g, pal, x + 14.0, fy + 48.0, w - 28.0);
    draw_toggle_setting(
        g, family, pal, "统一任务栏字号（保留单项设置）", prefs.uniform_strip_font,
        x + 14.0, fy + 54.0, w - 28.0, hits, SettingsAction::ToggleUniformFont,
    );
    draw_row_divider(g, pal, x + 14.0, fy + 96.0, w - 28.0);
    draw_slider_row(
        g, family, pal, prefs, "任务栏字号", prefs.font_size, 8, 14, SliderId::DefaultFont,
        x + 14.0, fy + 102.0, w - 28.0, hits, sliders, tooltips,
    );
    draw_row_divider(g, pal, x + 14.0, fy + 140.0, w - 28.0);
    draw_slider_row(
        g, family, pal, prefs, "界面字号", prefs.ui_font_size, 10, 14, SliderId::UiFont,
        x + 14.0, fy + 146.0, w - 28.0, hits, sliders, tooltips,
    );
    y += card2_h + 16.0;

    // Default sizes
    y = section_label(g, family, pal, "任务栏默认尺寸", x, y);
    let card3_h = 52.0;
    draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + card3_h });
    draw_slider_row(
        g, family, pal, prefs, "指标间距", prefs.default_gap(), 0, 32, SliderId::DefaultGap,
        x + 14.0, y + 10.0, w - 28.0, hits, sliders, tooltips,
    );
    y += card3_h + 16.0;

    // Global gauge defaults + 3 live sample gauges
    let eff_gauges = prefs.effective_global_gauges();
    let sample_ring = MeterStyle { shape: MeterKind::Ring as i32, ..Default::default() };
    let sample_col = MeterStyle { shape: MeterKind::Column as i32, ..Default::default() };
    let sample_hor = MeterStyle { shape: MeterKind::Horizontal as i32, ..Default::default() };
    let rw = sample_ring.circle_size(&eff_gauges) as f32;
    let cw = sample_col.bar_width(&eff_gauges) as f32;
    let ch = sample_col.bar_height(&eff_gauges) as f32;
    let hw = sample_hor.bar_width(&eff_gauges) as f32;
    let hh = sample_hor.bar_height(&eff_gauges) as f32;
    let sample_w = rw + cw + hw + 40.0;
    let label_w = text_width(g, family, "图形默认尺寸", 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    let stacked = w < sample_w + label_w + 16.0;
    let sample_y = if stacked { y + 30.0 } else { y };
    draw_text_line(
        g, family, "图形默认尺寸", 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F { left: x, top: y, right: (x + w).min(x + 160.0), bottom: y + if stacked { 26.0 } else { 36.0 } },
        hex_color(pal.ink),
    );
    let sx = x + w - sample_w;
    let preview = D2D_RECT_F { left: sx, top: sample_y, right: x + w, bottom: sample_y + 36.0 };
    let bar_pal = crate::theme::palette(if light { 1 } else { 2 });
    fill_round(g, preview, 6.0, hex_color(bar_pal.preview_bg));
    stroke_round(g, preview, 6.0, hex_color(bar_pal.card_border));
    let mut left = sx + 12.0;
    for (style, color, width, height) in [(&sample_ring, BLUE, rw, rw), (&sample_col, MINT, cw, ch), (&sample_hor, PURPLE, hw, hh)] {
        let top = sample_y + (36.0 - height) * 0.5;
        draw_strip_sample(g, prefs, style, color, D2D_RECT_F { left, top, right: left + width, bottom: top + height }, light);
        left += width + 8.0;
    }
    y = sample_y + 44.0;

    let card4_h = 228.0;
    draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + card4_h });
    draw_slider_row(g, family, pal, prefs, "圆环直径", sample_ring.circle_size(&eff_gauges), 10, 28, SliderId::GlobalDiameter, x + 14.0, y + 10.0, w - 28.0, hits, sliders, tooltips);
    draw_row_divider(g, pal, x + 14.0, y + 48.0, w - 28.0);
    draw_slider_row(g, family, pal, prefs, "竖柱宽度", sample_col.bar_width(&eff_gauges), 6, 28, SliderId::GlobalColW, x + 14.0, y + 54.0, w - 28.0, hits, sliders, tooltips);
    draw_row_divider(g, pal, x + 14.0, y + 92.0, w - 28.0);
    draw_slider_row(g, family, pal, prefs, "竖柱高度", sample_col.bar_height(&eff_gauges), 10, 28, SliderId::GlobalColH, x + 14.0, y + 98.0, w - 28.0, hits, sliders, tooltips);
    draw_row_divider(g, pal, x + 14.0, y + 136.0, w - 28.0);
    draw_slider_row(g, family, pal, prefs, "横柱宽度", sample_hor.bar_width(&eff_gauges), 12, 96, SliderId::GlobalHorizW, x + 14.0, y + 142.0, w - 28.0, hits, sliders, tooltips);
    draw_row_divider(g, pal, x + 14.0, y + 180.0, w - 28.0);
    draw_slider_row(g, family, pal, prefs, "横柱高度", sample_hor.bar_height(&eff_gauges), 6, 26, SliderId::GlobalHorizH, x + 14.0, y + 186.0, w - 28.0, hits, sliders, tooltips);
    y += card4_h + 16.0;

    if pending_exit_confirm {
        let cancel_w = (text_width(g, family, "取消", 12.0, DWRITE_FONT_WEIGHT_NORMAL) + 26.0).max(66.0);
        let confirm_w = (text_width(g, family, "确认退出", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 26.0).max(88.0);
        let cancel_btn = D2D_RECT_F { left: x + w - cancel_w, top: y + 5.0, right: x + w, bottom: y + 35.0 };
        let confirm_btn = D2D_RECT_F { left: cancel_btn.left - 8.0 - confirm_w, top: y + 5.0, right: cancel_btn.left - 8.0, bottom: y + 35.0 };
        draw_wrapped_text(
            g, family, "确认退出 StatBar？退出后任务栏监控将停止。", 11.5,
            D2D_RECT_F { left: x, top: y, right: (confirm_btn.left - 10.0).max(x + 80.0), bottom: y + 40.0 },
            pal.danger,
        );
        draw_button(g, family, pal, confirm_btn, "确认退出", pal.card, pal.danger);
        draw_button(g, family, pal, cancel_btn, "取消", pal.tile, pal.ink);
        hits.push(HitRegion { rect: confirm_btn, action: SettingsAction::ExitApp });
        hits.push(HitRegion { rect: cancel_btn, action: SettingsAction::CancelExitApp });
    } else {
        let exit_w = (text_width(g, family, "退出程序", 12.0, DWRITE_FONT_WEIGHT_NORMAL) + 28.0).max(90.0);
        draw_wrapped_text(g, family, "关闭设置窗口后继续后台运行。所有指标隐藏时暂停常规采集，已启用告警所需的数据仍按需采集。", 11.5,
            D2D_RECT_F { left: x, top: y, right: x + w - exit_w - 8.0, bottom: y + 40.0 }, pal.muted);
        let exit_btn = D2D_RECT_F { left: x + w - exit_w, top: y + 5.0, right: x + w, bottom: y + 35.0 };
        draw_button(g, family, pal, exit_btn, "退出程序", pal.card, pal.danger);
        hits.push(HitRegion { rect: exit_btn, action: SettingsAction::RequestExitApp });
    }
    (y + 48.0, font_list_rect, font_max_scroll, total_rows)
}

#[allow(clippy::too_many_arguments)]
fn draw_ping_settings(
    g: &Graphics, family: Option<&str>, pal: &Palette, x: f32, w: f32, mut y: f32,
    draft: &str, feedback: Option<&str>, hits: &mut Vec<HitRegion>,
    desired_edit: &mut Option<(EditPurpose, D2D_RECT_F, String)>,
) -> f32 {
    y = section_label(g, family, pal, "网络延迟检测目标", x, y);
    let hint_bottom = if w < 400.0 { 112.0 } else { 94.0 };
    let card = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + hint_bottom + 48.0 };
    draw_card(g, pal, card);
    let left = x + 14.0;
    let right = card.right - 14.0;
    let save = D2D_RECT_F { left: right - 76.0, top: y + 10.0, right, bottom: y + 42.0 };
    let input = D2D_RECT_F { left, top: save.top, right: save.left - 8.0, bottom: save.bottom };
    *desired_edit = Some((EditPurpose::PingTarget, input, draft.into()));
    draw_button(g, family, pal, save, "保存目标", pal.tile, pal.accent);
    hits.push(HitRegion { rect: save, action: SettingsAction::SavePingTarget });
    draw_wrapped_text(g, family,
        "仅在网络详情打开或启用延迟告警时检测。留空仅检测默认网关；自定义域名使用系统 DNS 解析，并向所设目标发送 ICMP 请求。",
        11.5, D2D_RECT_F { left, top: y + 46.0, right, bottom: y + hint_bottom - 4.0 }, pal.muted);
    if let Some(message) = feedback {
        draw_wrapped_text(g, family, message, 11.5,
            D2D_RECT_F { left, top: y + hint_bottom, right, bottom: card.bottom - 4.0 },
            if message.starts_with("无效") { pal.danger } else { pal.accent });
    }
    card.bottom + 16.0
}

#[allow(clippy::too_many_arguments)]
fn draw_item_settings_page(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    light: bool,
    prefs: &Prefs,
    item: &StripItem,
    weather: &WeatherModule,
    x: f32,
    w: f32,
    mut y: f32,
    view_rect: D2D_RECT_F,
    has_undo: bool,
    style_feedback: Option<&str>,
    city_query: &str,
    alias_draft: &str,
    feedback: Option<&str>,
    hits: &mut Vec<HitRegion>,
    sliders: &mut Vec<SliderHit>,
    tooltips: &mut Vec<(D2D_RECT_F, String)>,
    desired_edit: &mut Option<(EditPurpose, D2D_RECT_F, String)>,
) -> f32 {
    // 1. Network item
    if item.key == "system:NET" {
        y = section_label(g, family, pal, "任务栏读数", x, y);
        let inner_w = w - 28.0;
        let show_arrows = !prefs.hide_network_arrows;
        let custom_colors = show_arrows && prefs.network_arrow_color_mode == 2;
        let show_up = custom_colors && prefs.network_mode != 1;
        let show_down = custom_colors && prefs.network_mode != 2;
        let up_wraps = show_up && swatch_row_wraps(g, family, "上传颜色", inner_w);
        let down_wraps = show_down && swatch_row_wraps(g, family, "下载颜色", inner_w);

        let mut row_heights = vec![36.0, 36.0, 36.0];
        if show_arrows {
            row_heights.push(36.0);
            row_heights.push(36.0);
            if show_up {
                row_heights.push(if up_wraps { 60.0 } else { 36.0 });
            }
            if show_down {
                row_heights.push(if down_wraps { 60.0 } else { 36.0 });
            }
        }
        let card_h = 20.0
            + row_heights.iter().sum::<f32>()
            + 12.0 * (row_heights.len() - 1) as f32;
        draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + card_h });

        let mut ry = y + 10.0;
        let cur = if prefs.network_mode == 0 { 0 } else { (3 - prefs.network_mode) as usize };
        draw_choice_setting(
            g, family, pal, "显示内容", &["上传与下载", "仅上传", "仅下载"], cur,
            x + 14.0, ry, inner_w, hits,
            |i| SettingsAction::SetNetworkMode(if i == 0 { 0 } else { (3 - i) as i32 }),
        );
        draw_row_divider(g, pal, x + 14.0, ry + 42.0, inner_w);
        ry += 48.0;
        draw_choice_setting(
            g, family, pal, "流量统计", &["优先物理网卡", "全部网卡"],
            usize::from(prefs.network_all_interfaces),
            x + 14.0, ry, inner_w, hits,
            |i| SettingsAction::SetNetworkAllInterfaces(i == 1),
        );
        draw_row_divider(g, pal, x + 14.0, ry + 42.0, inner_w);
        ry += 48.0;
        draw_toggle_setting(
            g, family, pal, "显示方向箭头", show_arrows,
            x + 14.0, ry, inner_w, hits, SettingsAction::ToggleNetworkArrows,
        );
        if show_arrows {
            draw_row_divider(g, pal, x + 14.0, ry + 42.0, inner_w);
            ry += 48.0;
            draw_choice_setting(
                g, family, pal, "箭头粗细", &["细", "适中", "粗"],
                prefs.network_arrow_weight.clamp(0, 2) as usize,
                x + 14.0, ry, inner_w, hits,
                |i| SettingsAction::SetNetworkArrowWeight(i as i32),
            );
            draw_row_divider(g, pal, x + 14.0, ry + 42.0, inner_w);
            ry += 48.0;
            draw_choice_setting(
                g, family, pal, "箭头颜色", &["自动", "素色", "自选"],
                prefs.network_arrow_color_mode.clamp(0, 2) as usize,
                x + 14.0, ry, inner_w, hits,
                |i| SettingsAction::SetNetworkArrowColorMode(i as i32),
            );
            if show_up {
                draw_row_divider(g, pal, x + 14.0, ry + 42.0, inner_w);
                ry += 48.0;
                let row_h = draw_color_swatch_row(
                    g, family, pal, "上传颜色", prefs.network_up_palette,
                    x + 14.0, ry, inner_w, up_wraps, hits,
                    |i| SettingsAction::SetNetworkUpColor(i as i32),
                );
                if show_down {
                    draw_row_divider(g, pal, x + 14.0, ry + row_h + 6.0, inner_w);
                    ry += row_h + 12.0;
                    draw_color_swatch_row(
                        g, family, pal, "下载颜色", prefs.network_down_palette,
                        x + 14.0, ry, inner_w, down_wraps, hits,
                        |i| SettingsAction::SetNetworkDownColor(i as i32),
                    );
                }
            } else if show_down {
                draw_row_divider(g, pal, x + 14.0, ry + 42.0, inner_w);
                ry += 48.0;
                draw_color_swatch_row(
                    g, family, pal, "下载颜色", prefs.network_down_palette,
                    x + 14.0, ry, inner_w, down_wraps, hits,
                    |i| SettingsAction::SetNetworkDownColor(i as i32),
                );
            }
        }
        y += card_h + 16.0;

        y = section_label(g, family, pal, "任务栏尺寸", x, y);
        let max_f = if prefs.network_mode == 0 { 14 } else { 20 };
        draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + 96.0 });
        draw_item_font(g, family, pal, prefs, &item.key, max_f, x, y + 10.0, w, hits, sliders, tooltips);
        draw_row_divider(g, pal, x + 14.0, y + 48.0, w - 28.0);
        draw_slider_row(g, family, pal, prefs, "右侧间距", prefs.gap_after(&item.key), 0, 32, SliderId::ItemGap(item.key.clone()), x + 14.0, y + 54.0, w - 28.0, hits, sliders, tooltips);
        y += 112.0;

        y = draw_history_card(g, family, pal, prefs, &item.key, x, w, y, hits);
        return draw_style_actions(g, family, pal, &item.key, x, w, y, has_undo, style_feedback, hits);
    }

    // 2. Weather item
    if item.key == "weather" {
        y = section_label(g, family, pal, "任务栏读数", x, y);
        draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + 104.0 });
        draw_choice_setting(
            g, family, pal, "天气图标", &["关闭", "静态", "动态"], prefs.weather_icon_mode as usize,
            x + 14.0, y + 10.0, w - 28.0, hits, |i| SettingsAction::SetWeatherIconMode(i as i32),
        );
        draw_row_divider(g, pal, x + 14.0, y + 52.0, w - 28.0);
        let text_idx = if prefs.temperature_only { 2 } else if prefs.weather_condition { 1 } else { 0 };
        draw_choice_setting(
            g, family, pal, "文字", &["城市与温度", "天气与温度", "仅温度"], text_idx,
            x + 14.0, y + 58.0, w - 28.0, hits, |i| SettingsAction::SetWeatherTextMode(i as i32),
        );
        y += 120.0;

        y = section_label(g, family, pal, "任务栏尺寸", x, y);
        let max_f = if prefs.temperature_only { 20 } else { 14 };
        let show_icon = prefs.weather_icon_mode != 0;
        let rows_cnt = if show_icon { 4 } else { 2 };
        let sh = 10.0 + rows_cnt as f32 * 44.0 - 2.0;
        draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + sh });
        draw_item_font(g, family, pal, prefs, &item.key, max_f, x, y + 10.0, w, hits, sliders, tooltips);
        let mut sy = y + 54.0;
        draw_row_divider(g, pal, x + 14.0, sy - 6.0, w - 28.0);
        if show_icon {
            draw_slider_row(g, family, pal, prefs, "图标大小", prefs.weather_size(), 10, 28, SliderId::WeatherIconSize, x + 14.0, sy, w - 28.0, hits, sliders, tooltips);
            sy += 44.0;
            draw_row_divider(g, pal, x + 14.0, sy - 6.0, w - 28.0);
            draw_slider_row(g, family, pal, prefs, "图文间距", prefs.weather_gap(), 0, 24, SliderId::WeatherIconGap, x + 14.0, sy, w - 28.0, hits, sliders, tooltips);
            sy += 44.0;
            draw_row_divider(g, pal, x + 14.0, sy - 6.0, w - 28.0);
        }
        draw_slider_row(g, family, pal, prefs, "右侧间距", prefs.gap_after(&item.key), 0, 32, SliderId::ItemGap(item.key.clone()), x + 14.0, sy, w - 28.0, hits, sliders, tooltips);
        y += sh + 16.0;

        y = section_label(g, family, pal, "天气位置", x, y);
        let res_count = weather.search_results.len();
        let extra_h = if res_count > 0 {
            res_count as f32 * 32.0 + 10.0
        } else if weather.search_status.is_some() {
            28.0
        } else {
            0.0
        };
        let loc_h = 54.0 + extra_h;
        draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + loc_h });
        let search_lbl = if weather.searching { "搜索中…" } else { "搜索" };
        let search_w = (text_width(g, family, search_lbl, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 26.0).max(68.0);
        let edit_rect = D2D_RECT_F { left: x + 14.0, top: y + 12.0, right: x + w - 24.0 - search_w, bottom: y + 42.0 };
        *desired_edit = Some((EditPurpose::CitySearch, edit_rect, city_query.to_string()));
        let search_btn = D2D_RECT_F { left: x + w - 14.0 - search_w, top: y + 12.0, right: x + w - 14.0, bottom: y + 42.0 };
        if weather.searching || !rect_fits(edit_rect, view_rect) {
            draw_disabled_button(g, family, pal, search_btn, search_lbl);
        } else {
            draw_primary_button(g, family, pal, search_btn, search_lbl);
            hits.push(HitRegion { rect: search_btn, action: SettingsAction::SearchCity });
        }

        let mut ry = y + 50.0;
        if let Some(ref st) = weather.search_status {
            draw_text_line(
                g, family, st, 12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F { left: x + 16.0, top: ry, right: x + w - 16.0, bottom: ry + 22.0 },
                hex_color(pal.muted),
            );
        }
        for city in &weather.search_results {
            let crow = D2D_RECT_F { left: x + 14.0, top: ry, right: x + w - 14.0, bottom: ry + 28.0 };
            fill_round(g, crow, 5.0, hex_color(pal.tile));
            draw_text_line(
                g, family, &city.display_label(), 12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F { left: crow.left + 10.0, top: crow.top, right: crow.right - 10.0, bottom: crow.bottom },
                hex_color(pal.ink),
            );
            hits.push(HitRegion { rect: crow, action: SettingsAction::PickCity(city.clone()) });
            ry += 32.0;
        }
        return draw_style_actions(g, family, pal, &item.key, x, w, y + loc_h + 14.0, has_undo, style_feedback, hits);
    }

    if let Some(dev_id) = item.key.strip_prefix("power:") {
        y = section_label(g, family, pal, "任务栏简称", x, y);
        draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + 122.0 });
        let save_w = (text_width(g, family, "保存简称", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 26.0).max(78.0);
        let edit_rect = D2D_RECT_F { left: x + 14.0, top: y + 12.0, right: x + w - 24.0 - save_w, bottom: y + 42.0 };
        *desired_edit = Some((EditPurpose::PowerAlias, edit_rect, alias_draft.to_string()));
        let save_btn = D2D_RECT_F { left: x + w - 14.0 - save_w, top: y + 12.0, right: x + w - 14.0, bottom: y + 42.0 };
        if rect_fits(edit_rect, view_rect) {
            draw_primary_button(g, family, pal, save_btn, "保存简称");
        } else {
            draw_disabled_button(g, family, pal, save_btn, "保存简称");
        }
        hits.push(HitRegion { rect: save_btn, action: SettingsAction::SavePowerAlias(dev_id.into()) });
        draw_wrapped_text(
            g, family, feedback.unwrap_or("建议 3 个汉字或 6 个英文字母；留空保存可恢复默认名称。"), 11.5,
            D2D_RECT_F { left: x + 14.0, top: y + 48.0, right: x + w - 14.0, bottom: y + 74.0 },
            feedback.map_or(pal.muted, |msg| feedback_color(pal, msg)),
        );
        let manage_lbl = "管理电池与外设";
        let manage_w = (text_width(g, family, manage_lbl, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 28.0).max(124.0);
        let manage_btn = D2D_RECT_F { left: x + 14.0, top: y + 80.0, right: x + 14.0 + manage_w, bottom: y + 110.0 };
        draw_button(g, family, pal, manage_btn, manage_lbl, pal.card, pal.accent);
        hits.push(HitRegion { rect: manage_btn, action: SettingsAction::SelectPage(Some(DEVICES_KEY.into())) });
        y += 138.0;
    }

    // 3. Gauge items (CPU, MEM, GPU, DISK, Power, AI)
    let style = prefs.style_for(&item.key);
    let kind = style.kind();
    let is_token = Prefs::is_token_count(&item.key);
    let (label_str, accent_str) = match &item.content {
        CellContent::Gauge { label, accent, .. } => (label.as_str(), *accent),
        _ => ("", BLUE),
    };

    y = section_label(g, family, pal, "任务栏外观", x, y);
    let has_ring_weight = kind == MeterKind::Ring && !is_token;
    let ring_row = if has_ring_weight { 48.0 } else { 0.0 };
    let kinds = [
        ("文字", MeterKind::Text), ("竖柱", MeterKind::Column),
        ("横柱", MeterKind::Horizontal), ("圆环", MeterKind::Ring), ("扇形", MeterKind::Pie),
    ];
    let samples: Vec<_> = if is_token { Vec::new() } else {
        kinds.iter().map(|&(_, k)| {
            let sample = prefs.preview_style_for(&item.key, k);
            let width = gauge_cell_width(&sample, label_str, prefs);
            (sample, width)
        }).collect()
    };
    let inner_w = w - 28.0;
    let ideal_card_w = samples.iter().map(|(_, width)| width + 8.0).fold(84.0, f32::max).min(104.0);
    let columns = grid_columns(inner_w, ideal_card_w, 8.0, kinds.len());
    let shapes_h = if is_token { 38.0 } else { kinds.len().div_ceil(columns) as f32 * 72.0 + 4.0 };
    let wrap_swatches = swatch_row_wraps(g, family, "颜色", inner_w);
    let color_row = if wrap_swatches { 72.0 } else { 48.0 };
    let app_h = 12.0 + shapes_h + ring_row + color_row + 36.0 + 12.0;
    draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + app_h });
    let mut ay = y + 12.0;

    if is_token {
        draw_text_line(
            g, family, "Token 数量用文字显示。接入订阅额度后，每个周期都可配置独立图形。", 12.0,
            DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F { left: x + 14.0, top: ay, right: x + w - 14.0, bottom: ay + 24.0 },
            hex_color(pal.muted),
        );
        ay += 32.0;
        draw_row_divider(g, pal, x + 14.0, ay, inner_w);
        ay += 6.0;
    } else {
        let gap = 8.0;
        let card_w = (inner_w - gap * (columns - 1) as f32) / columns as f32;
        let bar_pal = crate::theme::palette(if light { 1 } else { 2 });
        for (i, (&(lbl, k), (sample, sample_w))) in kinds.iter().zip(&samples).enumerate() {
            let sx = x + 14.0 + (i % columns) as f32 * (card_w + gap);
            let sy = ay + (i / columns) as f32 * 72.0;
            let srect = D2D_RECT_F { left: sx, top: sy, right: sx + card_w, bottom: sy + 64.0 };
            let active = k == kind;
            let (selected_bg, selected_fg) = selected_colors(pal);
            let bg = if active { selected_bg } else { pal.tile };
            let edge = if active { pal.accent } else { pal.input_border };
            fill_round(g, srect, 6.0, hex_color(bg));
            stroke_round_w(g, srect, 6.0, hex_color(edge), if active { 1.5 } else { 1.0 });
            let sample_rect = D2D_RECT_F { left: sx + 4.0, top: sy + 4.0, right: sx + card_w - 4.0, bottom: sy + 38.0 };
            fill_round(g, sample_rect, 6.0, hex_color(bar_pal.preview_bg));
            unsafe {
                g.dc_target.PushAxisAlignedClip(&sample_rect, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            let width = sample_w.min((sample_rect.right - sample_rect.left - 4.0).max(1.0));
            draw_band_cell_with_style(
                g, sample, label_str, "68%", Some(68.0), accent_str, prefs,
                sx + (card_w - width) * 0.5, sample_rect.top, width, 34.0, light,
            );
            unsafe { g.dc_target.PopAxisAlignedClip(); }
            draw_text_line(
                g,
                family,
                lbl,
                12.0,
                if active { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F { top: srect.top + 39.0, bottom: srect.top + 63.0, ..srect },
                hex_color(if active { selected_fg } else { pal.ink }),
            );
            hits.push(HitRegion { rect: srect, action: SettingsAction::SetShape(item.key.clone(), k) });
        }
        ay += shapes_h - 6.0;
        draw_row_divider(g, pal, x + 14.0, ay, inner_w);
        ay += 6.0;
    }

    if has_ring_weight {
        draw_choice_setting(
            g, family, pal, "环宽", &["细", "适中", "粗"], style.weight as usize,
            x + 14.0, ay, inner_w, hits,
            |i| SettingsAction::SetRingWeight(item.key.clone(), i as i32),
        );
        draw_row_divider(g, pal, x + 14.0, ay + 42.0, inner_w);
        ay += ring_row;
    }

    draw_color_swatch_row(
        g, family, pal, "颜色", style.palette,
        x + 14.0, ay, inner_w, wrap_swatches, hits,
        |i| SettingsAction::SetColor(item.key.clone(), i as i32),
    );
    draw_row_divider(g, pal, x + 14.0, ay + color_row - 6.0, inner_w);
    ay += color_row;

    // Label mode
    let modes: &[&str] = if kind == MeterKind::Text {
        &["名称+值", "仅数值"]
    } else {
        &["名称+值", "仅数值", "无文字", "仅名称"]
    };
    draw_choice_setting(
        g, family, pal, "标注", modes, (style.text_mode as usize).min(modes.len() - 1),
        x + 14.0, ay, inner_w, hits,
        |i| SettingsAction::SetTextMode(item.key.clone(), i as i32),
    );
    y += app_h + 16.0;

    // Sizes card
    y = section_label(g, family, pal, "任务栏尺寸", x, y);
    let max_font = if style.text_mode == 2 {
        0
    } else if style.text_mode == 0 && kind != MeterKind::Horizontal {
        14
    } else {
        20
    };
    let mut rows_cnt = 1; // right gap
    if max_font > 0 { rows_cnt += 1; }
    match kind {
        MeterKind::Ring | MeterKind::Pie => rows_cnt += 1,
        MeterKind::Column | MeterKind::Horizontal => rows_cnt += 2,
        MeterKind::Text => {}
    }
    let sz_h = 10.0 + rows_cnt as f32 * 44.0 - 2.0;
    draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + sz_h });
    let mut sy = y + 10.0;
    let mut has_prev = false;
    if max_font > 0 {
        draw_item_font(g, family, pal, prefs, &item.key, max_font, x, sy, w, hits, sliders, tooltips);
        sy += 44.0;
        has_prev = true;
    }
    match kind {
        MeterKind::Ring | MeterKind::Pie => {
            if has_prev { draw_row_divider(g, pal, x + 14.0, sy - 6.0, w - 28.0); }
            let lbl = if kind == MeterKind::Ring { "圆环直径" } else { "扇形直径" };
            draw_slider_row(g, family, pal, prefs, lbl, style.circle_size(&prefs.gauges), 10, 28, SliderId::ItemDiameter(item.key.clone()), x + 14.0, sy, w - 28.0, hits, sliders, tooltips);
            sy += 44.0;
            has_prev = true;
        }
        MeterKind::Column => {
            if has_prev { draw_row_divider(g, pal, x + 14.0, sy - 6.0, w - 28.0); }
            draw_slider_row(g, family, pal, prefs, "柱宽", style.bar_width(&prefs.gauges), 6, 28, SliderId::ItemColW(item.key.clone()), x + 14.0, sy, w - 28.0, hits, sliders, tooltips);
            sy += 44.0;
            draw_row_divider(g, pal, x + 14.0, sy - 6.0, w - 28.0);
            draw_slider_row(g, family, pal, prefs, "柱高", style.bar_height(&prefs.gauges), 10, 28, SliderId::ItemColH(item.key.clone()), x + 14.0, sy, w - 28.0, hits, sliders, tooltips);
            sy += 44.0;
            has_prev = true;
        }
        MeterKind::Horizontal => {
            if has_prev { draw_row_divider(g, pal, x + 14.0, sy - 6.0, w - 28.0); }
            draw_slider_row(g, family, pal, prefs, "柱宽", style.bar_width(&prefs.gauges), 12, 96, SliderId::ItemHorizW(item.key.clone()), x + 14.0, sy, w - 28.0, hits, sliders, tooltips);
            sy += 44.0;
            draw_row_divider(g, pal, x + 14.0, sy - 6.0, w - 28.0);
            draw_slider_row(g, family, pal, prefs, "柱高", style.bar_height(&prefs.gauges), 6, 26, SliderId::ItemHorizH(item.key.clone()), x + 14.0, sy, w - 28.0, hits, sliders, tooltips);
            sy += 44.0;
            has_prev = true;
        }
        MeterKind::Text => {}
    }
    if has_prev { draw_row_divider(g, pal, x + 14.0, sy - 6.0, w - 28.0); }
    draw_slider_row(g, family, pal, prefs, "右侧间距", prefs.gap_after(&item.key), 0, 32, SliderId::ItemGap(item.key.clone()), x + 14.0, sy, w - 28.0, hits, sliders, tooltips);
    y += sz_h + 16.0;

    // Module-specific extras
    if item.key.starts_with("system:") {
        y = draw_history_card(g, family, pal, prefs, &item.key, x, w, y, hits);
    } else if item.key.starts_with("ai:") {
        y = section_label(g, family, pal, SOURCES_TITLE, x, y);
        draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + 54.0 });
        let manage_lbl = "管理 AI 服务";
        let manage_w = (text_width(g, family, manage_lbl, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 28.0).max(106.0);
        let manage_btn = D2D_RECT_F { left: x + w - 14.0 - manage_w, top: y + 12.0, right: x + w - 14.0, bottom: y + 42.0 };
        draw_text_line(
            g, family, &item.hint.replace('\n', " · "), 11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F { left: x + 14.0, top: y + 10.0, right: manage_btn.left - 10.0, bottom: y + 44.0 },
            hex_color(pal.muted),
        );
        draw_button(g, family, pal, manage_btn, manage_lbl, pal.card, pal.accent);
        hits.push(HitRegion { rect: manage_btn, action: SettingsAction::SelectPage(Some(SOURCES_KEY.into())) });
        y += 70.0;
    }

    draw_style_actions(g, family, pal, &item.key, x, w, y, has_undo, style_feedback, hits)
}

#[allow(clippy::too_many_arguments)]
fn draw_style_actions(
    g: &Graphics, family: Option<&str>, pal: &Palette, key: &str,
    x: f32, w: f32, mut y: f32, has_undo: bool, feedback: Option<&str>,
    hits: &mut Vec<HitRegion>,
) -> f32 {
    if !Prefs::is_readout(key) {
        for hint in [
            "批量操作包含隐藏仪表，不含网络、天气和 Token 读数。",
            "应用时保留右侧间距、其他形状尺寸和统一字号下的单项字号。",
            "恢复默认会清除仪表覆盖和公共尺寸，不改变采集与显隐。",
        ] {
            let lines = (text_width(g, family, hint, 11.5, DWRITE_FONT_WEIGHT_NORMAL) / (w - 12.0).max(1.0)).ceil().max(1.0);
            let height = 20.0 * lines;
            draw_wrapped_text(g, family, hint, 11.5,
                D2D_RECT_F { left: x + 2.0, top: y, right: x + w, bottom: y + height }, pal.muted);
            y += height;
        }
        y += 10.0;
    }
    let rev_w = (text_width(g, family, "还原此项样式", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 28.0).max(108.0);
    let rev_btn = D2D_RECT_F { left: x, top: y, right: x + rev_w, bottom: y + 30.0 };
    draw_button(g, family, pal, rev_btn, "还原此项样式", pal.card, pal.ink);
    hits.push(HitRegion { rect: rev_btn, action: SettingsAction::RevertItem(key.into()) });
    if !Prefs::is_readout(key) {
        let all_w = (text_width(g, family, "应用到全部仪表", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 28.0).max(118.0);
        let rst_w = (text_width(g, family, "恢复全部仪表默认", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 28.0).max(126.0);
        if rev_w + 12.0 + rst_w + 8.0 + all_w > w { y += 38.0; }
        let all_btn = D2D_RECT_F { left: x + w - all_w, top: y, right: x + w, bottom: y + 30.0 };
        draw_primary_button(g, family, pal, all_btn, "应用到全部仪表");
        hits.push(HitRegion { rect: all_btn, action: SettingsAction::ApplyAll(key.into()) });
        let rst_btn = D2D_RECT_F { left: all_btn.left - 8.0 - rst_w, top: y, right: all_btn.left - 8.0, bottom: y + 30.0 };
        draw_button(g, family, pal, rst_btn, "恢复全部仪表默认", pal.card, pal.ink);
        hits.push(HitRegion { rect: rst_btn, action: SettingsAction::ResetAllStyles });
    }
    y += 38.0;
    if let Some(text) = feedback {
        draw_text_line(
            g, family, text, 11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F { left: x + 2.0, top: y + 4.0, right: x + w, bottom: y + 26.0 },
            hex_color(feedback_color(pal, text)),
        );
        y += 28.0;
    }
    if has_undo {
        let undo_w = (text_width(g, family, "撤销批量操作", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 28.0).max(112.0);
        let undo_btn = D2D_RECT_F { left: x + w - undo_w, top: y, right: x + w, bottom: y + 30.0 };
        draw_button(g, family, pal, undo_btn, "撤销批量操作", pal.card, pal.accent);
        hits.push(HitRegion { rect: undo_btn, action: SettingsAction::UndoStyles });
        y += 34.0;
    }
    y
}

#[allow(clippy::too_many_arguments)]
fn draw_devices_page(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    prefs: &Prefs,
    power: &crate::power::PowerModule,
    x: f32,
    w: f32,
    mut y: f32,
    feedback: Option<&str>,
    hits: &mut Vec<HitRegion>,
    tooltips: &mut Vec<(D2D_RECT_F, String)>,
) -> f32 {
    let sources = power.sources(prefs);
    let shown = sources.iter().filter(|src| prefs.shown(&src.key)).count();
    let removed = prefs.removed_batteries.len();
    let status = if power.is_loading() {
        "正在读取电量…".into()
    } else if power.data.is_none() {
        "尚未读取电量".into()
    } else {
        format!("{} 台电源或外设 · {} 项显示在任务栏", sources.len(), shown)
    };
    let header_h = if feedback.is_some() { 78.0 } else { 54.0 };
    let header = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + header_h };
    draw_card(g, pal, header);
    let restore_lbl = format!("恢复已移除 ({removed})");
    let restore_w = (text_width(g, family, &restore_lbl, 12.0, DWRITE_FONT_WEIGHT_NORMAL) + 24.0).max(118.0);
    let restore = D2D_RECT_F { left: x + w - 14.0 - restore_w, top: y + 12.0, right: x + w - 14.0, bottom: y + 42.0 };
    draw_text_line(
        g, family, &status, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F { left: x + 14.0, right: if removed > 0 { restore.left - 8.0 } else { restore.right }, ..restore },
        hex_color(pal.ink),
    );
    if removed > 0 {
        draw_button(g, family, pal, restore, &restore_lbl, pal.tile, pal.accent);
        hits.push(HitRegion { rect: restore, action: SettingsAction::RestoreRemovedBatteries });
    }
    if let Some(msg) = feedback {
        draw_text_line(
            g, family, msg, 11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F { left: x + 14.0, top: y + 46.0, right: x + w - 14.0, bottom: y + 70.0 }, hex_color(feedback_color(pal, msg)),
        );
    }
    y = draw_low_battery_card(g, family, pal, prefs, x, w, y + header_h + 16.0, hits);
    let rect = D2D_RECT_F { left: x, top: y, right: x + 158.0, bottom: y + 34.0 };
    draw_button(g, family, pal, rect, "电脑电源弹窗设置", pal.card, pal.ink);
    hits.push(HitRegion { rect, action: SettingsAction::SelectPage(Some("power:pc".into())) });
    y += 48.0;
    y = section_label(g, family, pal, "设备列表 · 隐藏仅影响任务栏", x, y);
    if sources.is_empty() || power.data.is_none() {
        let rect = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + 48.0 };
        draw_card(g, pal, rect);
        let msg = if power.is_loading() { "正在检测设备，请稍候。" } else { "暂无可管理的设备。" };
        draw_text_line(g, family, msg, 12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, rect, hex_color(pal.muted));
        return y + 62.0;
    }
    for src in sources {
        let row = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + 60.0 };
        draw_card(g, pal, row);
        let icon = item_icon(&src.key, &src.name);
        let badge = D2D_RECT_F { left: x + 14.0, top: y + 16.0, right: x + 42.0, bottom: y + 44.0 };
        fill_round(g, badge, 6.0, hex_color(pal.tile));
        draw_vector_icon(g, icon, 15.0, badge, hex_color(pal.muted));
        let shown = prefs.shown(&src.key);
        let show_lbl = if shown { "隐藏" } else { "显示" };
        let detail_w = (text_width(g, family, "详情", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 34.0).max(66.0);
        let alias_w = (text_width(g, family, "改简称", 12.0, DWRITE_FONT_WEIGHT_NORMAL) + 22.0).max(62.0);
        let show_w = (text_width(g, family, show_lbl, 12.0, DWRITE_FONT_WEIGHT_NORMAL) + 22.0).max(52.0);
        let detail = D2D_RECT_F { left: x + w - 14.0 - detail_w, top: y + 15.0, right: x + w - 14.0, bottom: y + 45.0 };
        let alias = D2D_RECT_F { left: detail.left - 6.0 - alias_w, right: detail.left - 6.0, ..detail };
        let show = D2D_RECT_F { left: alias.left - 6.0 - show_w, right: alias.left - 6.0, ..detail };
        let display_name = page_item_title(&src.key, &src.name);
        let name_rect = D2D_RECT_F { left: x + 52.0, top: y + 7.0, right: (show.left - 10.0).max(x + 80.0), bottom: y + 31.0 };
        draw_text_line(
            g, family, &display_name, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING,
            name_rect, hex_color(pal.ink),
        );
        if text_width(g, family, &display_name, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) > (name_rect.right - name_rect.left) {
            tooltips.push((name_rect, display_name));
        }
        let reading = format!("{} · {}", src.reading, src.status);
        let reading_rect = D2D_RECT_F { left: x + 52.0, top: y + 31.0, right: (show.left - 10.0).max(x + 80.0), bottom: y + 53.0 };
        draw_text_line(
            g, family, &reading, 11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
            reading_rect, hex_color(pal.muted),
        );
        if text_width(g, family, &reading, 11.5, DWRITE_FONT_WEIGHT_NORMAL) > (reading_rect.right - reading_rect.left) {
            tooltips.push((reading_rect, reading));
        }
        draw_button(g, family, pal, show, show_lbl, pal.tile, pal.ink);
        draw_button(g, family, pal, alias, "改简称", pal.tile, pal.ink);
        draw_detail_button(g, family, pal, detail, "详情");
        hits.extend([
            HitRegion { rect: show, action: SettingsAction::ToggleItem(src.key.clone()) },
            HitRegion { rect: alias, action: SettingsAction::SelectPage(Some(src.key.clone())) },
            HitRegion { rect: detail, action: SettingsAction::ViewDetail(src.key) },
        ]);
        y += 68.0;
    }
    y + 8.0
}

#[allow(clippy::too_many_arguments)]
fn draw_ai_sources_page(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    prefs: &Prefs,
    ai: &AiModule,
    x: f32,
    w: f32,
    mut y: f32,
    hits: &mut Vec<HitRegion>,
    tooltips: &mut Vec<(D2D_RECT_F, String)>,
) -> f32 {
    y = section_label(g, family, pal, "Magpie 本机网关", x, y);
    let loading = ai.is_loading();
    let (status, status_color) = if loading {
        ("正在读取 Magpie…".into(), pal.muted)
    } else if ai.connected {
        (format!("已连接 · {} 个账号有额度或余额", ai.services.len()), pal.success)
    } else if ai.gateway_reachable() {
        ("已连接 · 额度暂不可用".into(), pal.warning)
    } else {
        ("尚未连接到 Magpie".into(), pal.muted)
    };
    let text_w = (w - 28.0).max(80.0);
    let mut info_lines: Vec<(String, &str, f32)> = Vec::new();
    let hint = "仅显示 Magpie 返回的账号和网关用量。若缺少 Antigravity 等服务，请先在 Magpie 添加对应账号，再刷新。";
    info_lines.push((hint.into(), pal.muted, wrapped_height(g, family, hint, 11.5, text_w)));
    for msg in &ai.warnings {
        info_lines.push((msg.clone(), pal.warning, wrapped_height(g, family, msg, 11.5, text_w)));
    }
    let info_h: f32 = info_lines.iter().map(|(_, _, h)| *h + 2.0).sum();
    let card_h = 146.0 + info_h;
    draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + card_h });
    let refresh_lbl = if loading { "刷新中…" } else { "立即刷新" };
    let refresh_w = (text_width(g, family, refresh_lbl, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 24.0).max(82.0);
    let refresh = D2D_RECT_F { left: x + w - 14.0 - refresh_w, top: y + 12.0, right: x + w - 14.0, bottom: y + 42.0 };
    if loading {
        draw_disabled_button(g, family, pal, refresh, refresh_lbl);
    } else {
        draw_button(g, family, pal, refresh, refresh_lbl, pal.card, pal.accent);
        hits.push(HitRegion { rect: refresh, action: SettingsAction::RefreshAi });
    }
    let status_rect = D2D_RECT_F { left: x + 14.0, right: (refresh.left - 10.0).max(x + 80.0), ..refresh };
    draw_text_line(
        g, family, &status, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING,
        status_rect, hex_color(status_color),
    );
    if text_width(g, family, &status, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD) > (status_rect.right - status_rect.left) {
        tooltips.push((status_rect, status));
    }
    let mut row_y = y + 46.0;
    for (msg, color, lh) in &info_lines {
        draw_wrapped_text(
            g, family, msg, 11.5,
            D2D_RECT_F { left: x + 14.0, top: row_y, right: x + w - 14.0, bottom: row_y + *lh },
            color,
        );
        row_y += *lh + 2.0;
    }
    draw_row_divider(g, pal, x + 14.0, row_y + 2.0, w - 28.0);
    draw_toggle_setting(
        g, family, pal, "额度显示已用百分比（关闭时显示剩余）", prefs.show_used_quota,
        x + 14.0, row_y + 8.0, w - 28.0, hits, SettingsAction::ToggleShowUsedQuota,
    );
    draw_row_divider(g, pal, x + 14.0, row_y + 50.0, w - 28.0);
    draw_choice_setting(
        g, family, pal, "无额度时任务栏显示", &["今日 Token", "近 7 天", "隐藏"], prefs.token_fallback as usize,
        x + 14.0, row_y + 56.0, w - 28.0, hits, |i| SettingsAction::SetTokenFallback(i as i32),
    );
    y += card_h + 16.0;

    y
}

#[allow(clippy::too_many_arguments)]
fn draw_history_card(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    prefs: &Prefs,
    key: &str,
    x: f32,
    w: f32,
    mut y: f32,
    hits: &mut Vec<HitRegion>,
) -> f32 {
    y = section_label(g, family, pal, "详情图表", x, y);
    let has_axis = matches!(key, "system:CPU" | "system:MEM" | "system:GPU");
    let h = if has_axis { 104.0 } else { 56.0 };
    draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h });
    let period_idx = match prefs.period_seconds(key) {
        30 => 0,
        300 => 2,
        _ => 1,
    };
    let key_owned = key.to_string();
    draw_choice_setting(
        g, family, pal, "趋势范围", &["30 秒", "2 分钟", "5 分钟"], period_idx,
        x + 14.0, y + 10.0, w - 28.0, hits,
        |i| SettingsAction::SetHistoryPeriod(key_owned.clone(), [30, 120, 300][i]),
    );
    if has_axis {
        draw_row_divider(g, pal, x + 14.0, y + 52.0, w - 28.0);
        let fixed = prefs.fixed_scale.iter().any(|k| k == key);
        let key2 = key.to_string();
        draw_choice_setting(
            g, family, pal, "纵轴上限", &["自动", "100%"], usize::from(fixed),
            x + 14.0, y + 58.0, w - 28.0, hits,
            |i| SettingsAction::SetFixedScale(key2.clone(), i == 1),
        );
    }
    y + h + 16.0
}

fn apply_slider_value(sl: &SliderHit, dip_x: f32, prefs: &mut Prefs) {
    let frac = ((dip_x - sl.track_rect.left) / (sl.track_rect.right - sl.track_rect.left).max(1.0))
        .clamp(0.0, 1.0);
    let val = (sl.min as f32 + frac * (sl.max - sl.min) as f32).round() as i32;
    let val = val.clamp(sl.min, sl.max);
    match &sl.id {
        SliderId::DefaultFont => prefs.font_size = val,
        SliderId::UiFont => prefs.ui_font_size = val,
        SliderId::DefaultGap => {
            prefs.gap = Some(val);
            prefs.spacing = 1;
        }
        SliderId::GlobalDiameter => prefs.set_global_diameter(Some(val)),
        SliderId::GlobalColW => prefs.set_global_col_w(Some(val)),
        SliderId::GlobalColH => prefs.set_global_col_h(Some(val)),
        SliderId::GlobalHorizW => prefs.set_global_horiz_w(Some(val)),
        SliderId::GlobalHorizH => prefs.set_global_horiz_h(Some(val)),
        SliderId::ItemFont(k) => prefs.edit_style(k, |s| s.font_size = Some(val)),
        SliderId::ItemGap(k) => {
            prefs.right_gaps.insert(k.clone(), val);
        }
        SliderId::ItemDiameter(k) => prefs.set_item_diameter(k, Some(val)),
        SliderId::ItemColW(k) => prefs.edit_style(k, |s| s.column_width = Some(val)),
        SliderId::ItemColH(k) => prefs.edit_style(k, |s| s.column_height = Some(val)),
        SliderId::ItemHorizW(k) => prefs.edit_style(k, |s| s.horizontal_width = Some(val)),
        SliderId::ItemHorizH(k) => prefs.edit_style(k, |s| s.horizontal_height = Some(val)),
        SliderId::WeatherIconSize => prefs.weather_icon_size = Some(val),
        SliderId::WeatherIconGap => prefs.weather_icon_gap = Some(val),
    }
}

fn reset_slider_value(id: &SliderId, prefs: &mut Prefs) {
    match id {
        SliderId::DefaultFont => prefs.font_size = 12,
        SliderId::UiFont => prefs.ui_font_size = 12,
        SliderId::DefaultGap => {
            prefs.gap = None;
            prefs.spacing = 1;
        }
        SliderId::GlobalDiameter => prefs.set_global_diameter(None),
        SliderId::GlobalColW => prefs.set_global_col_w(None),
        SliderId::GlobalColH => prefs.set_global_col_h(None),
        SliderId::GlobalHorizW => prefs.set_global_horiz_w(None),
        SliderId::GlobalHorizH => prefs.set_global_horiz_h(None),
        SliderId::ItemFont(k) => prefs.edit_style(k, |s| s.font_size = None),
        SliderId::ItemGap(k) => {
            prefs.right_gaps.remove(k);
        }
        SliderId::ItemDiameter(k) => prefs.set_item_diameter(k, None),
        SliderId::ItemColW(k) => prefs.edit_style(k, |s| s.column_width = None),
        SliderId::ItemColH(k) => prefs.edit_style(k, |s| s.column_height = None),
        SliderId::ItemHorizW(k) => prefs.edit_style(k, |s| s.horizontal_width = None),
        SliderId::ItemHorizH(k) => prefs.edit_style(k, |s| s.horizontal_height = None),
        SliderId::WeatherIconSize => prefs.weather_icon_size = None,
        SliderId::WeatherIconGap => prefs.weather_icon_gap = None,
    }
}

// --- Low-level Direct2D UI widget helpers ---

fn inside(r: D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

fn clip_rect(r: D2D_RECT_F, viewport: D2D_RECT_F) -> Option<D2D_RECT_F> {
    let rect = D2D_RECT_F {
        left: r.left.max(viewport.left),
        top: r.top.max(viewport.top),
        right: r.right.min(viewport.right),
        bottom: r.bottom.min(viewport.bottom),
    };
    (rect.left < rect.right && rect.top < rect.bottom).then_some(rect)
}

fn rect_fits(r: D2D_RECT_F, viewport: D2D_RECT_F) -> bool {
    r.left >= viewport.left && r.top >= viewport.top
        && r.right <= viewport.right && r.bottom <= viewport.bottom
}

fn expand_y(r: D2D_RECT_F, dy: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left - 4.0,
        top: r.top - dy,
        right: r.right + 4.0,
        bottom: r.bottom + dy,
    }
}

fn fill_rect(g: &Graphics, r: D2D_RECT_F, color: D2D1_COLOR_F) {
    if let Ok(b) = g.brush(color) {
        unsafe { g.dc_target.FillRectangle(&r, &b); }
    }
}

fn fill_round(g: &Graphics, rect: D2D_RECT_F, radius: f32, color: D2D1_COLOR_F) {
    if let Ok(b) = g.brush(color) {
        unsafe {
            g.dc_target.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT { rect, radiusX: radius, radiusY: radius },
                &b,
            );
        }
    }
}

fn stroke_round(g: &Graphics, rect: D2D_RECT_F, radius: f32, color: D2D1_COLOR_F) {
    stroke_round_w(g, rect, radius, color, 1.0);
}

fn stroke_round_w(g: &Graphics, rect: D2D_RECT_F, radius: f32, color: D2D1_COLOR_F, width: f32) {
    if let Ok(b) = g.brush(color) {
        unsafe {
            g.dc_target.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT { rect, radiusX: radius, radiusY: radius },
                &b,
                width,
                None,
            );
        }
    }
}

fn draw_row_divider(g: &Graphics, pal: &Palette, x: f32, y: f32, w: f32) {
    fill_rect(
        g,
        D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + 0.8 },
        hex_with_alpha(pal.card_border, 0.72),
    );
}

fn rail_item_caption(key: &str, title: &str) -> String {
    if key == "power:pc" {
        return title.strip_prefix("电源 · ").unwrap_or(title).to_string();
    }
    if key.starts_with("power:") {
        return title.strip_prefix("设备电量 · ").unwrap_or(title).to_string();
    }
    if key == "weather" {
        let city = title.strip_prefix("天气 · ").unwrap_or(title);
        let short_city = match city.strip_suffix('市') {
            Some(prefix) if prefix.chars().count() >= 2 => prefix,
            _ => city,
        };
        return format!("天气 · {short_city}");
    }
    if key.starts_with("ai:") {
        let mut s = title
            .replace("Claude Code · ", "Claude · ")
            .replace("OpenCode Go · ", "OpenCode · ");
        if let Some(base) = s.strip_suffix(" · 今日 Token") {
            s = format!("{base} · 今日");
        } else if let Some(base) = s.strip_suffix(" · 近 7 天 Token") {
            s = format!("{base} · 近 7 天");
        } else {
            s = s.replace(" · 5 小时额度", " · 5 小时");
        }
        return s;
    }
    title.to_string()
}

fn page_item_title(key: &str, title: &str) -> String {
    if key == "power:pc" || key.starts_with("power:") || key == "weather" {
        return rail_item_caption(key, title);
    }
    if key.starts_with("ai:") {
        return title
            .replace("Claude Code · ", "Claude · ")
            .replace("OpenCode Go · ", "OpenCode · ");
    }
    title.to_string()
}

fn slider_is_modified(id: &SliderId, prefs: &Prefs) -> bool {
    match id {
        SliderId::DefaultFont => prefs.font_size != 12,
        SliderId::UiFont => prefs.ui_font_size != 12,
        SliderId::DefaultGap => prefs.gap.is_some() || prefs.spacing != 1,
        SliderId::GlobalDiameter => prefs.effective_global_gauges().diameter.is_some(),
        SliderId::GlobalColW => prefs.effective_global_gauges().column_width.is_some(),
        SliderId::GlobalColH => prefs.effective_global_gauges().column_height.is_some(),
        SliderId::GlobalHorizW => prefs.effective_global_gauges().horizontal_width.is_some(),
        SliderId::GlobalHorizH => prefs.effective_global_gauges().horizontal_height.is_some(),
        SliderId::ItemFont(k) => prefs.style_for(k).font_size.is_some(),
        SliderId::ItemGap(k) => prefs.right_gaps.contains_key(k),
        SliderId::ItemDiameter(k) => prefs.style_for(k).diameter.is_some(),
        SliderId::ItemColW(k) => prefs.style_for(k).column_width.is_some(),
        SliderId::ItemColH(k) => prefs.style_for(k).column_height.is_some(),
        SliderId::ItemHorizW(k) => prefs.style_for(k).horizontal_width.is_some(),
        SliderId::ItemHorizH(k) => prefs.style_for(k).horizontal_height.is_some(),
        SliderId::WeatherIconSize => prefs.weather_icon_size.is_some(),
        SliderId::WeatherIconGap => prefs.weather_icon_gap.is_some(),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_low_battery_card(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    prefs: &Prefs,
    x: f32,
    w: f32,
    mut y: f32,
    hits: &mut Vec<HitRegion>,
) -> f32 {
    y = section_label(g, family, pal, "低电量提醒（本机电池与无线外设）", x, y);
    let h = if prefs.low_battery_alert { 148.0 } else { 56.0 };
    draw_card(g, pal, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h });
    draw_toggle_setting(
        g,
        family,
        pal,
        "低电量时发送 Windows 通知",
        prefs.low_battery_alert,
        x + 14.0,
        y + 10.0,
        w - 28.0,
        hits,
        SettingsAction::ToggleLowBatteryAlert,
    );
    if prefs.low_battery_alert {
        draw_row_divider(g, pal, x + 14.0, y + 52.0, w - 28.0);
        let thresholds = [10, 15, 20, 25, 30];
        let sel = thresholds
            .iter()
            .position(|&v| v == prefs.low_battery_threshold)
            .unwrap_or(2);
        draw_choice_setting(
            g,
            family,
            pal,
            "提醒阈值",
            &["10%", "15%", "20%", "25%", "30%"],
            sel,
            x + 14.0,
            y + 58.0,
            w - 28.0,
            hits,
            |i| SettingsAction::SetLowBatteryThreshold(thresholds[i]),
        );
        draw_row_divider(g, pal, x + 14.0, y + 100.0, w - 28.0);
        draw_wrapped_text(g, family, "充电时不提醒；降至 10% 时可再次提醒。", 11.5,
            D2D_RECT_F { left: x + 14.0, top: y + 106.0, right: x + w - 104.0, bottom: y + 138.0 }, pal.muted);
        let test_btn = D2D_RECT_F { left: x + w - 94.0, top: y + 107.0, right: x + w - 14.0, bottom: y + 137.0 };
        draw_button(g, family, pal, test_btn, "测试通知", pal.card, pal.accent);
        hits.push(HitRegion {
            rect: test_btn,
            action: SettingsAction::TestLowBatteryAlert,
        });
    }
    y + h + 16.0
}

fn draw_card(g: &Graphics, pal: &Palette, rect: D2D_RECT_F) {
    fill_round(g, rect, 8.0, hex_color(pal.card));
    stroke_round(g, rect, 8.0, hex_color(pal.card_border));
}

#[allow(clippy::too_many_arguments)]
fn draw_text_line(
    g: &Graphics,
    family: Option<&str>,
    text: &str,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
    rect: D2D_RECT_F,
    color: D2D1_COLOR_F,
) {
    if let Ok(fmt) = g.text_format(family, size * g.ui_font_scale, weight, align, DWRITE_PARAGRAPH_ALIGNMENT_CENTER) {
        g.draw_text(text, &fmt, rect, color);
    }
}

fn draw_wrapped_text(g: &Graphics, family: Option<&str>, text: &str, size: f32, rect: D2D_RECT_F, color: &str) {
    if let Ok(fmt) = g.text_format(family, size * g.ui_font_scale, DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER) {
        unsafe {
            let _ = fmt.SetWordWrapping(windows::Win32::Graphics::DirectWrite::DWRITE_WORD_WRAPPING_WRAP);
        }
        g.draw_text(text, &fmt, rect, hex_color(color));
    }
}

fn wrapped_height(g: &Graphics, family: Option<&str>, text: &str, size: f32, max_w: f32) -> f32 {
    let w = text_width(g, family, text, size, DWRITE_FONT_WEIGHT_NORMAL);
    let lines = (w / max_w.max(1.0)).ceil().max(1.0);
    lines * (size * g.ui_font_scale + 7.5).max(19.0)
}

fn text_width(g: &Graphics, family: Option<&str>, text: &str, size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT) -> f32 {
    let size = size * g.ui_font_scale;
    g.text_format(family, size, weight, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
        .map_or(text.chars().count() as f32 * size, |fmt| g.measure_text_width(text, &fmt))
}

fn grid_columns(width: f32, card_width: f32, gap: f32, count: usize) -> usize {
    let fits = (((width + gap) / (card_width + gap)) as usize).clamp(1, count);
    if count == 5 && fits == 4 { 3 } else { fits }
}


fn feedback_color<'a>(pal: &'a Palette, text: &str) -> &'a str {
    if text.contains("失败") || text.contains("无法") {
        pal.danger
    } else if text.starts_with('已') {
        pal.success
    } else {
        pal.muted
    }
}

fn section_label(g: &Graphics, family: Option<&str>, pal: &Palette, text: &str, x: f32, y: f32) -> f32 {
    draw_text_line(
        g, family, text, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F { left: x, top: y, right: x + 390.0, bottom: y + 26.0 },
        hex_color(pal.ink),
    );
    y + 32.0
}

#[allow(clippy::too_many_arguments)]
fn draw_rail_cat(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    icon: Icon,
    badge_hex: &str,
    name: &str,
    selected: bool,
) {
    let (selected_bg, selected_fg) = selected_colors(pal);
    let badge_hex = if selected { selected_fg } else { badge_hex };
    if selected {
        fill_round(g, rect, 8.0, hex_color(selected_bg));
        fill_round(
            g,
            D2D_RECT_F {
                left: rect.left,
                top: rect.top + 8.0,
                right: rect.left + 3.0,
                bottom: rect.bottom - 8.0,
            },
            1.5,
            hex_color(badge_hex),
        );
    }
    let badge = D2D_RECT_F {
        left: rect.left + 7.0,
        top: rect.top + 6.0,
        right: rect.left + 31.0,
        bottom: rect.bottom - 6.0,
    };
    fill_round(
        g,
        badge,
        6.0,
        hex_color(if selected { selected_bg } else { pal.card }),
    );
    draw_vector_icon(g, icon, 14.5, badge, hex_color(badge_hex));
    draw_text_line(
        g,
        family,
        name,
        13.0,
        if selected { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
        DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F { left: rect.left + 38.0, top: rect.top, right: rect.right - 8.0, bottom: rect.bottom },
        hex_color(if selected { selected_fg } else { pal.ink }),
    );
}

fn draw_button_face(g: &Graphics, rect: D2D_RECT_F, bg: &str, edge: &str) {
    fill_round(g, rect, 6.0, hex_color(bg));
    stroke_round(g, rect, 6.0, hex_color(edge));
}

fn draw_button(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    label: &str,
    bg_hex: &str,
    fg_hex: &str,
) {
    draw_button_face(g, rect, bg_hex, pal.input_border);
    draw_text_line(
        g, family, label, 12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER,
        D2D_RECT_F { left: rect.left + 4.0, right: rect.right - 4.0, ..rect }, hex_color(fg_hex),
    );
}

fn draw_disabled_button(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    label: &str,
) {
    draw_button_face(g, rect, pal.tile, pal.card_border);
    draw_text_line(
        g, family, label, 12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER,
        D2D_RECT_F { left: rect.left + 4.0, right: rect.right - 4.0, ..rect }, hex_color(pal.dim),
    );
}

fn draw_primary_button(g: &Graphics, family: Option<&str>, pal: &Palette, rect: D2D_RECT_F, label: &str) {
    let (bg, fg) = selected_colors(pal);
    draw_button_face(g, rect, bg, fg);
    draw_text_line(
        g, family, label, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER,
        D2D_RECT_F { left: rect.left + 4.0, right: rect.right - 4.0, ..rect }, hex_color(fg),
    );
}

fn draw_detail_button(g: &Graphics, family: Option<&str>, pal: &Palette, rect: D2D_RECT_F, label: &str) {
    draw_button_face(g, rect, pal.card, pal.input_border);
    let label_w = text_width(g, family, label, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    let icon_sz = 11.5;
    let gap = 5.0;
    let group_w = (label_w + gap + icon_sz).min((rect.right - rect.left - 10.0).max(12.0));
    let start_x = ((rect.left + rect.right - group_w) * 0.5).max(rect.left + 6.0);
    let text_right = (start_x + label_w + 1.0).min(rect.right - icon_sz - 6.0);
    draw_text_line(
        g, family, label, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F { left: start_x, top: rect.top, right: text_right, bottom: rect.bottom },
        hex_color(pal.accent),
    );
    let icon_rect = D2D_RECT_F {
        left: text_right + gap - 1.0,
        top: rect.top,
        right: (text_right + gap - 1.0 + icon_sz).min(rect.right - 4.0),
        bottom: rect.bottom,
    };
    draw_vector_icon(g, Icon::ArrowUpRight, icon_sz, icon_rect, hex_color(pal.accent));
}

fn draw_reset_button(
    g: &Graphics,
    pal: &Palette,
    rect: D2D_RECT_F,
    modified: bool,
    tooltips: &mut Vec<(D2D_RECT_F, String)>,
) {
    draw_button_face(g, rect,
        if modified { pal.card } else { pal.tile },
        if modified { pal.accent } else { pal.card_border });
    draw_vector_icon(
        g,
        Icon::Reset,
        13.5,
        rect,
        hex_color(if modified { pal.accent } else { pal.dim }),
    );
    if modified {
        tooltips.push((rect, "恢复默认值".into()));
    }
}

pub(super) fn draw_toggle(g: &Graphics, pal: &Palette, rect: D2D_RECT_F, on: bool) {
    let h = rect.bottom - rect.top;
    let r = h * 0.5;
    let (selected_bg, selected_fg) = selected_colors(pal);
    fill_round(g, rect, r, hex_color(if on { selected_bg } else { pal.input }));
    let edge = if on { selected_fg } else { pal.muted };
    stroke_round(g, rect, r, hex_color(edge));
    let knob = (h - 6.0).max(9.0);
    let kx = if on { rect.right - knob - 3.0 } else { rect.left + 3.0 };
    let kr = D2D_RECT_F { left: kx, top: rect.top + 3.0, right: kx + knob, bottom: rect.top + 3.0 + knob };
    fill_round(g, kr, knob * 0.5, hex_color(edge));
}

fn swatch_row_wraps(g: &Graphics, family: Option<&str>, label: &str, inner_w: f32) -> bool {
    let label_w = text_width(g, family, label, 13.0, DWRITE_FONT_WEIGHT_NORMAL) + 8.0;
    let swatch_total = 36.0 * PALETTE_COLORS.len() as f32;
    inner_w < label_w + swatch_total
}

#[allow(clippy::too_many_arguments)]
fn draw_color_swatch_row<F>(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    label: &str,
    selected: i32,
    x: f32,
    y: f32,
    inner_w: f32,
    wraps: bool,
    hits: &mut Vec<HitRegion>,
    make_action: F,
) -> f32
where
    F: Fn(usize) -> SettingsAction,
{
    let sw_y = if wraps { y + 24.0 } else { y + 3.0 };
    let sw_w = 36.0f32.min(inner_w / PALETTE_COLORS.len() as f32);
    let sw_x0 = x + inner_w - sw_w * PALETTE_COLORS.len() as f32;
    draw_text_line(
        g, family, label, 13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F {
            left: x,
            top: y,
            right: if wraps { x + inner_w } else { sw_x0 - 8.0 },
            bottom: if wraps { sw_y } else { y + 36.0 },
        },
        hex_color(pal.ink),
    );
    let (selected_bg, selected_fg) = selected_colors(pal);
    for (i, col_opt) in PALETTE_COLORS.iter().enumerate() {
        let r = D2D_RECT_F {
            left: sw_x0 + i as f32 * sw_w + 2.0,
            top: sw_y,
            right: sw_x0 + (i + 1) as f32 * sw_w - 2.0,
            bottom: sw_y + 30.0,
        };
        let active = selected == i as i32;
        let bg = if active { selected_bg } else { pal.tile };
        let edge = if active { pal.accent } else { pal.input_border };
        fill_round(g, r, 6.0, hex_color(bg));
        stroke_round_w(g, r, 6.0, hex_color(edge), if active { 1.5 } else { 1.0 });
        if let Some(hex) = col_opt {
            let cx = (r.left + r.right) * 0.5;
            let cy = (r.top + r.bottom) * 0.5;
            let dot_rect = D2D_RECT_F { left: cx - 7.0, top: cy - 7.0, right: cx + 7.0, bottom: cy + 7.0 };
            fill_round(g, dot_rect, 7.0, hex_color(hex));
            stroke_round_w(g, dot_rect, 7.0, hex_with_alpha(pal.ink, 0.22), 1.0);
        } else {
            draw_text_line(
                g,
                family,
                "自动",
                11.5,
                if active { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
                DWRITE_TEXT_ALIGNMENT_CENTER,
                r,
                hex_color(if active { selected_fg } else { pal.muted }),
            );
        }
        hits.push(HitRegion {
            rect: r,
            action: make_action(i),
        });
    }
    if wraps { 60.0 } else { 36.0 }
}

#[allow(clippy::too_many_arguments)]
fn draw_toggle_setting(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    name: &str,
    on: bool,
    x: f32,
    y: f32,
    w: f32,
    hits: &mut Vec<HitRegion>,
    action: SettingsAction,
) {
    draw_wrapped_text(g, family, name, 13.0,
        D2D_RECT_F { left: x, top: y, right: x + w - 50.0, bottom: y + 36.0 }, pal.ink);
    let tog = D2D_RECT_F { left: x + w - 38.0, top: y + 8.0, right: x + w, bottom: y + 28.0 };
    let hit = D2D_RECT_F { top: y + 3.0, bottom: y + 33.0, ..tog };
    draw_toggle(g, pal, tog, on);
    hits.push(HitRegion { rect: hit, action });
}

#[allow(clippy::too_many_arguments)]
fn draw_choice_setting<F>(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    name: &str,
    options: &[&str],
    selected: usize,
    x: f32,
    y: f32,
    w: f32,
    hits: &mut Vec<HitRegion>,
    make_action: F,
) where
    F: Fn(usize) -> SettingsAction,
{
    let widths: Vec<_> = options.iter().map(|opt|
        (text_width(g, family, opt, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 16.0).max(44.0)
    ).collect();
    let natural_width = widths.iter().sum::<f32>() + 4.0 * (options.len() + 1) as f32;
    let label_width = text_width(g, family, name, 13.0, DWRITE_FONT_WEIGHT_NORMAL);
    let group_w = natural_width.min((w - (label_width + 8.0).min(w * 0.44)).max(1.0));
    let gx = x + w - group_w;
    draw_wrapped_text(g, family, name, 13.0,
        D2D_RECT_F { left: x, top: y, right: gx - 8.0, bottom: y + 36.0 }, pal.ink);
    let outer = D2D_RECT_F { left: gx, top: y, right: gx + group_w, bottom: y + 36.0 };
    draw_button_face(g, outer, pal.tile, pal.input_border);
    let fit = group_w / natural_width;
    let mut sx = gx + 4.0 * fit;
    let (selected_bg, selected_fg) = selected_colors(pal);
    for (i, (opt, width)) in options.iter().zip(widths).enumerate() {
        let r = D2D_RECT_F { left: sx, top: y + 3.0, right: sx + width * fit, bottom: y + 33.0 };
        let active = i == selected;
        if active {
            fill_round(g, r, 6.0, hex_color(selected_bg));
            stroke_round(g, r, 6.0, hex_color(pal.accent));
        }
        draw_text_line(
            g,
            family,
            opt,
            12.0,
            if active { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
            DWRITE_TEXT_ALIGNMENT_CENTER,
            r,
            hex_color(if active { selected_fg } else { pal.ink }),
        );
        hits.push(HitRegion { rect: r, action: make_action(i) });
        sx = r.right + 4.0 * fit;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_item_font(g: &Graphics, family: Option<&str>, pal: &Palette, prefs: &Prefs,
    key: &str, max: i32, x: f32, y: f32, w: f32, hits: &mut Vec<HitRegion>, sliders: &mut Vec<SliderHit>,
    tooltips: &mut Vec<(D2D_RECT_F, String)>) {
    if prefs.uniform_strip_font {
        let left_w = (text_width(g, family, "任务栏字号", 13.0, DWRITE_FONT_WEIGHT_NORMAL) + 12.0).max(88.0);
        draw_text_line(
            g, family, "任务栏字号", 13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F { left: x + 14.0, top: y, right: x + 14.0 + left_w, bottom: y + 32.0 },
            hex_color(pal.ink),
        );
        draw_text_line(
            g, family, &format!("{} DIP · 跟随通用设置", prefs.font_size), 12.0,
            DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING,
            D2D_RECT_F { left: x + 14.0 + left_w, top: y, right: x + w - 14.0, bottom: y + 32.0 },
            hex_color(pal.muted),
        );
    } else {
        draw_slider_row(g, family, pal, prefs, "任务栏字号", prefs.font_for(key).min(max), 8, max,
            SliderId::ItemFont(key.into()), x + 14.0, y, w - 28.0, hits, sliders, tooltips);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_slider_row(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    prefs: &Prefs,
    name: &str,
    value: i32,
    min: i32,
    max: i32,
    id: SliderId,
    x: f32,
    y: f32,
    w: f32,
    hits: &mut Vec<HitRegion>,
    sliders: &mut Vec<SliderHit>,
    tooltips: &mut Vec<(D2D_RECT_F, String)>,
) {
    let label_w = (text_width(g, family, name, 13.0, DWRITE_FONT_WEIGHT_NORMAL) + 8.0).clamp(80.0, 112.0);
    draw_text_line(
        g, family, name, 13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F { left: x, top: y, right: x + label_w, bottom: y + 32.0 },
        hex_color(pal.ink),
    );
    let reset_rect = D2D_RECT_F { left: x + w - 28.0, top: y + 2.0, right: x + w, bottom: y + 30.0 };
    let val_rect = D2D_RECT_F { left: x + w - 92.0, top: y + 3.0, right: x + w - 36.0, bottom: y + 29.0 };
    let track = D2D_RECT_F {
        left: x + label_w + 8.0,
        top: y + 14.0,
        right: x + w - 102.0,
        bottom: y + 18.0,
    };

    let frac = ((value - min) as f32 / (max - min).max(1) as f32).clamp(0.0, 1.0);
    let fill_x = track.left + (track.right - track.left) * frac;

    fill_round(g, track, 2.0, hex_color(pal.input_border));
    if fill_x > track.left + 1.0 {
        fill_round(g, D2D_RECT_F { right: fill_x, ..track }, 2.0, hex_color(pal.accent));
    }
    let knob = D2D_RECT_F { left: fill_x - 6.5, top: y + 9.5, right: fill_x + 6.5, bottom: y + 22.5 };
    fill_round(g, knob, 6.5, hex_color(pal.card));
    stroke_round_w(g, knob, 6.5, hex_color(pal.accent), 1.8);

    fill_round(g, val_rect, 5.0, hex_color(pal.tile));
    draw_text_line(
        g, family, &format!("{value} DIP"), 11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER,
        val_rect, hex_color(pal.ink),
    );
    let modified = slider_is_modified(&id, prefs);
    draw_reset_button(g, pal, reset_rect, modified, tooltips);

    sliders.push(SliderHit { track_rect: track, id: id.clone(), min, max, value });
    if modified {
        hits.push(HitRegion { rect: reset_rect, action: SettingsAction::ResetSlider(id) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, RegisterClassW, CS_HREDRAW, CS_VREDRAW, WNDCLASSW,
    };

    unsafe extern "system" fn test_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        DefWindowProcW(h, m, w, l)
    }

    #[test]
    fn font_sliders_adjust_and_reset_only_their_own_surface() {
        let mut prefs = Prefs::default();
        let mut slider = SliderHit {
            value: 12,
            id: SliderId::DefaultFont,
            track_rect: D2D_RECT_F { right: 60.0, ..Default::default() },
            min: 8,
            max: 14,
        };
        apply_slider_value(&slider, 10.0, &mut prefs);
        assert_eq!((prefs.font_size, prefs.ui_font_size), (9, 12));
        slider.id = SliderId::UiFont;
        slider.min = 10;
        apply_slider_value(&slider, 60.0, &mut prefs);
        assert_eq!((prefs.font_size, prefs.ui_font_size), (9, 14));
        reset_slider_value(&SliderId::UiFont, &mut prefs);
        assert_eq!((prefs.font_size, prefs.ui_font_size), (9, 12));
        prefs.ui_font_size = 13;
        reset_slider_value(&SliderId::DefaultFont, &mut prefs);
        assert_eq!((prefs.font_size, prefs.ui_font_size), (12, 13));
    }

    #[test]
    fn font_search_preserves_every_match_and_matches_display_or_family() {
        let fonts: Vec<_> = (0..24).map(|i| FontChoice {
            key: format!("Family {i}"), display: format!("示例字体 {i:02}"), has_cjk: true,
        }).collect();
        assert_eq!(matching_fonts(&fonts, "").len(), 24);
        assert_eq!(matching_fonts(&fonts, " 示例字体 ").len(), 24);
        assert_eq!(matching_fonts(&fonts, "FAMILY 23")[0].display, "示例字体 23");
        assert!(matching_fonts(&fonts, "unknown").is_empty());
    }

    #[test]
    fn shape_grid_wraps_when_nominal_cards_cannot_fit() {
        assert_eq!(grid_columns(556.0, 104.0, 8.0, 5), 5);
        assert_eq!(grid_columns(460.0, 104.0, 8.0, 5), 3);
        assert_eq!(grid_columns(380.0, 104.0, 8.0, 5), 3);
        assert_eq!(grid_columns(120.0, 120.0, 8.0, 5), 1);
    }

    #[test]
    fn preview_keeps_selected_cell_in_view_without_changing_its_width() {
        assert_eq!(preview_offset(None, 180.0), 0.0);
        assert_eq!(preview_offset(Some((60.0, 100.0)), 180.0), 0.0);
        assert_eq!(preview_offset(Some((440.0, 96.0)), 180.0), 356.0);
        assert_eq!(preview_offset(Some((440.0, 200.0)), 180.0), 440.0);
    }

    #[test]
    fn creates_settings_window_and_enumerates_fonts() {
        let hinst = unsafe { GetModuleHandleW(None).unwrap() };
        let cls = "StatBarTestSettingsCls";
        let wcls = to_wide(cls);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(test_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(wcls.as_ptr()),
            ..Default::default()
        };
        let atom = unsafe { RegisterClassW(&wc) };
        assert!(atom != 0, "RegisterClassW failed");
        let gfx = Graphics::new().unwrap();
        let prefs = Prefs::default();
        let mut win = SettingsWindow::new(cls);
        win.open(None, &gfx, &prefs);
        assert!(!win.fonts.is_empty(), "system fonts should not be empty");
        assert!(!win.hwnd.0.is_null(), "settings HWND should be created");
        assert!(win.is_open(), "settings window should be visible");
        win.hide();
    }

    #[test]
    fn rail_and_page_titles_shorten_verbose_names_while_preserving_meaning() {
        assert_eq!(rail_item_caption("power:pc", "电源 · 电脑电池"), "电脑电池");
        assert_eq!(rail_item_caption("power:pc", "电源"), "电源");
        assert_eq!(rail_item_caption("power:kbd", "设备电量 · Node 75 HP"), "Node 75 HP");
        assert_eq!(rail_item_caption("power:mouse", "设备电量 · VXE 鼠标"), "VXE 鼠标");
        assert_eq!(rail_item_caption("weather", "天气 · 厦门市"), "天气 · 厦门");
        assert_eq!(rail_item_caption("weather", "天气 · 沙市"), "天气 · 沙市");
        assert_eq!(rail_item_caption("ai:CODEX:tokens", "Codex · 今日 Token"), "Codex · 今日");
        assert_eq!(rail_item_caption("ai:CLAUDE:300:1", "Claude Code · 5 小时额度"), "Claude · 5 小时");
        assert_eq!(rail_item_caption("ai:CLAUDE:tokens", "Claude Code · 近 7 天 Token"), "Claude · 近 7 天");
        assert_eq!(page_item_title("power:mouse", "设备电量 · VXE 鼠标"), "VXE 鼠标");
        assert_eq!(page_item_title("ai:CODEX:tokens", "Codex · 今日 Token"), "Codex · 今日 Token");
    }

    #[test]
    fn item_icon_maps_metrics_and_peripherals() {
        assert_eq!(item_icon("system:CPU", "CPU"), Icon::Cpu);
        assert_eq!(item_icon("system:NET", "网络"), Icon::Network);
        assert_eq!(item_icon("power:pc", "电源 · 电脑电池"), Icon::PowerPc);
        assert_eq!(item_icon("power:m1", "设备电量 · VXE 鼠标"), Icon::Mouse);
        assert_eq!(item_icon("power:k1", "设备电量 · Node 75 HP"), Icon::Keyboard);
        assert_eq!(item_icon("power:h1", "AirPods Pro"), Icon::Headphones);
        assert_eq!(item_icon("power:g1", "Xbox Controller"), Icon::Gamepad);
        assert_eq!(item_icon("power:p1", "Surface Pen"), Icon::Pen);
        assert_eq!(item_icon("ai:CODEX:tokens", "Codex · 今日 Token"), Icon::AiMetric);
    }

    #[test]
    fn slider_modified_state_tracks_defaults() {
        let mut prefs = Prefs::default();
        assert!(!slider_is_modified(&SliderId::DefaultFont, &prefs));
        assert!(!slider_is_modified(&SliderId::UiFont, &prefs));
        assert!(!slider_is_modified(&SliderId::DefaultGap, &prefs));
        prefs.font_size = 13;
        prefs.gap = Some(10);
        assert!(slider_is_modified(&SliderId::DefaultFont, &prefs));
        assert!(slider_is_modified(&SliderId::DefaultGap, &prefs));
    }

    #[test]
    fn bounded_font_dropdown_and_rail_gap_drop_work_cleanly() {
        use windows::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
        let gfx = Graphics::new().unwrap();
        let mut prefs = Prefs::default();
        let weather = WeatherModule::new(&prefs);
        let ai = AiModule::new();
        let power = crate::power::PowerModule::new();
        let hinst = unsafe { GetModuleHandleW(None).unwrap() };
        let cls = "StatBarBoundedFontTestCls";
        let wcls = to_wide(cls);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(test_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(wcls.as_ptr()),
            ..Default::default()
        };
        let _ = unsafe { RegisterClassW(&wc) };
        let mut win = SettingsWindow::new(cls);
        win.fonts = (0..180)
            .map(|i| FontChoice {
                key: format!("Font{i}"),
                display: format!("测试字体 {i:03}"),
                has_cjk: true,
            })
            .collect();
        win.ensure_window(&prefs);
        let items = vec![
            StripItem {
                key: "system:CPU".into(),
                title: "CPU".into(),
                hint: String::new(),
                content: CellContent::Gauge {
                    label: "CPU".into(),
                    reading: "34%".into(),
                    percent: Some(34.0),
                    accent: BLUE,
                },
            },
            StripItem {
                key: "system:MEM".into(),
                title: "内存".into(),
                hint: String::new(),
                content: CellContent::Gauge {
                    label: "MEM".into(),
                    reading: "52%".into(),
                    percent: Some(52.0),
                    accent: MINT,
                },
            },
            StripItem {
                key: "system:GPU".into(),
                title: "GPU".into(),
                hint: String::new(),
                content: CellContent::Gauge {
                    label: "GPU".into(),
                    reading: "20%".into(),
                    percent: Some(20.0),
                    accent: PURPLE,
                },
            },
        ];
        let dc = unsafe { GetDC(win.hwnd) };
        win.font_dropdown_open = true;
        win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power);
        // Font dropdown must remain bounded rather than stretching the entire page by thousands of DIPs.
        assert!(win.font_list_rect.is_some());
        let fl = win.font_list_rect.unwrap();
        assert!((fl.bottom - fl.top) <= FONT_LIST_MAX_H + 1.0);
        assert!(win.font_max_scroll > 4000.0);
        assert!(win.max_scroll < 1200.0, "body max_scroll should stay bounded: {}", win.max_scroll);
        // Unmodified slider reset buttons should not emit clickable hits.
        assert!(!win.hits.iter().any(|h| matches!(h.action, SettingsAction::ResetSlider(_))));
        // Rail drag dropped inside the 4 DIP gap between row 0 (CPU) and row 1 (MEM) must accept GPU.
        let r0 = win.rail_rows[0].rect;
        let r1 = win.rail_rows[1].rect;
        let gap_y = (r0.bottom + r1.top) * 0.5;
        assert!(!inside(r0, 60.0, gap_y) && !inside(r1, 60.0, gap_y));
        assert!(win.can_drop_in_rail(60.0, gap_y));
        let (target, after, _) = win.find_rail_drop(gap_y).expect("gap drop must resolve target");
        let keys: Vec<&str> = items.iter().map(|i| i.key.as_str()).collect();
        assert!(prefs.move_item(&keys, "system:GPU", &target, after));
        assert_eq!(
            prefs.item_order,
            vec!["system:CPU".to_string(), "system:GPU".to_string(), "system:MEM".to_string()]
        );
        unsafe {
            let _ = ReleaseDC(win.hwnd, dc);
        }
    }

    #[test]
    fn settings_pages_render_without_overlapping_controls() {
        use windows::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
        let gfx = Graphics::new().unwrap();
        let mut prefs = Prefs::default();
        let weather = WeatherModule::new(&prefs);
        let ai = AiModule::new();
        let power = crate::power::PowerModule::new();
        let hinst = unsafe { GetModuleHandleW(None).unwrap() };
        let cls = "StatBarOverlapTestCls";
        let wcls = to_wide(cls);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(test_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(wcls.as_ptr()),
            ..Default::default()
        };
        let _ = unsafe { RegisterClassW(&wc) };
        let mut win = SettingsWindow::new(cls);
        win.ensure_window(&prefs);
        let items = vec![
            StripItem {
                key: "system:CPU".into(),
                title: "CPU".into(),
                hint: String::new(),
                content: CellContent::Gauge {
                    label: "CPU".into(),
                    reading: "34%".into(),
                    percent: Some(34.0),
                    accent: BLUE,
                },
            },
            StripItem {
                key: "system:NET".into(),
                title: "网络".into(),
                hint: String::new(),
                content: CellContent::Network {
                    up: "80B/s".into(),
                    down: "222B/s".into(),
                },
            },
        ];
        let dc = unsafe { GetDC(win.hwnd) };
        prefs.network_arrow_color_mode = 2;
        for page in [
            None,
            Some(SOURCES_KEY.into()),
            Some(DEVICES_KEY.into()),
            Some("system:CPU".into()),
            Some("system:NET".into()),
        ] {
            win.selected = page.clone();
            win.scroll_y = 0.0;
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power);
            if page.as_deref() == Some(SOURCES_KEY) {
                for action in [SettingsAction::ToggleShowUsedQuota, SettingsAction::RefreshAi, SettingsAction::SetTokenFallback(0)] {
                    assert!(win.all_body_focus.iter().any(|(_, target)| *target == input::Target::Button(action.clone())), "{action:?}");
                }
            }
            let body_hits: Vec<_> = win.hits.iter().filter(|h| h.rect.left >= RAIL_W).collect();
            for (i, a) in body_hits.iter().enumerate() {
                for b in &body_hits[i + 1..] {
                    let overlap_x = a.rect.left.max(b.rect.left) < a.rect.right.min(b.rect.right);
                    let overlap_y = a.rect.top.max(b.rect.top) < a.rect.bottom.min(b.rect.bottom);
                    assert!(
                        !(overlap_x && overlap_y),
                        "overlapping controls on page {:?}: {:?} ({:?}) vs {:?} ({:?})",
                        page, a.action, a.rect, b.action, b.rect
                    );
                }
            }
        }
        unsafe {
            let _ = ReleaseDC(win.hwnd, dc);
        }
    }
}
