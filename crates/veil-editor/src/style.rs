use gpui::{px, rgb, Edges, Hsla, Pixels, SharedString};

/// Typography and colors of one editor view.
#[derive(Clone, Debug, PartialEq)]
pub struct EditorStyle {
    pub font_family: SharedString,
    pub mono_family: SharedString,
    pub font_size: Pixels,
    /// Multiple of `font_size`.
    pub line_height: f32,
    pub text: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub selection: Hsla,
    /// Search matches, and the current one.
    pub search_match: Hsla,
    pub search_current: Hsla,
    pub code_background: Hsla,
    pub quote_bar: Hsla,
    /// Font-size multiples for headings 1–3.
    pub heading_scale: [f32; 3],
    /// Opacity of the document text (overlay setting); 1.0 is opaque.
    pub text_opacity: f32,
    pub padding: Edges<Pixels>,
    /// Markdown source mode: no gaps between lines.
    pub(crate) source: bool,
}

/// Semantic colors of one theme (`packages/ui/src/styles/tokens.css`).
struct Palette {
    fg: u32,
    fg_muted: u32,
    surface_sunken: u32,
    border_strong: u32,
}

// tokens.css:52-55 (`:root`).
const LIGHT: Palette = Palette {
    fg: 0x1a1a1a,
    fg_muted: 0x5c5c5c,
    surface_sunken: 0xebebeb,
    border_strong: 0xd1d1d1,
};

// tokens.css:90-95 (`:root[data-theme='dark']`).
const DARK: Palette = Palette {
    fg: 0xf0f0f0,
    fg_muted: 0xa8a8a8,
    surface_sunken: 0x171717,
    border_strong: 0x454545,
};

// tokens.css:6 `--font-ui` and :8 `--font-mono`. The first CSS families
// (Segoe UI Variable Text, Cascadia Code) are not on every Windows 10 install;
// these are their CSS fallbacks that always are.
const UI_FONT: &str = "Segoe UI";
const MONO_FONT: &str = "Consolas";

// document.css:192, :195, :198 — h1 1.5em, h2 1.25em, h3 1.0625em.
const HEADING_SCALE: [f32; 3] = [1.5, 1.25, 1.0625];

/// Selection fill: the accent at the alpha WebView2 uses for `::selection`
/// (no CSS rule overrides it).
const SELECTION_ALPHA: f32 = 0.3;

impl EditorStyle {
    /// The main window's document view.
    pub fn document(dark: bool, accent: Hsla) -> Self {
        let palette = if dark { &DARK } else { &LIGHT };
        Self {
            font_family: UI_FONT.into(),
            mono_family: MONO_FONT.into(),
            // document.css:168 `font-size: var(--text-body)`; tokens.css:13 16px.
            font_size: px(16.),
            // document.css:169 `line-height: 1.65`.
            line_height: 1.65,
            text: rgb(palette.fg).into(),
            muted: rgb(palette.fg_muted).into(),
            accent,
            selection: accent.opacity(SELECTION_ALPHA),
            search_match: accent.opacity(0.18),
            search_current: accent.opacity(0.42),
            // document.css:267 `background: var(--surface-sunken)`.
            code_background: rgb(palette.surface_sunken).into(),
            // document.css:261 `border-left: 3px solid var(--border-strong)`.
            quote_bar: rgb(palette.border_strong).into(),
            heading_scale: HEADING_SCALE,
            text_opacity: 1.0,
            // legacy.css:1095 `padding: 32px clamp(20px, 5vw, 56px) 56px`, at its
            // widest; the app may narrow the sides for small windows.
            padding: Edges {
                top: px(32.),
                right: px(56.),
                bottom: px(56.),
                left: px(56.),
            },
            source: false,
        }
    }

    /// The overlay's document view. The overlay draws over other apps on its
    /// own translucent dark background, so it uses the dark palette.
    pub fn overlay(font_size: Pixels, text_opacity: f32, accent: Hsla) -> Self {
        Self {
            font_size,
            // overlay/styles.css:551 `line-height: 1.55`.
            line_height: 1.55,
            // overlay/styles.css:544 `opacity: var(--overlay-text-opacity, 1)`.
            text_opacity: text_opacity.clamp(0.0, 1.0),
            // overlay/styles.css:549 `padding: var(--space-6) var(--space-5) var(--space-6)`;
            // tokens.css:24-25 space-5 20px, space-6 24px.
            padding: Edges {
                top: px(24.),
                right: px(20.),
                bottom: px(24.),
                left: px(20.),
            },
            ..Self::document(true, accent)
        }
    }

    /// Line height in pixels for a given font size.
    pub fn line_height_for(&self, font_size: Pixels) -> Pixels {
        font_size * self.line_height
    }
}
