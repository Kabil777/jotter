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
            return Action::None;
        }
        if self.tree.open && self.tree.focused {
            return self.on_key_tree(key);
        }
        if self.dashboard.active {
            return self.on_key_dashboard(key);
        }
        self.on_key_notebook(key)
    }

    /// The key answering a pending `Confirm` question.
    fn answer(&mut self, confirm: Confirm, key: KeyEvent) {
        let k = key.code;
        match confirm {
            Confirm::Quit => match k {
                KeyCode::Char('q') => self.discard_quit(),
                KeyCode::Char('s') | KeyCode::Char('w') => {
                    if self.save_notebook(false) {
                        self.should_quit = true;
                    }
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
            Confirm::OpenUnsaved(path) => {
                if let KeyCode::Char('d') = k {
                    self.open_path(path, true);
                }
            }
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
                        Err(e) => self.message = Some(format!("delete failed: {e}")),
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
            ("dash", "") => {
                self.dashboard.active = true;
                self.dashboard.selected = 0;
                self.dashboard.recent = crate::app::persist::load_recent_notebooks();
            }
            ("tree", "") => self.toggle_tree(),
            ("q" | "q!", "") if editing => self.leave_editor(force),
            ("q", "") => self.quit(),
            ("q!" | "qa!", "") => self.discard_quit(),
            ("qa", "") => {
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

    /// Quit without saving. The autosave stays behind as a safety net, but
    /// a scratchpad's goes, like vim's `:q!` dropping a no-name swap file
    /// (else every later `jotter` would offer to restore the throwaway).
    fn discard_quit(&mut self) {
        if self.is_scratch() {
            let _ = std::fs::remove_file(self.autosave_path());
        }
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
        match (pending, key.code) {
            (Some('d'), KeyCode::Char('d')) => self.delete_cells(self.selected..self.selected + 1),
            (Some('y'), KeyCode::Char('y')) => {
                return self.yank_cells(self.selected..self.selected + 1);
            }
            (Some('m'), KeyCode::Char(c)) if c.is_ascii_lowercase() => {
                if let Some(id) = self.selected_id() {
                    self.marks.insert(c, id);
                    self.message = Some(format!("mark {c} set ('{c} jumps here)"));
                }
            }
            (Some('\'' | '`'), KeyCode::Char(c)) => match self.mark_cell(c) {
                Some(i) => {
                    self.mark_jump();
                    self.selected = i;
                }
                None => self.message = Some(format!("mark {c} not set")),
            },
            (Some('z'), KeyCode::Char('t')) => self.view.align = Some(Align::Top),
            (Some('z'), KeyCode::Char('z')) => self.view.align = Some(Align::Middle),
            (Some('z'), KeyCode::Char('b')) => self.view.align = Some(Align::Bottom),
            (Some('z'), KeyCode::Char('i')) => {
                self.overlay = self
                    .notebook
                    .cells
                    .get(self.selected)
                    .and_then(|c| self.rendered.zoom_image(c, self.view.body))
                    .map(Overlay::Zoom);
                self.message = Some(match self.overlay {
                    Some(_) => "zoom — any key closes".into(),
                    None => "no image output in this cell".into(),
                });
            }
            (Some('g'), KeyCode::Char('g')) => {
                self.mark_jump();
                self.selected = count.map_or(0, |c| c.saturating_sub(1).min(last)) // 5gg like 5G
            }
            (Some(_), _) => {}
            (None, KeyCode::Char(c)) if c.is_ascii_digit() => {
                self.count = Some(count.unwrap_or(0) * 10 + (c as usize - '0' as usize));
            }
            (None, code) => match code {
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
                    self.pending = Some('g');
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
                KeyCode::Tab if self.tree.open => self.tree.focused = true,
                KeyCode::Tab => self.step_jump(1),
                KeyCode::Char('h') if key.modifiers.contains(KeyModifiers::CONTROL) && self.tree.open => {
                    self.tree.focused = true;
                }
                KeyCode::Char('n') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.toggle_tree();
                }
                KeyCode::Char('d') => self.pending = Some('d'),
                KeyCode::Char('y') => self.pending = Some('y'),
                KeyCode::Char('/') => {
                    self.prompt = Some(Prompt::new(PromptKind::Search, String::new()))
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
                    if let Some(b) = self.rendered.blocks.get_mut(self.selected) {
                        b.scroll_output(-1);
                    }
                }
                KeyCode::Char(']') => {
                    if let Some(b) = self.rendered.blocks.get_mut(self.selected) {
                        b.scroll_output(1);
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
                KeyCode::Char('m') => self.pending = Some('m'),
                KeyCode::Char('\'') => self.pending = Some('\''),
                KeyCode::Char('`') => self.pending = Some('`'),
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    if let Some(k) = &self.exec.kernel {
                        k.interrupt();
                        self.message = Some("interrupt sent".into());
                    }
                }
                // a live kernel holds state worth a confirmation; a dead one not
                KeyCode::Char('R') if self.exec.kernel.is_none() && !self.exec.kernel_starting => {
                    self.restart_kernel(false)
                }
                KeyCode::Char('R') => self.confirm = Some(Confirm::Restart),
                KeyCode::Char('?') => self.overlay = Some(Overlay::Help(Help::default())),
                KeyCode::Char('L') => self.overlay = Some(Overlay::Logs(Logs::default())),
                KeyCode::Char('D') => {
                    let text = self.debug_report();
                    log::info!(target: "debug", "{}", text.replace('\n', " | "));
                    self.overlay = Some(Overlay::Debug(text.clone()));
                    self.message = Some("debug info copied to clipboard".into());
                    return Action::Copy(text);
                }
                KeyCode::Char('Y') => return self.yank_output(),
                KeyCode::Char('z') => self.pending = Some('z'),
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
            KeyCode::Tab if self.tree.open => self.tree.focused = true,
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
                    self.overlay = Some(Overlay::Pager(Pager {
                        title: node.name,
                        text,
                        top: 0,
                        preview: true,
                    }));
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
