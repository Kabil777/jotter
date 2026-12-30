//! NvDash-style startup pane shown when launching jOtter without a file (or via `:dash`).

use std::path::PathBuf;

use ratatui::{
    Frame,
    layout::{Alignment, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use super::{overlays::centered, theme::UiTheme};

const BANNER: &[&str] = &[
    "⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⣀⣀⣤⠤⡖⢲⢒⡒⣞⠫⠝⢫⢛⡗⡶⠲⠤⢤⣀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⠀⠀⠀⠀⣀⡤⠖⢫⠑⡌⠆⠓⣘⣃⡊⡱⢈⡱⢊⠥⡒⢬⡐⢾⡟⠓⠾⡳⠖⠲⣆⠀⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⠀⢀⡴⠚⠁⡄⡉⢄⠒⣠⡾⠛⠉⢛⠻⡁⠧⢘⣥⡲⠕⠒⠚⠂⠧⣤⣠⢷⣳⣤⣸⡀⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⢀⡴⠚⠙⠒⠲⢁⠒⣈⠐⣈⡥⠶⣿⢤⡤⢀⡰⢲⣟⣧⣄⣀⣀⣀⣀⣴⣿⣿⣶⣎⣿⣿⣷⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠸⡄⠀⠀⠀⣀⢃⣸⣴⣿⣿⣿⣿⣿⣿⣤⣯⣷⣿⣿⣿⣿⠿⣛⣭⣬⣭⣽⣯⣥⣿⣿⣿⣿⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠉⢳⠀⠀⠁⠰⣿⣻⣿⣿⣿⣿⣿⣿⣿⣿⣤⣭⣽⣶⣶⣿⣿⣿⣿⣿⣿⣿⣿⣿⡿⡿⠃⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⢸⠀⠀⠀⠘⡿⣿⣿⣫⣿⢿⣿⣟⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⢛⣭⣿⣿⣿⣯⠀⣇⠀⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⢸⡃⠀⢀⠂⠐⠉⠟⣿⣳⣟⣯⣟⣯⢿⡽⣾⣽⣻⠞⣳⣭⣶⣿⣿⣿⣿⣿⣿⡀⠸⡄⠀⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⠀⣸⠁⠀⠤⡈⢄⡃⢘⡿⣽⡇⠉⠉⢚⠿⡽⣓⣫⣶⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⡧⠀⠙⢦⠀⠀⠀⠀⠀⠀⠀",
    "⠀⠀⠀⣠⠗⠀⠐⠢⠙⠦⠐⡾⣻⢶⣯⣶⣄⠀⠀⠙⢿⣿⣿⣿⣿⣿⣿⣿⣿⠟⠛⠿⠛⠠⠶⠢⠈⢳⣀⠀⠀⠀⠀⠀",
    "⠀⠀⢠⠇⠀⠠⢆⠱⣊⠒⡤⢀⡉⠻⢾⠝⠋⠉⠀⠀⠀⠀⠉⠙⢿⡿⠋⣩⡏⣙⣁⣐⣀⠒⠀⠀⠆⠠⠈⠭⢙⣦⠀⠀",
    "⠀⢠⠏⠀⠀⣁⠎⠴⡠⢃⡔⡡⠒⠐⠀⠀⠀⠀⡀⠀⠀⠀⠀⠀⠘⢁⡼⢋⡼⡳⢎⡳⢮⣝⣫⠽⣍⣗⡲⠆⣠⠞⠀⠀",
    "⠀⡞⠀⠀⡐⠢⠊⠁⠄⠠⠀⢀⠀⠀⠀⠀⠀⠀⠀⠀⠈⣀⣀⠀⣠⠟⡰⢏⡵⢫⡝⣱⢋⡶⣩⢞⡱⢎⡕⠁⠘⣆⠀⠀",
    "⢸⠁⠀⡀⠄⠀⠄⠐⠀⠠⠐⠀⠀⠠⠐⠀⠈⠀⣀⠠⢴⠛⢁⡼⢃⡚⡝⠼⣘⠧⠎⠁⠉⠀⠀⠈⠉⠁⠀⠀⢂⠈⢧⠀",
    "⡞⠀⠀⡀⠠⠈⠀⠠⠐⠀⠀⡀⠂⠀⠀⠀⠀⢠⢃⠎⠃⣰⠋⡰⢡⡓⠼⡡⢃⠀⠀⠀⠀⠀⠀⠀⠠⢀⠈⠐⠠⠐⠈⢧",
    "⢳⠀⠀⠀⢀⠀⠐⠀⠀⡀⠁⠀⠀⠀⠀⠀⡀⠌⠊⠁⠘⠡⠎⠕⢣⠜⣡⢃⢇⠢⢄⡀⠀⠀⠀⠀⠀⠀⠀⠈⠀⠂⠀⣸",
    "⠈⠧⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠤⠦⠴⠬⠤⠧⠴⠤⠬⠴⠤⠦⠤⠤⠦⠬⠤⠤⠥⠤⠤⠤⠤⠤⠤⠤⠤⠤⠴⠃",
];

pub const DASH_ACTIONS: &[(&str, &str)] = &[
    ("n", "New scratchpad notebook"),
    ("e", "Browse project tree (<leader>e / Ctrl+n)"),
    ("?", "Keybindings & help"),
    ("q", "Quit"),
];

#[derive(Default)]
pub struct DashboardState {
    pub active: bool,
    pub selected: usize,
    pub recent: Vec<PathBuf>,
}

impl DashboardState {
    pub fn total_items(&self) -> usize {
        DASH_ACTIONS.len() + self.recent.len()
    }
}

pub(super) fn draw_dashboard(
    frame: &mut Frame,
    area: Rect,
    dash: &mut DashboardState,
    kernel_name: &str,
    theme: &UiTheme,
) {
    if area.width < 20 || area.height < 10 {
        return;
    }
    let total = dash.total_items();
    if total > 0 {
        dash.selected = dash.selected.min(total - 1);
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    let accent = Style::new().fg(theme.accent).add_modifier(Modifier::BOLD);
    let muted = Style::new().fg(theme.muted);
    let key_st = Style::new().fg(theme.mark).add_modifier(Modifier::BOLD);
    let sel_st = theme.panel_sel.map_or_else(
        || Style::new().add_modifier(Modifier::REVERSED),
        |bg| Style::new().bg(bg).add_modifier(Modifier::BOLD),
    );

    for row in BANNER {
        lines.push(Line::styled((*row).to_string(), accent).alignment(Alignment::Center));
    }
    lines.push(
        Line::from(vec![
            Span::styled("jOtter", accent),
            Span::styled(
                format!("  v{} · kernel: {kernel_name}", env!("CARGO_PKG_VERSION")),
                muted,
            ),
        ])
        .alignment(Alignment::Center),
    );
    lines.push(Line::raw(""));

    let box_w = 52usize.min(area.width.saturating_sub(4) as usize);
    let push_row = |lines: &mut Vec<Line<'static>>, idx: usize, key: &str, label: &str| {
        let content = format!("  {key:<4}  {label}");
        let pad = box_w.saturating_sub(content.chars().count());
        let mut line = Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("{key:<4}"), key_st),
            Span::raw(format!("  {label}{}", " ".repeat(pad))),
        ]);
        if idx == dash.selected {
            line = line.style(sel_st);
        }
        lines.push(line.alignment(Alignment::Center));
    };

    for (i, (k, label)) in DASH_ACTIONS.iter().enumerate() {
        push_row(&mut lines, i, k, label);
    }

    if !dash.recent.is_empty() {
        lines.push(Line::raw(""));
        lines.push(
            Line::styled(
                format!("── Recent Notebooks {}", "─".repeat(box_w.saturating_sub(20))),
                Style::new().fg(theme.border),
            )
            .alignment(Alignment::Center),
        );
        for (ri, path) in dash.recent.iter().enumerate() {
            let idx = DASH_ACTIONS.len() + ri;
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let dir = path
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let short = if dir.is_empty() {
                name
            } else {
                let max_dir = box_w.saturating_sub(name.chars().count() + 12);
                let dir_tail = if dir.chars().count() > max_dir && max_dir > 3 {
                    let skip = dir.chars().count() - (max_dir - 1);
                    format!("…{}", dir.chars().skip(skip).collect::<String>())
                } else {
                    dir
                };
                format!("{name}  {dir_tail}")
            };
            push_row(&mut lines, idx, &format!("{}", ri + 1), &short);
        }
    }

    lines.push(Line::raw(""));
    lines.push(
        Line::styled("j/k move · Enter select · 1-9 recent · Esc scratchpad", muted)
            .alignment(Alignment::Center),
    );

    let h = (lines.len() as u16).min(area.height);
    let rect = centered(area, area.width, h);
    frame.render_widget(Paragraph::new(lines), rect);
}
