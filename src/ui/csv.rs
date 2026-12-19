//! RFC-4180 CSV/TSV parsing, delimiter detection, and styled table rendering.

use std::cmp::Ordering;

use ratatui::{
    style::{Color, Modifier, Style},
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

/// Style for a single CSV cell value based on its content.
pub fn cell_value_style(val: &str, dimmed: bool) -> Style {
    let mut st = if is_null(val) {
        Style::new().fg(Color::DarkGray).add_modifier(Modifier::ITALIC)
    } else if parse_number(val).is_some() {
        Style::new().fg(Color::Cyan)
    } else {
        Style::default()
    };
    if dimmed {
        st = st.add_modifier(Modifier::DIM);
    }
    st
}

/// Render CSV text as a styled, aligned inline table with a `rows × cols` footer.
pub(super) fn render_inline_table(text: &str, est: bool) -> Vec<Line<'static>> {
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

    let frame_style = Style::new().fg(Color::DarkGray);
    let header_style = Style::new().fg(Color::LightCyan).add_modifier(Modifier::BOLD);
    let mut out = Vec::with_capacity(shown_rows + 4);

    // Header row
    let mut h_spans = Vec::with_capacity(ncols * 2);
    for (j, &w) in widths.iter().enumerate() {
        if j > 0 {
            h_spans.push(Span::styled("│", frame_style));
        }
        let text = format_cell_padded(&table.headers[j], w, false);
        h_spans.push(if est { Span::raw(text) } else { Span::styled(text, header_style) });
    }
    out.push(Line::from(h_spans));

    // Header rule
    let rule = widths.iter().map(|w| "─".repeat(w + 2)).collect::<Vec<_>>().join("┼");
    out.push(if est { Line::raw(rule) } else { Line::styled(rule, frame_style) });

    // Data rows
    for (ri, row) in table.rows.iter().take(shown_rows).enumerate() {
        let mut spans = Vec::with_capacity(ncols * 2);
        let zebra = ri % 2 == 1;
        for (j, &w) in widths.iter().enumerate() {
            if j > 0 {
                spans.push(Span::styled("│", frame_style));
            }
            let val = row.get(j).map(String::as_str).unwrap_or("");
            let is_num = parse_number(val).is_some();
            let text = format_cell_padded(val, w, is_num);
            spans.push(if est {
                Span::raw(text)
            } else {
                Span::styled(text, cell_value_style(val, zebra))
            });
        }
        out.push(Line::from(spans));
    }

    if total_rows > shown_rows {
        let more = format!("… {} more rows (press O → v to explore)", total_rows - shown_rows);
        out.push(if est { Line::raw(more) } else { Line::styled(more, frame_style) });
    }
    let summary = format!("{total_rows} rows × {ncols} cols");
    out.push(if est { Line::raw(summary) } else { Line::styled(summary, frame_style) });
    out
}
