//! Mouse: wheel scrolling and clicks.

use super::*;

impl App {
    pub fn on_mouse(&mut self, mouse: MouseEvent) {
        let wheel: isize = match mouse.kind {
            MouseEventKind::ScrollUp => -3,
            MouseEventKind::ScrollDown => 3,
            _ => 0,
        };
        // an overlay or a question owns the screen; keys close it
        match &mut self.overlay {
            Some(Overlay::Pager(Pager { top, .. }) | Overlay::Help(Help { top, .. })) => {
                return *top = top.saturating_add_signed(wheel);
            }
            Some(Overlay::Logs(logs)) => {
                logs.up = logs.up.saturating_add_signed(-wheel);
                match mouse.kind {
                    MouseEventKind::ScrollLeft => logs.x = logs.x.saturating_sub(LOG_HSTEP),
                    MouseEventKind::ScrollRight => logs.x += LOG_HSTEP,
                    _ => {}
                }
                return;
            }
            Some(Overlay::OutputView(view)) => {
                let is_csv = view
                    .reps
                    .get(view.rep_idx)
                    .is_some_and(|r| r.kind == crate::ui::OutputRepKind::Csv);
                if is_csv {
                    view.csv_row = view.csv_row.saturating_add_signed(wheel);
                    match mouse.kind {
                        MouseEventKind::ScrollLeft => {
                            view.csv_col = view.csv_col.saturating_sub(1);
                        }
                        MouseEventKind::ScrollRight => view.csv_col += 1,
                        _ => {}
                    }
                } else {
                    view.top = view.top.saturating_add_signed(wheel);
                    match mouse.kind {
                        MouseEventKind::ScrollLeft => view.x = view.x.saturating_sub(LOG_HSTEP),
                        MouseEventKind::ScrollRight => view.x += LOG_HSTEP,
                        _ => {}
                    }
                }
                return;
            }
            Some(
                Overlay::Debug(_)
                | Overlay::Zoom(_)
                | Overlay::ImagePopup(_)
                | Overlay::OutputMenu(_),
            ) => return,
            None if self.confirm.is_some() => return,
            None => {}
        }
        if matches!(
            mouse.kind,
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown | MouseEventKind::Down(_)
        ) {
            self.exec.follow = false; // manual movement
        }
        match mouse.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                if self.view.tree_area.contains((mouse.column, mouse.row).into()) {
                    let delta: isize = if mouse.kind == MouseEventKind::ScrollUp { -3 } else { 3 };
                    let max_scroll = self.tree.entries.len().saturating_sub(1);
                    self.tree.scroll = self.tree.scroll.saturating_add_signed(delta).min(max_scroll);
                    return;
                }
                let delta: isize = if mouse.kind == MouseEventKind::ScrollUp { -3 } else { 3 };
                // Scroll latching: ticks less than a pause apart form one
                // gesture, and the gesture keeps its initial target — a view
                // scroll is never captured by an output that merely slides
                // under the pointer. A fresh gesture re-decides from hover.
                const GESTURE_GAP: std::time::Duration = std::time::Duration::from_millis(400);
                let mut target = self
                    .view
                    .wheel_latch
                    .filter(|(t, _)| t.elapsed() < GESTURE_GAP)
                    .map(|(_, tgt)| tgt)
                    .unwrap_or_else(|| {
                        match self
                            .view
                            .body
                            .contains((mouse.column, mouse.row).into())
                            .then(|| self.view.hit.get((mouse.row - self.view.body.y) as usize))
                            .flatten()
                        {
                            Some(&Hit { cell, kind: HitKind::Output })
                                if cell == self.selected
                                    && self
                                        .rendered
                                        .blocks
                                        .get(cell)
                                        .is_some_and(|b| b.output_scrollable()) =>
                            {
                                WheelTarget::Output(cell)
                            }
                            _ => WheelTarget::View,
                        }
                    });
                if let WheelTarget::Output(cell) = target {
                    let out_delta = delta.signum() * 2;
                    if cell == self.selected
                        && let Some(b) = self.rendered.blocks.get_mut(cell)
                        && b.output_scrollable()
                    {
                        b.scroll_output(out_delta);
                    } else {
                        target = WheelTarget::View;
                    }
                }
                if target == WheelTarget::View {
                    self.view.scroll = self
                        .view
                        .scroll
                        .saturating_add_signed(delta)
                        .min(self.view.content_lines.saturating_sub(1));
                    self.view.manual_scroll = true;
                }
                self.view.wheel_latch = Some((Instant::now(), target));
            }
            MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight => {
                let hdelta: isize = if mouse.kind == MouseEventKind::ScrollLeft { -4 } else { 4 };
                if let Some(&Hit { cell, kind: HitKind::Output }) = self
                    .view
                    .body
                    .contains((mouse.column, mouse.row).into())
                    .then(|| self.view.hit.get((mouse.row - self.view.body.y) as usize))
                    .flatten()
                    && let Some(b) = self.rendered.blocks.get_mut(cell)
                {
                    b.scroll_output_x(hdelta);
                }
            }
            MouseEventKind::Down(MouseButton::Left) => self.click(mouse.column, mouse.row),
            _ => {}
        }
    }

    fn click(&mut self, x: u16, y: u16) {
        if self.view.tree_area.contains((x, y).into()) {
            self.tree.focused = true;
            let double = self
                .view
                .last_click
                .take()
                .is_some_and(|(t, px, py)| t.elapsed().as_millis() < 400 && px == x && py == y);
            self.view.last_click = Some((Instant::now(), x, y));
            let has_filter = self.tree.typing_filter || !self.tree.filter.is_empty();
            let entry_start_y = self.view.tree_area.y + 1 + u16::from(has_filter);
            let hint_y = self.view.tree_area.y + self.view.tree_area.height.saturating_sub(1);
            if y >= entry_start_y && y < hint_y {
                let idx = self.tree.scroll + (y - entry_start_y) as usize;
                if idx < self.tree.entries.len() {
                    self.tree.selected = idx;
                    if self.tree.entries[idx].is_dir || double {
                        self.activate_tree_selected();
                    }
                }
            }
            return;
        }
        let body = self.view.body;
        if y < body.y || y >= body.y + body.height || x < body.x {
            return;
        }
        self.tree.focused = false;
        // hit map is window-relative (only visible rows are materialized)
        let Some(&Hit { cell, kind }) = self.view.hit.get((y - body.y) as usize) else {
            return;
        };
        let double = self
            .view
            .last_click
            .take()
            .is_some_and(|(t, px, py)| t.elapsed().as_millis() < 400 && px == x && py == y);
        self.view.last_click = Some((Instant::now(), x, y));

        if self.editor.is_some() && cell != self.selected {
            self.commit_editor();
        }
        self.visual = None;
        self.selected = cell;
        self.view.manual_scroll = true; // a click never scrolls the view
        match kind {
            HitKind::Source { line: row, col: col0 } => {
                // markdown renders rich when not edited: a single click only
                // selects; a double click opens the raw source at the line
                let is_md =
                    self.notebook.cells.get(cell).is_some_and(|c| c.cell_type == "markdown");
                if is_md && !double && self.editor.is_none() {
                    return;
                }
                let is_code = self.notebook.cells.get(cell).is_some_and(|c| c.cell_type == "code");
                let ln_w = if is_code {
                    crate::ui::line_number_width(self.show_line_numbers, &self.notebook)
                } else {
                    0
                };
                let left =
                    crate::ui::chrome_left(self.cell_style, crate::config::get().ui.cell_padding)
                        + ln_w;
                let col = col0 + (x - body.x).saturating_sub(left) as usize;
                match &mut self.editor {
                    Some(editor) => editor.click(row, col, double),
                    None => {
                        let Some(cell) = self.notebook.cells.get(self.selected) else {
                            return;
                        };
                        let source = cell.source.clone();
                        let mut editor = self.make_backend(&source, false);
                        editor.click(row, col, double);
                        self.editor = Some(editor);
                    }
                }
            }
            // double click on rendered markdown / prompt / output: edit raw
            HitKind::Other | HitKind::Output if double && self.editor.is_none() => {
                self.open_editor(false)
            }
            HitKind::Other | HitKind::Output => {}
        }
    }
}
