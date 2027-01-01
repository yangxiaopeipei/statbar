//! Numeric IDs are persisted in settings, independently of display order.
use super::{Palette, Series, DARK_PALETTE, LIGHT_PALETTE, SERIES_KEYS};

pub const PRISM: i32 = 0;
pub const DEFAULT_SCHEME: i32 = PRISM;
const LAVA: i32 = 9;
const AURORA: i32 = 10;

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
        self.palette(light).series()[i]
    }
}

pub fn scheme(id: i32) -> &'static Scheme {
    // Preserve the nearest accent for retired Orange Soda, Berry Pink and Lime Green.
    let id = match id {
        5 => LAVA,
        6 | 7 => AURORA,
        _ => id,
    };
    SCHEMES.iter().find(|s| s.id == id).unwrap_or(&SCHEMES[0])
}

// SERIES_KEYS order: CPU/download, upload, GPU, battery, memory, disk.
pub(super) const PRISM_LIGHT: Series = [
    "#0075F5", "#DB3877", "#C4129E", "#121984", "#A45E0D", "#105432",
];
pub(super) const PRISM_DARK: Series = [
    "#00ECFF", "#FF6EB4", "#FF9935", "#58B2FF", "#FFDB00", "#10F596",
];

pub static SCHEMES: [Scheme; 3] = [
    Scheme {
        id: PRISM,
        name: "棱镜青",
        light: LIGHT_PALETTE,
        dark: DARK_PALETTE,
    },
    Scheme {
        id: LAVA,
        name: "熔岩橙",
        light: LIGHT_PALETTE.with_theme(
            "#FEDDBF",
            "#A44314",
            "#974017",
            [
                "#DA4500", "#667285", "#B40FE5", "#035362", "#8D1B3B", "#401702",
            ],
        ),
        dark: DARK_PALETTE.with_theme(
            "#4B311F",
            "#F3A365",
            "#F3AB74",
            [
                "#FF9200", "#AEB9C9", "#F8A98C", "#FFF4CC", "#FFD855", "#FECCA8",
            ],
        ),
    },
    Scheme {
        id: AURORA,
        name: "极光紫",
        light: LIGHT_PALETTE.with_theme(
            "#E5DEFF",
            "#6544A4",
            "#613A9F",
            [
                "#8338EC", "#118B52", "#0579AF", "#2C2C3C", "#7D2C01", "#80206C",
            ],
        ),
        dark: DARK_PALETTE.with_theme(
            "#392F54",
            "#C5ACF5",
            "#CCB6F5",
            [
                "#BF8BFF", "#01D98B", "#7DC4CB", "#EEFCFF", "#8EEFD5", "#CACAFE",
            ],
        ),
    },
];
