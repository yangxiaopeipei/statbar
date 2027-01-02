use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use windows::core::w;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Gdi::{
    GetSysColor, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_HOTLIGHT, COLOR_WINDOW,
    COLOR_WINDOWTEXT, SYS_COLOR_INDEX,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

mod schemes;
pub use schemes::{scheme, Scheme, DEFAULT_SCHEME, PRISM, SCHEMES};
#[cfg(test)]
pub use schemes::MONO;
use schemes::{
    PRISM_COMPANION_DARK, PRISM_COMPANION_LIGHT, PRISM_DARK, PRISM_LIGHT, PRISM_NET_DARK,
    PRISM_NET_LIGHT,
};

// Existing metric/color-choice keys; resolved independently of the semantic roles below.
pub const BLUE: &str = "#65C5FF";
pub const PINK: &str = "#FF6B9D";
pub const MINT: &str = "#5DE0B1";
pub const GOLD: &str = "#FFC46B";
pub const CORAL: &str = "#FF9380";
pub const PURPLE: &str = "#BB9AFF";
pub const WHITE: &str = "#F4F6FB";
pub const MUTED: &str = "#A7AFBE";

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub canvas: &'static str,
    pub rail: &'static str,
    pub card: &'static str,
    pub card_border: &'static str,
    pub shell_border: &'static str,
    pub tile: &'static str,
    pub selected: &'static str,
    pub input: &'static str,
    pub input_border: &'static str,
    pub button_border: &'static str,
    pub selected_border: &'static str,
    pub danger_border: &'static str,
    pub line: &'static str,
    pub ink: &'static str,
    pub muted: &'static str,
    pub dim: &'static str,
    pub accent: &'static str,
    pub success: &'static str,
    pub warning: &'static str,
    pub danger: &'static str,
    pub quota_low: &'static str,
    pub warm: &'static str,
    pub history_opacity: f32,
    pub chart_blue: &'static str,
    pub chart_pink: &'static str,
    pub chart_amber: &'static str,
    pub chart_mint: &'static str,
    pub chart_purple: &'static str,
    pub chart_coral: &'static str,
    pub net_up: &'static str,
    pub net_down: &'static str,
    pub mem_pool: &'static str,
    pub mem_commit: &'static str,
    pub gpu_shared: &'static str,
    pub disk_read: &'static str,
    pub disk_write: &'static str,
    pub track: &'static str,
    pub quota_track: &'static str,
    pub preview_bg: &'static str,
}

// Order matches the six named Palette fields.
type Series = [&'static str; 6];
pub(crate) const SERIES_KEYS: Series = [BLUE, PINK, GOLD, MINT, PURPLE, CORAL];

impl Palette {
    pub const fn series(&self) -> Series {
        [
            self.chart_blue,
            self.chart_pink,
            self.chart_amber,
            self.chart_mint,
            self.chart_purple,
            self.chart_coral,
        ]
    }

    pub fn quota_color(&self, remaining: f64) -> &'static str {
        if remaining <= 10.0 {
            self.danger
        } else if remaining <= 20.0 {
            self.quota_low
        } else if remaining < 40.0 {
            self.warning
        } else if remaining < 80.0 {
            self.net_down
        } else {
            self.chart_mint
        }
    }
}

pub const DARK_PALETTE: Palette = Palette {
    canvas: "#1C1C1E",
    rail: "#151517",
    card: "#242427",
    card_border: "#343439",
    shell_border: "#424248",
    tile: "#2C2C30",
    selected: "#19385C",
    input: "#141416",
    input_border: "#808088",
    button_border: "#787880",
    selected_border: "#78BCFF",
    danger_border: "#C87580",
    line: "#36363B",
    ink: "#F4F4F6",
    muted: "#B3B3BA",
    dim: "#A6A6AE",
    accent: "#6BB2FF",
    success: "#4AE2A4",
    warning: "#FFC25C",
    danger: "#FF948C",
    quota_low: "#FFA062",
    warm: "#DBA970",
    history_opacity: 0.97,
    chart_blue: PRISM_DARK[0],
    chart_pink: PRISM_DARK[1],
    chart_amber: PRISM_DARK[2],
    chart_mint: PRISM_DARK[3],
    chart_purple: PRISM_DARK[4],
    chart_coral: PRISM_DARK[5],
    net_up: PRISM_NET_DARK.0,
    net_down: PRISM_NET_DARK.1,
    mem_pool: PRISM_COMPANION_DARK.0,
    mem_commit: PRISM_COMPANION_DARK.1,
    gpu_shared: PRISM_COMPANION_DARK.2,
    disk_read: PRISM_COMPANION_DARK.3,
    disk_write: PRISM_COMPANION_DARK.4,
    track: "#404046",
    quota_track: "#46464D",
    preview_bg: "#141416",
};

pub const LIGHT_PALETTE: Palette = Palette {
    canvas: "#F2F2F4",
    rail: "#FAFAFA",
    card: "#FFFFFF",
    card_border: "#E2E2E5",
    shell_border: "#C8C8CE",
    tile: "#EAEAEF",
    selected: "#DCEBFF",
    input: "#FFFFFF",
    input_border: "#76767C",
    button_border: "#74747A",
    selected_border: "#2563EB",
    danger_border: "#BA4D5B",
    line: "#E3E3E7",
    ink: "#18181A",
    muted: "#57575E",
    dim: "#626269",
    accent: "#124EC9",
    success: "#0A6D44",
    warning: "#8E4B00",
    danger: "#AD2035",
    quota_low: "#A83E14",
    warm: "#8C5620",
    history_opacity: 0.97,
    chart_blue: PRISM_LIGHT[0],
    chart_pink: PRISM_LIGHT[1],
    chart_amber: PRISM_LIGHT[2],
    chart_mint: PRISM_LIGHT[3],
    chart_purple: PRISM_LIGHT[4],
    chart_coral: PRISM_LIGHT[5],
    net_up: PRISM_NET_LIGHT.0,
    net_down: PRISM_NET_LIGHT.1,
    mem_pool: PRISM_COMPANION_LIGHT.0,
    mem_commit: PRISM_COMPANION_LIGHT.1,
    gpu_shared: PRISM_COMPANION_LIGHT.2,
    disk_read: PRISM_COMPANION_LIGHT.3,
    disk_write: PRISM_COMPANION_LIGHT.4,
    track: "#E6E6EA",
    quota_track: "#E8E8EC",
    preview_bg: "#E8E8EC",
};

#[derive(Debug, Clone, Copy)]
pub struct SystemContrastColors {
    pub canvas: &'static str,
    pub ink: &'static str,
    pub selected: &'static str,
    pub selected_ink: &'static str,
}

#[derive(Clone, Copy)]
struct SystemContrast {
    colors: SystemContrastColors,
    palette: Palette,
    light: bool,
}

thread_local! {
    static SYSTEM_CONTRAST: Cell<Option<SystemContrast>> = Cell::new(read_system_contrast());
}

/// Refresh the cached system colors on the UI thread after a theme or system-color change.
pub fn refresh_system_contrast() {
    SYSTEM_CONTRAST.with(|cache| cache.set(read_system_contrast()));
}

pub fn system_high_contrast() -> bool {
    SYSTEM_CONTRAST.with(|cache| cache.get().is_some())
}

pub fn system_contrast_colors() -> Option<SystemContrastColors> {
    SYSTEM_CONTRAST.with(|cache| cache.get().map(|state| state.colors))
}

pub fn selected_colors(pal: &Palette) -> (&'static str, &'static str) {
    system_contrast_colors().map_or((pal.selected, pal.accent), |c| (c.selected, c.selected_ink))
}

fn read_system_contrast() -> Option<SystemContrast> {
    let size = std::mem::size_of::<HIGHCONTRASTW>() as u32;
    let mut state = HIGHCONTRASTW {
        cbSize: size,
        ..Default::default()
    };
    let result = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            size,
            Some((&mut state as *mut HIGHCONTRASTW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    if result.is_err() || state.dwFlags.0 & HCF_HIGHCONTRASTON.0 == 0 {
        return None;
    }
    let colors = SystemContrastColors {
        canvas: system_color(COLOR_WINDOW),
        ink: system_color(COLOR_WINDOWTEXT),
        selected: system_color(COLOR_HIGHLIGHT),
        selected_ink: system_color(COLOR_HIGHLIGHTTEXT),
    };
    Some(SystemContrast {
        colors,
        palette: contrast_palette(colors, system_color(COLOR_HOTLIGHT)),
        light: luminance(colors.canvas) > luminance(colors.ink),
    })
}

fn intern_colorref(color: u32) -> &'static str {
    // Palette's public fields borrow for the lifetime of the process. Keep one hex string per
    // distinct system color, not one per system-color change.
    static COLORS: OnceLock<Mutex<HashMap<u32, &'static str>>> = OnceLock::new();
    let mut colors = COLORS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    colors.entry(color & 0xFFFFFF).or_insert_with(|| {
        let (r, g, b) = (color & 0xFF, (color >> 8) & 0xFF, (color >> 16) & 0xFF);
        Box::leak(format!("#{r:02X}{g:02X}{b:02X}").into_boxed_str())
    })
}

fn system_color(index: SYS_COLOR_INDEX) -> &'static str {
    intern_colorref(unsafe { GetSysColor(index) })
}

fn contrast_palette(colors: SystemContrastColors, focus: &'static str) -> Palette {
    let SystemContrastColors {
        canvas,
        ink,
        selected,
        ..
    } = colors;
    // Older controls draw their text with the same role on both backgrounds. Keep their labels
    // readable if Windows uses reversed selection ink; callers that can pair the colors use
    // system_contrast_colors() directly. Focus/active strokes still use system colors.
    let selected_bg = if contrast(ink, selected) >= 4.5 {
        selected
    } else {
        canvas
    };
    let accent = if contrast(focus, canvas).min(contrast(focus, selected_bg)) >= 4.5 {
        focus
    } else {
        ink
    };
    Palette {
        canvas,
        rail: canvas,
        card: canvas,
        tile: canvas,
        input: canvas,
        preview_bg: canvas,
        card_border: ink,
        shell_border: ink,
        input_border: ink,
        button_border: ink,
        selected_border: colors.selected_ink,
        danger_border: ink,
        line: ink,
        selected: selected_bg,
        ink,
        muted: ink,
        dim: ink,
        accent,
        success: ink,
        warning: ink,
        danger: ink,
        quota_low: ink,
        warm: ink,
        history_opacity: 1.0,
        chart_blue: ink,
        chart_pink: ink,
        chart_amber: ink,
        chart_mint: ink,
        chart_purple: ink,
        chart_coral: ink,
        net_up: ink,
        net_down: ink,
        mem_pool: ink,
        mem_commit: ink,
        gpu_shared: ink,
        disk_read: ink,
        disk_write: ink,
        track: canvas,
        quota_track: canvas,
    }
}

fn read_personalize_dword(name: windows::core::PCWSTR) -> Option<u32> {
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    if status.is_ok() {
        Some(value)
    } else {
        None
    }
}

pub fn system_taskbar_light() -> bool {
    if let Some(light) = SYSTEM_CONTRAST.with(|cache| cache.get().map(|state| state.light)) {
        return light;
    }
    read_personalize_dword(w!("SystemUsesLightTheme")) == Some(1)
}

pub fn system_apps_light() -> bool {
    if let Some(light) = SYSTEM_CONTRAST.with(|cache| cache.get().map(|state| state.light)) {
        return light;
    }
    read_personalize_dword(w!("AppsUseLightTheme"))
        .or_else(|| read_personalize_dword(w!("SystemUsesLightTheme")))
        == Some(1)
}

pub fn is_light(theme_mode: i32) -> bool {
    if let Some(light) = SYSTEM_CONTRAST.with(|cache| cache.get().map(|state| state.light)) {
        return light;
    }
    match theme_mode {
        1 => true,
        2 => false,
        _ => system_apps_light(),
    }
}

pub fn palette(theme_mode: i32) -> Palette {
    palette_with_scheme(theme_mode, DEFAULT_SCHEME)
}

pub fn palette_with_scheme(theme_mode: i32, id: i32) -> Palette {
    if let Some(palette) = SYSTEM_CONTRAST.with(|cache| cache.get().map(|state| state.palette)) {
        return palette;
    }
    *scheme(id).palette(is_light(theme_mode))
}

/// Explicit color choices retain their original taskbar tints regardless of the active scheme.
pub fn strip_ink(color: &'static str, light: bool) -> &'static str {
    if let Some(system) = system_contrast_colors() {
        system.ink
    } else if light {
        match color {
            BLUE => "#0070E0",
            PINK => "#D6336C",
            GOLD => "#D97706",
            MINT => "#0D9668",
            PURPLE => "#7C3AED",
            CORAL => "#E04F5F",
            WHITE => "#1E2430",
            MUTED => "#5E6778",
            _ => color,
        }
    } else {
        color
    }
}

fn linear_rgb(c: D2D1_COLOR_F) -> [f32; 3] {
    [c.r, c.g, c.b].map(|s| {
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    })
}

fn rgb_luminance(color: D2D1_COLOR_F) -> f32 {
    let [r, g, b] = linear_rgb(color);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn luminance(hex: &str) -> f32 {
    rgb_luminance(hex_color(hex))
}

pub fn rgb_contrast(a: D2D1_COLOR_F, b: D2D1_COLOR_F) -> f32 {
    let (a, b) = (rgb_luminance(a), rgb_luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub fn contrast(a: &str, b: &str) -> f32 {
    rgb_contrast(hex_color(a), hex_color(b))
}

pub fn hex_color(hex: &str) -> D2D1_COLOR_F {
    let s = hex.trim_start_matches('#');
    let (a, r, g, b) = if s.len() == 8 {
        (
            u8::from_str_radix(&s[0..2], 16).unwrap_or(255),
            u8::from_str_radix(&s[2..4], 16).unwrap_or(255),
            u8::from_str_radix(&s[4..6], 16).unwrap_or(255),
            u8::from_str_radix(&s[6..8], 16).unwrap_or(255),
        )
    } else if s.len() == 6 {
        (
            255,
            u8::from_str_radix(&s[0..2], 16).unwrap_or(255),
            u8::from_str_radix(&s[2..4], 16).unwrap_or(255),
            u8::from_str_radix(&s[4..6], 16).unwrap_or(255),
        )
    } else {
        (255, 255, 255, 255)
    };
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: a as f32 / 255.0,
    }
}

pub fn hex_with_alpha(hex: &str, alpha: f32) -> D2D1_COLOR_F {
    let mut c = hex_color(hex);
    c.a = alpha.clamp(0.0, 1.0);
    c
}

#[cfg(test)]
pub(crate) use tests::assert_pair_separation;

#[cfg(test)]
mod tests {
    use super::*;

    fn semantic_inks(p: Palette) -> [&'static str; 7] {
        [
            p.ink, p.muted, p.dim, p.accent, p.success, p.warning, p.danger,
        ]
    }

    #[test]
    fn hex_parsing_handles_rgb_and_argb() {
        let c = hex_color("#65C5FF");
        assert!((c.a - 1.0).abs() < 1e-4);
        assert!((c.r - 101.0 / 255.0).abs() < 1e-4);
        let c2 = hex_color("#4065C5FF");
        assert!((c2.a - 64.0 / 255.0).abs() < 1e-4);
    }

    #[test]
    fn scheme_ids_are_unique_and_have_a_stable_default() {
        assert_eq!(SCHEMES[0].id, DEFAULT_SCHEME);
        assert_eq!(scheme(0).id, DEFAULT_SCHEME);
        assert_eq!(scheme(DEFAULT_SCHEME).name, "多彩");
        assert_eq!(scheme(MONO).name, "单色");
        assert_eq!(scheme(-1).id, DEFAULT_SCHEME);
        assert_eq!(scheme(i32::MAX).id, DEFAULT_SCHEME);
        assert_eq!(scheme(0).strip_accent("#123456", true), "#123456");
        for (i, entry) in SCHEMES.iter().enumerate() {
            assert!(SCHEMES[..i]
                .iter()
                .all(|s| s.id != entry.id && s.name != entry.name));
            assert_eq!(scheme(entry.id).name, entry.name);
            assert_ne!(entry.light.series(), entry.dark.series());
        }
    }

    #[test]
    fn semantic_text_and_required_boundaries_have_contrast() {
        for p in SCHEMES.iter().flat_map(|s| [s.light, s.dark]) {
            for bg in [p.canvas, p.rail, p.card, p.tile, p.input, p.selected] {
                for ink in semantic_inks(p) {
                    assert!(contrast(ink, bg) >= 4.5, "{ink} on {bg}");
                }
            }
            for bg in [p.card, p.tile, p.input] {
                assert!(contrast(p.input_border, bg) >= 3.0, "input border on {bg}");
            }
        }
    }

    #[test]
    fn settings_controls_pair_distinct_selections_with_readable_accents() {
        for light in [true, false] {
            for (i, scheme) in SCHEMES.iter().enumerate() {
                let p = scheme.settings_palette(light);
                let base = scheme.palette(light);
                assert_eq!(
                    (p.card, p.rail, p.preview_bg, p.series()),
                    (base.card, base.rail, base.preview_bg, base.series())
                );
                assert!(SCHEMES[..i]
                    .iter()
                    .all(|s| s.settings_palette(light).selected != p.selected));
                for bg in [p.rail, p.card, p.input, p.tile, p.selected] {
                    for ink in semantic_inks(p) {
                        assert!(contrast(ink, bg) >= 4.5, "{}: {ink} on {bg}", scheme.name);
                    }
                    assert!(contrast(p.selected_border, bg) >= 3.0);
                }
            }
        }
    }

    #[test]
    fn schemes_share_surfaces_and_match_strip_and_detail_colors() {
        let surfaces = |p: &Palette| {
            [
                p.canvas,
                p.rail,
                p.card,
                p.tile,
                p.input,
                p.track,
                p.quota_track,
                p.preview_bg,
            ]
        };
        for (light, base) in [(true, LIGHT_PALETTE), (false, DARK_PALETTE)] {
            for (i, entry) in SCHEMES.iter().enumerate() {
                let pal = entry.palette(light);
                assert_eq!(surfaces(pal), surfaces(&base));
                let strip = SERIES_KEYS.map(|key| entry.strip_accent(key, light));
                if entry.id == MONO {
                    assert_eq!(
                        strip,
                        [
                            pal.chart_blue,
                            pal.chart_pink,
                            pal.chart_blue,
                            pal.chart_blue,
                            pal.chart_blue,
                            pal.chart_blue,
                        ]
                    );
                } else {
                    assert_eq!(strip, pal.series());
                }
                assert_ne!(pal.chart_coral, pal.quota_color(15.0));
                assert_ne!(pal.chart_amber, pal.warm);
                for other in &SCHEMES[..i] {
                    assert_ne!(pal.selected, other.palette(light).selected);
                    assert_ne!(pal.accent, other.palette(light).accent);
                    assert_ne!(pal.net_up, other.palette(light).net_up);
                }
            }
        }
    }

    #[test]
    fn chart_labels_have_contrast_in_both_modes() {
        for light in [true, false] {
            for entry in &SCHEMES {
                let scheme = entry.id;
                let p = entry.palette(light);
                for bg in [
                    p.canvas,
                    p.rail,
                    p.card,
                    p.tile,
                    p.input,
                    p.selected,
                    p.preview_bg,
                ] {
                    for color in p.series().into_iter().chain([
                        p.net_up,
                        p.net_down,
                        p.mem_pool,
                        p.mem_commit,
                        p.gpu_shared,
                        p.disk_read,
                        p.disk_write,
                    ]) {
                        let label =
                            crate::ui::meter::chart_label_ink(hex_color(color), hex_color(bg));
                        assert!(
                            rgb_contrast(label, hex_color(bg)) >= 4.5,
                            "light={light} scheme={scheme}: {color} on {bg}"
                        );
                    }
                }
                let drive = hex_color(p.chart_coral);
                let badge = crate::ui::meter::blend(hex_color(p.card), drive, 0.14);
                assert!(rgb_contrast(drive, badge) >= 4.5);
            }
        }
    }

    // Machado et al. (2009), full-severity protanopia/deuteranopia on linear sRGB.
    const PROTANOPIA: [[f32; 3]; 3] = [
        [0.152286, 1.052583, -0.204868],
        [0.114503, 0.786281, 0.099216],
        [-0.003882, -0.048116, 1.051998],
    ];
    const DEUTERANOPIA: [[f32; 3]; 3] = [
        [0.367322, 0.860646, -0.227968],
        [0.280085, 0.672501, 0.047413],
        [-0.011820, 0.042940, 0.968881],
    ];

    fn transform(m: [[f32; 3]; 3], [r, g, b]: [f32; 3]) -> [f32; 3] {
        m.map(|[x, y, z]| x * r + y * g + z * b)
    }

    fn simulated_lab(color: D2D1_COLOR_F, simulation: [[f32; 3]; 3]) -> [f32; 3] {
        let rgb = transform(simulation, linear_rgb(color)).map(|s| s.clamp(0.0, 1.0));
        // OKLab's perceptual axes make distances meaningful across hue and lightness.
        let lms = transform(
            [
                [0.4122215, 0.5363325, 0.0514460],
                [0.2119035, 0.6806995, 0.1073970],
                [0.0883025, 0.2817188, 0.6299787],
            ],
            rgb,
        )
        .map(f32::cbrt);
        transform(
            [
                [0.2104543, 0.7936178, -0.0040720],
                [1.9779985, -2.4285922, 0.4505937],
                [0.0259040, 0.7827718, -0.8086758],
            ],
            lms,
        )
    }

    const IDENTITY: [[f32; 3]; 3] = [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
    ];

    fn pair_distance(a: D2D1_COLOR_F, b: D2D1_COLOR_F, matrix: [[f32; 3]; 3]) -> f32 {
        let [l1, a1, b1] = simulated_lab(a, matrix);
        let [l2, a2, b2] = simulated_lab(b, matrix);
        ((l1 - l2).powi(2) + (a1 - a2).powi(2) + (b1 - b2).powi(2)).sqrt()
    }

    pub(crate) fn assert_pair_separation(a: D2D1_COLOR_F, b: D2D1_COLOR_F, min_dist: f32) {
        for matrix in [IDENTITY, PROTANOPIA, DEUTERANOPIA] {
            let distance = pair_distance(a, b, matrix);
            assert!(
                distance >= min_dist,
                "{a:?} vs {b:?}: {distance:.3} < {min_dist:.3}"
            );
        }
    }

    #[test]
    fn data_marks_contrast_and_categories_survive_color_vision_simulation() {
        for light in [true, false] {
            for entry in &SCHEMES {
                let scheme = entry.id;
                let p = entry.palette(light);
                let marks = [
                    p.chart_blue,
                    p.chart_pink,
                    p.chart_amber,
                    p.chart_mint,
                    p.chart_purple,
                    p.chart_coral,
                    p.quota_low,
                    p.warm,
                    p.net_up,
                    p.net_down,
                    p.mem_pool,
                    p.mem_commit,
                    p.gpu_shared,
                    p.disk_read,
                    p.disk_write,
                ];
                for a in marks {
                    assert!(
                        contrast(a, p.card) >= 3.0,
                        "scheme={scheme} light={light}: {a} on card {}",
                        p.card
                    );
                }
                for a in [p.chart_purple, p.mem_pool, p.mem_commit] {
                    assert!(
                        contrast(a, p.track) >= 3.0,
                        "scheme={scheme} light={light}: {a} on track {}",
                        p.track
                    );
                }
                for a in [p.net_down, p.chart_mint, p.warning, p.quota_low, p.danger] {
                    assert!(
                        contrast(a, p.quota_track) >= 3.0,
                        "scheme={scheme} light={light}: {a} on quota_track {}",
                        p.quota_track
                    );
                }
                let card = hex_color(p.card);
                let hist = |hex| crate::ui::meter::blend(card, hex_color(hex), p.history_opacity);
                let paired = [
                    (p.net_up, p.net_down),
                    (p.chart_blue, p.chart_pink),
                    (p.chart_purple, p.mem_pool),
                    (p.chart_purple, p.mem_commit),
                    (p.chart_amber, p.gpu_shared),
                    (p.disk_read, p.disk_write),
                ];
                let min_pair = if scheme == MONO { 0.11 } else { 0.08 };
                for (a, b) in paired {
                    assert_pair_separation(hex_color(a), hex_color(b), min_pair);
                    assert_pair_separation(hist(a), hist(b), min_pair);
                }
                if scheme == MONO {
                    for hex in [
                        p.accent,
                        p.selected_border,
                        p.danger_border,
                        p.success,
                        p.warning,
                        p.danger,
                        p.quota_low,
                        p.warm,
                        p.chart_blue,
                        p.chart_pink,
                        p.chart_amber,
                        p.chart_mint,
                        p.chart_purple,
                        p.chart_coral,
                        p.net_up,
                        p.net_down,
                        p.mem_pool,
                        p.mem_commit,
                        p.gpu_shared,
                        p.disk_read,
                        p.disk_write,
                    ] {
                        let c = hex_color(hex);
                        let spread = c.r.max(c.g).max(c.b) - c.r.min(c.g).min(c.b);
                        assert!(spread < 0.01, "mono role must be achromatic: {hex}");
                    }
                } else {
                    // All 7 taskbar categories stay clearly separated in normal vision.
                    let bar7 = [
                        p.net_up,
                        p.net_down,
                        p.chart_blue,
                        p.chart_purple,
                        p.chart_amber,
                        p.chart_coral,
                        p.chart_mint,
                    ];
                    for (i, a) in bar7.iter().enumerate() {
                        for b in &bar7[i + 1..] {
                            let d = pair_distance(hex_color(a), hex_color(b), IDENTITY);
                            assert!(d >= 0.075, "light={light} {a} vs {b} too similar: {d:.3}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn system_contrast_uses_opaque_system_color_pairs() {
        assert_eq!(intern_colorref(0x00563412), "#123456");
        for (canvas, ink) in [("#000000", "#FFFFFF"), ("#FFFFFF", "#000000")] {
            let colors = SystemContrastColors {
                canvas,
                ink,
                selected: ink,
                selected_ink: canvas,
            };
            let p = contrast_palette(colors, ink);
            assert_eq!(p.canvas, canvas);
            assert_eq!(p.preview_bg, canvas);
            assert_eq!(p.input_border, ink);
            assert!(contrast(colors.selected_ink, colors.selected) >= 4.5);
            assert_eq!(p.series(), [ink; 6]);
            assert!(contrast(p.accent, p.selected) >= 4.5);

            let light = luminance(canvas) > luminance(ink);
            SYSTEM_CONTRAST.with(|cache| {
                let old = cache.replace(Some(SystemContrast {
                    colors,
                    palette: p,
                    light,
                }));
                let mode = if light { 2 } else { 1 };
                let actual = (
                    is_light(mode),
                    palette_with_scheme(mode, 2).canvas,
                    strip_ink(BLUE, !light),
                    palette_with_scheme(mode, DEFAULT_SCHEME).quota_color(12.0),
                );
                cache.set(old);
                assert_eq!(actual, (light, canvas, ink, ink));
            });
        }
    }
}
