//! Numeric IDs are persisted in settings, independently of display order.
use super::{Palette, Series, DARK_PALETTE, LIGHT_PALETTE, PINK, SERIES_KEYS};

pub const PRISM: i32 = 0;
pub const DEFAULT_SCHEME: i32 = PRISM;
pub const MONO: i32 = 3;

pub struct Scheme {
    pub id: i32,
    pub name: &'static str,
    pub light: Palette,
    pub dark: Palette,
}

impl Scheme {
    pub fn palette(&self, light: bool) -> &Palette {
        if light {
            &self.light
        } else {
            &self.dark
        }
    }

    // Settings and detail popups share the same theme-matched selection controls.
    pub fn settings_palette(&self, light: bool) -> Palette {
        *self.palette(light)
    }

    pub fn strip_accent(&self, base: &'static str, light: bool) -> &'static str {
        let Some(i) = SERIES_KEYS.iter().position(|&key| key == base) else {
            return base;
        };
        let pal = self.palette(light);
        if self.id == MONO {
            // Keep taskbar hardware gauges uniformly crisp while separating upload from download.
            if base == PINK {
                pal.chart_pink
            } else {
                pal.chart_blue
            }
        } else {
            pal.series()[i]
        }
    }
}

pub fn scheme(id: i32) -> &'static Scheme {
    // Map retired Graphite Blue to Monochrome; other retired schemes fall back to Colorful.
    let id = match id {
        8 => MONO,
        _ => id,
    };
    SCHEMES.iter().find(|s| s.id == id).unwrap_or(&SCHEMES[0])
}

// SERIES_KEYS order: CPU (orange), CPU companion (deep/peach orange), GPU (bright gold),
// battery (green), memory (purple), disk (pink). Network gets dedicated red/blue slots below
// so all seven taskbar categories use pure chromatic basic colors (zero gray, zero transitional hues).
pub(super) const PRISM_LIGHT: Series = [
    "#DE5800", "#8F3000", "#C28A00", "#0F7235", "#864BF6", "#BD1D68",
];
pub(super) const PRISM_DARK: Series = [
    "#FF8A2B", "#FFD0A2", "#FACC15", "#38D978", "#A78BFA", "#F472B6",
];
pub(super) const PRISM_NET_LIGHT: (&str, &str) = ("#DC2626", "#1D5CE6");
pub(super) const PRISM_NET_DARK: (&str, &str) = ("#FF5252", "#5CA4FF");
// Same-hue secondary companions: (mem_pool, mem_commit, gpu_shared, disk_read, disk_write).
pub(super) const PRISM_COMPANION_LIGHT: (&str, &str, &str, &str, &str) = (
    "#4C1D95", "#5B21B6", "#6B4C00", "#831246", "#DE4B90",
);
pub(super) const PRISM_COMPANION_DARK: (&str, &str, &str, &str, &str) = (
    "#E6DAFF", "#D4C2FF", "#FFF09E", "#F472B6", "#FCE0F0",
);

// Pure achromatic grayscale (R == G == B): zero chromatic ink across UI, status, weather and charts.
const MONO_LIGHT: Palette = Palette {
    selected: "#E2E2E6",
    selected_border: "#4A4A4A",
    danger_border: "#5C5C5C",
    accent: "#181818",
    success: "#383838",
    warning: "#464646",
    danger: "#101010",
    quota_low: "#2E2E2E",
    warm: "#525252",
    chart_blue: "#181818",
    chart_pink: "#6E6E6E",
    chart_amber: "#242424",
    chart_mint: "#383838",
    chart_purple: "#424242",
    chart_coral: "#565656",
    net_up: "#6E6E6E",
    net_down: "#181818",
    mem_pool: "#6E6E6E",
    mem_commit: "#181818",
    gpu_shared: "#6E6E6E",
    disk_read: "#181818",
    disk_write: "#6E6E6E",
    ..LIGHT_PALETTE
};

const MONO_DARK: Palette = Palette {
    selected: "#36363A",
    selected_border: "#B2B2B2",
    danger_border: "#9C9C9C",
    accent: "#F4F4F4",
    success: "#D8D8D8",
    warning: "#C8C8C8",
    danger: "#FFFFFF",
    quota_low: "#E0E0E0",
    warm: "#B6B6B6",
    chart_blue: "#FAFAFA",
    chart_pink: "#969696",
    chart_amber: "#F5F5F5",
    chart_mint: "#DDDDDD",
    chart_purple: "#CECECE",
    chart_coral: "#B2B2B2",
    net_up: "#969696",
    net_down: "#FAFAFA",
    mem_pool: "#969696",
    mem_commit: "#FAFAFA",
    gpu_shared: "#969696",
    disk_read: "#FAFAFA",
    disk_write: "#969696",
    ..DARK_PALETTE
};

pub static SCHEMES: [Scheme; 2] = [
    Scheme {
        id: PRISM,
        name: "多彩",
        light: LIGHT_PALETTE,
        dark: DARK_PALETTE,
    },
    Scheme {
        id: MONO,
        name: "单色",
        light: MONO_LIGHT,
        dark: MONO_DARK,
    },
];
