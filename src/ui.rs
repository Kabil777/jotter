//! Rendering. Cell bodies (syntax-highlighted source + outputs) are cached in
//! `Rendered` and rebuilt per cell when outputs arrive; the cell being edited
//! renders live from the editor buffer. Images render as kitty/sixel graphics
//! into blank placeholder lines reserved in the text flow.

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::Paragraph,
};
use ratatui_image::sliced::{SignedPosition, SlicedImage};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{
    app::{Align, App, Overlay},
    notebook::Cell,
    nvim::ModeKind,
};

mod block;
mod cache;
mod csv;
mod dashboard;
mod markdown;
mod overlays;
#[cfg(test)]
mod tests;
mod theme;
mod tree;

pub use theme::UiTheme;

use block::{Wrapped, wrap_lines};
pub use block::{flush_kitty_deletes, flush_kitty_transmits, take_kitty_transmit, tmux_wrap};
pub(crate) use cache::find_syntax_theme;
pub use cache::{
    OutputRep, OutputRepKind, Rendered, collect_output_reps, is_latex_raw, notebook_language,
    output_image_bytes, output_image_mime,
};
pub use csv::{
    CsvDelimiter, CsvTable, SortOrder, compare_cells, compute_column_stats, matches_csv_filter,
    parse_csv, table_to_csv, table_to_markdown,
};
pub use dashboard::{DASH_ACTIONS, DashboardState};
pub use tree::{ProjectTree, TREE_W, TreeClipOp, TreeClipboard};
pub use overlays::{COMPLETION_ROWS, HELP, scroll_window};
use overlays::{
    centered, draw_completion, draw_debug, draw_help, draw_image_popup, draw_kernels, draw_logs,
    draw_notify, draw_output_menu, draw_output_view, draw_pager, draw_prefix_hint, draw_signature,
    draw_stdin,
};

const OUTPUT_STYLE: Style = Style::new();
const ERROR_STYLE: Style = Style::new().fg(Color::Red);
/// stderr: told apart from stdout, quieter than a traceback.
const STDERR_STYLE: Style = Style::new().fg(Color::Red).add_modifier(Modifier::DIM);

/// Images taller than this many rows are downscaled (config knob; 0: no cap).
fn max_image_rows() -> u16 {
    crate::config::get().max_image_rows
}

/// Output rows displayed per cell; longer outputs get a scrollable viewport.
fn max_output_rows() -> usize {
    OUTPUT_ROWS.get().unwrap_or(crate::config::get().max_output_rows)
}

thread_local! {
    /// `:rows`: stands in for the config's `max_output_rows` until quit. Per
    /// thread (the UI is one), so a test that sets it leaves the others alone.
    static OUTPUT_ROWS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// `gw`: live inline output wrap override (None = use config.ui.output_wrap).
    static OUTPUT_WRAP: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Show up to `rows` output rows per cell, or the config's with `None`;
/// returns the limit now in force.
pub fn set_max_output_rows(rows: Option<usize>) -> usize {
    OUTPUT_ROWS.set(rows);
    max_output_rows()
}

/// Whether inline cell outputs wrap at the body width.
pub fn output_wrap() -> bool {
    OUTPUT_WRAP.get().unwrap_or(crate::config::get().ui.output_wrap)
}

/// Override inline output wrapping for the current session (`None` = config default).
pub fn set_output_wrap(wrap: Option<bool>) -> bool {
    OUTPUT_WRAP.set(wrap);
    output_wrap()
}

/// Slice `line` starting at display column `skip`, keeping at most `max_w` display columns.
pub(super) fn slice_line_cols(line: Line<'static>, skip: usize, max_w: usize) -> Line<'static> {
    if skip == 0 && line.width() <= max_w {
        return line;
    }
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut col = 0usize;
    let end = skip.saturating_add(max_w);
    for sp in line.spans {
        let mut buf = String::new();
        for ch in sp.content.chars() {
            let cw = ch.width().unwrap_or(0);
            if col + cw <= skip {
                col += cw;
                continue;
            }
            if col >= end || col + cw > end {
                col = end;
                break;
            }
            buf.push(ch);
            col += cw;
        }
        if !buf.is_empty() {
            spans.push(Span::styled(buf, sp.style));
        }
        if col >= end {
            break;
        }
    }
    Line::from(spans).style(line.style)
}

/// Columns of the left gutter bar on source rows (`▌ `).
pub const GUTTER: u16 = 2;

/// Left chrome columns before cell source text (`▌ ` in gutter mode,
/// `│ ` + padding in bordered card mode).
pub fn chrome_left(style: crate::config::CellStyle, pad: u16) -> u16 {
    match style {
        crate::config::CellStyle::Gutter => GUTTER,
        crate::config::CellStyle::Bordered => 1 + pad,
    }
}

/// Width of the 1-based line-number prefix on code cells (`" 12   "`), or 0.
pub fn line_number_width(show: bool, nb: &crate::notebook::Notebook) -> u16 {
    if !show {
        return 0;
    }
    let max_lines = nb
        .cells
        .iter()
        .filter(|c| c.cell_type == "code")
        .map(|c| c.source.lines().count().max(1))
        .max()
        .unwrap_or(1);
    (max_lines.to_string().len() + 4) as u16
}

fn prepend_line_number(
    row: &mut Line<'static>,
    o: block::RowOrigin,
    ln_w: usize,
    active_line: Option<usize>,
    theme: &UiTheme,
) {
    if ln_w == 0 {
        return;
    }
    let span = if o.col == 0 {
        let style = if active_line == Some(o.line) {
            Style::new().fg(theme.accent).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(theme.muted)
        };
        Span::styled(format!("{:>w$}   ", o.line + 1, w = ln_w - 3), style)
    } else {
        Span::raw(" ".repeat(ln_w))
    };
    row.spans.insert(0, span);
}

/// Horizontal chrome columns removed from `body.width` for source lines.
pub fn source_chrome_w(style: crate::config::CellStyle, pad: u16) -> u16 {
    match style {
        crate::config::CellStyle::Gutter => GUTTER,
        crate::config::CellStyle::Bordered => 2 * (1 + pad),
    }
}

/// Horizontal chrome columns removed from `body.width` for output lines.
pub fn output_chrome_w(style: crate::config::CellStyle, pad: u16) -> u16 {
    match style {
        crate::config::CellStyle::Gutter => GUTTER,
        crate::config::CellStyle::Bordered => 2 * (1 + pad),
    }
}

fn border_chars(b: crate::config::BorderStyle) -> (char, char, char, char, char, char, char, char) {
    use crate::config::BorderStyle;
    match b {
        BorderStyle::Rounded => ('╭', '╮', '╰', '╯', '─', '│', '├', '┤'),
        BorderStyle::Plain => ('┌', '┐', '└', '┘', '─', '│', '├', '┤'),
        BorderStyle::Double => ('╔', '╗', '╚', '╝', '═', '║', '╠', '╣'),
        BorderStyle::Thick => ('┏', '┓', '┗', '┛', '━', '┃', '┣', '┫'),
    }
}

fn card_border_style(_cell: &Cell, pick: Pick, theme: &UiTheme) -> Style {
    let color = match pick {
        Pick::Visual => theme.border_visual,
        Pick::Selected => theme.border_active,
        Pick::Off => theme.border,
    };
    let s = Style::new().fg(color);
    if pick != Pick::Off { s.add_modifier(Modifier::BOLD) } else { s }
}

fn cell_label(cell: &Cell, run: Option<bool>) -> String {
    match cell.cell_type.as_str() {
        "code" => match run {
            Some(true) => "In [*]".to_string(),
            Some(false) => "In [·]".to_string(),
            None => match cell.execution_count() {
                Some(n) => format!("In [{n}]"),
                None => "In [ ]".to_string(),
            },
        },
        "raw" if is_latex_raw(cell) => "latex".to_string(),
        other => other.to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn card_top_line(
    cell: &Cell,
    pick: Pick,
    run: Option<bool>,
    run_elapsed: Option<std::time::Duration>,
    spin: &str,
    editing: bool,
    elapsed: Option<std::time::Duration>,
    marks: String,
    width: u16,
    border_type: crate::config::BorderStyle,
    theme: &UiTheme,
) -> Line<'static> {
    let (tl, tr, _, _, h, _, _, _) = border_chars(border_type);
    let bstyle = card_border_style(cell, pick, theme);
    let accent = pick.color(cell, theme);
    let label_style = bstyle;
    let label = cell_label(cell, run);
    let mut spans = vec![
        Span::styled(format!("{tl}{h} "), bstyle),
        Span::styled(format!(" {label} "), label_style),
    ];
    if let Some(m) = magic_badge(cell) {
        spans.push(Span::styled(format!("· {m}"), Style::new().fg(theme.accent)));
    }
    if editing {
        spans.push(Span::styled(" ✎", Style::new().fg(accent)));
    }
    if !marks.is_empty() {
        spans.push(Span::styled(
            format!(" {marks}"),
            Style::new().fg(theme.mark).add_modifier(Modifier::BOLD),
        ));
    }
    push_exec_time_span(&mut spans, run, run_elapsed, elapsed, theme);
    let badge = run_corner_badge(run, spin, theme);
    let badge_w = badge.as_ref().map_or(0, |(s, _)| s.width() + 1);
    let used: usize = spans.iter().map(Span::width).sum();
    let fill = (width as usize).saturating_sub(used + 2 + badge_w);
    if let Some((text, style)) = badge {
        spans.push(Span::styled(format!(" {}", h.to_string().repeat(fill)), bstyle));
        spans.push(Span::styled(text, style));
        spans.push(Span::styled(format!("{h}{tr}"), bstyle));
    } else {
        spans.push(Span::styled(format!(" {}{tr}", h.to_string().repeat(fill)), bstyle));
    }
    Line::from(spans)
}

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

fn cell_run_state(app: &App, ci: usize) -> Option<bool> {
    app.exec.running.iter().find_map(|(m, &c)| {
        if c != ci {
            return None;
        }
        let started = app.exec.started.get(m);
        let since = app.exec.queued_at.get(m).or(started)?;
        (since.elapsed() >= crate::app::RUN_VISUAL_DELAY).then(|| started.is_some())
    })
}

fn cell_run_elapsed(app: &App, ci: usize) -> Option<std::time::Duration> {
    if cell_run_state(app, ci) != Some(true) {
        return None;
    }
    app.exec
        .running
        .iter()
        .find_map(|(m, &c)| (c == ci).then(|| app.exec.started.get(m).map(|t| t.elapsed())))
        .flatten()
}

fn push_exec_time_span(
    spans: &mut Vec<Span<'static>>,
    run: Option<bool>,
    run_elapsed: Option<std::time::Duration>,
    elapsed: Option<std::time::Duration>,
    theme: &UiTheme,
) {
    if !crate::config::get().ui.show_execution_time {
        return;
    }
    if let Some(d) = run_elapsed.or(elapsed) {
        let color = if run.is_some() { theme.kernel_busy } else { theme.muted };
        spans.push(Span::styled(format!(" · {:>6}", fmt_duration(d)), Style::new().fg(color)));
    } else if run.is_some() {
        spans.push(Span::styled(" ·     --", Style::new().fg(theme.muted)));
    }
}

fn spinner_char(app: &App) -> &'static str {
    SPINNER[(app.rendered.frame as usize) % SPINNER.len()]
}

fn run_corner_badge(run: Option<bool>, spin: &str, theme: &UiTheme) -> Option<(String, Style)> {
    run.map(|started| {
        // Equal 11-column labels keep border dashes steady between queued and running.
        let label = if started { format!(" {spin} running ") } else { format!(" {spin} queued  ") };
        (label, Style::new().fg(theme.kernel_busy).add_modifier(Modifier::BOLD))
    })
}

fn waiting_line(spin: &str, theme: &UiTheme) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{spin} "), Style::new().fg(theme.kernel_busy).add_modifier(Modifier::BOLD)),
        Span::styled("waiting for output…", Style::new().fg(theme.muted)),
    ])
}

fn loading_rows_for(running: bool, collapsed: bool, v: &CellView) -> usize {
    if running && !collapsed && v.win_rows == 0 && !v.footer {
        if crate::config::get().ui.fixed_output_window { max_output_rows().max(1) } else { 1 }
    } else {
        0
    }
}

fn output_footer_slot(has_out: bool, v: &CellView) -> bool {
    v.footer || (has_out && crate::config::get().ui.fixed_output_window)
}

fn card_divider_line(
    width: u16,
    border_type: crate::config::BorderStyle,
    bstyle: Style,
    label_style: Style,
) -> Line<'static> {
    let (_, _, _, _, h, _, lj, rj) = border_chars(border_type);
    let label = " output ";
    let used = 2 + label.len() + 1;
    let fill = (width as usize).saturating_sub(used);
    Line::from(vec![
        Span::styled(format!("{lj}{h}"), bstyle),
        Span::styled(label, label_style),
        Span::styled(format!("{}{rj}", h.to_string().repeat(fill)), bstyle),
    ])
}

fn card_bottom_line(
    width: u16,
    border_type: crate::config::BorderStyle,
    bstyle: Style,
) -> Line<'static> {
    let (_, _, bl, br, h, _, _, _) = border_chars(border_type);
    let fill = (width as usize).saturating_sub(2);
    Line::styled(format!("{bl}{}{br}", h.to_string().repeat(fill)), bstyle)
}

fn wrap_card_row(
    mut line: Line<'static>,
    inner_w: usize,
    pad: usize,
    v: char,
    bstyle: Style,
) -> Line<'static> {
    let used = if line.spans.is_empty() { 0 } else { line.width() };
    let right_pad = inner_w.saturating_sub(used) + pad;
    let mut left = String::with_capacity(1 + pad);
    left.push(v);
    for _ in 0..pad {
        left.push(' ');
    }
    let mut right = String::with_capacity(right_pad + 1);
    for _ in 0..right_pad {
        right.push(' ');
    }
    right.push(v);
    line.spans.insert(0, Span::styled(left, bstyle));
    line.spans.push(Span::styled(right, bstyle));
    line
}

/// Cell-type accent: code, markdown, raw.
fn type_color(cell: &Cell, theme: &UiTheme) -> Color {
    match cell.cell_type.as_str() {
        "code" => theme.code,
        "markdown" => theme.markdown,
        _ => theme.raw,
    }
}

/// Whether a cell is highlighted: not, as the selected cell, or as part of
/// a `V` selection (in the selection colour).
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    Off,
    Selected,
    Visual,
}

impl Pick {
    fn color(self, cell: &Cell, theme: &UiTheme) -> Color {
        if self == Pick::Visual { theme.border_visual } else { type_color(cell, theme) }
    }
}

/// The gutter bar: bright on picked cells, dimmed elsewhere. Every modifier
/// a markdown heading line carries is masked off.
fn gutter_span(cell: &Cell, pick: Pick, theme: &UiTheme) -> Span<'static> {
    let color = pick.color(cell, theme);
    let style = if pick != Pick::Off {
        Style::new().fg(color).add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(color).add_modifier(Modifier::DIM)
    };
    Span::styled("▌ ", style)
}

fn magic_badge(cell: &Cell) -> Option<&'static str> {
    if cell.cell_type != "code" {
        return None;
    }
    if let Some(cm) = crate::magic::parse_cell_magic(&cell.source) {
        return Some(cm.kind.lang());
    }
    match crate::magic::parse_line_magic(&cell.source)? {
        crate::magic::LineMagic::Bash(_) => Some("bash"),
        crate::magic::LineMagic::Sh(_) => Some("sh"),
        crate::magic::LineMagic::Sql { .. } => Some("sql"),
    }
}

/// Cell header: gutter, label (`In [3]`, `markdown`, ...), edit marker,
/// timing, then a rule to the right edge so cells read as separate blocks.
/// `run`: None = idle, Some(false) = queued, Some(true) = executing.
#[allow(clippy::too_many_arguments)]
fn header_line(
    cell: &Cell,
    pick: Pick,
    run: Option<bool>,
    run_elapsed: Option<std::time::Duration>,
    spin: &str,
    editing: bool,
    elapsed: Option<std::time::Duration>,
    marks: String,
    width: u16,
    theme: &UiTheme,
) -> Line<'static> {
    let label = match cell.cell_type.as_str() {
        "code" => match run {
            Some(true) => "In [*]".to_string(),
            Some(false) => "In [·]".to_string(),
            None => match cell.execution_count() {
                Some(n) => format!("In [{n}]"),
                None => "In [ ]".to_string(),
            },
        },
        "raw" if is_latex_raw(cell) => "latex".to_string(),
        other => other.to_string(),
    };
    let color = pick.color(cell, theme);
    let bstyle = card_border_style(cell, pick, theme);
    let label_style = bstyle;
    let rule = if pick != Pick::Off {
        bstyle
    } else {
        Style::new().fg(theme.border)
    };
    let mut spans =
        vec![gutter_span(cell, pick, theme), Span::styled(format!(" {label} "), label_style)];
    if let Some(m) = magic_badge(cell) {
        spans.push(Span::styled(format!("· {m}"), Style::new().fg(theme.accent)));
    }
    if editing {
        spans.push(Span::styled(" ✎", Style::new().fg(color)));
    }
    if !marks.is_empty() {
        spans.push(Span::styled(
            format!(" {marks}"),
            Style::new().fg(theme.mark).add_modifier(Modifier::BOLD),
        ));
    }
    push_exec_time_span(&mut spans, run, run_elapsed, elapsed, theme);
    let badge = run_corner_badge(run, spin, theme);
    let badge_w = badge.as_ref().map_or(0, |(s, _)| s.width() + 1);
    let used: usize = spans.iter().map(Span::width).sum();
    let fill = (width as usize).saturating_sub(used + 1 + badge_w);
    if let Some((text, style)) = badge {
        spans.push(Span::styled(format!(" {}", "─".repeat(fill)), rule));
        spans.push(Span::styled(text, style));
        spans.push(Span::styled("─", rule));
    } else {
        spans.push(Span::styled(format!(" {}", "─".repeat(fill)), rule));
    }
    Line::from(spans)
}

fn fmt_duration(d: std::time::Duration) -> String {
    let s = d.as_secs_f64();
    if s < 1.0 {
        format!("{:.0}ms", s * 1e3)
    } else if s < 60.0 {
        format!("{s:.1}s")
    } else {
        format!("{}m{:02}s", d.as_secs() / 60, d.as_secs() % 60)
    }
}

/// One cell's displayed shape: source rows + a window onto the output
/// (+ footer when clipped).
struct CellView {
    src: usize,
    win_start: usize,
    win_rows: usize,
    out_len: usize,
    footer: bool,
}

/// Where everything goes this frame: `layout` decides, the paint only reads.
struct FrameLayout {
    body: Rect,
    status: Rect,
    /// Split-pane fullscreen areas `(source, output)` when active.
    split: Option<(Rect, Rect)>,
    /// Source scroll offset in split-pane fullscreen.
    split_src_scroll: usize,
    /// Line-number prefix width for code cells (`0` when disabled).
    ln_w: u16,
    /// The marks sidebar, when there are marks and room for it.
    side: Option<Rect>,
    /// The NvimTree project explorer sidebar, when open and room for it.
    tree_area: Option<Rect>,
    marks: Vec<(usize, char)>,
    /// Each cell's first line and height, in lines of the whole notebook.
    starts: Vec<usize>,
    heights: Vec<usize>,
    total: usize,
    /// The cell being edited, which renders live from the editor buffer.
    editing: Option<usize>,
    editor_src: String,
    editor_wrap: Wrapped,
    /// Editor cursor as (wrapped row within the cell, display column).
    editor_cursor: Option<(usize, usize)>,
}

impl FrameLayout {
    fn view(&self, rendered: &Rendered, i: usize) -> CellView {
        let block = &rendered.blocks[i];
        let src =
            if self.editing == Some(i) { self.editor_wrap.rows.len() } else { block.src_rows() };
        let (win_start, win_rows, footer) = block.window();
        CellView { src, win_start, win_rows, out_len: block.out_len(), footer }
    }
}

fn local_hhmmss() -> String {
    let mut now: libc::time_t = 0;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::time(&mut now);
        if libc::localtime_r(&now, &mut tm).is_null() {
            return String::new();
        }
    }
    format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
}

pub fn draw(frame: &mut Frame, app: &mut App) {
    // one chokepoint sends every status message to the log (viewer: L) and toast timer
    if let Some(m) = &app.message {
        if app.logged_status.as_ref() != Some(m) {
            log::info!(target: "status", "{m}");
            app.logged_status = Some(m.clone());
            app.notify_at = Some(std::time::Instant::now());
            app.notify_time = local_hhmmss();
        }
    } else {
        app.notify_at = None;
    }
    let theme = UiTheme::resolve_with_syntax(
        app.ui_theme,
        &app.rendered.theme,
        &crate::config::get().ui.colors,
    );
    if let Some(bg) = theme.canvas_bg {
        frame.render_widget(
            ratatui::widgets::Block::default().style(Style::new().bg(bg)),
            frame.area(),
        );
    }
    app.rendered.set_ui_theme(theme.clone());
    let lay = layout(app, frame.area());
    app.view.tree_area = lay.tree_area.unwrap_or_default();
    if let Some(ta) = lay.tree_area {
        tree::draw_tree(frame, ta, &mut app.tree, &app.path, &theme);
    }
    app.view.hit = paint_cells(frame, app, &lay, &theme);
    let cursor_at = paint_cursor(frame, app, &lay);
    if lay.status.height > 0 {
        paint_status(frame, app, lay.status, &theme);
    }
    paint_overlays(frame, app, &lay, cursor_at, &theme);
}

/// Everything that decides positions: the areas, the editing cell's live
/// wrap, each cell's height, and the scroll that keeps the selection on
/// screen. Renders the cells near the screen, since only that settles their
/// heights. All of a frame's changes to the view state happen here.
fn layout(app: &mut App, area: Rect) -> FrameLayout {
    let status_h = match app.status_bar {
        crate::config::StatusBarMode::Hidden => 0,
        _ => 1,
    };
    let [body, status] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(status_h)]).areas(area);
    let (body, tree_area) = if app.tree.open && !app.fullscreen && body.width >= 60 {
        let [t, b] =
            Layout::horizontal([Constraint::Length(TREE_W), Constraint::Min(0)]).areas(body);
        (b, Some(t))
    } else {
        (body, None)
    };
    // marks sidebar on the right, when there are marks and room for it
    let marks = mark_entries(app);
    let (mut body, side) = if crate::config::get().ui.show_marks_sidebar
        && !marks.is_empty()
        && !app.fullscreen
        && body.width >= 80
    {
        let [b, s] =
            Layout::horizontal([Constraint::Min(0), Constraint::Length(MARKS_W)]).areas(body);
        (b, Some(s))
    } else {
        (body, None)
    };
    let zen = crate::config::get().ui.zen_margins;
    if !app.fullscreen && zen > 0 && body.width > zen * 2 + 20 {
        body.x += zen;
        body.width -= zen * 2;
    }
    let pad = crate::config::get().ui.cell_padding;
    let split = if app.fullscreen
        && app.fullscreen_layout == crate::config::FullscreenLayout::Split
        && body.width >= 60
    {
        let [l, r] = Layout::horizontal([Constraint::Percentage(80), Constraint::Percentage(20)])
            .areas(body);
        Some((l, r))
    } else {
        None
    };
    let ln_w = line_number_width(app.show_line_numbers, &app.notebook);
    let layout_w = split.map_or(body.width, |(l, _)| l.width);
    let src_chrome = if split.is_some() {
        2 * (1 + pad) + ln_w
    } else {
        source_chrome_w(app.cell_style, pad) + ln_w
    };
    let out_chrome =
        if split.is_some() { 2 * (1 + pad) } else { output_chrome_w(app.cell_style, pad) };
    app.rendered.set_render_images(app.render_images);
    app.rendered.set_image_popup(app.image_popup);
    app.rendered.set_viewport_height(body.height);
    app.rendered.set_chrome(src_chrome, out_chrome);
    if app.fullscreen {
        if let Some(cell) = app.notebook.cells.get(app.selected) {
            app.rendered.relayout_one(app.selected, layout_w, cell);
        }
    } else {
        app.rendered.relayout(layout_w, &app.notebook);
    }

    // The editing cell renders live from the editor buffer: highlighted and
    // wrapped once per frame (one cell; cached blocks rewrap only on resize).
    // The editor's line count is authoritative for its logical lines.
    let editing_cell = app.editor.as_ref().map(|_| app.selected);
    let editor_src = app.editor.as_ref().map(|e| e.source()).unwrap_or_default();
    let editor_wrap = match (&app.editor, app.notebook.cells.get(app.selected)) {
        (Some(ed), Some(cell)) => {
            let lang = app.rendered.cell_lang(cell).to_string();
            let line_count = ed.line_count().max(1);
            let visual = ed.visual();
            let wrap_w = layout_w.saturating_sub(src_chrome).max(1);
            let ready = app.rendered.is_syntax_ready(&lang);
            let hit = ready
                && app.rendered.editor_cache.as_ref().is_some_and(|(s, l, lc, v, w, _)| {
                    *s == editor_src
                        && *l == lang
                        && *lc == line_count
                        && *v == visual
                        && *w == wrap_w
                });
            if hit {
                app.rendered.editor_cache.as_ref().unwrap().5.clone()
            } else {
                let mut logical = if ready {
                    app.rendered.highlight(&editor_src, &lang)
                } else {
                    Rendered::plain(&editor_src)
                };
                logical.resize(line_count, Line::raw(""));
                if let Some((kind, anchor, cursor)) = visual {
                    for (row, l) in logical.iter_mut().enumerate() {
                        if let Some((from, to)) =
                            sel_range(kind, anchor, cursor, row, line_chars(l))
                        {
                            overlay_reversed(l, from, to);
                        }
                    }
                }
                let wrapped = wrap_lines(&logical, wrap_w);
                if ready {
                    app.rendered.editor_cache = Some((
                        editor_src.clone(),
                        lang,
                        line_count,
                        visual,
                        wrap_w,
                        wrapped.clone(),
                    ));
                }
                wrapped
            }
        }
        _ => Wrapped::default(),
    };
    // editor cursor as (wrapped row within the cell, display column)
    let editor_cursor = app.editor.as_ref().and_then(|ed| {
        let (crow, ccol) = ed.cursor();
        let crow = crow.min(editor_wrap.first_row.len().checked_sub(2)?);
        let (row, col0) = editor_wrap.row_of_char(crow, ccol);
        let line = editor_src.split('\n').nth(crow).unwrap_or("");
        let x: usize = line
            .chars()
            .skip(col0)
            .take(ccol.saturating_sub(col0))
            .map(|c| if c == '\t' { 1 } else { c.width().unwrap_or(0) }) // show_tabs: `→`
            .sum();
        Some((row, x))
    });

    let split_src_scroll = if let (Some((left, _)), Some((row, _))) = (split, editor_cursor) {
        let h = left.height.saturating_sub(2) as usize;
        if h > 0 && row >= h { row + 1 - h } else { 0 }
    } else {
        0
    };
    let mut lay = FrameLayout {
        body,
        status,
        split,
        split_src_scroll,
        ln_w,
        side,
        tree_area,
        marks,
        starts: Vec::new(),
        heights: Vec::new(),
        total: 0,
        editing: editing_cell,
        editor_src,
        editor_wrap,
        editor_cursor,
    };
    let height = body.height as usize;
    // Only cells on or near the screen are rendered; the rest are laid out
    // from row counts (estimated for math). Rendering a cell can change its
    // height, which moves the view, which can bring more cells near: repeat
    // until the neighbourhood is app.rendered. Each round renders at least one
    // cell, so this ends.
    let n = app.notebook.cells.len();
    let align = app.view.align.take();
    let sel_changed = app.view.last_selected != Some(app.selected);
    let effective_align = align.or_else(|| {
        (sel_changed && crate::config::get().ui.center_focused_cell).then_some(Align::Middle)
    });
    let bordered = app.cell_style == crate::config::CellStyle::Bordered;
    let code_vpad = if bordered { crate::config::get().ui.cell_vpadding as usize } else { 0 };
    let gap = crate::config::get().ui.cell_gap as usize;
    for _ in 0..=n.max(1) + 2 {
        lay.heights = (0..n)
            .map(|i| {
                if app.fullscreen && i != app.selected {
                    return 0;
                }
                let v = lay.view(&app.rendered, i);
                let loading_row = loading_rows_for(
                    cell_run_state(app, i).is_some(),
                    app.rendered.blocks[i].collapsed,
                    &v,
                );
                if bordered {
                    let vpad =
                        if app.notebook.cells[i].cell_type == "code" { code_vpad } else { 0 };
                    let has_out = v.win_rows > 0 || v.footer || loading_row > 0;
                    let foot = usize::from(output_footer_slot(has_out, &v));
                    1 + 2 * vpad
                        + v.src
                        + has_out as usize
                        + v.win_rows
                        + loading_row
                        + foot
                        + 1
                        + gap
                } else {
                    let has_out = v.win_rows > 0 || v.footer || loading_row > 0;
                    let foot = usize::from(output_footer_slot(has_out, &v));
                    1 + v.src
                        + 2 * (has_out as usize)
                        + v.win_rows
                        + loading_row
                        + foot
                        + gap.max(1)
                }
            })
            .collect();
        // Scroll anchoring: a cell wholly above the view that changed height
        // since it was last laid out (estimate corrected, output grew) moves
        // the view with it, so the content on screen stays put.
        let (mut old_end, mut shift) = (0usize, 0isize);
        for (b, &h) in app.rendered.blocks.iter_mut().zip(&lay.heights) {
            if let Some(old) = b.last_h.replace(h) {
                old_end += old;
                if old_end <= app.view.scroll {
                    shift += h as isize - old as isize;
                }
            }
        }
        app.view.scroll = app.view.scroll.saturating_add_signed(shift);
        lay.starts.clear();
        lay.total = 0;
        for &h in &lay.heights {
            lay.starts.push(lay.total);
            lay.total += h;
        }

        // Keep selection visible (cursor line when editing, whole cell
        // otherwise) — unless the user wheel-scrolled away; then only clamp
        // to the content.
        if app.view.manual_scroll || lay.starts.is_empty() {
            app.view.scroll = app.view.scroll.min(lay.total.saturating_sub(1));
        } else if let Some((row, _)) = lay.editor_cursor {
            let is_code =
                app.notebook.cells.get(app.selected).is_some_and(|c| c.cell_type == "code");
            let vpad = if bordered && is_code { code_vpad } else { 0 };
            let cur = lay.starts[app.selected] + 1 + vpad + row;
            if cur >= app.view.scroll + height {
                app.view.scroll = cur + 1 - height;
            }
            if cur < app.view.scroll {
                app.view.scroll = cur;
            }
        } else {
            let sel_start = lay.starts[app.selected];
            let sel_end = sel_start + lay.heights[app.selected] - 1;
            // zt/zz/zb (or auto-center on focus change); a cell taller than the screen still shows its top
            match effective_align {
                Some(Align::Top) => app.view.scroll = sel_start,
                Some(Align::Middle) => {
                    app.view.scroll = ((sel_start + sel_end) / 2).saturating_sub(height / 2)
                }
                Some(Align::Bottom) => app.view.scroll = sel_end.saturating_sub(height),
                None => {}
            }
            app.view.scroll = app.view.scroll.min(lay.total.saturating_sub(height));
            if sel_end > app.view.scroll + height {
                app.view.scroll = sel_end - height;
            }
            if sel_start < app.view.scroll {
                app.view.scroll = sel_start;
            }
        }

        // render only cells actually visible on screen so scrolling never
        // decodes/resizes off-screen images ahead of time
        let (lo, hi) = (app.view.scroll, app.view.scroll + height);
        let mut any = false;
        for i in 0..n {
            if app.fullscreen && i != app.selected {
                continue;
            }
            if lay.starts[i] < hi && lay.starts[i] + lay.heights[i] > lo {
                any |= app.rendered.ensure(i, &app.notebook.cells[i]);
                app.rendered.blocks[i].seen = app.rendered.frame;
            }
        }
        if !any {
            break;
        }
    }
    // over the memory budget: drop the least recently seen content (keep the
    // row counts), never the render window
    let (lo, hi) = (app.view.scroll.saturating_sub(height), app.view.scroll + 2 * height);
    app.rendered.evict(|i| {
        (app.fullscreen && i == app.selected)
            || (lay.starts[i] < hi && lay.starts[i] + lay.heights[i] > lo)
    });
    app.rendered.frame += 1;
    app.view.content_lines = lay.total;
    app.view.body = body;
    app.view.last_selected = Some(app.selected);
    lay
}

/// End-of-line inline virtual text for warnings & errors on the active cell.
fn append_inline_diag(
    row: &mut Line<'static>,
    wrap: &block::Wrapped,
    row_idx: usize,
    src_rows: usize,
    diags: &[crate::app::Diagnostic],
    max_w: usize,
    theme: &UiTheme,
) {
    if diags.is_empty() || row_idx >= wrap.origin.len() {
        return;
    }
    let line = wrap.origin[row_idx].line;
    let is_last = row_idx + 1 >= src_rows || wrap.origin[row_idx + 1].line != line;
    if !is_last {
        return;
    }
    let mut matching = diags.iter().filter(|d| d.line == line);
    let Some(first) = matching.next() else { return };
    let extra = matching.count();
    let (icon, style) = match first.severity {
        crate::app::DiagSeverity::Error => ("■", Style::new().fg(theme.error)),
        crate::app::DiagSeverity::Warning => {
            ("▲", Style::new().fg(theme.warn).add_modifier(Modifier::DIM | Modifier::ITALIC))
        }
    };
    let room = max_w.saturating_sub(row.width());
    if room >= 8 {
        let msg =
            if extra > 0 { format!("{} (+{extra})", first.message) } else { first.message.clone() };
        let shown = overlays::fit(&msg, room.saturating_sub(4));
        row.spans.push(Span::styled(format!("  {icon} {shown}"), style));
    } else if room >= 3 {
        row.spans.push(Span::styled(format!(" {icon}"), style));
    }
}

/// The visible rows and their images; returns what each row belongs to
/// (mouse hits).
fn paint_cells(
    frame: &mut Frame,
    app: &mut App,
    lay: &FrameLayout,
    theme: &UiTheme,
) -> Vec<crate::app::Hit> {
    if app.dashboard.active {
        dashboard::draw_dashboard(
            frame,
            lay.body,
            &mut app.dashboard,
            &app.exec.kernel_name,
            theme,
        );
        return Vec::new();
    }
    if let Some((left, right)) = lay.split {
        return paint_split_cell(frame, app, lay, left, right, theme);
    }
    if app.fullscreen {
        return paint_fullscreen_stacked(frame, app, lay, theme);
    }
    use crate::app::{Hit, HitKind};
    let body = lay.body;
    let height = body.height as usize;
    let active_diags = app.cell_diagnostics(app.selected);
    let marked = app.sel_range(); // selected cell, or the whole `V` selection
    let pick = |ci: usize| match (marked.contains(&ci), app.visual.is_some()) {
        (false, _) => Pick::Off,
        (true, false) => Pick::Selected,
        (true, true) => Pick::Visual,
    };
    // Materialize only the visible window (notebooks can be huge; frames are not).
    let end = (app.view.scroll + height).min(lay.total);
    let mut lines: Vec<Line> = Vec::with_capacity(end.saturating_sub(app.view.scroll));
    let mut hit: Vec<Hit> = Vec::with_capacity(end.saturating_sub(app.view.scroll));
    let mut ci = match lay.starts.binary_search(&app.view.scroll) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    let bordered = app.cell_style == crate::config::CellStyle::Bordered;
    let code_vpad = if bordered { crate::config::get().ui.cell_vpadding as usize } else { 0 };
    let pad = crate::config::get().ui.cell_padding as usize;
    let inner_w = (body.width as usize).saturating_sub(2 * (1 + pad));
    let ln_w = lay.ln_w as usize;
    let (_, _, _, _, _, vbar, _, _) = border_chars(app.border_type);
    for a in app.view.scroll..end {
        while ci + 1 < lay.starts.len() && a >= lay.starts[ci + 1] {
            ci += 1;
        }
        let cell = &app.notebook.cells[ci];
        let block = &app.rendered.blocks[ci];
        let editing = lay.editing == Some(ci);
        let v = lay.view(&app.rendered, ci);
        let local = a - lay.starts[ci];
        let run = cell_run_state(app, ci);
        let run_elapsed = cell_run_elapsed(app, ci);
        let spin = spinner_char(app);
        let loading_row = loading_rows_for(run.is_some(), block.collapsed, &v);
        let marks_str: String =
            lay.marks.iter().filter(|m| m.0 == ci).map(|m| format!("'{}", m.1)).collect();
        let (line, kind) = if bordered {
            let bstyle = card_border_style(cell, pick(ci), theme);
            let vpad = if cell.cell_type == "code" { code_vpad } else { 0 };
            let src_start = 1 + vpad;
            let src_end = src_start + v.src;
            let has_out = v.win_rows > 0 || v.footer || loading_row > 0;
            let has_foot_slot = output_footer_slot(has_out, &v);
            let div_row = src_end + vpad;
            let out_start = div_row + has_out as usize;
            let foot_row = out_start + v.win_rows + loading_row;
            let bot_row = foot_row + usize::from(has_foot_slot);
            if local == 0 {
                (
                    card_top_line(
                        cell,
                        pick(ci),
                        run,
                        run_elapsed,
                        spin,
                        editing,
                        block.elapsed,
                        marks_str,
                        body.width,
                        app.border_type,
                        theme,
                    ),
                    HitKind::Other,
                )
            } else if local < src_start || (local >= src_end && local < div_row) {
                (wrap_card_row(Line::raw(""), inner_w, pad, vbar, bstyle), HitKind::Other)
            } else if local < src_end {
                let b = local - src_start;
                let wrap = if editing { &lay.editor_wrap } else { &block.wrap };
                let o = wrap.origin[b];
                let kind = if editing || (cell.cell_type != "markdown" && !is_latex_raw(cell)) {
                    HitKind::Source { line: o.line, col: o.col }
                } else if let Some(&s) = block.src_map.get(o.line) {
                    HitKind::Source { line: s, col: 0 }
                } else {
                    HitKind::Other
                };
                let mut row = wrap.rows[b].clone();
                if cell.cell_type == "code" {
                    let active_line =
                        editing.then(|| app.editor.as_ref().map(|e| e.cursor().0)).flatten();
                    prepend_line_number(&mut row, o, ln_w, active_line, theme);
                    if ci == app.selected {
                        let src_rows = if editing { wrap.rows.len() } else { block.src_rows() };
                        append_inline_diag(
                            &mut row,
                            wrap,
                            b,
                            src_rows,
                            &active_diags,
                            inner_w,
                            theme,
                        );
                    }
                }
                (wrap_card_row(row, inner_w, pad, vbar, bstyle), kind)
            } else if has_out && local == div_row {
                (
                    card_divider_line(
                        body.width,
                        app.border_type,
                        bstyle,
                        Style::new().fg(theme.output).add_modifier(Modifier::BOLD),
                    ),
                    HitKind::Output,
                )
            } else if local < foot_row {
                let out_line = if loading_row > 0 && v.win_rows == 0 {
                    if local - out_start == loading_row / 2 {
                        waiting_line(spin, theme)
                    } else {
                        Line::raw("")
                    }
                } else {
                    let out_row = v.win_start + (local - out_start);
                    let raw = block
                        .wrap
                        .rows
                        .get(block.src_rows() + out_row)
                        .cloned()
                        .unwrap_or_default();
                    slice_line_cols(raw, block.out_x, inner_w)
                };
                (
                    wrap_card_row(out_line, inner_w, pad, vbar, bstyle),
                    HitKind::Output,
                )
            } else if has_foot_slot && local == foot_row {
                let foot_line = if v.footer {
                    let label = if block.collapsed {
                        format!("··· {} output lines hidden (o) ···", v.out_len)
                    } else {
                        format!(
                            "··· output {}–{} of {} · [ ] or wheel scrolls, o hides ···",
                            v.win_start + 1,
                            v.win_start + v.win_rows,
                            v.out_len
                        )
                    };
                    Line::styled(label, Style::new().fg(theme.muted))
                } else {
                    Line::raw("")
                };
                (wrap_card_row(foot_line, inner_w, pad, vbar, bstyle), HitKind::Output)
            } else if local == bot_row {
                (card_bottom_line(body.width, app.border_type, bstyle), HitKind::Other)
            } else {
                (Line::raw(""), HitKind::Other)
            }
        } else {
            let has_out = v.win_rows > 0 || v.footer || loading_row > 0;
            let has_foot_slot = output_footer_slot(has_out, &v);
            let out_gap = 1 + v.src;
            let out_div = out_gap + has_out as usize;
            let out_start = out_div + has_out as usize;
            let out_foot = out_start + v.win_rows + loading_row;
            let rail_st = if pick(ci) != Pick::Off {
                Style::new().fg(theme.border_active)
            } else {
                Style::new().fg(theme.border)
            };
            let paint_out_surface = |mut line: Line<'static>| -> Line<'static> {
                line.spans.insert(0, Span::styled("│ ", rail_st));
                if let Some(bg) = theme.panel_bg {
                    let used = line.width();
                    let pad = (body.width as usize).saturating_sub(used);
                    if pad > 0 {
                        line.spans.push(Span::raw(" ".repeat(pad)));
                    }
                    line = line.style(Style::new().bg(bg));
                }
                line
            };
            if local == 0 {
                (
                    header_line(
                        cell,
                        pick(ci),
                        run,
                        run_elapsed,
                        spin,
                        editing,
                        block.elapsed,
                        marks_str,
                        body.width,
                        theme,
                    ),
                    HitKind::Other,
                )
            } else if local <= v.src {
                let b = local - 1;
                let wrap = if editing { &lay.editor_wrap } else { &block.wrap };
                let o = wrap.origin[b];
                let kind = if editing || (cell.cell_type != "markdown" && !is_latex_raw(cell)) {
                    HitKind::Source { line: o.line, col: o.col }
                } else if let Some(&s) = block.src_map.get(o.line) {
                    // rendered markdown row -> raw source line
                    HitKind::Source { line: s, col: 0 }
                } else {
                    HitKind::Other // latex raw: no per-row mapping
                };
                let mut row = wrap.rows[b].clone();
                if cell.cell_type == "code" {
                    let active_line =
                        editing.then(|| app.editor.as_ref().map(|e| e.cursor().0)).flatten();
                    prepend_line_number(&mut row, o, ln_w, active_line, theme);
                    if ci == app.selected {
                        let src_rows = if editing { wrap.rows.len() } else { block.src_rows() };
                        let max_w = (body.width as usize).saturating_sub(2);
                        append_inline_diag(
                            &mut row,
                            wrap,
                            b,
                            src_rows,
                            &active_diags,
                            max_w,
                            theme,
                        );
                    }
                }
                row.spans.insert(0, gutter_span(cell, pick(ci), theme));
                (row, kind)
            } else if has_out && local == out_gap {
                (Line::raw(""), HitKind::Other)
            } else if has_out && local == out_div {
                let out_tag = match cell.execution_count() {
                    Some(n) => format!("Out [{n}]"),
                    None => "output".to_string(),
                };
                let tag_style = if pick(ci) != Pick::Off {
                    Style::new().fg(theme.accent).add_modifier(Modifier::BOLD)
                } else {
                    Style::new().fg(theme.muted)
                };
                (paint_out_surface(Line::from(Span::styled(out_tag, tag_style))), HitKind::Output)
            } else if has_out && local < out_foot {
                let out_line = if loading_row > 0 && v.win_rows == 0 {
                    if local - out_start == loading_row / 2 {
                        waiting_line(spin, theme)
                    } else {
                        Line::raw("")
                    }
                } else {
                    let out_row = v.win_start + (local - out_start);
                    let raw = block
                        .wrap
                        .rows
                        .get(block.src_rows() + out_row)
                        .cloned()
                        .unwrap_or_default();
                    slice_line_cols(
                        raw,
                        block.out_x,
                        (body.width as usize).saturating_sub(GUTTER as usize),
                    )
                };
                (paint_out_surface(out_line), HitKind::Output)
            } else if has_out && has_foot_slot && local == out_foot {
                if v.footer {
                    let label = if block.collapsed {
                        format!("··· {} output lines hidden (o) ···", v.out_len)
                    } else {
                        format!(
                            "··· output {}–{} of {} · [ ] or wheel scrolls, o hides ···",
                            v.win_start + 1,
                            v.win_start + v.win_rows,
                            v.out_len
                        )
                    };
                    (
                        paint_out_surface(Line::from(Span::styled(
                            label,
                            Style::new().fg(theme.muted),
                        ))),
                        HitKind::Output,
                    )
                } else {
                    (paint_out_surface(Line::raw("")), HitKind::Output)
                }
            } else {
                (Line::raw(""), HitKind::Other) // separator
            }
        };
        lines.push(line);
        hit.push(Hit { cell: ci, kind });
    }
    frame.render_widget(Paragraph::new(Text::from(lines)), body);

    // Image pass: render graphics into their reserved blank lines. SlicedImage
    // clips rows outside the area it is given: the image was transmitted once,
    // only row-offset placeholders move on scroll. Skipped while the zoom
    // overlay owns the screen.
    let left = chrome_left(app.cell_style, crate::config::get().ui.cell_padding);
    let out_left = if bordered { left } else { GUTTER };
    let zoomed = matches!(app.overlay, Some(Overlay::Zoom(_) | Overlay::ImagePopup(_)));
    for (i, block) in app
        .rendered
        .blocks
        .iter()
        .enumerate()
        .filter(|(i, _)| !zoomed && (!app.fullscreen || *i == app.selected))
    {
        let editing = lay.editing == Some(i);
        let v = lay.view(&app.rendered, i);
        let is_code = app.notebook.cells[i].cell_type == "code";
        let vpad = if bordered && is_code { code_vpad } else { 0 };
        let src_ln = if is_code { lay.ln_w } else { 0 };
        for img in &block.images {
            let in_src = img.line < block.src_lines;
            // editing replaces the source region: markdown-math images hide
            if in_src && editing {
                continue;
            }
            let (row, x) = block.image_pos(img);
            if x >= body.width as usize {
                continue;
            }
            let (area, pos) = if in_src {
                // source images: straight mapping, clipped by the viewport
                let rel = lay.starts[i] as isize + 1 + vpad as isize + row as isize
                    - app.view.scroll as isize;
                if rel + (img.rows as isize) <= 0 || rel >= body.height as isize {
                    continue;
                }
                (body, SignedPosition { x: (x as u16 + left + src_ln) as i16, y: rel as i16 })
            } else {
                // output images: clipped by the output window, then the viewport
                let ol = row - block.src_rows();
                if ol + img.rows as usize <= v.win_start || ol >= v.win_start + v.win_rows {
                    continue;
                }
                let out_offset = if bordered { 1 + 2 * vpad + v.src + 1 } else { 1 + v.src + 2 };
                let wtop = lay.starts[i] as isize + out_offset as isize - app.view.scroll as isize;
                let y0 = wtop.max(0);
                let y1 = (wtop + v.win_rows as isize).min(body.height as isize);
                if y1 <= y0 {
                    continue;
                }
                let area = Rect {
                    x: body.x,
                    y: body.y + y0 as u16,
                    width: body.width,
                    height: (y1 - y0) as u16,
                };
                let img_rel = wtop + ol as isize - v.win_start as isize;
                (area, SignedPosition { x: (x as u16 + out_left) as i16, y: (img_rel - y0) as i16 })
            };
            if let Some(proto) = &img.proto {
                frame.render_widget(SlicedImage::new(proto, pos), area);
            }
        }
    }
    hit
}

/// Render the selected cell in fit-width stacked fullscreen:
/// top 80% for source (scrollable to keep cursor visible), bottom fixed 20%
/// for output with scrolling.
fn paint_fullscreen_stacked(
    frame: &mut Frame,
    app: &App,
    lay: &FrameLayout,
    theme: &UiTheme,
) -> Vec<crate::app::Hit> {
    use crate::app::{Hit, HitKind};
    let body = lay.body;
    let ci = app.selected;
    let Some(cell) = app.notebook.cells.get(ci) else { return Vec::new() };
    let block = &app.rendered.blocks[ci];
    let editing = lay.editing == Some(ci);
    let pad = crate::config::get().ui.cell_padding as usize;
    let (_, _, _, _, _, vbar, _, _) = border_chars(app.border_type);
    let bstyle = card_border_style(cell, Pick::Selected, theme);
    let run = cell_run_state(app, ci);
    let run_elapsed = cell_run_elapsed(app, ci);
    let marks_str: String =
        lay.marks.iter().filter(|m| m.0 == ci).map(|m| format!("'{}", m.1)).collect();

    let out_h = ((body.height as usize * 20) / 100)
        .max(3)
        .min(body.height.saturating_sub(3) as usize) as u16;
    let [src_area, out_area] =
        Layout::vertical([Constraint::Min(3), Constraint::Length(out_h)]).areas(body);

    // Top 80%: source pane
    let s_inner_w = (src_area.width as usize).saturating_sub(2 * (1 + pad));
    let s_rows = src_area.height.saturating_sub(2) as usize;
    let src_wrap = if editing { &lay.editor_wrap } else { &block.wrap };
    let src_len = if editing { lay.editor_wrap.rows.len() } else { block.src_rows() };
    let active_diags = app.cell_diagnostics(ci);
    let src_scroll = if let Some((row, _)) = lay.editor_cursor {
        if s_rows > 0 && row >= s_rows { row + 1 - s_rows } else { 0 }
    } else {
        app.view.scroll.min(src_len.saturating_sub(s_rows))
    };
    let spin = spinner_char(app);
    let mut s_lines = Vec::with_capacity(src_area.height as usize);
    s_lines.push(card_top_line(
        cell,
        Pick::Selected,
        run,
        run_elapsed,
        spin,
        editing,
        block.elapsed,
        marks_str,
        src_area.width,
        app.border_type,
        theme,
    ));
    let mut hit = Vec::new();
    for r in 0..s_rows {
        let idx = src_scroll + r;
        if idx < src_len {
            let o = src_wrap.origin[idx];
            let kind = if editing || (cell.cell_type != "markdown" && !is_latex_raw(cell)) {
                HitKind::Source { line: o.line, col: o.col }
            } else if let Some(&s) = block.src_map.get(o.line) {
                HitKind::Source { line: s, col: 0 }
            } else {
                HitKind::Other
            };
            hit.push(Hit { cell: ci, kind });
            let mut row = src_wrap.rows[idx].clone();
            if cell.cell_type == "code" {
                let active_line =
                    editing.then(|| app.editor.as_ref().map(|e| e.cursor().0)).flatten();
                prepend_line_number(&mut row, o, lay.ln_w as usize, active_line, theme);
                append_inline_diag(
                    &mut row,
                    src_wrap,
                    idx,
                    src_len,
                    &active_diags,
                    s_inner_w,
                    theme,
                );
            }
            s_lines.push(wrap_card_row(row, s_inner_w, pad, vbar, bstyle));
        } else {
            hit.push(Hit { cell: ci, kind: HitKind::Other });
            s_lines.push(wrap_card_row(Line::raw(""), s_inner_w, pad, vbar, bstyle));
        }
    }
    if src_area.height >= 2 {
        s_lines.push(card_bottom_line(src_area.width, app.border_type, bstyle));
    }
    frame.render_widget(Paragraph::new(Text::from(s_lines)), src_area);

    // Bottom 20%: fixed-height scrollable output pane
    let o_inner_w = (out_area.width as usize).saturating_sub(2 * (1 + pad));
    let o_rows = out_area.height.saturating_sub(2) as usize;
    let out_len = block.out_len();
    let out_scroll = if out_len <= o_rows || block.collapsed {
        0
    } else {
        block.out_scroll.min(out_len - o_rows)
    };
    let out_bstyle = Style::new().fg(theme.border);
    let (tl, tr, _, _, h, _, _, _) = border_chars(app.border_type);
    let out_title = if block.collapsed {
        format!(" output ({out_len} hidden) ")
    } else if out_len > o_rows && o_rows > 0 {
        format!(
            " output {}–{} of {out_len} · [ ] scrolls ",
            out_scroll + 1,
            (out_scroll + o_rows).min(out_len)
        )
    } else {
        " output ".to_string()
    };
    let fill = (out_area.width as usize).saturating_sub(out_title.width() + 3);
    let mut o_lines = Vec::with_capacity(out_area.height as usize);
    o_lines.push(Line::from(vec![
        Span::styled(format!("{tl}{h}"), out_bstyle),
        Span::styled(out_title, Style::new().fg(theme.output).add_modifier(Modifier::BOLD)),
        Span::styled(format!("{}{tr}", h.to_string().repeat(fill)), out_bstyle),
    ]));
    for r in 0..o_rows {
        let line = if block.collapsed && r == 0 && out_len > 0 {
            Line::styled(
                format!("··· {out_len} output lines hidden (o) ···"),
                Style::new().fg(theme.muted),
            )
        } else if !block.collapsed && out_scroll + r < out_len {
            block.wrap.rows[block.src_rows() + out_scroll + r].clone()
        } else if r == o_rows / 2 && out_len == 0 && run.is_some() {
            waiting_line(spin, theme)
        } else if r == 0 && out_len == 0 && run.is_none() {
            Line::styled("(no output)", Style::new().fg(theme.muted))
        } else {
            Line::raw("")
        };
        o_lines.push(wrap_card_row(line, o_inner_w, pad, vbar, out_bstyle));
        hit.push(Hit { cell: ci, kind: HitKind::Output });
    }
    if out_area.height >= 2 {
        o_lines.push(card_bottom_line(out_area.width, app.border_type, out_bstyle));
    }
    frame.render_widget(Paragraph::new(Text::from(o_lines)), out_area);

    // Output images in bottom 20% pane
    let zoomed = matches!(app.overlay, Some(Overlay::Zoom(_) | Overlay::ImagePopup(_)));
    if !zoomed && !block.collapsed && o_rows > 0 {
        let img_area =
            Rect { x: out_area.x, y: out_area.y + 1, width: out_area.width, height: o_rows as u16 };
        for img in &block.images {
            if img.line < block.src_lines {
                continue;
            }
            let (row, x) = block.image_pos(img);
            let ol = row - block.src_rows();
            if ol + img.rows as usize <= out_scroll || ol >= out_scroll + o_rows {
                continue;
            }
            if let Some(proto) = &img.proto {
                let pos = SignedPosition {
                    x: (x as u16 + 1 + pad as u16) as i16,
                    y: (ol as isize - out_scroll as isize) as i16,
                };
                frame.render_widget(SlicedImage::new(proto, pos), img_area);
            }
        }
    }
    hit
}

/// Render the selected cell in split-pane fullscreen (`source` on left,
/// `output` on right).
fn paint_split_cell(
    frame: &mut Frame,
    app: &App,
    lay: &FrameLayout,
    left: Rect,
    right: Rect,
    theme: &UiTheme,
) -> Vec<crate::app::Hit> {
    use crate::app::{Hit, HitKind};
    let ci = app.selected;
    let Some(cell) = app.notebook.cells.get(ci) else { return Vec::new() };
    let block = &app.rendered.blocks[ci];
    let editing = lay.editing == Some(ci);
    let pad = crate::config::get().ui.cell_padding as usize;
    let (_, _, _, _, _, vbar, _, _) = border_chars(app.border_type);
    let bstyle = card_border_style(cell, Pick::Selected, theme);
    let run = cell_run_state(app, ci);
    let run_elapsed = cell_run_elapsed(app, ci);
    let marks_str: String =
        lay.marks.iter().filter(|m| m.0 == ci).map(|m| format!("'{}", m.1)).collect();

    // Left pane: source
    let l_inner_w = (left.width as usize).saturating_sub(2 * (1 + pad));
    let l_rows = left.height.saturating_sub(2) as usize;
    let src_wrap = if editing { &lay.editor_wrap } else { &block.wrap };
    let src_len = if editing { lay.editor_wrap.rows.len() } else { block.src_rows() };
    let active_diags = app.cell_diagnostics(ci);
    let spin = spinner_char(app);
    let mut l_lines = Vec::with_capacity(left.height as usize);
    l_lines.push(card_top_line(
        cell,
        Pick::Selected,
        run,
        run_elapsed,
        spin,
        editing,
        block.elapsed,
        marks_str,
        left.width,
        app.border_type,
        theme,
    ));
    let mut hit = Vec::new();
    for r in 0..l_rows {
        let idx = lay.split_src_scroll + r;
        if idx < src_len {
            let o = src_wrap.origin[idx];
            let kind = if editing || (cell.cell_type != "markdown" && !is_latex_raw(cell)) {
                HitKind::Source { line: o.line, col: o.col }
            } else if let Some(&s) = block.src_map.get(o.line) {
                HitKind::Source { line: s, col: 0 }
            } else {
                HitKind::Other
            };
            hit.push(Hit { cell: ci, kind });
            let mut row = src_wrap.rows[idx].clone();
            if cell.cell_type == "code" {
                let active_line =
                    editing.then(|| app.editor.as_ref().map(|e| e.cursor().0)).flatten();
                prepend_line_number(&mut row, o, lay.ln_w as usize, active_line, theme);
                append_inline_diag(
                    &mut row,
                    src_wrap,
                    idx,
                    src_len,
                    &active_diags,
                    l_inner_w,
                    theme,
                );
            }
            l_lines.push(wrap_card_row(row, l_inner_w, pad, vbar, bstyle));
        } else {
            l_lines.push(wrap_card_row(Line::raw(""), l_inner_w, pad, vbar, bstyle));
        }
    }
    if left.height >= 2 {
        l_lines.push(card_bottom_line(left.width, app.border_type, bstyle));
    }
    frame.render_widget(Paragraph::new(Text::from(l_lines)), left);

    // Right pane: output (20% width, wrapped to fit)
    let r_inner_w = (right.width as usize).saturating_sub(2 * (1 + pad));
    let r_rows = right.height.saturating_sub(2) as usize;
    let out_wrapped = wrap_lines(&block.lines[block.src_lines..], r_inner_w.max(1) as u16).rows;
    let out_len = out_wrapped.len();
    let out_scroll = if out_len <= r_rows || block.collapsed {
        0
    } else {
        block.out_scroll.min(out_len - r_rows)
    };
    let out_bstyle = Style::new().fg(theme.border);
    let (tl, tr, _, _, h, _, _, _) = border_chars(app.border_type);
    let out_title = if block.collapsed {
        format!(" output ({out_len} hidden) ")
    } else if out_len > r_rows && r_rows > 0 {
        format!(" output {}–{} of {out_len} ", out_scroll + 1, (out_scroll + r_rows).min(out_len))
    } else {
        " output ".to_string()
    };
    let fill = (right.width as usize).saturating_sub(out_title.width() + 3);
    let mut r_lines = Vec::with_capacity(right.height as usize);
    r_lines.push(Line::from(vec![
        Span::styled(format!("{tl}{h}"), out_bstyle),
        Span::styled(out_title, Style::new().fg(theme.output).add_modifier(Modifier::BOLD)),
        Span::styled(format!("{}{tr}", h.to_string().repeat(fill)), out_bstyle),
    ]));
    for r in 0..r_rows {
        let line = if block.collapsed && r == 0 && out_len > 0 {
            Line::styled(
                format!("··· {out_len} output lines hidden (o) ···"),
                Style::new().fg(theme.muted),
            )
        } else if !block.collapsed && out_scroll + r < out_len {
            out_wrapped[out_scroll + r].clone()
        } else if r == r_rows / 2 && out_len == 0 && run.is_some() {
            waiting_line(spin, theme)
        } else if r == 0 && out_len == 0 && run.is_none() {
            Line::styled("(no output)", Style::new().fg(theme.muted))
        } else {
            Line::raw("")
        };
        r_lines.push(wrap_card_row(line, r_inner_w, pad, vbar, out_bstyle));
    }
    if right.height >= 2 {
        r_lines.push(card_bottom_line(right.width, app.border_type, out_bstyle));
    }
    frame.render_widget(Paragraph::new(Text::from(r_lines)), right);

    // Output images in right pane
    let zoomed = matches!(app.overlay, Some(Overlay::Zoom(_) | Overlay::ImagePopup(_)));
    if !zoomed && !block.collapsed && r_rows > 0 {
        let out_area =
            Rect { x: right.x, y: right.y + 1, width: right.width, height: r_rows as u16 };
        for img in &block.images {
            if img.line < block.src_lines {
                continue;
            }
            let (row, x) = block.image_pos(img);
            let ol = row - block.src_rows();
            if ol + img.rows as usize <= out_scroll || ol >= out_scroll + r_rows {
                continue;
            }
            if let Some(proto) = &img.proto {
                let pos = SignedPosition {
                    x: (x as u16 + 1 + pad as u16) as i16,
                    y: (ol as isize - out_scroll as isize) as i16,
                };
                frame.render_widget(SlicedImage::new(proto, pos), out_area);
            }
        }
    }
    hit
}

/// Editor cursor: real terminal cursor at the edit position.
fn paint_cursor(frame: &mut Frame, app: &App, lay: &FrameLayout) -> Option<(u16, u16)> {
    let mut cursor_at = None;
    if let Some((row, x)) = lay.editor_cursor {
        let is_code = app.notebook.cells.get(app.selected).is_some_and(|c| c.cell_type == "code");
        let ln_w = if is_code { lay.ln_w } else { 0 };
        if let Some((left, _)) = lay.split {
            let pad = crate::config::get().ui.cell_padding;
            let rel = row.saturating_sub(lay.split_src_scroll);
            if (rel as u16) < left.height.saturating_sub(2) {
                let pos = (
                    left.x + (x as u16 + 1 + pad + ln_w).min(left.width.saturating_sub(2)),
                    left.y + 1 + rel as u16,
                );
                frame.set_cursor_position(pos);
                cursor_at = Some(pos);
            }
            return cursor_at;
        }
        if app.fullscreen {
            let body = lay.body;
            let out_h = ((body.height as usize * 20) / 100)
                .max(3)
                .min(body.height.saturating_sub(3) as usize) as u16;
            let src_h = body.height.saturating_sub(out_h);
            let s_rows = src_h.saturating_sub(2) as usize;
            let src_scroll = if s_rows > 0 && row >= s_rows { row + 1 - s_rows } else { 0 };
            let rel = row.saturating_sub(src_scroll);
            if (rel as u16) < src_h.saturating_sub(2) {
                let pad = crate::config::get().ui.cell_padding;
                let pos = (
                    body.x + (x as u16 + 1 + pad + ln_w).min(body.width.saturating_sub(2)),
                    body.y + 1 + rel as u16,
                );
                frame.set_cursor_position(pos);
                cursor_at = Some(pos);
            }
            return cursor_at;
        }
        let body = lay.body;
        let left = chrome_left(app.cell_style, crate::config::get().ui.cell_padding);
        let vpad = if app.cell_style == crate::config::CellStyle::Bordered && is_code {
            crate::config::get().ui.cell_vpadding as usize
        } else {
            0
        };
        let abs = lay.starts[app.selected] + 1 + vpad + row;
        if abs >= app.view.scroll && ((abs - app.view.scroll) as u16) < body.height {
            let pos = (
                body.x + (x as u16 + left + ln_w).min(body.width.saturating_sub(1)),
                body.y + (abs - app.view.scroll) as u16,
            );
            frame.set_cursor_position(pos);
            cursor_at = Some(pos);
        }
    }
    cursor_at
}

fn paint_status(frame: &mut Frame, app: &App, status: Rect, theme: &UiTheme) {
    let (mode_label, mode_bg) = match app.editor.as_ref().map(|e| e.mode()) {
        None if app.visual.is_some() => (" V-LINE ", theme.border_visual),
        None => (" VIEW ", theme.mode_view),
        Some(ModeKind::Insert) => (" INSERT ", theme.mode_insert),
        Some(ModeKind::Visual) => (" VISUAL ", theme.mode_visual),
        Some(ModeKind::VisualLine) => (" V-LINE ", theme.mode_visual),
        Some(ModeKind::VisualBlock) => (" V-BLOCK ", theme.mode_visual),
        Some(ModeKind::Replace) => (" REPLACE ", theme.mode_replace),
        Some(ModeKind::Pending) => (" O-PEND ", theme.mode_pending),
        Some(ModeKind::Cmdline) => (" CMD ", theme.mode_normal),
        Some(ModeKind::Normal) => (" NORMAL ", theme.mode_normal),
    };
    let kernel_state = if app.exec.kernel.is_none() {
        Span::styled("◌ no kernel", Style::new().fg(theme.kernel_none))
    } else if app.exec.kernel_busy {
        Span::styled("● busy", Style::new().fg(theme.kernel_busy))
    } else {
        Span::styled("○ idle", Style::new().fg(theme.kernel_idle))
    };
    // interactive cmdline/prompts/confirm render in floating overlays (bottom bar stays clean)
    let badge = Style::new().fg(theme.badge_fg).bg(mode_bg).add_modifier(Modifier::BOLD);
    let mut bar_style = Style::new();
    if let Some(bg) = theme.status_bg {
        bar_style = bar_style.bg(bg);
    }
    if let Some(fg) = theme.status_fg {
        bar_style = bar_style.fg(fg);
    }
    let fs_tag = if app.fullscreen {
        match app.fullscreen_layout {
            crate::config::FullscreenLayout::Split => " [SPLIT]",
            crate::config::FullscreenLayout::Stacked => " [FULL]",
        }
    } else {
        ""
    };
    let mut left_spans = vec![Span::styled(mode_label, badge)];
    if app.status_bar != crate::config::StatusBarMode::Minimal {
        let name =
            if app.is_scratch() { "[scratch]".into() } else { app.path.display().to_string() };
        let dirty = if app.dirty { " [+]" } else { "" };
        left_spans.push(Span::raw(format!(" {name}{dirty}")));
    }
    let cell_pos = if app.status_bar == crate::config::StatusBarMode::Minimal {
        format!("{}/{}{fs_tag}", app.selected + 1, app.notebook.cells.len())
    } else {
        format!("cell {}/{}{fs_tag}", app.selected + 1, app.notebook.cells.len())
    };
    let left_w: usize = left_spans.iter().map(Span::width).sum();
    let right_w = cell_pos.width() + 2 + kernel_state.width() + 1;
    let gap = (status.width as usize).saturating_sub(left_w + right_w).max(2);
    left_spans.push(Span::raw(" ".repeat(gap)));
    left_spans.push(Span::styled(cell_pos, Style::new().fg(theme.muted)));
    left_spans.push(Span::raw("  "));
    left_spans.push(kernel_state);
    left_spans.push(Span::raw(" "));
    let status_line = Line::from(left_spans);
    frame.render_widget(Paragraph::new(status_line).style(bar_style), status);
}

/// Popups and overlays, in stacking order. `&mut App` only because each
/// scrollable one clamps its own position to its content.
fn paint_overlays(
    frame: &mut Frame,
    app: &mut App,
    lay: &FrameLayout,
    cursor_at: Option<(u16, u16)>,
    theme: &UiTheme,
) {
    let body = lay.body;
    let panel = app.rendered.panel_with_theme(theme);
    // the completion popup belongs to the text; overlays (docs pager, help,
    // logs, ...) draw over it
    if let (Some(c), Some(at)) = (&mut app.completion, cursor_at)
        && !c.items.is_empty()
    {
        // align the popup's text with the token start (the live completer's
        // `.attr` matches display without the dot)
        let (start, end) = c.span();
        let typed: String =
            lay.editor_src.chars().skip(start).take(end.saturating_sub(start)).collect();
        let query = typed.trim_start_matches('.');
        draw_completion(frame, c, at, query, body, &panel, theme);
    }
    // signature help: under the line, or above it while completion has the
    // space below (nvim-style)
    if let (Some(sig), Some(at), Some(editor)) = (&app.signature, cursor_at, &app.editor)
        && !sig.text.is_empty()
        && editor.mode() == ModeKind::Insert
    {
        let completion_below = app.completion.as_ref().is_some_and(|c| {
            let shown = c.items.len().min(COMPLETION_ROWS);
            let below = (body.y + body.height).saturating_sub(at.1 + 1) as usize;
            let above = at.1.saturating_sub(body.y) as usize;
            let put_below = below >= shown + 2 || below >= above;
            !c.items.is_empty() && put_below && below.saturating_sub(2).min(shown) > 0
        });
        // the callee's column, when it is on the cursor's line
        let (row, col) = editor.cursor();
        let line_start = crate::app::char_offset(&lay.editor_src, (row, 0));
        let back = if sig.name_start() >= line_start {
            let from = sig.name_start() - line_start;
            let line = lay.editor_src.split('\n').nth(row).unwrap_or("");
            let typed: String = line.chars().skip(from).take(col.saturating_sub(from)).collect();
            typed.width() as u16
        } else {
            0
        };
        draw_signature(frame, sig, at, back, completion_below, body, &panel, theme);
    }
    let spin = spinner_char(app);
    let sel_run = cell_run_state(app, app.selected);
    let popup_run = match &app.overlay {
        Some(Overlay::ImagePopup(p)) => cell_run_state(app, p.cell),
        _ => None,
    };
    match &mut app.overlay {
        Some(Overlay::Help(help)) => draw_help(frame, help, theme),
        Some(Overlay::Logs(logs)) => draw_logs(frame, logs, theme),
        Some(Overlay::Debug(text)) => draw_debug(frame, text, theme),
        Some(Overlay::Pager(pager)) => draw_pager(frame, pager, theme),
        Some(Overlay::OutputMenu(menu)) => draw_output_menu(frame, menu, sel_run, spin, theme),
        Some(Overlay::OutputView(view)) => {
            draw_output_view(frame, view, app.selected, &app.rendered, theme);
        }
        Some(Overlay::ImagePopup(popup)) => {
            draw_image_popup(frame, popup, popup_run, spin, &app.rendered, theme);
        }
        // centered, any key closes
        Some(Overlay::Zoom(proto)) => {
            frame.render_widget(ratatui::widgets::Clear, body);
            let size = proto.size();
            let pos = SignedPosition {
                x: (body.width.saturating_sub(size.width) / 2) as i16,
                y: (body.height.saturating_sub(size.height) / 2) as i16,
            };
            frame.render_widget(SlicedImage::new(proto, pos), body);
        }
        None => {}
    }
    if let Some(p) = &app.prompt {
        match p.kind {
            crate::app::PromptKind::Command => {
                let found = crate::app::cmd_completions(p.typed(), &app.exec.installed);
                let chosen = p
                    .menu
                    .as_ref()
                    .map(|m| m.1)
                    .or_else(|| (p.buf.is_empty() && !found.is_empty()).then_some(0));
                draw_cmdline(frame, " Cmdline ", "› ", &p.buf, &found, chosen, theme);
            }
            crate::app::PromptKind::Search => {
                draw_cmdline(frame, " Search ", "/ ", &p.buf, &[], None, theme);
            }
            crate::app::PromptKind::SaveAs => {
                draw_cmdline(frame, " Save As ", "› ", &p.buf, &[], None, theme);
            }
            crate::app::PromptKind::TreeNew => {
                draw_cmdline(frame, " New File (trailing / = dir) ", "› ", &p.buf, &[], None, theme);
            }
            crate::app::PromptKind::TreeRename => {
                draw_cmdline(frame, " Rename ", "› ", &p.buf, &[], None, theme);
            }
        }
    } else if let Some(c) = app.editor.as_ref().and_then(|e| e.cmdline()) {
        if let Some(cmd) = c.strip_prefix(':') {
            draw_cmdline(frame, " Cmdline ", "› ", cmd, &[], None, theme);
        } else if let Some(pat) = c.strip_prefix('/') {
            draw_cmdline(frame, " Search ", "/ ", pat, &[], None, theme);
        } else {
            draw_cmdline(frame, " Cmdline ", "", c, &[], None, theme);
        }
    }
    if let Some(side) = lay.side {
        draw_marks(frame, side, app, &lay.marks, theme);
    }
    if let Some(req) = &app.stdin_req {
        draw_stdin(frame, req, theme);
    }
    if let Some(pick) = &app.kernel_pick {
        draw_kernels(frame, pick, theme);
    }
    if app.pending.is_some()
        && app.overlay.is_none()
        && app.prompt.is_none()
        && app.confirm.is_none()
        && app.stdin_req.is_none()
        && app.kernel_pick.is_none()
    {
        draw_prefix_hint(frame, app, body, theme);
    }
    if let Some(confirm) = &app.confirm
        && app.overlay.is_none()
        && app.prompt.is_none()
        && app.stdin_req.is_none()
        && app.kernel_pick.is_none()
    {
        overlays::draw_confirm(frame, confirm, body, theme);
    } else if let Some(msg) = &app.message
        && app.overlay.is_none()
        && app.prompt.is_none()
        && app.confirm.is_none()
        && app.stdin_req.is_none()
        && app.kernel_pick.is_none()
    {
        draw_notify(frame, msg, &app.notify_time, body, &panel, theme);
    }
}

/// Width of the marks sidebar, borders included.
const MARKS_W: u16 = 28;

/// (cell index, letter) for every mark whose cell still exists, in notebook
/// order (an outline), letters in order within a cell.
fn mark_entries(app: &App) -> Vec<(usize, char)> {
    let mut v: Vec<(usize, char)> =
        (app.marks.keys()).filter_map(|&c| Some((app.mark_cell(c)?, c))).collect();
    v.sort();
    v
}

/// The marks sidebar: one row per mark, `'a  12  first line of the cell`,
/// the selected cell's marks highlighted.
fn draw_marks(frame: &mut Frame, area: Rect, app: &App, marks: &[(usize, char)], theme: &UiTheme) {
    use ratatui::widgets::{Block, BorderType};
    let dim = Style::new().fg(theme.border);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(dim)
        .title(Span::styled(" Marks ", Style::new().fg(theme.accent).add_modifier(Modifier::BOLD)))
        .title_bottom(Line::styled(" 'a jumps ", Style::new().fg(theme.muted)).right_aligned());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let num_w = app.notebook.cells.len().to_string().len();
    let mark_style = Style::new().fg(theme.mark).add_modifier(Modifier::BOLD);
    let lines: Vec<Line> = marks
        .iter()
        .map(|&(i, c)| {
            let first = app.notebook.cells[i]
                .source
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("(empty)");
            let room = (inner.width as usize).saturating_sub(num_w + 6);
            let first: String = first.chars().take(room).collect();
            let text = if i == app.selected {
                Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED)
            } else {
                Style::default()
            };
            Line::from(vec![
                Span::styled(format!(" '{c} "), mark_style),
                Span::styled(format!("{:>num_w$} ", i + 1), Style::new().fg(theme.muted)),
                Span::styled(first, text),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

/// The `:` command line: a rounded box in the accent colour a quarter of
/// the way down, titled and prompted like noice.nvim's cmdline popup. Its
/// completions `found` (line, note) hang below it, `chosen` highlighted.
fn draw_cmdline(
    frame: &mut Frame,
    title: &str,
    prefix: &str,
    text: &str,
    found: &[(String, &str)],
    chosen: Option<usize>,
    theme: &UiTheme,
) {
    use ratatui::widgets::{Block, BorderType, Clear, Padding};
    let area = frame.area();
    let mut rect = centered(area, area.width.saturating_sub(6).clamp(26, 72), 3);
    rect.y = (area.y + area.height / 4).min(area.bottom().saturating_sub(rect.height));
    let accent = Style::new().fg(theme.accent);
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme.panel_bg.map_or(accent, |bg| accent.bg(bg)))
        .title(Line::styled(title, accent).centered())
        .padding(Padding::horizontal(1));
    if let Some(bg) = theme.panel_bg {
        block = block.style(Style::new().bg(bg));
    }
    let inner = block.inner(rect);
    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);
    // keep the tail (and the cursor) inside the box when the line outgrows it
    let prefix_w = prefix.width();
    let room = (inner.width as usize).saturating_sub(prefix_w + 1);
    let skip = text.chars().count().saturating_sub(room);
    let tail: String = text.chars().skip(skip).collect();
    frame.set_cursor_position((inner.x + prefix_w as u16 + tail.width() as u16, inner.y));
    let mut p = Paragraph::new(Line::from(vec![Span::styled(prefix, accent), Span::raw(tail)]));
    if let Some(bg) = theme.panel_bg {
        p = p.style(Style::new().bg(bg));
    }
    frame.render_widget(p, inner);
    // the completions: as many rows as fit below, scrolled to the chosen one
    let rows = found.len().min(8).min(area.bottom().saturating_sub(rect.bottom() + 2) as usize);
    if rows == 0 {
        return;
    }
    let menu = Rect { y: rect.bottom(), height: rows as u16 + 2, ..rect };
    let border_st = Style::new().fg(theme.border);
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme.panel_bg.map_or(border_st, |bg| border_st.bg(bg)))
        .padding(Padding::horizontal(1));
    if let Some(bg) = theme.panel_bg {
        block = block.style(Style::new().bg(bg));
    }
    let inner = block.inner(menu);
    let name_w = found.iter().map(|(c, _)| c.width()).max().unwrap_or(0);
    let first = chosen.map_or(0, |c| (c + 1).saturating_sub(rows));
    let sel_st = Style::new().fg(theme.accent).add_modifier(Modifier::BOLD);
    let lines: Vec<Line> = found
        .iter()
        .enumerate()
        .skip(first)
        .take(rows)
        .map(|(i, (cmd, note))| {
            let mark = match chosen {
                Some(c) if c == i => "▎ ",
                Some(_) => "  ",
                None => "",
            };
            let line = Line::from(vec![
                Span::raw(format!("{mark}{cmd:name_w$}  ")),
                Span::styled(*note, Style::new().fg(theme.muted)),
            ]);
            if chosen == Some(i) {
                line.style(sel_st)
            } else {
                line
            }
        })
        .collect();
    frame.render_widget(Clear, menu);
    frame.render_widget(block, menu);
    let mut mp = Paragraph::new(lines);
    if let Some(bg) = theme.panel_bg {
        mp = mp.style(Style::new().bg(bg));
    }
    frame.render_widget(mp, inner);
}

fn line_chars(line: &Line) -> usize {
    line.spans.iter().map(|s| s.content.chars().count()).sum()
}

/// Char-column range (inclusive) of `row`'s visual selection, if any.
/// Anchor/cursor are (row, col) in chars; vim selections include the cursor.
fn sel_range(
    kind: ModeKind,
    anchor: (usize, usize),
    cursor: (usize, usize),
    row: usize,
    len: usize,
) -> Option<(usize, usize)> {
    let (lo, hi) = if anchor <= cursor { (anchor, cursor) } else { (cursor, anchor) };
    if row < lo.0 || row > hi.0 {
        return None;
    }
    let eol = len.saturating_sub(1);
    match kind {
        ModeKind::VisualLine => Some((0, eol)),
        ModeKind::VisualBlock => Some((lo.1.min(hi.1), lo.1.max(hi.1))),
        ModeKind::Visual => {
            Some((if row == lo.0 { lo.1 } else { 0 }, if row == hi.0 { hi.1 } else { eol }))
        }
        _ => None,
    }
}

/// Restyle chars [from..=to] of a highlighted line as REVERSED, splitting
/// spans at the boundaries.
fn overlay_reversed(line: &mut Line<'static>, from: usize, to: usize) {
    if line_chars(line) == 0 {
        // empty line inside a selection: show one reversed cell
        line.spans = vec![Span::styled(" ", Style::new().add_modifier(Modifier::REVERSED))];
        return;
    }
    let byte_at = |s: &str, ci: usize| s.char_indices().nth(ci).map_or(s.len(), |(b, _)| b);
    let mut out: Vec<Span<'static>> = Vec::with_capacity(line.spans.len() + 2);
    let mut pos = 0usize; // char position across the whole line
    for span in line.spans.drain(..) {
        let len = span.content.chars().count();
        let (s0, s1) = (pos, pos + len);
        pos = s1;
        if s1 <= from || s0 > to || len == 0 {
            out.push(span);
            continue;
        }
        let a = byte_at(&span.content, from.saturating_sub(s0));
        let b = byte_at(&span.content, (to + 1 - s0).min(len));
        let text = span.content.to_string();
        if a > 0 {
            out.push(Span::styled(text[..a].to_string(), span.style));
        }
        out.push(Span::styled(text[a..b].to_string(), span.style.add_modifier(Modifier::REVERSED)));
        if b < text.len() {
            out.push(Span::styled(text[b..].to_string(), span.style));
        }
    }
    line.spans = out;
}
