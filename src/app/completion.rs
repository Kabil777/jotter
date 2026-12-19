//! Kernel completion and docs inside the cell editor: the popup's
//! candidates, filtering as you type, auto-open after `.`, the jedi retry,
//! the notebook's own identifiers, lazy kind/signature lookups, and the
//! Shift+Tab docs pager.

use super::*;

/// One completion candidate.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// Replacement text (the live completer returns attributes as `.name`).
    pub text: String,
    /// IPython's kind (`function`, `module`, `instance`, `keyword`, ...),
    /// `word` for notebook identifiers; refined when resolved.
    pub kind: String,
    /// Signature (callables) or type name; empty until known.
    pub detail: String,
    /// A detail lookup was sent (or none is needed).
    pub(super) resolved: bool,
}

impl Candidate {
    pub(super) fn new(text: String, kind: &str, detail: &str) -> Self {
        let resolved = !detail.is_empty() || kind == "word" || kind == "keyword";
        Candidate { text, kind: kind.into(), detail: detail.into(), resolved }
    }

    /// What the popup shows: the name without the live completer's `.`.
    pub fn label(&self) -> &str {
        self.text.trim_start_matches('.')
    }
}

/// Tab completion: requested, then (with several matches) an open popup.
pub struct Completion {
    /// complete_request msg_id; replies for other ids are stale.
    pub(super) request: String,
    /// Editor text at request time: the text before `start` must still
    /// match when the reply lands (typing after it is fine: it filters).
    pub(super) source: String,
    /// Every match; `items` is the part matching what was typed since
    /// `start`.
    pub(super) all: Vec<Candidate>,
    pub items: Vec<Candidate>,
    pub sel: usize,
    /// First visible popup row (moves only when the selection leaves the
    /// window; kept by the draw).
    pub top: usize,
    /// In-flight detail lookups (inspect msg_id -> candidate text).
    pub(super) detail_reqs: HashMap<String, String>,
    /// Char range of the source the chosen item replaces (`end` tracks the
    /// cursor while typing filters).
    pub(super) start: usize,
    pub(super) end: usize,
    /// Tab (a single match applies directly) vs auto-open on `.` / typing (never
    /// inserts on its own).
    pub(super) explicit: bool,
    /// Request time, for the latency in the debug log.
    pub(super) asked: Instant,
    /// Cursor offset of the request (a jedi retry re-asks at the same spot).
    pub(super) at: usize,
    /// A reply arrived (an empty `all` then means "nothing matched").
    pub(super) replied: bool,
    /// Already retried with jedi after the live completer found nothing.
    pub(super) jedi_retry: bool,
}

impl Completion {
    #[cfg(test)]
    pub fn for_test(start: usize, end: usize) -> Self {
        Completion {
            request: String::new(),
            source: String::new(),
            all: Vec::new(),
            items: Vec::new(),
            sel: 0,
            top: 0,
            detail_reqs: HashMap::new(),
            start,
            end,
            explicit: false,
            asked: Instant::now(),
            at: end,
            replied: true,
            jedi_retry: true,
        }
    }

    #[cfg(test)]
    pub fn push_for_test(&mut self, text: &str, kind: &str, detail: &str) {
        self.items.push(Candidate::new(text.into(), kind, detail));
    }

    /// Char range the chosen candidate replaces.
    pub fn span(&self) -> (usize, usize) {
        (self.start, self.end)
    }
}

/// `source` with `text` replacing chars [start, end), and the char offset
/// right after it — where to inspect a candidate as if it were accepted.
pub(super) fn splice(source: &str, start: usize, end: usize, text: &str) -> (String, usize) {
    let head: String = source.chars().take(start).collect();
    let tail: String = source.chars().skip(end.max(start)).collect();
    (format!("{head}{text}{tail}"), start + text.chars().count())
}

fn char_eq_fold(a: char, b: char) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(&b)
    } else {
        a.to_lowercase().eq(b.to_lowercase())
    }
}

/// Fuzzy subsequence match of `query` against `candidate`. Returns
/// `(score, matched_char_indices)` ordered prefix > boundary > substring > subsequence.
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<(i32, Vec<usize>)> {
    let q: Vec<char> = query.chars().collect();
    if q.is_empty() {
        return Some((0, Vec::new()));
    }
    let cand: Vec<char> = candidate.chars().collect();
    if q.len() > cand.len() {
        return None;
    }
    let is_boundary = |i: usize| {
        i == 0 || cand[i - 1] == '_' || (cand[i].is_uppercase() && !cand[i - 1].is_uppercase())
    };
    let mut best_contig: Option<(i32, usize)> = None;
    for start in 0..=cand.len() - q.len() {
        if (0..q.len()).all(|j| char_eq_fold(cand[start + j], q[j])) {
            let exact_case = (0..q.len()).all(|j| cand[start + j] == q[j]);
            let tier = if start == 0 {
                30_000
            } else if is_boundary(start) {
                22_000 - (start as i32) * 4
            } else {
                20_000 - (start as i32) * 4
            };
            let score = tier + if exact_case { 200 } else { 0 };
            if best_contig.is_none_or(|(bs, _)| score > bs) {
                best_contig = Some((score, start));
            }
            if start == 0 && exact_case {
                break;
            }
        }
    }
    if let Some((score, start)) = best_contig {
        return Some((score, (start..start + q.len()).collect()));
    }
    let mut indices = Vec::with_capacity(q.len());
    let mut qi = 0;
    let mut exact_case = true;
    for (ci, &cc) in cand.iter().enumerate() {
        if char_eq_fold(cc, q[qi]) {
            if cc != q[qi] {
                exact_case = false;
            }
            indices.push(ci);
            qi += 1;
            if qi == q.len() {
                break;
            }
        }
    }
    if qi < q.len() {
        return None;
    }
    let mut score = 10_000 - (indices[0] as i32) * 4;
    for (pos, &idx) in indices.iter().enumerate() {
        if is_boundary(idx) {
            score += 50;
        }
        if pos > 0 {
            let gap = idx - indices[pos - 1] - 1;
            if gap == 0 {
                score += 20;
            } else {
                score -= (gap as i32) * 8;
            }
        }
    }
    if exact_case {
        score += 200;
    }
    Some((score, indices))
}

/// (kind, detail) from IPython inspect text (ANSI-colored sections like
/// `Signature:`, `Type:`): the signature from its `(` for callables, else
/// the type name.
pub fn parse_inspect(text: &str) -> (String, String) {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for n in chars.by_ref() {
                if n.is_ascii_alphabetic() {
                    break; // end of the CSI sequence
                }
            }
        } else {
            plain.push(c);
        }
    }
    let mut sections: Vec<(String, String)> = Vec::new();
    for line in plain.lines() {
        let header = line
            .split_once(':')
            .filter(|(h, _)| h.starts_with(|c: char| c.is_ascii_uppercase()))
            .filter(|(h, _)| h.chars().all(|c| c.is_ascii_alphabetic() || c == ' '));
        match (header, sections.last_mut()) {
            (Some((h, rest)), _) => sections.push((h.to_string(), rest.trim().to_string())),
            (None, Some((_, body))) => {
                body.push(' ');
                body.push_str(line.trim());
            }
            (None, None) => {}
        }
    }
    let get = |name: &str| {
        sections
            .iter()
            .find(|(h, _)| h == name)
            .map(|(_, b)| b.split_whitespace().collect::<Vec<_>>().join(" "))
    };
    let ty = get("Type").unwrap_or_default();
    let kind = if ty.contains("function") || ty.contains("method") {
        "function"
    } else if ty == "module" {
        "module"
    } else if ty == "type" || ty.ends_with("Meta") {
        "class"
    } else if ty.is_empty() {
        ""
    } else {
        "instance"
    };
    let signature = ["Signature", "Init signature", "Call signature"]
        .iter()
        .find_map(|h| get(h))
        .and_then(|s| {
            let sig = &s[s.find('(')?..];
            Some(sig.replace("( ", "(").replace(" )", ")").replace(",)", ")"))
        });
    (kind.into(), signature.unwrap_or(ty))
}

/// Identifiers in Python `text` (2+ chars, not starting with a digit),
/// skipping string literals and `#` comments: the notebook's own names,
/// offered alongside the kernel's — they exist before the defining cell ever
/// ran (`np` right after typing `import numpy as np`). ponytail: per-line
/// string tracking; words inside multi-line triple-quoted strings leak in.
pub(super) fn identifiers(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    for line in text.lines() {
        let mut code = String::with_capacity(line.len());
        let mut quote: Option<char> = None;
        let mut chars = line.chars();
        while let Some(c) = chars.next() {
            match (quote, c) {
                (Some(_), '\\') => {
                    chars.next();
                }
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                (None, '\'' | '"') => {
                    quote = Some(c);
                    code.push(' ');
                }
                (None, '#') => break,
                (None, c) => code.push(c),
            }
        }
        words.extend(
            code.split(|c: char| !is_ident(c))
                .filter(|w| w.chars().count() >= 2 && !w.starts_with(|c: char| c.is_ascii_digit()))
                .map(String::from),
        );
    }
    words
}

/// Python identifier char (what keeps a completion popup filtering).
pub(super) fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `line` (text before the cursor) just got a `.` that should open
/// completion: after a name, `)` or `]` (`x.`, `f().`, `a[0].`), not after a
/// number (`1.`), another dot, or inside a string/comment.
pub(super) fn wants_dot_completion(line: &str) -> bool {
    let Some(head) = line.strip_suffix('.') else {
        return false; // the key was remapped (nvim) or didn't insert
    };
    let name: String = head.chars().rev().take_while(|&c| is_ident(c)).collect();
    // `name` is reversed: its last char is the token's first
    let after_name = name.chars().last().is_some_and(|c| !c.is_ascii_digit());
    let after_call = head.ends_with(')') || head.ends_with(']');
    (after_name || after_call) && !in_string_or_comment(head)
}

/// `line` (text before the cursor) just got an identifier char that should
/// auto-open completion: trailing token is at least 2 identifier chars, does
/// not start with a digit, and is outside strings/comments.
pub(super) fn wants_ident_completion(line: &str) -> bool {
    let tok: String = line.chars().rev().take_while(|&c| is_ident(c)).collect();
    tok.chars().count() >= 2
        && tok.chars().last().is_some_and(|c| !c.is_ascii_digit())
        && !in_string_or_comment(line)
}

/// `line` (text before the cursor) is directly inside a function/method call
/// (`foo(`, `obj.m(a, `, `foo(kw=`, `foo(a`) and the keystroke should auto-open
/// completion for parameters/values.
pub(super) fn wants_call_completion(line: &str, key: KeyEvent) -> bool {
    if key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
        return false;
    }
    if !scan_line(line).open_call {
        return false;
    }
    match key.code {
        KeyCode::Char('(') => line.ends_with('('),
        KeyCode::Char(',') => line.ends_with(','),
        KeyCode::Char(' ') => {
            line.strip_suffix(' ').is_some_and(|head| head.trim_end_matches(' ').ends_with(','))
        }
        KeyCode::Char('=') => {
            line.ends_with('=')
                && !line.ends_with("==")
                && !line.ends_with("!=")
                && !line.ends_with("<=")
                && !line.ends_with(">=")
        }
        KeyCode::Char(ch) if is_ident(ch) => {
            let tok: String = line.chars().rev().take_while(|&c| is_ident(c)).collect();
            tok.chars().last().is_some_and(|c| !c.is_ascii_digit())
        }
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Delim {
    Call,
    Group,
    Bracket,
    Brace,
}

struct LineScan {
    in_str_or_comment: bool,
    open_call: bool,
}

fn is_control_or_def_kw(word: &str) -> bool {
    matches!(
        word,
        "def"
            | "class"
            | "if"
            | "elif"
            | "while"
            | "for"
            | "return"
            | "yield"
            | "assert"
            | "with"
            | "not"
            | "and"
            | "or"
            | "in"
            | "is"
            | "except"
            | "lambda"
    )
}

fn push_code_char(
    c: char,
    delims: &mut Vec<Delim>,
    last_non_ws: &mut Option<char>,
    cur_word: &mut String,
    prev_word: &mut String,
) {
    if is_ident(c) {
        cur_word.push(c);
        *last_non_ws = Some(c);
        return;
    }
    if c.is_whitespace() {
        if !cur_word.is_empty() {
            *prev_word = std::mem::take(cur_word);
        }
        return;
    }
    match c {
        '(' => {
            let ident_before =
                if cur_word.is_empty() { prev_word.as_str() } else { cur_word.as_str() };
            let callable = last_non_ws.is_some_and(|p| is_ident(p) || p == ')' || p == ']')
                && !matches!(prev_word.as_str(), "def" | "class")
                && !is_control_or_def_kw(ident_before);
            delims.push(if callable { Delim::Call } else { Delim::Group });
        }
        '[' => delims.push(Delim::Bracket),
        '{' => delims.push(Delim::Brace),
        ')' if matches!(delims.last(), Some(Delim::Call | Delim::Group)) => {
            delims.pop();
        }
        ']' if delims.last() == Some(&Delim::Bracket) => {
            delims.pop();
        }
        '}' if delims.last() == Some(&Delim::Brace) => {
            delims.pop();
        }
        _ => {}
    }
    cur_word.clear();
    prev_word.clear();
    *last_non_ws = Some(c);
}

fn scan_line(line: &str) -> LineScan {
    #[derive(Clone, Copy)]
    enum State {
        Code,
        Str { quote: char, fstring: bool, brace_depth: usize },
    }
    let mut state = State::Code;
    let mut chars = line.chars().peekable();
    let mut delims = Vec::new();
    let mut last_non_ws = None;
    let mut cur_word = String::new();
    let mut prev_word = String::new();
    while let Some(c) = chars.next() {
        match &mut state {
            State::Code => match c {
                '\'' | '"' => {
                    let is_f = !cur_word.is_empty()
                        && cur_word.chars().all(|p| matches!(p, 'f' | 'F' | 'r' | 'R'))
                        && cur_word.chars().any(|p| matches!(p, 'f' | 'F'));
                    cur_word.clear();
                    prev_word.clear();
                    last_non_ws = Some(c);
                    state = State::Str { quote: c, fstring: is_f, brace_depth: 0 };
                }
                '#' => return LineScan { in_str_or_comment: true, open_call: false },
                _ => {
                    push_code_char(c, &mut delims, &mut last_non_ws, &mut cur_word, &mut prev_word)
                }
            },
            State::Str { quote, fstring, brace_depth } => {
                if *brace_depth > 0 {
                    match c {
                        '{' => {
                            *brace_depth += 1;
                            push_code_char(
                                c,
                                &mut delims,
                                &mut last_non_ws,
                                &mut cur_word,
                                &mut prev_word,
                            );
                        }
                        '}' => {
                            *brace_depth -= 1;
                            push_code_char(
                                c,
                                &mut delims,
                                &mut last_non_ws,
                                &mut cur_word,
                                &mut prev_word,
                            );
                        }
                        '\'' | '"' if c != *quote => {
                            cur_word.clear();
                            prev_word.clear();
                            last_non_ws = Some(c);
                            let mut closed = false;
                            while let Some(inner) = chars.next() {
                                if inner == '\\' {
                                    chars.next();
                                } else if inner == c {
                                    closed = true;
                                    break;
                                }
                            }
                            if !closed {
                                return LineScan { in_str_or_comment: true, open_call: false };
                            }
                        }
                        '#' => return LineScan { in_str_or_comment: true, open_call: false },
                        _ => push_code_char(
                            c,
                            &mut delims,
                            &mut last_non_ws,
                            &mut cur_word,
                            &mut prev_word,
                        ),
                    }
                } else {
                    match c {
                        '\\' => {
                            chars.next();
                        }
                        '{' if *fstring => {
                            if chars.peek() == Some(&'{') {
                                chars.next();
                            } else {
                                *brace_depth = 1;
                            }
                        }
                        _ if c == *quote => state = State::Code,
                        _ => {}
                    }
                }
            }
        }
    }
    let in_str_or_comment = matches!(state, State::Str { brace_depth: 0, .. });
    let open_call = !in_str_or_comment && delims.last() == Some(&Delim::Call);
    LineScan { in_str_or_comment, open_call }
}

/// Whether the end of `line` sits inside a string literal (outside `{...}`
/// f-string expressions) or a `#` comment (single-line approximation).
pub(super) fn in_string_or_comment(line: &str) -> bool {
    scan_line(line).in_str_or_comment
}

impl App {
    /// Completion/inspection keys inside the editor; true = consumed.
    /// With the popup open: Tab/Shift+Tab/↑↓/Ctrl+n/p pick, Enter accepts, Esc closes;
    /// name chars and Backspace go to the editor and the popup filters on
    /// (see `after_edit_key`); anything else closes it and is handled
    /// normally. Popup closed: configured `complete_key` asks the kernel;
    /// Shift+Tab: docs.
    pub(super) fn on_key_completion(&mut self, key: KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if let Some(c) = &mut self.completion {
            let n = c.items.len();
            match key.code {
                KeyCode::Tab | KeyCode::Down if n > 0 => c.sel = (c.sel + 1) % n,
                KeyCode::Char('n') if ctrl && n > 0 => c.sel = (c.sel + 1) % n,
                KeyCode::Up | KeyCode::BackTab if n > 0 => c.sel = (c.sel + n - 1) % n,
                KeyCode::Char('p') if ctrl && n > 0 => c.sel = (c.sel + n - 1) % n,
                KeyCode::Enter if key.modifiers.is_empty() && n > 0 => {
                    let c = self.completion.take().unwrap();
                    self.accept_completion(c.start, c.end, &c.items[c.sel].text);
                    return true;
                }
                KeyCode::Esc => {
                    self.completion = None;
                    return false;
                }
                KeyCode::Char(ch)
                    if (is_ident(ch) || "%-:./".contains(ch)) && !ctrl =>
                {
                    // Typing a leading digit on an empty token (`func(1`) shouldn't hold the menu open.
                    if ch.is_ascii_digit() && c.start == c.end {
                        self.completion = None;
                    }
                    return false;
                }
                KeyCode::Backspace => return false,
                KeyCode::Tab => return true, // pending request: keep awaiting reply
                _ => {
                    self.completion = None;
                    return false;
                }
            }
            self.resolve_visible();
            return true;
        }
        let Some(editor) = &self.editor else {
            return false;
        };
        let source = editor.source();
        let offset = char_offset(&source, editor.cursor());
        if editor.mode() == ModeKind::Insert && crate::config::get().matches_complete_key(key) {
            // If user opted back into `complete_key = "tab"`, keep Tab indenting after whitespace/BOL.
            if key.code == KeyCode::Tab {
                let before = source.chars().nth(offset.wrapping_sub(1));
                if !before.is_some_and(|c| is_ident(c) || ".[\"'/(".contains(c)) {
                    return false;
                }
            }
            self.request_completion(source, offset, true);
            return true;
        }
        if key.code == KeyCode::BackTab {
            self.request_docs(source, offset);
            return true;
        }
        false
    }

    /// Shift+Tab: kernel docs for the name at `pos` of `code`, into the pager.
    pub(super) fn request_docs(&mut self, code: String, pos: usize) {
        match &self.exec.kernel {
            Some(kernel) => self.pending_inspect = Some(kernel.inspect(code, pos)),
            None => self.message = Some("no kernel — docs need one".into()),
        }
    }

    /// The cell's *current* text with candidate `i` spliced in over the
    /// typed token, and the offset right after it: what the kernel inspects
    /// for that candidate. (The request-time snapshot would be wrong once
    /// the user typed on: `start..end` are live coordinates.)
    pub(super) fn accepted_code(&self, i: usize) -> Option<(String, usize)> {
        let (c, editor) = (self.completion.as_ref()?, self.editor.as_ref()?);
        Some(splice(&editor.source(), c.start, c.end, &c.items.get(i)?.text))
    }

    /// Popup rows (items indices) that are or will be on screen: the draw's
    /// window, computed the same way.
    pub(super) fn visible_rows(&self) -> std::ops::Range<usize> {
        let Some(c) = &self.completion else {
            return 0..0;
        };
        let shown = c.items.len().min(crate::ui::COMPLETION_ROWS);
        let top = crate::ui::scroll_window(c.top, c.sel, shown, c.items.len());
        top..top + shown
    }

    /// Candidates on screen without a kind/signature yet: look each up with
    /// a (fast, live-object) inspect, as if it were accepted. Each is asked
    /// once; replies fill in as they land.
    pub(super) fn resolve_visible(&mut self) {
        if self.exec.kernel.is_none() {
            return;
        }
        let rows = self.visible_rows();
        let asks: Vec<(String, String, usize)> = rows
            .filter(|&i| self.completion.as_ref().is_some_and(|c| !c.items[i].resolved))
            .filter_map(|i| {
                let (code, pos) = self.accepted_code(i)?;
                Some((self.completion.as_ref()?.items[i].text.clone(), code, pos))
            })
            .collect();
        if !asks.is_empty() {
            log::debug!("completion: resolving {} visible candidate(s)", asks.len());
        }
        let (Some(c), Some(kernel)) = (&mut self.completion, &self.exec.kernel) else {
            return;
        };
        for (text, code, pos) in asks {
            for cand in c.all.iter_mut().chain(c.items.iter_mut()).filter(|x| x.text == text) {
                cand.resolved = true;
            }
            c.detail_reqs.insert(kernel.inspect(code, pos), text);
        }
    }

    pub(super) fn request_completion(&mut self, source: String, offset: usize, explicit: bool) {
        if self.try_magic_completion(&source, offset, explicit) {
            return;
        }
        let Some(kernel) = &self.exec.kernel else {
            if explicit {
                self.message = Some("no kernel — completion needs one".into());
            }
            return;
        };
        let request = kernel.complete(source.clone(), offset);
        log::debug!(
            "completion: request {request} at char {offset} ({})",
            if explicit { "manual" } else { "auto" }
        );
        if explicit {
            self.message = Some("completing…".into());
        }
        self.completion = Some(Completion {
            request,
            source,
            all: Vec::new(),
            items: Vec::new(),
            sel: 0,
            start: offset,
            end: offset,
            explicit,
            asked: Instant::now(),
            at: offset,
            replied: false,
            jedi_retry: false,
            top: 0,
            detail_reqs: HashMap::new(),
        });
    }

    /// After the editor handled a key: an open (or pending) completion
    /// filters on what was typed; `.` (or backspacing back to `.`), 2+
    /// identifier chars, or call sites (`(`, `,`, `, `, `=`, 1+ ident inside
    /// an open call) auto-open one.
    fn try_magic_completion(&mut self, source: &str, offset: usize, explicit: bool) -> bool {
        let byte_off = source.char_indices().nth(offset).map_or(source.len(), |(b, _)| b);
        let line_start = source[..byte_off].rfind('\n').map_or(0, |p| p + 1);
        let before = &source[line_start..byte_off];
        let trimmed = before.trim_start();
        let in_sql_body = line_start > 0
            && crate::magic::parse_cell_magic(source)
                .is_some_and(|m| m.kind == crate::magic::MagicKind::Sql);
        if !trimmed.starts_with('%') && !in_sql_body {
            return false;
        }
        let tok_start_byte = before
            .rfind(|c: char| c.is_whitespace() || matches!(c, '(' | ',' | ';'))
            .map_or(line_start + (before.len() - trimmed.len()), |p| line_start + p + 1);
        let typed = &source[tok_start_byte..byte_off];
        let start = source[..tok_start_byte].chars().count();

        let mut pool: Vec<Candidate> = Vec::new();
        if trimmed.starts_with('%') {
            if !before[before.len() - trimmed.len()..].contains(char::is_whitespace) {
                for (cmd, detail) in [
                    ("%%sql", "SQL cell magic (SQLite/DuckDB/Postgres/MySQL)"),
                    ("%%bash", "Bash script cell magic"),
                    ("%%sh", "POSIX sh script cell magic"),
                    ("%sql", "Single-line SQL magic"),
                    ("%bash", "Single-line bash magic"),
                    ("%sh", "Single-line sh magic"),
                ] {
                    if cmd.starts_with(typed) {
                        pool.push(Candidate::new(cmd.into(), "magic", detail));
                    }
                }
            } else if trimmed.starts_with("%%sql") || trimmed.starts_with("%sql") {
                for (flag, detail) in [
                    ("--limit ", "Max rows to display"),
                    ("--no-header", "Treat first row as data"),
                    ("-o ", "Bind result to Python variable"),
                    ("--engine native", "Run via local DB CLI"),
                    ("--engine python", "Run via Python DB connector"),
                    (":connect ", "Set session SQL connection"),
                    ("sqlite:///:memory:", "In-memory SQLite"),
                    ("duckdb://:memory:", "In-memory DuckDB"),
                ] {
                    if flag.starts_with(typed) {
                        pool.push(Candidate::new(flag.into(), "keyword", detail));
                    }
                }
                for (alias, dsn) in &crate::config::get().sql.connections {
                    if alias.starts_with(typed) {
                        pool.push(Candidate::new(alias.clone(), "keyword", dsn));
                    }
                }
            }
        } else if in_sql_body && (!typed.is_empty() || explicit) {
            let typed_lower = typed.to_ascii_lowercase();
            let mut active_dialect = crate::magic::SqlDialect::Sqlite;
            let mut active_target = ":memory:".to_string();
            let mut sql_body = "";
            let mut sql_before = "";
            if let Some(cm) = crate::magic::parse_cell_magic(source) {
                let flags = crate::magic::parse_sql_args(cm.args);
                let (d, t) = self.resolve_sql_dsn(flags.dsn.as_deref());
                active_dialect = d;
                active_target = t;
                sql_body = cm.body;
                let hdr_len = source.len() - cm.body.len();
                sql_before = &source[hdr_len..byte_off.max(hdr_len)];
            }
            self.ensure_sql_schema(active_dialect, &active_target);
            let ctx = crate::magic::analyze_sql_context(active_dialect, sql_before, sql_body);
            let schema = self.sql_schemas.get(&(active_dialect, active_target));

            // `alias.col` or `table.col` completion (checks SchemaCache + CTE/local columns)
            if let Some((qualifier, col_prefix)) = typed.split_once('.') {
                let col_lower = col_prefix.to_ascii_lowercase();
                let tbl = ctx
                    .aliases
                    .get(&qualifier.to_ascii_lowercase())
                    .map(String::as_str)
                    .unwrap_or(qualifier);
                let tbl_lower = tbl.to_ascii_lowercase();
                let cols_iter = schema
                    .and_then(|s| s.columns.get(&tbl_lower))
                    .into_iter()
                    .flatten()
                    .chain(ctx.local_columns.get(&tbl_lower).into_iter().flatten());
                for col in cols_iter {
                    if col.to_ascii_lowercase().starts_with(&col_lower)
                        && !pool.iter().any(|c| c.text == format!("{qualifier}.{col}"))
                    {
                        pool.push(Candidate::new(format!("{qualifier}.{col}"), "field", tbl));
                    }
                }
            } else if active_dialect == crate::magic::SqlDialect::DuckDb
                && (typed.starts_with('\'') || typed.starts_with('"'))
            {
                let quote = typed.chars().next().unwrap_or('\'');
                let path_prefix = &typed[1..];
                let base_dir = self
                    .path
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| std::path::Path::new("."));
                let (dir_rel, file_prefix) = match path_prefix.rsplit_once('/') {
                    Some((d, f)) => (d, f),
                    None => ("", path_prefix),
                };
                let search_dir =
                    if dir_rel.is_empty() { base_dir.to_path_buf() } else { base_dir.join(dir_rel) };
                if let Ok(entries) = std::fs::read_dir(&search_dir) {
                    for entry in entries.flatten() {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        if !name.starts_with(file_prefix) {
                            continue;
                        }
                        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
                        let is_data = matches!(
                            std::path::Path::new(&name).extension().and_then(|e| e.to_str()),
                            Some("parquet" | "csv" | "tsv" | "json" | "jsonl" | "duckdb")
                        );
                        if is_dir || is_data {
                            let suffix = if is_dir { "/" } else { "" };
                            let rel = if dir_rel.is_empty() {
                                format!("{quote}{name}{suffix}")
                            } else {
                                format!("{quote}{dir_rel}/{name}{suffix}")
                            };
                            pool.push(Candidate::new(
                                rel,
                                if is_dir { "module" } else { "file" },
                                "DuckDB file",
                            ));
                        }
                    }
                }
            } else {
                let prefer_tables = ctx.clause == Some(crate::magic::SqlClause::TableRef);
                let mut all_tables: Vec<&str> =
                    ctx.local_columns.keys().map(String::as_str).collect();
                if let Some(schema) = schema {
                    for t in &schema.tables {
                        if !all_tables.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                            all_tables.push(t.as_str());
                        }
                    }
                }
                if prefer_tables {
                    for tbl in &all_tables {
                        if tbl.to_ascii_lowercase().starts_with(&typed_lower) {
                            pool.push(Candidate::new((*tbl).to_string(), "table", active_dialect.label()));
                        }
                    }
                } else {
                    let ref_tables: Vec<&str> = if ctx.tables.is_empty() {
                        all_tables.clone()
                    } else {
                        ctx.tables.iter().map(String::as_str).collect()
                    };
                    for tbl in ref_tables {
                        let tbl_lower = tbl.to_ascii_lowercase();
                        let cols_iter = schema
                            .and_then(|s| s.columns.get(&tbl_lower))
                            .into_iter()
                            .flatten()
                            .chain(ctx.local_columns.get(&tbl_lower).into_iter().flatten());
                        for col in cols_iter {
                            if col.to_ascii_lowercase().starts_with(&typed_lower)
                                && !pool.iter().any(|c| c.text == *col)
                            {
                                pool.push(Candidate::new(col.clone(), "field", tbl));
                            }
                        }
                    }
                    for tbl in &all_tables {
                        if tbl.to_ascii_lowercase().starts_with(&typed_lower)
                            && !pool.iter().any(|c| c.text == *tbl)
                        {
                            pool.push(Candidate::new((*tbl).to_string(), "table", active_dialect.label()));
                        }
                    }
                }
                let lower_kw = typed.chars().any(|c| c.is_ascii_lowercase());
                let ansi_core = [
                    "SELECT", "FROM", "WHERE", "JOIN", "LEFT JOIN", "INNER JOIN", "RIGHT JOIN",
                    "FULL OUTER JOIN", "CROSS JOIN", "ON", "USING", "GROUP BY", "ORDER BY",
                    "HAVING", "LIMIT", "OFFSET", "UNION", "UNION ALL", "INTERSECT", "EXCEPT",
                    "WITH", "CASE", "WHEN", "THEN", "ELSE", "END", "CAST(", "COALESCE(",
                    "NULLIF(", "ROW_NUMBER()", "RANK()", "DENSE_RANK()", "LAG(", "LEAD(",
                    "OVER (", "PARTITION BY", "COUNT(*)", "COUNT(", "SUM(", "AVG(", "MIN(",
                    "MAX(", "INSERT INTO", "VALUES", "UPDATE", "SET", "DELETE FROM",
                    "CREATE TABLE", "CREATE VIEW", "ALTER TABLE", "DROP TABLE", "DISTINCT",
                    "EXISTS", "BETWEEN", "AS", "AND", "OR", "NOT", "IN", "IS NULL",
                    "IS NOT NULL", "LIKE", "ASC", "DESC",
                ];
                for kw in
                    ansi_core.into_iter().chain(active_dialect.extra_keywords().iter().copied())
                {
                    if kw.to_ascii_lowercase().starts_with(&typed_lower) {
                        let insert = if lower_kw { kw.to_ascii_lowercase() } else { kw.to_string() };
                        pool.push(Candidate::new(insert, "keyword", active_dialect.label()));
                    }
                }
            }
        }
        if pool.is_empty() {
            return false;
        }
        if in_sql_body && self.sql_lsp.is_some() {
            let cell_id = self.active_cell_id(self.selected);
            let uri = format!("jotter://cell/{cell_id}.sql");
            if let Some(cm) = crate::magic::parse_cell_magic(source)
                && let Some(lsp) = &mut self.sql_lsp
            {
                lsp.sync_doc(&uri, cm.body);
                let hdr_lines = 1usize;
                let cur_line = source[..byte_off].matches('\n').count().saturating_sub(hdr_lines);
                let col = before.chars().count();
                lsp.request_completion(&uri, cur_line, col);
            }
        }
        self.completion = Some(Completion {
            request: String::new(),
            source: source.to_string(),
            all: pool.clone(),
            items: pool,
            sel: 0,
            start,
            end: offset,
            explicit,
            asked: Instant::now(),
            at: offset,
            replied: true,
            jedi_retry: false,
            top: 0,
            detail_reqs: HashMap::new(),
        });
        true
    }

    pub(super) fn after_edit_key(&mut self, key: KeyEvent) {
        if self.completion.is_some() {
            self.refilter();
            if self.completion.is_some()
                || (key.code != KeyCode::Backspace && key.code != KeyCode::Char(' '))
            {
                return;
            }
        }
        let cfg = crate::config::get();
        let Some(editor) = &self.editor else { return };
        if !(editor.mode() == ModeKind::Insert
            && crate::ui::notebook_language(&self.notebook) == "python"
            && self.notebook.cells.get(self.selected).is_some_and(|c| c.cell_type == "code"))
        {
            return;
        }
        let source = editor.source();
        let (row, col) = editor.cursor();
        let offset = char_offset(&source, (row, col));
        let line: String = source.split('\n').nth(row).unwrap_or("").chars().take(col).collect();
        let byte_off = source.char_indices().nth(offset).map_or(source.len(), |(b, _)| b);
        let line_start = source[..byte_off].rfind('\n').map_or(0, |p| p + 1);
        let prefix = &source[line_start..byte_off];
        let magic_trigger = prefix.trim_start().starts_with('%')
            && matches!(key.code, KeyCode::Char('%' | '-' | ':') | KeyCode::Char(_));
        let dot_trigger = cfg.complete_on_dot
            && matches!(key.code, KeyCode::Char('.') | KeyCode::Backspace)
            && wants_dot_completion(&line);
        let ident_trigger = matches!(key.code, KeyCode::Char(ch) if is_ident(ch)
            && !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            && wants_ident_completion(&line));
        let call_trigger = wants_call_completion(&line, key);
        if dot_trigger || ident_trigger || call_trigger || magic_trigger {
            self.request_completion(source, offset, false);
        }
    }

    /// Re-derive the visible items from what was typed since `start`; close
    /// when the cursor left the token, the text before it changed, or
    /// nothing matches any more.
    pub(super) fn refilter(&mut self) {
        let (Some(c), Some(editor)) = (&mut self.completion, &self.editor) else {
            return;
        };
        let source = editor.source();
        let cur = char_offset(&source, editor.cursor());
        let prefix_same = source.chars().take(c.start).eq(c.source.chars().take(c.start));
        if cur < c.start || !prefix_same || editor.mode() != ModeKind::Insert {
            self.completion = None;
            return;
        }
        c.end = cur;
        if !c.replied {
            return;
        }
        let typed: String = source.chars().skip(c.start).take(cur - c.start).collect();
        let query = typed.trim_start_matches('.');
        if query.is_empty() {
            c.items = c.all.clone();
        } else {
            let mut scored: Vec<(i32, usize)> = c
                .all
                .iter()
                .enumerate()
                .filter_map(|(i, m)| fuzzy_match(query, m.label()).map(|(s, _)| (s, i)))
                .collect();
            scored.sort_by_key(|a| std::cmp::Reverse(a.0));
            c.items = scored.into_iter().map(|(_, i)| c.all[i].clone()).collect();
        }
        if c.items.is_empty() || (!c.explicit && c.items.len() == 1 && c.items[0].label() == query)
        {
            self.completion = None;
        } else {
            c.sel = c.sel.min(c.items.len() - 1);
            self.resolve_visible();
        }
    }

    pub(super) fn on_complete_reply(
        &mut self,
        parent: String,
        matches: Vec<String>,
        start: usize,
        types: HashMap<String, (String, String)>,
    ) {
        let Some(c) = &mut self.completion else {
            return;
        };
        if c.request != parent {
            return; // stale: a newer request replaced it
        }
        log::debug!(
            "completion: {} matches in {:?} ({}{})",
            matches.len(),
            c.asked.elapsed(),
            if c.explicit { "Tab" } else { "auto" },
            if c.jedi_retry { ", jedi" } else { "" }
        );
        // The live completer only knows executed names: `np.` before the
        // import cell ran is empty. Retry once with jedi (static analysis
        // of the code). Shell requests run in order, so on → complete → off
        // switches jedi for exactly this one request.
        if matches.is_empty()
            && !c.jedi_retry
            && !crate::config::get().jedi
            && let Some(kernel) = &self.exec.kernel
            && kernel.language.eq_ignore_ascii_case("python")
        {
            kernel.execute_silent("get_ipython().Completer.use_jedi = True");
            c.request = kernel.complete(c.source.clone(), c.at);
            kernel.execute_silent("get_ipython().Completer.use_jedi = False");
            c.jedi_retry = true;
            c.asked = Instant::now();
            return;
        }
        // plain names (not `obj.attr`): this cell's identifiers first (nearest
        // the cursor first), then the kernel's, then other cells' — what you
        // just named beats a builtin
        let token_start = c.source.chars().take(c.at).collect::<Vec<_>>();
        let name_len = token_start.iter().rev().take_while(|&&ch| is_ident(ch)).count();
        let name_start = c.at - name_len;
        let attribute = name_start > 0 && token_start.get(name_start - 1) == Some(&'.');
        let kernel_empty = matches.is_empty();
        let mut all: Vec<Candidate> = Vec::new();
        let mut seen = HashSet::new();
        let words = !attribute && (kernel_empty || start == name_start);
        let typed: String = token_start[name_start..].iter().collect();
        let fits = |w: &String| w.starts_with(&typed) && *w != typed;
        if words {
            let before: String = token_start[..name_start].iter().collect();
            for w in identifiers(&before).into_iter().rev().filter(fits) {
                if seen.insert(w.clone()) {
                    all.push(Candidate::new(w, "word", ""));
                }
            }
        }
        for m in matches {
            if seen.insert(m.clone()) {
                let (kind, sig) = types.get(&m).cloned().unwrap_or_default();
                all.push(Candidate::new(m, &kind, &sig));
            }
        }
        if words {
            let others = self
                .notebook
                .cells
                .iter()
                .enumerate()
                .filter(|(i, cell)| *i != self.selected && cell.cell_type == "code")
                .flat_map(|(_, cell)| identifiers(&cell.source));
            for w in others.filter(fits) {
                if seen.insert(w.clone()) {
                    all.push(Candidate::new(w, "word", ""));
                }
            }
        }
        // replacement starts at the kernel's token start, or at the name
        // when only notebook words matched
        c.start = if kernel_empty { name_start } else { start };
        c.all = all;
        c.replied = true;
        let explicit = c.explicit;
        self.refilter();
        let Some(c) = &self.completion else {
            if explicit {
                self.message = Some("no completions".into());
            }
            return;
        };
        if self.message.as_deref() == Some("completing…") {
            self.message = None;
        }
        if explicit && c.items.len() == 1 {
            let (start, end, text) = (c.start, c.end, c.items[0].text.clone());
            self.completion = None;
            self.accept_completion(start, end, &text);
        }
    }

    pub(super) fn accept_completion(&mut self, start: usize, end: usize, text: &str) {
        if let Some(editor) = &mut self.editor
            && let Err(e) = editor.replace_range(start, end, text)
        {
            self.message = Some(format!("completion failed: {e:#}"));
        }
    }

    pub(super) fn on_inspect_reply(&mut self, parent: String, text: Option<String>) {
        if self.on_signature_reply(&parent, text.as_deref()) {
            return;
        }
        // a completion candidate's kind/signature
        if let Some(c) = &mut self.completion
            && let Some(item) = c.detail_reqs.remove(&parent)
        {
            let (kind, detail) = text.as_deref().map(parse_inspect).unwrap_or_default();
            for cand in c.all.iter_mut().chain(c.items.iter_mut()).filter(|x| x.text == item) {
                if !kind.is_empty() {
                    cand.kind = kind.clone();
                }
                cand.detail = detail.clone();
            }
            return;
        }
        if self.pending_inspect.as_ref() != Some(&parent) {
            return;
        }
        self.pending_inspect = None;
        match text {
            Some(text) if !text.trim().is_empty() => {
                self.overlay = Some(Overlay::Pager(Pager { title: "docs".into(), text, top: 0 }))
            }
            _ => {
                self.message = Some(
                    "no documentation found — the kernel only knows names from cells that ran"
                        .into(),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::tests::{key, labels, one_cell_app},
        kernel::Event,
    };

    #[test]
    fn completion_applies_single_match_filters_while_typing_and_goes_stale() {
        let mut app = one_cell_app("comp");
        app.notebook.cells[0].source = "pr".into();
        app.open_editor(false);
        app.editor.as_mut().unwrap().append_end();
        let pending = |app: &mut App, id: &str| {
            app.completion = Some(Completion {
                request: id.into(),
                source: app.editor.as_ref().unwrap().source(),
                all: Vec::new(),
                items: Vec::new(),
                sel: 0,
                start: 2,
                end: 2,
                explicit: true,
                asked: Instant::now(),
                at: 2,
                replied: false,
                jedi_retry: false,
                top: 0,
                detail_reqs: HashMap::new(),
            });
        };
        let reply = |app: &mut App, id: &str, m: &[&str]| {
            let matches = m.iter().map(|s| s.to_string()).collect();
            app.apply_kernel_event(Event::Complete {
                parent: id.into(),
                matches,
                start: 0,
                types: HashMap::new(),
            });
        };
        let src = |app: &App| app.editor.as_ref().unwrap().source();
        // several (deduplicated) matches open the popup
        pending(&mut app, "q1");
        reply(&mut app, "q1", &["print", "property", "print", "pow"]);
        assert_eq!(labels(&app), ["print", "property"]);
        // typing keeps it open and filters; Enter accepts over what was typed
        app.on_key(key('o'));
        assert_eq!(src(&app), "pro");
        assert_eq!(labels(&app), ["property"]);
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(src(&app), "property");
        assert!(app.completion.is_none());
        // typing past every match closes it; a non-name key closes it too
        pending(&mut app, "q2");
        reply(&mut app, "q2", &["property", "props"]);
        app.on_key(key('('));
        assert!(app.completion.is_none());
        // an explicit request with one match applies directly
        app.editor = None;
        app.notebook.cells[0].source = "pri".into();
        app.open_editor(false);
        app.editor.as_mut().unwrap().append_end();
        pending(&mut app, "q3");
        let c = app.completion.as_mut().unwrap();
        (c.start, c.at) = (3, 3);
        reply(&mut app, "q3", &["print"]);
        assert_eq!(src(&app), "print");
        // a reply whose text before the token changed is dropped
        pending(&mut app, "q4");
        app.completion.as_mut().unwrap().source = "zzzzz".into();
        reply(&mut app, "q4", &["pxxxx"]);
        assert_eq!(src(&app), "print");
        assert!(app.completion.is_none());
    }

    #[test]
    fn empty_replies_close_and_notebook_names_complete_before_they_run() {
        let mut app = one_cell_app("words");
        let open = |app: &mut App, src: &str| {
            app.editor = None;
            app.notebook.cells[0].source = src.into();
            app.open_editor(false);
            app.editor.as_mut().unwrap().append_end();
            let at = src.chars().count();
            app.completion = Some(Completion {
                request: "q".into(),
                source: src.into(),
                all: Vec::new(),
                items: Vec::new(),
                sel: 0,
                start: at,
                end: at,
                explicit: true,
                asked: Instant::now(),
                at,
                replied: false,
                jedi_retry: false,
                top: 0,
                detail_reqs: HashMap::new(),
            });
            at
        };
        let reply = |app: &mut App, m: &[&str], start: usize| {
            let matches = m.iter().map(|s| s.to_string()).collect();
            app.apply_kernel_event(Event::Complete {
                parent: "q".into(),
                matches,
                start,
                types: HashMap::new(),
            });
        };
        // nothing anywhere: closes with a message (was: "completing…" forever)
        let at = open(&mut app, "zq.");
        app.message = Some("completing…".into());
        reply(&mut app, &[], at);
        assert!(app.completion.is_none());
        assert_eq!(app.message.as_deref(), Some("no completions"));
        // unexecuted import: notebook names first, then the kernel's
        let at = open(&mut app, "import numpy as np\nn");
        reply(&mut app, &["next", "not"], at - 1);
        assert_eq!(labels(&app), ["np", "numpy", "next", "not"], "nearest name first");
        // words in strings and comments are not names
        assert_eq!(identifiers("x = 'never mind'  # nope\nyes_1 = \"a\\\"b\""), ["yes_1"]);
        // even when the kernel knows nothing, notebook names still come
        let at = open(&mut app, "value_1 = 3\nval");
        reply(&mut app, &[], at);
        assert_eq!(
            app.editor.as_ref().unwrap().source(),
            "value_1 = 3\nvalue_1",
            "single match applied"
        );
        // attribute access: no notebook words mixed in
        let at = open(&mut app, "np.n");
        reply(&mut app, &[], at);
        assert!(app.completion.is_none());
    }

    #[test]
    fn inspect_text_yields_kind_and_signature() {
        let linspace = "\x1b[31mSignature:\x1b[39m\nnp.linspace(\n    start,\n    stop,\n    num=50,\n)\n\x1b[31mDocstring:\x1b[39m\nReturn evenly spaced numbers.\n\x1b[31mType:\x1b[39m      function";
        assert_eq!(
            parse_inspect(linspace),
            ("function".to_string(), "(start, stop, num=50)".to_string())
        );
        let int = "\x1b[31mType:\x1b[39m        int\n\x1b[31mString form:\x1b[39m 3\n\x1b[31mDocstring:\x1b[39m  int([x]) -> integer";
        assert_eq!(parse_inspect(int), ("instance".to_string(), "int".to_string()));
        let module =
            "\x1b[31mType:\x1b[39m        module\n\x1b[31mString form:\x1b[39m <module 'os'>";
        assert_eq!(parse_inspect(module).0, "module");
        assert_eq!(splice("np.lin", 2, 6, ".linspace"), ("np.linspace".to_string(), 11));
    }

    #[test]
    fn shift_tab_in_the_popup_cycles_backwards_and_details_fill_in_lazily() {
        let mut app = one_cell_app("docs");
        app.notebook.cells[0].source = "np.".into();
        app.open_editor(false);
        app.editor.as_mut().unwrap().append_end();
        app.completion = Some(Completion {
            request: "q".into(),
            source: "np.".into(),
            all: Vec::new(),
            items: Vec::new(),
            sel: 0,
            start: 2,
            end: 3,
            explicit: false,
            asked: Instant::now(),
            at: 3,
            replied: false,
            jedi_retry: false,
            top: 0,
            detail_reqs: HashMap::new(),
        });
        let types =
            HashMap::from([(".linspace".to_string(), ("attribute".to_string(), String::new()))]);
        app.apply_kernel_event(Event::Complete {
            parent: "q".into(),
            matches: vec![".linalg".into(), ".linspace".into()],
            start: 2,
            types,
        });
        assert_eq!(labels(&app), ["linalg", "linspace"], "shown without the dot");
        // Shift+Tab: previous candidate, wrapping; never docs while the popup is open
        let back_tab = KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT);
        app.on_key(back_tab);
        assert_eq!(app.completion.as_ref().unwrap().sel, 1, "wraps from the first to the last");
        app.on_key(back_tab);
        assert_eq!(app.completion.as_ref().unwrap().sel, 0);
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(app.completion.as_ref().unwrap().sel, 1);
        assert_eq!(app.message, None, "no docs request");
        // a detail reply fills kind + signature of that candidate
        app.completion.as_mut().unwrap().detail_reqs.insert("i1".into(), ".linspace".into());
        let doc = "Signature: np.linspace(start, stop)\nType:      function";
        app.apply_kernel_event(Event::Inspect { parent: "i1".into(), text: Some(doc.into()) });
        let item = &app.completion.as_ref().unwrap().items[1];
        assert_eq!((item.kind.as_str(), item.detail.as_str()), ("function", "(start, stop)"));
    }

    #[test]
    fn candidate_code_splices_into_the_live_text_and_visible_rows_follow_the_window() {
        let mut app = one_cell_app("splice");
        // request made at "np." — then the user typed "lin"
        app.notebook.cells[0].source = "np.lin\nplt.subplots(figsize=(10, 10))".into();
        app.open_editor(false);
        app.editor.as_mut().unwrap().click(0, 6, true);
        let mut c = Completion::for_test(2, 6);
        c.source = "np.\nplt.subplots(figsize=(10, 10))".into(); // request-time snapshot
        c.push_for_test(".linspace", "attribute", "");
        app.completion = Some(c);
        assert_eq!(
            app.accepted_code(0),
            Some(("np.linspace\nplt.subplots(figsize=(10, 10))".to_string(), 11)),
            "the rest of the cell must survive intact"
        );
        // the resolve window is the draw's window
        let c = app.completion.as_mut().unwrap();
        for i in 0..29 {
            c.push_for_test(&format!(".x{i}"), "attribute", "");
        }
        c.sel = 13;
        assert_eq!(app.visible_rows(), 2..14);
    }

    #[test]
    fn dot_opens_completion_only_after_names_outside_strings() {
        for yes in ["np.", "  x.", "f().", "a[0].", "obj.attr.", "f\"{np.", "f'{obj."] {
            assert!(wants_dot_completion(yes), "{yes}");
        }
        for no in
            ["1.", "x..", ".", "'np.", "s = \"a.", "f\"{{np.", "f\"{x} np.", "# np.", "x = 3."]
        {
            assert!(!wants_dot_completion(no), "{no}");
        }
        assert!(wants_dot_completion("s = 'a'; np."), "string closed before");
    }

    #[test]
    fn fuzzy_match_ranks_and_highlights_matched_characters() {
        assert_eq!(fuzzy_match("re", "require").unwrap().1, vec![0, 1]);
        assert_eq!(fuzzy_match("re", "prepend").unwrap().1, vec![1, 2]);
        assert_eq!(fuzzy_match("re", "forline~").unwrap().1, vec![2, 6]);
        assert!(fuzzy_match("re", "xyz").is_none());

        let mut app = one_cell_app("fuzzy");
        app.notebook.cells[0].source = "r".into();
        app.open_editor(false);
        app.editor.as_mut().unwrap().append_end();
        app.completion = Some(Completion {
            request: "qf".into(),
            source: "r".into(),
            all: Vec::new(),
            items: Vec::new(),
            sel: 0,
            start: 0,
            end: 1,
            explicit: false,
            asked: Instant::now(),
            at: 1,
            replied: false,
            jedi_retry: false,
            top: 0,
            detail_reqs: HashMap::new(),
        });
        app.apply_kernel_event(Event::Complete {
            parent: "qf".into(),
            matches: vec![
                "forline~".into(),
                "prepend".into(),
                "repo".into(),
                "require".into(),
                "lreq~".into(),
            ],
            start: 0,
            types: HashMap::new(),
        });
        // Typing `e` narrows/re-ranks: prefix `re...` > substring `...re...` > subsequence `r...e`
        app.on_key(key('e'));
        assert_eq!(labels(&app), ["repo", "require", "prepend", "lreq~", "forline~"]);
    }

    #[test]
    fn ident_trigger_enter_accepts_and_esc_switches_to_normal() {
        assert!(wants_ident_completion("pr"));
        assert!(wants_ident_completion("np.li"));
        assert!(!wants_ident_completion("p"));
        assert!(!wants_ident_completion("12"));
        assert!(!wants_ident_completion("# pr"));
        assert!(!wants_ident_completion("'pr"));

        // Auto-opened single match (e.g. `im` -> `["import"]`): Enter accepts `import`.
        let mut app = one_cell_app("autoid");
        app.notebook.cells[0].source = "im".into();
        app.open_editor(false);
        app.editor.as_mut().unwrap().append_end();
        app.completion = Some(Completion {
            request: "qa".into(),
            source: "im".into(),
            all: Vec::new(),
            items: Vec::new(),
            sel: 0,
            start: 0,
            end: 2,
            explicit: false,
            asked: Instant::now(),
            at: 2,
            replied: false,
            jedi_retry: false,
            top: 0,
            detail_reqs: HashMap::new(),
        });
        app.apply_kernel_event(Event::Complete {
            parent: "qa".into(),
            matches: vec!["import".into()],
            start: 0,
            types: HashMap::new(),
        });
        assert_eq!(labels(&app), ["import"]);
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.completion.is_none());
        assert_eq!(app.editor.as_ref().unwrap().source(), "import");

        // Typing the exact matching word closes the auto-popup so Enter inserts a newline.
        app.editor = None;
        app.notebook.cells[0].source = "impor".into();
        app.open_editor(false);
        app.editor.as_mut().unwrap().append_end();
        app.completion = Some(Completion {
            request: "qb".into(),
            source: "impor".into(),
            all: Vec::new(),
            items: Vec::new(),
            sel: 0,
            start: 0,
            end: 5,
            explicit: false,
            asked: Instant::now(),
            at: 5,
            replied: false,
            jedi_retry: false,
            top: 0,
            detail_reqs: HashMap::new(),
        });
        app.apply_kernel_event(Event::Complete {
            parent: "qb".into(),
            matches: vec!["import".into()],
            start: 0,
            types: HashMap::new(),
        });
        app.on_key(key('t'));
        assert!(app.completion.is_none());
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.editor.as_ref().unwrap().source(), "import\n");

        // Esc in Insert mode closes completion AND leaves Insert mode to Normal mode in one key.
        let mut app = one_cell_app("esc");
        app.notebook.cells[0].source = "pr".into();
        app.open_editor(true);
        app.editor.as_mut().unwrap().append_end();
        assert_eq!(app.editor.as_ref().unwrap().mode(), ModeKind::Insert);
        let mut c = Completion::for_test(0, 2);
        c.push_for_test("print", "function", "");
        app.completion = Some(c);
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.completion.is_none());
        assert_eq!(app.editor.as_ref().unwrap().mode(), ModeKind::Normal);
    }

    #[test]
    fn call_completion_triggers_inside_function_calls_and_params() {
        let lparen = KeyEvent::new(KeyCode::Char('('), KeyModifiers::NONE);
        let comma = KeyEvent::new(KeyCode::Char(','), KeyModifiers::NONE);
        let space = KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE);
        let eq = KeyEvent::new(KeyCode::Char('='), KeyModifiers::NONE);
        let ch_n = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE);
        let ch_1 = KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE);

        assert!(wants_call_completion("greet(", lparen));
        assert!(wants_call_completion("obj.method(", lparen));
        assert!(wants_call_completion("greet('a',", comma));
        assert!(wants_call_completion("greet('a', ", space));
        assert!(wants_call_completion("greet(loud=", eq));
        assert!(wants_call_completion("greet(n", ch_n));
        assert!(wants_call_completion("f'{greet(", lparen));

        // Guards: definitions, control flow, strings, comments, comparisons, numeric literals.
        assert!(!wants_call_completion("def foo(", lparen));
        assert!(!wants_call_completion("class Bar(", lparen));
        assert!(!wants_call_completion("if (", lparen));
        assert!(!wants_call_completion("greet('hello(", lparen));
        assert!(!wants_call_completion("# greet(", lparen));
        assert!(!wants_call_completion("greet(a==", eq));
        assert!(!wants_call_completion("greet(1", ch_1));
        assert!(!wants_call_completion("greet([1,", comma));
    }

    #[test]
    fn ctrl_space_triggers_completion_while_closed_tab_indents() {
        let mut app = one_cell_app("keys");
        app.open_editor(true);
        assert_eq!(app.editor.as_ref().unwrap().mode(), ModeKind::Insert);

        // Closed popup: Tab inserts indentation instead of opening completion.
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert!(app.completion.is_none());
        assert_eq!(app.editor.as_ref().unwrap().source(), "    x");

        // Ctrl+Space attempts manual completion anywhere (here reports missing kernel).
        app.on_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL));
        assert_eq!(app.message.as_deref(), Some("no kernel — completion needs one"));

        // Leading digit on an empty call token closes an open popup instead of holding it.
        let mut c = Completion::for_test(4, 4);
        c.push_for_test("name=", "param", "");
        app.completion = Some(c);
        app.on_key(key('1'));
        assert!(app.completion.is_none());
    }
}
