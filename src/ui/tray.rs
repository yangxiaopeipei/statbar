use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC,
    GetMonitorInfoW, MonitorFromPoint, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    GetSystemMetrics, LoadImageW, SetForegroundWindow, TrackPopupMenu, HICON, ICONINFO, IMAGE_ICON,
    LR_SHARED, MF_SEPARATOR, MF_STRING, SM_CXSMICON, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TPM_TOPALIGN, WM_APP,
};

use std::time::{Duration, Instant};
use crate::alerts::{AlertId, AlertKind, Alerts, Notice};
use crate::theme;
use crate::ui::to_wide;

pub const WM_TRAY_ICON: u32 = WM_APP + 1;
pub use windows::Win32::UI::Shell::{NIN_BALLOONHIDE, NIN_BALLOONTIMEOUT, NIN_BALLOONUSERCLICK};

const MAX_BALLOONS: usize = 32;
const BALLOON_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq, Eq)]
pub enum BalloonTarget {
    Settings,
    Updates,
    Detail(String),
    Quota(AlertId),
}

struct Balloon {
    queued: Instant,
    alert: Option<AlertId>,
    target: Option<String>,
    title: String,
    body: String,
    warning: bool,
}
const TRAY_UID: u32 = 1;
const RES_APP_ICON: usize = 1;
const RES_TRAY_DARK_ICON: usize = 2;
const RES_TRAY_LIGHT_ICON: usize = 3;

pub const CMD_OPEN_SETTINGS: u32 = 1400;
pub const CMD_OPEN_AI: u32 = 1401;
pub const CMD_OPEN_DEVICES: u32 = 1404;
pub const CMD_REFRESH_ALL: u32 = 1402;
pub const CMD_OPEN_CONFIG: u32 = 1403;
pub const CMD_PREV_PAGE: u32 = 1405;
pub const CMD_NEXT_PAGE: u32 = 1406;
pub const CMD_CHECK_UPDATE: u32 = 1407;
pub const CMD_BAND_DETAIL: u32 = 1410;
pub const CMD_BAND_SETTINGS: u32 = 1411;
pub const CMD_BAND_HIDE: u32 = 1412;
pub const CMD_EXIT: u32 = 1499;

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
    owned_icon: bool,
    added: bool,
    balloons: std::collections::VecDeque<Balloon>,
    sent_at: Option<Instant>,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        let (hicon, owned_icon) = build_tray_icon();
        let mut tray = Self {
            hwnd,
            hicon,
            owned_icon,
            added: false,
            balloons: Default::default(),
            sent_at: None,
        };
        tray.add("StatBar");
        tray
    }

    pub fn add(&mut self, tip: &str) {
        // Explorer restarts invalidate the previous in-flight notification.
        self.sent_at = None;
        let mut nid = self.base_data(tip);
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        unsafe {
            self.added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
        }
    }

    pub fn refresh_icon(&mut self) {
        let (new_icon, new_owned) = build_tray_icon();
        if new_icon.0.is_null() {
            return;
        }
        let old_icon = self.hicon;
        let old_owned = self.owned_icon;
        self.hicon = new_icon;
        self.owned_icon = new_owned;

        if self.added {
            let mut nid = self.base_data("StatBar");
            nid.uFlags = NIF_ICON;
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
            }
        }
        if old_owned && !old_icon.0.is_null() {
            unsafe {
                let _ = DestroyIcon(old_icon);
            }
        }
    }

    pub fn set_tip(&self, tip: &str) {
        if !self.added {
            return;
        }
        let mut nid = self.base_data(tip);
        nid.uFlags = NIF_TIP;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    pub fn notify(&mut self, title: &str, body: &str, warning: bool) {
        self.queue(Balloon {
            queued: Instant::now(), alert: None, target: None,
            title: title.into(), body: body.into(), warning,
        });
    }

    pub fn notify_detail(&mut self, key: String, title: &str, body: &str) {
        self.queue(Balloon {
            queued: Instant::now(), alert: None, target: Some(key),
            title: title.into(), body: body.into(), warning: true,
        });
    }

    pub fn notify_update(&mut self, title: &str, body: &str) {
        self.queue(Balloon {
            queued: Instant::now(), alert: None, target: Some("@update".into()),
            title: title.into(), body: body.into(), warning: false,
        });
    }

    pub fn notify_alert(&mut self, alert: Notice) {
        self.queue(Balloon {
            queued: Instant::now(), alert: Some(alert.id), target: Some(alert.key),
            title: alert.title, body: alert.body, warning: true,
        });
    }

    // Only the first entry may have been handed to Windows. Never repurpose its click target.
    fn queue(&mut self, next: Balloon) {
        let skip = usize::from(self.sent_at.is_some());
        let duplicate = self.balloons.iter().skip(skip).position(|b| match &next.alert {
            Some(id) => b.alert.as_ref() == Some(id),
            None => b.alert.is_none() && b.target == next.target
                && (next.target.is_some() || b.title == next.title),
        });
        if let Some(index) = duplicate {
            self.balloons.remove(skip + index);
        } else if self.balloons.len() >= MAX_BALLOONS {
            self.balloons.remove(skip);
        }
        self.balloons.push_back(next);
        self.pump();
    }

    pub fn discard_resolved(&mut self, alerts: &Alerts, battery_active: impl Fn(&str) -> bool) {
        let mut active = self.sent_at.is_some();
        self.balloons.retain(|b| {
            if std::mem::take(&mut active) { return true; }
            if let Some(id) = &b.alert { return alerts.is_current(id); }
            match b.target.as_deref().and_then(|key| key.strip_prefix("power:")) {
                Some("@all") | None => true, // Test notification or a non-battery message.
                Some(id) => battery_active(id),
            }
        });
    }

    pub fn finish_balloon(&mut self) -> Option<BalloonTarget> {
        self.sent_at.take()?;
        let balloon = self.balloons.pop_front()?;
        // Let the timer send the next item after any duplicate shell callbacks have drained.
        if let Some(id) = balloon.alert {
            if matches!(id.0, AlertKind::AiShortQuota | AlertKind::AiLongQuota | AlertKind::AiQuotaReset) {
                return Some(BalloonTarget::Quota(id));
            }
        }
        match balloon.target.as_deref() {
            Some("@update") => Some(BalloonTarget::Updates),
            Some(_) => Some(BalloonTarget::Detail(balloon.target.unwrap())),
            None => Some(BalloonTarget::Settings),
        }
    }

    pub fn pump(&mut self) {
        if let Some(at) = self.sent_at {
            // Windows can suppress a balloon without a dismissal callback.
            if at.elapsed() < BALLOON_TTL { return; }
            self.balloons.pop_front();
            self.sent_at = None;
        }
        while self.balloons.front().is_some_and(|b| b.queued.elapsed() >= BALLOON_TTL) {
            self.balloons.pop_front();
        }
        if self.balloons.is_empty() { return; }
        if !self.added && !self.hwnd.0.is_null() { self.add("StatBar"); }
        if !self.added { return; }
        let Some(Balloon { title, body, warning, .. }) = self.balloons.front() else { return };
        let mut nid = self.base_data("StatBar");
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = if *warning { NIIF_WARNING } else { NIIF_INFO };
        let w_title = to_wide(title);
        let t_len = w_title.len().min(nid.szInfoTitle.len() - 1);
        nid.szInfoTitle[..t_len].copy_from_slice(&w_title[..t_len]);
        let w_body = to_wide(body);
        let b_len = w_body.len().min(nid.szInfo.len() - 1);
        nid.szInfo[..b_len].copy_from_slice(&w_body[..b_len]);
        // A transient shell failure leaves this entry pending for the next timer tick.
        if unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) }.as_bool() {
            self.sent_at = Some(Instant::now());
        }
    }

    fn base_data(&self, tip: &str) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_UID,
            uCallbackMessage: WM_TRAY_ICON,
            hIcon: self.hicon,
            ..Default::default()
        };
        let wide = to_wide(tip);
        let len = wide.len().min(nid.szTip.len() - 1);
        nid.szTip[..len].copy_from_slice(&wide[..len]);
        nid
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.added {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_UID,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.added = false;
        }
        if self.owned_icon && !self.hicon.0.is_null() {
            unsafe {
                let _ = DestroyIcon(self.hicon);
            }
        }
    }
}

fn build_tray_icon() -> (HICON, bool) {
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    let light = theme::system_taskbar_light();
    let hc = theme::system_high_contrast();

    if !hc && matches!(size, 16 | 20 | 24 | 28 | 32 | 40 | 48 | 56 | 64) {
        if let Some(hicon) = load_brand_icon(light, size) {
            return (hicon, false);
        }
    }

    if let Some(hicon) = create_pixel_tray_icon(size, light, hc) {
        return (hicon, true);
    }

    load_embedded_icon(RES_APP_ICON, size)
        .map(|h| (h, false))
        .unwrap_or((HICON::default(), false))
}

pub(super) fn load_brand_icon(light: bool, size: i32) -> Option<HICON> {
    let id = if light { RES_TRAY_LIGHT_ICON } else { RES_TRAY_DARK_ICON };
    load_embedded_icon(id, size)
}

fn load_embedded_icon(res_id: usize, size: i32) -> Option<HICON> {
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;
        let handle = LoadImageW(
            hinst,
            PCWSTR(res_id as *const u16),
            IMAGE_ICON,
            size,
            size,
            LR_SHARED,
        )
        .ok()?;
        if handle.0.is_null() {
            None
        } else {
            Some(HICON(handle.0))
        }
    }
}

pub fn sync_menu_theme(theme_mode: i32) {
    use windows::core::PCSTR;
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    // Undocumented but standard Windows 10 1903+ / Windows 11 uxtheme ordinals for dark Win32 menus:
    // 135 = SetPreferredAppMode (0=Default, 1=AllowDark, 2=ForceDark, 3=ForceLight), 136 = FlushMenuThemes.
    let mode: i32 = if theme::system_high_contrast() {
        0
    } else {
        match theme_mode {
            1 => 3,
            2 => 2,
            _ => 1,
        }
    };
    unsafe {
        let lib = to_wide("uxtheme.dll");
        if let Ok(hmod) = LoadLibraryW(PCWSTR(lib.as_ptr())) {
            if let Some(f) = GetProcAddress(hmod, PCSTR(135usize as *const u8)) {
                let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
                let _ = set_mode(mode);
            }
            if let Some(f) = GetProcAddress(hmod, PCSTR(136usize as *const u8)) {
                let flush: unsafe extern "system" fn() = std::mem::transmute(f);
                flush();
            }
            let _ = FreeLibrary(hmod);
        }
    }
}

fn menu_vertical_flag(pt: POINT) -> windows::Win32::UI::WindowsAndMessaging::TRACK_POPUP_MENU_FLAGS {
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            let mid_y = (mi.rcMonitor.top + mi.rcMonitor.bottom) / 2;
            if pt.y < mid_y {
                return TPM_TOPALIGN;
            }
        }
    }
    TPM_BOTTOMALIGN
}

pub fn show_tray_menu(owner: HWND, paged: bool, update_label: Option<&str>) -> u32 {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        if paged {
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_PREV_PAGE as usize,
                windows::core::w!("任务栏上一页"),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_NEXT_PAGE as usize,
                windows::core::w!("任务栏下一页"),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        let update_text = update_label.unwrap_or("检查更新");
        let items = [
            (CMD_OPEN_SETTINGS, "通用设置"),
            (CMD_OPEN_AI, "AI 用量"),
            (CMD_OPEN_DEVICES, "电池与外设"),
            (CMD_REFRESH_ALL, "刷新全部数据"),
            (CMD_CHECK_UPDATE, update_text),
            (CMD_OPEN_CONFIG, "打开配置目录"),
        ];
        for (cmd, label) in items {
            let w = to_wide(label);
            let _ = AppendMenuW(menu, MF_STRING, cmd as usize, PCWSTR(w.as_ptr()));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let exit_lbl = to_wide("退出 StatBar");
        let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT as usize, PCWSTR(exit_lbl.as_ptr()));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(owner);
        let cmd = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | menu_vertical_flag(pt) | TPM_RIGHTBUTTON | TPM_RETURNCMD,
            pt.x,
            pt.y,
            0,
            owner,
            None,
        );
        let _ = DestroyMenu(menu);
        cmd.0 as u32
    }
}

pub fn show_band_menu(owner: HWND, item_title: Option<&str>, paged: bool) -> u32 {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        if let Some(title) = item_title {
            let detail_lbl = to_wide("查看详情");
            let cfg_lbl = to_wide(&format!("设置「{title}」…"));
            let hide_lbl = to_wide("在任务栏隐藏此项");
            let _ = AppendMenuW(menu, MF_STRING, CMD_BAND_DETAIL as usize, PCWSTR(detail_lbl.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, CMD_BAND_SETTINGS as usize, PCWSTR(cfg_lbl.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, CMD_BAND_HIDE as usize, PCWSTR(hide_lbl.as_ptr()));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        if paged {
            let _ = AppendMenuW(menu, MF_STRING, CMD_PREV_PAGE as usize, windows::core::w!("任务栏上一页"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_NEXT_PAGE as usize, windows::core::w!("任务栏下一页"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        for (cmd, label) in [
            (CMD_OPEN_SETTINGS, "通用设置"),
            (CMD_REFRESH_ALL, "刷新全部数据"),
        ] {
            let w = to_wide(label);
            let _ = AppendMenuW(menu, MF_STRING, cmd as usize, PCWSTR(w.as_ptr()));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let exit_lbl = to_wide("退出 StatBar");
        let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT as usize, PCWSTR(exit_lbl.as_ptr()));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(owner);
        let cmd = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | menu_vertical_flag(pt) | TPM_RIGHTBUTTON | TPM_RETURNCMD,
            pt.x,
            pt.y,
            0,
            owner,
            None,
        );
        let _ = DestroyMenu(menu);
        cmd.0 as u32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TrayPalette {
    wave: u32,
    peak: u32,
}

fn parse_hex_argb(hex: &str) -> u32 {
    let s = hex.trim_start_matches('#');
    u32::from_str_radix(s, 16)
        .map(|rgb| 0xFF00_0000 | (rgb & 0x00FF_FFFF))
        .unwrap_or(0xFFFF_FFFF)
}

pub(super) fn brand_colors(light: bool, high_contrast: bool) -> (&'static str, &'static str) {
    if high_contrast {
        let pal = theme::palette(0);
        (pal.ink, pal.accent)
    } else if light {
        ("#1F2329", "#D86200")
    } else {
        ("#F4F6FB", "#FFAE34")
    }
}

fn tray_palette(light_taskbar: bool, high_contrast: bool) -> TrayPalette {
    let (wave, peak) = brand_colors(light_taskbar, high_contrast);
    TrayPalette {
        wave: parse_hex_argb(wave),
        peak: parse_hex_argb(peak),
    }
}

const TRAY_16: [&[u8]; 16] = [
    b"................",
    b".WWWW......WWWW.",
    b".W............W.",
    b".W............W.",
    b".W.....A......W.",
    b"......W.W.......",
    b"......W.W.......",
    b".....W..W.......",
    b".WWWW....W..WWW.",
    b".........W.W....",
    b"..........W.....",
    b".W............W.",
    b".W............W.",
    b".W............W.",
    b".WWWW......WWWW.",
    b"................",
];

const TRAY_20: [&[u8]; 20] = [
    b"....................",
    b".WWWWW........WWWWW.",
    b".W................W.",
    b".W................W.",
    b".W................W.",
    b".W.......A........W.",
    b"........W.W.........",
    b"........W.W.........",
    b".......W..W.........",
    b"......W...W.........",
    b".WWWWW.....W..WWWWW.",
    b"...........W.W......",
    b"............W.......",
    b"....................",
    b".W................W.",
    b".W................W.",
    b".W................W.",
    b".W................W.",
    b".WWWWW........WWWWW.",
    b"....................",
];

const TRAY_24: [&[u8]; 24] = [
    b"........................",
    b".WWWWWW..........WWWWWW.",
    b".WWWWWW..........WWWWWW.",
    b".WW..................WW.",
    b".WW..................WW.",
    b".WW..................WW.",
    b".WW.......AA.........WW.",
    b"..........AA............",
    b"........WW..WW..........",
    b"........WW..WW..........",
    b"......WW....WW..........",
    b"......WW....WW..........",
    b".WWWWW.......WW....WWWW.",
    b".WWWWW.......WW....WWWW.",
    b".............WW..WW.....",
    b"...............WW.......",
    b"...............WW.......",
    b".WW..................WW.",
    b".WW..................WW.",
    b".WW..................WW.",
    b".WW..................WW.",
    b".WWWWWW..........WWWWWW.",
    b".WWWWWW..........WWWWWW.",
    b"........................",
];

const TRAY_28: [&[u8]; 28] = [
    b"............................",
    b".WWWWWWW............WWWWWWW.",
    b".WWWWWWW............WWWWWWW.",
    b".WW......................WW.",
    b".WW......................WW.",
    b".WW......................WW.",
    b".WW......................WW.",
    b".WW.........AA...........WW.",
    b"............AA..............",
    b"..........WW..WW............",
    b"..........WW..WW............",
    b"..........WW..WW............",
    b"........WW....WW............",
    b"........WW....WW............",
    b".WWWWWWW........WW....WWWWW.",
    b".WWWWWWW........WW....WWWWW.",
    b"................WW..WW......",
    b"..................WW........",
    b"..................WW........",
    b"............................",
    b".WW......................WW.",
    b".WW......................WW.",
    b".WW......................WW.",
    b".WW......................WW.",
    b".WW......................WW.",
    b".WWWWWWW............WWWWWWW.",
    b".WWWWWWW............WWWWWWW.",
    b"............................",
];

fn select_brand_sprite(size: usize) -> (&'static [&'static [u8]], usize, usize) {
    let tables: [(&'static [&'static [u8]], usize); 4] = [
        (&TRAY_16, 16),
        (&TRAY_20, 20),
        (&TRAY_24, 24),
        (&TRAY_28, 28),
    ];
    for (sprite, base) in tables {
        if size >= base && size % base == 0 {
            return (sprite, base, size / base);
        }
    }
    let mut best = (&TRAY_16 as &'static [&'static [u8]], 16usize, 1usize);
    let mut best_drawn = 0usize;
    for (sprite, base) in tables {
        let scale = size / base;
        let drawn = base * scale;
        if scale >= 1 && drawn > best_drawn {
            best = (sprite, base, scale);
            best_drawn = drawn;
        }
    }
    best
}

/// Emit exact T4 pixel-art rectangles in physical pixels for both tray and Direct2D header.
pub(super) fn brand_rects(size: usize, mut fill: impl FnMut(usize, usize, usize, usize, bool)) {
    if size < 16 {
        return;
    }
    let (sprite, base, scale) = select_brand_sprite(size);
    let drawn = base * scale;
    let ox = size.saturating_sub(drawn) / 2;
    let oy = size.saturating_sub(drawn) / 2;

    for (sy, row) in sprite.iter().enumerate() {
        let y = oy + sy * scale;
        let mut sx = 0usize;
        while sx < base {
            let cell = row[sx];
            if cell == b'.' {
                sx += 1;
                continue;
            }
            let mut end = sx + 1;
            while end < base && row[end] == cell {
                end += 1;
            }
            fill(ox + sx * scale, y, (end - sx) * scale, scale, cell == b'A');
            sx = end;
        }
    }
}

fn render_tray_pixels(size: usize, light_taskbar: bool, high_contrast: bool) -> Vec<u32> {
    let pal = tray_palette(light_taskbar, high_contrast);
    let mut pixels = vec![0u32; size * size];
    brand_rects(size, |x, y, w, h, peak| {
        let color = if peak { pal.peak } else { pal.wave };
        for row in y..y + h {
            let start = row * size + x;
            pixels[start..start + w].fill(color);
        }
    });
    pixels
}

fn create_pixel_tray_icon(size: i32, light_taskbar: bool, high_contrast: bool) -> Option<HICON> {
    let sz = size.clamp(16, 64);
    let rendered = render_tray_pixels(sz as usize, light_taskbar, high_contrast);
    unsafe {
        let screen_dc = GetDC(HWND::default());
        let mem_dc = CreateCompatibleDC(screen_dc);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: sz,
                biHeight: -sz,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(color_bmp) = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(HWND::default(), screen_dc);
            return None;
        };

        let dst = std::slice::from_raw_parts_mut(bits as *mut u32, (sz * sz) as usize);
        dst.copy_from_slice(&rendered);

        // Zero-filled 1bpp AND mask ensures alpha channel controls transparency cleanly.
        let mask_stride = (((sz as usize) + 15) / 16) * 2;
        let mask_bits = vec![0u8; mask_stride * (sz as usize)];
        let mask_bmp: HBITMAP = CreateBitmap(sz, sz, 1, 1, Some(mask_bits.as_ptr().cast()));
        let ii = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let hicon = CreateIconIndirect(&ii).ok().filter(|h| !h.0.is_null());

        let _ = DeleteObject(HGDIOBJ(color_bmp.0));
        let _ = DeleteObject(HGDIOBJ(mask_bmp.0));
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(HWND::default(), screen_dc);
        hicon
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offline_tray() -> TrayIcon {
        TrayIcon {
            hwnd: HWND::default(), hicon: HICON::default(), owned_icon: false, added: false,
            balloons: Default::default(), sent_at: None,
        }
    }

    #[test]
    fn simultaneous_notifications_keep_their_own_detail_targets() {
        let mut tray = offline_tray();
        tray.notify_detail("system:MEM".into(), "内存", "");
        tray.notify("设置", "", false);
        tray.notify_update("发现新版本", "点击查看");
        tray.notify_detail("power:mouse".into(), "电量", "");
        tray.notify_detail("ai:@overview".into(), "用量", "");
        tray.discard_resolved(&Alerts::default(), |_| true);
        assert_eq!(tray.finish_balloon(), None); // No send, no callback to consume.
        for expected in [
            BalloonTarget::Detail("system:MEM".into()),
            BalloonTarget::Settings,
            BalloonTarget::Updates,
            BalloonTarget::Detail("power:mouse".into()),
            BalloonTarget::Detail("ai:@overview".into()),
        ] {
            tray.sent_at = Some(Instant::now());
            assert_eq!(tray.finish_balloon(), Some(expected));
            assert_eq!(tray.finish_balloon(), None);
        }
        assert!(tray.balloons.is_empty());
    }

    #[test]
    fn quota_click_returns_the_subject_not_the_old_window_position() {
        let mut tray = offline_tray();
        let id = (AlertKind::AiQuotaReset, "account:weekly".to_string());
        tray.notify_alert(Notice {
            id: id.clone(), key: "ai:OLD:10080:2".into(), title: String::new(), body: String::new(),
        });
        tray.sent_at = Some(Instant::now());
        assert_eq!(tray.finish_balloon(), Some(BalloonTarget::Quota(id)));
    }

    #[test]
    fn pending_alerts_are_coalesced_by_rule_and_subject_not_by_page() {
        let mut tray = offline_tray();
        let alert = |id: &str, body: String| Notice {
            id: (AlertKind::DiskFree, id.into()), key: "system:DISK".into(),
            title: "容量低".into(), body,
        };
        tray.notify_alert(alert("A", "first".into()));
        tray.sent_at = Some(Instant::now());
        for n in 0..100 { tray.notify_alert(alert("A", n.to_string())); }
        tray.notify_alert(alert("B", "second drive".into()));
        assert_eq!(tray.balloons.len(), 3);
        assert_eq!(tray.balloons[0].body, "first");
        assert_eq!(tray.balloons[1].body, "99");
        tray.discard_resolved(&Alerts::default(), |_| false);
        assert_eq!(tray.balloons.len(), 1);
        for n in 0..100 { tray.notify_alert(alert(&n.to_string(), String::new())); }
        assert_eq!(tray.balloons.len(), MAX_BALLOONS);
        assert_eq!(tray.balloons[0].body, "first");
        for b in &mut tray.balloons { b.queued -= BALLOON_TTL; }
        tray.sent_at = Some(Instant::now() - BALLOON_TTL);
        tray.pump();
        assert!(tray.balloons.is_empty());
    }

    #[test]
    fn pending_battery_alerts_follow_the_device_not_the_severity() {
        let mut tray = offline_tray();
        tray.notify_detail("power:mouse".into(), "低电量", "15%");
        tray.notify_detail("power:mouse".into(), "电量极低", "9%");
        tray.notify_detail("power:pc".into(), "低电量", "18%");
        tray.notify_detail("power:@all".into(), "测试", "");
        assert_eq!(tray.balloons.len(), 3);
        assert_eq!(tray.balloons[0].body, "9%");
        tray.discard_resolved(&Alerts::default(), |id| id == "pc");
        assert_eq!(tray.balloons.len(), 2);
        assert_eq!(tray.balloons[0].target.as_deref(), Some("power:pc"));
        assert_eq!(tray.balloons[1].title, "测试");
    }

    #[test]
    fn brand_brackets_stay_symmetric_at_standard_dpi_sizes() {
        for size in [16usize, 20, 24, 28, 30, 32, 36, 40, 42, 48, 56, 60, 64, 72, 128, 256] {
            let pixels = render_tray_pixels(size, true, false);
            let at = |x: usize, y: usize| pixels[y * size + x];
            for y in 0..size / 4 {
                for x in 0..size / 4 {
                    let right = size - 1 - x;
                    let bottom = size - 1 - y;
                    assert_eq!(at(x, y), at(right, y), "{size}px ({x},{y})");
                    assert_eq!(at(x, y), at(x, bottom), "{size}px ({x},{y})");
                    assert_eq!(at(x, y), at(right, bottom), "{size}px ({x},{y})");
                }
            }
        }
    }

    #[test]
    fn tray_pixel_sizes_have_transparent_margin_and_both_roles() {
        for size in (16..=64).chain([128, 256]) {
            let px = render_tray_pixels(size, false, false);
            assert_eq!(px.len(), size * size);
            assert_eq!(px[0], 0, "top-left must be transparent at {size}px");
            assert_eq!(px[size - 1], 0, "top-right must be transparent at {size}px");
            assert_eq!(
                px[size * (size - 1)],
                0,
                "bottom-left must be transparent at {size}px"
            );
            let pal = tray_palette(false, false);
            assert!(px.contains(&pal.wave), "missing pulse wave at {size}px");
            assert!(px.contains(&pal.peak), "missing amber peak at {size}px");
        }
    }

    #[test]
    fn tray_palette_adapts_to_light_and_dark_taskbar() {
        let dark = tray_palette(false, false);
        let light = tray_palette(true, false);
        assert_ne!(dark.wave, light.wave);
        assert_ne!(dark.peak, light.peak);
    }

    #[test]
    fn tray_icon_builds_valid_hicon_at_standard_dpis() {
        for size in [16, 20, 24, 28, 32] {
            let icon = create_pixel_tray_icon(size, false, false)
                .expect("CreateIconIndirect should succeed");
            assert!(!icon.0.is_null());
            unsafe {
                let _ = DestroyIcon(icon);
            }
        }
    }
}
