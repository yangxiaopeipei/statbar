//! Built-in schemes. Numeric IDs are persisted in settings, independently of display order.
use super::{
    Palette, Series, CLASSIC, DARK_PALETTE, LIGHT_PALETTE, MONO, MORANDI, OCEAN, SERIES_KEYS,
};

pub const DEFAULT_SCHEME: i32 = 4;

pub struct Scheme {
    pub id: i32,
    pub name: &'static str,
    pub light: Palette,
    pub dark: Palette,
    // Translucent taskbar meters need different contrast than opaque charts.
    strip_light: Series,
    strip_dark: Series,
}

impl Scheme {
    pub fn palette(&self, light: bool) -> &Palette {
        if light {
            &self.light
        } else {
            &self.dark
        }
    }

    pub fn strip_accent(&self, base: &'static str, light: bool) -> &'static str {
        let Some(i) = SERIES_KEYS.iter().position(|&key| key == base) else {
            return base;
        };
        if light {
            self.strip_light[i]
        } else {
            self.strip_dark[i]
        }
    }

    pub fn strip_quota(&self, light: bool, remaining: f64) -> &'static str {
        let colors = if light {
            self.strip_light
        } else {
            self.strip_dark
        };
        self.palette(light).with_data(colors).quota_color(remaining)
    }
}

pub fn scheme(id: i32) -> &'static Scheme {
    SCHEMES.iter().find(|s| s.id == id).unwrap_or(&SCHEMES[0])
}

const REEF_LIGHT: Palette = Palette {
    canvas: "#F2F6FE",
    rail: "#EEF4FD",
    card: "#F8FBFF",
    card_border: "#E0E5EA",
    shell_border: "#D5D9DE",
    tile: "#EDF0F4",
    selected: "#D9EFFF",
    input: "#FFFFFF",
    input_border: "#787F89",
    button_border: "#78818A",
    selected_border: "#1B569F",
    danger_border: "#B96A74",
    line: "#DCE0E4",
    ink: "#172331",
    muted: "#515F71",
    dim: "#576474",
    accent: "#1B5BAB",
    success: "#096844",
    warning: "#885000",
    danger: "#AE2739",
    quota_low: "#9C4017",
    warm: "#885928",
    track: "#DCE0E4",
    quota_track: "#E0E4E8",
    preview_bg: "#E5EAF1",
    history_opacity: 0.97,
    legacy_colors: false,
    ..LIGHT_PALETTE
}
.with_data([
    "#1855D5", "#006C57", "#006A94", "#43701E", "#552DB9", "#405170",
]);

const REEF_DARK: Palette = Palette {
    canvas: "#0F1A27",
    rail: "#0E1723",
    card: "#111E2D",
    card_border: "#30363D",
    shell_border: "#35404D",
    tile: "#1D2938",
    selected: "#123A56",
    input: "#0D151E",
    input_border: "#84919F",
    button_border: "#7B8896",
    selected_border: "#82C6F4",
    danger_border: "#C17F85",
    line: "#2E3A47",
    ink: "#F3F7FB",
    muted: "#ADBCCA",
    dim: "#A5B3C3",
    accent: "#76C1F4",
    success: "#54DBA0",
    warning: "#FFD266",
    danger: "#FF8787",
    quota_low: "#FFA569",
    warm: "#D9AC76",
    track: "#303C49",
    quota_track: "#303C49",
    preview_bg: "#171B20",
    history_opacity: 0.97,
    legacy_colors: false,
    ..DARK_PALETTE
}
.with_data([
    "#52A9FF", "#22E5BA", "#6EE2FF", "#8BE469", "#C4B1FF", "#78BED3",
]);

const CITRUS_LIGHT: Palette = Palette {
    canvas: "#FDF7F1",
    rail: "#FCF4ED",
    card: "#FFFCF8",
    shell_border: "#DBDAD8",
    tile: "#F3F1EE",
    selected: "#FFE8D3",
    selected_border: "#974017",
    line: "#E2E0DE",
    accent: "#A44314",
    track: "#E2E0DE",
    quota_track: "#E6E5E2",
    ..REEF_LIGHT
}
.with_data([
    "#B14405", "#0762B0", "#7F4000", "#006950", "#7049D4", "#485978",
]);

const CITRUS_DARK: Palette = Palette {
    canvas: "#1E1A1A",
    rail: "#1A1718",
    card: "#241E1C",
    shell_border: "#44403F",
    tile: "#2F2927",
    selected: "#4B311F",
    input: "#171515",
    selected_border: "#F3AB74",
    line: "#3E3A38",
    accent: "#F3A365",
    track: "#403C3B",
    quota_track: "#403C3B",
    ..REEF_DARK
}
.with_data([
    "#FF9342", "#56C9FF", "#FFCC52", "#50DC9B", "#BD90EF", "#88E0FF",
]);

const BERRY_LIGHT: Palette = Palette {
    canvas: "#FDF4F9",
    rail: "#FCF0F6",
    card: "#FFFAFD",
    shell_border: "#DBD8DD",
    tile: "#F3EFF2",
    selected: "#FEE3F1",
    selected_border: "#96255D",
    line: "#E2DFE3",
    accent: "#A32562",
    track: "#E2DFE3",
    quota_track: "#E6E3E7",
    ..REEF_LIGHT
}
.with_data([
    "#B51465", "#6030CD", "#A14910", "#006757", "#175C9B", "#652D62",
]);

const BERRY_DARK: Palette = Palette {
    canvas: "#1E1824",
    rail: "#191520",
    card: "#231B29",
    shell_border: "#443E4A",
    tile: "#2E2634",
    selected: "#48273E",
    input: "#17131C",
    selected_border: "#F198C3",
    line: "#3E3744",
    accent: "#F18EBD",
    track: "#403946",
    quota_track: "#403946",
    ..REEF_DARK
}
.with_data([
    "#FF70B8", "#AE96FF", "#FFB177", "#5CE1BE", "#79C6FF", "#E4A3DE",
]);

const LIME_LIGHT: Palette = Palette {
    canvas: "#F5F9EF",
    rail: "#F2F7EB",
    card: "#FAFDF6",
    shell_border: "#D7DBD7",
    tile: "#EFF2EC",
    selected: "#E2F3C9",
    selected_border: "#436319",
    line: "#DEE1DD",
    accent: "#476916",
    track: "#DEE1DD",
    quota_track: "#E2E6E0",
    ..REEF_LIGHT
}
.with_data([
    "#4D7003", "#075DB4", "#047664", "#036433", "#5B2F9C", "#365969",
]);

const LIME_DARK: Palette = Palette {
    canvas: "#141C16",
    rail: "#121915",
    card: "#172117",
    shell_border: "#3A433B",
    tile: "#222C23",
    selected: "#2C4120",
    input: "#101612",
    selected_border: "#BFE883",
    line: "#333C34",
    accent: "#BAE776",
    track: "#353E36",
    quota_track: "#353E36",
    ..REEF_DARK
}
.with_data([
    "#B9EE43", "#3CB5FF", "#60EBC7", "#70D980", "#BCBEFF", "#90B6BF",
]);

const GRAPHITE_LIGHT: Palette = Palette {
    canvas: "#F3F5F7",
    rail: "#EFF2F5",
    card: "#FBFCFD",
    shell_border: "#C7CED6",
    tile: "#E9EEF3",
    selected: "#DDEBFA",
    selected_border: "#5383AB",
    line: "#D7DFE6",
    ink: "#1F2832",
    muted: "#566270",
    dim: "#5B6876",
    accent: "#245D91",
    success: "#236B50",
    warning: "#90530D",
    danger: "#A7353D",
    quota_low: "#984722",
    track: "#DCE3EA",
    quota_track: "#E1E8EE",
    history_opacity: 0.86,
    ..REEF_LIGHT
}
.with_data([
    "#28629B", "#236D64", "#154853", "#3D643B", "#404788", "#445269",
]);

const GRAPHITE_DARK: Palette = Palette {
    canvas: "#171A1E",
    rail: "#15181C",
    card: "#1D2126",
    shell_border: "#393F47",
    tile: "#272D34",
    selected: "#253D54",
    input: "#12161A",
    selected_border: "#669AC4",
    line: "#383F47",
    ink: "#EFF3F7",
    muted: "#A6B1BE",
    dim: "#9DA8B5",
    accent: "#8ABFEE",
    success: "#80CDAC",
    warning: "#F0B96C",
    danger: "#FA928E",
    quota_low: "#E89A6C",
    track: "#363D46",
    quota_track: "#37404A",
    history_opacity: 0.86,
    ..REEF_DARK
}
.with_data([
    "#79B1EA", "#85CCBF", "#A1E1E7", "#97C392", "#B4BFF2", "#99A9B8",
]);

const CLASSIC_LIGHT: Palette = Palette {
    canvas: "#F5F6F7",
    rail: "#F0F2F4",
    card: "#FCFDFD",
    shell_border: "#CDD3D8",
    tile: "#EDF0F3",
    selected: "#D9F2E9",
    selected_border: "#3D8370",
    line: "#D8DFE3",
    ink: "#1C252E",
    muted: "#55616E",
    dim: "#5D6875",
    accent: "#126A52",
    success: "#316B3A",
    warning: "#904D07",
    danger: "#AE303D",
    track: "#DDE3E8",
    quota_track: "#E2E7EB",
    history_opacity: 0.92,
    ..GRAPHITE_LIGHT
}
.with_data(CLASSIC.light);

const CLASSIC_DARK: Palette = Palette {
    canvas: "#16181B",
    rail: "#131518",
    card: "#1C1E22",
    shell_border: "#3A3E44",
    tile: "#272B30",
    selected: "#173B33",
    input: "#111316",
    selected_border: "#58AB90",
    line: "#373B42",
    ink: "#F1F4F6",
    muted: "#ADB5C0",
    dim: "#9FA9B4",
    accent: "#61DAAF",
    success: "#84D58C",
    warning: "#FFC16B",
    danger: "#FF9187",
    track: "#363B42",
    quota_track: "#383E45",
    history_opacity: 0.92,
    ..GRAPHITE_DARK
}
.with_data(CLASSIC.dark);

pub static SCHEMES: [Scheme; 9] = [
    Scheme {
        id: DEFAULT_SCHEME,
        name: "海岛蓝",
        light: REEF_LIGHT,
        dark: REEF_DARK,
        strip_light: [
            "#0B60ED", "#008264", "#007CA6", "#4C7A0D", "#5D30CE", "#445B81",
        ],
        strip_dark: REEF_DARK.series(),
    },
    Scheme {
        id: 5,
        name: "橙汽水",
        light: CITRUS_LIGHT,
        dark: CITRUS_DARK,
        strip_light: [
            "#CB4700", "#006BCE", "#8C4800", "#007757", "#5B29CB", "#485978",
        ],
        strip_dark: CITRUS_DARK.series(),
    },
    Scheme {
        id: 6,
        name: "莓果粉",
        light: BERRY_LIGHT,
        dark: BERRY_DARK,
        strip_light: [
            "#CF116D", "#792FEB", "#B05105", "#007556", "#186DC5", "#7B286D",
        ],
        strip_dark: BERRY_DARK.series(),
    },
    Scheme {
        id: 7,
        name: "青柠绿",
        light: LIME_LIGHT,
        dark: LIME_DARK,
        strip_light: [
            "#538000", "#006BE0", "#007D67", "#036433", "#6838BB", "#35647E",
        ],
        strip_dark: LIME_DARK.series(),
    },
    Scheme {
        id: 8,
        name: "石墨蓝",
        light: GRAPHITE_LIGHT,
        dark: GRAPHITE_DARK,
        strip_light: GRAPHITE_LIGHT.series(),
        strip_dark: GRAPHITE_DARK.series(),
    },
    Scheme {
        id: 0,
        name: "经典",
        light: CLASSIC_LIGHT,
        dark: CLASSIC_DARK,
        strip_light: [
            "#007F5D", "#4F53D6", "#0879A8", "#4C7B0F", "#7533B5", "#506484",
        ],
        strip_dark: CLASSIC_DARK.series(),
    },
    Scheme {
        id: 1,
        name: "海洋蓝",
        light: LIGHT_PALETTE.with_data(OCEAN.light),
        dark: DARK_PALETTE.with_data(OCEAN.dark),
        strip_light: [
            "#0070E0", "#7C3AED", "#0891B2", "#0D9668", "#7C3AED", "#2563EB",
        ],
        strip_dark: [
            "#38BDF8", "#818CF8", "#22D3EE", "#2DD4BF", "#818CF8", "#60A5FA",
        ],
    },
    Scheme {
        id: 2,
        name: "莫兰迪",
        light: LIGHT_PALETTE.with_data(MORANDI.light),
        dark: DARK_PALETTE.with_data(MORANDI.dark),
        strip_light: [
            "#4E79A7", "#B05B66", "#A97D38", "#478570", "#7A689C", "#B05B66",
        ],
        strip_dark: [
            "#6C95BF", "#C97B84", "#C8A064", "#68A48F", "#9A89B8", "#C97B84",
        ],
    },
    Scheme {
        id: 3,
        name: "极简",
        light: LIGHT_PALETTE.with_data(MONO.light),
        dark: DARK_PALETTE.with_data(MONO.dark),
        strip_light: ["#334155"; 6],
        strip_dark: ["#CBD5E1"; 6],
    },
];
