use gpui::{App, Rgba, SharedString, px, rgb};
use gpui_component::{Theme, ThemeMode};
use rytm_core::{AdaptivePalette, AppConfig, i18n::Locale};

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

impl RytmThemePalette {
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
        palette
    }
}

#[cfg(target_os = "windows")]
pub const JAPANESE_FONT_STACK: &[&str] = &["Yu Gothic UI", "Meiryo", "Segoe UI"];
#[cfg(target_os = "macos")]
pub const JAPANESE_FONT_STACK: &[&str] = &["Hiragino Sans"];
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub const JAPANESE_FONT_STACK: &[&str] = &["Noto Sans CJK JP", "Noto Sans JP"];

pub fn sync_gpui_theme(palette: &RytmThemePalette, cx: &mut App) {
    let mode = if palette.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    if !cx.has_global::<Theme>() || Theme::global(cx).mode != mode {
        Theme::change(mode, None, cx);
    }
    let font_names = cx.text_system().all_font_names();
    let font = JAPANESE_FONT_STACK.iter().copied().find(|family| {
        font_names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(family))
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
        colors.danger = rgb(palette.danger).into();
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
}
