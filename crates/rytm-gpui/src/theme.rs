use gpui::{App, BoxShadow, Hsla, Rgba, SharedString, px, rgb};
use gpui_component::{Theme, ThemeColor, ThemeMode};
use rytm_core::{AdaptivePalette, AppConfig, GlassMode, i18n::Locale};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RytmThemePalette {
    pub id: &'static str,
    pub name_en: &'static str,
    pub name_ja: &'static str,
    pub dark: bool,
    pub adaptive_tint: bool,
    pub canvas: u32,
    pub elevated: u32,
    pub panel: u32,
    pub well: u32,
    pub hover: u32,
    pub border: u32,
    pub border_strong: u32,
    pub foreground: u32,
    pub secondary_text: u32,
    pub muted_text: u32,
    pub on_accent: u32,
    pub accent: u32,
    pub secondary_accent: u32,
    pub danger: u32,
    pub warning: u32,
    pub radius: u8,
    pub radius_large: u8,
}

pub static THEME_REGISTRY: &[RytmThemePalette; 20] = &[
    RytmThemePalette {
        id: "studio-noir",
        name_en: "Studio Noir",
        name_ja: "スタジオ・ノワール",
        dark: true,
        adaptive_tint: true,
        canvas: 0x0e0f12,
        elevated: 0x15171c,
        panel: 0x191b22,
        well: 0x0a0b0e,
        hover: 0x22252e,
        border: 0x252832,
        border_strong: 0x363b49,
        foreground: 0xf0f2f5,
        secondary_text: 0xa1a8b8,
        muted_text: 0x828a9b,
        on_accent: 0x141414,
        accent: 0xe5a94c,
        secondary_accent: 0x4cc9a0,
        danger: 0xf0606d,
        warning: 0xe6a832,
        radius: 4,
        radius_large: 4,
    },
    RytmThemePalette {
        id: "kyoto-washi",
        name_en: "Kyoto Washi",
        name_ja: "京都和紙",
        dark: false,
        adaptive_tint: false,
        canvas: 0xf5f1e8,
        elevated: 0xfbf9f3,
        panel: 0xede7da,
        well: 0xe8e1d3,
        hover: 0xe4dccb,
        border: 0xd8cfbe,
        border_strong: 0xbdb19c,
        foreground: 0x1c1917,
        secondary_text: 0x575049,
        muted_text: 0x5f574d,
        on_accent: 0xffffff,
        accent: 0xab3a24,
        secondary_accent: 0x1f6c57,
        danger: 0xb82525,
        warning: 0x8c4d00,
        radius: 6,
        radius_large: 8,
    },
    RytmThemePalette {
        id: "oled-ink",
        name_en: "OLED Ink",
        name_ja: "OLEDインク",
        dark: true,
        adaptive_tint: true,
        canvas: 0x000000,
        elevated: 0x08080a,
        panel: 0x0d0d11,
        well: 0x040406,
        hover: 0x17171d,
        border: 0x222228,
        border_strong: 0x3b3b45,
        foreground: 0xffffff,
        secondary_text: 0xa8abb5,
        muted_text: 0x808899,
        on_accent: 0x141414,
        accent: 0xe8ecf2,
        secondary_accent: 0x38bdf8,
        danger: 0xf87171,
        warning: 0xfbbf24,
        radius: 2,
        radius_large: 2,
    },
    RytmThemePalette {
        id: "braun-atelier",
        name_en: "Braun Atelier",
        name_ja: "ブラウン・アトリエ",
        dark: false,
        adaptive_tint: false,
        canvas: 0xeae8e3,
        elevated: 0xf4f2ee,
        panel: 0xdfdcd5,
        well: 0xd8d5cd,
        hover: 0xd4d0c8,
        border: 0xc2beb5,
        border_strong: 0x9e998e,
        foreground: 0x181818,
        secondary_text: 0x4d4c48,
        muted_text: 0x585650,
        on_accent: 0xffffff,
        accent: 0xa63309,
        secondary_accent: 0x20634c,
        danger: 0xaa2222,
        warning: 0x894c00,
        radius: 4,
        radius_large: 4,
    },
    RytmThemePalette {
        id: "mcintosh-blue",
        name_en: "McIntosh Blue",
        name_ja: "マッキントッシュ・ブルー",
        dark: true,
        adaptive_tint: false,
        canvas: 0x080b10,
        elevated: 0x0e131b,
        panel: 0x131b27,
        well: 0x06080c,
        hover: 0x1a2536,
        border: 0x1f2c3f,
        border_strong: 0x314663,
        foreground: 0xedf3fc,
        secondary_text: 0x9cb2cf,
        muted_text: 0x728ab0,
        on_accent: 0x141414,
        accent: 0x2ea8ff,
        secondary_accent: 0x38d9a9,
        danger: 0xf87171,
        warning: 0xf5b642,
        radius: 2,
        radius_large: 2,
    },
    RytmThemePalette {
        id: "nord-frost",
        name_en: "Nord Frost",
        name_ja: "ノード・フロスト",
        dark: false,
        adaptive_tint: false,
        canvas: 0xeceff4,
        elevated: 0xf8fafc,
        panel: 0xe5e9f0,
        well: 0xdfe4ed,
        hover: 0xd8dee9,
        border: 0xcbd3e0,
        border_strong: 0xaeb9cb,
        foreground: 0x2e3440,
        secondary_text: 0x4c566a,
        muted_text: 0x526075,
        on_accent: 0xffffff,
        accent: 0x2d6496,
        secondary_accent: 0x246966,
        danger: 0xb91c1c,
        warning: 0x8f5706,
        radius: 6,
        radius_large: 8,
    },
    RytmThemePalette {
        id: "tokyo-rain",
        name_en: "Tokyo Rain",
        name_ja: "東京の雨",
        dark: true,
        adaptive_tint: true,
        canvas: 0x11151d,
        elevated: 0x171c27,
        panel: 0x1e2432,
        well: 0x0d1017,
        hover: 0x262e40,
        border: 0x273042,
        border_strong: 0x39455e,
        foreground: 0xe6ecf5,
        secondary_text: 0x99a6bd,
        muted_text: 0x828ca1,
        on_accent: 0x141414,
        accent: 0x6ba4ff,
        secondary_accent: 0x4dd4c0,
        danger: 0xf87171,
        warning: 0xf5b642,
        radius: 4,
        radius_large: 4,
    },
    RytmThemePalette {
        id: "sakura-dusk",
        name_en: "Sakura Dusk",
        name_ja: "桜の夕暮れ",
        dark: true,
        adaptive_tint: true,
        canvas: 0x161218,
        elevated: 0x1f1922,
        panel: 0x27202b,
        well: 0x100d12,
        hover: 0x322938,
        border: 0x342a3a,
        border_strong: 0x4a3c52,
        foreground: 0xf5edf2,
        secondary_text: 0xbaa6b3,
        muted_text: 0x9a8795,
        on_accent: 0x141414,
        accent: 0xf094b4,
        secondary_accent: 0xe8b878,
        danger: 0xfb7185,
        warning: 0xf5b642,
        radius: 6,
        radius_large: 8,
    },
    RytmThemePalette {
        id: "matcha-zen",
        name_en: "Matcha Zen",
        name_ja: "抹茶・禅",
        dark: false,
        adaptive_tint: false,
        canvas: 0xeef2eb,
        elevated: 0xf7f9f5,
        panel: 0xe3e9de,
        well: 0xdce3d6,
        hover: 0xd6dfd0,
        border: 0xc7d1c0,
        border_strong: 0xa6b59d,
        foreground: 0x1c2419,
        secondary_text: 0x475443,
        muted_text: 0x57654f,
        on_accent: 0xffffff,
        accent: 0x356b38,
        secondary_accent: 0x7b5a1f,
        danger: 0xb91c1c,
        warning: 0x8d5606,
        radius: 6,
        radius_large: 8,
    },
    RytmThemePalette {
        id: "amber-tape",
        name_en: "Amber Tape",
        name_ja: "アンバーテープ",
        dark: true,
        adaptive_tint: false,
        canvas: 0x131210,
        elevated: 0x1b1916,
        panel: 0x24211c,
        well: 0x0d0c0a,
        hover: 0x2e2a23,
        border: 0x332e26,
        border_strong: 0x4a4236,
        foreground: 0xf3ede2,
        secondary_text: 0xb5ab99,
        muted_text: 0x948b7c,
        on_accent: 0x141414,
        accent: 0xff9e2c,
        secondary_accent: 0x4cd488,
        danger: 0xf87171,
        warning: 0xfbbf24,
        radius: 4,
        radius_large: 4,
    },
    RytmThemePalette {
        id: "swiss-gallery",
        name_en: "Swiss Gallery",
        name_ja: "スイス・ギャラリー",
        dark: false,
        adaptive_tint: false,
        canvas: 0xffffff,
        elevated: 0xfafafa,
        panel: 0xf3f3f4,
        well: 0xefefef,
        hover: 0xe8e8ea,
        border: 0xdcdce0,
        border_strong: 0xb4b4bc,
        foreground: 0x111113,
        secondary_text: 0x4d4d55,
        muted_text: 0x63636d,
        on_accent: 0xffffff,
        accent: 0xd21e25,
        secondary_accent: 0x18181b,
        danger: 0xb91c1c,
        warning: 0x995d07,
        radius: 2,
        radius_large: 2,
    },
    RytmThemePalette {
        id: "catppuccin-mocha",
        name_en: "Catppuccin Mocha",
        name_ja: "キャットプシン・モカ",
        dark: true,
        adaptive_tint: true,
        canvas: 0x1e1e2e,
        elevated: 0x242436,
        panel: 0x2b2b40,
        well: 0x181825,
        hover: 0x363650,
        border: 0x383852,
        border_strong: 0x4c4c6d,
        foreground: 0xcdd6f4,
        secondary_text: 0xa6adc8,
        muted_text: 0x8f95b0,
        on_accent: 0x141414,
        accent: 0xcba6f7,
        secondary_accent: 0x94e2d5,
        danger: 0xf38ba8,
        warning: 0xf9e2af,
        radius: 6,
        radius_large: 8,
    },
    RytmThemePalette {
        id: "cyber-neon",
        name_en: "Cyber Neon",
        name_ja: "サイバー・ネオン",
        dark: true,
        adaptive_tint: true,
        canvas: 0x090b16,
        elevated: 0x101428,
        panel: 0x171d3a,
        well: 0x060811,
        hover: 0x202950,
        border: 0x242d54,
        border_strong: 0x394880,
        foreground: 0xeef6ff,
        secondary_text: 0xa8b8dc,
        muted_text: 0x8d9ec8,
        on_accent: 0x08111a,
        accent: 0x22d3ee,
        secondary_accent: 0xf472b6,
        danger: 0xfb7185,
        warning: 0xfbbf24,
        radius: 4,
        radius_large: 4,
    },
    RytmThemePalette {
        id: "sunset-lofi",
        name_en: "Sunset Lofi",
        name_ja: "サンセット・ローファイ",
        dark: true,
        adaptive_tint: true,
        canvas: 0x181118,
        elevated: 0x221822,
        panel: 0x2c1f2b,
        well: 0x120c12,
        hover: 0x3a2938,
        border: 0x3e2c3c,
        border_strong: 0x573e54,
        foreground: 0xfaf0eb,
        secondary_text: 0xceb2ba,
        muted_text: 0xb1929c,
        on_accent: 0x1a0d08,
        accent: 0xff8a5c,
        secondary_accent: 0xf5c26b,
        danger: 0xfb7185,
        warning: 0xf5b642,
        radius: 6,
        radius_large: 8,
    },
    RytmThemePalette {
        id: "emerald-vinyl",
        name_en: "Emerald Vinyl",
        name_ja: "エメラルド・バイナル",
        dark: true,
        adaptive_tint: false,
        canvas: 0x0a1410,
        elevated: 0x101e18,
        panel: 0x162921,
        well: 0x070e0b,
        hover: 0x1f372d,
        border: 0x213a2f,
        border_strong: 0x325747,
        foreground: 0xecf7f1,
        secondary_text: 0xa5c4b5,
        muted_text: 0x88aa9a,
        on_accent: 0x071710,
        accent: 0x34d399,
        secondary_accent: 0xeab308,
        danger: 0xfb7185,
        warning: 0xfbbf24,
        radius: 4,
        radius_large: 4,
    },
    RytmThemePalette {
        id: "aurora-glass",
        name_en: "Aurora Glass",
        name_ja: "オーロラ・グラス",
        dark: true,
        adaptive_tint: true,
        canvas: 0x0c131a,
        elevated: 0x121c26,
        panel: 0x192734,
        well: 0x080e13,
        hover: 0x223547,
        border: 0x253748,
        border_strong: 0x385168,
        foreground: 0xedf7fa,
        secondary_text: 0xa3becb,
        muted_text: 0x87a4b3,
        on_accent: 0x071a19,
        accent: 0x5eead4,
        secondary_accent: 0xa78bfa,
        danger: 0xfb7185,
        warning: 0xfbbf24,
        radius: 6,
        radius_large: 8,
    },
    RytmThemePalette {
        id: "crimson-studio",
        name_en: "Crimson Studio",
        name_ja: "クリムゾン・スタジオ",
        dark: true,
        adaptive_tint: false,
        canvas: 0x120c0e,
        elevated: 0x1a1215,
        panel: 0x24191e,
        well: 0x0c080a,
        hover: 0x302128,
        border: 0x38262d,
        border_strong: 0x523741,
        foreground: 0xf8eff2,
        secondary_text: 0xc8adb6,
        muted_text: 0xad8e99,
        on_accent: 0x14080c,
        accent: 0xff5c77,
        secondary_accent: 0x38bdf8,
        danger: 0xff7a8a,
        warning: 0xfbbf24,
        radius: 2,
        radius_large: 2,
    },
    RytmThemePalette {
        id: "pastel-cream",
        name_en: "Pastel Cream",
        name_ja: "パステル・クリーム",
        dark: false,
        adaptive_tint: false,
        canvas: 0xfaf5ee,
        elevated: 0xfffcf7,
        panel: 0xf1e8dc,
        well: 0xebe0d2,
        hover: 0xe6dacb,
        border: 0xddd0c0,
        border_strong: 0xc0b09c,
        foreground: 0x261b20,
        secondary_text: 0x59464f,
        muted_text: 0x635059,
        on_accent: 0xffffff,
        accent: 0xa23b62,
        secondary_accent: 0x2c6866,
        danger: 0xb91c1c,
        warning: 0x905500,
        radius: 6,
        radius_large: 8,
    },
    RytmThemePalette {
        id: "ocean-abyss",
        name_en: "Ocean Abyss",
        name_ja: "オーシャン・アビス",
        dark: true,
        adaptive_tint: true,
        canvas: 0x07111e,
        elevated: 0x0c1a2c,
        panel: 0x12263e,
        well: 0x050b14,
        hover: 0x193454,
        border: 0x1d3554,
        border_strong: 0x2d507c,
        foreground: 0xebf5ff,
        secondary_text: 0x9ab8d8,
        muted_text: 0x82a3c7,
        on_accent: 0x061420,
        accent: 0x38bdf8,
        secondary_accent: 0x2dd4bf,
        danger: 0xfb7185,
        warning: 0xfbbf24,
        radius: 4,
        radius_large: 4,
    },
    RytmThemePalette {
        id: "monochrome-zen",
        name_en: "Monochrome Zen",
        name_ja: "モノクローム・禅",
        dark: false,
        adaptive_tint: false,
        canvas: 0xf2f2f0,
        elevated: 0xfafaf8,
        panel: 0xe7e7e4,
        well: 0xe1e1dd,
        hover: 0xdcdcd8,
        border: 0xcecec8,
        border_strong: 0xa8a8a0,
        foreground: 0x141413,
        secondary_text: 0x474744,
        muted_text: 0x595954,
        on_accent: 0xffffff,
        accent: 0x242426,
        secondary_accent: 0x4b5563,
        danger: 0xb91c1c,
        warning: 0x8f5400,
        radius: 2,
        radius_large: 2,
    },
];

pub fn find_theme(id: &str) -> Option<&'static RytmThemePalette> {
    let input = id.trim().to_ascii_lowercase();
    let canonical = match input.as_str() {
        "kodama-dark" | "obsidian-vinyl" | "gruvbox-warm" => "studio-noir",
        "kodama-light" | "kyoto-paper" | "solarized-light" => "kyoto-washi",
        "midnight-violet" | "solarized-dark" => "tokyo-rain",
        "tokyo-neon" | "synthwave-84" => "cyber-neon",
        "sakura-mist" | "rose-pine" => "sakura-dusk",
        "nordic-frost" => "nord-frost",
        "forest-moss" => "emerald-vinyl",
        "everforest" => "matcha-zen",
        "amber-vinyl" | "phosphor-studio" => "amber-tape",
        "oled-obsidian" | "oled-pure" => "oled-ink",
        "dracula-pro" => "catppuccin-mocha",
        "catppuccin-latte" => "pastel-cream",
        "monochrome-studio" => "monochrome-zen",
        _ => input.as_str(),
    };
    THEME_REGISTRY
        .iter()
        .find(|palette| palette.id == canonical)
}

pub fn theme(id: &str) -> &'static RytmThemePalette {
    find_theme(id).unwrap_or(&THEME_REGISTRY[0])
}

fn parse_hex(hex: &str) -> Option<u32> {
    let hex = hex.strip_prefix('#')?;
    let value = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(value),
        3 => {
            let r = (value >> 8) & 15;
            let g = (value >> 4) & 15;
            let b = value & 15;
            Some((r * 17) << 16 | (g * 17) << 8 | (b * 17))
        }
        _ => None,
    }
}

fn oklch_rgb(color: &str) -> Option<u32> {
    let color = color.strip_prefix("oklch(")?.strip_suffix(')')?;
    let mut parts = color.split_whitespace();
    let l: f32 = parts.next()?.parse().ok()?;
    let c: f32 = parts.next()?.parse().ok()?;
    let h: f32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || ![l, c, h].into_iter().all(f32::is_finite) {
        return None;
    }
    let (sn, cs) = h.to_radians().sin_cos();
    let (a, b) = (c * cs, c * sn);
    let lms = [
        (l + 0.39633778 * a + 0.21580376 * b).powi(3),
        (l - 0.105561346 * a - 0.06385417 * b).powi(3),
        (l - 0.08948418 * a - 1.2914855 * b).powi(3),
    ];
    let [l, m, s] = lms;
    let linear = [
        4.0767417 * l - 3.3077116 * m + 0.23096994 * s,
        -1.268438 * l + 2.6097574 * m - 0.3413194 * s,
        -0.0041960863 * l - 0.7034186 * m + 1.7076147 * s,
    ];
    Some(linear.into_iter().fold(0, |rgb, c| {
        let c = c.clamp(0.0, 1.0);
        let encoded = if c < 0.0031308 {
            12.92 * c
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (rgb << 8) | (encoded * 255.0).round() as u32
    }))
}

pub fn mix_accent(base: u32, art: u32, amount: f32) -> u32 {
    let mut tint = rgb(art);
    tint.a = amount.clamp(0.0, 1.0);
    let blended: Rgba = rgb(base).blend(tint);
    u32::from(blended) >> 8
}

/// Inner control fill: the palette colour as is, or a see-through wash over the glass.
pub(crate) fn veil(color: u32, mode: GlassMode, glass_alpha: f32) -> Rgba {
    let color = rgb(color);
    match mode {
        GlassMode::Off => color,
        GlassMode::Clear | GlassMode::Dark => color.alpha(glass_alpha),
    }
}

/// Panel, well and hover fills for controls on the chrome, so the backdrop keeps showing
/// through them on glass.
pub(crate) fn control_fills(palette: &RytmThemePalette, mode: GlassMode) -> (Rgba, Rgba, Rgba) {
    (
        veil(palette.panel, mode, 0.55),
        veil(palette.well, mode, 0.5),
        veil(palette.hover, mode, 0.7),
    )
}

/// Selected-state tint. Glass is lighter than opaque chrome, so the tint is stronger there.
pub(crate) fn selected_fill(accent: Rgba, mode: GlassMode, base: f32) -> Rgba {
    let boost = match mode {
        GlassMode::Off => 0.0,
        GlassMode::Clear => 0.14,
        GlassMode::Dark => 0.08,
    };
    accent.alpha(base + boost)
}

pub(crate) fn glow(color: Rgba, alpha: f32, blur: f32) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.0), px(0.0), color.alpha(alpha).into()).blur_radius(px(blur))]
}

/// Accent-like colours in `Clear` stay at or below this relative luminance, so the white
/// `on_accent` glyph keeps 7:1 and the colour stays above 3:1 on the palest backdrop dip.
const CLEAR_ACCENT_CEILING: f32 = 0.10;
/// Accent-like colours in `Dark` stay at or above this relative luminance, so the ink
/// `on_accent` glyph keeps 7:1 and the colour reads as neon on the deep indigo glass.
const DARK_ACCENT_FLOOR: f32 = 0.32;
/// Chroma a chromatic colour regains when it moves to the readable side, so the neon survives.
const NEON_CHROMA: f32 = 0.12;
/// Below this chroma a colour counts as grey and moves without inventing a hue.
const ACHROMATIC_CHROMA: f32 = 0.03;

struct GlassTone {
    dark: bool,
    canvas: u32,
    elevated: u32,
    panel: u32,
    well: u32,
    hover: u32,
    border: u32,
    border_strong: u32,
    foreground: u32,
    secondary_text: u32,
    muted_text: u32,
    on_accent: u32,
    accent_limit: f32,
}

const GLASS_CLEAR: GlassTone = GlassTone {
    dark: false,
    canvas: 0xe8f0fc,
    elevated: 0xf5f9ff,
    panel: 0xeaf1fd,
    well: 0xdde8f8,
    hover: 0xd5e3f8,
    border: 0xc4d4ee,
    border_strong: 0x9db2d8,
    foreground: 0x0c1226,
    secondary_text: 0x273252,
    muted_text: 0x3f4b6e,
    on_accent: 0xffffff,
    accent_limit: CLEAR_ACCENT_CEILING,
};

const GLASS_DARK: GlassTone = GlassTone {
    dark: true,
    canvas: 0x080a1a,
    elevated: 0x10132a,
    panel: 0x171a38,
    well: 0x050713,
    hover: 0x232860,
    border: 0x2a3070,
    border_strong: 0x4850a2,
    foreground: 0xf9faff,
    secondary_text: 0xd3d8f2,
    muted_text: 0xb3bae4,
    on_accent: 0x050714,
    accent_limit: DARK_ACCENT_FLOOR,
};

fn linear_channel(value: u32) -> f32 {
    let c = (value & 0xff) as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn encoded_channel(linear: f32) -> u32 {
    let c = linear.clamp(0.0, 1.0);
    let encoded = if c < 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round() as u32
}

fn linear_rgb(color: u32) -> [f32; 3] {
    [
        linear_channel(color >> 16),
        linear_channel(color >> 8),
        linear_channel(color),
    ]
}

fn pack_linear([r, g, b]: [f32; 3]) -> u32 {
    encoded_channel(r) << 16 | encoded_channel(g) << 8 | encoded_channel(b)
}

fn relative_luminance([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn luminance(color: u32) -> f32 {
    relative_luminance(linear_rgb(color))
}

fn oklab(color: u32) -> [f32; 3] {
    let [r, g, b] = linear_rgb(color);
    let l = (0.41222147 * r + 0.53633255 * g + 0.051445995 * b).cbrt();
    let m = (0.2119035 * r + 0.6806995 * g + 0.10739696 * b).cbrt();
    let s = (0.08830246 * r + 0.28171884 * g + 0.6299787 * b).cbrt();
    [
        0.21045426 * l + 0.7936178 * m - 0.004072047 * s,
        1.9779985 * l - 2.4285922 * m + 0.4505937 * s,
        0.025904037 * l + 0.78277177 * m - 0.80867577 * s,
    ]
}

fn oklch_linear(l: f32, c: f32, h: f32) -> [f32; 3] {
    let (sn, cs) = h.to_radians().sin_cos();
    let (a, b) = (c * cs, c * sn);
    let lms = [
        (l + 0.39633778 * a + 0.21580376 * b).powi(3),
        (l - 0.105561346 * a - 0.06385417 * b).powi(3),
        (l - 0.08948418 * a - 1.2914855 * b).powi(3),
    ];
    let [l, m, s] = lms;
    [
        4.0767417 * l - 3.3077116 * m + 0.23096994 * s,
        -1.268438 * l + 2.6097574 * m - 0.3413194 * s,
        -0.0041960863 * l - 0.7034186 * m + 1.7076147 * s,
    ]
}

/// Highest chroma not above `c` that still fits sRGB at this lightness and hue.
fn fit_chroma(l: f32, c: f32, h: f32) -> [f32; 3] {
    let inside = |rgb: [f32; 3]| rgb.iter().all(|c| (-0.001..=1.001).contains(c));
    let full = oklch_linear(l, c, h);
    if inside(full) {
        return full;
    }
    let (mut fits, mut spills) = (0.0, c);
    for _ in 0..12 {
        let mid = (fits + spills) * 0.5;
        if inside(oklch_linear(l, mid, h)) {
            fits = mid;
        } else {
            spills = mid;
        }
    }
    oklch_linear(l, fits, h)
}

/// Moves only OKLCH lightness, keeping hue and chroma, until the colour is at least (`lighten`)
/// or at most (`!lighten`) `limit` in relative luminance. A colour already past the limit is
/// returned untouched.
fn fit_luminance(color: u32, lighten: bool, limit: f32) -> u32 {
    let readable = |y: f32| if lighten { y >= limit } else { y <= limit };
    if readable(luminance(color)) {
        return color;
    }
    let [lightness, a, b] = oklab(color);
    let chroma = a.hypot(b);
    let chroma = if chroma > ACHROMATIC_CHROMA {
        chroma.max(NEON_CHROMA)
    } else {
        chroma
    };
    let hue = b.atan2(a).to_degrees();
    let probe = |l: f32| pack_linear(fit_chroma(l, chroma, hue));
    let (mut pass, mut fail) = (if lighten { 1.0 } else { 0.0 }, lightness);
    for _ in 0..16 {
        let mid = (pass + fail) * 0.5;
        if readable(luminance(probe(mid))) {
            pass = mid;
        } else {
            fail = mid;
        }
    }
    probe(pass)
}

/// Pulls `amount` of `source`'s hue and chroma into `base` without touching its lightness.
fn tint(base: u32, source: u32, amount: f32) -> u32 {
    let [lightness, a, b] = oklab(base);
    let [_, source_a, source_b] = oklab(source);
    let a = a + (source_a - a) * amount;
    let b = b + (source_b - b) * amount;
    pack_linear(fit_chroma(lightness, a.hypot(b), b.atan2(a).to_degrees()))
}

impl RytmThemePalette {
    /// Re-bases the resolved palette onto the pearl (`Clear`) or deep-indigo (`Dark`) glass
    /// while the accent, its art adaptation and any custom colours keep their hue.
    fn glass(self, mode: GlassMode, custom_canvas: Option<u32>) -> Self {
        let tone = match mode {
            GlassMode::Off => return self,
            GlassMode::Clear => &GLASS_CLEAR,
            GlassMode::Dark => &GLASS_DARK,
        };
        let accent_tint = |base, amount| tint(base, self.accent, amount);
        let readable = |color| fit_luminance(color, tone.dark, tone.accent_limit);
        Self {
            dark: tone.dark,
            canvas: custom_canvas.map_or_else(
                || accent_tint(tone.canvas, 0.10),
                |custom| tint(tone.canvas, custom, 0.35),
            ),
            elevated: accent_tint(tone.elevated, 0.06),
            panel: accent_tint(tone.panel, 0.09),
            well: accent_tint(tone.well, 0.10),
            hover: accent_tint(tone.hover, 0.18),
            border: accent_tint(tone.border, 0.18),
            border_strong: accent_tint(tone.border_strong, 0.22),
            foreground: tone.foreground,
            secondary_text: tone.secondary_text,
            muted_text: tone.muted_text,
            on_accent: tone.on_accent,
            accent: readable(self.accent),
            secondary_accent: readable(self.secondary_accent),
            danger: readable(self.danger),
            warning: readable(self.warning),
            ..self
        }
    }

    pub fn name(&self, locale: Locale) -> &'static str {
        match locale {
            Locale::En => self.name_en,
            Locale::Ja => self.name_ja,
        }
    }

    pub fn resolve(config: &AppConfig, art: Option<&AdaptivePalette>) -> Self {
        let mut palette = *theme(&config.theme);
        if palette.adaptive_tint
            && config.album_art_adaptive_tint
            && let Some(art) = art.and_then(|art| {
                oklch_rgb(&art.accent_luminous).or_else(|| parse_hex(&art.accent_luminous))
            })
        {
            palette.accent = mix_accent(palette.accent, art, 0.12);
        }
        let mut custom_canvas = None;
        if config.custom_theme.enabled {
            if let Some(color) = config
                .custom_theme
                .accent_hex
                .as_deref()
                .and_then(parse_hex)
            {
                palette.accent = color;
            }
            if let Some(color) = config
                .custom_theme
                .canvas_hex
                .as_deref()
                .and_then(parse_hex)
            {
                palette.canvas = color;
                custom_canvas = Some(color);
            }
            if let Some(color) = config
                .custom_theme
                .accent_secondary_hex
                .as_deref()
                .and_then(parse_hex)
            {
                palette.secondary_accent = color;
            }
        }
        palette.glass(config.glass_mode, custom_canvas)
    }
}

#[cfg(target_os = "windows")]
pub const JAPANESE_FONT_STACK: &[&str] = &["Yu Gothic UI", "Meiryo", "Segoe UI"];
#[cfg(target_os = "macos")]
pub const JAPANESE_FONT_STACK: &[&str] = &["Hiragino Sans"];
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const JAPANESE_FONT_STACK: &[&str] = &["Noto Sans CJK JP", "Noto Sans JP"];

/// What the library fills with the danger colour and what it draws on it. Its own dark set puts
/// dark red on red, so the close button's cross disappeared under the pointer. The words of a button
/// that deletes lie on a tint of their own colour: they need some of the text colour to be read on it.
fn danger_colors(palette: &RytmThemePalette, colors: &mut ThemeColor) {
    let danger: Hsla = rgb(palette.danger).into();
    colors.danger = danger;
    colors.danger_hover = rgb(mix_accent(palette.danger, palette.foreground, 0.12)).into();
    colors.danger_active = rgb(mix_accent(palette.danger, palette.canvas, 0.12)).into();
    colors.danger_foreground = rgb(palette.on_accent).into();
    colors.button_danger = danger.opacity(0.12);
    colors.button_danger_hover = danger.opacity(0.18);
    colors.button_danger_active = danger.opacity(0.22);
    colors.button_danger_foreground =
        rgb(mix_accent(palette.danger, palette.foreground, 0.3)).into();
}

fn pick_japanese_font<S: AsRef<str>>(
    stack: &[&'static str],
    font_names: &[S],
) -> Option<&'static str> {
    stack.iter().copied().find(|family| {
        font_names
            .iter()
            .any(|name| name.as_ref().eq_ignore_ascii_case(family))
    })
}

pub fn sync_gpui_theme(palette: &RytmThemePalette, cx: &mut App) {
    static RESOLVED_JA_FONT: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
    let mode = if palette.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    if !cx.has_global::<Theme>() || Theme::global(cx).mode != mode {
        Theme::change(mode, None, cx);
    }
    let font = *RESOLVED_JA_FONT.get_or_init(|| {
        let font_names = cx.text_system().all_font_names();
        pick_japanese_font(JAPANESE_FONT_STACK, &font_names)
    });
    Theme::update(cx, |theme| {
        if let Some(font) = font {
            theme.font_family = SharedString::new_static(font);
        }
        theme.radius = px(f32::from(palette.radius));
        theme.radius_lg = px(f32::from(palette.radius_large));
        let colors = &mut theme.colors;
        colors.background = rgb(palette.canvas).into();
        colors.foreground = rgb(palette.foreground).into();
        colors.border = rgb(palette.border).into();
        colors.input = rgb(palette.border_strong).into();
        colors.ring = rgb(palette.accent).into();
        colors.accent = rgb(palette.hover).into();
        colors.accent_foreground = colors.foreground;
        colors.primary = rgb(palette.accent).into();
        colors.primary_foreground = rgb(palette.on_accent).into();
        colors.button_primary = colors.primary;
        colors.button_primary_hover =
            rgb(mix_accent(palette.accent, palette.foreground, 0.12)).into();
        colors.button_primary_active = rgb(mix_accent(palette.accent, palette.canvas, 0.16)).into();
        colors.button_primary_foreground = colors.primary_foreground;
        colors.secondary = rgb(palette.panel).into();
        colors.secondary_foreground = rgb(palette.secondary_text).into();
        colors.muted = rgb(palette.well).into();
        colors.muted_foreground = rgb(palette.muted_text).into();
        colors.popover = rgb(palette.elevated).into();
        colors.sidebar = rgb(palette.elevated).into();
        colors.link = colors.primary;
        danger_colors(palette, colors);
        colors.warning = rgb(palette.warning).into();
        colors.success = rgb(palette.secondary_accent).into();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_match_web_metadata_and_resolve_legacy_names() {
        let source = include_str!("../../../ui/js/themes.js");
        let css = include_str!("../../../ui/styles/kodama.css");
        let ids: std::collections::HashSet<_> =
            THEME_REGISTRY.iter().map(|theme| theme.id).collect();
        assert_eq!(ids.len(), 20);
        for palette in THEME_REGISTRY {
            assert!(source.contains(&format!("id: \"{}\"", palette.id)));
            let css = css
                .split_once(&format!("[data-theme=\"{}\"]", palette.id))
                .unwrap()
                .1
                .split_once('}')
                .unwrap()
                .0;
            for (name, value) in [
                ("bg-canvas", palette.canvas),
                ("accent-luminous", palette.accent),
                ("text-primary", palette.foreground),
                ("bg-panel", palette.panel),
            ] {
                assert!(
                    css.contains(&format!("--{name}: #{value:06x};")),
                    "{} {name}",
                    palette.id
                );
            }
        }
        for id in [
            "kodama-dark",
            "kodama-light",
            "midnight-violet",
            "tokyo-neon",
            "sakura-mist",
            "nordic-frost",
            "forest-moss",
            "amber-vinyl",
            "oled-obsidian",
            "synthwave-84",
            "ocean-abyss",
            "solarized-dark",
            "solarized-light",
            "dracula-pro",
            "catppuccin-mocha",
            "catppuccin-latte",
            "gruvbox-warm",
            "rose-pine",
            "everforest",
            "monochrome-studio",
        ] {
            assert!(find_theme(id).is_some(), "{id}");
        }
    }

    #[test]
    fn accent_blend_keeps_expected_endpoints() {
        assert_eq!(mix_accent(0xff0000, 0x0000ff, 0.0), 0xff0000);
        assert_eq!(mix_accent(0xff0000, 0x0000ff, 1.0), 0x0000ff);
    }

    fn contrast_y(a: f32, b: f32) -> f32 {
        let (hi, lo) = if a > b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn contrast(a: u32, b: u32) -> f32 {
        contrast_y(luminance(a), luminance(b))
    }

    fn chroma(color: u32) -> f32 {
        let [_, a, b] = oklab(color);
        a.hypot(b)
    }

    fn hue_gap(a: u32, b: u32) -> f32 {
        let hue = |color| {
            let [_, x, y] = oklab(color);
            y.atan2(x).to_degrees()
        };
        let gap = (hue(a) - hue(b)).rem_euclid(360.0);
        gap.min(360.0 - gap)
    }

    fn glass_palettes() -> impl Iterator<Item = (RytmThemePalette, RytmThemePalette)> {
        THEME_REGISTRY.iter().flat_map(|base| {
            [GlassMode::Clear, GlassMode::Dark]
                .into_iter()
                .map(|mode| (*base, base.glass(mode, None)))
        })
    }

    fn config(theme: &str, glass_mode: GlassMode) -> AppConfig {
        AppConfig {
            theme: theme.to_string(),
            glass_mode,
            ..AppConfig::default()
        }
    }

    #[test]
    fn glass_text_and_accents_stay_readable_on_every_theme() {
        for (base, glass) in glass_palettes() {
            let tag = format!("{} dark={}", base.id, glass.dark);
            let backdrop = if glass.dark { 0.07 } else { 0.55 };
            let on_backdrop = |color: u32| contrast_y(luminance(color), backdrop);
            assert!(on_backdrop(glass.foreground) >= 8.0, "{tag} foreground");
            assert!(on_backdrop(glass.secondary_text) >= 6.0, "{tag} secondary");
            assert!(on_backdrop(glass.muted_text) >= 4.5, "{tag} muted");
            for surface in [
                glass.canvas,
                glass.elevated,
                glass.panel,
                glass.well,
                glass.hover,
            ] {
                assert!(contrast(glass.foreground, surface) >= 12.0, "{tag} fg");
                assert!(contrast(glass.secondary_text, surface) >= 8.0, "{tag} sec");
                assert!(contrast(glass.muted_text, surface) >= 6.0, "{tag} muted");
            }
            for color in [
                glass.accent,
                glass.secondary_accent,
                glass.danger,
                glass.warning,
            ] {
                assert!(on_backdrop(color) >= 3.0, "{tag} {color:06x} backdrop");
                assert!(contrast(color, glass.elevated) >= 4.5, "{tag} {color:06x}");
            }
            for fill in [glass.accent, glass.secondary_accent] {
                assert!(contrast(glass.on_accent, fill) >= 7.0, "{tag} on_accent");
            }
        }
    }

    #[test]
    fn what_lies_on_the_danger_colour_can_be_read_on_every_theme() {
        let hex = |color: Hsla| u32::from(color.to_rgb()) >> 8;
        let themes = THEME_REGISTRY.iter().copied();
        for palette in themes.chain(glass_palettes().map(|(_, glass)| glass)) {
            let tag = format!("{} dark={}", palette.id, palette.dark);
            let mut colors = ThemeColor::default();
            danger_colors(&palette, &mut colors);
            for fill in [colors.danger, colors.danger_hover, colors.danger_active] {
                let ratio = contrast(hex(colors.danger_foreground), hex(fill));
                assert!(ratio >= 4.5, "{tag} {:06x} {ratio}", hex(fill));
            }
            let words = hex(colors.button_danger_foreground);
            for ground in [palette.canvas, palette.elevated, palette.panel] {
                for fill in [
                    colors.button_danger,
                    colors.button_danger_hover,
                    colors.button_danger_active,
                ] {
                    let button = mix_accent(ground, hex(fill.opacity(1.0)), fill.a);
                    let ratio = contrast(words, button);
                    assert!(ratio >= 4.5, "{tag} on {ground:06x} at {} {ratio}", fill.a);
                }
            }
        }
    }

    #[test]
    fn glass_only_moves_lightness_and_keeps_readable_colors() {
        for (base, glass) in glass_palettes() {
            let tag = format!("{} dark={}", base.id, glass.dark);
            let pairs = [
                (base.accent, glass.accent),
                (base.secondary_accent, glass.secondary_accent),
                (base.danger, glass.danger),
                (base.warning, glass.warning),
            ];
            for (original, fitted) in pairs {
                let readable = if glass.dark {
                    luminance(original) >= DARK_ACCENT_FLOOR
                } else {
                    luminance(original) <= CLEAR_ACCENT_CEILING
                };
                if readable {
                    assert_eq!(fitted, original, "{tag} {original:06x}");
                    continue;
                }
                if glass.dark {
                    assert!(luminance(fitted) > luminance(original), "{tag}");
                } else {
                    assert!(luminance(fitted) < luminance(original), "{tag}");
                }
                if chroma(original) > 0.05 {
                    assert!(
                        hue_gap(original, fitted) < 8.0,
                        "{tag} {original:06x} -> {fitted:06x}"
                    );
                }
            }
        }
    }

    #[test]
    fn glass_keeps_theme_identity_and_off_is_a_no_op() {
        for (base, glass) in glass_palettes() {
            assert_eq!(glass.id, base.id);
            assert_eq!(glass.name_en, base.name_en);
            assert_eq!(glass.name_ja, base.name_ja);
            assert_eq!(glass.adaptive_tint, base.adaptive_tint);
            assert_eq!(
                (glass.radius, glass.radius_large),
                (base.radius, base.radius_large)
            );
            assert_eq!(base.glass(GlassMode::Off, Some(0x123456)), base);
        }
    }

    #[test]
    fn clear_and_dark_pick_the_matching_polarity() {
        let base = THEME_REGISTRY[0];
        let clear = base.glass(GlassMode::Clear, None);
        let dark = base.glass(GlassMode::Dark, None);
        assert!(!clear.dark && dark.dark);
        assert!(luminance(clear.canvas) > 0.7 && luminance(dark.canvas) < 0.02);
        assert!(luminance(clear.foreground) < 0.05 && luminance(dark.foreground) > 0.8);
    }

    #[test]
    fn custom_canvas_only_tints_the_glass_canvas() {
        let base = THEME_REGISTRY[0];
        for mode in [GlassMode::Clear, GlassMode::Dark] {
            let plain = base.glass(mode, None);
            for custom in [0x000000, 0xffffff, 0xff2200, 0x0044ff] {
                let tinted = base.glass(mode, Some(custom));
                assert_eq!(tinted.foreground, plain.foreground);
                assert_eq!(tinted.accent, plain.accent);
                assert!(contrast(tinted.foreground, tinted.canvas) >= 12.0);
                assert!(contrast(tinted.muted_text, tinted.canvas) >= 6.0);
            }
            assert_ne!(base.glass(mode, Some(0xff2200)).canvas, plain.canvas);
        }
    }

    #[test]
    fn tint_keeps_lightness_and_fit_is_idempotent() {
        let base = 0xf5f9ff;
        let tinted = tint(base, 0xff2200, 0.2);
        assert!((oklab(base)[0] - oklab(tinted)[0]).abs() < 0.01);
        assert_ne!(base, tinted);
        for color in [0xffffff, 0x000000, 0xffe600, 0x2ea8ff, 0x808080] {
            for (lighten, limit) in [(false, CLEAR_ACCENT_CEILING), (true, DARK_ACCENT_FLOOR)] {
                let once = fit_luminance(color, lighten, limit);
                assert_eq!(fit_luminance(once, lighten, limit), once);
                if lighten {
                    assert!(luminance(once) >= limit);
                } else {
                    assert!(luminance(once) <= limit);
                }
            }
        }
        assert!(chroma(fit_luminance(0x808080, true, DARK_ACCENT_FLOOR)) < 0.01);
    }

    #[test]
    fn color_math_matches_reference_values() {
        assert_eq!(pack_linear(linear_rgb(0x336699)), 0x336699);
        assert!((luminance(0xffffff) - 1.0).abs() < 1e-4);
        assert!(luminance(0x000000).abs() < 1e-6);
        assert!((contrast(0xffffff, 0x000000) - 21.0).abs() < 0.01);
        let [l, a, b] = oklab(0xffffff);
        assert!((l - 1.0).abs() < 1e-3 && a.abs() < 1e-3 && b.abs() < 1e-3);
    }

    #[test]
    fn glass_off_keeps_the_stock_palette_art_tint_and_custom_overrides() {
        let art = AdaptivePalette {
            accent_luminous: "#336699".to_string(),
            ..AdaptivePalette::default()
        };
        for base in THEME_REGISTRY {
            let mut cfg = config(base.id, GlassMode::Off);
            assert_eq!(RytmThemePalette::resolve(&cfg, None), *base, "{}", base.id);

            cfg.album_art_adaptive_tint = true;
            let accent = if base.adaptive_tint {
                mix_accent(base.accent, 0x336699, 0.12)
            } else {
                base.accent
            };
            assert_eq!(
                RytmThemePalette::resolve(&cfg, Some(&art)),
                RytmThemePalette { accent, ..*base },
                "{}",
                base.id
            );

            cfg.custom_theme.enabled = true;
            cfg.custom_theme.accent_hex = Some("#112233".to_string());
            cfg.custom_theme.canvas_hex = Some("#445566".to_string());
            cfg.custom_theme.accent_secondary_hex = Some("#778899".to_string());
            let custom = RytmThemePalette::resolve(&cfg, Some(&art));
            assert_eq!(
                (custom.accent, custom.canvas, custom.secondary_accent),
                (0x112233, 0x445566, 0x778899),
                "{}",
                base.id
            );
        }
    }

    #[test]
    fn glass_follows_art_and_custom_colours_without_touching_the_config() {
        let art = AdaptivePalette {
            accent_luminous: "#ff2200".to_string(),
            ..AdaptivePalette::default()
        };
        for mode in [GlassMode::Clear, GlassMode::Dark] {
            for base in THEME_REGISTRY {
                let mut cfg = config(base.id, mode);
                cfg.album_art_adaptive_tint = true;
                let adapted = RytmThemePalette {
                    accent: if base.adaptive_tint {
                        mix_accent(base.accent, 0xff2200, 0.12)
                    } else {
                        base.accent
                    },
                    ..*base
                };
                assert_eq!(
                    RytmThemePalette::resolve(&cfg, Some(&art)),
                    adapted.glass(mode, None),
                    "{}",
                    base.id
                );

                cfg.custom_theme.enabled = true;
                cfg.custom_theme.accent_hex = Some("#ffe600".to_string());
                cfg.custom_theme.canvas_hex = Some("#203040".to_string());
                let before = cfg.clone();
                let resolved = RytmThemePalette::resolve(&cfg, Some(&art));
                assert_eq!(cfg, before);
                let custom = RytmThemePalette {
                    accent: 0xffe600,
                    canvas: 0x203040,
                    ..adapted
                };
                assert_eq!(resolved, custom.glass(mode, Some(0x203040)), "{}", base.id);
                if mode == GlassMode::Dark {
                    assert_eq!(resolved.accent, 0xffe600);
                } else {
                    assert!(luminance(resolved.accent) <= CLEAR_ACCENT_CEILING);
                    assert!(hue_gap(0xffe600, resolved.accent) < 8.0);
                }
            }
        }
    }

    #[test]
    fn glass_mode_selects_polarity_through_resolve() {
        for base in THEME_REGISTRY {
            let off = RytmThemePalette::resolve(&config(base.id, GlassMode::Off), None);
            let clear = RytmThemePalette::resolve(&config(base.id, GlassMode::Clear), None);
            let dark = RytmThemePalette::resolve(&config(base.id, GlassMode::Dark), None);
            assert_eq!(off, *base);
            assert!(!clear.dark && dark.dark, "{}", base.id);
            assert!(clear != off && dark != off && clear != dark, "{}", base.id);
        }
    }

    #[test]
    fn glass_fill_helpers_only_change_glass_modes() {
        let base = THEME_REGISTRY[0];
        assert_eq!(veil(0x336699, GlassMode::Off, 0.5), rgb(0x336699));
        assert_eq!(
            veil(0x336699, GlassMode::Clear, 0.5),
            rgb(0x336699).alpha(0.5)
        );
        assert_eq!(
            control_fills(&base, GlassMode::Off),
            (rgb(base.panel), rgb(base.well), rgb(base.hover))
        );
        for mode in [GlassMode::Clear, GlassMode::Dark] {
            let (panel, well, hover) = control_fills(&base, mode);
            assert_eq!(
                [panel, well, hover].map(|c| u32::from(c.alpha(1.0)) >> 8),
                [base.panel, base.well, base.hover]
            );
            assert!([panel, well, hover].iter().all(|c| c.a > 0.0 && c.a < 1.0));
        }
        let accent = rgb(0x336699);
        assert_eq!(
            selected_fill(accent, GlassMode::Off, 0.14),
            accent.alpha(0.14)
        );
        for mode in [GlassMode::Clear, GlassMode::Dark] {
            assert!(selected_fill(accent, mode, 0.14).a > 0.14);
        }
        let shadows = glow(accent, 0.5, 12.0);
        assert_eq!(shadows.len(), 1);
        assert!((shadows[0].color.a - 0.5).abs() < 1e-6);
        assert_eq!(shadows[0].blur_radius, px(12.0));
    }

    #[test]
    fn pick_japanese_font_prefers_earlier_stack_entries_case_insensitively() {
        let stack = &["Yu Gothic UI", "Meiryo", "Segoe UI"];
        assert_eq!(
            pick_japanese_font(stack, &["segoe ui", "MEIRYO"]),
            Some("Meiryo")
        );
        assert_eq!(
            pick_japanese_font(stack, &["Segoe UI", "yu gothic ui", "Meiryo"]),
            Some("Yu Gothic UI")
        );
        assert_eq!(pick_japanese_font(stack, &["Arial", "Consolas"]), None);
        assert_eq!(
            pick_japanese_font(JAPANESE_FONT_STACK, JAPANESE_FONT_STACK),
            JAPANESE_FONT_STACK.first().copied()
        );
    }
}
