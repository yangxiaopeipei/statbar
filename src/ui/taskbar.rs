use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{Interface, PCWSTR, VARIANT};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{
    AccessibleObjectFromWindow, CUIAutomation, IAccessible, IUIAutomation, IUIAutomationCondition,
    TreeScope_Descendants, UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId,
    UIA_ControlTypePropertyId, UIA_EditControlTypeId, UIA_ListItemControlTypeId,
    UIA_MenuItemControlTypeId, UIA_RadioButtonControlTypeId,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, FindWindowExW, FindWindowW, GetParent, GetWindow,
    GetWindowRect, IsWindow, IsWindowVisible, PostMessageW, SetWindowPos, ShowWindow, GW_HWNDPREV,
    HWND_TOPMOST, OBJID_CLIENT, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WM_APP, WS_CHILD,
    WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::config::Prefs;
use crate::theme::{
    hex_color, hex_with_alpha, palette_with_scheme, system_contrast_colors, system_high_contrast,
    system_taskbar_light,
};
use crate::ui::meter::{
    cell_rect, draw_strip_item, fill_shape, paint_strip_cell, strip_colors, StripItem,
};
use crate::ui::{to_wide, Graphics};

pub const WM_SCAN_DONE: u32 = WM_APP + 10;
const MIN_MORE_WIDTH: f32 = 24.0;
const COMPACT_MORE_WIDTH: f32 = 14.0;
const MIN_ENTRY_WIDTH: f32 = 18.0;
const BAND_PAD: f32 = 2.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Slot {
    pub x: i32,
    pub width: i32,
}

#[derive(Debug, Clone)]
pub struct LaidOutCell {
    pub key: String,
    pub x: f32,
    pub cell_w: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitTarget {
    Item(String),
    MoreButton,
    None,
}

#[derive(Default)]
struct ScanResult {
    taskbar_raw: isize,
    bounds: (i32, i32, i32, i32),
    slot: Slot,
}

pub struct TaskbarBand {
    pub hwnd: HWND,
    shell: HWND,
    host_hwnd: HWND,
    class_name: Vec<u16>,
    page: usize,
    pages: usize,
    align_right: bool,
    native_slot: bool,
    scanned_bounds: (i32, i32, i32, i32),
    slot: Slot,
    last_rect: (i32, i32, i32, i32),
    scanning: bool,
    next_scan: Option<Instant>,
    pending_scan: Arc<Mutex<Option<ScanResult>>>,
    pub dpi: f32,
    pub phys_w: i32,
    pub phys_h: i32,
    pub layout: Vec<LaidOutCell>,
    pub show_more: bool,
    pub more_x: f32,
    more_w: f32,
    pub hovered: HitTarget,
    pub active_key: Option<String>,
    pub drag_key: Option<String>,
    pub drag_insert_x: Option<f32>,
    pub detached_no_space: bool,
    started_at: Instant,
}

impl TaskbarBand {
    pub fn new(host_hwnd: HWND, class_name: &str) -> Self {
        Self {
            hwnd: HWND::default(),
            shell: HWND::default(),
            host_hwnd,
            class_name: to_wide(class_name),
            page: 0,
            pages: 1,
            align_right: false,
            native_slot: false,
            scanned_bounds: (0, 0, 0, 0),
            slot: Slot::default(),
            last_rect: (0, 0, 0, 0),
            scanning: false,
            next_scan: None,
            pending_scan: Arc::new(Mutex::new(None)),
            dpi: 96.0,
            phys_w: 0,
            phys_h: 0,
            layout: Vec::new(),
            show_more: false,
            more_x: 0.0,
            more_w: 0.0,
            hovered: HitTarget::None,
            active_key: None,
            drag_key: None,
            drag_insert_x: None,
            detached_no_space: false,
            started_at: Instant::now(),
        }
    }

    pub fn is_attached(&self) -> bool {
        !self.hwnd.0.is_null() && unsafe { IsWindow(self.hwnd).as_bool() }
    }

    /// Actual strip height at the shell DPI, or no live sample while detached.
    pub fn preview_height(&self) -> Option<f32> {
        (!self.hwnd.0.is_null() && self.phys_h > 0 && self.dpi.is_finite() && self.dpi > 0.0)
            .then(|| self.phys_h as f32 * 96.0 / self.dpi)
    }

    pub fn has_visible_weather(&self) -> bool {
        self.layout.iter().any(|c| c.key == "weather")
    }

    pub fn turn_page(&mut self, step: isize) {
        if self.pages <= 1 {
            return;
        }
        let p = self.page as isize + step;
        self.page = p.rem_euclid(self.pages as isize) as usize;
    }

    pub fn on_scan_done(&mut self) {
        self.scanning = false;
        let res = self.pending_scan.lock().ok().and_then(|mut g| g.take());
        if let Some(r) = res {
            if self.shell.0 as isize == r.taskbar_raw
                && !self.native_slot
                && self.scanned_bounds == r.bounds
            {
                self.slot = r.slot;
                self.align_right = r.slot.x > 0;
                self.next_scan = Some(Instant::now() + Duration::from_millis(700));
            }
        }
    }

    pub fn refresh(
        &mut self,
        gfx: &Graphics,
        items: &[StripItem],
        prefs: &Prefs,
        wnd_param: *const c_void,
    ) {
        let taskbar = find_target_taskbar(prefs.taskbar_target);

        if self.shell != taskbar
            || (!self.hwnd.0.is_null() && !unsafe { IsWindow(self.hwnd).as_bool() })
        {
            self.detach();
            self.shell = taskbar;
            self.next_scan = None;
            self.slot = Slot::default();
        }

        if items.is_empty() || taskbar.0.is_null() {
            self.detached_no_space = false;
            self.detach();
            return;
        }

        let mut rect = RECT::default();
        if unsafe { GetWindowRect(taskbar, &mut rect) }.is_err() {
            self.detach();
            return;
        }
        let bar_w = rect.right - rect.left;
        let bar_h = rect.bottom - rect.top;
        if bar_h >= bar_w || bar_h < 20 {
            self.detach();
            return;
        }

        let raw_dpi = unsafe { GetDpiForWindow(taskbar) };
        let dpi = if raw_dpi >= 96 { raw_dpi as f32 } else { 96.0 };
        let scale = (dpi / 96.0).max(1.0);
        self.dpi = dpi;

        // Check Win11 centered taskbar via visible Start window on the left.
        let start_cls = to_wide("Start");
        let start = unsafe {
            FindWindowExW(
                taskbar,
                HWND::default(),
                PCWSTR(start_cls.as_ptr()),
                PCWSTR::null(),
            )
        }
        .unwrap_or_default();
        let mut start_rect = RECT::default();
        if !start.0.is_null()
            && unsafe { IsWindowVisible(start).as_bool() }
            && unsafe { GetWindowRect(start, &mut start_rect) }.is_ok()
            && (start_rect.left - rect.left) as f32 > 90.0 * scale
        {
            self.native_slot = true;
            self.align_right = false;
            self.slot = Slot {
                x: 0,
                width: start_rect.left - rect.left,
            };
        } else {
            let bounds = (rect.left, rect.right, rect.top, rect.bottom);
            if self.native_slot || self.scanned_bounds != bounds {
                self.native_slot = false;
                self.slot = Slot::default();
                self.next_scan = None;
                self.scanned_bounds = bounds;
            }
            let due = self.next_scan.map_or(true, |t| Instant::now() >= t);
            if !self.scanning && due {
                self.start_scan(taskbar, rect);
            }
        }

        let pad = (7.0 * scale).ceil() as i32;
        let available = self.slot.width - 2 * pad;
        let needed = 2.0 * BAND_PAD
            + MIN_ENTRY_WIDTH
            + if items.len() > 1 {
                COMPACT_MORE_WIDTH
            } else {
                0.0
            };
        if (available as f32) < needed * scale {
            self.detached_no_space = !self.scanning;
            self.detach();
            return;
        }
        self.detached_no_space = false;

        if self.hwnd.0.is_null() {
            let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
            let created = unsafe {
                CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_NOACTIVATE,
                    PCWSTR(self.class_name.as_ptr()),
                    PCWSTR::null(),
                    WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                    0,
                    0,
                    1,
                    bar_h,
                    taskbar,
                    None,
                    hinst,
                    Some(wnd_param),
                )
            };
            match created {
                Ok(hwnd) if !hwnd.0.is_null() => {
                    let parent = unsafe { GetParent(hwnd) }.unwrap_or_default();
                    if parent != taskbar {
                        let _ = unsafe { DestroyWindow(hwnd) };
                        return;
                    }
                    self.hwnd = hwnd;
                }
                _ => return,
            }
        }

        let font = prefs.font_size.clamp(8, 14) as f32;
        let more_digits = items.len().to_string();
        let widest_label = format!("{more_digits}/{more_digits}");
        let preferred_more = Self::page_format(gfx, prefs)
            .map(|fmt| gfx.measure_text_width(&widest_label, &fmt) + 8.0)
            .unwrap_or(font * 3.0)
            .max(MIN_MORE_WIDTH);
        let widths: Vec<_> = items
            .iter()
            .map(|item| {
                (
                    item.measured_cell_width(gfx, prefs, bar_h as f32 / scale),
                    prefs.gap_after(&item.key) as f32,
                )
            })
            .collect();
        let logical_w =
            self.compute_layout(items, &widths, available as f32 / scale, preferred_more);
        let w = available.min((logical_w * scale).ceil() as i32).max(1);
        let x = self.slot.x + pad + if self.align_right { available - w } else { 0 };
        let h = bar_h;

        let needs_pos = self.last_rect != (x, 0, w, h)
            || unsafe { GetWindow(self.hwnd, GW_HWNDPREV) }
                .map(|prev| !prev.0.is_null())
                .unwrap_or(false);
        if needs_pos {
            let ok = unsafe {
                SetWindowPos(
                    self.hwnd,
                    HWND::default(),
                    x,
                    0,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
            };
            if ok.is_err() {
                self.detach();
                return;
            }
            self.last_rect = (x, 0, w, h);
        }
        self.phys_w = w;
        self.phys_h = h;
        self.render(gfx, items, prefs);
    }

    fn page_format(
        gfx: &Graphics,
        prefs: &Prefs,
    ) -> windows::core::Result<windows::Win32::Graphics::DirectWrite::IDWriteTextFormat> {
        let family = prefs.typeface.as_deref();
        gfx.text_format(
            family,
            prefs.font_size.clamp(8, 14) as f32,
            gfx.resolve_strip_weight(family, prefs.strip_weight),
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        )
    }

    pub fn render(&self, gfx: &Graphics, items: &[StripItem], prefs: &Prefs) {
        if self.hwnd.0.is_null() || self.phys_w <= 0 || self.phys_h <= 0 {
            return;
        }
        let light = system_taskbar_light();
        let animate_secs = self.started_at.elapsed().as_secs_f32();
        let _ = gfx.paint_layered(
            self.hwnd,
            self.phys_w,
            self.phys_h,
            self.dpi,
            None,
            |g, dip_w, dip_h| {
                // Layered windows need nonzero alpha for hit-testing, including the gaps.
                let system = system_contrast_colors();
                if let Some(rect) = cell_rect(0.0, 0.0, dip_w, dip_h) {
                    let bg = system.map_or_else(
                        || hex_with_alpha("#000000", 1.0 / 255.0),
                        |sys| hex_color(sys.canvas),
                    );
                    fill_shape(g, &rect, 0.0, bg);
                }

                for cell in &self.layout {
                    if let Some(item) = items.iter().find(|it| it.key == cell.key) {
                        let hovered = matches!(&self.hovered, HitTarget::Item(k) if k == &cell.key);
                        let active = self.active_key.as_deref() == Some(cell.key.as_str())
                            || self.drag_key.as_deref() == Some(cell.key.as_str());
                        draw_strip_item(
                            g,
                            item,
                            prefs,
                            cell.x,
                            0.0,
                            cell.cell_w,
                            dip_h,
                            light,
                            hovered,
                            active,
                            animate_secs,
                        );
                    }
                }

                if self.show_more {
                    let hovered = self.hovered == HitTarget::MoreButton;
                    let colors = strip_colors(prefs.color_scheme, light, hovered, false);
                    if let Some(rect) = cell_rect(self.more_x, 1.0, self.more_w, dip_h - 2.0) {
                        paint_strip_cell(g, &rect, colors);
                        if let Ok(fmt) = Self::page_format(g, prefs) {
                            let counter = format!("{}/{}", self.page + 1, self.pages);
                            let label = if g.measure_text_width(&counter, &fmt) + 4.0 <= self.more_w
                            {
                                counter.as_str()
                            } else {
                                "›"
                            };
                            g.draw_text_tabular(label, &fmt, rect, colors.ink);
                        }
                    }
                }

                if let Some(ix) = self.drag_insert_x {
                    let top = ((dip_h - 26.0) * 0.5).max(2.0);
                    let left = (ix - 1.0).clamp(0.0, (dip_w - 2.0).max(0.0));
                    if let Some(rect) = cell_rect(left, top, dip_w.min(2.0), dip_h - 2.0 * top) {
                        let ink = if let Some(sys) = system {
                            hex_color(sys.ink)
                        } else {
                            strip_colors(prefs.color_scheme, light, false, false).ink
                        };
                        fill_shape(g, &rect, 1.0, ink);
                    }
                }
            },
        );
    }

    pub fn hit_test(&self, phys_x: i32) -> HitTarget {
        let dip_x = phys_x as f32 / (self.dpi / 96.0).max(1.0);
        if self.show_more && (self.more_x..self.more_x + self.more_w).contains(&dip_x) {
            return HitTarget::MoreButton;
        }
        for cell in &self.layout {
            if (cell.x..cell.x + cell.cell_w).contains(&dip_x) {
                return HitTarget::Item(cell.key.clone());
            }
        }
        HitTarget::None
    }

    /// Screen-space bounding rect of a visible cell for anchoring its detail popup or tooltip.
    pub fn item_screen_rect(&self, key: &str) -> Option<RECT> {
        let cell = self.layout.iter().find(|c| c.key == key)?;
        let mut wr = RECT::default();
        if unsafe { GetWindowRect(self.hwnd, &mut wr) }.is_err() {
            return None;
        }
        let scale = (self.dpi / 96.0).max(1.0);
        Some(RECT {
            left: wr.left + (cell.x * scale).round() as i32,
            top: wr.top,
            right: wr.left + ((cell.x + cell.cell_w) * scale).round() as i32,
            bottom: wr.bottom,
        })
    }

    pub fn more_screen_rect(&self) -> Option<RECT> {
        if !self.show_more {
            return None;
        }
        let mut wr = RECT::default();
        if unsafe { GetWindowRect(self.hwnd, &mut wr) }.is_err() {
            return None;
        }
        let scale = (self.dpi / 96.0).max(1.0);
        Some(RECT {
            left: wr.left + (self.more_x * scale).round() as i32,
            top: wr.top,
            right: wr.left + ((self.more_x + self.more_w) * scale).round() as i32,
            bottom: wr.bottom,
        })
    }

    pub fn taskbar_screen_rect(&self) -> Option<RECT> {
        if self.shell.0.is_null() {
            return None;
        }
        let mut wr = RECT::default();
        unsafe { GetWindowRect(self.shell, &mut wr) }.ok().map(|_| wr)
    }

    pub fn page_info(&self) -> (usize, usize) {
        (self.page, self.pages)
    }

    pub fn drag_target(&self, phys_x: i32) -> Option<(String, bool, f32)> {
        if self.layout.is_empty() {
            return None;
        }
        let dip_x = phys_x as f32 / (self.dpi / 96.0).max(1.0);
        for cell in &self.layout {
            let mid = cell.x + cell.cell_w * 0.5;
            if dip_x < mid {
                return Some((cell.key.clone(), false, cell.x));
            }
        }
        let last = self.layout.last()?;
        Some((last.key.clone(), true, last.x + last.cell_w))
    }

    fn compute_layout(
        &mut self,
        items: &[StripItem],
        widths: &[(f32, f32)],
        available: f32,
        preferred_more: f32,
    ) -> f32 {
        let pack = pack_pages(widths, available, preferred_more);
        self.pages = pack.pages.len().max(1);
        self.page = self.page.min(self.pages - 1);
        self.show_more = self.pages > 1;
        self.more_w = pack.more;
        self.layout.clear();
        if let Some(page) = pack.pages.get(self.page) {
            self.layout.extend(page.iter().map(|cell| LaidOutCell {
                key: items[cell.index].key.clone(),
                x: cell.x,
                cell_w: cell.width,
            }));
        }
        let used = self
            .layout
            .last()
            .map_or(BAND_PAD, |cell| cell.x + cell.cell_w);
        self.more_x = if self.show_more {
            pack.cap + BAND_PAD
        } else {
            used
        };
        if self.show_more {
            available
        } else {
            used + BAND_PAD
        }
    }

    fn start_scan(&mut self, taskbar: HWND, bar: RECT) {
        self.scanning = true;
        let pending = Arc::clone(&self.pending_scan);
        let host_raw = self.host_hwnd.0 as isize;
        let tb_raw = taskbar.0 as isize;
        let pid = std::process::id();
        std::thread::spawn(move || {
            let slot = probe_taskbar_slot(HWND(tb_raw as *mut c_void), bar, pid);
            if let Ok(mut g) = pending.lock() {
                *g = Some(ScanResult {
                    taskbar_raw: tb_raw,
                    bounds: (bar.left, bar.right, bar.top, bar.bottom),
                    slot,
                });
            }
            unsafe {
                let _ = PostMessageW(
                    HWND(host_raw as *mut c_void),
                    WM_SCAN_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    pub fn detach(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
        self.last_rect = (0, 0, 0, 0);
        self.phys_w = 0;
        self.phys_h = 0;
        self.layout.clear();
        self.show_more = false;
        self.more_x = 0.0;
        self.more_w = 0.0;
        self.hovered = HitTarget::None;
    }
}

#[derive(Debug, Clone, Copy)]
struct PackedCell {
    index: usize,
    x: f32,
    width: f32,
}

struct PagePack {
    pages: Vec<Vec<PackedCell>>,
    cap: f32,
    more: f32,
}

fn pack_pages(widths: &[(f32, f32)], available: f32, preferred_more: f32) -> PagePack {
    let (mut pages, mut more) = (Vec::new(), 0.0);
    let inner = (available - BAND_PAD * 2.0).max(0.0);
    let preferred: f32 = widths
        .iter()
        .enumerate()
        .map(|(i, &(w, gap))| w + if i + 1 < widths.len() { gap } else { 0.0 })
        .sum();
    if widths.len() > 1 && preferred > inner {
        // Prefer a counter, but allow a narrow arrow entry rather than losing a page.
        more = preferred_more
            .max(MIN_MORE_WIDTH)
            .min((inner - MIN_ENTRY_WIDTH).max(0.0));
    }
    let cap = inner - more;
    let mut page = Vec::new();
    let mut used = 0.0;
    for (i, &(width, _)) in widths.iter().enumerate() {
        let width = width.min(cap);
        let gap = if page.is_empty() {
            0.0
        } else {
            widths[i - 1].1
        };
        if !page.is_empty() && used + gap + width > cap {
            pages.push(std::mem::take(&mut page));
            used = 0.0;
        } else {
            used += gap;
        }
        page.push(PackedCell {
            index: i,
            x: BAND_PAD + used,
            width,
        });
        used += width;
    }
    if !page.is_empty() {
        pages.push(page);
    }
    PagePack { pages, cap, more }
}

impl Drop for TaskbarBand {
    fn drop(&mut self) {
        self.detach();
    }
}

fn find_target_taskbar(target: i32) -> HWND {
    if target == 1 {
        let sec_cls = to_wide("Shell_SecondaryTrayWnd");
        if let Ok(sec) = unsafe { FindWindowW(PCWSTR(sec_cls.as_ptr()), PCWSTR::null()) } {
            if !sec.0.is_null() {
                return sec;
            }
        }
    }
    let tray_cls = to_wide("Shell_TrayWnd");
    unsafe { FindWindowW(PCWSTR(tray_cls.as_ptr()), PCWSTR::null()) }.unwrap_or_default()
}

/// Lightweight themed Direct2D layered tooltip for taskbar strip items.
pub struct BandTooltip {
    hwnd: HWND,
    class_name: Vec<u16>,
    visible: bool,
}

impl BandTooltip {
    pub fn new(class_name: &str) -> Self {
        Self {
            hwnd: HWND::default(),
            class_name: to_wide(class_name),
            visible: false,
        }
    }

    pub fn hide(&mut self) {
        if self.visible && !self.hwnd.0.is_null() {
            self.visible = false;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn show(
        &mut self,
        gfx: &Graphics,
        prefs: &Prefs,
        title: &str,
        hint: &str,
        anchor: RECT,
    ) {
        if self.hwnd.0.is_null() {
            let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
            if let Ok(hwnd) = unsafe {
                CreateWindowExW(
                    WS_EX_LAYERED
                        | WS_EX_TOOLWINDOW
                        | WS_EX_TOPMOST
                        | WS_EX_NOACTIVATE
                        | WS_EX_TRANSPARENT,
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
                    None,
                )
            } {
                self.hwnd = hwnd;
            }
        }
        if self.hwnd.0.is_null() {
            return;
        }
        let target = POINT {
            x: (anchor.left + anchor.right) / 2,
            y: (anchor.top + anchor.bottom) / 2,
        };
        let mon = unsafe { MonitorFromPoint(target, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
            return;
        }
        let (mut dx, mut dy) = (0u32, 0u32);
        let _ = unsafe { GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) };
        let dpi = if dx >= 96 { dx as f32 } else { 96.0 };
        let scale = dpi / 96.0;

        let pal = palette_with_scheme(prefs.theme_mode, prefs.color_scheme);
        let family = prefs.typeface.as_deref();
        let title_sz = 12.0 * gfx.ui_font_scale;
        let hint_sz = 11.0 * gfx.ui_font_scale;
        let Ok(title_fmt) = gfx.text_format(
            family,
            title_sz,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ) else {
            return;
        };
        let Ok(hint_fmt) = gfx.text_format(
            family,
            hint_sz,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        ) else {
            return;
        };

        let lines: Vec<&str> = hint
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let pad_x = 10.0;
        let pad_y = 7.0;
        let title_h = (title_sz + 5.0).max(17.0);
        let line_h = (hint_sz + 5.0).max(16.0);
        let mut text_w = gfx.measure_text_width(title, &title_fmt);
        for line in &lines {
            text_w = text_w.max(gfx.measure_text_width(line, &hint_fmt));
        }
        let box_w = (text_w + pad_x * 2.0).clamp(80.0, 300.0);
        let box_h = pad_y * 2.0 + title_h + if lines.is_empty() { 0.0 } else { 2.0 + line_h * lines.len() as f32 };
        let phys_w = (box_w * scale).ceil() as i32;
        let phys_h = (box_h * scale).ceil() as i32;

        let work = mi.rcWork;
        let gap = (6.0 * scale).round() as i32;
        let x = (target.x - phys_w / 2).clamp(work.left + 4, (work.right - phys_w - 4).max(work.left));
        let above = anchor.top - gap - phys_h;
        let below = anchor.bottom + gap;
        let y = if above >= work.top + 4 {
            above
        } else {
            below.clamp(work.top + 4, (work.bottom - phys_h - 4).max(work.top))
        };
        let origin = POINT { x, y };

        let _ = unsafe {
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                origin.x,
                origin.y,
                phys_w,
                phys_h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        };
        let _ = gfx.paint_layered(self.hwnd, phys_w, phys_h, dpi, Some(origin), |g, w, h| {
            let rect = D2D_RECT_F {
                left: 0.5,
                top: 0.5,
                right: w - 0.5,
                bottom: h - 0.5,
            };
            if system_high_contrast() {
                g.contrast_panel(
                    D2D_RECT_F { left: 0.0, top: 0.0, right: w, bottom: h },
                    pal.shell_border,
                    pal.card,
                );
            } else {
                let rr = D2D1_ROUNDED_RECT { rect, radiusX: 6.0, radiusY: 6.0 };
                if let Ok(bg) = g.brush(hex_color(pal.card)) {
                    unsafe { g.dc_target.FillRoundedRectangle(&rr, &bg); }
                }
                if let Ok(bd) = g.brush(hex_color(pal.shell_border)) {
                    unsafe { g.dc_target.DrawRoundedRectangle(&rr, &bd, 1.0, None); }
                }
            }
            let title_r = D2D_RECT_F {
                left: pad_x,
                top: pad_y,
                right: w - pad_x,
                bottom: pad_y + title_h,
            };
            g.draw_text(title, &title_fmt, title_r, hex_color(pal.ink));
            let mut ly = title_r.bottom + 2.0;
            for line in &lines {
                let lr = D2D_RECT_F {
                    left: pad_x,
                    top: ly,
                    right: w - pad_x,
                    bottom: ly + line_h,
                };
                g.draw_text(line, &hint_fmt, lr, hex_color(pal.muted));
                ly += line_h;
            }
        });
        self.visible = true;
    }
}

impl Drop for BandTooltip {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
    }
}

pub fn largest_gap(width: i32, occupied: &[(i32, i32)]) -> Slot {
    let mut blocks: Vec<(i32, i32)> = occupied.to_vec();
    blocks.sort_by_key(|b| b.0);
    blocks.push((width, width));
    let mut end = 0;
    let mut best_start = 0;
    let mut best_w = 0;
    for (left, right) in blocks {
        if left - end > best_w {
            best_start = end;
            best_w = left - end;
        }
        end = end.max(right);
    }
    Slot {
        x: best_start,
        width: best_w,
    }
}

pub fn trailing_gap(left: i32, right: i32, buttons: &[(i32, i32)]) -> Slot {
    let mut edge = left;
    for &(b_left, b_right) in buttons {
        if b_right <= b_left || b_left < left - 2 || b_right > right {
            return Slot::default();
        }
        edge = edge.max(b_right);
    }
    Slot {
        x: edge,
        width: (right - edge).max(0),
    }
}

fn descend(mut root: HWND, classes: &[&str]) -> HWND {
    for cls in classes {
        if root.0.is_null() {
            break;
        }
        let wcls = to_wide(cls);
        root =
            unsafe { FindWindowExW(root, HWND::default(), PCWSTR(wcls.as_ptr()), PCWSTR::null()) }
                .unwrap_or_default();
    }
    root
}

fn probe_taskbar_slot(taskbar: HWND, bar: RECT, self_pid: u32) -> Slot {
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let result = probe_taskbar_slot_inner(taskbar, bar, self_pid);
    if com_ok {
        unsafe { CoUninitialize() };
    }
    result
}

fn probe_taskbar_slot_inner(taskbar: HWND, bar: RECT, self_pid: u32) -> Slot {
    let notify_cls = to_wide("TrayNotifyWnd");
    let notify = unsafe {
        FindWindowExW(
            taskbar,
            HWND::default(),
            PCWSTR(notify_cls.as_ptr()),
            PCWSTR::null(),
        )
    }
    .unwrap_or_default();

    // Classic Explorer taskbar: MSAA client on MSTaskListWClass
    let list = descend(
        taskbar,
        &["ReBarWindow32", "MSTaskSwWClass", "MSTaskListWClass"],
    );
    if !list.0.is_null() {
        let mut task_rect = RECT::default();
        let mut tray_rect = RECT::default();
        if unsafe { GetWindowRect(list, &mut task_rect) }.is_ok()
            && !notify.0.is_null()
            && unsafe { GetWindowRect(notify, &mut tray_rect) }.is_ok()
        {
            return probe_msaa_gap(list, bar, task_rect, tray_rect);
        }
    }

    // Modern XAML taskbar (Win11 left-aligned etc.): UI Automation
    probe_uia_gap(taskbar, notify, bar, self_pid)
}

fn probe_msaa_gap(list: HWND, bar: RECT, task: RECT, tray: RECT) -> Slot {
    let mut ptr: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        AccessibleObjectFromWindow(list, OBJID_CLIENT.0 as u32, &IAccessible::IID, &mut ptr)
    };
    if hr.is_err() || ptr.is_null() {
        return Slot::default();
    }
    let acc: IAccessible = unsafe { Interface::from_raw(ptr) };
    let count = unsafe { acc.accChildCount() }.unwrap_or(0);
    if !(1..=512).contains(&count) {
        return Slot::default();
    }
    let mut buttons = Vec::with_capacity(count as usize);
    for i in 1..=count {
        let mut x = 0i32;
        let mut y = 0i32;
        let mut w = 0i32;
        let mut h = 0i32;
        let child_id = VARIANT::from(i);
        if unsafe { acc.accLocation(&mut x, &mut y, &mut w, &mut h, &child_id) }.is_err() {
            return Slot::default();
        }
        if w <= 0 || h <= 0 || y >= bar.bottom || y + h <= bar.top {
            return Slot::default();
        }
        buttons.push((x - bar.left, x + w - bar.left));
    }
    let end = task.right.min(tray.left) - bar.left;
    trailing_gap(task.left - bar.left, end, &buttons)
}

fn probe_uia_gap(taskbar: HWND, notify: HWND, bar: RECT, self_pid: u32) -> Slot {
    let Ok(uia): windows::core::Result<IUIAutomation> =
        (unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) })
    else {
        return Slot::default();
    };
    let Ok(root) = (unsafe { uia.ElementFromHandle(taskbar) }) else {
        return Slot::default();
    };
    let control_types = [
        UIA_ButtonControlTypeId,
        UIA_MenuItemControlTypeId,
        UIA_CheckBoxControlTypeId,
        UIA_EditControlTypeId,
        UIA_ListItemControlTypeId,
        UIA_RadioButtonControlTypeId,
    ];
    let mut cond: Option<IUIAutomationCondition> = None;
    for ct in control_types {
        if let Ok(c) = unsafe {
            uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(ct.0 as i32))
        } {
            cond = match cond {
                None => Some(c),
                Some(prev) => unsafe { uia.CreateOrCondition(&prev, &c) }.ok(),
            };
        }
    }
    let Some(filter) = cond else {
        return Slot::default();
    };
    let Ok(found) = (unsafe { root.FindAll(TreeScope_Descendants, &filter) }) else {
        return Slot::default();
    };
    let len = unsafe { found.Length() }.unwrap_or(0);
    let mut occupied = Vec::new();
    for i in 0..len {
        let Ok(el) = (unsafe { found.GetElement(i) }) else {
            continue;
        };
        if unsafe { el.CurrentProcessId() }.unwrap_or(0) as u32 == self_pid {
            continue;
        }
        if unsafe { el.CurrentIsOffscreen() }
            .map(|b| b.as_bool())
            .unwrap_or(false)
        {
            continue;
        }
        if let Ok(r) = unsafe { el.CurrentBoundingRectangle() } {
            let w = r.right - r.left;
            if w > 2
                && r.top < bar.bottom
                && r.bottom > bar.top
                && r.left >= bar.left
                && r.right <= bar.right
            {
                occupied.push((r.left - bar.left, r.right - bar.left));
            }
        }
    }
    if occupied.len() < 2 {
        return Slot::default();
    }
    let mut tray_rect = RECT::default();
    if !notify.0.is_null() && unsafe { GetWindowRect(notify, &mut tray_rect) }.is_ok() {
        occupied.push((tray_rect.left - bar.left, bar.right - bar.left));
    }
    largest_gap(bar.right - bar.left, &occupied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overwide_cell_never_erases_other_pages_or_navigation() {
        let layout = pack_pages(&[(160.0, 32.0), (27.0, 6.0), (30.0, 8.0)], 88.0, 28.0);
        assert_eq!(layout.pages.len(), 3);
        assert_eq!(layout.more, 28.0);
        assert_eq!(layout.pages[0][0].width, 56.0);
        assert_eq!(layout.pages[1][0].index, 1);
        assert_eq!(layout.pages[2][0].index, 2);
        for page in layout.pages {
            assert!(page
                .iter()
                .all(|c| c.x >= BAND_PAD && c.x + c.width <= layout.cap + BAND_PAD));
        }
    }

    #[test]
    fn exact_fit_ignores_final_gap_and_leaves_no_extra_page() {
        let layout = pack_pages(&[(30.0, 4.0), (30.0, 32.0)], 68.0, 26.0);
        assert_eq!(layout.pages.len(), 1);
        assert_eq!(layout.more, 0.0);
        assert_eq!(layout.pages[0][1].x, 36.0);
    }

    #[test]
    fn compact_page_control_keeps_its_boundary_clickable_at_fractional_dpi() {
        let layout = pack_pages(&[(90.0, 6.0), (60.0, 0.0)], 36.0, 36.0);
        assert_eq!(layout.more, COMPACT_MORE_WIDTH);
        assert_eq!(layout.pages[0][0].width, MIN_ENTRY_WIDTH);
        let mut band = TaskbarBand::new(HWND::default(), "test");
        band.dpi = 120.0;
        band.show_more = true;
        band.more_w = layout.more;
        band.more_x = BAND_PAD + layout.cap;
        band.layout.push(LaidOutCell {
            key: "cpu".into(),
            x: BAND_PAD,
            cell_w: layout.cap,
        });
        assert_eq!(band.hit_test(24), HitTarget::Item("cpu".into()));
        assert_eq!(band.hit_test(25), HitTarget::MoreButton);
        assert_eq!(band.hit_test(43), HitTarget::None);
    }

    #[test]
    fn preview_height_uses_actual_shell_dpi() {
        let mut band = TaskbarBand::new(HWND::default(), "test");
        assert_eq!(band.preview_height(), None);
        band.hwnd = HWND(std::ptr::dangling_mut());
        band.dpi = 168.0;
        band.phys_h = 70;
        assert_eq!(band.preview_height(), Some(40.0));
        band.hwnd = HWND::default();
    }

    #[test]
    fn finds_largest_gap_between_taskbar_blocks() {
        let g = largest_gap(1920, &[(0, 48), (600, 1200), (1650, 1920)]);
        assert_eq!(g, Slot { x: 48, width: 552 });
    }

    #[test]
    fn finds_trailing_gap_after_buttons() {
        let g = trailing_gap(100, 1500, &[(100, 160), (160, 220), (220, 340)]);
        assert_eq!(
            g,
            Slot {
                x: 340,
                width: 1160
            }
        );
    }

    #[test]
    fn rejects_invalid_out_of_range_button() {
        let g = trailing_gap(100, 500, &[(50, 120)]);
        assert_eq!(g, Slot::default());
    }
}
