//! Inline diagnostics (warnings & errors) for the active cell:
//! - Immediate runtime errors from the cell's own `error` output & traceback line.
//! - Asynchronous debounced Python syntax & lint diagnostics via `ruff` (when installed)
//!   or `python3 -c 'ast.parse(...)'` as a fallback, filtering out cross-cell symbols
//!   and IPython magics/shell escapes.

use std::collections::HashSet;

use serde_json::Value;

use super::completion::{identifiers, in_string_or_comment};
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiagSeverity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// 0-based logical line index inside the cell source.
    pub line: usize,
    pub severity: DiagSeverity,
    pub message: String,
}

#[derive(Default)]
pub(super) struct DiagnosticsState {
    pub(super) pending_gen: u64,
    pub(super) last_scheduled: Option<(String, String)>,
    pub(super) lint: Option<(String, String, Vec<Diagnostic>)>,
}

/// Strip ANSI CSI escape sequences cleanly.
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for n in chars.by_ref() {
                if n.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Extract the 1-based line number from an IPython traceback / error message.
fn parse_traceback_line(tb: &str, evalue: &str) -> Option<usize> {
    let find_line_num = |s: &str| -> Option<usize> {
        let rest = s.split("line ").nth(1)?;
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse::<usize>().ok().filter(|&n| n >= 1)
    };
    let clean = strip_ansi(tb);
    // Prefer the frame inside this notebook cell (`Cell In[...]`, `<ipython-input-...>`, `<string>`).
    for l in clean.lines().rev() {
        if (l.contains("Cell In[")
            || l.contains("Input In [")
            || l.contains("<ipython-input-")
            || l.contains("File \"<string>\""))
            && let Some(n) = find_line_num(l)
        {
            return Some(n);
        }
    }
    for l in clean.lines() {
        if l.trim_start().starts_with("File ")
            && let Some(n) = find_line_num(l)
        {
            return Some(n);
        }
    }
    find_line_num(evalue)
}

/// Runtime error diagnostics from the cell's stored/live `error` outputs.
pub fn runtime_error_diagnostics(cell: &crate::notebook::Cell) -> Vec<Diagnostic> {
    if cell.cell_type != "code" {
        return Vec::new();
    }
    let line_count = cell.source.split('\n').count().max(1);
    let mut out = Vec::new();
    let Some(outputs) = &cell.outputs else {
        return out;
    };
    for o in outputs {
        if o["output_type"].as_str() != Some("error") {
            continue;
        }
        let ename = o["ename"].as_str().unwrap_or("").trim();
        let evalue = o["evalue"].as_str().unwrap_or("").trim();
        let tb = match &o["traceback"] {
            Value::Array(arr) => {
                arr.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join("\n")
            }
            Value::String(s) => s.clone(),
            _ => String::new(),
        };
        let line = parse_traceback_line(&tb, evalue)
            .map_or(0, |n| n.saturating_sub(1).min(line_count.saturating_sub(1)));
        let raw_msg = match (ename.is_empty(), evalue.is_empty()) {
            (false, false) => format!("{ename}: {evalue}"),
            (false, true) => ename.to_string(),
            (true, false) => evalue.to_string(),
            (true, true) => "execution error".to_string(),
        };
        let message = raw_msg.split_whitespace().collect::<Vec<_>>().join(" ");
        out.push(Diagnostic { line, severity: DiagSeverity::Error, message });
    }
    out
}

/// Replace IPython magics/shell escapes/help queries with blank lines while
/// keeping exact 1:1 line numbering; returns `None` for non-Python `%%` cell magics.
pub(super) fn sanitize_python_cell(source: &str) -> Option<String> {
    let first = source.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim_start();
    if let Some(rest) = first.strip_prefix("%%") {
        let name = rest.split_whitespace().next().unwrap_or("");
        if !matches!(name, "time" | "timeit" | "capture" | "prun") {
            return None;
        }
    }
    let mut lines = Vec::new();
    for line in source.lines() {
        let t = line.trim_start();
        let is_magic = t.starts_with('%')
            || t.starts_with('!')
            || t.starts_with('?')
            || (!in_string_or_comment(line) && t.ends_with('?') && t.len() > 1);
        lines.push(if is_magic { "" } else { line });
    }
    let mut out = lines.join("\n");
    if source.ends_with('\n') {
        out.push('\n');
    }
    Some(out)
}

fn backtick_or_quote_symbol(msg: &str) -> Option<&str> {
    if let Some((_, after)) = msg.split_once('`')
        && let Some((name, _)) = after.split_once('`')
    {
        return Some(name);
    }
    if let Some((_, after)) = msg.split_once('\'')
        && let Some((name, _)) = after.split_once('\'')
    {
        return Some(name);
    }
    None
}

pub(super) fn parse_ruff_diagnostics(
    stdout: &str,
    prior_names: &HashSet<String>,
    later_names: &HashSet<String>,
) -> Vec<Diagnostic> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(stdout) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let code = item["code"].as_str();
        let Some(message) = item["message"].as_str() else { continue };
        let row = item["location"]["row"].as_u64().unwrap_or(1).max(1) as usize;
        if code == Some("F821")
            && let Some(sym) = backtick_or_quote_symbol(message)
            && (prior_names.contains(sym)
                || matches!(sym, "display" | "get_ipython" | "In" | "Out"))
        {
            continue;
        }
        if code == Some("F401")
            && let Some(sym) = backtick_or_quote_symbol(message)
            && later_names.contains(sym)
        {
            continue;
        }
        let severity = if code.is_none() || code.is_some_and(|c| c.starts_with("E9") || c == "F821")
        {
            DiagSeverity::Error
        } else {
            DiagSeverity::Warning
        };
        out.push(Diagnostic { line: row - 1, severity, message: message.trim().to_string() });
    }
    out
}

pub(super) fn parse_python_ast_diagnostics(stdout: &str) -> Vec<Diagnostic> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(stdout) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter_map(|item| {
            let line = item["line"].as_u64()? as usize;
            let message = item["msg"].as_str()?.trim().to_string();
            let severity = match item["sev"].as_str() {
                Some("error") => DiagSeverity::Error,
                _ => DiagSeverity::Warning,
            };
            Some(Diagnostic { line, severity, message })
        })
        .collect()
}

fn run_linter(
    source: &str,
    prior_names: &HashSet<String>,
    later_names: &HashSet<String>,
) -> Vec<Diagnostic> {
    let Some(clean) = sanitize_python_cell(source) else {
        return Vec::new();
    };
    if clean.trim().is_empty() {
        return Vec::new();
    }
    use std::io::Write;
    use std::process::{Command, Stdio};

    let run_with = |bin: &str, args: &[&str]| -> std::io::Result<std::process::Output> {
        let mut child = Command::new(bin)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(clean.as_bytes());
        }
        child.wait_with_output()
    };

    if let Ok(out) = run_with(
        "ruff",
        &["check", "--output-format=json", "--no-fix", "--stdin-filename", "cell.py", "-"],
    ) {
        let stdout = String::from_utf8_lossy(&out.stdout);
        return parse_ruff_diagnostics(&stdout, prior_names, later_names);
    }

    const PY_SCRIPT: &str = "import ast,json,sys,warnings\n\
src=sys.stdin.read()\n\
out=[]\n\
with warnings.catch_warnings(record=True) as ws:\n\
    warnings.simplefilter('always', SyntaxWarning)\n\
    try:\n\
        ast.parse(src, filename='<cell>', type_comments=True)\n\
    except SyntaxError as e:\n\
        out.append({'line': max((e.lineno or 1)-1, 0), 'sev': 'error', 'msg': f'{type(e).__name__}: {e.msg}'})\n\
    for w in ws:\n\
        out.append({'line': max((w.lineno or 1)-1, 0), 'sev': 'warning', 'msg': f'{w.category.__name__}: {w.message}'})\n\
print(json.dumps(out))";

    let py_bin = std::env::var_os("VIRTUAL_ENV")
        .map(|v| PathBuf::from(v).join("bin/python"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("python3"));
    if let Ok(out) = run_with(&py_bin.to_string_lossy(), &["-c", PY_SCRIPT]) {
        let stdout = String::from_utf8_lossy(&out.stdout);
        return parse_python_ast_diagnostics(&stdout);
    }

    Vec::new()
}

impl App {
    pub(super) fn active_cell_id(&self, idx: usize) -> String {
        self.notebook
            .cells
            .get(idx)
            .and_then(|c| c.extra.get("id"))
            .and_then(|v| v.as_str())
            .map(String::from)
            .unwrap_or_else(|| format!("#{idx}"))
    }

    pub(super) fn active_cell_source_string(&self) -> Option<String> {
        if let Some(ed) = &self.editor {
            return Some(ed.source());
        }
        self.notebook.cells.get(self.selected).map(|c| c.source.clone())
    }

    /// Diagnostics to display inline for `cell_idx` (only non-empty for the active cell
    /// outside Insert mode).
    pub fn cell_diagnostics(&self, cell_idx: usize) -> Vec<Diagnostic> {
        if cell_idx != self.selected
            || self.editor.as_ref().is_some_and(|e| e.mode() == ModeKind::Insert)
        {
            return Vec::new();
        }
        let Some(cell) = self.notebook.cells.get(cell_idx) else {
            return Vec::new();
        };
        if cell.cell_type != "code" {
            return Vec::new();
        }
        let Some(src) = self.active_cell_source_string() else {
            return Vec::new();
        };
        let mut items = Vec::new();
        if src == cell.source {
            items.extend(runtime_error_diagnostics(cell));
        }
        let cell_id = self.active_cell_id(cell_idx);
        if let Some((cid, checked_src, lint)) = &self.diag.lint
            && *cid == cell_id
            && *checked_src == src
        {
            for d in lint {
                if !items
                    .iter()
                    .any(|r: &Diagnostic| r.line == d.line && r.severity == DiagSeverity::Error)
                {
                    items.push(d.clone());
                }
            }
        }
        items.sort_by_key(|d| (d.line, d.severity));
        items
    }

    /// Schedule a debounced background lint check for the active code cell
    /// once in Normal mode (`update_in_insert = false`).
    pub(super) fn schedule_diagnostics(&mut self) {
        if self.editor.as_ref().is_some_and(|e| e.mode() == ModeKind::Insert) {
            return;
        }
        let Some(cell) = self.notebook.cells.get(self.selected) else { return };
        if cell.cell_type != "code" {
            return;
        }
        let Some(source) = self.active_cell_source_string() else { return };
        let sql_check = if let Some(cm) = crate::magic::parse_cell_magic(&source)
            && cm.kind == crate::magic::MagicKind::Sql
        {
            let flags = crate::magic::parse_sql_args(cm.args);
            let (dialect, _) = self.resolve_sql_dsn(flags.dsn.as_deref());
            Some((dialect, cm.body.to_string(), 1usize))
        } else if let Some(crate::magic::LineMagic::Sql { args, query }) =
            crate::magic::parse_line_magic(&source)
        {
            let flags = crate::magic::parse_sql_args(args);
            let (dialect, _) = self.resolve_sql_dsn(flags.dsn.as_deref());
            Some((dialect, query.to_string(), 0usize))
        } else {
            None
        };
        if sql_check.is_none() && crate::ui::notebook_language(&self.notebook) != "python" {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let cell_id = self.active_cell_id(self.selected);
        let key = (cell_id.clone(), source.clone());
        if self.diag.last_scheduled.as_ref() == Some(&key) {
            return;
        }
        self.diag.last_scheduled = Some(key);
        self.diag.pending_gen = self.diag.pending_gen.wrapping_add(1);
        let epoch = self.diag.pending_gen;

        if let Some((dialect, body, line_offset)) = sql_check {
            if !self.sql_lsp_checked && tokio::runtime::Handle::try_current().is_ok() {
                self.sql_lsp_checked = true;
                self.sql_lsp = crate::lsp::SqlLsp::spawn(
                    &crate::config::get().sql.lsp,
                    self.exec.events_tx.clone(),
                );
            }
            if self.sql_lsp.is_some() {
                let uri = format!("jotter://cell/{cell_id}.sql");
                let (_, target) = self.resolve_sql_dsn(None);
                if let Some(lsp) = &mut self.sql_lsp {
                    lsp.configure_dialect(dialect, &target);
                    lsp.sync_doc(&uri, &body);
                }
            }
            let tx = self.exec.events_tx.clone();
            handle.spawn(async move {
                let items = crate::magic::check_sql_syntax(dialect, &body)
                    .map(|err| {
                        vec![Diagnostic {
                            line: err.line + line_offset,
                            severity: DiagSeverity::Error,
                            message: err.message,
                        }]
                    })
                    .unwrap_or_default();
                let _ = tx.send(crate::kernel::Event::Diagnostics {
                    epoch,
                    cell_id,
                    source,
                    items,
                });
            });
            return;
        }

        let mut prior_names = HashSet::new();
        let mut later_names = HashSet::new();
        for (i, c) in self.notebook.cells.iter().enumerate() {
            if c.cell_type != "code" || i == self.selected {
                continue;
            }
            let target = if i < self.selected { &mut prior_names } else { &mut later_names };
            target.extend(identifiers(&c.source));
        }
        let tx = self.exec.events_tx.clone();
        handle.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
            let src_for_lint = source.clone();
            let Ok(items) = tokio::task::spawn_blocking(move || {
                run_linter(&src_for_lint, &prior_names, &later_names)
            })
            .await
            else {
                return;
            };
            let _ = tx.send(crate::kernel::Event::Diagnostics { epoch, cell_id, source, items });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::one_cell_app;

    #[test]
    fn runtime_traceback_extracts_line_and_error() {
        let mut cell = crate::notebook::Cell::new_code();
        cell.source = "a = 1\nb = 1 / 0\nc = 2".into();
        cell.outputs = Some(vec![serde_json::json!({
            "output_type": "error",
            "ename": "ZeroDivisionError",
            "evalue": "division by zero",
            "traceback": [
                "\x1b[0;31m---------------------------------------------------------------------------\x1b[0m",
                "\x1b[0;31mZeroDivisionError\x1b[0m                         Traceback (most recent call last)",
                "Cell \x1b[0;32mIn[1], line 2\x1b[0m\n\x1b[0;32m      1\x1b[0m a = 1\n\x1b[1;32m----> 2\x1b[0m b = 1 / 0"
            ]
        })]);
        let diags = runtime_error_diagnostics(&cell);
        assert_eq!(
            diags,
            vec![Diagnostic {
                line: 1,
                severity: DiagSeverity::Error,
                message: "ZeroDivisionError: division by zero".into(),
            }]
        );
    }

    #[test]
    fn sanitize_keeps_line_numbers_and_skips_non_python_cell_magics() {
        assert_eq!(sanitize_python_cell("%%bash\necho hi"), None);
        assert_eq!(
            sanitize_python_cell("%matplotlib inline\n!ls\nx = 1\n"),
            Some("\n\nx = 1\n".to_string())
        );
    }

    #[test]
    fn ruff_and_ast_json_parse_and_filter_cross_cell_symbols() {
        let ruff_json = r#"[
            {"code": "F821", "message": "Undefined name `np`", "location": {"row": 1, "column": 1}},
            {"code": "F821", "message": "Undefined name `missing_x`", "location": {"row": 2, "column": 1}},
            {"code": "F401", "message": "`os` imported but unused", "location": {"row": 3, "column": 8}},
            {"code": "F401", "message": "`sys` imported but unused", "location": {"row": 4, "column": 8}}
        ]"#;
        let prior = HashSet::from(["np".to_string()]);
        let later = HashSet::from(["os".to_string()]);
        let diags = parse_ruff_diagnostics(ruff_json, &prior, &later);
        assert_eq!(
            diags,
            vec![
                Diagnostic {
                    line: 1,
                    severity: DiagSeverity::Error,
                    message: "Undefined name `missing_x`".into(),
                },
                Diagnostic {
                    line: 3,
                    severity: DiagSeverity::Warning,
                    message: "`sys` imported but unused".into(),
                },
            ]
        );

        let ast_json = r#"[{"line": 2, "sev": "error", "msg": "SyntaxError: invalid syntax"}]"#;
        assert_eq!(
            parse_python_ast_diagnostics(ast_json),
            vec![Diagnostic {
                line: 2,
                severity: DiagSeverity::Error,
                message: "SyntaxError: invalid syntax".into(),
            }]
        );
    }

    #[test]
    fn diagnostics_apply_only_to_matching_active_cell() {
        let mut app = one_cell_app("diag");
        app.notebook.cells[0].source = "x = bad_var".into();
        let cid = app.active_cell_id(0);
        app.diag.pending_gen = 5;
        app.apply_kernel_event(crate::kernel::Event::Diagnostics {
            epoch: 5,
            cell_id: cid,
            source: "x = bad_var".into(),
            items: vec![Diagnostic {
                line: 0,
                severity: DiagSeverity::Error,
                message: "Undefined name `bad_var`".into(),
            }],
        });
        assert_eq!(app.cell_diagnostics(0).len(), 1);
        assert!(app.cell_diagnostics(1).is_empty());

        // Hidden in Insert mode, shown again after returning to Normal mode.
        app.open_editor(true);
        assert_eq!(app.editor.as_ref().unwrap().mode(), ModeKind::Insert);
        assert!(app.cell_diagnostics(0).is_empty());
        app.on_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Esc,
            crossterm::event::KeyModifiers::NONE,
        ));
        assert_eq!(app.editor.as_ref().unwrap().mode(), ModeKind::Normal);
        assert_eq!(app.cell_diagnostics(0).len(), 1);
    }
}
