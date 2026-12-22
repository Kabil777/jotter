//! NvimTree-style project file explorer sidebar.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use unicode_width::UnicodeWidthStr;

use super::theme::UiTheme;

pub const TREE_W: u16 = 30;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeClipOp {
    Copy,
    Cut,
}

#[derive(Clone, Debug)]
pub struct TreeClipboard {
    pub path: PathBuf,
    pub op: TreeClipOp,
}

#[derive(Clone, Debug)]
pub struct TreeNode {
    pub depth: usize,
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_expanded: bool,
}

pub struct ProjectTree {
    pub open: bool,
    pub focused: bool,
    pub root: PathBuf,
    pub expanded: HashSet<PathBuf>,
    pub entries: Vec<TreeNode>,
    pub selected: usize,
    pub scroll: usize,
    pub show_hidden: bool,
    pub respect_gitignore: bool,
    pub filter: String,
    pub typing_filter: bool,
    pub clipboard: Option<TreeClipboard>,
}

impl ProjectTree {
    pub fn new(root: PathBuf) -> Self {
        let mut expanded = HashSet::new();
        expanded.insert(root.clone());
        let mut tree = Self {
            open: false,
            focused: false,
            root,
            expanded,
            entries: Vec::new(),
            selected: 0,
            scroll: 0,
            show_hidden: false,
            respect_gitignore: true,
            filter: String::new(),
            typing_filter: false,
            clipboard: None,
        };
        tree.refresh();
        tree
    }

    pub fn selected_node(&self) -> Option<&TreeNode> {
        self.entries.get(self.selected)
    }

    pub fn toggle_dir(&mut self, idx: usize) {
        let Some(node) = self.entries.get(idx) else { return };
        if !node.is_dir {
            return;
        }
        let path = node.path.clone();
        if !self.expanded.remove(&path) {
            self.expanded.insert(path);
        }
        self.refresh();
    }

    pub fn collapse_or_parent(&mut self) {
        let Some(node) = self.entries.get(self.selected).cloned() else { return };
        if node.is_dir && node.is_expanded {
            self.expanded.remove(&node.path);
            self.refresh();
            return;
        }
        if let Some(parent) = node.path.parent()
            && let Some(pidx) = self.entries.iter().position(|e| e.path == parent)
        {
            self.selected = pidx;
        }
    }

    pub fn refresh(&mut self) {
        let prev_path = self.entries.get(self.selected).map(|e| e.path.clone());
        let ignored = if self.respect_gitignore {
            load_gitignore_patterns(&self.root)
        } else {
            Vec::new()
        };
        let mut out = Vec::new();
        let needle = self.filter.to_ascii_lowercase();
        self.scan_dir(&self.root, 0, &ignored, &needle, &mut out);
        self.entries = out;
        if let Some(prev) = prev_path
            && let Some(pos) = self.entries.iter().position(|e| e.path == prev)
        {
            self.selected = pos;
        } else {
            self.selected = self.selected.min(self.entries.len().saturating_sub(1));
        }
    }

    fn scan_dir(
        &self,
        dir: &Path,
        depth: usize,
        ignored: &[String],
        needle: &str,
        out: &mut Vec<TreeNode>,
    ) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut children: Vec<(bool, String, PathBuf)> = rd
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if !self.show_hidden && name.starts_with('.') {
                    return None;
                }
                if self.respect_gitignore && is_ignored(&name, ignored) {
                    return None;
                }
                let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
                Some((is_dir, name, e.path()))
            })
            .collect();
        // Directories first, then case-insensitive alphabetical.
        children.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.to_ascii_lowercase().cmp(&b.1.to_ascii_lowercase()))
        });

        for (is_dir, name, path) in children {
            let is_expanded = is_dir && self.expanded.contains(&path);
            let matches_filter =
                needle.is_empty() || name.to_ascii_lowercase().contains(needle);
            if needle.is_empty() || is_dir || matches_filter {
                out.push(TreeNode { depth, name, path: path.clone(), is_dir, is_expanded });
            }
            if is_expanded {
                self.scan_dir(&path, depth + 1, ignored, needle, out);
            }
        }
    }
}

fn load_gitignore_patterns(root: &Path) -> Vec<String> {
    let mut pats = vec![
        ".git".into(),
        "target".into(),
        "node_modules".into(),
        ".venv".into(),
        "__pycache__".into(),
    ];
    if let Ok(text) = std::fs::read_to_string(root.join(".gitignore")) {
        for line in text.lines() {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') || t.starts_with('!') {
                continue;
            }
            pats.push(t.trim_start_matches('/').trim_end_matches('/').to_string());
        }
    }
    pats
}

fn is_ignored(name: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|p| {
        if let Some(ext) = p.strip_prefix("*.") {
            name.ends_with(&format!(".{ext}"))
        } else {
            name == p
        }
    })
}

fn file_badge(name: &str, is_dir: bool, is_expanded: bool, theme: &UiTheme) -> (&'static str, Style) {
    if is_dir {
        return (
            if is_expanded { "▾ " } else { "▸ " },
            Style::new().fg(theme.accent).add_modifier(Modifier::BOLD),
        );
    }
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("");
    match ext {
        "ipynb" => ("󰠮 ", Style::new().fg(theme.code).add_modifier(Modifier::BOLD)),
        "py" => ("py ", Style::new().fg(theme.markdown)),
        "sql" => ("sq ", Style::new().fg(theme.accent)),
        "csv" | "tsv" => ("cs ", Style::new().fg(theme.raw)),
        "md" => ("md ", Style::new().fg(theme.markdown)),
        "toml" | "json" | "yaml" | "yml" => ("cf ", Style::new().fg(theme.muted)),
        _ => ("·  ", Style::new().fg(theme.muted)),
    }
}

pub(super) fn draw_tree(
    frame: &mut Frame,
    area: Rect,
    tree: &mut ProjectTree,
    active_path: &Path,
    theme: &UiTheme,
) {
    if area.width < 8 || area.height < 4 {
        return;
    }
    let border_st = if tree.focused {
        Style::new().fg(theme.border_active).add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(theme.border)
    };
    let inner_w = area.width.saturating_sub(1) as usize;
    let total_h = area.height as usize;
    let has_filter = tree.typing_filter || !tree.filter.is_empty();
    let list_rows = total_h.saturating_sub(2 + usize::from(has_filter));

    if list_rows > 0 {
        if tree.selected < tree.scroll {
            tree.scroll = tree.selected;
        } else if tree.selected >= tree.scroll + list_rows {
            tree.scroll = tree.selected + 1 - list_rows;
        }
    }
    tree.scroll = tree.scroll.min(tree.entries.len().saturating_sub(list_rows));

    let mut lines: Vec<Line<'static>> = Vec::with_capacity(total_h);
    let root_name = tree
        .root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| tree.root.display().to_string());
    let flags = format!(
        "{}{}",
        if tree.show_hidden { "H" } else { "" },
        if !tree.respect_gitignore { "I" } else { "" }
    );
    let hdr_text = if flags.is_empty() {
        format!(" {root_name}")
    } else {
        format!(" {root_name} [{flags}]")
    };
    let hdr_clip: String = hdr_text.chars().take(inner_w).collect();
    let hdr_pad = inner_w.saturating_sub(hdr_clip.chars().count());
    lines.push(Line::from(vec![
        Span::styled(
            format!("{hdr_clip}{}", " ".repeat(hdr_pad)),
            Style::new().fg(theme.accent).add_modifier(Modifier::BOLD),
        ),
        Span::styled("│", border_st),
    ]));

    if has_filter {
        let f_txt = if tree.typing_filter {
            format!(" /{}▏", tree.filter)
        } else {
            format!(" /{}", tree.filter)
        };
        let f_clip: String = f_txt.chars().take(inner_w).collect();
        let f_pad = inner_w.saturating_sub(f_clip.chars().count());
        lines.push(Line::from(vec![
            Span::styled(format!("{f_clip}{}", " ".repeat(f_pad)), Style::new().fg(theme.mark)),
            Span::styled("│", border_st),
        ]));
    }

    let sel_bg = theme.panel_sel;
    let active_abs = (!active_path.as_os_str().is_empty())
        .then(|| std::path::absolute(active_path).unwrap_or_else(|_| active_path.to_path_buf()));

    for row_i in 0..list_rows {
        let idx = tree.scroll + row_i;
        let Some(node) = tree.entries.get(idx) else {
            lines.push(Line::from(vec![
                Span::raw(" ".repeat(inner_w)),
                Span::styled("│", border_st),
            ]));
            continue;
        };
        let is_sel = idx == tree.selected;
        let is_active = active_abs.as_ref().is_some_and(|a| {
            std::path::absolute(&node.path).is_ok_and(|p| p == *a)
        });
        let clip_op = tree.clipboard.as_ref().filter(|c| c.path == node.path).map(|c| &c.op);
        let indent = "  ".repeat(node.depth.min(6));
        let (badge, badge_st) = file_badge(&node.name, node.is_dir, node.is_expanded, theme);
        let mark = if is_active { "● " } else { "" };
        let used_prefix = 1 + indent.len() + badge.width() + mark.width();
        let avail_name = inner_w.saturating_sub(used_prefix);
        let mut name_str: String = node.name.chars().take(avail_name).collect();
        if node.name.chars().count() > avail_name && avail_name > 1 {
            name_str.pop();
            name_str.push('…');
        }
        let pad = inner_w.saturating_sub(used_prefix + name_str.width());
        let mut name_st = if node.is_dir {
            Style::new().fg(theme.accent).add_modifier(Modifier::BOLD)
        } else if is_active {
            Style::new().fg(theme.kernel_idle).add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        match clip_op {
            Some(TreeClipOp::Copy) => {
                name_st = name_st.fg(theme.kernel_idle).add_modifier(Modifier::UNDERLINED);
            }
            Some(TreeClipOp::Cut) => {
                name_st = name_st.fg(theme.kernel_busy).add_modifier(Modifier::UNDERLINED);
            }
            None => {}
        }
        let mut row_spans = vec![
            Span::raw(format!(" {indent}")),
            Span::styled(badge, badge_st),
            Span::styled(mark, Style::new().fg(theme.kernel_idle)),
            Span::styled(format!("{name_str}{}", " ".repeat(pad)), name_st),
        ];
        if is_sel {
            let st = match (tree.focused, sel_bg) {
                (true, Some(bg)) => Style::new().bg(bg).add_modifier(Modifier::BOLD),
                (true, None) => Style::new().add_modifier(Modifier::REVERSED),
                (false, Some(bg)) => Style::new().bg(bg),
                (false, None) => Style::new().add_modifier(Modifier::DIM | Modifier::REVERSED),
            };
            for sp in &mut row_spans {
                sp.style = sp.style.patch(st);
            }
        }
        row_spans.push(Span::styled("│", border_st));
        lines.push(Line::from(row_spans));
    }

    let hint = " H hid · I ign · a/e/d · y/x/p";
    let h_clip: String = hint.chars().take(inner_w).collect();
    let h_pad = inner_w.saturating_sub(h_clip.chars().count());
    lines.push(Line::from(vec![
        Span::styled(format!("{h_clip}{}", " ".repeat(h_pad)), Style::new().fg(theme.muted)),
        Span::styled("│", border_st),
    ]));

    let mut p = Paragraph::new(lines);
    if let Some(bg) = theme.panel_bg {
        p = p.style(Style::new().bg(bg));
    }
    frame.render_widget(p, area);
}
