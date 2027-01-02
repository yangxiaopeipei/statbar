use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT;
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, DeleteObject, GetTextMetricsW, InvalidateRect, SelectObject, DEFAULT_CHARSET,
    HDC, HFONT, HGDIOBJ, LOGFONTW, TEXTMETRICW,
};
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
use crate::theme::{selected_colors, hex_color, hex_with_alpha, is_light, palette_with_scheme, Palette, BLUE, MINT, PURPLE, SCHEMES};
use crate::ui::fonts::{enumerate_system_fonts, FontChoice};
use crate::ui::button::{self, ButtonStyle};
use crate::ui::meter::{
    draw_band_cell_with_style, draw_strip_sample, draw_strip_item, gauge_cell_width, CellContent,
    StripItem,
};
use crate::ui::section::{self, Edge, SECTION_GAP, SECTION_HEADER_H};
use crate::ui::{to_wide, Graphics};
use crate::update::{format_bytes, UpdateModule, UpdateState};
use crate::weather::{City, WeatherModule};

pub const SOURCES_KEY: &str = "@sources";
pub const DEVICES_KEY: &str = "@devices";
const SOURCES_TITLE: &str = "AI 服务";
const DEVICES_TITLE: &str = "电池与外设";
const RAIL_W: f32 = 248.0;
const RAIL_ICON_X: f32 = 35.0;
const RAIL_TEXT_X: f32 = 53.0;
const HEADER_H: f32 = 52.0;
const ROW_H: f32 = 40.0;
const LIST_ROW_H: f32 = 36.0;
const CONTROL_GAP: f32 = 8.0;
const ACTION_W: f32 = 88.0;
const SHORT_ACTION_W: f32 = 64.0;
const TRAILING_CONTROL_W: f32 = 34.0;
// Seven 32 DIP swatches, with a 4 DIP gap between neighbors.
const CHOICE_WIDTH: f32 = 248.0;
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const ES_AUTOHSCROLL: u32 = 0x0080;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const EM_SETCUEBANNER: u32 = 0x1501;
const FONT_ROW_H: f32 = LIST_ROW_H;
const FONT_LIST_MAX_H: f32 = 7.0 * FONT_ROW_H;
mod alert_settings;
mod input;
mod popup_cards;
mod reorder;
mod service_settings;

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
    SetServiceInterval(u32),
    ToggleService(&'static str),
    ToggleCustomService(String),
    MoveService(String, String, bool),
    EditService(Option<String>),
    SaveService,
    CancelServiceEdit,
    RemoveService,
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
    CheckForUpdates,
    StartUpdate,
    CancelUpdate,
    OpenReleasePage,
    SkipUpdateVersion(String),
    ClearSkippedVersion,
    ToggleAutoCheckUpdates,
    ToggleIncludePrerelease,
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
    ServiceAddress,
    ServiceName,
    AlertValue(AlertKind, AlertField),
}

const ALERTS_KEY: &str = "@alerts";
const ALERTS_TITLE: &str = "通知与提醒";

struct StyleUndo {
    before: StyleSnapshot,
}

struct EditFont {
    family: String,
    height: i32,
    handle: HFONT,
    line_px: i32,
}

pub struct SettingsWindow {
    pub preview_height: Option<f32>,
    input: input::Interaction,
    pub hwnd: HWND,
    class_name: Vec<u16>,
    edit_hwnd: HWND,
    service_name_hwnd: HWND,
    edit_font: Option<EditFont>,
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
    reveal_selection_pending: bool,
    focus_edit_pending: bool,
    reveal_edit_pending: bool,
    reveal_focus_pending: bool,
    reveal_updates_pending: bool,
    pending_exit_confirm: bool,
    city_query: String,
    alias_drafts: HashMap<String, String>,
    service_edit: Option<service_settings::Draft>,
    alert_ai: bool,
    alert_edit: Option<alert_settings::Draft>,
    parked_alert_edits: HashMap<(AlertKind, AlertField), alert_settings::Draft>,
    parked_alert_group: [Option<(AlertKind, AlertField)>; 2],
    sort_rows: Vec<reorder::Row>,
    row_drag: Option<reorder::Drag>,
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
            service_name_hwnd: HWND::default(),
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
            preview_scroll_x: 0.0,
            preview_max_scroll: 0.0,
            preview_rect: None,
            reveal_selection_pending: true,
            focus_edit_pending: false,
            reveal_edit_pending: false,
            reveal_focus_pending: false,
            reveal_updates_pending: false,
            pending_exit_confirm: false,
            city_query: String::new(),
            alias_drafts: HashMap::new(),
            service_edit: None,
            alert_ai: false,
            alert_edit: None,
            parked_alert_edits: HashMap::new(),
            parked_alert_group: [None; 2],
            sort_rows: Vec::new(),
            row_drag: None,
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

    pub fn open_updates(&mut self, gfx: &Graphics, prefs: &Prefs) {
        self.open(None, gfx, prefs);
        self.reveal_updates_pending = true;
        self.invalidate();
    }

    fn select_page(&mut self, page: Option<String>, prefs: &Prefs) {
        self.service_edit = None;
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
        self.reveal_selection_pending = true;
        self.focus_edit_pending = false;
        self.reveal_edit_pending = false;
        self.reveal_focus_pending = false;
        self.reveal_updates_pending = false;
        self.pending_exit_confirm = false;
        self.feedback = None;
        self.style_feedback = None;
        self.row_drag = None;
        self.sort_rows.clear();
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
        self.service_edit = None;
        self.input = input::Interaction::default();
        self.active_slider = None;
        self.rail_drag_key = None;
        self.rail_dragging = false;
        self.rail_insert_y = None;
        self.row_drag = None;
        self.park_alert_edit();

        self.pending_exit_confirm = false;
        self.focus_edit_pending = false;
        self.reveal_edit_pending = false;
        self.reveal_focus_pending = false;
        self.reveal_updates_pending = false;
        self.hide_edit();
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn is_reordering(&self) -> bool {
        self.rail_dragging || self.row_drag.as_ref().is_some_and(|drag| drag.active)
    }

    pub fn step_reorder_autoscroll(&mut self) -> bool {
        if self.row_drag.as_ref().is_some_and(|drag| drag.active) {
            return self.step_row_autoscroll();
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
            // Windows can use either icon size on the taskbar, independently of the caption theme.
            let light_bg = crate::theme::system_taskbar_light();
            for (kind, metric) in [
                (ICON_SMALL, SM_CXSMICON),
                (ICON_BIG, SM_CXICON),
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
        line_px: i32,
        reset: bool,
    ) {
        if self.hwnd.0.is_null() {
            return;
        }
        let scale = (self.dpi / 96.0).max(1.0);
        let x = ((rect_dip.left + CONTROL_GAP) * scale).round() as i32;
        let right = ((rect_dip.right - CONTROL_GAP) * scale).round() as i32;
        let w = (right - x).max(24);
        let max_h = ((rect_dip.bottom - rect_dip.top - 4.0) * scale).floor() as i32;
        let h = line_px.clamp(1, max_h.max(1));
        let y = (((rect_dip.top + rect_dip.bottom) * scale - h as f32) * 0.5).round() as i32;

        let is_name = purpose == EditPurpose::ServiceName;
        let mut hwnd = if is_name { self.service_name_hwnd } else { self.edit_hwnd };
        let created = hwnd.0.is_null();
        if created {
            let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
            let cls = to_wide("EDIT");
            let id = if is_name { 9002 } else { 9001 };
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
                    HMENU(id as *mut std::ffi::c_void),
                    hinst,
                    None,
                )
            } {
                hwnd = eh;
                if is_name { self.service_name_hwnd = eh; } else { self.edit_hwnd = eh; }
                if let Some(font) = &self.edit_font {
                    unsafe { SendMessageW(eh, WM_SETFONT, WPARAM(font.handle.0 as usize), LPARAM(1)); }
                }
            }
        }
        if !hwnd.0.is_null() {
            if created || reset {
                let text = if is_name {
                    self.service_edit.as_ref().map_or("", |draft| draft.name.as_str())
                } else {
                    initial_text
                };
                let wtxt = to_wide(text);
                let cue = match purpose {
                    EditPurpose::FontSearch => "输入中英文名搜索字体…",
                    EditPurpose::CitySearch => "输入城市名或拼音，如 厦门 / Shanghai",
                    EditPurpose::PowerAlias => "建议 3 个汉字或 6 个字母，留空恢复默认",
                    EditPurpose::ServiceAddress => "例如 example.com",
                    EditPurpose::ServiceName => "留空显示地址",
                    EditPurpose::AlertValue(..) | EditPurpose::None => "",
                };
                let wcue = to_wide(cue);
                let limit: usize = match purpose {
                    EditPurpose::PowerAlias => 16,
                    EditPurpose::CitySearch => 64,
                    EditPurpose::FontSearch => 64,
                    EditPurpose::ServiceAddress => crate::config::SERVICE_URL_MAX + 1,
                    EditPurpose::ServiceName => crate::config::SERVICE_NAME_MAX * 2 + 1,
                    EditPurpose::AlertValue(..) => 32,
                    EditPurpose::None => 0,
                };
                unsafe {
                    SendMessageW(
                        hwnd,
                        EM_SETLIMITTEXT,
                        windows::Win32::Foundation::WPARAM(limit),
                        windows::Win32::Foundation::LPARAM(0),
                    );
                    SendMessageW(
                        hwnd,
                        EM_SETCUEBANNER,
                        windows::Win32::Foundation::WPARAM(1),
                        windows::Win32::Foundation::LPARAM(wcue.as_ptr() as isize),
                    );
                    let _ = SetWindowTextW(hwnd, PCWSTR(wtxt.as_ptr()));
                }
            }
            unsafe {
                let _ = MoveWindow(hwnd, x, y, w, h, true);
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = InvalidateRect(hwnd, None, true);
                if self.focus_edit_pending && is_name == (self.input.focus == Some(input::Target::ServiceName)) {
                    self.focus_edit_pending = false;
                    self.input.focus = Some(if is_name { input::Target::ServiceName } else { input::Target::Edit });
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd);
                    self.invalidate();
                }
            }
        }
    }

    fn sync_edit_font(&mut self, hdc: HDC, family: Option<&str>, size: f32) -> i32 {
        let name = family.filter(|s| !s.trim().is_empty()).unwrap_or("Segoe UI Variable Text");
        let height = -(size * self.dpi / 96.0).round() as i32;
        if let Some(font) = &self.edit_font {
            if font.family == name && font.height == height { return font.line_px; }
        }
        let mut lf = LOGFONTW { lfHeight: height, lfWeight: 400, lfCharSet: DEFAULT_CHARSET, ..Default::default() };
        for (dst, unit) in lf.lfFaceName.iter_mut().take(31).zip(name.encode_utf16()) {
            *dst = unit;
        }
        unsafe {
            let handle = CreateFontIndirectW(&lf);
            let fallback = (-height as f32 * 1.4).ceil() as i32;
            if handle.0.is_null() {
                return self.edit_font.as_ref().map_or(fallback, |font| font.line_px);
            }
            // A single-line EDIT positions text from the top. Center its actual GDI line box.
            let previous = SelectObject(hdc, HGDIOBJ(handle.0));
            let mut metrics = TEXTMETRICW::default();
            let line_px = if previous.0.is_null() {
                fallback
            } else {
                let measured = GetTextMetricsW(hdc, &mut metrics).as_bool();
                SelectObject(hdc, previous);
                if measured { metrics.tmHeight } else { fallback }
            };
            for hwnd in [self.edit_hwnd, self.service_name_hwnd] {
                if !hwnd.0.is_null() {
                    SendMessageW(hwnd, WM_SETFONT, WPARAM(handle.0 as usize), LPARAM(1));
                }
            }
            let font = EditFont { family: name.to_owned(), height, handle, line_px };
            if let Some(old) = self.edit_font.replace(font) {
                let _ = DeleteObject(HGDIOBJ(old.handle.0));
            }
            line_px
        }
    }

    fn hide_edit(&mut self) {
        for hwnd in [self.edit_hwnd, self.service_name_hwnd] {
            if hwnd.0.is_null() { continue; }
            unsafe {
                if windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() == hwnd {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(self.hwnd);
                }
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        self.edit_purpose = EditPurpose::None;
        self.input.edit_rect = None;
        self.input.service_name_rect = None;
    }

    pub fn read_edit_text(&self) -> String {
        Self::control_text(self.edit_hwnd)
    }

    fn control_text(hwnd: HWND) -> String {
        if hwnd.0.is_null() {
            return String::new();
        }
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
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
            EditPurpose::ServiceAddress | EditPurpose::ServiceName => {
                if let Some(draft) = &mut self.service_edit {
                    draft.text = text;
                    draft.name = Self::control_text(self.service_name_hwnd);
                    draft.error = None;
                    self.invalidate();
                }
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
                    (self.preview_scroll_x + step).clamp(0.0, self.preview_max_scroll);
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
        for (rect, target, hwnd) in [
            (self.input.edit_rect, input::Target::Edit, self.edit_hwnd),
            (self.input.service_name_rect, input::Target::ServiceName, self.service_name_hwnd),
        ] {
            if rect.is_some_and(|r| inside(r, x, y)) && !hwnd.0.is_null() {
                self.input.focus = Some(target);
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd);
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

        if self.start_row_drag(x, y) {
            return false;
        }

        if let Some(row) = self.rail_rows.iter().find(|r| inside(r.rect, x, y)) {
            self.rail_drag_key = Some(row.key.clone());
            self.rail_drag_start_y = y;
            self.rail_dragging = false;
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
        if self.input.hover.is_none() || hovered(self.input.hover) != hovered(next) || tipped(self.input.hover) != tipped(next) {
            self.invalidate();
        }
        self.input.hover = next;
        if let Some(ref sl) = self.active_slider {
            apply_slider_value(sl, x, prefs);
            return true;
        }
        if let Some(drag) = &mut self.row_drag {
            drag.pointer = (x, y);
            drag.active |= (y - drag.start_y).abs() >= 6.0;
            if drag.active { self.input.hover = None; }
            self.invalidate();
        }
        if self.rail_drag_key.is_some() {
            self.rail_drag_last_y = y;
            if !self.rail_dragging && (y - self.rail_drag_start_y).abs() >= 6.0 {
                self.rail_dragging = true;
                self.input.pressed = None;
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
            self.input.pressed = None;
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

        if let Some(drag) = self.row_drag.take() {
            return (false, drag.action(&self.sort_rows, x, y, self.body_view_rect));
        }

        let action = self.input.pressed.take().filter(|down| {
            inside(down.rect, x, y) && self.hits.iter().rev().find(|h| inside(h.rect, x, y))
                .is_some_and(|h| h.action == down.action)
        });
        (false, action.map(|hit| hit.action))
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
            && (0.0..RAIL_W).contains(&x)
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
        update: &mut UpdateModule,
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
            SettingsAction::SetServiceInterval(secs) => {
                if secs != prefs.service_interval_secs && crate::config::SERVICE_INTERVALS.contains(&secs) {
                    strip_dirty = self.commit_setting(prefs, |p| p.service_interval_secs = secs);
                }
            }
            SettingsAction::ToggleService(id) => {
                strip_dirty = self.commit_setting(prefs, |p| p.toggle_service(id));
            }
            SettingsAction::ToggleCustomService(url) => {
                if let Some(i) = prefs.custom_services.iter().position(|s| s.url == url) {
                    strip_dirty = self.commit_setting(prefs, |p| {
                        let service = &mut p.custom_services[i];
                        service.enabled = !service.enabled;
                    });
                }
            }
            SettingsAction::MoveService(key, target, after) => {
                if self.service_edit.is_none() {
                    match prefs.update_and_save(|p| p.move_service(&key, &target, after)) {
                        Ok(moved) => {
                            strip_dirty = moved;
                            self.reveal_focus_pending = moved && self.input.focus.is_some();
                        }
                        Err(e) => self.save_error = Some(e.to_string()),
                    }
                }
            }
            SettingsAction::EditService(url) => self.begin_service_edit(url, prefs),
            SettingsAction::SaveService => strip_dirty = self.save_service(prefs),
            SettingsAction::CancelServiceEdit => self.cancel_service_edit(),
            SettingsAction::RemoveService => strip_dirty = self.remove_service(prefs),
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
                if scheme != prefs.color_scheme && SCHEMES.iter().any(|s| s.id == scheme) {
                    strip_dirty = self.commit_setting(prefs, |prefs| prefs.color_scheme = scheme);
                }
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
                    self.save_error = Some("无法修改开机自启，请检查系统权限或安全软件是否拦截。".into());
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
                        "已恢复此项默认样式，监测设置不变。".into()
                    }
                    Ok(false) => "此项已是默认样式，无需还原。".into(),
                    Err(e) => format!("恢复样式失败，已保留原设置：{e}"),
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
                        if reset { format!("已恢复 {count} 项的默认样式。") }
                        else { format!("已将样式应用到 {count} 项。") }
                    }
                    Err(e) => format!("保存失败，已保留原设置：{e}"),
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
                            format!("已撤销上次修改，恢复 {count} 项。")
                        }
                        Err(e) => format!("撤销失败，已保留原设置，可重试：{e}"),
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
            SettingsAction::CheckForUpdates => {
                update.check_now(host_hwnd, prefs, true);
            }
            SettingsAction::StartUpdate => {
                update.start_download(host_hwnd);
            }
            SettingsAction::CancelUpdate => {
                update.cancel_download();
            }
            SettingsAction::OpenReleasePage => {
                if !crate::update::open_release_page(update.release_page_url()) {
                    self.save_error = Some("无法打开浏览器，请手动访问发布页下载。".into());
                }
            }
            SettingsAction::SkipUpdateVersion(ver) => {
                self.commit_setting(prefs, |p| p.skipped_version = Some(ver));
            }
            SettingsAction::ClearSkippedVersion => {
                self.commit_setting(prefs, |p| p.skipped_version = None);
            }
            SettingsAction::ToggleAutoCheckUpdates => {
                self.commit_setting(prefs, |p| p.auto_check_updates = !p.auto_check_updates);
            }
            SettingsAction::ToggleIncludePrerelease => {
                if self.commit_setting(prefs, |p| p.include_prerelease = !p.include_prerelease) {
                    update.on_channel_changed(host_hwnd, prefs);
                }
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
                self.preview_scroll_x = (self.preview_scroll_x + dir as f32 * 120.0)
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

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        hdc: HDC,
        gfx: &Graphics,
        all_items: &[StripItem],
        prefs: &Prefs,
        weather: &WeatherModule,
        ai: &AiModule,
        power: &crate::power::PowerModule,
        update: &UpdateModule,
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

        let ui_light = is_light(prefs.theme_mode);
        let high_contrast = crate::theme::system_high_contrast();
        let pal = if high_contrast {
            palette_with_scheme(prefs.theme_mode, prefs.color_scheme)
        } else {
            crate::theme::scheme(prefs.color_scheme).settings_palette(ui_light)
        };
        let light = crate::theme::system_taskbar_light();
        let preview_height = self.preview_height.unwrap_or(42.0);
        let mut desired_edit: Option<(EditPurpose, D2D_RECT_F, String)> = None;

        let mut hits = Vec::new();
        let mut sliders = Vec::new();
        let mut rail_rows = Vec::new();
        let mut sort_rows = Vec::new();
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
        let mut preview_eff = 0.0;
        let mut update_section_rect: Option<D2D_RECT_F> = None;

        let selected = self.selected.clone();
        let selected_index = selected.as_deref().and_then(|key| all_items.iter().position(|item| item.key == key));
        let sel_item = selected_index.map(|i| &all_items[i]);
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
        let reveal_selection = std::mem::take(&mut self.reveal_selection_pending);
        let preview_scroll_x = (!reveal_selection).then_some(self.preview_scroll_x);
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
            fill_rect(g, D2D_RECT_F { left: 0.0, top: 0.0, right: w, bottom: h }, hex_color(pal.card));
            fill_rect(g, D2D_RECT_F { left: 0.0, top: 0.0, right: RAIL_W, bottom: h }, hex_color(pal.rail));
            fill_rect(g, D2D_RECT_F { left: RAIL_W, top: 0.0, right: RAIL_W + 1.0, bottom: h }, hex_color(pal.line));

            // Brand header aligned horizontally with the rail icon grid and vertically with the right header
            let brand_emblem_rect = D2D_RECT_F { left: RAIL_ICON_X - 12.0, top: 14.0, right: RAIL_ICON_X + 12.0, bottom: 38.0 };
            draw_brand_emblem(g, ui_light, brand_emblem_rect);
            draw_text_line(
                g,
                family,
                "StatBar",
                16.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F { left: RAIL_TEXT_X, top: 11.0, right: RAIL_W - 76.0, bottom: 41.0 },
                hex_color(pal.ink),
            );
            let ver_text = concat!("v", env!("CARGO_PKG_VERSION"));
            let ver_w = (text_width(g, family, ver_text, 10.5, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 14.0).clamp(40.0, 60.0);
            let version_rect = D2D_RECT_F { left: RAIL_W - 16.0 - ver_w, top: 17.0, right: RAIL_W - 16.0, bottom: 35.0 };
            draw_text_line(
                g,
                family,
                ver_text,
                10.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
                version_rect,
                hex_color(pal.muted),
            );
            if update.unskipped_available(prefs).is_some() {
                let dot = D2D_RECT_F {
                    left: version_rect.right + 2.0,
                    top: version_rect.top - 1.5,
                    right: version_rect.right + 8.5,
                    bottom: version_rect.top + 5.0,
                };
                fill_round(g, dot, 3.25, hex_color(pal.warning));
            }

            // At short/high-DPI sizes, scroll categories, indicators and footer together below the brand.
            // At normal sizes, retain the fixed categories/footer and scroll only the indicators.
            let categories = [
                (None, Icon::General, "通用设置"),
                (Some(SOURCES_KEY), Icon::AiService, SOURCES_TITLE),
                (Some(DEVICES_KEY), Icon::Devices, DEVICES_TITLE),
                (Some(ALERTS_KEY), Icon::Notifications, ALERTS_TITLE),
            ];
            let row_h = 38.0;
            let list_start = HEADER_H + categories.len() as f32 * row_h + SECTION_GAP + SECTION_HEADER_H + 4.0;
            let footer_h = 66.0;
            let list_height = h - list_start - footer_h;
            let compact = list_height < 2.0 * row_h;
            let total_rail_h = all_items.len() as f32 * row_h;
            let rail_end = if compact { list_start + total_rail_h + footer_h } else { h };
            let rail_view_rect = D2D_RECT_F { left: 0.0, top: HEADER_H, right: RAIL_W, bottom: h.max(HEADER_H) };
            rail_max = (total_rail_h - list_height).max(0.0);
            let mut rail_scroll_y = rail_scroll_y.min(rail_max);
            // A page opened from the popup or preview can have a selection outside the rail.
            if reveal_selection {
                if let Some(index) = selected_index {
                    let top = list_start + index as f32 * row_h;
                    let row = D2D_RECT_F { top, bottom: top + row_h, ..rail_view_rect };
                    let view = if compact { rail_view_rect } else {
                        D2D_RECT_F { top: list_start, bottom: h - footer_h, ..rail_view_rect }
                    };
                    rail_scroll_y = input::reveal_scroll(rail_scroll_y, 0.0, rail_max, row, view);
                } else if compact {
                    rail_scroll_y = 0.0;
                }
            }
            painted_rail_scroll = rail_scroll_y;
            let offset = if compact { rail_scroll_y } else { 0.0 };
            unsafe { g.dc_target.PushAxisAlignedClip(&rail_view_rect, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE); }

            let is_alerts = selected.as_deref() == Some(ALERTS_KEY);
            for (index, (key, icon, title)) in categories.into_iter().enumerate() {
                let top = HEADER_H + index as f32 * row_h - offset;
                let rect = D2D_RECT_F { left: 10.0, top, right: RAIL_W - 10.0, bottom: top + 34.0 };
                draw_rail_cat(g, family, &pal, rect, icon, title, selected.as_deref() == key);
                add_rail_control(rect, SettingsAction::SelectPage(key.map(str::to_owned)), compact,
                    rail_view_rect, &mut all_rail_focus, &mut hits);
            }

            let shown_cnt = all_items.iter().filter(|it| prefs.shown(&it.key)).count();
            let count = format!("{shown_cnt}/{}", all_items.len());
            let label = D2D_RECT_F {
                left: 16.0, top: list_start - offset - SECTION_HEADER_H - 4.0,
                right: RAIL_W - 16.0, bottom: list_start - offset - 4.0,
            };
            let count_w = text_width(g, family, &count, 11.0, DWRITE_FONT_WEIGHT_NORMAL) + 6.0;
            section_heading(g, family, &pal, "任务栏指标", label, label.left, label.right - count_w - 8.0);
            draw_text_line(g, family, &count, 11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING,
                D2D_RECT_F { left: label.right - count_w, ..label }, hex_color(pal.muted));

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
                let ry = list_top + idx as f32 * row_h + 2.0;
                let select_rect = D2D_RECT_F { left: 10.0, top: ry, right: RAIL_W - 58.0, bottom: ry + 34.0 };
                let tog_rect = toggle_rect(RAIL_W - 16.0, ry + 17.0);
                let toggle_hit = expand_y(tog_rect, 5.0);
                let reveal_clip = if compact { rail_view_rect } else { list_clip };
                all_rail_focus.push((select_rect, input::Target::Button(SettingsAction::SelectPage(Some(item.key.clone()))), Some(reveal_clip)));
                all_rail_focus.push((toggle_hit, input::Target::Button(SettingsAction::ToggleItem(item.key.clone())), Some(reveal_clip)));
                let Some(visible_row) = clip_rect(select_rect, list_clip) else { continue; };
                rail_rows.push(RailRowHit { rect: visible_row, key: item.key.clone() });
                hits.push(HitRegion { rect: visible_row, action: SettingsAction::SelectPage(Some(item.key.clone())) });
                let chosen = selected.as_deref() == Some(item.key.as_str());
                let shown = prefs.shown(&item.key);
                let icon = item_icon(&item.key, &item.title);
                let selected_fg = draw_rail_selection(g, &pal, select_rect, chosen);
                if self.rail_dragging && !chosen && !high_contrast
                    && self.rail_drag_key.as_deref() == Some(item.key.as_str())
                {
                    reorder::draw_source(g, &pal, select_rect);
                }
                let badge_hex = if chosen { selected_fg } else { pal.muted };
                reorder::draw_grip(g, badge_hex, select_rect);
                let icon_box = D2D_RECT_F {
                    left: RAIL_ICON_X - 12.0,
                    top: ry + 5.0,
                    right: RAIL_ICON_X + 12.0,
                    bottom: ry + 29.0,
                };
                draw_vector_icon(g, icon, 14.0, icon_box, hex_color(badge_hex));
                let caption = rail_item_caption(&item.key, &item.title);
                draw_text_line(
                    g,
                    family,
                    &caption,
                    13.0,
                    if chosen { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    D2D_RECT_F { left: RAIL_TEXT_X, right: select_rect.right - CONTROL_GAP, ..select_rect },
                    hex_color(if chosen { selected_fg } else if shown { pal.ink } else { pal.muted }),
                );

                // Toggle switch on right
                draw_settings_toggle(g, &pal, tog_rect, shown);
                if let Some(rect) = clip_rect(toggle_hit, list_clip) {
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
                "拖动指标可调整顺序",
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                D2D_RECT_F { left: 10.0, top: footer_end - 62.0, right: RAIL_W - 10.0, bottom: footer_end - 42.0 },
                hex_color(pal.dim),
            );
            let reset_ord = D2D_RECT_F { left: 48.0, top: footer_end - 38.0, right: RAIL_W - 48.0, bottom: footer_end - 8.0 };
            if prefs.item_order.is_empty() {
                button::text(g, family, &pal, reset_ord, "恢复默认顺序", ButtonStyle::Disabled);
            } else {
                button::text(g, family, &pal, reset_ord, "恢复默认顺序", ButtonStyle::Normal);
                add_rail_control(reset_ord, SettingsAction::ResetOrder, compact, rail_view_rect, &mut all_rail_focus, &mut hits);
            }
            if rail_max > 0.5 {
                let track = if compact { rail_view_rect } else { list_clip };
                if !self.rail_dragging {
                    fade_scroll_edges(g, track, pal.rail, rail_scroll_y, rail_max);
                }
                let vh = track.bottom - track.top;
                let thumb_h = (vh * vh / (vh + rail_max)).clamp(vh.min(24.0), vh);
                let thumb_y = track.top + rail_scroll_y / rail_max * (vh - thumb_h);
                fill_round(g, D2D_RECT_F { left: RAIL_W - 6.0, top: thumb_y, right: RAIL_W - 3.0, bottom: thumb_y + thumb_h }, 1.5, scroll_thumb_color(&pal));
            }
            unsafe { g.dc_target.PopAxisAlignedClip(); }

            // Keep the labels and controls within scanning distance on maximized windows.
            let mw = (w - RAIL_W - 40.0).clamp(0.0, 800.0);
            let mx = ((w + RAIL_W - mw) * 0.5).max(RAIL_W + 20.0);
            let is_sources = selected.as_deref() == Some(SOURCES_KEY);
            let is_devices = selected.as_deref() == Some(DEVICES_KEY);
            let is_pc_layout_only = selected.as_deref() == Some("power:pc") && sel_item.is_none();
            let has_taskbar_preview = !is_sources && !is_devices && !is_alerts && !is_pc_layout_only && !unavailable;
            let page_title = match selected.as_deref() {
                None => "通用设置",
                Some(SOURCES_KEY) => SOURCES_TITLE,
                Some(DEVICES_KEY) => DEVICES_TITLE,
                Some(ALERTS_KEY) => ALERTS_TITLE,
                Some(_) if is_pc_layout_only => crate::power::BATTERY_TITLE,
                Some(key) => self.selected_title.as_deref().unwrap_or_else(|| {
                    if key.starts_with("power:") { "外设电量" }
                    else if key.starts_with("ai:") { "AI 指标" } else { "指标设置" }
                }),
            };

            let detail = if is_sources {
                Some(("用量总览", "ai:@overview"))
            } else if is_devices {
                Some(("电量总览", "power:@all"))
            } else if is_pc_layout_only {
                Some(("查看详情", "power:pc"))
            } else {
                sel_item.map(|it| ("查看详情", it.key.as_str()))
            };
            let header = D2D_RECT_F { left: mx, top: 11.0, right: mx + mw, bottom: 41.0 };
            let mut left = header.left;
            let mut right = header.right;
            if let Some((label, key)) = detail {
                let label = if popup_cards::configurable(key) { "预览详情" } else { label };
                let width = (text_width(g, family, label, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 32.0).max(ACTION_W);
                let rect = D2D_RECT_F { left: right - width, ..header };
                button::text(g, family, &pal, rect, label, ButtonStyle::Link);
                hits.push(HitRegion { rect, action: SettingsAction::ViewDetail(key.into()) });
                right = rect.left - 8.0;
                if key.starts_with("ai:") {
                    let width = action_width(g, family, "AI 提醒");
                    let rect = D2D_RECT_F { right: left + width, ..header };
                    button::text(g, family, &pal, rect, "AI 提醒", ButtonStyle::Normal);
                    hits.push(HitRegion { rect, action: SettingsAction::OpenAiAlerts });
                    left = rect.right + 8.0;
                }
            } else if selected.is_none() {
                let width = action_width(g, family, ALERTS_TITLE);
                let rect = D2D_RECT_F { left: right - width, ..header };
                button::text(g, family, &pal, rect, ALERTS_TITLE, ButtonStyle::Normal);
                hits.push(HitRegion { rect, action: SettingsAction::SelectPage(Some(ALERTS_KEY.into())) });
                right = rect.left - 8.0;
            }

            let title_w = text_width(g, family, page_title, 16.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 4.0;
            let title_rect = section::centered(header, title_w, left, right);
            draw_text_line(g, family, page_title, 16.0, DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER, title_rect, hex_color(pal.ink));
            if title_w > right - left {
                tooltips.push((title_rect, page_title.to_owned()));
            }

            let mut body_top = HEADER_H;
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
            let show_undo = has_undo && has_taskbar_preview && mw > 120.0;
            if show_undo {
                let banner = D2D_RECT_F { left: mx, top: body_top - 4.0, right: mx + mw, bottom: body_top - 4.0 + ROW_H };
                let (selected_bg, selected_fg) = selected_colors(&pal);
                fill_round(g, banner, 7.0, hex_color(selected_bg));
                stroke_round(g, banner, 7.0, hex_color(pal.accent));
                let undo_w = action_width(g, family, "撤销批量修改");
                let undo_btn = button_rect(banner.right - CONTROL_GAP, banner.top + ROW_H * 0.5, undo_w);
                let msg = style_feedback.unwrap_or("已批量修改样式，可随时撤销");
                draw_text_line(
                    g, family, msg, 12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
                    D2D_RECT_F { left: banner.left + CONTROL_GAP, top: banner.top, right: undo_btn.left - CONTROL_GAP, bottom: banner.bottom },
                    hex_color(selected_fg),
                );
                button::text(g, family, &pal, undo_btn, "撤销批量修改", ButtonStyle::Normal);
                hits.push(HitRegion { rect: undo_btn, action: SettingsAction::UndoStyles });
                body_top = banner.bottom + SECTION_GAP;
            }

            // Leave room for focus rings on both sides of the scrollable body.
            let view_rect = D2D_RECT_F { left: mx, top: body_top, right: (mx + mw).min(w), bottom: (h - 14.0).max(body_top) };
            body_view_rect = view_rect;
            let paint_clip = D2D_RECT_F {
                left: (mx - 4.0).max(RAIL_W + 1.0),
                top: body_top,
                right: (mx + mw + 4.0).min(w - 10.0),
                bottom: view_rect.bottom,
            };
            unsafe {
                g.dc_target.PushAxisAlignedClip(
                    &paint_clip,
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
            }

            let fixed_hits = hits.len();
            let fixed_tooltips = tooltips.len();
            let mut cy = body_top + 2.0 - scroll_y;

            if let Some((_, key)) = detail {
                if key == "system:NET" {
                    cy = service_settings::draw(g, family, &pal, prefs, mx, mw, cy, view_rect,
                        self.service_edit.as_ref(), &mut hits, &mut tooltips, &mut desired_edit, &mut sort_rows);
                }
                cy = popup_cards::draw(g, family, &pal, prefs, key, mx, mw, cy,
                    &mut hits, &mut sort_rows, &mut tooltips);
                reorder::draw_indicator(g, &pal, &sort_rows, self.row_drag.as_ref(), view_rect);
            }

            if is_alerts {
                cy = alert_settings::draw(g, family, &pal, prefs, self.alert_ai, self.alert_edit.as_ref(),
                    mx, mw, cy, view_rect, feedback, &mut hits, &mut desired_edit);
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
                    style_feedback.filter(|_| !show_undo),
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
                    ("设备已离线", "设备重新连上并读到电量后可继续设置，已输入的简称会保留。")
                } else if key.starts_with("ai:") {
                    ("AI 数据暂不可用", "服务可能已关闭或暂无数据，恢复后会自动显示。")
                } else {
                    ("此项暂不可用", "数据恢复后会自动显示。")
                };
                let title = D2D_RECT_F { left: mx, top: cy, right: mx + mw, bottom: cy + 30.0 };
                draw_text_line(g, family, message, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_TEXT_ALIGNMENT_LEADING, title, hex_color(pal.warning));
                cy = title.bottom + wrapped_height(g, family, hint, 12.0, mw);
                draw_wrapped_text(g, family, hint, 12.0,
                    D2D_RECT_F { top: title.bottom, bottom: cy, ..title }, pal.muted);
            } else if selected.is_none() {
                let (next_y, f_rect, f_max, f_count, u_rect) = draw_general_settings_page(
                    g,
                    family,
                    &pal,
                    light,
                    prefs,
                    update,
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
                update_section_rect = Some(u_rect);
                if let Some(list) = f_rect.filter(|_| f_count != 0) {
                    all_body_focus.push((D2D_RECT_F { bottom: list.top + FONT_ROW_H, ..list }, input::Target::FontList));
                }
            }

            self.input.edit_rect = None;
            self.input.service_name_rect = None;
            if let Some((purpose, bounds, _)) = &desired_edit {
                let (primary, name) = if *purpose == EditPurpose::ServiceAddress {
                    let (address, name) = service_settings::fields(*bounds);
                    (address, Some(name))
                } else {
                    (*bounds, None)
                };
                let visible = rect_fits(*bounds, view_rect);
                for (rect, target) in [(Some(primary), input::Target::Edit), (name, input::Target::ServiceName)] {
                    let Some(rect) = rect else { continue };
                    all_body_focus.push((rect, target.clone()));
                    if !visible { continue; }
                    fill_round(g, rect, button::radius(), hex_color(pal.input));
                    if self.input.focus.as_ref() != Some(&target) {
                        stroke_round(g, rect, button::radius(), hex_color(pal.input_border));
                    }
                }
                if visible {
                    self.input.edit_rect = Some(primary);
                    self.input.service_name_rect = name;
                }
            }
            let edit_visible = self.input.edit_rect.is_some();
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
                    // Preserve both sides of the switch hit area so its feedback stays centered.
                    hit.rect = clip_rect(hit.rect, paint_clip).unwrap_or_default();
                }
            }
            for (r, _) in &mut tooltips[fixed_tooltips..] {
                *r = clip_rect(*r, view_rect).unwrap_or_default();
            }
            tooltips.retain(|(r, _)| r.top < r.bottom && r.left < r.right);
            hits.retain(|hit| hit.rect.top < hit.rect.bottom && hit.rect.left < hit.rect.right);
            sliders.retain(|s| rect_fits(expand_y(s.track_rect, 8.0), view_rect));
            let total_h = (cy + scroll_y) - body_top + SECTION_GAP;
            content_max_scroll = (total_h - (view_rect.bottom - view_rect.top)).max(0.0);

            unsafe {
                g.dc_target.PopAxisAlignedClip();
            }
            fade_scroll_edges(g, paint_clip, pal.card, scroll_y, content_max_scroll);

            // Subtle scroll indicator on right edge
            if content_max_scroll > 1.0 && view_rect.bottom > view_rect.top {
                let vh = view_rect.bottom - view_rect.top;
                let thumb_h = (vh * vh / total_h).clamp(vh.min(28.0), vh);
                let thumb_y = view_rect.top + (scroll_y.min(content_max_scroll) / content_max_scroll) * (vh - thumb_h);
                fill_round(
                    g,
                    D2D_RECT_F {
                        left: w - 8.0,
                        top: thumb_y,
                        right: w - 5.0,
                        bottom: thumb_y + thumb_h,
                    },
                    1.5,
                    scroll_thumb_color(&pal),
                );
            }
            self.input.draw(g, &pal, &hits, &sliders, &all_rail_focus);
            let tooltip = if let Some((hx, hy)) = hover_pt {
                tooltips.iter().rev().find(|(r, _)| inside(*r, hx, hy))
            } else {
                self.input.focused_button(&hits, &all_rail_focus)
                    .and_then(|rect| tooltips.iter().find(|(r, _)| *r == rect))
            };
            if let Some((tr, tip)) = tooltip {
                let tw = (text_width(g, family, tip, 11.5, DWRITE_FONT_WEIGHT_NORMAL) + 18.0).min(mw);
                let th = (wrapped_height(g, family, tip, 11.5, tw - 16.0) + 8.0).min((h - 16.0).max(0.0));
                let tx = ((tr.left + tr.right - tw) * 0.5).clamp(mx, mx + (mw - tw).max(0.0));
                let above = tr.top - th - 6.0;
                let ty = if above >= 8.0 { above } else { (tr.bottom + 6.0).min(h - th - 8.0) };
                let pill = D2D_RECT_F { left: tx, top: ty, right: tx + tw, bottom: ty + th };
                fill_round(g, pill, button::radius(), hex_color(pal.card));
                stroke_round(g, pill, button::radius(), hex_color(pal.shell_border));
                draw_wrapped_text(g, family, tip, 11.5,
                    D2D_RECT_F { left: pill.left + 8.0, right: pill.right - 8.0, ..pill }, pal.ink);
            }
        });

        self.hits = hits;
        self.sliders = sliders;
        self.rail_rows = rail_rows;
        self.sort_rows = sort_rows;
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
        self.rail_scroll_y = painted_rail_scroll;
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
            if let Some((_, rect, _)) = &desired_edit {
                let before = self.scroll_y;
                let extra = if let Some(draft) = &self.service_edit {
                    draft.extra_height(gfx, prefs.typeface.as_deref(), rect.right - rect.left) + CONTROL_GAP
                } else if let Some(draft) = &self.alert_edit {
                    draft.extra_height(gfx, prefs.typeface.as_deref(), self.body_view_rect.right - self.body_view_rect.left)
                } else if self.font_dropdown_open { FONT_ROW_H + CONTROL_GAP } else { 0.0 };
                let top = if self.service_edit.is_some() { rect.top - service_settings::FIELD_LABEL_H } else { rect.top };
                self.reveal_body_rect(D2D_RECT_F { top, bottom: rect.bottom + extra, ..*rect });
                self.focus_edit_pending = true;
                if self.scroll_y != before { self.invalidate(); }
            }
        }

        if std::mem::take(&mut self.reveal_updates_pending) {
            if let Some(rect) = update_section_rect {
                let before = self.scroll_y;
                let max_h = (self.body_view_rect.bottom - self.body_view_rect.top - 8.0).max(80.0);
                let target = D2D_RECT_F {
                    bottom: rect.bottom.min(rect.top + max_h),
                    ..rect
                };
                self.reveal_body_rect(target);
                if (self.scroll_y - before).abs() > 0.5 {
                    self.invalidate();
                }
            }
        }

        // Move native controls only after the D2D paint and any scroll adjustment.
        if let (Some((purpose, _, init_text)), Some(rect)) =
            (desired_edit.filter(|_| self.scroll_y == scroll_y), self.input.edit_rect)
        {
            let font_dip = gfx.ui_size(13.0, rect.bottom - rect.top);
            let line_px = self.sync_edit_font(hdc, prefs.typeface.as_deref(), font_dip);
            let reset = self.edit_purpose != purpose;
            self.edit_purpose = purpose;
            self.ensure_edit(purpose, rect, &init_text, line_px, reset);
            if let Some(name_rect) = self.input.service_name_rect {
                self.ensure_edit(EditPurpose::ServiceName, name_rect, "", line_px, reset);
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
                if let Some(font) = self.edit_font.take() {
                    let _ = DeleteObject(HGDIOBJ(font.handle.0));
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

fn fade_scroll_edges(g: &Graphics, view: D2D_RECT_F, surface: &str, scroll: f32, max: f32) {
    let depth = ((view.bottom - view.top) * 0.1).min(12.0);
    if scroll > 1.0 {
        section::fade(g, D2D_RECT_F { bottom: view.top + depth, ..view }, surface, Edge::Top);
    }
    if max - scroll > 1.0 {
        section::fade(g, D2D_RECT_F { top: view.bottom - depth, ..view }, surface, Edge::Bottom);
    }
}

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
    preview_scroll_x: Option<f32>,
    hits: &mut Vec<HitRegion>,
) -> (f32, D2D_RECT_F, f32, f32) {
    let pad_y = 4.0;
    let title_rect = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + SECTION_HEADER_H };
    let top = title_rect.bottom + 4.0;
    let preview_rect = D2D_RECT_F { left: x, top, right: x + w, bottom: top + bar_h + pad_y * 2.0 };
    let bar_pal = palette_with_scheme(if light { 1 } else { 2 }, prefs.color_scheme);
    fill_round(g, preview_rect, button::radius(), hex_color(bar_pal.preview_bg));
    if crate::theme::system_high_contrast() {
        stroke_round(g, preview_rect, 0.0, hex_color(pal.input_border));
    }
    let clip = D2D_RECT_F { left: preview_rect.left + 4.0, right: preview_rect.right - 4.0, ..preview_rect };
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
    let avail = (clip.right - clip.left - 6.0).max(1.0);
    let max_scroll = (total_w - avail).max(0.0);
    let eff_offset = preview_scroll_x
        .unwrap_or_else(|| preview_offset(selected_cell, avail))
        .clamp(0.0, max_scroll);

    let mut header_right = preview_rect.right;
    if max_scroll > 0.5 {
        let btn_w = 24.0;
        let next_btn = D2D_RECT_F { left: title_rect.right - btn_w, ..title_rect };
        let prev_btn = D2D_RECT_F { left: next_btn.left - 4.0 - btn_w, top: next_btn.top, right: next_btn.left - 4.0, bottom: next_btn.bottom };
        for (rect, icon, dir, enabled) in [
            (prev_btn, Icon::ChevronLeft, -1, eff_offset > 0.5),
            (next_btn, Icon::ChevronRight, 1, eff_offset + 0.5 < max_scroll),
        ] {
            button::icon(g, pal, rect, icon, if enabled { ButtonStyle::Normal } else { ButtonStyle::Disabled });
            if enabled {
                hits.push(HitRegion { rect, action: SettingsAction::ScrollPreview(dir) });
            }
        }
        header_right = prev_btn.left - 8.0;
    }

    let hidden = selected.is_some_and(|key| !prefs.shown(key));
    let hint = if hidden { "此项已隐藏" } else { "点击指标可设置" };
    let hint_w = text_width(g, family, hint, 11.5, DWRITE_FONT_WEIGHT_NORMAL) + 4.0;
    let mut header_left = x;
    if hidden || (!cells.is_empty() && header_right - x > hint_w + 140.0) {
        draw_text_line(g, family, hint, 11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F { right: x + hint_w, ..title_rect }, hex_color(if hidden { pal.warning } else { pal.muted }));
        header_left += hint_w + 8.0;
    }
    section_heading(g, family, pal, title, title_rect, header_left, header_right);
    if cells.is_empty() {
        draw_text_line(g, family, "在左侧打开指标开关即可预览", 12.0, DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_CENTER, preview_rect, hex_color(bar_pal.muted));
    }

    let start = clip.left + 3.0 - eff_offset;
    unsafe {
        g.dc_target.PushAxisAlignedClip(&clip, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    let cell_top = preview_rect.top + pad_y;
    let mut left_pad = 2.0;
    for (item, pos, width, chosen) in cells {
        let px = start + pos;
        // Extend the hit area into the gap without shifting the preview.
        let right_pad = (prefs.gap_after(&item.key) as f32 * 0.5 - 1.0).clamp(0.0, 2.0);
        let cell = D2D_RECT_F { left: px - left_pad, top: cell_top, right: px + width + right_pad, bottom: cell_top + bar_h };
        left_pad = right_pad;
        if let Some(rect) = clip_rect(cell, clip) {
            draw_strip_item(g, item, prefs, px, cell_top, width, bar_h, light, false, chosen, 0.0);
            if px < clip.left {
                let right = rect.right.min(clip.left + 24.0);
                section::fade(g, D2D_RECT_F { right, ..rect }, bar_pal.preview_bg, Edge::Left);
            }
            if px + width > clip.right {
                let left = rect.left.max(clip.right - 24.0);
                section::fade(g, D2D_RECT_F { left, ..rect }, bar_pal.preview_bg, Edge::Right);
            }
            hits.push(HitRegion { rect, action: SettingsAction::SelectPage(Some(item.key.clone())) });
        }
    }
    unsafe { g.dc_target.PopAxisAlignedClip(); }
    (preview_rect.bottom + SECTION_GAP, preview_rect, max_scroll, eff_offset)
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
    update: &UpdateModule,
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
) -> (f32, Option<D2D_RECT_F>, f32, usize, D2D_RECT_F) {
    y = section_label(g, family, pal, "外观与启动", x, y, w);
    y = draw_choice_setting(
        g, family, pal, "界面主题", &["跟随系统", "浅色", "深色"], prefs.theme_mode as usize,
        x, y, w, hits, |i| SettingsAction::SetTheme(i as i32),
    );
    y = draw_scheme_picker(g, family, pal, prefs, x, y, w, hits);
    y = draw_choice_setting(
        g, family, pal, "任务栏图形底色", &["经典黑底", "柔和浅底"], usize::from(!prefs.dark_gauge_track),
        x, y, w, hits, |i| SettingsAction::SetDarkGaugeTrack(i == 0),
    );
    y = draw_choice_setting(
        g, family, pal, "显示位置", &["主任务栏", "副屏任务栏"], prefs.taskbar_target.clamp(0, 1) as usize,
        x, y, w, hits, |i| SettingsAction::SetTaskbarTarget(i as i32),
    );
    draw_toggle_setting(g, family, pal, "开机自动启动", starts_on_login(),
        x, y, w, hits, SettingsAction::ToggleLogin);
    let iv_idx = match prefs.interval { 1 => 0, 5 => 2, _ => 1 };
    y = draw_choice_setting(
        g, family, pal, "刷新间隔", &["1 秒", "2 秒", "5 秒"], iv_idx,
        x, y + ROW_H, w, hits, |i| SettingsAction::SetInterval([1, 2, 5][i]),
    );

    // Font section with bounded scrollable list
    y = section_label(g, family, pal, "字体", x, y + SECTION_GAP, w);
    let filtered = if dropdown_open { matching_fonts(fonts, font_query) } else { Vec::new() };
    let show_default_row = dropdown_open && font_query.trim().is_empty();
    let total_rows = usize::from(show_default_row) + filtered.len();
    let list_content_h = total_rows.max(1) as f32 * FONT_ROW_H;
    let list_overhead = button::HEIGHT + 3.0 * CONTROL_GAP;
    let max_list_rows = ((viewport.bottom - viewport.top - list_overhead - 4.0) / FONT_ROW_H).floor().max(1.0);
    let list_h = if dropdown_open {
        list_content_h.min(FONT_LIST_MAX_H).min(max_list_rows * FONT_ROW_H)
    } else { 0.0 };
    let font_max_scroll = if dropdown_open { (list_content_h - list_h).max(0.0) } else { 0.0 };
    let mut font_list_rect = None;
    let (group, mut next_y) = choice_row(g, family, pal, "全局字体", x, y, w, CHOICE_WIDTH);
    let reset_font = D2D_RECT_F { left: group.right - TRAILING_CONTROL_W, ..group };
    let chosen_label = prefs
        .typeface
        .as_deref()
        .and_then(|k| fonts.iter().find(|f| f.key == k).map(|f| f.display.as_str()))
        .unwrap_or("系统默认");
    let picker_rect = D2D_RECT_F { right: reset_font.left - CONTROL_GAP, ..group };
    let picker_fg = button::face(g, pal, picker_rect, ButtonStyle::choice(dropdown_open));
    draw_text_line(
        g, family, chosen_label, 13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F { left: picker_rect.left + 10.0, right: picker_rect.right - 26.0, ..picker_rect },
        hex_color(picker_fg),
    );
    draw_vector_icon(
        g, if dropdown_open { Icon::ChevronUp } else { Icon::ChevronDown }, 12.0,
        D2D_RECT_F { left: picker_rect.right - 24.0, right: picker_rect.right - 4.0, ..picker_rect },
        hex_color(picker_fg),
    );
    hits.push(HitRegion { rect: picker_rect, action: SettingsAction::ToggleFontDropdown });

    let font_modified = prefs.typeface.is_some();
    draw_reset_button(g, pal, reset_font, font_modified, tooltips);
    if font_modified {
        hits.push(HitRegion { rect: reset_font, action: SettingsAction::ChooseFont(None) });
    }

    if dropdown_open {
        let top = group.bottom + CONTROL_GAP;
        let box_rect = D2D_RECT_F { left: x, top, right: x + w, bottom: top + list_overhead + list_h };
        next_y = box_rect.bottom + CONTROL_GAP - (ROW_H - button::HEIGHT) * 0.5;
        fill_round(g, box_rect, button::radius(), hex_color(pal.input));
        stroke_round(g, box_rect, button::radius(), hex_color(pal.shell_border));
        let count_lbl = format!("共 {} 款", total_rows);
        let count_width = text_width(g, family, &count_lbl, 11.5, DWRITE_FONT_WEIGHT_NORMAL).max(68.0);
        let count = button_rect(box_rect.right - CONTROL_GAP, top + CONTROL_GAP + button::HEIGHT * 0.5, count_width);
        let search = D2D_RECT_F { left: x + CONTROL_GAP, right: count.left - CONTROL_GAP, ..count };
        *desired_edit = Some((EditPurpose::FontSearch, search, font_query.to_string()));
        draw_text_line(g, family, &count_lbl, 11.5, DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_TRAILING, count, hex_color(pal.muted));
        let list_rect = D2D_RECT_F {
            left: box_rect.left + 4.0,
            top: search.bottom + CONTROL_GAP,
            right: box_rect.right - 4.0,
            bottom: box_rect.bottom - CONTROL_GAP,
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
            let mut draw_font_row = |idx: usize, key: Option<&str>, display: &str, preview_txt: &str, is_sel: bool| {
                let fy = list_rect.top + idx as f32 * FONT_ROW_H - clamped_scroll + (FONT_ROW_H - button::HEIGHT) * 0.5;
                let row = D2D_RECT_F { left: list_rect.left + 4.0, top: fy, right: list_rect.right - row_right_pad, bottom: fy + button::HEIGHT };
                if row.bottom <= list_rect.top || row.top >= list_rect.bottom
                    || row.bottom <= viewport.top || row.top >= viewport.bottom
                {
                    return;
                }
                let fg = button::segment(g, pal, row, is_sel);
                draw_text_line(
                    g, key, display, 13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
                    D2D_RECT_F { left: row.left + 8.0, top: row.top, right: row.right - 120.0, bottom: row.bottom },
                    hex_color(fg),
                );
                draw_text_line(
                    g, key, preview_txt, 11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING,
                    D2D_RECT_F { left: row.right - 118.0, right: row.right - 8.0, ..row },
                    hex_color(if is_sel { fg } else { pal.muted }),
                );
                if font_cursor == Some(idx) {
                    button::draw_feedback(g, pal, row, button::Feedback::Focus, None);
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

    y = draw_choice_setting(
        g, family, pal, "任务栏字体粗细", &["常规", "半粗", "粗体"], prefs.strip_weight as usize,
        x, next_y, w, hits, |i| SettingsAction::SetStripWeight(i as i32),
    );
    draw_toggle_setting(
        g, family, pal, "统一任务栏字号（保留单独设置）", prefs.uniform_strip_font,
        x, y, w, hits, SettingsAction::ToggleUniformFont,
    );
    y += ROW_H;
    draw_slider_row(g, family, pal, prefs, "任务栏字号", prefs.font_size, 8, 14, SliderId::DefaultFont,
        x, y, w, hits, sliders, tooltips);
    y += ROW_H;
    draw_slider_row(g, family, pal, prefs, "界面字号", prefs.ui_font_size, 10, 14, SliderId::UiFont,
        x, y, w, hits, sliders, tooltips);
    y += ROW_H + SECTION_GAP;

    // Use the taskbar palette and actual configured sizes in the section preview.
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
    let title = "任务栏默认尺寸";
    let title_w = text_width(g, family, title, section::TITLE_SIZE, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 4.0;
    let stacked = w < 2.0 * (sample_w + CONTROL_GAP) + title_w;
    let sx = if stacked { x + (w - sample_w) * 0.5 } else { x + w - sample_w };
    let sample_y = if stacked {
        section_label(g, family, pal, title, x, y, w)
    } else {
        let row = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + 36.0 };
        section_heading(g, family, pal, title, row, x, sx - CONTROL_GAP);
        y
    };
    let preview = D2D_RECT_F { left: sx, top: sample_y, right: sx + sample_w, bottom: sample_y + 36.0 };
    let bar_pal = palette_with_scheme(if light { 1 } else { 2 }, prefs.color_scheme);
    fill_round(g, preview, 6.0, hex_color(bar_pal.preview_bg));
    stroke_round(g, preview, 6.0, hex_color(bar_pal.card_border));
    let mut left = sx + 12.0;
    for (style, color, width, height) in [(&sample_ring, BLUE, rw, rw), (&sample_col, MINT, cw, ch), (&sample_hor, PURPLE, hw, hh)] {
        let top = sample_y + (36.0 - height) * 0.5;
        draw_strip_sample(g, prefs, style, color, D2D_RECT_F { left, top, right: left + width, bottom: top + height }, light);
        left += width + 8.0;
    }
    y = preview.bottom + 4.0;

    for (label, value, min, max, id) in [
        ("指标间距", prefs.default_gap(), 0, 32, SliderId::DefaultGap),
        ("圆环直径", sample_ring.circle_size(&eff_gauges), 10, 28, SliderId::GlobalDiameter),
        ("竖柱宽度", sample_col.bar_width(&eff_gauges), 6, 28, SliderId::GlobalColW),
        ("竖柱高度", sample_col.bar_height(&eff_gauges), 10, 28, SliderId::GlobalColH),
        ("横柱宽度", sample_hor.bar_width(&eff_gauges), 12, 96, SliderId::GlobalHorizW),
        ("横柱高度", sample_hor.bar_height(&eff_gauges), 6, 26, SliderId::GlobalHorizH),
    ] {
        draw_slider_row(g, family, pal, prefs, label, value, min, max, id, x, y, w, hits, sliders, tooltips);
        y += ROW_H;
    }
    y += SECTION_GAP;

    let update_top = y;
    y = draw_update_card(g, family, pal, prefs, update, x, w, y, hits);
    let update_rect = D2D_RECT_F { left: x, top: update_top, right: x + w, bottom: y - SECTION_GAP };

    let exit = if pending_exit_confirm { "确认退出" } else { "退出程序" };
    let hint = if pending_exit_confirm { "确定退出 StatBar？退出后任务栏不再显示监控。" }
        else { "关闭窗口后仍在后台运行。全部隐藏时暂停监测，已开启的提醒除外。" };
    let cancel_w = if pending_exit_confirm { SHORT_ACTION_W + CONTROL_GAP } else { 0.0 };
    let exit_w = action_width(g, family, exit);
    let right = x + w - cancel_w - exit_w - CONTROL_GAP;
    let height = wrapped_height(g, family, hint, 11.5, right - x).max(ROW_H);
    let mid = y + height * 0.5;
    draw_wrapped_text(g, family, hint, 11.5, D2D_RECT_F { left: x, top: y, right, bottom: y + height },
        if pending_exit_confirm { pal.danger } else { pal.muted });
    let exit_btn = button_rect(x + w - cancel_w, mid, exit_w);
    button::text(g, family, pal, exit_btn, exit, ButtonStyle::Danger);
    let action = if pending_exit_confirm { SettingsAction::ExitApp } else { SettingsAction::RequestExitApp };
    hits.push(HitRegion { rect: exit_btn, action });
    if pending_exit_confirm {
        let cancel = button_rect(x + w, mid, SHORT_ACTION_W);
        button::text(g, family, pal, cancel, "取消", ButtonStyle::Normal);
        hits.push(HitRegion { rect: cancel, action: SettingsAction::CancelExitApp });
    }
    (y + height, font_list_rect, font_max_scroll, total_rows, update_rect)
}

#[allow(clippy::too_many_arguments)]
fn draw_update_card(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    prefs: &Prefs,
    update: &UpdateModule,
    x: f32,
    w: f32,
    mut y: f32,
    hits: &mut Vec<HitRegion>,
) -> f32 {
    y = section_label(g, family, pal, "软件更新", x, y, w);
    let inner_x = x;
    let inner_w = w;

    let (top_btn_label, top_btn_action) = match &update.state {
        UpdateState::Checking => ("检查中…", None),
        UpdateState::Downloading { .. } => ("取消下载", Some(SettingsAction::CancelUpdate)),
        UpdateState::Verifying(_) | UpdateState::Applying(_) => ("更新中…", None),
        _ => ("检查更新", Some(SettingsAction::CheckForUpdates)),
    };
    let top_btn_w = action_width(g, family, top_btn_label).min((inner_w * 0.42).max(76.0));
    let status_max_w = (inner_w - top_btn_w - CONTROL_GAP).max(1.0);

    let (status_text, status_color) = match &update.state {
        UpdateState::Idle => match update.last_checked_label() {
            Some(ts) => (format!("上次检查：{ts}"), pal.muted),
            None => ("自动检查新版本".into(), pal.muted),
        },
        UpdateState::Checking => ("正在检查更新…".into(), pal.muted),
        UpdateState::UpToDate => match update.last_checked_label() {
            Some(ts) => (format!("已是最新版本 · {ts} 检查"), pal.success),
            None => ("已是最新版本".into(), pal.success),
        },
        UpdateState::Available(rel) => {
            if prefs.is_version_skipped(&rel.version) {
                (format!("已忽略新版本 v{}", rel.version), pal.muted)
            } else if rel.prerelease {
                (format!("发现测试版 v{}", rel.version), pal.accent)
            } else {
                (format!("发现新版本 v{}", rel.version), pal.accent)
            }
        }
        UpdateState::Downloading {
            release,
            downloaded,
            total,
        } => {
            let msg = match total {
                Some(tot) if *tot > 0 => {
                    let pct = ((*downloaded).saturating_mul(100) / *tot).min(100);
                    format!(
                        "正在下载 v{}… {pct}%（{} / {}）",
                        release.version,
                        format_bytes(*downloaded),
                        format_bytes(*tot)
                    )
                }
                _ => format!("正在下载 v{}… {}", release.version, format_bytes(*downloaded)),
            };
            (msg, pal.accent)
        }
        UpdateState::Verifying(rel) => (
            format!("正在验证 v{} 完整性并解压…", rel.version),
            pal.accent,
        ),
        UpdateState::Applying(rel) => (
            format!("正在更新至 v{} 并重启…", rel.version),
            pal.accent,
        ),
        UpdateState::Error { message, .. } => (message.clone(), pal.danger),
    };

    let status_h = wrapped_height(g, family, &status_text, 11.5, status_max_w);
    let top_row_h = (22.0 + status_h).max(ROW_H);
    let progress_frac = match &update.state {
        UpdateState::Downloading { downloaded, total, .. } => Some(match total {
            Some(tot) if *tot > 0 => (*downloaded as f32 / *tot as f32).clamp(0.0, 1.0),
            _ => 0.0,
        }),
        UpdateState::Verifying(_) | UpdateState::Applying(_) => Some(1.0),
        _ => None,
    };
    let progress_h = if progress_frac.is_some() { 14.0 } else { 0.0 };

    // Pre-measure optional release details sub-panel so the card height fits exactly.
    let release = update.active_release();
    let box_inner_w = (inner_w - 20.0).max(80.0);
    let mut panel_h = 0.0f32;
    let mut panel_header = String::new();
    let mut panel_notes_h = 0.0f32;
    let mut panel_fallback: Option<&'static str> = None;
    let mut panel_fallback_h = 0.0f32;
    let mut buttons = Vec::new();
    let mut columns = 1;

    if let Some(rel) = release {
        let skipped = prefs.is_version_skipped(&rel.version);
        let mut head_parts = vec![format!("v{}", rel.version)];
        if let Some(date) = &rel.published_date {
            head_parts.push(date.clone());
        }
        if rel.prerelease {
            head_parts.push("测试版".into());
        }
        if let Some(asset) = &rel.portable_asset {
            if asset.size > 0 {
                head_parts.push(format_bytes(asset.size));
            }
        }
        panel_header = head_parts.join(" · ");
        panel_notes_h = wrapped_height(g, family, &rel.notes_summary, 11.5, box_inner_w);
        if let Err(reason) = update.can_self_update(rel) {
            panel_fallback = Some(reason);
            panel_fallback_h = wrapped_height(g, family, reason, 11.5, box_inner_w) + 4.0;
        }
        let show_actions = !matches!(
            update.state,
            UpdateState::Downloading { .. } | UpdateState::Verifying(_) | UpdateState::Applying(_)
        );
        if show_actions {
            if panel_fallback.is_none() {
                let primary_lbl = if matches!(update.state, UpdateState::Error { .. }) {
                    "重试更新"
                } else if skipped {
                    "仍要更新"
                } else {
                    "下载并更新"
                };
                buttons.push((primary_lbl, SettingsAction::StartUpdate, ButtonStyle::Primary));
                buttons.push(("查看发布页", SettingsAction::OpenReleasePage, ButtonStyle::Link));
            } else {
                buttons.push(("前往手动下载", SettingsAction::OpenReleasePage, ButtonStyle::Link));
            }
            if skipped {
                buttons.push(("取消忽略", SettingsAction::ClearSkippedVersion, ButtonStyle::Normal));
            } else {
                buttons.push((
                    "忽略此版本",
                    SettingsAction::SkipUpdateVersion(rel.version.clone()),
                    ButtonStyle::Normal,
                ));
            }

            let minimum = buttons.iter().map(|(label, _, style)| {
                let padding = if *style == ButtonStyle::Link { 32.0 } else { 16.0 };
                text_width(g, family, label, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + padding
            }).fold(ACTION_W, f32::max);
            columns = grid_columns(box_inner_w, minimum, CONTROL_GAP, buttons.len());
        }
        let btn_area_h = buttons.len().div_ceil(columns) as f32 * (button::HEIGHT + CONTROL_GAP);
        panel_h = 10.0 + 22.0 + 4.0 + panel_notes_h + panel_fallback_h + btn_area_h + 10.0;
    }

    let mut ry = y;
    let top_btn = button_rect(inner_x + inner_w, ry + top_row_h * 0.5, top_btn_w);
    if let Some(action) = top_btn_action {
        let style = if matches!(action, SettingsAction::CancelUpdate) {
            ButtonStyle::Danger
        } else {
            ButtonStyle::Normal
        };
        button::text(g, family, pal, top_btn, top_btn_label, style);
        hits.push(HitRegion {
            rect: top_btn,
            action,
        });
    } else {
        button::text(g, family, pal, top_btn, top_btn_label, ButtonStyle::Disabled);
    }

    draw_text_line(
        g,
        family,
        concat!("当前版本 v", env!("CARGO_PKG_VERSION")),
        13.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F {
            left: inner_x,
            top: ry,
            right: top_btn.left - CONTROL_GAP,
            bottom: ry + 22.0,
        },
        hex_color(pal.ink),
    );
    draw_wrapped_text(
        g,
        family,
        &status_text,
        11.5,
        D2D_RECT_F {
            left: inner_x,
            top: ry + 22.0,
            right: top_btn.left - CONTROL_GAP,
            bottom: ry + 22.0 + status_h,
        },
        status_color,
    );
    ry += top_row_h;

    if let Some(frac) = progress_frac {
        let bar = D2D_RECT_F {
            left: inner_x,
            top: ry + 4.0,
            right: inner_x + inner_w,
            bottom: ry + 10.0,
        };
        fill_round(g, bar, 3.0, hex_color(pal.input_border));
        if frac > 0.0 {
            let fill_w = ((bar.right - bar.left) * frac).max(6.0).min(bar.right - bar.left);
            fill_round(
                g,
                D2D_RECT_F {
                    right: bar.left + fill_w,
                    ..bar
                },
                3.0,
                hex_color(pal.accent),
            );
        }
        ry += progress_h;
    }

    if let Some(rel) = release {
        ry += 10.0;
        let panel = D2D_RECT_F {
            left: inner_x,
            top: ry,
            right: inner_x + inner_w,
            bottom: ry + panel_h,
        };
        fill_round(g, panel, button::radius(), hex_color(pal.tile));

        let mut py = panel.top + 10.0;
        let px = panel.left + 10.0;
        let pr = panel.right - 10.0;
        draw_text_line(
            g,
            family,
            &panel_header,
            12.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F {
                left: px,
                top: py,
                right: pr,
                bottom: py + 22.0,
            },
            hex_color(pal.ink),
        );
        py += 26.0;

        draw_wrapped_text(
            g,
            family,
            &rel.notes_summary,
            11.5,
            D2D_RECT_F {
                left: px,
                top: py,
                right: pr,
                bottom: py + panel_notes_h,
            },
            pal.muted,
        );
        py += panel_notes_h;

        if let Some(reason) = panel_fallback {
            py += 4.0;
            let rh = panel_fallback_h - 4.0;
            draw_wrapped_text(
                g,
                family,
                reason,
                11.5,
                D2D_RECT_F {
                    left: px,
                    top: py,
                    right: pr,
                    bottom: py + rh,
                },
                pal.warning,
            );
            py += rh;
        }

        for row in buttons.chunks(columns) {
            py += CONTROL_GAP;
            let stride = (box_inner_w + CONTROL_GAP) / row.len() as f32;
            for (i, (label, action, style)) in row.iter().enumerate() {
                let left = px + i as f32 * stride;
                let rect = D2D_RECT_F {
                    left, top: py, right: left + stride - CONTROL_GAP, bottom: py + button::HEIGHT,
                };
                button::text(g, family, pal, rect, label, *style);
                hits.push(HitRegion { rect, action: action.clone() });
            }
            py += button::HEIGHT;
        }
        ry = panel.bottom;
    }

    ry += 8.0;
    draw_toggle_setting(g, family, pal, "每天自动检查更新", prefs.auto_check_updates,
        inner_x, ry, inner_w, hits, SettingsAction::ToggleAutoCheckUpdates);
    ry += ROW_H;
    draw_toggle_setting(g, family, pal, "包含测试版更新", prefs.include_prerelease,
        inner_x, ry, inner_w, hits, SettingsAction::ToggleIncludePrerelease);
    ry + ROW_H + SECTION_GAP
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
    style_feedback: Option<&str>,
    city_query: &str,
    alias_draft: &str,
    feedback: Option<&str>,
    hits: &mut Vec<HitRegion>,
    sliders: &mut Vec<SliderHit>,
    tooltips: &mut Vec<(D2D_RECT_F, String)>,
    desired_edit: &mut Option<(EditPurpose, D2D_RECT_F, String)>,
) -> f32 {
    if item.key == "system:NET" {
        y = section_label(g, family, pal, "任务栏显示", x, y, w);
        let cur = if prefs.network_mode == 0 { 0 } else { (3 - prefs.network_mode) as usize };
        y = draw_choice_setting(
            g, family, pal, "显示内容", &["上传与下载", "仅上传", "仅下载"], cur, x, y, w, hits,
            |i| SettingsAction::SetNetworkMode(if i == 0 { 0 } else { (3 - i) as i32 }),
        );
        y = draw_choice_setting(
            g, family, pal, "流量统计", &["优先物理网卡", "全部网卡"],
            usize::from(prefs.network_all_interfaces), x, y, w, hits,
            |i| SettingsAction::SetNetworkAllInterfaces(i == 1),
        );
        draw_toggle_setting(g, family, pal, "显示方向箭头", !prefs.hide_network_arrows,
            x, y, w, hits, SettingsAction::ToggleNetworkArrows);
        y += ROW_H;
        if !prefs.hide_network_arrows {
            y = draw_choice_setting(
                g, family, pal, "箭头粗细", &["细", "适中", "粗"],
                prefs.network_arrow_weight.clamp(0, 2) as usize, x, y, w, hits,
                |i| SettingsAction::SetNetworkArrowWeight(i as i32),
            );
        }
        let tint_speed = crate::theme::scheme(prefs.color_scheme).id == crate::theme::PRISM
            && !crate::theme::system_high_contrast();
        if !prefs.hide_network_arrows || tint_speed {
            let label = if prefs.hide_network_arrows { "网速颜色" }
                else if tint_speed { "网速与箭头颜色" } else { "箭头颜色" };
            y = draw_choice_setting(
                g, family, pal, label, &["自动", "素色", "自选"],
                prefs.network_arrow_color_mode.clamp(0, 2) as usize, x, y, w, hits,
                |i| SettingsAction::SetNetworkArrowColorMode(i as i32),
            );
            if prefs.network_arrow_color_mode == 2 {
                if prefs.network_mode != 1 {
                    y = draw_color_swatch_row(g, family, pal, "上传颜色", prefs.network_up_palette,
                        x, y, w, hits, |i| SettingsAction::SetNetworkUpColor(i as i32));
                }
                if prefs.network_mode != 2 {
                    y = draw_color_swatch_row(g, family, pal, "下载颜色", prefs.network_down_palette,
                        x, y, w, hits, |i| SettingsAction::SetNetworkDownColor(i as i32));
                }
            }
        }

        y = section_label(g, family, pal, "任务栏尺寸", x, y + SECTION_GAP, w);
        let max_f = if prefs.network_mode == 0 { 14 } else { 20 };
        draw_item_font(g, family, pal, prefs, &item.key, max_f, x, y, w, hits, sliders, tooltips);
        y += ROW_H;
        draw_slider_row(g, family, pal, prefs, "右侧间距", prefs.gap_after(&item.key), 0, 32,
            SliderId::ItemGap(item.key.clone()), x, y, w, hits, sliders, tooltips);
        y = draw_history_card(g, family, pal, prefs, &item.key, x, w, y + ROW_H + SECTION_GAP, hits);
        return draw_style_actions(g, family, pal, prefs, &item.key, x, w, y, style_feedback, hits, tooltips);
    }

    if item.key == "weather" {
        y = section_label(g, family, pal, "任务栏显示", x, y, w);
        y = draw_choice_setting(
            g, family, pal, "天气图标", &["关闭", "静态", "动态"], prefs.weather_icon_mode as usize,
            x, y, w, hits, |i| SettingsAction::SetWeatherIconMode(i as i32),
        );
        let text_idx = if prefs.temperature_only { 2 } else if prefs.weather_condition { 1 } else { 0 };
        y = draw_choice_setting(
            g, family, pal, "文字", &["城市与温度", "天气与温度", "仅温度"], text_idx,
            x, y, w, hits, |i| SettingsAction::SetWeatherTextMode(i as i32),
        );

        y = section_label(g, family, pal, "任务栏尺寸", x, y + SECTION_GAP, w);
        let max_f = if prefs.temperature_only { 20 } else { 14 };
        draw_item_font(g, family, pal, prefs, &item.key, max_f, x, y, w, hits, sliders, tooltips);
        y += ROW_H;
        if prefs.weather_icon_mode != 0 {
            draw_slider_row(g, family, pal, prefs, "图标大小", prefs.weather_size(), 10, 28,
                SliderId::WeatherIconSize, x, y, w, hits, sliders, tooltips);
            y += ROW_H;
            draw_slider_row(g, family, pal, prefs, "图文间距", prefs.weather_gap(), 0, 24,
                SliderId::WeatherIconGap, x, y, w, hits, sliders, tooltips);
            y += ROW_H;
        }
        draw_slider_row(g, family, pal, prefs, "右侧间距", prefs.gap_after(&item.key), 0, 32,
            SliderId::ItemGap(item.key.clone()), x, y, w, hits, sliders, tooltips);

        y = section_label(g, family, pal, "天气位置", x, y + ROW_H + SECTION_GAP, w);
        let search_lbl = if weather.searching { "搜索中…" } else { "搜索" };
        let search_w = action_width(g, family, "搜索中…");
        let search_btn = button_rect(x + w, y + ROW_H * 0.5, search_w);
        let edit_rect = D2D_RECT_F { left: x, right: search_btn.left - CONTROL_GAP, ..search_btn };
        *desired_edit = Some((EditPurpose::CitySearch, edit_rect, city_query.to_string()));
        let enabled = !weather.searching && rect_fits(edit_rect, view_rect);
        button::text(g, family, pal, search_btn, search_lbl, ButtonStyle::submit(enabled));
        if !weather.searching {
            hits.push(HitRegion { rect: search_btn, action: SettingsAction::SearchCity });
        }

        let mut ry = y + ROW_H;
        if let Some(ref st) = weather.search_status {
            draw_text_line(
                g, family, st, 12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F { left: x, top: ry, right: x + w, bottom: ry + 22.0 },
                hex_color(pal.muted),
            );
            ry += 28.0;
        }
        for city in &weather.search_results {
            let crow = button_rect(x + w, ry + LIST_ROW_H * 0.5, w);
            draw_text_line(
                g, family, &city.display_label(), 12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
                D2D_RECT_F { right: crow.right - TRAILING_CONTROL_W - CONTROL_GAP, ..crow },
                hex_color(pal.ink),
            );
            draw_vector_icon(g, Icon::ChevronRight, 13.0, D2D_RECT_F { left: crow.right - TRAILING_CONTROL_W, ..crow }, hex_color(pal.muted));
            hits.push(HitRegion { rect: crow, action: SettingsAction::PickCity(city.clone()) });
            ry += LIST_ROW_H;
        }
        return draw_style_actions(g, family, pal, prefs, &item.key, x, w, ry + SECTION_GAP, style_feedback, hits, tooltips);
    }

    if let Some(dev_id) = item.key.strip_prefix("power:") {
        y = section_label(g, family, pal, "任务栏简称", x, y, w);
        let save_btn = button_rect(x + w, y + ROW_H * 0.5, action_width(g, family, "保存简称"));
        let edit_rect = D2D_RECT_F { left: x, right: save_btn.left - CONTROL_GAP, ..save_btn };
        *desired_edit = Some((EditPurpose::PowerAlias, edit_rect, alias_draft.to_string()));
        button::text(g, family, pal, save_btn, "保存简称", ButtonStyle::submit(rect_fits(edit_rect, view_rect)));
        hits.push(HitRegion { rect: save_btn, action: SettingsAction::SavePowerAlias(dev_id.into()) });
        let hint = feedback.unwrap_or("建议使用 3 个汉字或 6 个英文字母，留空保存可恢复默认名称。");
        let hint_h = wrapped_height(g, family, hint, 11.5, w);
        y += ROW_H;
        draw_wrapped_text(g, family, hint, 11.5,
            D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + hint_h },
            feedback.map_or(pal.muted, |msg| feedback_color(pal, msg)));
        y += hint_h + CONTROL_GAP;
        let manage_lbl = "管理电池与外设";
        let manage_btn = button_rect(x + w, y + button::HEIGHT * 0.5, action_width(g, family, manage_lbl));
        button::text(g, family, pal, manage_btn, manage_lbl, ButtonStyle::Normal);
        hits.push(HitRegion { rect: manage_btn, action: SettingsAction::SelectPage(Some(DEVICES_KEY.into())) });
        y = manage_btn.bottom + SECTION_GAP;
    }

    // Gauge items (CPU, MEM, GPU, DISK, Power, AI)
    let style = prefs.style_for(&item.key);
    let kind = style.kind();
    let is_token = Prefs::is_token_count(&item.key);
    let (label_str, accent_str) = match &item.content {
        CellContent::Gauge { label, accent, .. } => (label.as_str(), *accent),
        _ => ("", BLUE),
    };

    y = section_label(g, family, pal, "任务栏外观", x, y, w);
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
    if is_token {
        let hint = "Token 用量仅用文字显示，接入订阅额度后可为各周期单独设置图形。";
        let height = wrapped_height(g, family, hint, 12.0, w);
        draw_wrapped_text(g, family, hint, 12.0,
            D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + height }, pal.muted);
        y += height + 4.0;
    } else {
        let ideal_card_w = samples.iter().map(|(_, width)| width + 8.0).fold(84.0, f32::max).min(104.0);
        let gap = CONTROL_GAP;
        let columns = grid_columns(w, ideal_card_w, gap, kinds.len());
        let card_w = (w - gap * (columns - 1) as f32) / columns as f32;
        let bar_pal = palette_with_scheme(if light { 1 } else { 2 }, prefs.color_scheme);
        for (i, (&(lbl, k), (sample, sample_w))) in kinds.iter().zip(&samples).enumerate() {
            let sx = x + (i % columns) as f32 * (card_w + gap);
            let sy = y + (i / columns) as f32 * 72.0;
            let srect = D2D_RECT_F { left: sx, top: sy, right: sx + card_w, bottom: sy + 64.0 };
            let active = k == kind;
            let fg = button::segment(g, pal, srect, active);
            let sample_rect = D2D_RECT_F { left: sx + 4.0, top: sy + 4.0, right: sx + card_w - 4.0, bottom: sy + 38.0 };
            fill_round(g, sample_rect, button::radius(), hex_color(bar_pal.preview_bg));
            unsafe {
                g.dc_target.PushAxisAlignedClip(&sample_rect, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            let width = sample_w.min((sample_rect.right - sample_rect.left - 4.0).max(1.0));
            draw_band_cell_with_style(
                g, &item.key, sample, label_str, "68%", Some(68.0), accent_str, prefs,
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
                hex_color(fg),
            );
            hits.push(HitRegion { rect: srect, action: SettingsAction::SetShape(item.key.clone(), k) });
        }
        y += kinds.len().div_ceil(columns) as f32 * 72.0;
    }

    if kind == MeterKind::Ring && !is_token {
        y = draw_choice_setting(g, family, pal, "环宽", &["细", "适中", "粗"], style.weight as usize,
            x, y, w, hits, |i| SettingsAction::SetRingWeight(item.key.clone(), i as i32));
    }
    y = draw_color_swatch_row(g, family, pal, "颜色", style.palette,
        x, y, w, hits, |i| SettingsAction::SetColor(item.key.clone(), i as i32));

    // Label mode
    let modes: &[&str] = if kind == MeterKind::Text {
        &["名称+值", "仅数值"]
    } else {
        &["名称+值", "仅数值", "无文字", "仅名称"]
    };
    y = draw_choice_setting(
        g, family, pal, "标注", modes, (style.text_mode as usize).min(modes.len() - 1),
        x, y, w, hits,
        |i| SettingsAction::SetTextMode(item.key.clone(), i as i32),
    );

    y = section_label(g, family, pal, "任务栏尺寸", x, y + SECTION_GAP, w);
    let max_font = if style.text_mode == 2 {
        0
    } else if style.text_mode == 0 && kind != MeterKind::Horizontal {
        14
    } else {
        20
    };
    if max_font > 0 {
        draw_item_font(g, family, pal, prefs, &item.key, max_font, x, y, w, hits, sliders, tooltips);
        y += ROW_H;
    }
    match kind {
        MeterKind::Ring | MeterKind::Pie => {
            let lbl = if kind == MeterKind::Ring { "圆环直径" } else { "扇形直径" };
            draw_slider_row(g, family, pal, prefs, lbl, style.circle_size(&prefs.gauges), 10, 28,
                SliderId::ItemDiameter(item.key.clone()), x, y, w, hits, sliders, tooltips);
            y += ROW_H;
        }
        MeterKind::Column | MeterKind::Horizontal => {
            let (min_w, max_w, width_id, min_h, max_h, height_id) = if kind == MeterKind::Column {
                (6, 28, SliderId::ItemColW(item.key.clone()), 10, 28, SliderId::ItemColH(item.key.clone()))
            } else {
                (12, 96, SliderId::ItemHorizW(item.key.clone()), 6, 26, SliderId::ItemHorizH(item.key.clone()))
            };
            draw_slider_row(g, family, pal, prefs, "柱宽", style.bar_width(&prefs.gauges), min_w, max_w,
                width_id, x, y, w, hits, sliders, tooltips);
            y += ROW_H;
            draw_slider_row(g, family, pal, prefs, "柱高", style.bar_height(&prefs.gauges), min_h, max_h,
                height_id, x, y, w, hits, sliders, tooltips);
            y += ROW_H;
        }
        MeterKind::Text => {}
    }
    draw_slider_row(g, family, pal, prefs, "右侧间距", prefs.gap_after(&item.key), 0, 32,
        SliderId::ItemGap(item.key.clone()), x, y, w, hits, sliders, tooltips);
    y += ROW_H + SECTION_GAP;

    // Module-specific extras
    if item.key.starts_with("system:") {
        y = draw_history_card(g, family, pal, prefs, &item.key, x, w, y, hits);
    } else if item.key.starts_with("ai:") {
        y = section_label(g, family, pal, SOURCES_TITLE, x, y, w);
        let manage_lbl = "管理 AI 服务";
        let manage_btn = button_rect(x + w, y + ROW_H * 0.5, action_width(g, family, manage_lbl));
        draw_text_line(
            g, family, &item.hint.replace('\n', " · "), 11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F { left: x, right: manage_btn.left - CONTROL_GAP, ..manage_btn },
            hex_color(pal.muted),
        );
        button::text(g, family, pal, manage_btn, manage_lbl, ButtonStyle::Normal);
        hits.push(HitRegion { rect: manage_btn, action: SettingsAction::SelectPage(Some(SOURCES_KEY.into())) });
        y += ROW_H + SECTION_GAP;
    }

    draw_style_actions(g, family, pal, prefs, &item.key, x, w, y, style_feedback, hits, tooltips)
}

#[allow(clippy::too_many_arguments)]
fn draw_style_actions(
    g: &Graphics, family: Option<&str>, pal: &Palette, prefs: &Prefs, key: &str,
    x: f32, w: f32, mut y: f32, feedback: Option<&str>,
    hits: &mut Vec<HitRegion>, tooltips: &mut Vec<(D2D_RECT_F, String)>,
) -> f32 {
    let batch = !Prefs::is_readout(key);
    if batch {
        y = section_label(g, family, pal, "样式管理", x, y, w);
    } else {
        draw_row_divider(g, pal, x, y, w);
        y += SECTION_GAP;
    }

    let labels = ["还原此项样式", "全部恢复默认", "应用到全部"];
    let min_w = labels.iter().map(|label| {
        text_width(g, family, label, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 16.0
    }).fold(104.0, f32::max);
    let gap = CONTROL_GAP;
    let stacked = batch && w < min_w * 3.0 + gap * 2.0;
    let width = if !batch { min_w.min(w) } else if stacked { w } else { (w - gap * 2.0) / 3.0 };
    let mut draw = |index: usize, action: Option<SettingsAction>, tip: &str| {
        let left = if stacked { x } else { x + index as f32 * (width + gap) };
        let top = if stacked { y + index as f32 * (button::HEIGHT + gap) } else { y };
        let rect = D2D_RECT_F { left, top, right: left + width, bottom: top + button::HEIGHT };
        let style = if action.is_some() { ButtonStyle::Normal } else { ButtonStyle::Disabled };
        button::text(g, family, pal, rect, labels[index], style);
        tooltips.push((rect, tip.into()));
        if let Some(action) = action {
            hits.push(HitRegion { rect, action });
        }
        rect.bottom
    };

    let revert = prefs.can_revert_item(key);
    let mut bottom = draw(0, revert.then(|| SettingsAction::RevertItem(key.into())),
        if revert { "仅清除此项的自定义样式和间距" } else { "此项没有自定义样式" });
    if batch {
        let reset = prefs.can_reset_all_styles();
        draw(1, reset.then_some(SettingsAction::ResetAllStyles),
            if reset { "重置所有仪表的样式、尺寸和间距，保留监测和显隐设置" }
            else { "所有仪表都已使用默认样式" });
        bottom = draw(2, Some(SettingsAction::ApplyAll(key.into())),
            "含隐藏仪表，保留间距。网络、天气和 Token 文字除外");
    }
    if let Some(text) = feedback {
        let top = bottom + gap;
        bottom = top + wrapped_height(g, family, text, 11.5, w);
        draw_wrapped_text(g, family, text, 11.5, D2D_RECT_F { left: x, top, right: x + w, bottom },
            feedback_color(pal, text));
    }
    bottom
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
    let restore_lbl = format!("恢复已移除 ({removed})");
    let restore_w = action_width(g, family, &restore_lbl).max(118.0);
    let status_right = if removed > 0 { x + w - restore_w - CONTROL_GAP } else { x + w };
    let status_h = wrapped_height(g, family, &status, 13.0, status_right - x).max(ROW_H);
    let restore = button_rect(x + w, y + status_h * 0.5, restore_w);
    draw_wrapped_text(g, family, &status, 13.0,
        D2D_RECT_F { left: x, top: y, right: status_right, bottom: y + status_h }, pal.ink);
    if removed > 0 {
        button::text(g, family, pal, restore, &restore_lbl, ButtonStyle::Normal);
        hits.push(HitRegion { rect: restore, action: SettingsAction::RestoreRemovedBatteries });
    }
    y += status_h;
    if let Some(msg) = feedback {
        let height = wrapped_height(g, family, msg, 11.5, w);
        draw_wrapped_text(g, family, msg, 11.5,
            D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + height }, feedback_color(pal, msg));
        y += height;
    }

    y = draw_low_battery_card(g, family, pal, prefs, x, w, y + SECTION_GAP, hits);
    let row = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + button::HEIGHT };
    let width = action_width(g, family, "电量弹窗设置");
    let rect = D2D_RECT_F { left: row.right - width, ..row };
    button::text(g, family, pal, rect, "电量弹窗设置", ButtonStyle::Normal);
    hits.push(HitRegion { rect, action: SettingsAction::SelectPage(Some("power:pc".into())) });
    section_heading(g, family, pal, "设备列表", row, x, rect.left - CONTROL_GAP);
    y = row.bottom + 4.0;
    if sources.is_empty() || power.data.is_none() {
        let rect = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + 48.0 };
        let msg = if power.is_loading() { "正在检测设备，请稍候。" } else { "暂无可管理的设备。" };
        draw_text_line(g, family, msg, 12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, rect, hex_color(pal.muted));
        return y + 62.0;
    }
    let hint = "隐藏仅影响任务栏显示";
    let hint_h = wrapped_height(g, family, hint, 11.5, w);
    draw_wrapped_text(g, family, hint, 11.5,
        D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + hint_h }, pal.muted);
    y += hint_h + 4.0;
    let action_w = SHORT_ACTION_W.max(text_width(g, family, "详情", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 30.0)
        .max(text_width(g, family, "改简称", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 16.0);
    for (index, src) in sources.into_iter().enumerate() {
        if index != 0 {
            draw_row_divider(g, pal, x, y, w);
        }
        let icon = item_icon(&src.key, &src.name);
        let badge = D2D_RECT_F { left: x, top: y + 16.0, right: x + 28.0, bottom: y + 44.0 };
        draw_vector_icon(g, icon, 17.0, badge, hex_color(pal.muted));
        let shown = prefs.shown(&src.key);
        let show_lbl = if shown { "隐藏" } else { "显示" };
        let detail = button_rect(x + w, y + 30.0, action_w);
        let alias = button_rect(detail.left - CONTROL_GAP, y + 30.0, action_w);
        let show = button_rect(alias.left - CONTROL_GAP, y + 30.0, action_w);
        let display_name = page_item_title(&src.key, &src.name);
        let name_rect = D2D_RECT_F { left: badge.right + CONTROL_GAP, top: y + 7.0, right: show.left - CONTROL_GAP, bottom: y + 31.0 };
        draw_text_line(
            g, family, &display_name, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING,
            name_rect, hex_color(pal.ink),
        );
        if text_width(g, family, &display_name, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) > (name_rect.right - name_rect.left) {
            tooltips.push((name_rect, display_name));
        }
        let reading = format!("{} · {}", src.reading, src.status);
        let reading_rect = D2D_RECT_F { left: badge.right + CONTROL_GAP, top: y + 31.0, right: show.left - CONTROL_GAP, bottom: y + 53.0 };
        draw_text_line(
            g, family, &reading, 11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
            reading_rect, hex_color(pal.muted),
        );
        if text_width(g, family, &reading, 11.5, DWRITE_FONT_WEIGHT_NORMAL) > (reading_rect.right - reading_rect.left) {
            tooltips.push((reading_rect, reading));
        }
        button::text(g, family, pal, show, show_lbl, ButtonStyle::Normal);
        button::text(g, family, pal, alias, "改简称", ButtonStyle::Normal);
        button::text(g, family, pal, detail, "详情", ButtonStyle::Link);
        hits.extend([
            HitRegion { rect: show, action: SettingsAction::ToggleItem(src.key.clone()) },
            HitRegion { rect: alias, action: SettingsAction::SelectPage(Some(src.key.clone())) },
            HitRegion { rect: detail, action: SettingsAction::ViewDetail(src.key) },
        ]);
        y += 60.0;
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
    y = section_label(g, family, pal, "本机 Magpie 服务", x, y, w);
    let loading = ai.is_loading();
    let (status, status_color) = if loading {
        ("正在连接 Magpie…".into(), pal.muted)
    } else if ai.connected {
        (format!("已连接 · {} 个账号有额度或余额", ai.services.len()), pal.success)
    } else if ai.gateway_reachable() {
        ("已连接 · 额度暂不可用".into(), pal.warning)
    } else {
        ("尚未连接到 Magpie".into(), pal.muted)
    };
    let refresh_lbl = if loading { "刷新中…" } else { "立即刷新" };
    let refresh = button_rect(x + w, y + ROW_H * 0.5, action_width(g, family, refresh_lbl));
    if loading {
        button::text(g, family, pal, refresh, refresh_lbl, ButtonStyle::Disabled);
    } else {
        button::text(g, family, pal, refresh, refresh_lbl, ButtonStyle::Primary);
        hits.push(HitRegion { rect: refresh, action: SettingsAction::RefreshAi });
    }
    let status_rect = D2D_RECT_F { left: x, right: refresh.left - CONTROL_GAP, ..refresh };
    draw_text_line(
        g, family, &status, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING,
        status_rect, hex_color(status_color),
    );
    if text_width(g, family, &status, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD) > (status_rect.right - status_rect.left) {
        tooltips.push((status_rect, status));
    }
    y += ROW_H;
    let hint = "只显示有可用额度或余额的订阅账号，没有数据或出错的账号会自动隐藏。";
    for (msg, color) in std::iter::once((hint, pal.muted))
        .chain(ai.warnings.iter().map(|msg| (msg.as_str(), pal.warning)))
    {
        let height = wrapped_height(g, family, msg, 11.5, w);
        draw_wrapped_text(g, family, msg, 11.5,
            D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + height }, color);
        y += height + 2.0;
    }

    y = section_label(g, family, pal, "任务栏显示", x, y + SECTION_GAP, w);
    draw_toggle_setting(g, family, pal, "显示已用比例（关闭则显示剩余）", prefs.show_used_quota,
        x, y, w, hits, SettingsAction::ToggleShowUsedQuota);
    draw_choice_setting(
        g, family, pal, "无额度时任务栏显示", &["今日 Token", "近 7 天", "隐藏"], prefs.token_fallback as usize,
        x, y + ROW_H, w, hits, |i| SettingsAction::SetTokenFallback(i as i32),
    )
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
    y = section_label(g, family, pal, "详情图表", x, y, w);
    let has_axis = matches!(key, "system:CPU" | "system:MEM" | "system:GPU");
    let current_secs = prefs.period_seconds(key);
    let period_idx = crate::config::HISTORY_PERIODS
        .iter()
        .position(|p| p.secs == current_secs)
        .unwrap_or(2);
    let labels: [&str; 6] = crate::config::HISTORY_PERIODS.map(|p| p.short_label);
    let key_owned = key.to_string();
    y = draw_choice_setting(
        g, family, pal, "趋势范围", &labels, period_idx,
        x, y, w, hits,
        |i| SettingsAction::SetHistoryPeriod(key_owned.clone(), crate::config::HISTORY_PERIODS[i].secs as i32),
    );
    if has_axis {
        let fixed = prefs.fixed_scale.iter().any(|k| k == key);
        let key2 = key.to_string();
        y = draw_choice_setting(
            g, family, pal, "图表上限", &["自动", "100%"], usize::from(fixed),
            x, y, w, hits,
            |i| SettingsAction::SetFixedScale(key2.clone(), i == 1),
        );
    }
    y + SECTION_GAP
}

fn apply_slider_value(sl: &SliderHit, dip_x: f32, prefs: &mut Prefs) {
    let frac = ((dip_x - sl.track_rect.left) / (sl.track_rect.right - sl.track_rect.left).max(1.0))
        .clamp(0.0, 1.0);
    let val = (sl.min as f32 + frac * (sl.max - sl.min) as f32).round() as i32;
    let val = val.clamp(sl.min, sl.max);
    match &sl.id {
        SliderId::DefaultFont => prefs.font_size = val,
        SliderId::UiFont => prefs.ui_font_size = val,
        SliderId::DefaultGap => prefs.gap = Some(val),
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
        SliderId::DefaultGap => prefs.gap = None,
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

fn scroll_thumb_color(pal: &Palette) -> D2D1_COLOR_F {
    hex_with_alpha(pal.muted, if crate::theme::system_high_contrast() { 1.0 } else { 0.55 })
}

fn draw_row_divider(g: &Graphics, pal: &Palette, x: f32, y: f32, w: f32) {
    fill_rect(g, D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + 0.8 },
        hex_with_alpha(pal.line, if crate::theme::system_high_contrast() { 1.0 } else { 0.52 }));
}

fn rail_item_caption(key: &str, title: &str) -> String {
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
        SliderId::DefaultGap => prefs.gap.is_some(),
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
    y = section_label(g, family, pal, "低电量提醒（本机电池与无线外设）", x, y, w);
    draw_toggle_setting(g, family, pal, "低电量时发送 Windows 通知", prefs.low_battery_alert,
        x, y, w, hits, SettingsAction::ToggleLowBatteryAlert);
    y += ROW_H;
    if prefs.low_battery_alert {
        let thresholds = [10, 15, 20, 25, 30];
        let sel = thresholds.iter().position(|&v| v == prefs.low_battery_threshold).unwrap_or(2);
        y = draw_choice_setting(
            g, family, pal, "提醒电量", &["10%", "15%", "20%", "25%", "30%"],
            sel, x, y, w, hits, |i| SettingsAction::SetLowBatteryThreshold(thresholds[i]),
        );
        let hint = "充电时不提醒，降到 10% 时会再提醒一次。";
        let width = action_width(g, family, "测试通知");
        let right = x + w - width - CONTROL_GAP;
        let hint_h = wrapped_height(g, family, hint, 11.5, right - x).max(ROW_H);
        draw_wrapped_text(g, family, hint, 11.5,
            D2D_RECT_F { left: x, top: y, right, bottom: y + hint_h }, pal.muted);
        let test_btn = button_rect(x + w, y + hint_h * 0.5, width);
        button::text(g, family, pal, test_btn, "测试通知", ButtonStyle::Normal);
        hits.push(HitRegion { rect: test_btn, action: SettingsAction::TestLowBatteryAlert });
        y += hint_h;
    }
    y + SECTION_GAP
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

fn wrapped_format(g: &Graphics, family: Option<&str>, size: f32) -> windows::core::Result<IDWriteTextFormat> {
    let fmt = g.text_format(family, size * g.ui_font_scale, DWRITE_FONT_WEIGHT_NORMAL,
        DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
    unsafe { fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?; }
    Ok(fmt)
}

fn draw_wrapped_text(g: &Graphics, family: Option<&str>, text: &str, size: f32, rect: D2D_RECT_F, color: &str) {
    if let Ok(fmt) = wrapped_format(g, family, size) {
        g.draw_text(text, &fmt, rect, hex_color(color));
    }
}

// Use the same line breaks as DrawText, including mixed CJK, words and explicit newlines.
fn wrapped_height(g: &Graphics, family: Option<&str>, text: &str, size: f32, max_w: f32) -> f32 {
    let min_h = (size * g.ui_font_scale + 7.5).max(19.0);
    let width = max_w.max(1.0);
    let mut metrics = DWRITE_TEXT_METRICS::default();
    if wrapped_format(g, family, size).and_then(|fmt| unsafe {
        let wide: Vec<u16> = text.encode_utf16().collect();
        g.dwrite.CreateTextLayout(&wide, &fmt, width, f32::MAX)?.GetMetrics(&mut metrics)
    }).is_ok() {
        return (metrics.height.ceil() + 4.0).max(min_h);
    }
    text.lines().map(|line| {
        (text_width(g, family, line, size, DWRITE_FONT_WEIGHT_NORMAL) / width).ceil().max(1.0)
    }).sum::<f32>().max(1.0) * min_h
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
    if text.contains("失败") || text.contains("无法") || text.starts_with("无效") {
        pal.danger
    } else if text.starts_with('已') {
        pal.success
    } else {
        pal.muted
    }
}

fn section_heading(
    g: &Graphics, family: Option<&str>, pal: &Palette, text: &str,
    row: D2D_RECT_F, start: f32, end: f32,
) {
    let width = text_width(g, family, text, section::TITLE_SIZE, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 4.0;
    let title = section::centered(row, width, start, end);
    section::draw(g, family, pal, text, title, start, end);
}

fn section_label(g: &Graphics, family: Option<&str>, pal: &Palette, text: &str, x: f32, y: f32, w: f32) -> f32 {
    let row = D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + SECTION_HEADER_H };
    section_heading(g, family, pal, text, row, x, x + w);
    row.bottom + 4.0
}

fn draw_rail_selection(g: &Graphics, pal: &Palette, rect: D2D_RECT_F, selected: bool) -> &'static str {
    let fg = button::segment(g, pal, rect, selected);
    if selected && !crate::theme::system_high_contrast() {
        // The gutter stays clear of both the drag grip and the keyboard focus outline.
        let mid = (rect.top + rect.bottom) * 0.5;
        let mark = D2D_RECT_F { left: rect.left - 7.0, right: rect.left - 4.0, top: mid - 9.0, bottom: mid + 9.0 };
        fill_round(g, mark, 1.5, hex_color(pal.selected_border));
    }
    fg
}

fn draw_rail_cat(
    g: &Graphics,
    family: Option<&str>,
    pal: &Palette,
    rect: D2D_RECT_F,
    icon: Icon,
    name: &str,
    selected: bool,
) {
    let fg = draw_rail_selection(g, pal, rect, selected);
    let badge_hex = if selected { fg } else { pal.muted };
    let badge = D2D_RECT_F {
        left: RAIL_ICON_X - 12.0,
        top: rect.top + 5.0,
        right: RAIL_ICON_X + 12.0,
        bottom: rect.bottom - 5.0,
    };
    draw_vector_icon(g, icon, 14.5, badge, hex_color(badge_hex));
    draw_text_line(
        g,
        family,
        name,
        13.0,
        if selected { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
        DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F { left: RAIL_TEXT_X, right: rect.right - CONTROL_GAP, ..rect },
        hex_color(fg),
    );
}

fn action_width(g: &Graphics, family: Option<&str>, label: &str) -> f32 {
    (text_width(g, family, label, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 24.0).max(ACTION_W)
}

fn button_rect(right: f32, mid: f32, width: f32) -> D2D_RECT_F {
    let half = button::HEIGHT * 0.5;
    D2D_RECT_F { left: right - width, top: mid - half, right, bottom: mid + half }
}

fn toggle_rect(right: f32, mid: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: right - TRAILING_CONTROL_W, top: mid - 10.0, right, bottom: mid + 10.0 }
}

// Choices, swatches and font selection share both column edges. Move the whole
// control below the label when the measured text would cross the gutter.
#[allow(clippy::too_many_arguments)]
fn choice_row(
    g: &Graphics, family: Option<&str>, pal: &Palette, label: &str,
    x: f32, y: f32, w: f32, min_width: f32,
) -> (D2D_RECT_F, f32) {
    let label_w = text_width(g, family, label, 13.0, DWRITE_FONT_WEIGHT_NORMAL);
    let stacked = min_width > CHOICE_WIDTH || label_w + CONTROL_GAP + CHOICE_WIDTH > w;
    let label_h = if stacked { SECTION_HEADER_H } else { ROW_H };
    let control_y = if stacked { y + label_h } else { y };
    let rect = button_rect(x + w, control_y + ROW_H * 0.5, if stacked { w } else { CHOICE_WIDTH });
    let right = if stacked { x + w } else { rect.left - CONTROL_GAP };
    draw_text_line(g, family, label, 13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F { left: x, top: y, right, bottom: y + label_h }, hex_color(pal.ink));
    (rect, control_y + ROW_H)
}

fn draw_reset_button(
    g: &Graphics,
    pal: &Palette,
    rect: D2D_RECT_F,
    modified: bool,
    tooltips: &mut Vec<(D2D_RECT_F, String)>,
) {
    button::icon(g, pal, rect, Icon::Reset, if modified { ButtonStyle::Normal } else { ButtonStyle::Disabled });
    if modified {
        tooltips.push((rect, "恢复默认值".into()));
    }
}

fn draw_settings_toggle(g: &Graphics, pal: &Palette, rect: D2D_RECT_F, on: bool) {
    if on && !crate::theme::system_high_contrast() {
        paint_toggle(g, rect, on, pal.accent, pal.selected_border, pal.input);
    } else {
        draw_toggle(g, pal, rect, on);
    }
}

pub(super) fn draw_toggle(g: &Graphics, pal: &Palette, rect: D2D_RECT_F, on: bool) {
    let (track, ink) = if on { selected_colors(pal) } else { (pal.input, pal.muted) };
    paint_toggle(g, rect, on, track, ink, ink);
}

fn paint_toggle(g: &Graphics, rect: D2D_RECT_F, on: bool, track: &str, edge: &str, thumb: &str) {
    let h = rect.bottom - rect.top;
    let r = h * 0.5;
    fill_round(g, rect, r, hex_color(track));
    stroke_round(g, rect, r, hex_color(edge));
    let knob = (h - 6.0).max(9.0);
    let kx = if on { rect.right - knob - 3.0 } else { rect.left + 3.0 };
    let kr = D2D_RECT_F { left: kx, top: rect.top + 3.0, right: kx + knob, bottom: rect.top + 3.0 + knob };
    fill_round(g, kr, knob * 0.5, hex_color(thumb));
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
    hits: &mut Vec<HitRegion>,
    make_action: F,
) -> f32
where
    F: Fn(usize) -> SettingsAction,
{
    let (group, next) = choice_row(g, family, pal, label, x, y, inner_w, CHOICE_WIDTH);
    let gap = 4.0;
    let step = (group.right - group.left + gap) / PALETTE_COLORS.len() as f32;
    for (i, col_opt) in PALETTE_COLORS.iter().enumerate() {
        let left = group.left + i as f32 * step;
        let r = D2D_RECT_F { left, right: left + step - gap, ..group };
        let active = selected == i as i32;
        let fg = button::segment(g, pal, r, active);
        if let Some(hex) = col_opt {
            let cx = (r.left + r.right) * 0.5;
            let cy = (r.top + r.bottom) * 0.5;
            let dot_rect = D2D_RECT_F { left: cx - 7.0, top: cy - 7.0, right: cx + 7.0, bottom: cy + 7.0 };
            fill_round(g, dot_rect, 7.0, hex_color(hex));
            let edge = if crate::theme::system_high_contrast() { hex_color(fg) } else { hex_with_alpha(pal.ink, 0.30) };
            stroke_round(g, dot_rect, 7.0, edge);
            if active {
                let check = if crate::theme::contrast(pal.ink, hex) >= 3.0 { pal.ink } else { pal.card };
                draw_vector_icon(g, Icon::Check, 10.0, dot_rect, hex_color(check));
            }
        } else {
            draw_text_line(
                g,
                family,
                "自动",
                11.5,
                if active { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
                DWRITE_TEXT_ALIGNMENT_CENTER,
                r,
                hex_color(fg),
            );
        }
        hits.push(HitRegion {
            rect: r,
            action: make_action(i),
        });
    }
    next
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
    let tog = toggle_rect(x + w, y + ROW_H * 0.5);
    draw_wrapped_text(g, family, name, 13.0,
        D2D_RECT_F { left: x, top: y, right: tog.left - CONTROL_GAP, bottom: y + ROW_H }, pal.ink);
    let hit = expand_y(tog, 5.0);
    draw_settings_toggle(g, pal, tog, on);
    hits.push(HitRegion { rect: hit, action });
}

#[allow(clippy::too_many_arguments)]
fn draw_scheme_picker(
    g: &Graphics, family: Option<&str>, pal: &Palette, prefs: &Prefs,
    x: f32, y: f32, w: f32, hits: &mut Vec<HitRegion>,
) -> f32 {
    let label = "配色方案";
    let light = is_light(prefs.theme_mode);
    let high_contrast = crate::theme::system_high_contrast();
    let label_w = text_width(g, family, label, 13.0, DWRITE_FONT_WEIGHT_NORMAL);
    let name_w = SCHEMES.iter().map(|s| {
        text_width(g, family, s.name, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)
    }).fold(0.0, f32::max);
    // Two series samples on the left, a check on the right. Stack before clipping either.
    let max_cols = SCHEMES.len().clamp(1, 3);
    let min_cell = name_w + 58.0;
    let row_width = (w - label_w - CONTROL_GAP).min(CHOICE_WIDTH * 1.5);
    let stacked = row_width < min_cell * max_cols as f32 + CONTROL_GAP * (max_cols - 1) as f32;
    let width = if stacked { w } else { row_width };
    let columns = grid_columns(width, min_cell, CONTROL_GAP, max_cols);
    let cell = (width - CONTROL_GAP * (columns - 1) as f32) / columns as f32;
    let label_bottom = y + if stacked { SECTION_HEADER_H } else { ROW_H };
    draw_text_line(g, family, label, 13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F { left: x, top: y, right: x + w, bottom: label_bottom }, hex_color(pal.ink));
    let top = if stacked { label_bottom } else { y } + (ROW_H - button::HEIGHT) * 0.5;
    let stride = button::HEIGHT + 4.0;
    for (i, scheme) in SCHEMES.iter().enumerate() {
        let left = x + w - width + (i % columns) as f32 * (cell + CONTROL_GAP);
        let mid = top + (i / columns) as f32 * stride + button::HEIGHT * 0.5;
        let rect = button_rect(left + cell, mid, cell);
        let selected = prefs.color_scheme == scheme.id;
        let fg = button::face(g, pal, rect, ButtonStyle::choice(selected));
        if !high_contrast {
            let sample = scheme.palette(light);
            for (dx, color) in [(9.0, sample.net_down), (20.0, sample.net_up)] {
                let dot = D2D_RECT_F { left: left + dx, top: mid - 4.5, right: left + dx + 9.0, bottom: mid + 4.5 };
                fill_round(g, dot, 4.5, hex_color(color));
            }
        }
        draw_text_line(g, family, scheme.name, 12.0,
            if selected { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
            DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F { left: left + if high_contrast { 9.0 } else { 35.0 }, right: rect.right - 21.0, ..rect },
            hex_color(fg));
        if selected {
            draw_vector_icon(g, Icon::Check, 12.0,
                D2D_RECT_F { left: rect.right - 20.0, right: rect.right - 6.0, ..rect }, hex_color(fg));
        }
        hits.push(HitRegion { rect, action: SettingsAction::SetColorScheme(scheme.id) });
    }
    top + SCHEMES.len().div_ceil(columns) as f32 * stride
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
) -> f32
where
    F: Fn(usize) -> SettingsAction,
{
    // Tabs inset the text by 4 DIP on each side. Keep a further pixel for rounding.
    let widths: Vec<_> = options.iter().map(|opt| {
        (text_width(g, family, opt, button::TAB_LABEL_SIZE, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 10.0).max(32.0)
    }).collect();
    let minimum = widths.iter().sum::<f32>();
    let (group, next) = choice_row(g, family, pal, name, x, y, w, minimum);
    let available = group.right - group.left;
    let equal = widths.iter().all(|width| *width * options.len() as f32 <= available);
    let mut tabs = button::Tabs::new(g, family, pal, group);
    let mut right = group.left;
    for (i, (opt, width)) in options.iter().zip(widths).enumerate() {
        right = if i + 1 == options.len() {
            group.right
        } else if equal {
            group.left + available * (i + 1) as f32 / options.len() as f32
        } else {
            right + width * available / minimum
        };
        let rect = tabs.item(right, opt, i == selected);
        hits.push(HitRegion { rect, action: make_action(i) });
    }
    next
}

#[allow(clippy::too_many_arguments)]
fn draw_item_font(g: &Graphics, family: Option<&str>, pal: &Palette, prefs: &Prefs,
    key: &str, max: i32, x: f32, y: f32, w: f32, hits: &mut Vec<HitRegion>, sliders: &mut Vec<SliderHit>,
    tooltips: &mut Vec<(D2D_RECT_F, String)>) {
    if prefs.uniform_strip_font {
        let left_w = (text_width(g, family, "任务栏字号", 13.0, DWRITE_FONT_WEIGHT_NORMAL) + 12.0).max(88.0);
        draw_text_line(
            g, family, "任务栏字号", 13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
            D2D_RECT_F { left: x, top: y, right: x + left_w, bottom: y + ROW_H },
            hex_color(pal.ink),
        );
        draw_text_line(
            g, family, &format!("{} px · 跟随通用设置", prefs.font_size), 12.0,
            DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING,
            D2D_RECT_F { left: x + left_w, top: y, right: x + w, bottom: y + ROW_H },
            hex_color(pal.muted),
        );
    } else {
        draw_slider_row(g, family, pal, prefs, "任务栏字号", prefs.font_for(key).min(max), 8, max,
            SliderId::ItemFont(key.into()), x, y, w, hits, sliders, tooltips);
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
    let mid = y + ROW_H * 0.5;
    let label_right = x + text_width(g, family, name, 13.0, DWRITE_FONT_WEIGHT_NORMAL).max(80.0);
    draw_text_line(
        g, family, name, 13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING,
        D2D_RECT_F { left: x, top: y, right: label_right, bottom: y + ROW_H },
        hex_color(pal.ink),
    );
    let reset_rect = button_rect(x + w, mid, TRAILING_CONTROL_W);
    let val_rect = D2D_RECT_F { left: x + w - 92.0, right: x + w - 48.0, ..reset_rect };
    let track = D2D_RECT_F {
        left: label_right + CONTROL_GAP,
        top: mid - 2.0,
        right: x + w - 102.0,
        bottom: mid + 2.0,
    };

    let frac = ((value - min) as f32 / (max - min).max(1) as f32).clamp(0.0, 1.0);
    let fill_x = track.left + (track.right - track.left) * frac;

    fill_round(g, track, 2.0, hex_color(pal.input_border));
    if fill_x > track.left + 1.0 {
        fill_round(g, D2D_RECT_F { right: fill_x, ..track }, 2.0, hex_color(pal.accent));
    }
    let knob = D2D_RECT_F { left: fill_x - 6.5, top: mid - 6.5, right: fill_x + 6.5, bottom: mid + 6.5 };
    fill_round(g, knob, 6.5, hex_color(pal.card));
    stroke_round_w(g, knob, 6.5, hex_color(pal.accent), 1.8);

    if let Ok(fmt) = g.text_format(family, g.ui_size(11.5, val_rect.bottom - val_rect.top),
        DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
    {
        g.draw_text_tabular(&format!("{value} px"), &fmt, val_rect, hex_color(pal.ink));
    }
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
    fn palette_choices_wrap_without_clipping_names_or_sharing_hit_areas() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC};

        let mut gfx = Graphics::new().unwrap();
        let mut prefs = Prefs::default();
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        for (font, dpi, width, mode) in [(12, 96.0, 600.0, 2), (14, 168.0, 366.0, 1), (14, 192.0, 246.0, 2)] {
            prefs.ui_font_size = font;
            prefs.theme_mode = mode;
            gfx.ui_font_scale = prefs.ui_font_scale();
            gfx.paint_dc_buffered(dc, 960, 512, dpi, |g, _, _| {
                let pal = palette_with_scheme(mode, prefs.color_scheme);
                let mut hits = Vec::new();
                let end = draw_scheme_picker(g, None, &pal, &prefs, 8.0, 0.0, width, &mut hits);
                assert_eq!(hits.len(), SCHEMES.len());
                for (i, (entry, hit)) in SCHEMES.iter().zip(&hits).enumerate() {
                    let rect = hit.rect;
                    assert_eq!(hit.action, SettingsAction::SetColorScheme(entry.id));
                    let name = text_width(g, None, entry.name, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD);
                    assert!(rect.right - rect.left >= name + 56.0);
                    assert!(rect.left >= 8.0 && rect.right <= 8.0 + width + 0.01 && rect.bottom < end);
                    assert!(hits[..i].iter().all(|other| clip_rect(other.rect, rect).is_none()));
                }
            }).unwrap();
        }
        unsafe { let _ = DeleteDC(dc); }
    }

    #[test]
    fn large_font_choices_wrap_as_a_group_and_leave_the_next_row_clear() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC};

        let mut gfx = Graphics::new().unwrap();
        gfx.ui_font_scale = 14.0 / 12.0;
        let labels = ["关闭", "10 秒", "30 秒", "1 分钟", "5 分钟"];
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        for (width, stacked) in [(330.0, true), (580.0, false)] {
            gfx.paint_dc_buffered(dc, 1080, 144, 168.0, |g, _, _| {
                let mut hits = Vec::new();
                let next = draw_choice_setting(g, None, &crate::theme::DARK_PALETTE, "自动测速间隔",
                    &labels, 2, 10.0, 4.0, width, &mut hits,
                    |i| SettingsAction::SetServiceInterval(crate::config::SERVICE_INTERVALS[i]));
                assert_eq!(hits.len(), labels.len());
                assert_eq!(hits[0].rect.top >= 28.0, stacked);
                assert!(hits.windows(2).all(|pair| pair[0].rect.right == pair[1].rect.left));
                for (hit, label) in hits.iter().zip(labels) {
                    let rect = hit.rect;
                    let text = text_width(g, None, label, button::TAB_LABEL_SIZE, DWRITE_FONT_WEIGHT_SEMI_BOLD);
                    assert!(rect.left >= 10.0 && rect.right <= 10.0 + width);
                    assert!(rect.right - rect.left >= text + 8.0 && rect.bottom < next);
                }
            }).unwrap();
        }
        unsafe { let _ = DeleteDC(dc); }
    }

    #[test]
    fn form_controls_share_column_edges_and_row_centers() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC};

        let mut gfx = Graphics::new().unwrap();
        let mut prefs = Prefs::default();
        prefs.set_global_diameter(Some(22));
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        for (font, dpi, width, family) in [
            (10.0, 96.0, 584.0, None),
            (12.0, 144.0, 584.0, None),
            (14.0, 168.0, 366.0, None),
            (14.0, 168.0, 366.0, Some("Microsoft YaHei UI")),
        ] {
            gfx.ui_font_scale = font / 12.0;
            gfx.paint_dc_buffered(dc, 960, 380, dpi, |g, _, _| {
                let pal = &crate::theme::LIGHT_PALETTE;
                let mut hits = Vec::new();
                let mut sliders = Vec::new();
                let mut tips = Vec::new();
                let x = 12.0;
                let right = x + width;
                let mut y = 8.0;
                let periods = crate::config::HISTORY_PERIODS.map(|p| p.short_label);
                for options in [&["自动", "100%"][..], &periods[..]] {
                    let next = draw_choice_setting(g, family, pal, "趋势范围", options, 0, x, y,
                        width, &mut hits, |i| SettingsAction::SetHistoryPeriod("system:CPU".into(),
                            crate::config::HISTORY_PERIODS[i].secs as i32));
                    assert_eq!(hits[0].rect.left, right - CHOICE_WIDTH);
                    assert_eq!(hits.last().unwrap().rect.right, right);
                    assert!(hits.iter().all(|h| h.rect.top + h.rect.bottom == 2.0 * y + ROW_H));
                    assert_eq!(next - y, ROW_H);
                    y = next;
                    hits.clear();
                }
                y = draw_color_swatch_row(g, family, pal, "颜色", 0, x, y, width,
                    &mut hits, |i| SettingsAction::SetColor("system:CPU".into(), i as i32));
                assert_eq!(hits[0].rect.left, right - CHOICE_WIDTH);
                assert_eq!(hits.last().unwrap().rect.right, right);
                draw_toggle_setting(g, family, pal, "开机自动启动", true, x, y, width,
                    &mut hits, SettingsAction::ToggleLogin);
                let toggle = hits.last().unwrap().rect;
                y += ROW_H;
                draw_slider_row(g, family, pal, &prefs, "圆环直径", 22, 10, 28, SliderId::GlobalDiameter,
                    x, y, width, &mut hits, &mut sliders, &mut tips);
                let reset = hits.last().unwrap().rect;
                let track = sliders[0].track_rect;
                assert_eq!(reset.top - toggle.top, ROW_H);
                assert_eq!(reset.left + reset.right, toggle.left + toggle.right);
                assert_eq!(reset.top + reset.bottom, track.top + track.bottom);
            }).unwrap();
        }
        unsafe { let _ = DeleteDC(dc); }
    }

    #[test]
    fn style_actions_share_one_row_and_disabled_buttons_keep_their_space() {
        use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC};

        let mut gfx = Graphics::new().unwrap();
        gfx.ui_font_scale = 14.0 / 12.0;
        let dc = unsafe { CreateCompatibleDC(HDC::default()) };
        gfx.paint_dc_buffered(dc, 1100, 320, 168.0, |g, _, _| {
            let render = |prefs: &Prefs, key: &str, width: f32| {
                let mut hits = Vec::new();
                let mut tips = Vec::new();
                let bottom = draw_style_actions(g, None, &crate::theme::LIGHT_PALETTE, prefs,
                    key, 0.0, width, 0.0, None, &mut hits, &mut tips);
                assert_eq!(bottom, tips.last().unwrap().0.bottom);
                (hits, tips.into_iter().map(|(r, _)| r).collect::<Vec<_>>())
            };
            let mut prefs = Prefs::default();
            prefs.set_item_diameter("system:MEM", Some(22));
            let (hits, row) = render(&prefs, "system:CPU", 584.0);
            assert_eq!(row.len(), 3);
            assert_eq!(hits.len(), 2);
            assert_eq!(hits[0].action, SettingsAction::ResetAllStyles);
            assert_eq!(hits[1].action, SettingsAction::ApplyAll("system:CPU".into()));
            assert!(row.iter().all(|r| ((r.right - r.left) - row[0].right).abs() < 0.01));
            assert!(row.windows(2).all(|pair| (pair[1].left - pair[0].right - 8.0).abs() < 0.01));
            assert!(row.iter().all(|r| r.top == row[0].top && r.bottom - r.top == button::HEIGHT));
            assert!(row[0].top <= SECTION_HEADER_H + 8.0);

            prefs.set_item_diameter("system:CPU", Some(24));
            let (hits, enabled) = render(&prefs, "system:CPU", 584.0);
            assert_eq!(row, enabled);
            assert_eq!(hits.len(), 3);
            assert_eq!(hits[0].action, SettingsAction::RevertItem("system:CPU".into()));
            let (_, narrow) = render(&prefs, "system:CPU", 260.0);
            assert!(narrow.windows(2).all(|pair| pair[0].bottom < pair[1].top));
            let (hits, single) = render(&prefs, "weather", 366.0);
            assert!(hits.is_empty());
            assert_eq!(single.len(), 1);
        }).unwrap();
        unsafe { let _ = DeleteDC(dc); }
    }

    #[test]
    fn preview_keeps_selected_cell_in_view_without_changing_its_width() {
        assert_eq!(preview_offset(None, 180.0), 0.0);
        assert_eq!(preview_offset(Some((60.0, 100.0)), 180.0), 0.0);
        assert_eq!(preview_offset(Some((440.0, 96.0)), 180.0), 356.0);
        assert_eq!(preview_offset(Some((440.0, 200.0)), 180.0), 440.0);
    }

    #[test]
    fn wrapped_hints_reserve_space_for_words_and_explicit_line_breaks() {
        let mut gfx = Graphics::new().unwrap();
        gfx.ui_font_scale = 14.0 / 12.0;
        let hint = "任务栏显示 Windows 通知和 Token 用量";
        let height = |text, width| wrapped_height(&gfx, None, text, 11.5, width);
        let single = height(hint, 580.0);
        assert!(height(hint, 108.0) > single);
        assert!(height("Windows\n\nToken", 580.0) > single * 2.0);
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
        assert_eq!(rail_item_caption("power:pc", crate::power::BATTERY_TITLE), "电池");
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
        assert_eq!(item_icon("power:pc", crate::power::BATTERY_TITLE), Icon::PowerPc);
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
        let update = UpdateModule::new();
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
        win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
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
        let update = UpdateModule::new();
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
            Some(ALERTS_KEY.into()),
            Some("power:pc".into()),
            Some("system:CPU".into()),
            Some("system:NET".into()),
        ] {
            win.select_page(page.clone(), &prefs);
            win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
            if page.as_deref() == Some(SOURCES_KEY) {
                for action in [SettingsAction::ToggleShowUsedQuota, SettingsAction::RefreshAi, SettingsAction::SetTokenFallback(0)] {
                    assert!(win.all_body_focus.iter().any(|(_, target)| *target == input::Target::Button(action.clone())), "{action:?}");
                }
            }
            for (i, a) in win.hits.iter().enumerate() {
                for b in &win.hits[i + 1..] {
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
        // Hiding the arrows must not strand custom colors on tinted speed readings.
        win.select_page(Some("system:NET".into()), &prefs);
        for scheme in &SCHEMES {
            prefs.color_scheme = scheme.id;
            for (hide, mode) in [(false, 0), (true, 0), (true, 1), (true, 2)] {
                prefs.hide_network_arrows = hide;
                prefs.network_mode = mode;
                win.paint(dc, &gfx, &items, &prefs, &weather, &ai, &power, &update);
                let has = |action| win.all_body_focus.iter().any(|(_, target)| {
                    matches!(target, input::Target::Button(a) if a == &action)
                });
                let colors = !hide || (scheme.id == crate::theme::PRISM && !crate::theme::system_high_contrast());
                assert_eq!(has(SettingsAction::SetNetworkArrowWeight(0)), !hide);
                assert_eq!(has(SettingsAction::SetNetworkArrowColorMode(1)), colors);
                assert_eq!(has(SettingsAction::SetNetworkUpColor(1)), colors && mode != 1);
                assert_eq!(has(SettingsAction::SetNetworkDownColor(1)), colors && mode != 2);
            }
        }
        unsafe {
            let _ = ReleaseDC(win.hwnd, dc);
        }
    }

    #[test]
    fn update_card_renders_all_states_without_overlap_at_narrow_width() {
        use crate::update::{ReleaseAsset, ReleaseInfo};
        use windows::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
        let mut gfx = Graphics::new().unwrap();
        let mut prefs = Prefs::default();
        prefs.ui_font_size = 14;
        gfx.ui_font_scale = prefs.ui_font_scale();
        let weather = WeatherModule::new(&prefs);
        let ai = AiModule::new();
        let power = crate::power::PowerModule::new();
        let hinst = unsafe { GetModuleHandleW(None).unwrap() };
        let cls = "StatBarUpdateCardTestCls";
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
        let scale = unsafe { GetDpiForWindow(win.hwnd) }.max(96) as f32 / 96.0;
        unsafe {
            MoveWindow(win.hwnd, 0, 0, (716.0 * scale) as i32, (440.0 * scale) as i32, false)
                .unwrap();
        }
        let sample_release = ReleaseInfo {
            version: "0.2.0-rc.1".into(),
            tag_name: "v0.2.0-rc.1".into(),
            prerelease: true,
            published_date: Some("2026-12-25".into()),
            notes_summary: "- 新增应用内自动检查与一键校验更新\n- 支持预发布版频道切换与忽略指定版本\n- 优化窄窗口下的多行排版与按钮折行".into(),
            html_url: "https://github.com/yangxiaopeipei/statbar/releases/tag/v0.2.0-rc.1".into(),
            portable_asset: Some(ReleaseAsset {
                name: "StatBar_0.2.0-rc.1_x64-portable.zip".into(),
                download_url: "https://github.com/yangxiaopeipei/statbar/releases/download/v0.2.0-rc.1/StatBar_0.2.0-rc.1_x64-portable.zip".into(),
                size: 2_600_000,
            }),
            checksum_asset: Some(ReleaseAsset {
                name: "SHA256SUMS.txt".into(),
                download_url: "https://github.com/yangxiaopeipei/statbar/releases/download/v0.2.0-rc.1/SHA256SUMS.txt".into(),
                size: 120,
            }),
        };
        let dc = unsafe { GetDC(win.hwnd) };
        let mut update = UpdateModule::new();
        let states = [
            (UpdateState::Idle, true, None),
            (UpdateState::Checking, true, None),
            (UpdateState::UpToDate, true, None),
            (UpdateState::Available(sample_release.clone()), true, None),
            (UpdateState::Available(sample_release.clone()), true, Some("0.2.0-rc.1".into())),
            (UpdateState::Available(sample_release.clone()), false, None),
            (
                UpdateState::Downloading {
                    release: sample_release.clone(),
                    downloaded: 1_300_000,
                    total: Some(2_600_000),
                },
                true,
                None,
            ),
            (UpdateState::Verifying(sample_release.clone()), true, None),
            (
                UpdateState::Error {
                    message: "安全校验未通过：下载的安装包与官方校验信息不一致，已停止更新。".into(),
                    release: Some(sample_release.clone()),
                },
                true,
                None,
            ),
        ];
        for (state, writable, skipped) in states {
            update.state = state.clone();
            update.install_dir_writable = writable;
            prefs.skipped_version = skipped;
            win.selected = None;
            win.scroll_y = 0.0;
            win.reveal_updates_pending = true;
            win.paint(dc, &gfx, &[], &prefs, &weather, &ai, &power, &update);
            win.paint(dc, &gfx, &[], &prefs, &weather, &ai, &power, &update);
            assert!(win.scroll_y > 0.0, "reveal_updates_pending should scroll update card into view");

            for (i, a) in win.hits.iter().enumerate() {
                for b in &win.hits[i + 1..] {
                    let overlap_x = a.rect.left.max(b.rect.left) < a.rect.right.min(b.rect.right);
                    let overlap_y = a.rect.top.max(b.rect.top) < a.rect.bottom.min(b.rect.bottom);
                    assert!(
                        !(overlap_x && overlap_y),
                        "overlapping controls for update state {:?}: {:?} ({:?}) vs {:?} ({:?})",
                        state, a.action, a.rect, b.action, b.rect
                    );
                }
            }
            assert!(win.all_body_focus.iter().any(|(_, t)| *t == input::Target::Button(SettingsAction::ToggleAutoCheckUpdates)));
            assert!(win.all_body_focus.iter().any(|(_, t)| *t == input::Target::Button(SettingsAction::ToggleIncludePrerelease)));
            match &state {
                UpdateState::Available(_) if writable && prefs.skipped_version.is_none() => {
                    assert!(win.all_body_focus.iter().any(|(_, t)| *t == input::Target::Button(SettingsAction::StartUpdate)));
                    assert!(win.all_body_focus.iter().any(|(_, t)| *t == input::Target::Button(SettingsAction::OpenReleasePage)));
                    assert!(win.all_body_focus.iter().any(|(_, t)| matches!(t, input::Target::Button(SettingsAction::SkipUpdateVersion(_)))));
                }
                UpdateState::Available(_) if prefs.skipped_version.is_some() => {
                    assert!(win.all_body_focus.iter().any(|(_, t)| *t == input::Target::Button(SettingsAction::ClearSkippedVersion)));
                }
                UpdateState::Available(_) if !writable => {
                    assert!(!win.all_body_focus.iter().any(|(_, t)| *t == input::Target::Button(SettingsAction::StartUpdate)));
                    assert!(win.all_body_focus.iter().any(|(_, t)| *t == input::Target::Button(SettingsAction::OpenReleasePage)));
                }
                UpdateState::Downloading { .. } => {
                    assert!(win.all_body_focus.iter().any(|(_, t)| *t == input::Target::Button(SettingsAction::CancelUpdate)));
                }
                _ => {}
            }
        }
        unsafe {
            let _ = ReleaseDC(win.hwnd, dc);
        }
    }
}
