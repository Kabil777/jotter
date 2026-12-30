//! RFC-4180 CSV/TSV parsing, delimiter detection, and styled table rendering.
#![allow(dead_code)]

use std::cmp::Ordering;

use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Maximum display width of a single column in inline cell output.
const MAX_INLINE_COL_W: usize = 24;
/// Maximum data rows rendered in inline cell output (full table is in `OutputView`).
const MAX_INLINE_ROWS: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CsvDelimiter {
    #[default]
    Auto,
    Comma,
    Tab,
    Semicolon,
    Pipe,
}

impl CsvDelimiter {
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Comma,
            Self::Comma => Self::Tab,
            Self::Tab => Self::Semicolon,
            Self::Semicolon => Self::Pipe,
            Self::Pipe => Self::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Comma => ",",
            Self::Tab => "\\t",
            Self::Semicolon => ";",
            Self::Pipe => "|",
        }
    }

    pub fn fixed(self) -> Option<char> {
        match self {
            Self::Auto => None,
            Self::Comma => Some(','),
            Self::Tab => Some('\t'),
            Self::Semicolon => Some(';'),
            Self::Pipe => Some('|'),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortOrder {
    #[default]
    None,
    Asc,
    Desc,
}

impl SortOrder {
    pub fn next(self) -> Self {
        match self {
            Self::None => Self::Asc,
            Self::Asc => Self::Desc,
            Self::Desc => Self::None,
        }
    }

    pub fn indicator(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Asc => " ▲",
            Self::Desc => " ▼",
        }
    }
}

#[derive(Clone, Debug)]
pub struct CsvTable {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub delimiter: char,
}

impl CsvTable {
    pub fn ncols(&self) -> usize {
        self.headers.len()
    }

    pub fn nrows(&self) -> usize {
        self.rows.len()
    }
}

/// Detect the most likely delimiter from the first 10 non-empty lines.
pub fn detect_delimiter(text: &str) -> char {
    let sample: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).take(10).collect();
    if sample.is_empty() {
        return ',';
    }
    let candidates = [',', '\t', ';', '|'];
    let mut best = (',', 0isize);
    for &delim in &candidates {
        let counts: Vec<usize> = sample.iter().map(|l| parse_row_fields(l, delim).len()).collect();
        let first = counts[0];
        if first <= 1 {
            continue;
        }
        let consistent = counts.iter().filter(|&&c| c == first).count();
        // Prefer delimiters that split consistently into >1 columns.
        let score = (consistent as isize * 100) + first as isize;
        if score > best.1 {
            best = (delim, score);
        }
    }
    best.0
}

fn parse_row_fields(line: &str, delim: char) -> Vec<String> {
    parse_csv_records(line, delim).into_iter().next().unwrap_or_default()
}

/// Parse RFC-4180 CSV text into records, supporting quoted fields and `""` escapes.
pub fn parse_csv_records(text: &str, delim: char) -> Vec<Vec<String>> {
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else if c == '\r' {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                field.push(' ');
            } else if c == '\n' {
                field.push(' ');
            } else {
                field.push(c);
            }
        } else if c == '"' && field.is_empty() {
            in_quotes = true;
        } else if c == delim {
            row.push(std::mem::take(&mut field));
        } else if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut field));
            records.push(std::mem::take(&mut row));
        } else if c == '\n' {
            row.push(std::mem::take(&mut field));
            records.push(std::mem::take(&mut row));
        } else {
            field.push(c);
        }
    }

    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        records.push(row);
    }
    // Drop a single trailing empty record from trailing newline.
    if records.last().is_some_and(|r| r.len() == 1 && r[0].is_empty()) {
        records.pop();
    }
    records
}

/// Parse `text` into a normalized `CsvTable` with `delim` and optional header row.
pub fn parse_csv(text: &str, delim: CsvDelimiter, has_header: bool) -> Option<CsvTable> {
    let actual_delim = delim.fixed().unwrap_or_else(|| detect_delimiter(text));
    let mut records = parse_csv_records(text, actual_delim);
    if records.is_empty() {
        return None;
    }
    let ncols = records.iter().map(Vec::len).max().unwrap_or(0);
    if ncols == 0 {
        return None;
    }
    for r in &mut records {
        r.resize(ncols, String::new());
    }
    let (headers, rows) = if has_header {
        let h = records.remove(0);
        (h, records)
    } else {
        let h = (1..=ncols).map(|i| format!("col {i}")).collect();
        (h, records)
    };
    Some(CsvTable { headers, rows, delimiter: actual_delim })
}

pub fn is_null(s: &str) -> bool {
    let t = s.trim();
    t.is_empty()
        || matches!(
            t.to_ascii_lowercase().as_str(),
            "null" | "none" | "na" | "n/a" | "nan" | "<na>" | "nat"
        )
}

pub fn parse_number(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Truncate `s` to at most `max_w` display columns, appending `…` when clipped.
pub fn truncate_cell(s: &str, max_w: usize) -> String {
    let t = s.trim();
    if t.width() <= max_w {
        return t.to_string();
    }
    if max_w == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut w = 0usize;
    let target = max_w.saturating_sub(1);
    for ch in t.chars() {
        let cw = ch.width().unwrap_or(0);
        if w + cw > target {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

/// Format a cell value padded to `width`, right-aligned if numeric, left-aligned otherwise.
pub fn format_cell_padded(val: &str, width: usize, right_align: bool) -> String {
    let clipped = truncate_cell(val, width);
    let cw = clipped.width();
    let pad = width.saturating_sub(cw);
    if right_align {
        format!(" {}{} ", " ".repeat(pad), clipped)
    } else {
        format!(" {}{} ", clipped, " ".repeat(pad))
    }
}

/// Numeric-aware comparison for sorting CSV table columns (nulls sort last).
pub fn compare_cells(a: &str, b: &str) -> Ordering {
    match (is_null(a), is_null(b)) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    if let (Some(na), Some(nb)) = (parse_number(a), parse_number(b)) {
        return na.total_cmp(&nb);
    }
    a.trim().to_ascii_lowercase().cmp(&b.trim().to_ascii_lowercase()).then_with(|| a.cmp(b))
}

/// Style for a single CSV cell value based on its content and active `UiTheme`.
pub fn cell_value_style(val: &str, theme: &super::theme::UiTheme) -> Style {
    let trimmed = val.trim();
    if is_null(trimmed) {
        Style::new().fg(theme.muted).add_modifier(Modifier::ITALIC)
    } else if trimmed.eq_ignore_ascii_case("true") || trimmed.eq_ignore_ascii_case("false") {
        Style::new().fg(theme.markdown)
    } else if parse_number(trimmed).is_some() {
        Style::new().fg(theme.code)
    } else {
        Style::new().fg(theme.output)
    }
}

fn box_rule(widths: &[usize], left: &str, fill: &str, mid: &str, right: &str) -> String {
    let body = widths.iter().map(|w| fill.repeat(w + 2)).collect::<Vec<_>>().join(mid);
    format!("{left}{body}{right}")
}

/// Render CSV text as a Style-4 compact framed table with dashed row dividers.
pub(super) fn render_inline_table(
    text: &str,
    est: bool,
    theme: &super::theme::UiTheme,
) -> Vec<Line<'static>> {
    let Some(table) = parse_csv(text, CsvDelimiter::Auto, true) else {
        return text.lines().map(|l| Line::raw(l.to_string())).collect();
    };
    let ncols = table.ncols();
    let total_rows = table.nrows();
    let shown_rows = total_rows.min(MAX_INLINE_ROWS);

    let mut widths: Vec<usize> =
        table.headers.iter().map(|h| h.trim().width().clamp(1, MAX_INLINE_COL_W)).collect();
    for row in table.rows.iter().take(shown_rows) {
        for (j, cell) in row.iter().enumerate() {
            widths[j] = widths[j].max(cell.trim().width()).min(MAX_INLINE_COL_W);
        }
    }

    let frame_style = Style::new().fg(theme.border);
    let muted_style = Style::new().fg(theme.muted);
    let header_style = Style::new().fg(theme.accent).add_modifier(Modifier::BOLD);
    let mut out = Vec::with_capacity(shown_rows * 2 + 5);

    // Top border
    let top_rule = box_rule(&widths, "╭", "─", "┬", "╮");
    out.push(if est { Line::raw(top_rule) } else { Line::styled(top_rule, frame_style) });

    // Header row
    let mut h_spans = Vec::with_capacity(ncols * 2 + 2);
    h_spans.push(if est { Span::raw("│") } else { Span::styled("│", frame_style) });
    for (j, &w) in widths.iter().enumerate() {
        if j > 0 {
            h_spans.push(if est { Span::raw("│") } else { Span::styled("│", frame_style) });
        }
        let text = format_cell_padded(&table.headers[j], w, false);
        h_spans.push(if est { Span::raw(text) } else { Span::styled(text, header_style) });
    }
    h_spans.push(if est { Span::raw("│") } else { Span::styled("│", frame_style) });
    out.push(Line::from(h_spans));

    // Header separator
    let hdr_rule = box_rule(&widths, "├", "─", "┼", "┤");
    out.push(if est { Line::raw(hdr_rule) } else { Line::styled(hdr_rule, frame_style) });

    // Data rows with dashed row dividers
    let dash_rule = box_rule(&widths, "├", "╌", "┼", "┤");
    for (ri, row) in table.rows.iter().take(shown_rows).enumerate() {
        if ri > 0 {
            out.push(if est {
                Line::raw(dash_rule.clone())
            } else {
                Line::styled(dash_rule.clone(), frame_style)
            });
        }
        let mut spans = Vec::with_capacity(ncols * 2 + 2);
        spans.push(if est { Span::raw("│") } else { Span::styled("│", frame_style) });
        for (j, &w) in widths.iter().enumerate() {
            if j > 0 {
                spans.push(if est { Span::raw("│") } else { Span::styled("│", frame_style) });
            }
            let val = row.get(j).map(String::as_str).unwrap_or("");
            let is_num = parse_number(val).is_some();
            let text = format_cell_padded(val, w, is_num);
            spans.push(if est {
                Span::raw(text)
            } else {
                Span::styled(text, cell_value_style(val, theme))
            });
        }
        spans.push(if est { Span::raw("│") } else { Span::styled("│", frame_style) });
        out.push(Line::from(spans));
    }

    // Bottom border
    let bot_rule = box_rule(&widths, "╰", "─", "┴", "╯");
    out.push(if est { Line::raw(bot_rule) } else { Line::styled(bot_rule, frame_style) });

    if total_rows > shown_rows {
        let more = format!("… {} more rows (press O → v to explore)", total_rows - shown_rows);
        out.push(if est { Line::raw(more) } else { Line::styled(more, muted_style) });
    }
    let summary = format!("{total_rows} rows × {ncols} cols");
    out.push(if est { Line::raw(summary) } else { Line::styled(summary, muted_style) });
    out
}

/// Match a CSV row against a filter query supporting `!exclude`, `col:val`,
/// `col=val`, `col!=val`, and numeric `col>n`, `col<n`, `col>=n`, `col<=n`.
pub fn matches_csv_filter(
    headers: &[String],
    row: &[String],
    query: &str,
    case_sensitive: bool,
    active_col: usize,
) -> bool {
    let contains = |hay: &str, needle: &str| -> bool {
        if case_sensitive {
            hay.contains(needle)
        } else {
            hay.to_lowercase().contains(&needle.to_lowercase())
        }
    };
    let eq_val = |a: &str, b: &str| -> bool {
        let (a, b) = (a.trim(), b.trim());
        if case_sensitive { a == b } else { a.eq_ignore_ascii_case(b) }
    };
    let find_col = |name: &str| -> Option<usize> {
        let n = name.trim();
        if let Ok(idx) = n.parse::<usize>()
            && idx >= 1
            && idx <= headers.len()
        {
            return Some(idx - 1);
        }
        headers
            .iter()
            .position(|h| h.trim().eq_ignore_ascii_case(n))
            .or_else(|| n.eq_ignore_ascii_case("col").then_some(active_col).filter(|&c| c < headers.len()))
    };

    for tok in query.split_whitespace() {
        if tok == "!" {
            continue;
        }
        let (neg, expr) = match tok.strip_prefix('!') {
            Some(rest) if !rest.is_empty() => (true, rest),
            _ => (false, tok),
        };
        let mut matched = None;
        for op in [">=", "<=", "!=", "=", ":", ">", "<"] {
            if let Some((col_spec, rhs)) = expr.split_once(op)
                && !col_spec.is_empty()
                && let Some(ci) = find_col(col_spec)
            {
                if rhs.is_empty() {
                    matched = Some(!neg);
                    break;
                }
                let cell = row.get(ci).map(String::as_str).unwrap_or("");
                let m = match op {
                    "=" => eq_val(cell, rhs),
                    "!=" => !eq_val(cell, rhs),
                    ":" => contains(cell, rhs),
                    ">" | "<" | ">=" | "<=" => {
                        match (parse_number(cell), parse_number(rhs)) {
                            (Some(a), Some(b)) => match op {
                                ">" => a > b,
                                "<" => a < b,
                                ">=" => a >= b,
                                "<=" => a <= b,
                                _ => false,
                            },
                            _ => false,
                        }
                    }
                    _ => false,
                };
                matched = Some(m);
                break;
            }
        }
        let ok = matched.unwrap_or_else(|| row.iter().any(|c| contains(c, expr)));
        if (neg && ok) || (!neg && !ok) {
            return false;
        }
    }
    true
}

/// Compute summary statistics for `col` across `table.rows`.
pub fn compute_column_stats(table: &CsvTable, col: usize) -> String {
    use std::collections::HashSet;
    let total = table.rows.len();
    let mut nulls = 0usize;
    let mut uniq: HashSet<&str> = HashSet::new();
    let mut nums: Vec<f64> = Vec::new();
    for r in &table.rows {
        let v = r.get(col).map(String::as_str).unwrap_or("");
        if is_null(v) {
            nulls += 1;
        } else {
            uniq.insert(v.trim());
            if let Some(n) = parse_number(v) {
                nums.push(n);
            }
        }
    }
    let name = table.headers.get(col).map(|s| s.trim()).unwrap_or("col");
    if nums.is_empty() {
        format!("{name}: n={total} · uniq={} · null={nulls}", uniq.len())
    } else {
        let min = nums.iter().copied().fold(f64::INFINITY, f64::min);
        let max = nums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let sum: f64 = nums.iter().sum();
        let avg = sum / nums.len() as f64;
        format!(
            "{name}: n={total} · uniq={} · null={nulls} · min={min:.3} · max={max:.3} · avg={avg:.3}",
            uniq.len()
        )
    }
}

/// Format `table` (capped to `max_rows`) as a GitHub-flavored Markdown table.
pub fn table_to_markdown(table: &CsvTable, max_rows: usize) -> String {
    let mut out = String::new();
    let esc = |s: &str| s.trim().replace('|', "\\|").replace('\n', " ");
    out.push('|');
    for h in &table.headers {
        out.push(' ');
        out.push_str(&esc(h));
        out.push_str(" |");
    }
    out.push('\n');
    out.push('|');
    for _ in &table.headers {
        out.push_str(" --- |");
    }
    out.push('\n');
    for r in table.rows.iter().take(max_rows) {
        out.push('|');
        for j in 0..table.headers.len() {
            out.push(' ');
            out.push_str(&esc(r.get(j).map(String::as_str).unwrap_or("")));
            out.push_str(" |");
        }
        out.push('\n');
    }
    out
}

/// Serialize `table` back to RFC-4180 CSV text (used for exporting filtered/sorted views).
pub fn table_to_csv(table: &CsvTable) -> String {
    let quote = |s: &str| -> String {
        if s.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s.to_string()
        }
    };
    let mut out = Vec::with_capacity(table.rows.len() + 1);
    out.push(table.headers.iter().map(|h| quote(h)).collect::<Vec<_>>().join(","));
    for r in &table.rows {
        let line = (0..table.headers.len())
            .map(|j| quote(r.get(j).map(String::as_str).unwrap_or("")))
            .collect::<Vec<_>>()
            .join(",");
        out.push(line);
    }
    out.join("\n")
}
