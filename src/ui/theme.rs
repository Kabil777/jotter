//! Resolved UI color palette from `config.toml` preset + `[ui.colors]` overrides.

use ratatui::style::Color;

use crate::config::{UiColors, UiThemePreset};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiTheme {
    pub accent: Color,
    pub border: Color,
    pub border_active: Color,
    pub border_visual: Color,
    pub code: Color,
    pub markdown: Color,
    pub raw: Color,
    pub output: Color,
    pub stderr: Color,
    pub error: Color,
    pub warn: Color,
    pub muted: Color,
    pub status_bg: Option<Color>,
    pub status_fg: Option<Color>,
    pub badge_fg: Color,
    pub mark: Color,
    pub panel_bg: Option<Color>,
    pub panel_sel: Option<Color>,
    pub mode_view: Color,
    pub mode_insert: Color,
    pub mode_visual: Color,
    pub mode_replace: Color,
    pub mode_normal: Color,
    pub mode_pending: Color,
    pub kernel_idle: Color,
    pub kernel_busy: Color,
    pub kernel_none: Color,
}

impl UiTheme {
    pub fn from_preset(preset: UiThemePreset) -> Self {
        match preset {
            UiThemePreset::Auto => Self {
                accent: Color::Cyan,
                border: Color::DarkGray,
                border_active: Color::Cyan,
                border_visual: Color::Blue,
                code: Color::Cyan,
                markdown: Color::Magenta,
                raw: Color::Yellow,
                output: Color::White,
                stderr: Color::Red,
                error: Color::Red,
                warn: Color::Rgb(0x9e, 0xad, 0xbc),
                muted: Color::DarkGray,
                status_bg: None,
                status_fg: None,
                badge_fg: Color::Black,
                mark: Color::Yellow,
                panel_bg: None,
                panel_sel: None,
                mode_view: Color::Cyan,
                mode_insert: Color::Green,
                mode_visual: Color::Magenta,
                mode_replace: Color::Red,
                mode_normal: Color::Yellow,
                mode_pending: Color::Yellow,
                kernel_idle: Color::Green,
                kernel_busy: Color::Yellow,
                kernel_none: Color::DarkGray,
            },
            UiThemePreset::CatppuccinMocha => Self {
                accent: Color::Rgb(0x89, 0xb4, 0xfa),        // Blue
                border: Color::Rgb(0x45, 0x47, 0x5a),        // Surface1
                border_active: Color::Rgb(0x89, 0xb4, 0xfa), // Blue
                border_visual: Color::Rgb(0xb4, 0xbe, 0xfe), // Lavender
                code: Color::Rgb(0x89, 0xb4, 0xfa),          // Blue
                markdown: Color::Rgb(0xcb, 0xa6, 0xf7),      // Mauve
                raw: Color::Rgb(0xf9, 0xe2, 0xaf),           // Yellow
                output: Color::Rgb(0xcd, 0xd6, 0xf4),        // Text (white)
                stderr: Color::Rgb(0xfa, 0xb3, 0x87),        // Peach
                error: Color::Rgb(0xf3, 0x8b, 0xa8),         // Red
                warn: Color::Rgb(0xa6, 0xad, 0xc8),          // Subtext0
                muted: Color::Rgb(0x6c, 0x70, 0x86),         // Overlay0
                status_bg: Some(Color::Rgb(0x18, 0x18, 0x25)),
                status_fg: Some(Color::Rgb(0xcd, 0xd6, 0xf4)),
                badge_fg: Color::Rgb(0x11, 0x11, 0x1b),
                mark: Color::Rgb(0xf9, 0xe2, 0xaf),
                panel_bg: Some(Color::Rgb(0x1e, 0x1e, 0x2e)),
                panel_sel: Some(Color::Rgb(0x31, 0x32, 0x44)),
                mode_view: Color::Rgb(0x89, 0xb4, 0xfa),
                mode_insert: Color::Rgb(0xa6, 0xe3, 0xa1),
                mode_visual: Color::Rgb(0xcb, 0xa6, 0xf7),
                mode_replace: Color::Rgb(0xf3, 0x8b, 0xa8),
                mode_normal: Color::Rgb(0xf9, 0xe2, 0xaf),
                mode_pending: Color::Rgb(0xfa, 0xb3, 0x87),
                kernel_idle: Color::Rgb(0xa6, 0xe3, 0xa1),
                kernel_busy: Color::Rgb(0xf9, 0xe2, 0xaf),
                kernel_none: Color::Rgb(0x6c, 0x70, 0x86),
            },
            UiThemePreset::TokyoNight => Self {
                accent: Color::Rgb(0x7a, 0xa2, 0xf7),
                border: Color::Rgb(0x3b, 0x42, 0x61),
                border_active: Color::Rgb(0x7a, 0xa2, 0xf7),
                border_visual: Color::Rgb(0xbb, 0x9a, 0xf7),
                code: Color::Rgb(0x7d, 0xcf, 0xff),
                markdown: Color::Rgb(0xbb, 0x9a, 0xf7),
                raw: Color::Rgb(0xe0, 0xaf, 0x68),
                output: Color::Rgb(0xc0, 0xca, 0xf5),
                stderr: Color::Rgb(0xff, 0x9e, 0x64),
                error: Color::Rgb(0xf7, 0x76, 0x8e),
                warn: Color::Rgb(0x9a, 0xa5, 0xce),
                muted: Color::Rgb(0x56, 0x5f, 0x89),
                status_bg: Some(Color::Rgb(0x16, 0x16, 0x1e)),
                status_fg: Some(Color::Rgb(0xc0, 0xca, 0xf5)),
                badge_fg: Color::Rgb(0x15, 0x16, 0x1e),
                mark: Color::Rgb(0xe0, 0xaf, 0x68),
                panel_bg: Some(Color::Rgb(0x1a, 0x1b, 0x26)),
                panel_sel: Some(Color::Rgb(0x28, 0x34, 0x57)),
                mode_view: Color::Rgb(0x7a, 0xa2, 0xf7),
                mode_insert: Color::Rgb(0x9e, 0xce, 0x6a),
                mode_visual: Color::Rgb(0xbb, 0x9a, 0xf7),
                mode_replace: Color::Rgb(0xf7, 0x76, 0x8e),
                mode_normal: Color::Rgb(0xe0, 0xaf, 0x68),
                mode_pending: Color::Rgb(0xff, 0x9e, 0x64),
                kernel_idle: Color::Rgb(0x9e, 0xce, 0x6a),
                kernel_busy: Color::Rgb(0xe0, 0xaf, 0x68),
                kernel_none: Color::Rgb(0x56, 0x5f, 0x89),
            },
            UiThemePreset::GruvboxDark => Self {
                accent: Color::Rgb(0x83, 0xa5, 0x98),
                border: Color::Rgb(0x50, 0x49, 0x45),
                border_active: Color::Rgb(0x83, 0xa5, 0x98),
                border_visual: Color::Rgb(0xfe, 0x80, 0x19),
                code: Color::Rgb(0x83, 0xa5, 0x98),
                markdown: Color::Rgb(0x8e, 0xc0, 0x7c),
                raw: Color::Rgb(0xfa, 0xbd, 0x2f),
                output: Color::Rgb(0xeb, 0xdb, 0xb2),
                stderr: Color::Rgb(0xfe, 0x80, 0x19),
                error: Color::Rgb(0xfb, 0x49, 0x34),
                warn: Color::Rgb(0x9e, 0xad, 0xbc),
                muted: Color::Rgb(0x92, 0x83, 0x74),
                status_bg: Some(Color::Rgb(0x32, 0x30, 0x2f)),
                status_fg: Some(Color::Rgb(0xeb, 0xdb, 0xb2)),
                badge_fg: Color::Rgb(0x28, 0x28, 0x28),
                mark: Color::Rgb(0xfa, 0xbd, 0x2f),
                panel_bg: Some(Color::Rgb(0x28, 0x28, 0x28)),
                panel_sel: Some(Color::Rgb(0x3c, 0x38, 0x36)),
                mode_view: Color::Rgb(0x83, 0xa5, 0x98),
                mode_insert: Color::Rgb(0xb8, 0xbb, 0x26),
                mode_visual: Color::Rgb(0xfe, 0x80, 0x19),
                mode_replace: Color::Rgb(0xfb, 0x49, 0x34),
                mode_normal: Color::Rgb(0xfa, 0xbd, 0x2f),
                mode_pending: Color::Rgb(0xfe, 0x80, 0x19),
                kernel_idle: Color::Rgb(0xb8, 0xbb, 0x26),
                kernel_busy: Color::Rgb(0xfa, 0xbd, 0x2f),
                kernel_none: Color::Rgb(0x92, 0x83, 0x74),
            },
            UiThemePreset::Nord => Self {
                accent: Color::Rgb(0x88, 0xc0, 0xd0),
                border: Color::Rgb(0x4c, 0x56, 0x6a),
                border_active: Color::Rgb(0x88, 0xc0, 0xd0),
                border_visual: Color::Rgb(0x81, 0xa1, 0xc1),
                code: Color::Rgb(0x88, 0xc0, 0xd0),
                markdown: Color::Rgb(0xb4, 0x8e, 0xad),
                raw: Color::Rgb(0xeb, 0xcb, 0x8b),
                output: Color::Rgb(0xec, 0xef, 0xf4),
                stderr: Color::Rgb(0xd0, 0x87, 0x70),
                error: Color::Rgb(0xbf, 0x61, 0x6a),
                warn: Color::Rgb(0xb8, 0xc2, 0xd1),
                muted: Color::Rgb(0x61, 0x6e, 0x88),
                status_bg: Some(Color::Rgb(0x2e, 0x34, 0x40)),
                status_fg: Some(Color::Rgb(0xec, 0xef, 0xf4)),
                badge_fg: Color::Rgb(0x2e, 0x34, 0x40),
                mark: Color::Rgb(0xeb, 0xcb, 0x8b),
                panel_bg: Some(Color::Rgb(0x3b, 0x42, 0x52)),
                panel_sel: Some(Color::Rgb(0x43, 0x4c, 0x5e)),
                mode_view: Color::Rgb(0x88, 0xc0, 0xd0),
                mode_insert: Color::Rgb(0xa3, 0xbe, 0x8c),
                mode_visual: Color::Rgb(0xb4, 0x8e, 0xad),
                mode_replace: Color::Rgb(0xbf, 0x61, 0x6a),
                mode_normal: Color::Rgb(0xeb, 0xcb, 0x8b),
                mode_pending: Color::Rgb(0xd0, 0x87, 0x70),
                kernel_idle: Color::Rgb(0xa3, 0xbe, 0x8c),
                kernel_busy: Color::Rgb(0xeb, 0xcb, 0x8b),
                kernel_none: Color::Rgb(0x61, 0x6e, 0x88),
            },
            UiThemePreset::MinimalDark => Self {
                accent: Color::White,
                border: Color::Rgb(0x44, 0x44, 0x44),
                border_active: Color::White,
                border_visual: Color::Rgb(0x99, 0x99, 0x99),
                code: Color::White,
                markdown: Color::Gray,
                raw: Color::Gray,
                output: Color::White,
                stderr: Color::LightRed,
                error: Color::Red,
                warn: Color::Rgb(0x9e, 0xad, 0xbc),
                muted: Color::DarkGray,
                status_bg: None,
                status_fg: None,
                badge_fg: Color::Black,
                mark: Color::White,
                panel_bg: Some(Color::Rgb(0x1c, 0x1c, 0x1c)),
                panel_sel: Some(Color::Rgb(0x30, 0x30, 0x30)),
                mode_view: Color::White,
                mode_insert: Color::Green,
                mode_visual: Color::Gray,
                mode_replace: Color::Red,
                mode_normal: Color::Gray,
                mode_pending: Color::Gray,
                kernel_idle: Color::Green,
                kernel_busy: Color::Yellow,
                kernel_none: Color::DarkGray,
            },
            UiThemePreset::MinimalLight => Self {
                accent: Color::Black,
                border: Color::Rgb(0xb0, 0xb0, 0xb0),
                border_active: Color::Black,
                border_visual: Color::DarkGray,
                code: Color::Black,
                markdown: Color::DarkGray,
                raw: Color::DarkGray,
                output: Color::Black,
                stderr: Color::Red,
                error: Color::Red,
                warn: Color::Rgb(0x5c, 0x67, 0x73),
                muted: Color::Gray,
                status_bg: None,
                status_fg: None,
                badge_fg: Color::White,
                mark: Color::Black,
                panel_bg: Some(Color::Rgb(0xee, 0xee, 0xee)),
                panel_sel: Some(Color::Rgb(0xd8, 0xd8, 0xd8)),
                mode_view: Color::Black,
                mode_insert: Color::Green,
                mode_visual: Color::DarkGray,
                mode_replace: Color::Red,
                mode_normal: Color::DarkGray,
                mode_pending: Color::DarkGray,
                kernel_idle: Color::Green,
                kernel_busy: Color::Yellow,
                kernel_none: Color::Gray,
            },
        }
    }

    #[cfg(test)]
    pub fn resolve(preset: UiThemePreset, colors: &UiColors) -> Self {
        Self::apply_overrides(Self::from_preset(preset), colors)
    }

    pub fn resolve_with_syntax(
        preset: UiThemePreset,
        syntax: &syntect::highlighting::Theme,
        colors: &UiColors,
    ) -> Self {
        let mut t = Self::from_preset(preset);
        if preset == UiThemePreset::Auto
            && let (Some(bg), Some(fg)) = (syntax.settings.background, syntax.settings.foreground)
        {
            let light = (bg.r as u32 * 299 + bg.g as u32 * 587 + bg.b as u32 * 114) / 1000 > 128;
            let mix = |to: (u8, u8, u8), factor: f32| -> Color {
                let ch = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * factor) as u8;
                Color::Rgb(ch(bg.r, to.0), ch(bg.g, to.1), ch(bg.b, to.2))
            };
            let target = if light { (0, 0, 0) } else { (255, 255, 255) };
            let fg_col = Color::Rgb(fg.r, fg.g, fg.b);
            let accent = syntax
                .settings
                .caret
                .or(syntax.settings.accent)
                .map_or(t.accent, |c| Color::Rgb(c.r, c.g, c.b));
            t.accent = accent;
            t.border_active = accent;
            t.mode_view = accent;
            t.border = mix((fg.r, fg.g, fg.b), 0.25);
            t.muted = mix((fg.r, fg.g, fg.b), 0.45);
            t.status_bg = Some(mix(target, 0.06));
            t.status_fg = Some(fg_col);
            t.badge_fg = Color::Rgb(bg.r, bg.g, bg.b);
            t.panel_bg = Some(mix(target, 0.08));
            t.panel_sel = Some(mix(target, 0.18));
        }
        Self::apply_overrides(t, colors)
    }

    fn apply_overrides(mut t: Self, colors: &UiColors) -> Self {
        let apply = |slot: &mut Color, val: &Option<String>| {
            if let Some(c) = val.as_deref().and_then(parse_color) {
                *slot = c;
            }
        };
        let apply_opt = |slot: &mut Option<Color>, val: &Option<String>| {
            if let Some(c) = val.as_deref().and_then(parse_color) {
                *slot = Some(c);
            }
        };
        apply(&mut t.accent, &colors.accent);
        apply(&mut t.border, &colors.border);
        apply(&mut t.border_active, &colors.border_active);
        apply(&mut t.border_visual, &colors.border_visual);
        apply(&mut t.code, &colors.code);
        apply(&mut t.markdown, &colors.markdown);
        apply(&mut t.raw, &colors.raw);
        apply(&mut t.output, &colors.output);
        apply(&mut t.stderr, &colors.stderr);
        apply(&mut t.error, &colors.error);
        apply(&mut t.muted, &colors.muted);
        apply_opt(&mut t.status_bg, &colors.status_bg);
        apply_opt(&mut t.status_fg, &colors.status_fg);
        apply(&mut t.badge_fg, &colors.badge_fg);
        apply(&mut t.mark, &colors.mark);
        apply_opt(&mut t.panel_bg, &colors.panel_bg);
        apply_opt(&mut t.panel_sel, &colors.panel_sel);
        t
    }
}

/// Parse `#rrggbb` hex or named terminal colors.
pub fn parse_color(s: &str) -> Option<Color> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix('#')
        && hex.len() == 6
    {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        return Some(Color::Rgb(r, g, b));
    }
    match s.to_ascii_lowercase().as_str() {
        "black" => Some(Color::Black),
        "red" => Some(Color::Red),
        "green" => Some(Color::Green),
        "yellow" => Some(Color::Yellow),
        "blue" => Some(Color::Blue),
        "magenta" => Some(Color::Magenta),
        "cyan" => Some(Color::Cyan),
        "gray" | "grey" => Some(Color::Gray),
        "dark_gray" | "dark_grey" | "darkgray" | "darkgrey" => Some(Color::DarkGray),
        "light_red" | "lightred" => Some(Color::LightRed),
        "light_green" | "lightgreen" => Some(Color::LightGreen),
        "light_yellow" | "lightyellow" => Some(Color::LightYellow),
        "light_blue" | "lightblue" => Some(Color::LightBlue),
        "light_magenta" | "lightmagenta" => Some(Color::LightMagenta),
        "light_cyan" | "lightcyan" => Some(Color::LightCyan),
        "white" => Some(Color::White),
        "reset" => Some(Color::Reset),
        _ => None,
    }
}
