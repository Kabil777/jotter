//! Key dispatch: overlays, prompts, ex commands and the notebook keymap.

use super::*;

/// Rows a key scrolls an overlay down by (negative: up; `g`/`G` saturate to
/// the ends), or None if it isn't a scroll key.
fn scroll_key(key: KeyEvent, page: usize) -> Option<isize> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let page = page as isize;
    Some(match key.code {
        KeyCode::Char('j') | KeyCode::Down => 1,
        KeyCode::Char('k') | KeyCode::Up => -1,
        KeyCode::Char('d') if ctrl => page,
        KeyCode::Char('u') if ctrl => -page,
        KeyCode::PageDown | KeyCode::Char(' ') => page,
        KeyCode::PageUp => -page,
        KeyCode::Char('g') | KeyCode::Home => isize::MIN,
        KeyCode::Char('G') | KeyCode::End => isize::MAX,
        _ => return None,
    })
}

/// Half screens a key moves the selection by in notebook mode, or None if it
/// isn't a page key: a whole screen for PgDn / PgUp and vim's Ctrl+f / Ctrl+b,
/// half of one for Ctrl+d / Ctrl+u.
fn page_key(key: KeyEvent) -> Option<isize> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    Some(match key.code {
        KeyCode::PageDown => 2,
        KeyCode::PageUp => -2,
        KeyCode::Char('f') if ctrl => 2,
        KeyCode::Char('b') if ctrl => -2,
        KeyCode::Char('d') if ctrl => 1,
        KeyCode::Char('u') if ctrl => -1,
        _ => return None,
    })
}

impl App {
    pub fn on_key(&mut self, key: KeyEvent) -> Action {
        let before = self.selected;
        let action = self.on_key_inner(key);
        if self.selected != before {
            self.exec.follow = false; // manual movement ends run-all following
        }
        self.schedule_diagnostics();
        action
    }

    /// Bracketed paste, whole: a key per character would run each one as a
    /// command outside the editor, and cost an nvim round trip each inside.
    pub fn on_paste(&mut self, text: String) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.message = None;
        if let Some(req) = &mut self.stdin_req {
            req.buf.push_str(text.lines().next().unwrap_or(""));
        } else if let Some(p) = &mut self.prompt {
            p.buf.push_str(text.lines().next().unwrap_or(""));
        } else if let Some(editor) = &mut self.editor {
            self.completion = None;
            if let Err(e) = editor.paste(&text) {
                self.nvim_failed(e);
            }
        } else {
            self.message = Some("paste ignored outside a cell (i or A edits it)".into());
        }
    }

    fn on_key_inner(&mut self, key: KeyEvent) -> Action {
        self.message = None;
        self.view.manual_scroll = false; // keyboard nav re-follows the selection
        // scroll keys move through an overlay; anything else closes it
        // (the draw clamps the positions)
        let scroll = scroll_key(key, (self.view.body.height as usize / 2).max(1));
        if let Some(overlay) = &mut self.overlay {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            // false: the key was not for the overlay, so it closes
            let keep = match overlay {
                Overlay::Debug(_) | Overlay::Zoom(_) => false,
                Overlay::Logs(logs) => {
                    // rows up from the newest
                    if let Some(d) = scroll {
                        logs.up = logs.up.saturating_add_signed(d.saturating_neg());
                    }
                    match key.code {
                        KeyCode::Char('w') => logs.nowrap ^= true,
                        KeyCode::Char('h') | KeyCode::Left => {
                            logs.x = logs.x.saturating_sub(LOG_HSTEP)
                        }
                        KeyCode::Char('l') | KeyCode::Right => logs.x += LOG_HSTEP,
                        _ => {}
                    }
                    scroll.is_some()
                        || matches!(
                            key.code,
                            KeyCode::Char('w' | 'h' | 'l') | KeyCode::Left | KeyCode::Right
                        )
                }
                Overlay::Pager(pager) => {
                    if let Some(d) = scroll {
                        pager.top = pager.top.saturating_add_signed(d);
                    }
                    scroll.is_some()
                }
                Overlay::OutputMenu(menu) => {
                    const ITEMS: usize = 10;
                    let mut action_idx = None;
                    let mut close = false;
                    match key.code {
                        KeyCode::Char('j') | KeyCode::Down => {
                            menu.selected = (menu.selected + 1) % ITEMS;
                        }
                        KeyCode::Char('k') | KeyCode::Up => {
                            menu.selected = (menu.selected + ITEMS - 1) % ITEMS;
                        }
                        KeyCode::Enter => action_idx = Some(menu.selected),
                        KeyCode::Char('v') => action_idx = Some(0),
                        KeyCode::Char('t') => action_idx = Some(1),
                        KeyCode::Char('w') => action_idx = Some(2),
                        KeyCode::Char('o') => action_idx = Some(3),
                        KeyCode::Char('Y') => action_idx = Some(4),
                        KeyCode::Char('c') => action_idx = Some(5),
                        KeyCode::Char('p') => action_idx = Some(6),
                        KeyCode::Char('z') => action_idx = Some(7),
                        KeyCode::Char('s') => action_idx = Some(8),
                        KeyCode::Char('i') => action_idx = Some(9),
                        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('O') => {
                            close = true;
                        }
                        _ => {}
                    }
                    let has_image = menu.has_image;
                    if close {
                        self.overlay = None;
                    } else if let Some(idx) = action_idx {
                        self.overlay = None;
                        match idx {
                            0 => self.open_output_view(),
                            1 => self.open_output_view_with(true),
                            2 => self.toggle_output_wrap(),
                            3 => {
                                if let Some(b) = self.rendered.blocks.get_mut(self.selected) {
                                    b.collapsed = !b.collapsed;
                                }
                            }
                            4 => return self.yank_output(),
                            5 => self.clear_outputs(self.selected..self.selected + 1),
                            6 if has_image => self.open_image_popup(),
                            7 if has_image => self.open_zoom_image(),
                            6 | 7 | 9 if !has_image => {
                                self.message = Some("no image output in this cell".into());
                            }
                            8 => self.save_output_text(),
                            9 => self.save_output_image_at(self.selected, 0),
                            _ => {}
                        }
                    }
                    return Action::None;
                }
                Overlay::ImagePopup(popup) => {
                    let n = popup.images.len();
                    let mut zoom_cur = None;
                    let mut save_cur = None;
                    let mut close = false;
                    match key.code {
                        KeyCode::Left
                        | KeyCode::Char('h' | 'k' | 'p')
                        | KeyCode::Up
                        | KeyCode::BackTab
                            if n > 0 =>
                        {
                            popup.selected = (popup.selected + n - 1) % n;
                        }
                        KeyCode::Right
                        | KeyCode::Char('l' | 'j' | 'n')
                        | KeyCode::Down
                        | KeyCode::Tab
                            if n > 0 =>
                        {
                            popup.selected = (popup.selected + 1) % n;
                        }
                        KeyCode::Char(c @ '1'..='9') => {
                            let idx = (c as usize) - ('1' as usize);
                            if idx < n {
                                popup.selected = idx;
                            }
                        }
                        KeyCode::Char('z') if n > 0 => {
                            let item = &popup.images[popup.selected];
                            zoom_cur = self.rendered.fit_protocol(&item.img, self.view.body);
                        }
                        KeyCode::Char('s') if n > 0 => {
                            save_cur = Some((popup.cell, popup.selected));
                        }
                        KeyCode::Esc | KeyCode::Char('q') => close = true,
                        _ => {}
                    }
                    if let Some(proto) = zoom_cur {
                        self.overlay = Some(Overlay::Zoom(proto));
                        self.message = Some("zoom — any key closes".into());
                    } else if let Some((cell, idx)) = save_cur {
                        self.save_output_image_at(cell, idx);
                    } else if close {
                        self.overlay = None;
                    }
                    return Action::None;
                }
                Overlay::OutputView(view) => {
                    view.note = None;
                    let is_csv = view
                        .reps
                        .get(view.rep_idx)
                        .is_some_and(|r| r.kind == crate::ui::OutputRepKind::Csv);
                    match key.code {
                        KeyCode::Enter if view.typing => view.typing = false,
                        KeyCode::Esc if view.typing || !view.filter.is_empty() => {
                            view.typing = false;
                            view.filter.clear();
                            view.match_idx = 0;
                        }
                        KeyCode::Backspace if view.typing => {
                            view.filter.pop();
                            view.match_idx = 0;
                        }
                        KeyCode::Char(c) if view.typing && !ctrl => {
                            view.filter.push(c);
                            view.match_idx = 0;
                            if is_csv {
                                view.csv_row = 0;
                                view.top = 0;
                            }
                        }
                        KeyCode::Char('/') => view.typing = true,
                        KeyCode::Char('m') if view.reps.len() > 1 => {
                            view.rep_idx = (view.rep_idx + 1) % view.reps.len();
                            view.top = 0;
                            view.x = 0;
                            view.match_idx = 0;
                        }
                        KeyCode::Char('#') if !is_csv => {
                            view.line_numbers = !view.line_numbers;
                        }
                        KeyCode::Char('n') if !view.filter.is_empty() => {
                            if is_csv {
                                view.csv_row = view.csv_row.saturating_add(1);
                            } else {
                                view.match_idx = view.match_idx.saturating_add(1);
                            }
                        }
                        KeyCode::Char('N') if !view.filter.is_empty() => {
                            if is_csv {
                                view.csv_row = view.csv_row.saturating_sub(1);
                            } else {
                                view.match_idx = view.match_idx.saturating_sub(1);
                            }
                        }
                        KeyCode::Char('w') if !is_csv => {
                            view.wrap ^= true;
                            view.x = 0;
                        }
                        KeyCode::Char('h') | KeyCode::Left => {
                            if is_csv {
                                view.csv_col = view.csv_col.saturating_sub(1);
                            } else {
                                view.x = view.x.saturating_sub(LOG_HSTEP);
                            }
                        }
                        KeyCode::Char('l') | KeyCode::Right => {
                            if is_csv {
                                view.csv_col += 1;
                            } else {
                                view.x += LOG_HSTEP;
                            }
                        }
                        KeyCode::Char('d') if is_csv => {
                            view.csv_delim = view.csv_delim.next();
                            view.csv_col = 0;
                            view.csv_col_offset = 0;
                            view.csv_sort_col = None;
                            view.csv_sort_order = crate::ui::SortOrder::None;
                        }
                        KeyCode::Char('H') if is_csv => {
                            view.csv_header = !view.csv_header;
                            view.csv_row = 0;
                            view.top = 0;
                        }
                        KeyCode::Char('s') if is_csv => {
                            if view.csv_sort_col == Some(view.csv_col) {
                                view.csv_sort_order = view.csv_sort_order.next();
                                if view.csv_sort_order == crate::ui::SortOrder::None {
                                    view.csv_sort_col = None;
                                }
                            } else {
                                view.csv_sort_col = Some(view.csv_col);
                                view.csv_sort_order = crate::ui::SortOrder::Asc;
                            }
                        }
                        KeyCode::Char('F') => {
                            view.grep_only = !view.grep_only;
                            view.top = 0;
                            view.match_idx = 0;
                            if is_csv {
                                view.note = Some(if view.grep_only {
                                    "filter: active".into()
                                } else {
                                    "filter: normal".into()
                                });
                            }
                        }
                        KeyCode::Char('C') => {
                            view.case_sensitive = !view.case_sensitive;
                            view.match_idx = 0;
                            if is_csv {
                                view.csv_row = 0;
                                view.top = 0;
                            }
                            view.note = Some(if view.case_sensitive {
                                "case: sensitive".into()
                            } else {
                                "case: insensitive".into()
                            });
                        }
                        KeyCode::Char('f') if is_csv => {
                            view.csv_freeze = !view.csv_freeze;
                        }
                        KeyCode::Char('S') if is_csv => {
                            view.csv_stats = !view.csv_stats;
                        }
                        KeyCode::Char('c') => {
                            if is_csv {
                                return self.yank_csv_markdown();
                            }
                            let text = view
                                .reps
                                .get(view.rep_idx)
                                .map(|r| r.raw.clone())
                                .unwrap_or_default();
                            view.note = Some("copied output".into());
                            return Action::Copy(text);
                        }
                        KeyCode::Char('w') | KeyCode::Char('W') => {
                            self.save_active_output_view();
                        }
                        KeyCode::Char('y') if is_csv => {
                            return self.yank_csv_selection(false);
                        }
                        KeyCode::Char('Y') if is_csv => {
                            return self.yank_csv_selection(true);
                        }
                        KeyCode::Char('Y') => return self.yank_output(),
                        KeyCode::Char('p') => self.open_image_popup(),
                        KeyCode::Char('z') => self.open_zoom_image(),
                        KeyCode::Esc | KeyCode::Char('q') => self.overlay = None,
                        _ => {
                            if let Some(d) = scroll {
                                if is_csv {
                                    view.csv_row = view.csv_row.saturating_add_signed(d);
                                } else {
                                    view.top = view.top.saturating_add_signed(d);
                                }
                            }
                        }
                    }
                    return Action::None;
                }
                Overlay::Help(help) => {
                    // `/`: type a filter; Enter keeps it, Esc drops it
                    match key.code {
                        KeyCode::Enter if help.typing => help.typing = false,
                        KeyCode::Esc if help.typing || !help.filter.is_empty() => {
                            *help = Help::default()
                        }
                        KeyCode::Backspace if help.typing => {
                            help.filter.pop();
                        }
                        KeyCode::Char(c) if help.typing && !ctrl => {
                            help.filter.push(c);
                            help.top = 0;
                        }
                        KeyCode::Char('/') => help.typing = true,
                        _ => match scroll {
                            Some(d) => help.top = help.top.saturating_add_signed(d),
                            None => self.overlay = None,
                        },
                    }
                    true
                }
            };
            if !keep {
                self.overlay = None;
            }
            return Action::None;
        }
        if self.stdin_req.is_some() {
            self.on_key_stdin(key);
            return Action::None;
        }
        if self.kernel_pick.is_some() {
            self.on_key_kernel_pick(key);
            return Action::None;
        }
        if self.prompt.is_some() {
            self.on_key_prompt(key);
            return Action::None;
        }
        if let Some(confirm) = self.confirm.take() {
            self.answer(confirm, key);
            return Action::None;
        }
        if self.editor.is_some() {
            self.on_key_edit(key);
            if self.editor.is_some() {
                self.after_edit_key(key);
                self.update_signature(key);
            }
            self.schedule_diagnostics();
            return Action::None;
        }
        self.on_key_notebook(key)
    }

    /// The key answering a pending `Confirm` question.
    fn answer(&mut self, confirm: Confirm, key: KeyEvent) {
        let k = key.code;
        match confirm {
            Confirm::Quit => match k {
                KeyCode::Char('q' | 'd' | '!') => self.discard_quit(),
                KeyCode::Char('s' | 'w') => {
                    if self.save_notebook(false) {
                        self.should_quit = true;
                    }
                }
                KeyCode::Char(':') => {
                    self.prompt = Some(Prompt::new(PromptKind::Command, String::new()));
                }
                _ => self.message = Some("quit cancelled".into()),
            },
            Confirm::Reload => {
                if k == KeyCode::Char('l') {
                    match self.reload() {
                        Ok(()) => self.message = Some("reloaded from disk".into()),
                        Err(e) => self.message = Some(format!("reload failed: {e:#}")),
                    }
                } else {
                    // keep mine: accept the divergence; a plain w now overwrites
                    self.disk_mtime = mtime(&self.path);
                    self.message = Some("keeping this buffer — w will overwrite the file".into());
                }
            }
            Confirm::Restart => match k {
                KeyCode::Char('R') => self.restart_kernel(false),
                KeyCode::Char('a') => self.restart_kernel(true),
                _ => self.message = Some("restart cancelled".into()),
            },
            Confirm::Recover(saved, _) => match k {
                KeyCode::Char('r') => {
                    self.notebook = *saved;
                    self.rendered.rebuild_all(&self.notebook);
                    self.selected = 0;
                    self.undo_stack.clear();
                    self.redo_stack.clear();
                    self.dirty = true; // the sidecar stays until the next save
                    self.message = Some("autosave restored — w writes it to the file".into());
                }
                KeyCode::Char('d') => {
                    let _ = std::fs::remove_file(self.autosave_path());
                    self.message = Some("autosave deleted".into());
                }
                _ => {
                    self.message = Some(
                        "autosave kept — the next autosave (after any change) replaces it".into(),
                    )
                }
            },
            Confirm::OpenUnsaved(path) => match k {
                KeyCode::Char('s') => {
                    if self.save_notebook(false) {
                        self.open_path(path, true);
                    }
                }
                KeyCode::Char('d') => self.open_path(path, true),
                _ => {}
            },
            Confirm::DeletePath(path) => {
                if let KeyCode::Char('y' | 'd') = k {
                    let res = if path.is_dir() {
                        std::fs::remove_dir(&path)
                    } else {
                        std::fs::remove_file(&path)
                    };
                    match res {
                        Ok(()) => {
                            self.tree.refresh();
                            self.message = Some(format!("deleted {}", path.display()));
                        }
                        Err(e) => {
                            self.message = Some(format!("delete failed: {e}"));
                        }
                    }
                }
            }
        }
    }

    /// Keys while a status-line prompt (`/` search, `S` save as) is open.
    fn on_key_prompt(&mut self, key: KeyEvent) {
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // Tab and the arrows walk the `:` completions, as in vim's wildmenu:
        // the chosen one replaces the line
        let step = match key.code {
            _ if prompt.kind != PromptKind::Command => None,
            KeyCode::Tab | KeyCode::Down => Some(1),
            KeyCode::BackTab | KeyCode::Up => Some(-1),
            KeyCode::Char('n') if ctrl => Some(1),
            KeyCode::Char('p') if ctrl => Some(-1),
            _ => None,
        };
        if let Some(step) = step {
            let found = cmd_completions(prompt.typed(), &self.exec.installed);
            if !found.is_empty() {
                let n = found.len() as isize;
                // the first Tab takes the first, the first Shift+Tab the last
                let from =
                    prompt.menu.as_ref().map_or(if step > 0 { -1 } else { 0 }, |m| m.1 as isize);
                let at = (from + step).rem_euclid(n) as usize;
                let typed = prompt.typed().to_string();
                prompt.buf = found[at].0.clone();
                prompt.menu = Some((typed, at));
            }
            return;
        }
        match key.code {
            KeyCode::Esc => self.prompt = None,
            // like vim: backspace on an empty line closes it
            KeyCode::Backspace if prompt.buf.is_empty() => self.prompt = None,
            KeyCode::Backspace => {
                prompt.buf.pop();
                prompt.menu = None;
            }
            KeyCode::Char(c) => {
                prompt.buf.push(c);
                prompt.menu = None;
            }
            KeyCode::Enter => {
                let (kind, buf) = (prompt.kind, prompt.buf.clone());
                match kind {
                    PromptKind::Search => {
                        self.prompt = None;
                        if !buf.is_empty() {
                            self.search = Some(buf);
                            self.find(1);
                        }
                    }
                    PromptKind::SaveAs => {
                        if self.save_as(&buf) {
                            self.prompt = None;
                        }
                    }
                    PromptKind::Command => {
                        self.prompt = None;
                        self.ex_command(&buf);
                    }
                    PromptKind::TreeNew => {
                        self.prompt = None;
                        self.tree_create(&buf);
                    }
                    PromptKind::TreeRename => {
                        self.prompt = None;
                        self.tree_rename(&buf);
                    }
                }
            }
            _ => {}
        }
    }

    /// A `:` command, vim spellings. Inside a cell they act like the nvim
    /// backend's: `:w` saves the notebook and keeps editing, `:q` leaves
    /// the cell, `:wq`/`:x` both. In notebook mode `:q` quits and `:5`
    /// selects cell 5.
    pub(super) fn ex_command(&mut self, cmd: &str) {
        let cmd = cmd.trim();
        let (name, arg) =
            cmd.split_once(char::is_whitespace).map_or((cmd, ""), |(n, a)| (n, a.trim()));
        let force = name.ends_with('!');
        let editing = self.editor.is_some();
        match (name, arg) {
            ("", _) => {}
            ("w" | "w!", "") => {
                self.ex_write(force);
            }
            ("w" | "w!" | "sav" | "saveas", path) => {
                if let Some(src) = self.editor.as_ref().map(|e| e.source()) {
                    self.update_cell_source(src);
                }
                if force {
                    self.overwrite_armed = Some(expand_tilde(path));
                }
                if !self.save_as(path) {
                    self.overwrite_armed = None;
                    self.message = Some(format!("{path} exists — :w! {path} overwrites"));
                }
            }
            ("kernel", name) => self.ask_kernel(name),
            ("rows", n) => match n.parse::<usize>() {
                Ok(rows) if rows > 0 => {
                    crate::ui::set_max_output_rows(Some(rows));
                    self.message = Some(format!("outputs show up to {rows} rows"));
                }
                _ if n.is_empty() => {
                    let rows = crate::ui::set_max_output_rows(None);
                    self.message = Some(format!("outputs show up to {rows} rows (config)"));
                }
                _ => self.message = Some(format!("not a number of rows: {n}")),
            },
            ("delm!", "") => {
                self.marks.clear();
                self.message = Some("all marks deleted".into());
            }
            // a deliberate crash, to check that the terminal comes back and
            // the autosave is offered at the next open (tests/crash.rs)
            ("panic", "") => panic!(":panic"),
            ("delm" | "delmarks", letters) if !letters.is_empty() => {
                self.marks.retain(|c, _| !letters.contains(*c));
            }
            ("theme", arg) => {
                use crate::config::UiThemePreset;
                if arg.eq_ignore_ascii_case("auto") {
                    self.ui_theme = UiThemePreset::Auto;
                    self.rendered.set_syntax_theme(&crate::config::get().theme, &self.notebook);
                    self.message = Some("theme: auto".into());
                } else if crate::ui::find_syntax_theme(arg).is_some() {
                    self.ui_theme = UiThemePreset::from_theme_name(arg);
                    self.rendered.set_syntax_theme(arg, &self.notebook);
                    self.message = Some(format!("theme: {arg}"));
                } else {
                    self.message = Some(
                        "themes: auto, gruvbox-dark, catppuccin-mocha, tokyo-night, nord, minimal-dark, minimal-light, dracula, Solarized (dark), ..."
                            .into(),
                    );
                }
            }
            ("style", arg) => {
                use crate::config::CellStyle;
                match arg {
                    "bordered" => {
                        self.cell_style = CellStyle::Bordered;
                        self.message = Some("cell style: bordered".into());
                    }
                    "gutter" => {
                        self.cell_style = CellStyle::Gutter;
                        self.message = Some("cell style: gutter".into());
                    }
                    "" => {
                        self.cell_style = match self.cell_style {
                            CellStyle::Bordered => CellStyle::Gutter,
                            CellStyle::Gutter => CellStyle::Bordered,
                        };
                        self.message = Some(format!(
                            "cell style: {}",
                            if self.cell_style == CellStyle::Bordered {
                                "bordered"
                            } else {
                                "gutter"
                            }
                        ));
                    }
                    _ => self.message = Some("styles: bordered, gutter".into()),
                }
            }
            ("border", arg) => {
                use crate::config::BorderStyle;
                match arg {
                    "rounded" => {
                        self.border_type = BorderStyle::Rounded;
                        self.message = Some("border: rounded".into());
                    }
                    "plain" => {
                        self.border_type = BorderStyle::Plain;
                        self.message = Some("border: plain".into());
                    }
                    "double" => {
                        self.border_type = BorderStyle::Double;
                        self.message = Some("border: double".into());
                    }
                    "thick" => {
                        self.border_type = BorderStyle::Thick;
                        self.message = Some("border: thick".into());
                    }
                    _ => self.message = Some("borders: rounded, plain, double, thick".into()),
                }
            }
            ("status", arg) => {
                use crate::config::StatusBarMode;
                match arg {
                    "full" => {
                        self.status_bar = StatusBarMode::Full;
                        self.message = Some("status bar: full".into());
                    }
                    "minimal" => {
                        self.status_bar = StatusBarMode::Minimal;
                        self.message = Some("status bar: minimal".into());
                    }
                    "hidden" => {
                        self.status_bar = StatusBarMode::Hidden;
                        self.message = Some("status bar: hidden".into());
                    }
                    _ => self.message = Some("status modes: full, minimal, hidden".into()),
                }
            }
            ("fullscreen" | "fs", "") => self.toggle_fullscreen(),
            ("layout", arg) => {
                use crate::config::FullscreenLayout;
                match arg {
                    "stacked" => self.fullscreen_layout = FullscreenLayout::Stacked,
                    "split" => self.fullscreen_layout = FullscreenLayout::Split,
                    "" => return self.toggle_fullscreen_layout(),
                    _ => {
                        self.message = Some("layouts: stacked, split".into());
                        return;
                    }
                }
                self.message = Some(match self.fullscreen_layout {
                    FullscreenLayout::Stacked => "fullscreen layout: stacked".into(),
                    FullscreenLayout::Split => "fullscreen layout: split".into(),
                });
            }
            ("output", "") => self.open_output_menu(),
            ("hint" | "prefixhint", arg) => {
                use crate::config::PrefixHint;
                match arg {
                    "bottom-right" | "right" | "br" => {
                        self.prefix_hint = PrefixHint::BottomRight;
                    }
                    "bottom-left" | "left" | "bl" => {
                        self.prefix_hint = PrefixHint::BottomLeft;
                    }
                    "off" | "none" => {
                        self.prefix_hint = PrefixHint::Off;
                    }
                    "" => return self.cycle_prefix_hint(),
                    _ => {
                        self.message = Some("prefix hint: bottom-right, bottom-left, off".into());
                        return;
                    }
                }
                self.message = Some(match self.prefix_hint {
                    PrefixHint::BottomRight => "prefix hint: bottom-right".into(),
                    PrefixHint::BottomLeft => "prefix hint: bottom-left".into(),
                    PrefixHint::Off => "prefix hint: off".into(),
                });
            }
            ("ln" | "number" | "linenumbers", "") => self.toggle_line_numbers(),
            ("images", "") => self.toggle_render_images(),
            ("imagepopup" | "popup", "") => self.toggle_image_popup(),
            ("saveimage" | "saveimg", "") => self.save_output_image_at(self.selected, 0),
            ("sql" | "connect", arg) => self.set_sql_connection(arg),
            ("dash", "") => {
                self.dashboard.active = true;
                self.dashboard.selected = 0;
                self.dashboard.recent = crate::app::persist::load_recent_notebooks();
            }
            ("tree", "") => self.toggle_tree(),
            ("q" | "q!" | "quit" | "quit!", "") if editing => self.leave_editor(force),
            ("q" | "quit", "") => self.quit(),
            ("q!" | "quit!" | "qa!" | "qall!", "") => self.discard_quit(),
            ("qa" | "qall", "") => {
                self.leave_editor(false);
                self.quit();
            }
            ("wq" | "wq!" | "x" | "x!", "") => {
                // leave first, so format_on_save also formats this cell
                self.leave_editor(false);
                if self.save_notebook(force) && !editing {
                    self.should_quit = true;
                }
            }
            (n, "") if !editing && n.parse::<usize>().is_ok() => {
                let last = self.notebook.cells.len().saturating_sub(1);
                self.mark_jump();
                self.selected = n.parse::<usize>().unwrap_or(1).saturating_sub(1).min(last);
            }
            _ => self.message = Some(format!("not a command: :{cmd}")),
        }
    }

    /// `:w`: commit the open cell's text (if any), then save.
    fn ex_write(&mut self, force: bool) -> bool {
        match self.editor.as_ref().map(|e| e.source()) {
            Some(src) => self.write_from_editor(src, force),
            None => self.save_notebook(force),
        }
    }

    /// `q`: quit, asking first when there are unsaved changes.
    pub(super) fn quit(&mut self) {
        if self.dirty {
            self.confirm = Some(Confirm::Quit);
        } else {
            // a clean buffer's sidecar holds at most outputs a `.py` can't
            // store; left behind, every later open would offer them back
            let _ = std::fs::remove_file(self.autosave_path());
            self.should_quit = true;
        }
    }

    /// Quit without saving. Removes the autosave sidecar so the next open
    /// does not offer to recover changes the user explicitly discarded
    /// (unlike crashes/signals, which preserve the recovery sidecar).
    pub(super) fn discard_quit(&mut self) {
        let _ = std::fs::remove_file(self.autosave_path());
        self.should_quit = true;
    }

    /// Select the next cell (dir = ±1, wrapping) whose source contains the
    /// query, case-insensitively.
    fn find(&mut self, dir: isize) {
        let Some(q) = self.search.clone() else {
            self.message = Some("no search — / to start one".into());
            return;
        };
        let q = q.to_lowercase();
        let n = self.notebook.cells.len();
        for step in 1..=n.max(1) {
            let i = (self.selected as isize + dir * step as isize).rem_euclid(n.max(1) as isize)
                as usize;
            if self.notebook.cells.get(i).is_some_and(|c| c.source.to_lowercase().contains(&q)) {
                self.mark_jump();
                self.selected = i;
                return;
            }
        }
        self.message = Some(format!("no match: {q}"));
    }

    fn on_key_notebook(&mut self, key: KeyEvent) -> Action {
        if self.tree.open && self.tree.focused {
            return self.on_key_tree(key);
        }
        if self.dashboard.active {
            return self.on_key_dashboard(key);
        }
        if self.visual.is_some()
            && self.pending.is_none()
            && self.count.is_none()
            && page_key(key).is_none() // Ctrl+d pages, `d` deletes
            && let Some(action) = self.on_key_visual(key)
        {
            return action;
        }
        let action = self.on_key_normal(key);
        // motions extend a visual selection; anything else ends it
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let motion = match key.code {
            KeyCode::Char('o' | 'i') => ctrl,
            KeyCode::Char('V' | 'j' | 'k' | 'g' | 'G' | 'n' | 'N' | '0'..='9')
            | KeyCode::Up
            | KeyCode::Down
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::Tab => true,
            _ => page_key(key).is_some(),
        };
        if !motion {
            self.visual = None;
        }
        self.schedule_diagnostics();
        action
    }

    /// Operators on a `V` selection. None: not one, handle the key normally.
    fn on_key_visual(&mut self, key: KeyEvent) -> Option<Action> {
        let r = self.sel_range();
        let mut action = Action::None;
        match key.code {
            KeyCode::Esc | KeyCode::Char('V') => {}
            KeyCode::Char('d' | 'x') => self.delete_cells(r),
            KeyCode::Char('y') => action = self.yank_cells(r),
            // the selection moves along, so J/K repeat
            KeyCode::Char('J') => {
                self.move_cells(r, 1);
                return Some(Action::None);
            }
            KeyCode::Char('K') => {
                self.move_cells(r, -1);
                return Some(Action::None);
            }
            KeyCode::Char('r' | ' ') | KeyCode::Enter => self.run_range(r),
            KeyCode::Char('c') if key.modifiers.is_empty() => self.clear_outputs(r),
            KeyCode::Char('f') => self.message = Some(self.format_cells(r)),
            KeyCode::Char('M') => self.merge_cells(r),
            _ => return None,
        }
        self.visual = None;
        Some(action)
    }

    /// Page keys: select the cell `halves` half screens below the selected
    /// one (negative: above), at least one cell away, and move the view by the
    /// same rows, so the selection keeps its place on screen as the cursor
    /// does in vim. Like there, this is not a jump.
    fn page(&mut self, halves: isize) {
        let rows = halves * (self.view.body.height as isize / 2).max(1);
        // each cell's first row, from the heights of the last draw (a cell
        // not drawn yet: prompt, one line, separator)
        let mut starts = Vec::with_capacity(self.rendered.blocks.len());
        let mut total = 0isize;
        for b in &self.rendered.blocks {
            starts.push(total);
            total += b.last_h.unwrap_or(3) as isize;
        }
        let Some(&from) = starts.get(self.selected) else { return };
        // the cell under the row `rows` away
        let mut to = starts.partition_point(|&s| s <= from + rows).saturating_sub(1);
        if to == self.selected {
            to = if rows > 0 { (to + 1).min(starts.len() - 1) } else { to.saturating_sub(1) };
        }
        // as far as `G` scrolls, not past the end of the notebook
        let end = (total - 1 - self.view.body.height as isize).max(0) as usize;
        self.view.scroll = self.view.scroll.saturating_add_signed(starts[to] - from).min(end);
        self.selected = to;
    }

    fn on_key_normal(&mut self, key: KeyEvent) -> Action {
        let pending = self.pending.take();
        let count = self.count.take();
        let step = count.unwrap_or(1).max(1);
        let last = self.notebook.cells.len().saturating_sub(1);
        // before the plain f / b / d / u below, which ignore Ctrl
        if pending.is_none()
            && let Some(halves) = page_key(key)
        {
            self.page(halves * step as isize);
            return Action::None;
        }
        use super::Prefix;
        match (pending, key.code) {
            (Some(Prefix::Leader), KeyCode::Char(c)) if Some(c) == self.leader => {
                self.run_cell(self.selected);
            }
            (Some(Prefix::Leader), KeyCode::Char('r')) => {
                self.run_cell(self.selected);
                self.selected = (self.selected + 1).min(last);
            }
            (Some(Prefix::Leader), KeyCode::Char('e')) => self.toggle_tree(),
            (Some(Prefix::Leader), KeyCode::Char('/')) => {
                self.prompt = Some(Prompt::new(PromptKind::Search, String::new()))
            }
            (Some(Prefix::Leader), KeyCode::Char('w')) => {
                self.save_notebook(false);
            }
            (Some(Prefix::Leader), KeyCode::Char('q')) => self.quit(),
            (Some(Prefix::Leader), KeyCode::Char('?')) => {
                self.overlay = Some(Overlay::Help(Help::default()))
            }
            (Some(Prefix::Leader), KeyCode::Char(sub @ ('c' | 'k' | 'o' | 'u' | 'z' | 'f'))) => {
                self.pending = Some(Prefix::LeaderSub(sub));
                self.count = count;
            }
            // <leader>c: cell ops
            (Some(Prefix::LeaderSub('c')), KeyCode::Char('a')) => {
                self.insert_cell(self.selected + 1)
            }
            (Some(Prefix::LeaderSub('c')), KeyCode::Char('b')) => self.insert_cell(self.selected),
            (Some(Prefix::LeaderSub('c')), KeyCode::Char('d')) => {
                self.delete_cells(self.selected..self.selected + 1)
            }
            (Some(Prefix::LeaderSub('c')), KeyCode::Char('y')) => {
                return self.yank_cells(self.selected..self.selected + 1);
            }
            (Some(Prefix::LeaderSub('c')), KeyCode::Char('p')) => self.paste(self.selected + 1),
            (Some(Prefix::LeaderSub('c')), KeyCode::Char('P')) => self.paste(self.selected),
            (Some(Prefix::LeaderSub('c')), KeyCode::Char('t')) => self.toggle_type(),
            (Some(Prefix::LeaderSub('c')), KeyCode::Char('f')) => {
                self.message = Some(self.format_cells(self.selected..self.selected + 1));
            }
            (Some(Prefix::LeaderSub('c')), KeyCode::Char('F')) => {
                self.message = Some(self.format_cells(0..self.notebook.cells.len()));
            }
            (Some(Prefix::LeaderSub('c')), KeyCode::Char('m')) => {
                self.merge_cells(self.selected..self.selected + 2)
            }
            (Some(Prefix::LeaderSub('c')), KeyCode::Char('J')) => {
                self.move_cells(self.selected..self.selected + 1, 1);
            }
            (Some(Prefix::LeaderSub('c')), KeyCode::Char('K')) => {
                self.move_cells(self.selected..self.selected + 1, -1);
            }
            // <leader>k: kernel & run
            (Some(Prefix::LeaderSub('k')), KeyCode::Char('r')) => {
                self.run_cell(self.selected);
                self.selected = (self.selected + 1).min(last);
            }
            (Some(Prefix::LeaderSub('k')), KeyCode::Char('x' | 'X')) => {
                self.run_range(0..self.notebook.cells.len())
            }
            (Some(Prefix::LeaderSub('k')), KeyCode::Char('<')) => self.run_range(0..self.selected),
            (Some(Prefix::LeaderSub('k')), KeyCode::Char('>')) => {
                self.run_range(self.selected..self.notebook.cells.len())
            }
            (Some(Prefix::LeaderSub('k')), KeyCode::Char('R')) => self.restart_or_confirm_kernel(),
            (Some(Prefix::LeaderSub('k')), KeyCode::Char('i')) => self.interrupt_kernel(),
            (Some(Prefix::LeaderSub('k')), KeyCode::Char('s')) => self.ask_kernel(""),
            // <leader>o: output & images
            (Some(Prefix::LeaderSub('o')), KeyCode::Char('o')) => self.open_output_menu(),
            (Some(Prefix::LeaderSub('o')), KeyCode::Char('v')) => self.open_output_view(),
            (Some(Prefix::LeaderSub('o')), KeyCode::Char('h')) => self.toggle_collapse_output(),
            (Some(Prefix::LeaderSub('o')), KeyCode::Char('c')) => {
                self.clear_outputs(self.selected..self.selected + 1)
            }
            (Some(Prefix::LeaderSub('o')), KeyCode::Char('C')) => {
                self.clear_outputs(0..self.notebook.cells.len())
            }
            (Some(Prefix::LeaderSub('o')), KeyCode::Char('y')) => return self.yank_output(),
            (Some(Prefix::LeaderSub('o')), KeyCode::Char('p')) => self.open_image_popup(),
            (Some(Prefix::LeaderSub('o')), KeyCode::Char('z')) => self.open_zoom_image(),
            (Some(Prefix::LeaderSub('o')), KeyCode::Char('s')) => {
                self.save_output_image_at(self.selected, 0)
            }
            // <leader>u: ui & toggles
            (Some(Prefix::LeaderSub('u')), KeyCode::Char('f')) => self.toggle_fullscreen(),
            (Some(Prefix::LeaderSub('u')), KeyCode::Char('l')) => self.toggle_fullscreen_layout(),
            (Some(Prefix::LeaderSub('u')), KeyCode::Char('n')) => self.toggle_line_numbers(),
            (Some(Prefix::LeaderSub('u')), KeyCode::Char('i')) => self.toggle_render_images(),
            (Some(Prefix::LeaderSub('u')), KeyCode::Char('p')) => self.toggle_image_popup(),
            (Some(Prefix::LeaderSub('u')), KeyCode::Char('s')) => self.cycle_cell_style(),
            (Some(Prefix::LeaderSub('u')), KeyCode::Char('b')) => self.cycle_border_type(),
            (Some(Prefix::LeaderSub('u')), KeyCode::Char('h')) => self.cycle_prefix_hint(),
            // <leader>z: view, scroll & zoom
            (Some(Prefix::LeaderSub('z')), KeyCode::Char('t')) => {
                self.view.align = Some(Align::Top)
            }
            (Some(Prefix::LeaderSub('z')), KeyCode::Char('z')) => {
                self.view.align = Some(Align::Middle)
            }
            (Some(Prefix::LeaderSub('z')), KeyCode::Char('b')) => {
                self.view.align = Some(Align::Bottom)
            }
            (Some(Prefix::LeaderSub('z')), KeyCode::Char('f')) => self.toggle_fullscreen(),
            (Some(Prefix::LeaderSub('z')), KeyCode::Char('l')) => self.toggle_fullscreen_layout(),
            (Some(Prefix::LeaderSub('z')), KeyCode::Char('i')) => {
                if self.image_popup {
                    self.open_image_popup();
                } else {
                    self.open_zoom_image();
                }
            }
            (Some(Prefix::LeaderSub('z')), KeyCode::Char('p')) => self.open_image_popup(),
            (Some(Prefix::LeaderSub('z')), KeyCode::Char('n')) => self.toggle_native_images(),
            // <leader>f: file & app
            (Some(Prefix::LeaderSub('f')), KeyCode::Char('s')) => {
                self.save_notebook(false);
            }
            (Some(Prefix::LeaderSub('f')), KeyCode::Char('w')) => {
                self.save_notebook(true);
            }
            (Some(Prefix::LeaderSub('f')), KeyCode::Char('a')) => {
                self.overwrite_armed = None;
                self.prompt =
                    Some(Prompt::new(PromptKind::SaveAs, self.path.display().to_string()));
            }
            (Some(Prefix::LeaderSub('f')), KeyCode::Char('l')) => {
                self.overlay = Some(Overlay::Logs(Logs::default()))
            }
            (Some(Prefix::LeaderSub('f')), KeyCode::Char('d')) => return self.open_debug_report(),
            (Some(Prefix::LeaderSub('f')), KeyCode::Char('c')) => {
                self.prompt = Some(Prompt::new(PromptKind::Command, String::new()))
            }
            (Some(Prefix::LeaderSub('f')), KeyCode::Char('q')) => self.quit(),
            (Some(Prefix::Char('d')), KeyCode::Char('d')) => {
                self.delete_cells(self.selected..self.selected + 1)
            }
            (Some(Prefix::Char('y')), KeyCode::Char('y')) => {
                return self.yank_cells(self.selected..self.selected + 1);
            }
            (Some(Prefix::Char('m')), KeyCode::Char(c)) if c.is_ascii_lowercase() => {
                if let Some(id) = self.selected_id() {
                    self.marks.insert(c, id);
                    self.message = Some(format!("mark {c} set ('{c} jumps here)"));
                }
            }
            (Some(Prefix::Char('\'' | '`')), KeyCode::Char(c)) => match self.mark_cell(c) {
                Some(i) => {
                    self.mark_jump();
                    self.selected = i;
                }
                None => self.message = Some(format!("mark {c} not set")),
            },
            (Some(Prefix::Char('z')), KeyCode::Char('t')) => self.view.align = Some(Align::Top),
            (Some(Prefix::Char('z')), KeyCode::Char('z')) => self.view.align = Some(Align::Middle),
            (Some(Prefix::Char('z')), KeyCode::Char('b')) => self.view.align = Some(Align::Bottom),
            (Some(Prefix::Char('z')), KeyCode::Char('f')) => self.toggle_fullscreen(),
            (Some(Prefix::Char('z')), KeyCode::Char('l')) => self.toggle_fullscreen_layout(),
            (Some(Prefix::Char('z')), KeyCode::Char('i')) => {
                if self.image_popup {
                    self.open_image_popup();
                } else {
                    self.open_zoom_image();
                }
            }
            (Some(Prefix::Char('z')), KeyCode::Char('p')) => self.open_image_popup(),
            (Some(Prefix::Char('g')), KeyCode::Char('g')) => {
                self.mark_jump();
                self.selected = count.map_or(0, |c| c.saturating_sub(1).min(last)) // 5gg like 5G
            }
            (Some(Prefix::Char('g')), KeyCode::Char('[')) => {
                if let Some(b) = self.rendered.blocks.get_mut(self.selected) {
                    b.scroll_output(isize::MIN / 2);
                }
            }
            (Some(Prefix::Char('g')), KeyCode::Char(']')) => {
                if let Some(b) = self.rendered.blocks.get_mut(self.selected) {
                    b.scroll_output(isize::MAX / 2);
                }
            }
            (Some(Prefix::Char('g')), KeyCode::Char('l')) => self.toggle_line_numbers(),
            (Some(Prefix::Char('g')), KeyCode::Char('w')) => self.toggle_output_wrap(),
            (Some(Prefix::Char('g')), KeyCode::Char('i')) => self.toggle_render_images(),
            (Some(Prefix::Char('g')), KeyCode::Char('p')) => self.toggle_image_popup(),
            (Some(_), _) => {}
            (None, KeyCode::Char(c)) if Some(c) == self.leader && key.modifiers.is_empty() => {
                self.pending = Some(Prefix::Leader);
                self.count = count;
            }
            (None, KeyCode::Char(c)) if c.is_ascii_digit() => {
                self.count = Some(count.unwrap_or(0) * 10 + (c as usize - '0' as usize));
            }
            (None, code) => match code {
                KeyCode::F(11) => self.toggle_fullscreen(),
                KeyCode::Esc if self.fullscreen => {
                    self.fullscreen = false;
                    self.message = Some("exited fullscreen".into());
                }
                KeyCode::Char('q') => self.quit(),
                KeyCode::Char(':') => {
                    self.prompt = Some(Prompt::new(PromptKind::Command, String::new()))
                }
                KeyCode::Char('w') => {
                    self.save_notebook(false);
                }
                KeyCode::Char('W') => {
                    self.save_notebook(true);
                }
                KeyCode::Char('f') => {
                    self.message = Some(self.format_cells(self.selected..self.selected + 1))
                }
                KeyCode::Char('F') => {
                    self.message = Some(self.format_cells(0..self.notebook.cells.len()))
                }
                KeyCode::Char('S') => {
                    self.overwrite_armed = None;
                    self.prompt =
                        Some(Prompt::new(PromptKind::SaveAs, self.path.display().to_string()));
                }
                KeyCode::Char('j') | KeyCode::Down => {
                    self.selected = (self.selected + step).min(last)
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.selected = self.selected.saturating_sub(step)
                }
                // the cell in $EDITOR (Ctrl+g, as in Claude Code and Codex)
                KeyCode::Char('g') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    return Action::ExternalEdit;
                }
                KeyCode::Char('g') => {
                    self.pending = Some(Prefix::Char('g'));
                    self.count = count; // keep it for 5gg
                }
                KeyCode::Home => {
                    self.mark_jump();
                    self.selected = 0
                }
                // `G` = last cell, `5G` = cell 5 (1-based, like vim)
                KeyCode::Char('G') | KeyCode::End => {
                    self.mark_jump();
                    self.selected = count.map_or(last, |c| c.saturating_sub(1).min(last))
                }
                // jump list; terminals without the kitty protocol send Ctrl+i as Tab
                KeyCode::Char('o') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.jump_older()
                }
                KeyCode::Char('i') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.step_jump(1)
                }
                KeyCode::Tab => self.step_jump(1),
                KeyCode::Char('d') => self.pending = Some(Prefix::Char('d')),
                KeyCode::Char('y') => self.pending = Some(Prefix::Char('y')),
                KeyCode::Char('/') => {
                    self.prompt = Some(Prompt::new(PromptKind::Search, String::new()))
                }
                KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.toggle_tree();
                }
                KeyCode::Char('h')
                    if key.modifiers.contains(KeyModifiers::CONTROL) && self.tree.open =>
                {
                    self.tree.focused = true;
                }
                KeyCode::Char('n') => self.find(1),
                KeyCode::Char('N') => self.find(-1),
                KeyCode::Char('u') => self.undo(),
                KeyCode::Char('r') if key.modifiers.contains(KeyModifiers::CONTROL) => self.redo(),
                KeyCode::Char('c') if key.modifiers.is_empty() => {
                    self.clear_outputs(self.selected..self.selected + 1)
                }
                KeyCode::Char('C') => self.clear_outputs(0..self.notebook.cells.len()),
                KeyCode::Char('M') => self.merge_cells(self.selected..self.selected + 2),
                KeyCode::Char('o') => {
                    if let Some(b) = self.rendered.blocks.get_mut(self.selected) {
                        b.collapsed = !b.collapsed;
                    }
                }
                KeyCode::Char('[') => {
                    let n = count.unwrap_or(1) as isize;
                    if let Some(b) = self.rendered.blocks.get_mut(self.selected) {
                        b.scroll_output(-n);
                    }
                }
                KeyCode::Char(']') => {
                    let n = count.unwrap_or(1) as isize;
                    if let Some(b) = self.rendered.blocks.get_mut(self.selected) {
                        b.scroll_output(n);
                    }
                }
                KeyCode::Char('{') => {
                    if crate::ui::output_wrap() {
                        self.message = Some("output wrap is on — press gw to unwrap".into());
                    } else if let Some(b) = self.rendered.blocks.get_mut(self.selected) {
                        b.scroll_output_x(-8);
                    }
                }
                KeyCode::Char('}') => {
                    if crate::ui::output_wrap() {
                        self.message = Some("output wrap is on — press gw to unwrap".into());
                    } else if let Some(b) = self.rendered.blocks.get_mut(self.selected) {
                        b.scroll_output_x(8);
                    }
                }
                // run all / all above / selected + below
                KeyCode::Char('X') => self.run_range(0..self.notebook.cells.len()),
                // run in place (Ctrl+Enter is the same, where terminals report it)
                KeyCode::Char(' ') => self.run_cell(self.selected),
                KeyCode::Char('<') => self.run_range(0..self.selected),
                KeyCode::Char('>') => self.run_range(self.selected..self.notebook.cells.len()),
                // edit
                KeyCode::Enter if key.modifiers.is_empty() => self.open_editor(false),
                KeyCode::Char('i') => self.open_editor(true),
                KeyCode::Char('A') => {
                    self.open_editor(false);
                    if let Some(editor) = &mut self.editor {
                        editor.append_end();
                    }
                }
                // run (Shift+Enter / Ctrl+Enter need the kitty keyboard protocol)
                KeyCode::Enter | KeyCode::Char('r') => {
                    self.run_cell(self.selected);
                    if key.code == KeyCode::Char('r') || key.modifiers.contains(KeyModifiers::SHIFT)
                    {
                        self.selected = (self.selected + 1).min(last);
                    }
                }
                // cell ops
                KeyCode::Char('a') => self.insert_cell(self.selected + 1),
                KeyCode::Char('b') => self.insert_cell(self.selected),
                KeyCode::Char('p') => self.paste(self.selected + 1),
                KeyCode::Char('P') => self.paste(self.selected),
                KeyCode::Char('V') => self.visual = Some(self.selected),
                KeyCode::Char('J') => {
                    self.move_cells(self.selected..self.selected + 1, 1);
                }
                KeyCode::Char('K') => {
                    self.move_cells(self.selected..self.selected + 1, -1);
                }
                KeyCode::Char('t') => self.toggle_type(),
                KeyCode::Char('m') => self.pending = Some(Prefix::Char('m')),
                KeyCode::Char('\'') => self.pending = Some(Prefix::Char('\'')),
                KeyCode::Char('`') => self.pending = Some(Prefix::Char('`')),
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    for (_, tx) in self.exec.native_interrupt.drain() {
                        let _ = tx.send(());
                    }
                    if let Some(k) = &self.exec.kernel {
                        k.interrupt();
                        self.message = Some("interrupt sent".into());
                    } else if !self.exec.running.is_empty() {
                        self.message = Some("interrupt sent".into());
                    }
                }
                // a live kernel holds state worth a confirmation; a dead one not
                KeyCode::Char('R') if self.exec.kernel.is_none() && !self.exec.kernel_starting => {
                    self.restart_kernel(false)
                }
                KeyCode::Char('R') => self.confirm = Some(Confirm::Restart),
                KeyCode::Char('?') => self.overlay = Some(Overlay::Help(Help::default())),
                KeyCode::Char('O') => self.open_output_menu(),
                KeyCode::Char('L') => self.overlay = Some(Overlay::Logs(Logs::default())),
                KeyCode::Char('D') => {
                    let text = self.debug_report();
                    log::info!(target: "debug", "{}", text.replace('\n', " | "));
                    self.overlay = Some(Overlay::Debug(text.clone()));
                    self.message = Some("debug info copied to clipboard".into());
                    return Action::Copy(text);
                }
                KeyCode::Char('Y') => return self.yank_output(),
                KeyCode::Char('z') => self.pending = Some(Prefix::Char('z')),
                KeyCode::Char('Z') => {
                    if let Some(cell) = self.notebook.cells.get(self.selected) {
                        let native = self.rendered.toggle_full_images(self.selected, cell);
                        self.message = Some(if native {
                            "images pixel for pixel — Z scales them again".into()
                        } else {
                            "images at their display size again".into()
                        });
                    }
                }
                _ => {}
            },
        }
        Action::None
    }

    fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
        self.view.scroll = 0;
        self.message = Some(if self.fullscreen {
            "fullscreen cell — zl toggles layout, zf or Esc exits".into()
        } else {
            "exited fullscreen".into()
        });
    }

    fn toggle_fullscreen_layout(&mut self) {
        use crate::config::FullscreenLayout;
        self.fullscreen_layout = match self.fullscreen_layout {
            FullscreenLayout::Stacked => FullscreenLayout::Split,
            FullscreenLayout::Split => FullscreenLayout::Stacked,
        };
        self.message = Some(match self.fullscreen_layout {
            FullscreenLayout::Stacked => "fullscreen layout: stacked".into(),
            FullscreenLayout::Split => "fullscreen layout: split".into(),
        });
    }

    fn cycle_cell_style(&mut self) {
        use crate::config::CellStyle;
        self.cell_style = match self.cell_style {
            CellStyle::Bordered => CellStyle::Gutter,
            CellStyle::Gutter => CellStyle::Bordered,
        };
        self.message = Some(format!(
            "cell style: {}",
            if self.cell_style == CellStyle::Bordered { "bordered" } else { "gutter" }
        ));
    }

    fn cycle_border_type(&mut self) {
        use crate::config::BorderStyle;
        self.border_type = match self.border_type {
            BorderStyle::Rounded => BorderStyle::Plain,
            BorderStyle::Plain => BorderStyle::Double,
            BorderStyle::Double => BorderStyle::Thick,
            BorderStyle::Thick => BorderStyle::Rounded,
        };
        self.message = Some(match self.border_type {
            BorderStyle::Rounded => "border: rounded".into(),
            BorderStyle::Plain => "border: plain".into(),
            BorderStyle::Double => "border: double".into(),
            BorderStyle::Thick => "border: thick".into(),
        });
    }

    fn cycle_prefix_hint(&mut self) {
        use crate::config::PrefixHint;
        self.prefix_hint = match self.prefix_hint {
            PrefixHint::BottomRight => PrefixHint::BottomLeft,
            PrefixHint::BottomLeft => PrefixHint::Off,
            PrefixHint::Off => PrefixHint::BottomRight,
        };
        self.message = Some(match self.prefix_hint {
            PrefixHint::BottomRight => "prefix hint: bottom-right".into(),
            PrefixHint::BottomLeft => "prefix hint: bottom-left".into(),
            PrefixHint::Off => "prefix hint: off".into(),
        });
    }

    fn restart_or_confirm_kernel(&mut self) {
        if self.exec.kernel.is_none() && !self.exec.kernel_starting {
            self.restart_kernel(false);
        } else {
            self.confirm = Some(Confirm::Restart);
        }
    }

    fn interrupt_kernel(&mut self) {
        for (_, tx) in self.exec.native_interrupt.drain() {
            let _ = tx.send(());
        }
        if let Some(k) = &self.exec.kernel {
            k.interrupt();
            self.message = Some("interrupt sent".into());
        } else if !self.exec.running.is_empty() {
            self.message = Some("interrupt sent".into());
        }
    }

    fn toggle_collapse_output(&mut self) {
        if let Some(b) = self.rendered.blocks.get_mut(self.selected) {
            b.collapsed = !b.collapsed;
        }
    }

    fn toggle_native_images(&mut self) {
        if let Some(cell) = self.notebook.cells.get(self.selected) {
            let native = self.rendered.toggle_full_images(self.selected, cell);
            self.message = Some(if native {
                "images pixel for pixel — Z scales them again".into()
            } else {
                "images at their display size again".into()
            });
        }
    }

    fn open_debug_report(&mut self) -> Action {
        let text = self.debug_report();
        log::info!(target: "debug", "{}", text.replace('\n', " | "));
        self.overlay = Some(Overlay::Debug(text.clone()));
        self.message = Some("debug info copied to clipboard".into());
        Action::Copy(text)
    }

    fn toggle_line_numbers(&mut self) {
        self.show_line_numbers = !self.show_line_numbers;
        self.message = Some(if self.show_line_numbers {
            "line numbers on".into()
        } else {
            "line numbers off".into()
        });
    }

    pub(super) fn toggle_output_wrap(&mut self) {
        let on = crate::ui::set_output_wrap(Some(!crate::ui::output_wrap()));
        if on {
            for b in &mut self.rendered.blocks {
                b.out_x = 0;
            }
        }
        self.message = Some(if on { "output wrap on".into() } else { "output wrap off (use { } to pan)".into() });
    }

    fn toggle_render_images(&mut self) {
        self.render_images = !self.render_images;
        self.message = Some(if self.render_images {
            "image rendering on".into()
        } else {
            "image rendering off".into()
        });
    }

    fn toggle_image_popup(&mut self) {
        self.image_popup = !self.image_popup;
        self.message = Some(if self.image_popup {
            "image popup mode on (image[1, 2] · zi/zp views)".into()
        } else {
            "image popup mode off (inline images)".into()
        });
    }

    pub(super) fn open_zoom_image(&mut self) {
        self.overlay = self
            .notebook
            .cells
            .get(self.selected)
            .and_then(|c| self.rendered.zoom_image(c, self.view.body))
            .map(Overlay::Zoom);
        self.message = Some(match self.overlay {
            Some(_) => "zoom — any key closes".into(),
            None if !self.rendered.has_picker() => {
                "image zoom needs terminal graphics (omit --no-images)".into()
            }
            None => "no image output in this cell".into(),
        });
    }

    pub(super) fn open_image_popup(&mut self) {
        let Some(cell) = self.notebook.cells.get(self.selected) else { return };
        let running = self.exec.running.values().any(|&c| c == self.selected);
        let has_image =
            cell.outputs.iter().flatten().any(|o| crate::ui::output_image_mime(o).is_some());
        if !has_image {
            if running {
                self.overlay = Some(Overlay::ImagePopup(ImagePopup {
                    cell: self.selected,
                    images: Vec::new(),
                    selected: 0,
                }));
            } else {
                self.message = Some("no image output in this cell".into());
            }
            return;
        }
        if !self.rendered.has_picker() {
            self.message = Some("image popup needs terminal graphics (omit --no-images)".into());
            return;
        }
        let images = self.rendered.collect_popup_images(cell);
        if images.is_empty() {
            self.message = Some("failed to decode output image".into());
            return;
        }
        self.overlay =
            Some(Overlay::ImagePopup(ImagePopup { cell: self.selected, images, selected: 0 }));
    }

    fn on_key_dashboard(&mut self, key: KeyEvent) -> Action {
        let total = self.dashboard.total_items();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('j') | KeyCode::Down if total > 0 => {
                self.dashboard.selected = (self.dashboard.selected + 1) % total;
            }
            KeyCode::Char('k') | KeyCode::Up if total > 0 => {
                self.dashboard.selected = (self.dashboard.selected + total - 1) % total;
            }
            KeyCode::Char('n') if ctrl => {
                self.toggle_tree();
            }
            KeyCode::Char('n') | KeyCode::Esc => {
                self.dashboard.active = false;
            }
            KeyCode::Char('?') => self.overlay = Some(Overlay::Help(Help::default())),
            KeyCode::Char('q') => self.quit(),
            KeyCode::Char('e') if !ctrl => {
                self.toggle_tree();
            }
            KeyCode::Char(':') => {
                self.prompt = Some(Prompt::new(PromptKind::Command, String::new()));
            }
            KeyCode::Char(c @ '1'..='9') if !ctrl => {
                let idx = (c as usize) - ('1' as usize);
                if let Some(p) = self.dashboard.recent.get(idx).cloned() {
                    self.open_path(p, false);
                }
            }
            KeyCode::Enter => {
                let sel = self.dashboard.selected;
                let n_actions = crate::ui::DASH_ACTIONS.len();
                if sel == 0 {
                    self.dashboard.active = false;
                } else if sel == 1 {
                    self.toggle_tree();
                } else if sel == 2 {
                    self.overlay = Some(Overlay::Help(Help::default()));
                } else if sel == 3 {
                    self.quit();
                } else if let Some(p) = self.dashboard.recent.get(sel - n_actions).cloned() {
                    self.open_path(p, false);
                }
            }
            _ => {}
        }
        Action::None
    }

    pub(super) fn toggle_tree(&mut self) {
        self.tree.open = !self.tree.open;
        self.tree.focused = self.tree.open;
        if self.tree.open {
            self.tree.refresh();
        }
    }

    fn on_key_tree(&mut self, key: KeyEvent) -> Action {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.tree.typing_filter {
            match key.code {
                KeyCode::Esc => {
                    self.tree.typing_filter = false;
                    self.tree.filter.clear();
                    self.tree.refresh();
                }
                KeyCode::Enter => {
                    self.tree.typing_filter = false;
                }
                KeyCode::Backspace => {
                    self.tree.filter.pop();
                    self.tree.refresh();
                }
                KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                    self.tree.filter.push(c);
                    self.tree.refresh();
                }
                _ => {}
            }
            return Action::None;
        }
        if self.pending == Some(super::Prefix::Leader) {
            self.pending = None;
            if key.code == KeyCode::Char('e') {
                self.toggle_tree();
            }
            return Action::None;
        }
        if !ctrl
            && !key.modifiers.contains(KeyModifiers::ALT)
            && matches!(key.code, KeyCode::Char(c) if Some(c) == self.leader)
        {
            self.pending = Some(super::Prefix::Leader);
            return Action::None;
        }
        match key.code {
            KeyCode::Char('n') if ctrl => self.toggle_tree(),
            KeyCode::Char('l') if ctrl => self.tree.focused = false,
            KeyCode::Tab => self.tree.focused = false,
            KeyCode::Esc => {
                if !self.tree.filter.is_empty() {
                    self.tree.filter.clear();
                    self.tree.refresh();
                } else {
                    self.tree.focused = false;
                }
            }
            KeyCode::Char('q') => {
                self.tree.open = false;
                self.tree.focused = false;
            }
            KeyCode::Char('j') | KeyCode::Down if !self.tree.entries.is_empty() => {
                self.tree.selected = (self.tree.selected + 1).min(self.tree.entries.len() - 1);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.tree.selected = self.tree.selected.saturating_sub(1);
            }
            KeyCode::Char('g') | KeyCode::Home => self.tree.selected = 0,
            KeyCode::Char('G') | KeyCode::End => {
                self.tree.selected = self.tree.entries.len().saturating_sub(1);
            }
            KeyCode::Enter => self.activate_tree_selected(),
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Char(' ') => {
                if self.tree.selected_node().is_some_and(|n| n.is_dir) {
                    self.tree.toggle_dir(self.tree.selected);
                } else if key.code != KeyCode::Char(' ') {
                    self.activate_tree_selected();
                }
            }
            KeyCode::Char('h') | KeyCode::Left => self.tree.collapse_or_parent(),
            KeyCode::Char('H') => {
                self.tree.show_hidden = !self.tree.show_hidden;
                self.tree.refresh();
            }
            KeyCode::Char('I') => {
                self.tree.respect_gitignore = !self.tree.respect_gitignore;
                self.tree.refresh();
            }
            KeyCode::Char('R') => {
                self.tree.refresh();
                self.message = Some("tree refreshed".into());
            }
            KeyCode::Char('/') => {
                self.tree.typing_filter = true;
            }
            KeyCode::Char('a') => {
                self.prompt = Some(Prompt::new(PromptKind::TreeNew, String::new()));
            }
            KeyCode::Char('r') | KeyCode::Char('e') => {
                if let Some(name) = self.tree.selected_node().map(|n| n.name.clone()) {
                    self.prompt = Some(Prompt::new(PromptKind::TreeRename, name));
                }
            }
            KeyCode::Char('d') => {
                if let Some(path) = self.tree.selected_node().map(|n| n.path.clone()) {
                    self.confirm = Some(Confirm::DeletePath(path));
                }
            }
            KeyCode::Char('y') => {
                if let Some((path, name)) =
                    self.tree.selected_node().map(|n| (n.path.clone(), n.name.clone()))
                {
                    self.tree.clipboard =
                        Some(crate::ui::TreeClipboard { path, op: crate::ui::TreeClipOp::Copy });
                    self.message = Some(format!("yanked {name}"));
                }
            }
            KeyCode::Char('x') => {
                if let Some((path, name)) =
                    self.tree.selected_node().map(|n| (n.path.clone(), n.name.clone()))
                {
                    self.tree.clipboard =
                        Some(crate::ui::TreeClipboard { path, op: crate::ui::TreeClipOp::Cut });
                    self.message = Some(format!("cut {name}"));
                }
            }
            KeyCode::Char('p') => self.tree_paste(),
            KeyCode::Char('Y') => {
                if let Some(path) = self.tree.selected_node().map(|n| n.path.display().to_string())
                {
                    self.message = Some(format!("copied path {path}"));
                    return Action::Copy(path);
                }
            }
            KeyCode::Char(':') => {
                self.prompt = Some(Prompt::new(PromptKind::Command, String::new()));
            }
            KeyCode::Char('?') => {
                self.overlay = Some(Overlay::Help(Help::default()));
            }
            _ => {}
        }
        Action::None
    }

    pub(super) fn activate_tree_selected(&mut self) {
        let Some(node) = self.tree.selected_node().cloned() else { return };
        if node.is_dir {
            self.tree.toggle_dir(self.tree.selected);
            return;
        }
        let ext = node.path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ext == "ipynb" || (ext == "py" && is_percent_notebook(&node.path)) {
            self.open_path(node.path, false);
            return;
        }
        const MAX_PREVIEW: usize = 256 * 1024;
        match std::fs::read(&node.path) {
            Ok(bytes) if bytes.len() > MAX_PREVIEW => {
                self.message = Some(format!("{} is too large to preview", node.name));
            }
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => {
                    self.overlay =
                        Some(Overlay::Pager(Pager { title: node.name, text, top: 0 }));
                }
                Err(_) => self.message = Some(format!("{} is not UTF-8 text", node.name)),
            },
            Err(e) => self.message = Some(format!("open failed: {e}")),
        }
    }

    pub(super) fn tree_create(&mut self, raw: &str) {
        let rel = raw.trim();
        if rel.is_empty() {
            return;
        }
        let base = match self.tree.selected_node() {
            Some(n) if n.is_dir => n.path.clone(),
            Some(n) => n.path.parent().map(PathBuf::from).unwrap_or_else(|| self.tree.root.clone()),
            None => self.tree.root.clone(),
        };
        let is_dir = rel.ends_with('/') || rel.ends_with(std::path::MAIN_SEPARATOR);
        let clean = rel.trim_end_matches(['/', '\\']);
        let target = base.join(clean);
        if target.exists() {
            self.message = Some(format!("{clean} already exists"));
            return;
        }
        let res: anyhow::Result<()> = if is_dir {
            std::fs::create_dir_all(&target).map_err(Into::into)
        } else {
            if let Some(p) = target.parent() {
                let _ = std::fs::create_dir_all(p);
            }
            if target.extension().and_then(|e| e.to_str()) == Some("ipynb") {
                crate::notebook::Notebook::new_empty().save(&target)
            } else {
                std::fs::File::create(&target).map(|_| ()).map_err(Into::into)
            }
        };
        match res {
            Ok(()) => {
                self.tree.expanded.insert(base);
                self.tree.refresh();
                if let Some(idx) = self.tree.entries.iter().position(|e| e.path == target) {
                    self.tree.selected = idx;
                }
                self.message = Some(format!("created {clean}"));
            }
            Err(e) => self.message = Some(format!("create failed: {e}")),
        }
    }

    pub(super) fn tree_rename(&mut self, raw: &str) {
        let new_name = raw.trim();
        if new_name.is_empty() {
            return;
        }
        let Some(node) = self.tree.selected_node().cloned() else { return };
        let Some(parent) = node.path.parent() else { return };
        let target = parent.join(new_name);
        match std::fs::rename(&node.path, &target) {
            Ok(()) => {
                self.tree.refresh();
                if let Some(idx) = self.tree.entries.iter().position(|e| e.path == target) {
                    self.tree.selected = idx;
                }
                self.message = Some(format!("renamed to {new_name}"));
            }
            Err(e) => self.message = Some(format!("rename failed: {e}")),
        }
    }

    pub(super) fn tree_paste(&mut self) {
        let Some(clip) = self.tree.clipboard.clone() else {
            self.message = Some("nothing yanked or cut".into());
            return;
        };
        if !clip.path.exists() {
            self.tree.clipboard = None;
            self.message = Some("source no longer exists".into());
            return;
        }
        let Some(file_name) = clip.path.file_name().map(std::ffi::OsStr::to_os_string) else {
            return;
        };
        let target_dir = match self.tree.selected_node() {
            Some(n) if n.is_dir => n.path.clone(),
            Some(n) => n.path.parent().map(PathBuf::from).unwrap_or_else(|| self.tree.root.clone()),
            None => self.tree.root.clone(),
        };
        if clip.path.is_dir() && target_dir.starts_with(&clip.path) {
            self.message = Some("cannot paste a folder into itself".into());
            return;
        }
        let dest = match clip.op {
            crate::ui::TreeClipOp::Cut => {
                let d = target_dir.join(&file_name);
                if d == clip.path {
                    self.tree.clipboard = None;
                    self.message = Some("already in target folder".into());
                    return;
                }
                if d.exists() {
                    self.message = Some(format!("{} already exists", file_name.to_string_lossy()));
                    return;
                }
                d
            }
            crate::ui::TreeClipOp::Copy => unique_copy_dest(&target_dir, &file_name),
        };

        let res = match clip.op {
            crate::ui::TreeClipOp::Cut => std::fs::rename(&clip.path, &dest),
            crate::ui::TreeClipOp::Copy => {
                if clip.path.is_dir() {
                    copy_dir_all(&clip.path, &dest)
                } else {
                    std::fs::copy(&clip.path, &dest).map(|_| ())
                }
            }
        };
        match res {
            Ok(()) => {
                self.tree.clipboard = None;
                self.tree.expanded.insert(target_dir);
                self.tree.refresh();
                if let Some(idx) = self.tree.entries.iter().position(|e| e.path == dest) {
                    self.tree.selected = idx;
                }
                let verb = if clip.op == crate::ui::TreeClipOp::Cut { "moved" } else { "copied" };
                let name = dest.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
                self.message = Some(format!("{verb} {name}"));
            }
            Err(e) => self.message = Some(format!("paste failed: {e}")),
        }
    }

    pub(super) fn set_sql_connection(&mut self, arg: &str) {
        let arg = arg.trim();
        if arg.is_empty() {
            let active = self
                .sql_dsn
                .as_deref()
                .or(crate::config::get().sql.default_dsn.as_deref())
                .unwrap_or("sqlite:///:memory:");
            let (dialect, _) = crate::magic::detect_dialect(
                &crate::magic::expand_env_vars(
                    crate::config::get().sql.connections.get(active).map(String::as_str).unwrap_or(active),
                ),
            );
            self.message = Some(format!("sql: {active} ({})", dialect.label()));
            return;
        }
        if matches!(arg, "reset" | "disconnect" | "off") {
            self.sql_dsn = None;
            self.message = Some("sql connection reset to default".into());
            return;
        }
        self.sql_dsn = Some(arg.to_string());
        let resolved = crate::config::get()
            .sql
            .connections
            .get(arg)
            .map(String::as_str)
            .unwrap_or(arg);
        let (dialect, target) =
            crate::magic::detect_dialect(&crate::magic::expand_env_vars(resolved));
        self.ensure_sql_schema(dialect, &target);
        self.message = Some(format!("sql connected: {arg} ({})", dialect.label()));
    }

    pub(super) fn open_output_menu(&mut self) {
        let Some(cell) = self.notebook.cells.get(self.selected) else { return };
        let block = self.rendered.blocks.get(self.selected);
        let has_image =
            cell.outputs.iter().flatten().any(|o| crate::ui::output_image_mime(o).is_some());
        self.overlay = Some(Overlay::OutputMenu(OutputMenu {
            selected: 0,
            has_image,
            collapsed: block.is_some_and(|b| b.collapsed),
            out_lines: block.map_or(0, |b| b.out_len()),
        }));
    }

    pub(super) fn open_output_view(&mut self) {
        self.open_output_view_with(false);
    }

    pub(super) fn open_output_view_with(&mut self, prefer_csv: bool) {
        let mut reps = self
            .notebook
            .cells
            .get(self.selected)
            .map(crate::ui::collect_output_reps)
            .unwrap_or_default();
        if prefer_csv
            && !reps.iter().any(|r| r.kind == crate::ui::OutputRepKind::Csv)
            && let Some(raw) = reps
                .iter()
                .find(|r| r.kind == crate::ui::OutputRepKind::Plain)
                .map(|r| r.raw.clone())
        {
            reps.push(crate::ui::OutputRep {
                label: "csv",
                kind: crate::ui::OutputRepKind::Csv,
                raw,
            });
        }
        let rep_idx = reps.iter().position(|r| r.kind == crate::ui::OutputRepKind::Csv).unwrap_or(0);
        self.overlay = Some(Overlay::OutputView(OutputView {
            wrap: crate::config::get().ui.output_wrap,
            reps,
            rep_idx,
            ..OutputView::default()
        }));
    }

    fn prepare_csv_view_table(view: &OutputView) -> Option<crate::ui::CsvTable> {
        let raw = view.reps.get(view.rep_idx).map(|r| r.raw.as_str()).unwrap_or("");
        let mut table = crate::ui::parse_csv(raw, view.csv_delim, view.csv_header)?;
        if !view.filter.is_empty() {
            let headers = table.headers.clone();
            table.rows.retain(|r| {
                crate::ui::matches_csv_filter(
                    &headers,
                    r,
                    &view.filter,
                    view.case_sensitive,
                    view.csv_col,
                )
            });
        }
        if let Some(sc) = view.csv_sort_col
            && sc < table.ncols()
        {
            match view.csv_sort_order {
                crate::ui::SortOrder::Asc => {
                    table.rows.sort_by(|a, b| crate::ui::compare_cells(&a[sc], &b[sc]));
                }
                crate::ui::SortOrder::Desc => {
                    table.rows.sort_by(|a, b| crate::ui::compare_cells(&b[sc], &a[sc]));
                }
                crate::ui::SortOrder::None => {}
            }
        }
        Some(table)
    }

    fn yank_csv_markdown(&mut self) -> Action {
        let Some(Overlay::OutputView(view)) = &mut self.overlay else {
            return Action::None;
        };
        let Some(table) = Self::prepare_csv_view_table(view) else {
            return Action::None;
        };
        let md = crate::ui::table_to_markdown(&table, 200);
        let n = table.nrows().min(200);
        view.note = Some(format!("copied {n} rows as markdown"));
        Action::Copy(md)
    }

    fn save_active_output_view(&mut self) {
        let Some(Overlay::OutputView(view)) = &mut self.overlay else {
            return;
        };
        let rep = view.reps.get(view.rep_idx);
        let (ext, content) = match rep.map(|r| (r.kind, r.raw.as_str())) {
            Some((crate::ui::OutputRepKind::Csv, _)) => {
                let Some(table) = Self::prepare_csv_view_table(view) else {
                    view.note = Some("nothing to save".into());
                    return;
                };
                ("csv", crate::ui::table_to_csv(&table))
            }
            Some((crate::ui::OutputRepKind::Json, raw)) => ("json", raw.to_string()),
            Some((crate::ui::OutputRepKind::Markdown, raw)) => ("md", raw.to_string()),
            Some((_, raw)) => ("txt", raw.to_string()),
            None => {
                view.note = Some("nothing to save".into());
                return;
            }
        };
        let dest = std::env::temp_dir()
            .join(format!("jotter-output-cell-{}.{ext}", self.selected + 1));
        match std::fs::write(&dest, content) {
            Ok(()) => view.note = Some(format!("saved {}", dest.display())),
            Err(e) => view.note = Some(format!("save failed: {e}")),
        }
    }

    fn yank_csv_selection(&mut self, whole_row: bool) -> Action {
        let Some(Overlay::OutputView(view)) = &mut self.overlay else {
            return Action::None;
        };
        let Some(table) = Self::prepare_csv_view_table(view) else {
            return Action::None;
        };
        let Some(row) = table.rows.get(view.csv_row.min(table.rows.len().saturating_sub(1))) else {
            view.note = Some("no row to copy".into());
            return Action::None;
        };
        let copied = if whole_row {
            row.join(&table.delimiter.to_string())
        } else {
            row.get(view.csv_col.min(table.ncols().saturating_sub(1)))
                .cloned()
                .unwrap_or_default()
        };
        view.note = Some(if whole_row { "copied row".into() } else { "copied cell".into() });
        Action::Copy(copied)
    }

    fn save_output_text(&mut self) {
        let text = self.output_text(self.selected);
        if text.is_empty() {
            self.message = Some("no text output to save".into());
            return;
        }
        let dir = self.path.parent().filter(|p| !p.as_os_str().is_empty());
        let name = format!("jotter-output-cell-{}.txt", self.selected + 1);
        let dest = dir.map_or_else(|| PathBuf::from(&name), |d| d.join(&name));
        match std::fs::write(&dest, text) {
            Ok(()) => self.message = Some(format!("output saved to {}", dest.display())),
            Err(e) => self.message = Some(format!("save output failed: {e}")),
        }
    }

    fn save_output_image_at(&mut self, cell_idx: usize, img_idx: usize) {
        let Some(cell) = self.notebook.cells.get(cell_idx) else { return };
        let found =
            cell.outputs.iter().flatten().filter_map(crate::ui::output_image_bytes).nth(img_idx);
        let Some((ext, bytes)) = found else {
            self.message = Some("no image output in this cell".into());
            return;
        };
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let dest = std::env::temp_dir().join(format!("jotter-cell-{}-{ts}.{ext}", cell_idx + 1));
        match std::fs::write(&dest, bytes) {
            Ok(()) => self.message = Some(format!("image saved to {}", dest.display())),
            Err(e) => self.message = Some(format!("save image failed: {e}")),
        }
    }
}

fn is_percent_notebook(path: &std::path::Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|s| {
        s.lines().any(|l| {
            let t = l.trim_start();
            t == "# %%" || t.starts_with("# %% ") || t.starts_with("#%%")
        })
    })
}

fn unique_copy_dest(dir: &std::path::Path, file_name: &std::ffi::OsStr) -> PathBuf {
    let candidate = dir.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let p = std::path::Path::new(file_name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("copy");
    let ext = p.extension().and_then(|e| e.to_str());
    for n in 1..1000 {
        let suffix = if n == 1 { "_copy".to_string() } else { format!("_copy{n}") };
        let name = match ext {
            Some(e) => format!("{stem}{suffix}.{e}"),
            None => format!("{stem}{suffix}"),
        };
        let next = dir.join(name);
        if !next.exists() {
            return next;
        }
    }
    candidate
}

fn copy_dir_all(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}
