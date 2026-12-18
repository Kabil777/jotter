//! Floating panels: kernel picker, input prompt, logs, completion, signature help, pager, help.

use ansi_to_tui::IntoText;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::Paragraph,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::{block::wrap_lines, cache::Rendered, theme::UiTheme};

/// Floating panel: clears `area`, draws a rounded border with the title on
/// top, an optional hint on the bottom edge, and one column of horizontal
/// padding. Returns the content area.
pub(super) fn modal(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    hint: &str,
    theme: &UiTheme,
) -> Rect {
    use ratatui::widgets::{Block, BorderType, Clear, Padding};
    let dim = Style::new().fg(theme.border);
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme.panel_bg.map_or(dim, |bg| dim.bg(bg)))
        .padding(Padding::horizontal(1));
    if let Some(bg) = theme.panel_bg {
        block = block.style(Style::new().bg(bg));
    }
    if !title.is_empty() {
        block = block.title(Span::styled(
            format!(" {title} "),
            Style::new().fg(theme.accent).add_modifier(Modifier::BOLD),
        ));
    }
    if !hint.is_empty() {
        block = block.title_bottom(Line::styled(format!(" {hint} "), dim).right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    inner
}

/// A `w`x`h` rect centered in `outer`, clamped to fit.
pub(super) fn centered(outer: Rect, w: u16, h: u16) -> Rect {
    let (w, h) = (w.min(outer.width), h.min(outer.height));
    Rect {
        x: outer.x + (outer.width - w) / 2,
        y: outer.y + (outer.height - h) / 2,
        width: w,
        height: h,
    }
}

/// Where an overlay goes: `w`x`h` centered, or the whole screen once it
/// would cover 70% of the width or the height anyway.
fn overlay_rect(outer: Rect, w: u16, h: u16) -> Rect {
    let most = |part: u16, whole: u16| part as u32 * 10 >= whole as u32 * 7;
    if most(w, outer.width) || most(h, outer.height) { outer } else { centered(outer, w, h) }
}

/// Selection highlight style inside floating menus: themed `panel_sel` band
/// when available, falling back to `REVERSED`.
fn selected_row_style(theme: &UiTheme) -> Style {
    match theme.panel_sel {
        Some(sel) => Style::new().bg(sel).add_modifier(Modifier::BOLD),
        None => Style::new().add_modifier(Modifier::REVERSED),
    }
}

/// The notebook's kernel isn't installed, or `:kernel`: a filter field over
/// the ones that are (`App::on_key_kernel_pick` takes the keys).
pub(super) fn draw_kernels(frame: &mut Frame, pick: &crate::app::KernelPick, theme: &UiTheme) {
    const ROWS: usize = 10;
    let shown = pick.shown();
    // the window of ROWS matches that keeps the selection in view
    let first = pick.selected.saturating_sub(ROWS - 1);
    let mut lines = vec![Line::from(format!("› {}▏", pick.filter))];
    let sel_style = selected_row_style(theme);
    lines.extend(shown.iter().enumerate().skip(first).take(ROWS).map(|(i, k)| {
        let line = Line::from(format!("  {k}"));
        if i == pick.selected { line.style(sel_style) } else { line }
    }));
    if shown.is_empty() {
        lines.push(Line::styled("  no match", Style::new().fg(theme.muted)));
    }
    let title = &pick.title;
    let width = lines.iter().map(Line::width).max().unwrap_or(0).max(title.chars().count() + 2) + 6;
    let area = centered(frame.area(), width as u16, lines.len() as u16 + 2);
    let esc = if pick.switch { "Esc cancels" } else { "Esc none" };
    let hint = format!("type to filter · ↑↓ · Enter starts · {esc}");
    let inner = modal(frame, area, title, &hint, theme);
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Kernel `input()`: a centered modal prompt (all keys already route to it).
pub(super) fn draw_stdin(frame: &mut Frame, req: &crate::app::StdinReq, theme: &UiTheme) {
    let area = frame.area();
    let width = area.width.saturating_sub(6).clamp(26, 72);
    let title = match req.prompt.trim() {
        "" => "input()",
        p => p,
    };
    let inner =
        modal(frame, centered(area, width, 3), title, "Enter sends · Esc sends empty", theme);
    let shown: String =
        if req.password { "•".repeat(req.buf.chars().count()) } else { req.buf.clone() };
    // keep the tail (and the cursor) inside the box when the input outgrows it
    let skip = shown.chars().count().saturating_sub((inner.width as usize).saturating_sub(1));
    let tail: String = shown.chars().skip(skip).collect();
    frame.set_cursor_position((inner.x + tail.chars().count() as u16, inner.y));
    frame.render_widget(Paragraph::new(tail), inner);
}

/// One log entry as rows `width` columns wide: time (right-aligned to
/// `secs_w` columns), level and target, then the message, wrapped rows
/// hanging under its start (`nowrap`: one row).
pub(super) fn log_rows(
    e: &crate::log::Entry,
    secs_w: usize,
    width: usize,
    nowrap: bool,
) -> Vec<Line<'static>> {
    let level = match e.level {
        log::Level::Error => Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        log::Level::Warn => {
            Style::new().fg(Color::Rgb(0x9e, 0xad, 0xbc)).add_modifier(Modifier::DIM)
        }
        _ => Style::new().fg(Color::Green),
    };
    let mut head = vec![
        Span::styled(format!("{:>secs_w$.2}s ", e.secs), Style::new().fg(Color::DarkGray)),
        Span::styled(format!("{:<5} ", e.level), level),
        Span::styled(format!("{} ", e.target), Style::new().fg(Color::Blue)),
    ];
    let mut body = vec![Span::raw(e.msg.clone())];
    let mut hang: usize = head.iter().map(Span::width).sum();
    // a panel too narrow to hang in wraps the whole line instead
    if !nowrap && hang * 2 > width {
        body.splice(0..0, head.drain(..));
        hang = 0;
    }
    let room = if nowrap { 0 } else { width - hang };
    let rows = wrap_lines(&[Line::from(body)], room as u16).rows;
    rows.into_iter()
        .enumerate()
        .map(|(i, row)| {
            let mut spans = if i == 0 { head.clone() } else { vec![Span::raw(" ".repeat(hang))] };
            spans.extend(row.spans);
            Line::from(spans)
        })
        .collect()
}

/// `L`: the in-memory log (status messages, kernel lifecycle, warnings from
/// dependencies), newest at the bottom. Long messages wrap, hanging under
/// their first row; `w` unwraps them to scroll sideways instead. The scroll
/// positions are clamped here.
pub(super) fn draw_logs(frame: &mut Frame, logs: &mut crate::app::Logs, theme: &UiTheme) {
    let area = frame.area();
    let panel = overlay_rect(
        area,
        area.width.saturating_sub(4).clamp(40, 140),
        area.height.saturating_sub(2),
    );
    let rows = panel.height.saturating_sub(2) as usize;
    let width = panel.width.saturating_sub(4) as usize; // less borders + padding
    let nowrap = logs.nowrap;
    // ponytail: lays out the whole ring (≤ 2000 entries) per frame while the
    // overlay is open; cache it if that ever shows up in a profile
    let mut lines: Vec<Line> = crate::log::with_entries(|entries| {
        // times only grow: the newest is the widest
        let secs_w = entries.back().map_or(0, |e| format!("{:.2}", e.secs).len());
        entries.iter().flat_map(|e| log_rows(e, secs_w, width, nowrap)).collect()
    });
    logs.up = logs.up.min(lines.len().saturating_sub(rows));
    let widest = lines.iter().map(Line::width).max().unwrap_or(0);
    logs.x = if nowrap { logs.x.min(widest.saturating_sub(width)) } else { 0 };
    lines.truncate(lines.len() - logs.up);
    lines.drain(..lines.len().saturating_sub(rows));
    let title =
        if logs.up == 0 { "logs".to_string() } else { format!("logs · {} newer below", logs.up) };
    let hint = if nowrap {
        "h/j/k/l PgUp/PgDn g/G scroll · w wraps · any other key closes"
    } else {
        "j/k PgUp/PgDn g/G scroll · w unwraps · any other key closes"
    };
    let inner = modal(frame, panel, &title, hint, theme);
    if lines.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::styled("(empty)", Style::new().fg(theme.muted))),
            inner,
        );
    } else {
        frame.render_widget(Paragraph::new(lines).scroll((0, logs.x as u16)), inner);
    }
}

/// Popup palette derived from the syntax theme's background: a panel a
/// step lighter (darker on light themes) and a brighter selection row.
pub struct Panel {
    bg: Color,
    sel: Color,
}

impl Rendered {
    pub fn panel_with_theme(&self, theme: &UiTheme) -> Panel {
        let mut p = self.panel();
        if let Some(bg) = theme.panel_bg {
            p.bg = bg;
        }
        if let Some(sel) = theme.panel_sel {
            p.sel = sel;
        }
        p
    }

    pub fn panel(&self) -> Panel {
        let base = self.theme.settings.background.map_or((0x2b, 0x30, 0x3b), |c| (c.r, c.g, c.b));
        let light = (base.0 as u32 * 299 + base.1 as u32 * 587 + base.2 as u32 * 114) / 1000 > 128;
        let target = if light { 0.0 } else { 255.0 };
        let mix = |t: f32| {
            let m = |c: u8| (c as f32 + (target - c as f32) * t) as u8;
            Color::Rgb(m(base.0), m(base.1), m(base.2))
        };
        Panel { bg: mix(0.08), sel: mix(0.20) }
    }
}

/// Completion popup height (rows); the app resolves this many at a time.
pub const COMPLETION_ROWS: usize = 12;

/// Completion kinds: (2-col icon, label, icon color).
fn kind_badge(kind: &str, theme: &UiTheme) -> (&'static str, &'static str, Color) {
    match kind {
        "function" | "method" => ("ƒ ", "Function", theme.markdown),
        "class" => ("◇ ", "Class", theme.raw),
        "module" => ("◈ ", "Module", theme.code),
        "keyword" => ("⌘ ", "Keyword", theme.border_visual),
        "property" => ("• ", "Property", theme.accent),
        "instance" | "statement" | "param" => ("𝑥 ", "Variable", theme.accent),
        // the live completer's generic kinds: blank until resolved (showing
        // "Variable" and flipping to "Function" a moment later would lie)
        "attribute" | "variable" => ("  ", "", theme.muted),
        "path" => ("/ ", "Path", theme.code),
        "magic" => ("% ", "Magic", theme.border_visual),
        "word" => ("Tt", "Text", theme.raw),
        "snippet" => ("<>", "Snippet", theme.error),
        _ => ("  ", "", theme.muted),
    }
}

fn push_highlighted_name<'a>(
    spans: &mut Vec<Span<'a>>,
    label: &str,
    fitted: &str,
    name_w: usize,
    query: &str,
    normal: Style,
    hot: Style,
) {
    let matched: Vec<usize> = if query.is_empty() {
        Vec::new()
    } else {
        crate::app::fuzzy_match(query, label).map_or_else(Vec::new, |(_, idxs)| idxs)
    };
    let truncated = fitted != label;
    let total_chars = fitted.chars().count();
    let mut run = String::new();
    let mut run_hot = false;
    for (idx, ch) in fitted.chars().enumerate() {
        let is_hot = !(truncated && idx + 1 == total_chars) && matched.binary_search(&idx).is_ok();
        if !run.is_empty() && is_hot != run_hot {
            spans.push(Span::styled(std::mem::take(&mut run), if run_hot { hot } else { normal }));
        }
        run_hot = is_hot;
        run.push(ch);
    }
    if !run.is_empty() {
        spans.push(Span::styled(run, if run_hot { hot } else { normal }));
    }
    let pad = name_w.saturating_sub(fitted.width());
    if pad > 0 {
        spans.push(Span::styled(" ".repeat(pad), normal));
    }
}

/// Keep `sel` inside a `shown`-row window starting at `top`, moving the
/// window only when the selection leaves it (no jumping on every step).
pub fn scroll_window(top: usize, sel: usize, shown: usize, len: usize) -> usize {
    let top = if sel < top {
        sel
    } else if sel >= top + shown {
        sel + 1 - shown
    } else {
        top
    };
    top.min(len.saturating_sub(shown))
}

/// `s` cut to `w` display columns, with `…` when shortened.
pub(super) fn fit(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if used + cw + 1 > w {
            break;
        }
        out.push(c);
        used += cw;
    }
    out.push('…');
    out
}

/// Signature help popup: one row under the cursor line (above it when
/// `above`, or when there is no room below), its text starting `back`
/// columns left of the cursor (at the callee), the parameter being typed
/// highlighted. Too wide for the body: it scrolls to keep that parameter in
/// view.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_signature(
    frame: &mut Frame,
    sig: &crate::app::SigHelp,
    (cx, cy): (u16, u16),
    back: u16,
    above: bool,
    body: Rect,
    panel: &Panel,
    theme: &UiTheme,
) {
    let bottom = body.y + body.height;
    let y = if (above || cy + 1 >= bottom) && cy > body.y {
        cy - 1
    } else if cy + 1 < bottom {
        cy + 1
    } else {
        return;
    };
    let text = &sig.text;
    let active = sig.active();
    // horizontal window: whole text if it fits, else ending just after the
    // active parameter (or at the start when none is active)
    let room = body.width.saturating_sub(2) as usize;
    let mut skip = 0; // bytes cut from the left
    if text.width() > room {
        let need_end = active.as_ref().map_or(0, |r| r.end);
        while text[skip..need_end.max(skip)].width() + 1 > room {
            skip += text[skip..].chars().next().map_or(1, char::len_utf8);
        }
    }
    let base = Style::new().bg(panel.bg).fg(theme.muted);
    let hot = Style::new()
        .bg(panel.bg)
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
    let mut spans = vec![Span::styled(if skip > 0 { "…" } else { " " }, base)];
    let mut push = |range: std::ops::Range<usize>, style: Style| {
        let (a, b) = (range.start.max(skip), range.end.max(skip));
        if a < b {
            spans.push(Span::styled(text[a..b].to_string(), style));
        }
    };
    match active {
        Some(r) => {
            push(0..r.start, base);
            push(r.clone(), hot);
            push(r.end..text.len(), base);
        }
        None => push(0..text.len(), base),
    }
    spans.push(Span::styled(" ", base));
    let line = Line::from(spans);
    let width = (line.width() as u16).min(body.width);
    let x = cx.saturating_sub(back + 1).max(body.x).min(body.x + body.width - width);
    let area = Rect { x, y, width, height: 1 };
    frame.render_widget(ratatui::widgets::Clear, area);
    frame.render_widget(Paragraph::new(line), area);
}

/// Completion popup (nvim-cmp style): a bordered panel under the cursor
/// (above it when there's no room), text column aligned with the token
/// being completed, fuzzy-match highlights, kind icons, detail, and scrollbar.
pub(super) fn draw_completion(
    frame: &mut Frame,
    c: &mut crate::app::Completion,
    (cx, cy): (u16, u16),
    typed_query: &str,
    body: Rect,
    panel: &Panel,
    theme: &UiTheme,
) {
    use ratatui::widgets::{Block, BorderType, Clear, Padding};

    const MAX_NAME: usize = 36;
    let typed_w = typed_query.width() as u16;
    let below = (body.y + body.height).saturating_sub(cy + 1) as usize;
    let above = cy.saturating_sub(body.y) as usize;
    let want = c.items.len().min(COMPLETION_ROWS) + 2;
    let put_below = below >= want || below >= above;
    let room = (if put_below { below } else { above }).saturating_sub(2);
    let shown = c.items.len().min(COMPLETION_ROWS).min(room);
    if shown == 0 {
        return;
    }
    c.top = scroll_window(c.top, c.sel, shown, c.items.len());
    let scrollbar = c.items.len() > shown;
    // column widths over all items (stable while scrolling)
    let name_w = c.items.iter().map(|i| i.label().width()).max().unwrap_or(0).min(MAX_NAME);
    let kind_w = c.items.iter().map(|i| kind_badge(&i.kind, theme).1.len()).max().unwrap_or(0);
    let kind_col_w = if kind_w > 0 { 2 + 3 + kind_w } else { 0 };
    let detail_w = c.items.iter().map(|i| i.detail.width()).max().unwrap_or(0).min(44);
    let detail_gap = if detail_w > 0 { 2 } else { 0 };
    // 4 = border (2) + horizontal padding (2); 2 = leading/trailing row pad
    let fixed = 4 + 2 + name_w + kind_col_w + detail_gap;
    let width = (fixed + detail_w).min(body.width as usize) as u16;
    let height = shown as u16 + 2;
    let detail_room = (width as usize).saturating_sub(fixed);
    let x =
        cx.saturating_sub(typed_w + 3).max(body.x).min(body.x + body.width.saturating_sub(width));
    let y = if put_below { cy + 1 } else { cy.saturating_sub(height) };
    let area = Rect { x, y, width, height };
    let block = Block::bordered()
        .border_type(BorderType::Plain)
        .border_style(Style::new().fg(theme.border).bg(panel.bg))
        .style(Style::new().bg(panel.bg))
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    let thumb = if scrollbar {
        let len = ((shown * shown) / c.items.len()).max(1);
        let pos = (c.top * shown) / c.items.len();
        pos.min(shown - len)..pos.min(shown - len) + len
    } else {
        0..0
    };
    let lines: Vec<Line> = (0..shown)
        .map(|row| {
            let i = c.top + row;
            let item = &c.items[i];
            let selected = i == c.sel;
            let bg = if selected { panel.sel } else { panel.bg };
            let base = Style::new().bg(bg);
            let normal_name = if selected { base.add_modifier(Modifier::BOLD) } else { base };
            let hot_name = base.fg(theme.accent).add_modifier(Modifier::BOLD);
            let (icon, kind, kind_color) = kind_badge(&item.kind, theme);
            let name = fit(item.label(), name_w);
            let mut spans = vec![Span::styled(" ", base)];
            push_highlighted_name(
                &mut spans,
                item.label(),
                &name,
                name_w,
                typed_query,
                normal_name,
                hot_name,
            );
            if kind_w > 0 {
                spans.push(Span::styled("  ", base));
                if kind.is_empty() {
                    spans.push(Span::styled(" ".repeat(3 + kind_w), base));
                } else {
                    spans.push(Span::styled(format!("{icon} "), base.fg(kind_color)));
                    spans.push(Span::styled(
                        format!("{kind:<kind_w$}"),
                        if selected { base.add_modifier(Modifier::BOLD) } else { base },
                    ));
                }
            }
            if detail_w > 0 {
                let d = fit(&item.detail, detail_room);
                spans.push(Span::styled(
                    format!("  {d:<detail_room$}"),
                    if selected { base } else { base.fg(theme.muted) },
                ));
            }
            spans.push(Span::styled(" ", base));
            Line::from(spans)
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
    if scrollbar {
        // Draw a slim scroll thumb directly on the right border edge instead of a bulky inner block.
        let right_x = area.x + area.width - 1;
        let buf = frame.buffer_mut();
        for row in thumb {
            if let Some(cell) = buf.cell_mut((right_x, inner.y + row as u16)) {
                cell.set_symbol("┃").set_style(Style::new().fg(theme.border_active).bg(panel.bg));
            }
        }
    }
}

/// IPython's inspect text regrouped for reading: the signature first, then
/// the docstring(s), then the remaining fields (`Type`, `File`, ...) dimmed;
/// fields without a value are dropped. A field starts at a colored
/// `Label:` (which is what tells it from a docstring line like `Note:`), so
/// text from other kernels passes through unchanged.
pub(super) fn docs_layout(text: Text<'static>) -> Text<'static> {
    let mut head: Vec<Line> = Vec::new();
    let mut fields: Vec<(Span, Vec<Line>)> = Vec::new();
    for mut line in text.lines {
        let is_label = line.spans.first().is_some_and(|s| {
            s.style.fg.is_some_and(|c| c != Color::Reset)
                && s.content.starts_with(|c: char| c.is_ascii_uppercase())
                && s.content.trim_end().ends_with(':')
        });
        if is_label {
            let label = line.spans.remove(0);
            // the value may start on the label's line, after padding
            while let Some(first) = line.spans.first_mut() {
                let rest = first.content.trim_start();
                if !rest.is_empty() {
                    first.content = rest.to_string().into();
                    break;
                }
                line.spans.remove(0);
            }
            fields.push((label, if line.spans.is_empty() { Vec::new() } else { vec![line] }));
        } else {
            match fields.last_mut() {
                Some((_, body)) => body.push(line),
                None => head.push(line),
            }
        }
    }
    let dim = Style::new().fg(Color::DarkGray);
    let (mut signature, mut docs, mut meta) = (Vec::new(), Vec::new(), Vec::new());
    for (label, mut body) in fields {
        while body.last().is_some_and(|l| l.to_string().trim().is_empty()) {
            body.pop();
        }
        if body.is_empty() {
            continue;
        }
        let name = label.content.trim_end().to_string();
        if name.ends_with("ignature:") && signature.is_empty() {
            signature = body;
        } else if name.ends_with("ocstring:") || name == "Source:" {
            if name != "Docstring:" {
                body.insert(0, Line::from(label));
            }
            docs.push(body);
        } else {
            meta.push((name, body));
        }
    }
    let pad = meta.iter().map(|(name, _)| name.chars().count()).max().unwrap_or(0);
    let meta: Vec<Line> = meta
        .into_iter()
        .flat_map(|(name, mut body)| {
            body[0].spans.insert(0, Span::raw(format!("{name:<pad$} ")));
            body
        })
        .map(|mut line| {
            line.spans.iter_mut().for_each(|s| s.style = dim);
            line
        })
        .collect();
    let mut lines: Vec<Line> = Vec::new();
    for block in [head, signature].into_iter().chain(docs).chain([meta]) {
        if !block.is_empty() {
            if !lines.is_empty() {
                lines.push(Line::default());
            }
            lines.extend(block);
        }
    }
    Text::from(lines)
}

/// Shift+Tab docs: scrollable text (see `docs_layout`), wrapped, in a panel
/// only as large as its content (see `overlay_rect`); `top` clamped here.
pub(super) fn draw_pager(frame: &mut Frame, pager: &mut crate::app::Pager, theme: &UiTheme) {
    const SCROLL_HINT: &str = "j/k PgUp/PgDn g/G scroll · any other key closes";
    let area = frame.area();
    // the widest panel, less borders + padding
    let max = (area.width.saturating_sub(4).min(110) as usize).saturating_sub(4);
    let text = pager.text.into_text().unwrap_or_else(|_| Text::raw(pager.text.clone()));
    let lines = wrap_lines(&docs_layout(text).lines, max as u16).rows;
    let total = lines.len();
    let rows = total.min(area.height.saturating_sub(2) as usize);
    pager.top = pager.top.min(total - rows);
    let (title, hint) = if total > rows {
        let (from, to) = (pager.top + 1, pager.top + rows);
        (format!("{} · {from}–{to} of {total}", pager.title), SCROLL_HINT)
    } else {
        (pager.title.clone(), "any key closes")
    };
    // the frame's own labels must fit too
    let content = lines.iter().map(Line::width).max().unwrap_or(0);
    let labels = title.chars().count().max(hint.chars().count());
    let panel = overlay_rect(area, (content.max(labels).min(max) + 4) as u16, rows as u16 + 2);
    let inner = modal(frame, panel, &title, hint, theme);
    let lines: Vec<Line> = lines.into_iter().skip(pager.top).take(rows).collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

/// `D`: debug facts about the selected cell (already on the clipboard).
pub(super) fn draw_debug(frame: &mut Frame, text: &str, theme: &UiTheme) {
    let lines: Vec<Line> = text
        .lines()
        .map(|l| match l.split_once(": ") {
            Some((k, v)) if !k.contains(' ') => Line::from(vec![
                Span::styled(format!("{k}: "), Style::new().fg(theme.mark)),
                Span::raw(v.to_string()),
            ]),
            _ => Line::raw(l.to_string()),
        })
        .collect();
    let width = lines.iter().map(Line::width).max().unwrap_or(0) as u16 + 4;
    let panel = overlay_rect(frame.area(), width.max(40), lines.len() as u16 + 2);
    let inner = modal(frame, panel, "debug · copied to clipboard", "any key closes", theme);
    frame.render_widget(Paragraph::new(lines), inner);
}

/// `O`: compact output action menu for the selected cell.
pub(super) fn draw_output_menu(
    frame: &mut Frame,
    menu: &crate::app::OutputMenu,
    running: Option<bool>,
    spin: &str,
    theme: &UiTheme,
) {
    let toggle_label =
        if menu.collapsed { "Expand inline output" } else { "Collapse inline output" };
    let items: [(&str, &str, bool); 8] = [
        ("v", "View output fullscreen", true),
        ("o", toggle_label, menu.out_lines > 0),
        ("Y", "Copy output text", menu.out_lines > 0),
        ("c", "Clear cell output", menu.out_lines > 0 || menu.has_image),
        ("p", "View image popup", menu.has_image || running.is_some()),
        ("z", "Zoom image fullscreen", menu.has_image),
        ("s", "Save output to file", menu.out_lines > 0),
        ("i", "Save image to temp file", menu.has_image),
    ];
    let key_style = Style::new().fg(theme.mark).add_modifier(Modifier::BOLD);
    let dim = Style::new().fg(theme.muted);
    let mut lines: Vec<Line> = Vec::with_capacity(items.len() + 1);
    if let Some(started) = running {
        let state = if started { "running output" } else { "queued" };
        lines.push(Line::styled(
            format!(" {spin} {state}…"),
            Style::new().fg(theme.kernel_busy).add_modifier(Modifier::BOLD),
        ));
    }
    lines.extend(items.iter().enumerate().map(|(i, (k, label, enabled))| {
        let mut line = if *enabled {
            Line::from(vec![
                Span::styled(format!(" {k}  "), key_style),
                Span::raw((*label).to_string()),
            ])
        } else {
            Line::from(vec![
                Span::styled(format!(" {k}  "), dim),
                Span::styled((*label).to_string(), dim),
            ])
        };
        if i == menu.selected {
            line = line.style(selected_row_style(theme));
        }
        line
    }));
    let title = match running {
        Some(true) => format!("output menu · {spin} running · {} lines", menu.out_lines),
        Some(false) => format!("output menu · {spin} queued · {} lines", menu.out_lines),
        None => format!("output menu · {} lines", menu.out_lines),
    };
    let hint = "j/k · Enter or shortcut · Esc closes";
    let width = lines
        .iter()
        .map(Line::width)
        .max()
        .unwrap_or(0)
        .max(title.chars().count())
        .max(hint.chars().count())
        + 4;
    let area = centered(frame.area(), width as u16, lines.len() as u16 + 2);
    let inner = modal(frame, area, &title, hint, theme);
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Floating modal image viewer (`zp` / `zi` in popup mode / `O` -> `p`).
pub(super) fn draw_image_popup(
    frame: &mut Frame,
    popup: &mut crate::app::ImagePopup,
    running: Option<bool>,
    spin: &str,
    rendered: &Rendered,
    theme: &UiTheme,
) {
    use ratatui_image::sliced::{SignedPosition, SlicedImage};
    let area = frame.area();
    let w =
        ((area.width as u32 * 85) / 100).max(40).min(area.width.saturating_sub(2) as u32) as u16;
    let h =
        ((area.height as u32 * 85) / 100).max(12).min(area.height.saturating_sub(2) as u32) as u16;
    let panel = centered(area, w, h);

    if popup.images.is_empty() {
        let title = if running.is_some() {
            format!("image preview · cell {} · {spin} loading", popup.cell + 1)
        } else {
            format!("image preview · cell {}", popup.cell + 1)
        };
        let inner = modal(frame, panel, &title, "Esc/q closes", theme);
        if inner.width > 0 && inner.height > 0 {
            let msg = if running.is_some() {
                format!("{spin} Waiting for image output…")
            } else {
                "(no image output)".into()
            };
            let y = inner.y + inner.height / 2;
            frame.render_widget(
                Paragraph::new(Line::styled(msg, Style::new().fg(theme.muted))).centered(),
                Rect { x: inner.x, y, width: inner.width, height: 1 },
            );
        }
        return;
    }

    let idx = popup.selected.min(popup.images.len() - 1);
    popup.selected = idx;
    let count = popup.images.len();
    let item = &mut popup.images[idx];
    let (pw, ph) = (item.img.width(), item.img.height());
    let run_tag = match running {
        Some(true) => format!(" · {spin} updating"),
        Some(false) => format!(" · {spin} queued"),
        None => String::new(),
    };
    let title = if count > 1 {
        format!(
            "image [{}/{count}] · cell {} · {} · {pw}x{ph}{run_tag}",
            item.index,
            popup.cell + 1,
            item.mime
        )
    } else {
        format!(
            "image [{}] · cell {} · {} · {pw}x{ph}{run_tag}",
            item.index,
            popup.cell + 1,
            item.mime
        )
    };
    let hint = if count > 1 {
        "←/→ j/k switch · 1–9 jump · z fullscreen · s save · Esc/q closes"
    } else {
        "z fullscreen · s save · Esc/q closes"
    };
    let inner = modal(frame, panel, &title, hint, theme);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let needs_fit =
        item.cached.as_ref().is_none_or(|(cw, ch, _)| *cw != inner.width || *ch != inner.height);
    if needs_fit {
        item.cached =
            rendered.fit_protocol(&item.img, inner).map(|proto| (inner.width, inner.height, proto));
    }
    if let Some((_, _, proto)) = &item.cached {
        let size = proto.size();
        let pos = SignedPosition {
            x: (inner.width.saturating_sub(size.width) / 2) as i16,
            y: (inner.height.saturating_sub(size.height) / 2) as i16,
        };
        frame.render_widget(SlicedImage::new(proto, pos), inner);
    } else {
        frame.render_widget(
            Paragraph::new(Line::styled(
                "(terminal graphics unavailable)",
                Style::new().fg(theme.muted),
            )),
            inner,
        );
    }
}

/// `O` -> `v`: fullscreen scrollable/searchable output inspector.
pub(super) fn draw_output_view(
    frame: &mut Frame,
    view: &mut crate::app::OutputView,
    cell_idx: usize,
    block: &super::block::CellBlock,
    theme: &UiTheme,
) {
    let area = frame.area();
    let panel = overlay_rect(
        area,
        area.width.saturating_sub(2).max(40),
        area.height.saturating_sub(2).max(10),
    );
    let rows = panel.height.saturating_sub(2) as usize;
    let width = panel.width.saturating_sub(4) as usize;
    let out_raw = &block.lines[block.src_lines..];
    let needle = view.filter.to_lowercase();
    let mut lines: Vec<Line<'static>> =
        if view.wrap { wrap_lines(out_raw, width.max(1) as u16).rows } else { out_raw.to_vec() };
    if !needle.is_empty() {
        lines.retain(|l| {
            let s: String = l.spans.iter().map(|sp| sp.content.as_ref()).collect();
            s.to_lowercase().contains(&needle)
        });
    }
    let total = lines.len();
    view.top = view.top.min(total.saturating_sub(rows));
    let widest = lines.iter().map(Line::width).max().unwrap_or(0);
    view.x = if view.wrap { 0 } else { view.x.min(widest.saturating_sub(width)) };

    let wrap_tag = if view.wrap { "wrap" } else { "nowrap" };
    let filter_tag = match (view.typing, view.filter.is_empty()) {
        (true, _) => format!(" · /{}▏", view.filter),
        (false, false) => format!(" · /{}", view.filter),
        (false, true) => String::new(),
    };
    let title = if total > rows {
        format!(
            "output · cell {} · {}–{} of {total} · {wrap_tag}{filter_tag}",
            cell_idx + 1,
            view.top + 1,
            (view.top + rows).min(total)
        )
    } else {
        format!("output · cell {} · {total} lines · {wrap_tag}{filter_tag}", cell_idx + 1)
    };
    let hint = if view.typing {
        "Enter keeps · Esc clears"
    } else if view.wrap {
        "j/k PgUp/PgDn g/G scroll · / filter · w nowrap · Y copy · q closes"
    } else {
        "h/j/k/l scroll · / filter · w wrap · Y copy · q closes"
    };
    let inner = modal(frame, panel, &title, hint, theme);
    if lines.is_empty() {
        let empty = if view.filter.is_empty() { "(no text output)" } else { "(no matching lines)" };
        frame.render_widget(
            Paragraph::new(Line::styled(empty, Style::new().fg(theme.muted))),
            inner,
        );
    } else {
        let shown: Vec<Line<'static>> = lines.into_iter().skip(view.top).take(rows).collect();
        frame.render_widget(Paragraph::new(shown).scroll((0, view.x as u16)), inner);
    }
}

/// Help sections: (heading, [(keys, what)]). Keys are space-separated chords.
pub const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Navigate",
        &[
            ("j k", "next / previous cell (counts: 3j)"),
            ("gg G", "first / last cell (also Home End)"),
            ("Ctrl+f Ctrl+b", "page down / up (also PgDn PgUp)"),
            ("Ctrl+d Ctrl+u", "half a page down / up"),
            ("Ctrl+o Ctrl+i", "jump back / forward (also Tab)"),
            ("5G", "go to cell 5"),
            ("zt zz zb", "scroll: cell at top / middle / bottom"),
            ("ma 'a", "mark cell as a / jump to mark a"),
            ("/ n N", "search sources / next / previous"),
        ],
    ),
    (
        "Edit",
        &[
            ("Enter", "edit cell"),
            ("i A", "edit in insert mode / at the end"),
            ("Esc", "leave the editor (normal mode)"),
            ("Ctrl+g", "edit cell in $EDITOR"),
            ("t", "cycle code → markdown → latex"),
            ("gl", "toggle code cell line numbers"),
            ("f F", "format cell / all code cells"),
        ],
    ),
    (
        "Inside the editor",
        &[
            ("Ctrl+Space", "complete (auto `.`, `(`, `,`, `=`)"),
            ("Shift+Tab", "docs for the name under the cursor"),
            ("Tab Shift+Tab", "completion: next / prev (also ↓ ↑)"),
            ("Enter", "completion: accept"),
            ("Ctrl+k", "split the cell at the cursor"),
        ],
    ),
    (
        "Builtin editor (with Neovim: Neovim's keys)",
        &[
            ("h j k l w b e", "move (also 0 $ ^ gg G)"),
            ("i a I A o O", "insert"),
            ("x D dd yy p P", "delete / yank / put"),
            ("u Ctrl+r", "undo / redo"),
        ],
    ),
    (
        "Run",
        &[
            ("Shift+Enter r", "run + advance (or <leader>r)"),
            ("Space×2 Ctrl+Ent", "run in place (<leader><leader>)"),
            ("X", "run all (<leader>kx, follows)"),
            ("< >", "run all above / this and below"),
            ("Ctrl+c", "interrupt kernel"),
            ("R", "restart kernel (asks · a: + run all)"),
        ],
    ),
    (
        "Cells",
        &[
            ("a b", "new cell after / before"),
            ("dd yy p P", "delete / copy / paste below, above"),
            ("M", "merge with the cell below"),
            ("V", "select cells (j k gg G extend)"),
            ("V: d y J K", "delete / copy / move selection"),
            ("V: r c f M", "run / clear / format / merge it"),
            ("J K", "move down / up"),
            ("u Ctrl+r", "undo / redo cell operation"),
        ],
    ),
    (
        "Outputs",
        &[
            ("O", "output menu (<leader>oo)"),
            ("o", "hide / show output"),
            ("Y", "copy output text to the clipboard"),
            ("c C", "clear output / all outputs"),
            ("[ ]", "scroll long output"),
            ("zi zp", "zoom / popup (<leader>o)"),
            ("gi gp", "images / popup (<leader>u)"),
            ("Z", "toggle native-size images"),
            ("zf zl", "fullscreen / layout (<leader>u)"),
        ],
    ),
    (
        "File & app",
        &[
            ("w W", "save / force save"),
            ("S", "save as"),
            ("q", "quit"),
            (":", "command line (:theme :hint)"),
            ("L", "view logs"),
            ("D", "debug info (<leader> +groups)"),
            ("?", "this help (/ filters it)"),
        ],
    ),
    (
        "Commands",
        &[
            (":w :w!", "save / even if changed on disk"),
            (":w\u{a0}file", "save as (:w! file overwrites)"),
            (":q :q!", "in a cell: leave it / discard edit"),
            (":q :q! :qa", "notebook: quit / without saving"),
            (":wq :x", "save, then leave the cell or quit"),
            (":5", "go to cell 5"),
            (":kernel\u{a0}[name]", "switch kernel: by name, or pick one"),
            (":rows\u{a0}[n]", "show n output rows / the config's"),
            ("Tab S-Tab", "complete the command or kernel name"),
            (":delm a :delm!", "delete mark a / all marks"),
        ],
    ),
    (
        "Mouse",
        &[
            ("click", "select · double-click edits"),
            ("wheel", "scroll view, or output under it"),
            ("Shift+drag", "native text selection"),
        ],
    ),
];

/// Width of the key column: the longest chord list.
const HELP_KEY_W: usize = 17;

fn help_section(title: &str, rows: &[(&str, &str)], theme: &UiTheme) -> Vec<Line<'static>> {
    let key = Style::new().fg(theme.mark).add_modifier(Modifier::BOLD);
    let sep = Style::new().fg(theme.muted);
    let mut lines = vec![Line::styled(
        title.to_string(),
        Style::new().fg(theme.markdown).add_modifier(Modifier::BOLD),
    )];
    for (keys, what) in rows {
        // chords in the key color, the gaps between them dimmed
        let mut spans = vec![Span::raw("  ")];
        for (i, k) in keys.split(' ').enumerate() {
            if i > 0 {
                spans.push(Span::styled(" ", sep));
            }
            spans.push(Span::styled(k.to_string(), key));
        }
        spans.push(Span::raw(" ".repeat(HELP_KEY_W.saturating_sub(keys.chars().count()))));
        spans.push(Span::raw(what.to_string()));
        lines.push(Line::from(spans));
    }
    lines.push(Line::raw(""));
    lines
}

/// Index of the first section of the right column: where the two halves
/// balance by height.
fn help_split(sections: &[Vec<Line>]) -> usize {
    let total: usize = sections.iter().map(Vec::len).sum();
    let mut acc = 0;
    for (i, s) in sections.iter().enumerate() {
        if acc + s.len() / 2 >= total / 2 {
            return i;
        }
        acc += s.len();
    }
    sections.len()
}

/// `?`: the key reference. Two columns where they fit, one once the filter
/// leaves no more than a column's worth; scrolls when the screen is short.
/// The panel keeps the size of the unfiltered help.
pub(super) fn draw_help(frame: &mut Frame, help: &mut crate::app::Help, theme: &UiTheme) {
    let area = frame.area();
    let rows = area.height.saturating_sub(2) as usize;
    let needle = help.filter.to_lowercase();
    let all: Vec<Vec<Line>> = HELP.iter().map(|(t, r)| help_section(t, r, theme)).collect();
    // sections keep their heading, entries that don't match go
    let mut sections: Vec<Vec<Line>> = HELP
        .iter()
        .filter_map(|(title, entries)| {
            let hit = |s: &str| s.to_lowercase().contains(&needle);
            let entries: Vec<_> =
                entries.iter().copied().filter(|(k, w)| hit(k) || hit(w)).collect();
            (!entries.is_empty()).then(|| help_section(title, &entries, theme))
        })
        .collect();
    if sections.is_empty() {
        sections.push(vec![Line::styled("no match", Style::new().fg(theme.muted)), Line::raw("")]);
    }
    let col_w = all.iter().flatten().map(Line::width).max().unwrap_or(0) as u16;
    // height of the columns when `s` is split at `at` (less the trailing blank)
    let tall = |s: &[Vec<Line>], at: usize| {
        let (l, r) = s.split_at(at);
        let len = |c: &[Vec<Line>]| c.iter().map(Vec::len).sum::<usize>();
        len(l).max(len(r)).saturating_sub(1)
    };
    // the panel is sized for the whole help, so it stays put while filtering
    let fits_two = area.width >= 2 * col_w + 4 + 4;
    let full_w = if fits_two { 2 * col_w + 4 } else { col_w };
    let full_h = tall(&all, if fits_two { help_split(&all) } else { all.len() });
    let two = fits_two && tall(&sections, sections.len()) > full_h.min(rows);
    let split = if two { help_split(&sections) } else { sections.len() };
    let height = tall(&sections, split);
    help.top = help.top.min(height.saturating_sub(rows));
    let title = match (help.typing, help.filter.is_empty()) {
        (true, _) => format!("jOtter 🦦 keys · /{}▏", help.filter),
        (false, false) => format!("jOtter 🦦 keys · /{}", help.filter),
        (false, true) => "jOtter 🦦 keys".to_string(),
    };
    let hint = if help.typing {
        "Enter keeps · Esc clears"
    } else if height > rows {
        "j/k PgUp/PgDn g/G scroll · / filters · any other key closes"
    } else {
        "/ filters · any other key closes"
    };
    // the frame's own labels must fit too
    let labels = Line::raw(title.as_str()).width().max(hint.chars().count()) as u16 + 2;
    let panel = overlay_rect(area, full_w.max(labels) + 4, full_h.min(rows) as u16 + 2);
    let inner = modal(frame, panel, &title, hint, theme);
    let body = centered(inner, full_w, full_h as u16);
    let (left, right) = sections.split_at(split);
    let shown = |col: &[Vec<Line<'static>>]| -> Vec<Line<'static>> {
        col.iter().flatten().skip(help.top).take(rows).cloned().collect()
    };
    if two {
        let [l, _, r] = Layout::horizontal([
            Constraint::Length(col_w),
            Constraint::Length(4),
            Constraint::Length(col_w),
        ])
        .areas(body);
        frame.render_widget(Paragraph::new(shown(left)), l);
        frame.render_widget(Paragraph::new(shown(right)), r);
    } else {
        frame.render_widget(
            Paragraph::new(shown(left)),
            Rect { width: col_w.min(body.width), ..body },
        );
    }
}

/// Which-key style popup anchored to bottom-right or bottom-left of `body`
/// while a prefix key (`<leader>`, `g`, `z`, `d`, `y`, `m`, `'`, `` ` ``) is pending.
pub(super) fn draw_prefix_hint(
    frame: &mut Frame,
    app: &crate::app::App,
    body: Rect,
    theme: &UiTheme,
) {
    use crate::app::Prefix;
    use crate::config::{Config, PrefixHint};

    if app.prefix_hint == PrefixHint::Off {
        return;
    }
    let Some(prefix) = app.pending else {
        return;
    };

    let lbl = app.leader.map(Config::leader_label).unwrap_or_else(|| "leader".into());
    let (title, entries): (String, Vec<(String, String)>) = match prefix {
        Prefix::Leader => (
            format!("leader ({lbl})"),
            vec![
                (lbl, "run in place".into()),
                ("r".into(), "run + next".into()),
                ("e".into(), "edit cell".into()),
                ("/".into(), "search".into()),
                ("w".into(), "save".into()),
                ("q".into(), "quit".into()),
                ("?".into(), "help".into()),
                ("c".into(), "+cell".into()),
                ("k".into(), "+kernel / run".into()),
                ("o".into(), "+output".into()),
                ("u".into(), "+ui / toggle".into()),
                ("z".into(), "+view / zoom".into()),
                ("f".into(), "+file / app".into()),
            ],
        ),
        Prefix::LeaderSub('c') => (
            format!("leader ({lbl}) › c (+cell)"),
            vec![
                ("a".into(), "cell below".into()),
                ("b".into(), "cell above".into()),
                ("d".into(), "delete cell".into()),
                ("y".into(), "yank cell".into()),
                ("p".into(), "paste below".into()),
                ("P".into(), "paste above".into()),
                ("t".into(), "cycle type".into()),
                ("f".into(), "format cell".into()),
                ("F".into(), "format all".into()),
                ("m".into(), "merge below".into()),
                ("J".into(), "move down".into()),
                ("K".into(), "move up".into()),
            ],
        ),
        Prefix::LeaderSub('k') => (
            format!("leader ({lbl}) › k (+kernel)"),
            vec![
                ("r".into(), "run + next".into()),
                ("x".into(), "run all".into()),
                ("<".into(), "run above".into()),
                (">".into(), "run below".into()),
                ("R".into(), "restart kernel".into()),
                ("i".into(), "interrupt".into()),
                ("s".into(), "switch kernel".into()),
            ],
        ),
        Prefix::LeaderSub('o') => (
            format!("leader ({lbl}) › o (+output)"),
            vec![
                ("o".into(), "output menu".into()),
                ("v".into(), "output viewer".into()),
                ("h".into(), "hide / show".into()),
                ("c".into(), "clear output".into()),
                ("C".into(), "clear all out".into()),
                ("y".into(), "yank output".into()),
                ("p".into(), "image popup".into()),
                ("z".into(), "zoom image".into()),
                ("s".into(), "save image".into()),
            ],
        ),
        Prefix::LeaderSub('u') => (
            format!("leader ({lbl}) › u (+ui)"),
            vec![
                ("f".into(), "fullscreen cell".into()),
                ("l".into(), "fullscreen layout".into()),
                ("n".into(), "line numbers".into()),
                ("i".into(), "inline images".into()),
                ("p".into(), "image popup mode".into()),
                ("s".into(), "cell style".into()),
                ("b".into(), "border style".into()),
                ("h".into(), "prefix hint corner".into()),
            ],
        ),
        Prefix::LeaderSub('z') => (
            format!("leader ({lbl}) › z (+view)"),
            vec![
                ("t".into(), "scroll top".into()),
                ("z".into(), "center cell".into()),
                ("b".into(), "scroll bottom".into()),
                ("f".into(), "fullscreen cell".into()),
                ("l".into(), "fullscreen layout".into()),
                ("i".into(), "zoom / popup img".into()),
                ("p".into(), "image popup".into()),
                ("n".into(), "native image size".into()),
            ],
        ),
        Prefix::LeaderSub('f') => (
            format!("leader ({lbl}) › f (+file)"),
            vec![
                ("s".into(), "save".into()),
                ("w".into(), "force save".into()),
                ("a".into(), "save as".into()),
                ("l".into(), "view logs".into()),
                ("d".into(), "debug info".into()),
                ("c".into(), "command line".into()),
                ("q".into(), "quit".into()),
            ],
        ),
        Prefix::LeaderSub(_) => return,
        Prefix::Char('g') => (
            "prefix g".into(),
            vec![
                ("g".into(), "first / [N] cell".into()),
                ("l".into(), "line numbers".into()),
                ("i".into(), "inline images".into()),
                ("p".into(), "popup mode".into()),
            ],
        ),
        Prefix::Char('z') => (
            "prefix z".into(),
            vec![
                ("t".into(), "scroll top".into()),
                ("z".into(), "center cell".into()),
                ("b".into(), "scroll bottom".into()),
                ("f".into(), "fullscreen".into()),
                ("l".into(), "toggle layout".into()),
                ("i".into(), "zoom / popup img".into()),
                ("p".into(), "image popup".into()),
            ],
        ),
        Prefix::Char('d') => ("prefix d".into(), vec![("d".into(), "delete cell".into())]),
        Prefix::Char('y') => ("prefix y".into(), vec![("y".into(), "yank cell".into())]),
        Prefix::Char('m') => ("prefix m".into(), vec![("a-z".into(), "set mark".into())]),
        Prefix::Char(q @ ('\'' | '`')) => {
            let mut marks: Vec<(char, usize)> =
                app.marks.keys().filter_map(|&k| app.mark_cell(k).map(|idx| (k, idx))).collect();
            marks.sort_by_key(|(k, _)| *k);
            let entries = if marks.is_empty() {
                vec![("-".into(), "no marks set".into())]
            } else {
                marks
                    .into_iter()
                    .map(|(k, idx)| (k.to_string(), format!("cell {}", idx + 1)))
                    .collect()
            };
            (format!("prefix {q}"), entries)
        }
        Prefix::Char(_) => return,
    };

    if entries.is_empty() || body.width < 12 || body.height < 4 {
        return;
    }

    let key_style = Style::new().fg(theme.accent).add_modifier(Modifier::BOLD);
    let group_style = Style::new().fg(theme.markdown).add_modifier(Modifier::BOLD);
    let text_style = Style::new().fg(theme.status_fg.unwrap_or(theme.output));
    let desc_style_for = |d: &str| if d.starts_with('+') { group_style } else { text_style };
    let sep_style = Style::new().fg(theme.muted);

    let key_w = entries.iter().map(|(k, _)| k.width()).max().unwrap_or(1);
    let desc_w = entries.iter().map(|(_, d)| d.width()).max().unwrap_or(1);
    let cell_w = key_w + 2 + desc_w;

    // Use 2 columns for long lists (like <leader>) when there is room.
    let two_cols = entries.len() > 8 && body.width >= (cell_w * 2 + 7) as u16;
    let lines: Vec<Line<'static>> = if two_cols {
        let rows = entries.len().div_ceil(2);
        (0..rows)
            .map(|r| {
                let mut spans = Vec::new();
                let (lk, ld) = &entries[r];
                spans.push(Span::styled(format!("{lk:<key_w$}"), key_style));
                spans.push(Span::styled(format!("  {ld:<desc_w$}"), desc_style_for(ld)));
                if let Some((rk, rd)) = entries.get(r + rows) {
                    spans.push(Span::styled(" │ ", sep_style));
                    spans.push(Span::styled(format!("{rk:<key_w$}"), key_style));
                    spans.push(Span::styled(format!("  {rd}"), desc_style_for(rd)));
                }
                Line::from(spans)
            })
            .collect()
    } else {
        entries
            .iter()
            .map(|(k, d)| {
                Line::from(vec![
                    Span::styled(format!("{k:<key_w$}"), key_style),
                    Span::styled(format!("  {d}"), desc_style_for(d)),
                ])
            })
            .collect()
    };

    let hint = "Esc";
    let content_w = lines.iter().map(Line::width).max().unwrap_or(0);
    let chrome_w = title.width().max(hint.len()) + 2;
    let w = (content_w.max(chrome_w) as u16 + 4).min(body.width);
    let h = (lines.len() as u16 + 2).min(body.height);
    let margin = u16::from(body.width >= w + 2);
    let x = match app.prefix_hint {
        PrefixHint::BottomRight => body.x + body.width.saturating_sub(w + margin),
        PrefixHint::BottomLeft => body.x + margin,
        PrefixHint::Off => return,
    };
    let y = body.y + body.height.saturating_sub(h);
    let area = Rect { x, y, width: w, height: h };
    let inner = modal(frame, area, &title, hint, theme);
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Top-right `nvim-notify`-style floating notification toast for `app.message`.
pub(super) fn draw_notify(
    frame: &mut Frame,
    msg: &str,
    timestamp: &str,
    body: Rect,
    _panel: &Panel,
    theme: &UiTheme,
) {
    use ratatui::widgets::{Block, BorderType, Clear, Padding};

    if msg.is_empty() || body.width < 24 || body.height < 6 {
        return;
    }
    let lower = msg.to_ascii_lowercase();
    let (icon, title, level) = if lower.contains("failed")
        || lower.contains("error")
        || lower.contains("lost")
        || lower.contains("not found")
        || lower.contains("unreadable")
        || lower.contains("invalid")
        || lower.contains("cannot")
    {
        (" ", "Error", theme.error)
    } else if lower.contains("warn")
        || lower.contains("ignored")
        || lower.contains("cancelled")
        || lower.contains("no ")
        || lower.contains("changed on disk")
        || lower.contains("discarded")
        || lower.contains("busy")
    {
        (" ", "Warning", theme.raw)
    } else {
        (" ", "Messages", theme.accent)
    };

    let head_left_w = icon.width() + title.width();
    let time_w = if timestamp.is_empty() { 0 } else { timestamp.width() + 2 };
    let max_content = body.width.saturating_sub(6).min(52) as usize;
    let wrap_w = max_content.max(16);
    let msg_lines: Vec<Line<'static>> = msg.lines().map(|l| Line::raw(l.to_string())).collect();
    let wrapped = wrap_lines(&msg_lines, wrap_w as u16);
    let body_rows: Vec<Line<'static>> = wrapped.rows.into_iter().take(6).collect();
    let msg_w = body_rows.iter().map(Line::width).max().unwrap_or(0);
    let inner_w = msg_w.max(head_left_w + time_w).min(max_content).max(head_left_w);
    let w = (inner_w as u16 + 4).min(body.width);
    // 2 borders + 1 header row + 1 divider row + body lines
    let h = (body_rows.len() as u16 + 4).min(body.height);
    if w < 12 || h < 5 {
        return;
    }
    let margin_x = u16::from(body.width >= w + 2);
    let offset_y = u16::from(body.height > h + 2);
    let area = Rect {
        x: body.x + body.width.saturating_sub(w + margin_x),
        y: body.y + offset_y,
        width: w,
        height: h,
    };
    let bg = crate::config::get()
        .ui
        .colors
        .panel_bg
        .as_deref()
        .and_then(super::theme::parse_color)
        .unwrap_or(Color::Reset);
    let fg = theme.output;
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme.border).bg(bg))
        .style(Style::new().bg(bg))
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);

    let pad = (inner.width as usize).saturating_sub(head_left_w + timestamp.width());
    let mut lines = Vec::with_capacity(body_rows.len() + 2);
    lines.push(Line::from(vec![
        Span::styled(
            format!("{icon}{title}"),
            Style::new().fg(level).bg(bg).add_modifier(Modifier::BOLD),
        ),
        Span::styled(" ".repeat(pad), Style::new().bg(bg)),
        Span::styled(timestamp.to_string(), Style::new().fg(theme.muted).bg(bg)),
    ]));
    lines
        .push(Line::styled("─".repeat(inner.width as usize), Style::new().fg(theme.border).bg(bg)));
    for line in body_rows {
        lines.push(line.style(Style::new().fg(fg).bg(bg)));
    }
    frame.render_widget(Paragraph::new(lines).style(Style::new().fg(fg).bg(bg)), inner);
}
