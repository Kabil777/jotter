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
    pub canvas_bg: Option<Color>,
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
                accent: Color::Rgb(0x7c, 0xa8, 0xb8),
                border: Color::Rgb(0x43, 0x4c, 0x5e),
                border_active: Color::Rgb(0x7c, 0xa8, 0xb8),
                border_visual: Color::Rgb(0x9b, 0x8d, 0xba),
                code: Color::Rgb(0x7c, 0xa8, 0xb8),
                markdown: Color::Rgb(0x8f, 0xbe, 0x8c),
                raw: Color::Rgb(0xd9, 0xb2, 0x6f),
                output: Color::Rgb(0xd8, 0xde, 0xe9),
                stderr: Color::Rgb(0xd9, 0x8c, 0x6c),
                error: Color::Rgb(0xcf, 0x6a, 0x6a),
                warn: Color::Rgb(0x9e, 0xad, 0xbc),
                muted: Color::Rgb(0x78, 0x82, 0x94),
                status_bg: Some(Color::Rgb(0x28, 0x2d, 0x38)),
                status_fg: Some(Color::Rgb(0xd8, 0xde, 0xe9)),
                badge_fg: Color::Rgb(0x1c, 0x20, 0x28),
                mark: Color::Rgb(0xd9, 0xb2, 0x6f),
                canvas_bg: None,
                panel_bg: Some(Color::Rgb(0x22, 0x26, 0x2f)),
                panel_sel: Some(Color::Rgb(0x36, 0x3d, 0x4d)),
                mode_view: Color::Rgb(0x7c, 0xa8, 0xb8),
                mode_insert: Color::Rgb(0x8f, 0xbe, 0x8c),
                mode_visual: Color::Rgb(0x9b, 0x8d, 0xba),
                mode_replace: Color::Rgb(0xcf, 0x6a, 0x6a),
                mode_normal: Color::Rgb(0xd9, 0xb2, 0x6f),
                mode_pending: Color::Rgb(0xd9, 0x8c, 0x6c),
                kernel_idle: Color::Rgb(0x8f, 0xbe, 0x8c),
                kernel_busy: Color::Rgb(0xd9, 0xb2, 0x6f),
                kernel_none: Color::Rgb(0x78, 0x82, 0x94),
            },
            UiThemePreset::CatppuccinMocha => Self {
                accent: Color::Rgb(0x89, 0xb4, 0xfa),        // Blue
                border: Color::Rgb(0x45, 0x47, 0x5a),        // Surface1
                border_active: Color::Rgb(0x89, 0xb4, 0xfa), // Blue
                border_visual: Color::Rgb(0xb4, 0xbe, 0xfe), // Lavender
                code: Color::Rgb(0x89, 0xb4, 0xfa),          // Blue
                markdown: Color::Rgb(0xa6, 0xe3, 0xa1),      // Green
                raw: Color::Rgb(0xf9, 0xe2, 0xaf),           // Yellow
                output: Color::Rgb(0xcd, 0xd6, 0xf4),        // Text
                stderr: Color::Rgb(0xfa, 0xb3, 0x87),        // Peach
                error: Color::Rgb(0xf3, 0x8b, 0xa8),         // Red
                warn: Color::Rgb(0xa6, 0xad, 0xc8),          // Subtext0
                muted: Color::Rgb(0x7f, 0x84, 0x9c),         // Overlay1
                status_bg: Some(Color::Rgb(0x29, 0x2a, 0x3c)),
                status_fg: Some(Color::Rgb(0xcd, 0xd6, 0xf4)),
                badge_fg: Color::Rgb(0x11, 0x11, 0x1b),
                mark: Color::Rgb(0xf9, 0xe2, 0xaf),
                canvas_bg: Some(Color::Rgb(0x1e, 0x1e, 0x2e)),
                panel_bg: Some(Color::Rgb(0x1e, 0x1e, 0x2e)),
                panel_sel: Some(Color::Rgb(0x3b, 0x3d, 0x52)),
                mode_view: Color::Rgb(0x89, 0xb4, 0xfa),
                mode_insert: Color::Rgb(0xa6, 0xe3, 0xa1),
                mode_visual: Color::Rgb(0xcb, 0xa6, 0xf7),
                mode_replace: Color::Rgb(0xf3, 0x8b, 0xa8),
                mode_normal: Color::Rgb(0xf9, 0xe2, 0xaf),
                mode_pending: Color::Rgb(0xfa, 0xb3, 0x87),
                kernel_idle: Color::Rgb(0xa6, 0xe3, 0xa1),
                kernel_busy: Color::Rgb(0xf9, 0xe2, 0xaf),
                kernel_none: Color::Rgb(0x7f, 0x84, 0x9c),
            },
            UiThemePreset::TokyoNight => Self {
                accent: Color::Rgb(0x7a, 0xa2, 0xf7),
                border: Color::Rgb(0x3b, 0x42, 0x61),
                border_active: Color::Rgb(0x7a, 0xa2, 0xf7),
                border_visual: Color::Rgb(0xbb, 0x9a, 0xf7),
                code: Color::Rgb(0x7a, 0xa2, 0xf7),
                markdown: Color::Rgb(0x73, 0xda, 0xca),
                raw: Color::Rgb(0xe0, 0xaf, 0x68),
                output: Color::Rgb(0xc0, 0xca, 0xf5),
                stderr: Color::Rgb(0xff, 0x9e, 0x64),
                error: Color::Rgb(0xf7, 0x76, 0x8e),
                warn: Color::Rgb(0x9a, 0xa5, 0xce),
                muted: Color::Rgb(0x73, 0x7a, 0xa2),
                status_bg: Some(Color::Rgb(0x24, 0x28, 0x3b)),
                status_fg: Some(Color::Rgb(0xc0, 0xca, 0xf5)),
                badge_fg: Color::Rgb(0x15, 0x16, 0x1e),
                mark: Color::Rgb(0xe0, 0xaf, 0x68),
                canvas_bg: Some(Color::Rgb(0x1a, 0x1b, 0x26)),
                panel_bg: Some(Color::Rgb(0x1a, 0x1b, 0x26)),
                panel_sel: Some(Color::Rgb(0x33, 0x39, 0x52)),
                mode_view: Color::Rgb(0x7a, 0xa2, 0xf7),
                mode_insert: Color::Rgb(0x9e, 0xce, 0x6a),
                mode_visual: Color::Rgb(0xbb, 0x9a, 0xf7),
                mode_replace: Color::Rgb(0xf7, 0x76, 0x8e),
                mode_normal: Color::Rgb(0xe0, 0xaf, 0x68),
                mode_pending: Color::Rgb(0xff, 0x9e, 0x64),
                kernel_idle: Color::Rgb(0x9e, 0xce, 0x6a),
                kernel_busy: Color::Rgb(0xe0, 0xaf, 0x68),
                kernel_none: Color::Rgb(0x73, 0x7a, 0xa2),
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
                status_bg: Some(Color::Rgb(0x3c, 0x38, 0x36)),
                status_fg: Some(Color::Rgb(0xeb, 0xdb, 0xb2)),
                badge_fg: Color::Rgb(0x28, 0x28, 0x28),
                mark: Color::Rgb(0xfa, 0xbd, 0x2f),
                canvas_bg: Some(Color::Rgb(0x28, 0x28, 0x28)),
                panel_bg: Some(Color::Rgb(0x28, 0x28, 0x28)),
                panel_sel: Some(Color::Rgb(0x50, 0x49, 0x45)),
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
                markdown: Color::Rgb(0xa3, 0xbe, 0x8c),
                raw: Color::Rgb(0xeb, 0xcb, 0x8b),
                output: Color::Rgb(0xec, 0xef, 0xf4),
                stderr: Color::Rgb(0xd0, 0x87, 0x70),
                error: Color::Rgb(0xbf, 0x61, 0x6a),
                warn: Color::Rgb(0xb8, 0xc2, 0xd1),
                muted: Color::Rgb(0x7b, 0x88, 0xa1),
                status_bg: Some(Color::Rgb(0x3b, 0x42, 0x52)),
                status_fg: Some(Color::Rgb(0xec, 0xef, 0xf4)),
                badge_fg: Color::Rgb(0x2e, 0x34, 0x40),
                mark: Color::Rgb(0xeb, 0xcb, 0x8b),
                canvas_bg: Some(Color::Rgb(0x2e, 0x34, 0x40)),
                panel_bg: Some(Color::Rgb(0x2e, 0x34, 0x40)),
                panel_sel: Some(Color::Rgb(0x43, 0x4c, 0x5e)),
                mode_view: Color::Rgb(0x88, 0xc0, 0xd0),
                mode_insert: Color::Rgb(0xa3, 0xbe, 0x8c),
                mode_visual: Color::Rgb(0xb4, 0x8e, 0xad),
                mode_replace: Color::Rgb(0xbf, 0x61, 0x6a),
                mode_normal: Color::Rgb(0xeb, 0xcb, 0x8b),
                mode_pending: Color::Rgb(0xd0, 0x87, 0x70),
                kernel_idle: Color::Rgb(0xa3, 0xbe, 0x8c),
                kernel_busy: Color::Rgb(0xeb, 0xcb, 0x8b),
                kernel_none: Color::Rgb(0x7b, 0x88, 0xa1),
            },
            UiThemePreset::MinimalDark => Self {
                accent: Color::Rgb(0xd4, 0xd4, 0xd8),
                border: Color::Rgb(0x3f, 0x3f, 0x46),
                border_active: Color::Rgb(0xd4, 0xd4, 0xd8),
                border_visual: Color::Rgb(0xa1, 0xa1, 0xaa),
                code: Color::Rgb(0xd4, 0xd4, 0xd8),
                markdown: Color::Rgb(0xa1, 0xa1, 0xaa),
                raw: Color::Rgb(0xa1, 0xa1, 0xaa),
                output: Color::Rgb(0xe4, 0xe4, 0xe7),
                stderr: Color::Rgb(0xfb, 0x92, 0x3c),
                error: Color::Rgb(0xf8, 0x71, 0x71),
                warn: Color::Rgb(0x9c, 0xa3, 0xaf),
                muted: Color::Rgb(0x71, 0x71, 0x7a),
                status_bg: Some(Color::Rgb(0x27, 0x27, 0x2a)),
                status_fg: Some(Color::Rgb(0xe4, 0xe4, 0xe7)),
                badge_fg: Color::Rgb(0x18, 0x18, 0x1b),
                mark: Color::Rgb(0xf4, 0xf4, 0xf5),
                canvas_bg: Some(Color::Rgb(0x12, 0x12, 0x14)),
                panel_bg: Some(Color::Rgb(0x12, 0x12, 0x14)),
                panel_sel: Some(Color::Rgb(0x38, 0x38, 0x3d)),
                mode_view: Color::Rgb(0xd4, 0xd4, 0xd8),
                mode_insert: Color::Rgb(0x86, 0xef, 0xac),
                mode_visual: Color::Rgb(0xa1, 0xa1, 0xaa),
                mode_replace: Color::Rgb(0xfc, 0xa5, 0xa5),
                mode_normal: Color::Rgb(0xd4, 0xd4, 0xd8),
                mode_pending: Color::Rgb(0xa1, 0xa1, 0xaa),
                kernel_idle: Color::Rgb(0x86, 0xef, 0xac),
                kernel_busy: Color::Rgb(0xfd, 0xe0, 0x47),
                kernel_none: Color::Rgb(0x71, 0x71, 0x7a),
            },
            UiThemePreset::MinimalLight => Self {
                accent: Color::Rgb(0x27, 0x27, 0x2a),
                border: Color::Rgb(0xc4, 0xc4, 0xcc),
                border_active: Color::Rgb(0x3f, 0x3f, 0x46),
                border_visual: Color::Rgb(0x52, 0x52, 0x5b),
                code: Color::Rgb(0x27, 0x27, 0x2a),
                markdown: Color::Rgb(0x52, 0x52, 0x5b),
                raw: Color::Rgb(0x71, 0x71, 0x7a),
                output: Color::Rgb(0x18, 0x18, 0x1b),
                stderr: Color::Rgb(0xea, 0x58, 0x0c),
                error: Color::Rgb(0xdc, 0x26, 0x26),
                warn: Color::Rgb(0x64, 0x74, 0x8b),
                muted: Color::Rgb(0x71, 0x71, 0x7a),
                status_bg: Some(Color::Rgb(0xe4, 0xe4, 0xe7)),
                status_fg: Some(Color::Rgb(0x18, 0x18, 0x1b)),
                badge_fg: Color::Rgb(0xfa, 0xfa, 0xfa),
                mark: Color::Rgb(0x27, 0x27, 0x2a),
                canvas_bg: Some(Color::Rgb(0xff, 0xff, 0xff)),
                panel_bg: Some(Color::Rgb(0xff, 0xff, 0xff)),
                panel_sel: Some(Color::Rgb(0xd4, 0xd4, 0xd8)),
                mode_view: Color::Rgb(0x3f, 0x3f, 0x46),
                mode_insert: Color::Rgb(0x15, 0x80, 0x3d),
                mode_visual: Color::Rgb(0x6d, 0x28, 0xd9),
                mode_replace: Color::Rgb(0xdc, 0x26, 0x26),
                mode_normal: Color::Rgb(0x52, 0x52, 0x5b),
                mode_pending: Color::Rgb(0x71, 0x71, 0x7a),
                kernel_idle: Color::Rgb(0x15, 0x80, 0x3d),
                kernel_busy: Color::Rgb(0xb4, 0x53, 0x09),
                kernel_none: Color::Rgb(0xa1, 0xa1, 0xaa),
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
            let fg_rgb = (fg.r, fg.g, fg.b);
            let bg_rgb = (bg.r, bg.g, bg.b);
            let fg_col = Color::Rgb(fg.r, fg.g, fg.b);

            let fn_col = extract_scope_color(
                syntax,
                &[
                    "entity.name.function",
                    "support.function",
                    "entity.name.type",
                    "variable.function",
                ],
                fg_rgb,
                bg_rgb,
            )
            .or_else(|| syntax.settings.accent.map(|c| Color::Rgb(c.r, c.g, c.b)))
            .unwrap_or(if light { Color::Rgb(0x2b, 0x5b, 0x84) } else { t.accent });
            let kw_col = extract_scope_color(
                syntax,
                &["keyword.control", "keyword", "storage.type", "storage"],
                fg_rgb,
                bg_rgb,
            )
            .unwrap_or(if light {
                Color::Rgb(0x6d, 0x28, 0xd9)
            } else {
                t.border_visual
            });
            let str_col = extract_scope_color(
                syntax,
                &["string.quoted", "string", "markup.inserted"],
                fg_rgb,
                bg_rgb,
            )
            .unwrap_or(if light { Color::Rgb(0x15, 0x80, 0x3d) } else { t.markdown });
            let const_col = extract_scope_color(
                syntax,
                &["constant.numeric", "constant.language", "constant", "entity.name.class"],
                fg_rgb,
                bg_rgb,
            )
            .unwrap_or(if light { Color::Rgb(0xb4, 0x53, 0x09) } else { t.raw });
            let err_col = extract_scope_color(
                syntax,
                &["invalid.illegal", "invalid", "markup.deleted"],
                fg_rgb,
                bg_rgb,
            )
            .unwrap_or(if light {
                Color::Rgb(0xdc, 0x26, 0x26)
            } else {
                Color::Rgb(0xe0, 0x6c, 0x75)
            });

            t.accent = fn_col;
            t.border_active = fn_col;
            t.border_visual = const_col;
            t.code = fn_col;
            t.markdown = str_col;
            t.raw = const_col;
            t.output = fg_col;
            t.error = err_col;
            t.stderr = const_col;
            t.mark = const_col;
            t.border = mix(fg_rgb, 0.22);
            t.muted = mix(fg_rgb, if light { 0.48 } else { 0.50 });
            t.warn = mix(fg_rgb, if light { 0.55 } else { 0.62 });
            t.status_bg = Some(mix(target, 0.08));
            t.status_fg = Some(fg_col);
            t.badge_fg = Color::Rgb(bg.r, bg.g, bg.b);
            t.canvas_bg = Some(Color::Rgb(bg.r, bg.g, bg.b));
            t.panel_bg = Some(Color::Rgb(bg.r, bg.g, bg.b));
            t.panel_sel = Some(mix(target, if light { 0.14 } else { 0.16 }));
            t.mode_view = fn_col;
            t.mode_insert = str_col;
            t.mode_visual = kw_col;
            t.mode_replace = err_col;
            t.mode_normal = const_col;
            t.mode_pending = const_col;
            t.kernel_idle = str_col;
            t.kernel_busy = const_col;
            t.kernel_none = t.muted;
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

/// Pick the best-matching foreground color from a `.tmTheme` for any of `candidates`,
/// skipping plain base foreground/background colors so derived accents have real chroma.
fn extract_scope_color(
    syntax: &syntect::highlighting::Theme,
    candidates: &[&str],
    base_fg: (u8, u8, u8),
    base_bg: (u8, u8, u8),
) -> Option<Color> {
    use std::str::FromStr;
    use syntect::parsing::ScopeStack;

    for pat in candidates {
        let Ok(stack) = ScopeStack::from_str(pat) else { continue };
        let mut best: Option<(_, syntect::highlighting::Color)> = None;
        for item in &syntax.scopes {
            let Some(fg) = item.style.foreground else { continue };
            if (fg.r, fg.g, fg.b) == base_fg || (fg.r, fg.g, fg.b) == base_bg {
                continue;
            }
            if let Some(power) = item.scope.does_match(stack.as_slice())
                && best.is_none_or(|(b, _)| power > b)
            {
                best = Some((power, fg));
            }
        }
        if let Some((_, c)) = best {
            return Some(Color::Rgb(c.r, c.g, c.b));
        }
    }
    None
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
