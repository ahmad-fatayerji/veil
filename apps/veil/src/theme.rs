//! Theme tokens from `packages/ui/src/styles/tokens.css` (light and dark)
//! and the accent rules of `packages/ui/src/appearance.ts`.

use gpui::{App, Global, Hsla, Rgba};

/// `#rrggbb` or `#rrggbbaa`.
pub fn hex(value: &str) -> Option<Hsla> {
    let digits = value.strip_prefix('#')?;
    if !matches!(digits.len(), 6 | 8) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    let alpha = if digits.len() == 8 { byte(6)? } else { 255 };
    Some(
        Rgba {
            r: f32::from(byte(0)?) / 255.,
            g: f32::from(byte(2)?) / 255.,
            b: f32::from(byte(4)?) / 255.,
            a: f32::from(alpha) / 255.,
        }
        .into(),
    )
}

macro_rules! tokens {
    ($($field:ident = $css:literal: $light:literal, $dark:literal;)*) => {
        /// Veil's colors for one appearance. Field names are the CSS
        /// variables in snake case.
        #[derive(Clone, Debug, PartialEq)]
        pub struct Theme {
            pub dark: bool,
            $(pub $field: Hsla,)*
        }

        impl Theme {
            fn base(dark: bool) -> Self {
                Self {
                    dark,
                    $($field: hex(if dark { $dark } else { $light }).expect("valid token"),)*
                }
            }

            /// Every color as `(css variable, value)`.
            pub fn tokens(&self) -> Vec<(&'static str, Hsla)> {
                vec![$(($css, self.$field),)*]
            }
        }
    };
}

tokens! {
    bg = "--bg": "#f3f3f3", "#1c1c1c";
    surface = "--surface": "#ffffff", "#242424";
    surface_raised = "--surface-raised": "#ffffff", "#2c2c2c";
    surface_sunken = "--surface-sunken": "#ebebeb", "#171717";
    surface_selected = "--surface-selected": "#ffffff", "#404040";
    fg = "--fg": "#1a1a1a", "#f0f0f0";
    fg_muted = "--fg-muted": "#5c5c5c", "#a8a8a8";
    border = "--border": "#e5e5e5", "#333333";
    border_strong = "--border-strong": "#d1d1d1", "#454545";
    hover = "--hover": "#0000000a", "#ffffff0f";
    pressed = "--pressed": "#00000012", "#ffffff17";
    accent = "--accent": "#0f62d6", "#6ea8ff";
    accent_hover = "--accent-hover": "#0d55bb", "#8cbaff";
    on_accent = "--on-accent": "#ffffff", "#0b1a33";
    accent_soft = "--accent-soft": "#e8f0fc", "#1f2f47";
    danger = "--danger": "#c42b1c", "#ff99a4";
    danger_hover = "--danger-hover": "#a92416", "#ffb3bb";
    on_danger = "--on-danger": "#ffffff", "#2b0a0e";
    caption_close = "--caption-close": "#c42b1c", "#c42b1c";
    success = "--success": "#0f7b0f", "#6ccb5f";
    warning = "--warning": "#9d5d00", "#fce100";
    scrim = "--scrim": "#00000066", "#00000099";
    brand_tile = "--brand-tile": "#ffffff", "#161616";
    brand_tile_border = "--brand-tile-border": "#cfcfcf", "#161616";
    brand_glyph = "--brand-glyph": "#161616", "#ffffff";
    brand_watermark = "--brand-watermark": "#e9e9e9", "#232323";
}

impl Global for Theme {}

/// tokens.css fonts.
pub const FONT_UI: &str = "Segoe UI Variable Text";
pub const FONT_DISPLAY: &str = "Segoe UI Variable Display";
pub const FONT_MONO: &str = "Cascadia Code";

/// The four accent tokens for one appearance, as `#rrggbb`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccentTokens {
    pub accent: String,
    pub accent_hover: String,
    pub on_accent: String,
    pub accent_soft: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccentShades {
    pub base: String,
    pub light: AccentTokens,
    pub dark: AccentTokens,
}

/// Light and dark accent tokens for an accent choice (`"veil"`,
/// `"windows"` or `"#rrggbb"`); `None` keeps tokens.css. On-accent text and
/// the accent stay at WCAG AA.
pub fn accent_shades(value: &str, palette: Option<&[String]>) -> Option<AccentShades> {
    let custom = is_hex6(value);
    let ramp = match value {
        "windows" => Some(palette.filter(|p| p.len() >= 7 && p.iter().all(|c| is_hex6(c)))?),
        _ if custom => None,
        _ => return None,
    };
    let base = ramp.map_or(value, |r| r[3].as_str()).to_ascii_lowercase();
    // Windows uses Dark1 as the accent in light mode and Light2 in dark mode.
    let light_base = ramp.map_or(base.clone(), |r| r[4].to_ascii_lowercase());
    let dark_base = ramp.map_or(base.clone(), |r| r[1].to_ascii_lowercase());
    let light = readable(&light_base, "#000000", "#ffffff");
    let dark = readable(
        &readable(&dark_base, "#ffffff", "#1c1c1c"),
        "#ffffff",
        "#111111",
    );
    Some(AccentShades {
        base,
        light: AccentTokens {
            accent_hover: mix(&light, "#000000", 0.14),
            on_accent: "#ffffff".into(),
            accent_soft: mix("#ffffff", &light, 0.12),
            accent: light,
        },
        dark: AccentTokens {
            accent_hover: mix(&dark, "#ffffff", 0.16),
            on_accent: "#111111".into(),
            accent_soft: mix("#1c1c1c", &dark, 0.22),
            accent: dark,
        },
    })
}

fn is_hex6(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn channels(color: &str) -> [f64; 3] {
    [1, 3, 5].map(|i| f64::from(u8::from_str_radix(&color[i..i + 2], 16).unwrap_or(0)))
}

/// appearance.ts `mix`: each channel moved `amount` toward `other`.
fn mix(color: &str, other: &str, amount: f64) -> String {
    let (a, b) = (channels(color), channels(other));
    let mut out = String::from("#");
    for i in 0..3 {
        // Math.round
        let value = (a[i] + (b[i] - a[i]) * amount + 0.5).floor();
        out.push_str(&format!("{:02x}", value as u8));
    }
    out
}

fn luminance(color: &str) -> f64 {
    let [r, g, b] = channels(color).map(|v| {
        let c = v / 255.;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: &str, b: &str) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Moves `color` toward `target` until it reaches 4.5:1 against `against`.
fn readable(color: &str, target: &str, against: &str) -> String {
    // The same float steps as appearance.ts.
    let mut amount = 0.0_f64;
    while amount <= 1. {
        let candidate = mix(color, target, amount);
        if contrast(&candidate, against) >= 4.5 {
            return candidate;
        }
        amount += 0.04;
    }
    mix(color, target, 1.)
}

/// Windows' `AccentPalette`: Light3, Light2, Light1, Accent, Dark1, Dark2 and
/// Dark3 as `#rrggbb`; the eighth entry is not part of the ramp.
pub fn parse_palette(bytes: &[u8]) -> Option<Vec<String>> {
    if bytes.len() < 28 {
        return None;
    }
    Some(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .take(7)
            .map(|[r, g, b, _]| format!("#{r:02x}{g:02x}{b:02x}"))
            .collect(),
    )
}

/// The Windows accent palette, if the system has one.
pub fn system_palette() -> Option<Vec<String>> {
    #[cfg(windows)]
    {
        let key = windows_registry::CURRENT_USER
            .open(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent")
            .ok()?;
        parse_palette(&key.get_value("AccentPalette").ok()?)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

impl Theme {
    /// tokens.css for `dark`, with the accent applied.
    pub fn new(dark: bool, accent: Option<&str>, palette: Option<&[String]>) -> Self {
        let mut theme = Self::base(dark);
        // No stored choice follows Windows, as 1.x.
        if let Some(shades) = accent_shades(accent.unwrap_or("windows"), palette) {
            let t = if dark { shades.dark } else { shades.light };
            let color = |v: &str| hex(v).expect("derived accent");
            theme.accent = color(&t.accent);
            theme.accent_hover = color(&t.accent_hover);
            theme.on_accent = color(&t.on_accent);
            theme.accent_soft = color(&t.accent_soft);
        }
        theme
    }

    /// Secondary button fills (normal, hover, pressed). In dark mode buttons
    /// sit on raised cards, so they start a step above the card.
    pub fn button_fills(&self) -> (Hsla, Hsla, Hsla) {
        let base = if self.dark {
            self.surface_raised.blend(self.fg.opacity(0.05))
        } else {
            self.surface
        };
        (
            base,
            base.blend(self.fg.opacity(0.05)),
            base.blend(self.fg.opacity(0.08)),
        )
    }

    /// The overlay colour for a hovered control, `amount` of the way in.
    pub fn hover_fill(&self, amount: f32) -> Hsla {
        let hover = if self.dark { self.pressed } else { self.hover };
        hover.opacity(amount)
    }

    /// Installs the theme as Veil's global and maps it onto gpui-component's
    /// theme so its widgets match.
    pub fn install(self, cx: &mut App) {
        use gpui_component::{Theme as Components, ThemeMode};
        let mode = if self.dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Components::change(mode, None, cx);
        let t = self.clone();
        Components::update(cx, |c| {
            c.font_family = FONT_UI.into();
            c.mono_font_family = FONT_MONO.into();
            c.radius = gpui::px(4.);
            let k = &mut c.colors;
            k.background = t.bg;
            k.foreground = t.fg;
            k.border = t.border;
            k.input = t.border_strong;
            k.ring = t.accent;
            k.caret = t.fg;
            k.selection = t.accent_soft;
            k.muted = t.surface_sunken;
            k.muted_foreground = t.fg_muted;
            // gpui-component halves this for ghost buttons in dark mode, so
            // give dark mode the stronger overlay to keep hover visible.
            k.accent = if t.dark { t.pressed } else { t.hover };
            k.accent_foreground = t.fg;
            k.popover = t.surface_raised;
            k.popover_foreground = t.fg;
            k.overlay = t.scrim;
            k.window_border = t.border_strong;
            k.title_bar = t.bg;
            k.title_bar_border = t.border;
            k.status_bar = t.bg;
            k.status_bar_border = t.border;
            k.primary = t.accent;
            k.primary_hover = t.accent_hover;
            k.primary_active = t.accent_hover;
            k.primary_foreground = t.on_accent;
            k.button_primary = t.accent;
            k.button_primary_hover = t.accent_hover;
            k.button_primary_active = t.accent_hover;
            k.button_primary_foreground = t.on_accent;
            // 1.x `.btn-secondary`: hover lifts toward the text colour rather
            // than sinking, so a hovered button never turns into a dark hole.
            let (base, hover, active) = t.button_fills();
            k.secondary = base;
            k.secondary_hover = hover;
            k.secondary_active = active;
            k.secondary_foreground = t.fg;
            k.button = base;
            k.button_hover = hover;
            k.button_active = active;
            k.button_foreground = t.fg;
            k.danger = t.danger;
            k.danger_hover = t.danger_hover;
            k.danger_active = t.danger_hover;
            k.danger_foreground = t.on_danger;
            k.button_danger = t.danger;
            k.button_danger_hover = t.danger_hover;
            k.button_danger_active = t.danger_hover;
            k.button_danger_foreground = t.on_danger;
            k.success = t.success;
            k.warning = t.warning;
            k.link = t.accent;
            // Sliders fill with the accent, like every other selected control.
            k.slider_bar = t.accent;
            k.slider_thumb = t.accent;
            k.link_hover = t.accent_hover;
            k.link_active = t.accent_hover;
            k.list = t.surface;
            k.list_hover = t.hover;
            k.list_active = t.accent_soft;
            k.list_active_border = t.accent;
            k.switch = t.border_strong;
            k.switch_thumb = t.surface;
            k.tab_bar = t.bg;
            k.tab = t.bg;
            k.tab_active = t.surface;
            k.tab_foreground = t.fg_muted;
            k.tab_active_foreground = t.fg;
        });
        cx.set_global(self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: &str) -> f64 {
        let channel = |i: usize| {
            let c = f64::from(u8::from_str_radix(&color[i..i + 2], 16).unwrap()) / 255.;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)
    }

    fn contrast(a: &str, b: &str) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// The Windows Personalization > Colors grid (appearance.ts).
    const WINDOWS_COLORS: [&str; 48] = [
        "#ffb900", "#ff8c00", "#f7630c", "#ca5010", "#da3b01", "#ef6950", "#d13438", "#ff4343",
        "#e74856", "#e81123", "#ea005e", "#c30052", "#e3008c", "#bf0077", "#c239b3", "#9a0089",
        "#0078d4", "#0063b1", "#8e8cd8", "#6b69d6", "#8764b8", "#744da9", "#b146c2", "#881798",
        "#0099bc", "#2d7d9a", "#00b7c3", "#038387", "#00b294", "#018574", "#00cc6a", "#10893e",
        "#7a7574", "#5d5a58", "#68768a", "#515c6b", "#567c73", "#486860", "#498205", "#107c10",
        "#767676", "#4c4a48", "#69797e", "#4a5459", "#647c64", "#525e54", "#847545", "#7e735f",
    ];

    #[test]
    fn keeps_every_windows_color_readable() {
        for color in WINDOWS_COLORS {
            let s = accent_shades(color, None).unwrap();
            assert!(contrast(&s.light.accent, "#ffffff") >= 4.5, "{color}");
            assert!(
                contrast(&s.light.accent, &s.light.on_accent) >= 4.5,
                "{color}"
            );
            assert!(contrast(&s.dark.accent, "#1c1c1c") >= 4.5, "{color}");
            assert!(
                contrast(&s.dark.accent, &s.dark.on_accent) >= 4.5,
                "{color}"
            );
        }
    }

    #[test]
    fn follows_the_windows_ramp_or_falls_back_to_veil_blue() {
        let palette: Vec<String> = [
            "#fb9d8b", "#f46762", "#ef2733", "#e81123", "#d20e1e", "#9e0912", "#6f0306",
        ]
        .map(String::from)
        .to_vec();
        let s = accent_shades("windows", Some(&palette)).unwrap();
        assert_eq!(s.base, "#e81123");
        assert_eq!(s.light.accent, "#d20e1e");
        assert_eq!(s.dark.accent, "#f46762");
        assert_eq!(accent_shades("windows", None), None);
        assert_eq!(accent_shades("veil", Some(&palette)), None);
        assert_eq!(accent_shades("#12345", None), None);
    }

    #[test]
    fn reads_the_seven_accent_shades_and_rejects_short_values() {
        let bytes = [
            0xfb, 0x9d, 0x8b, 0, 0xf4, 0x67, 0x62, 0, 0xef, 0x27, 0x33, 0, 0xe8, 0x11, 0x23, 0,
            0xd2, 0x0e, 0x1e, 0, 0x9e, 0x09, 0x12, 0, 0x6f, 0x03, 0x06, 0, 0x69, 0x79, 0x7e, 0,
        ];
        let palette = parse_palette(&bytes).unwrap();
        assert_eq!(palette.len(), 7);
        assert_eq!(palette[3], "#e81123");
        assert_eq!(palette[4], "#d20e1e");
        assert!(parse_palette(&bytes[..20]).is_none());
    }

    /// Every color variable in tokens.css, light and dark, is ported.
    #[test]
    fn theme_tokens_match_css() {
        let css = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/ui/src/styles/tokens.css"
        ))
        .unwrap();
        let dark_at = css.find(":root[data-theme='dark']").unwrap();
        for (block, theme) in [
            (&css[..dark_at], Theme::new(false, Some("veil"), None)),
            (&css[dark_at..], Theme::new(true, Some("veil"), None)),
        ] {
            let tokens = theme.tokens();
            let mut checked = 0;
            for line in block.lines() {
                let Some((name, value)) = line
                    .trim()
                    .strip_suffix(';')
                    .and_then(|l| l.split_once(':'))
                else {
                    continue;
                };
                let Some(color) = hex(value.trim()) else {
                    continue;
                };
                let ported = tokens.iter().find(|(css, _)| *css == name.trim());
                assert_eq!(
                    ported.map(|t| t.1),
                    Some(color),
                    "{} ({})",
                    name.trim(),
                    theme.dark
                );
                checked += 1;
            }
            assert!(checked >= 20, "parsed {checked} colors");
        }
    }

    #[test]
    fn custom_accent_overrides_the_four_accent_tokens() {
        let theme = Theme::new(false, Some("#e81123"), None);
        let shades = accent_shades("#e81123", None).unwrap();
        assert_eq!(theme.accent, hex(&shades.light.accent).unwrap());
        assert_eq!(theme.on_accent, hex(&shades.light.on_accent).unwrap());
        assert_eq!(theme.bg, Theme::new(false, None, None).bg);
    }
}
