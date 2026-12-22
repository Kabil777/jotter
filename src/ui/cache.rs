//! The render cache: one `CellBlock` per cell, built lazily and evicted by budget.

use ansi_to_tui::IntoText;
use base64::Engine;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use ratatui_image::{
    picker::{Capability, Picker, ProtocolType},
    protocol::kitty::Kitty,
    sliced::{SignedPosition, SlicedImage, SlicedProtocol},
};
use serde_json::Value;
use syntect::{
    easy::HighlightLines,
    highlighting::{Theme, ThemeSet},
    parsing::{SyntaxDefinition, SyntaxReference, SyntaxSet, SyntaxSetBuilder},
    util::LinesWithEndings,
};
use unicode_width::UnicodeWidthChar;

use super::{
    ERROR_STYLE, GUTTER, OUTPUT_STYLE, STDERR_STYLE,
    block::{CellBlock, InlineImage, KITTY_TRANSMIT, KittyImage, queue_kitty_transmit},
    max_image_rows,
};
use crate::notebook::{Cell, Notebook, join_multiline};

/// Rendered content (see `CellBlock::cost`) kept before the least recently
/// seen cells are evicted. A notebook within it renders each cell once.
const RENDER_BUDGET: usize = 64 << 20;

#[cfg(test)]
thread_local! {
    /// Full cell renders, counted for the tests. Per thread, so per test:
    /// tests that run at the same time don't count into each other.
    pub(super) static RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct ReuseBlock {
    src: Option<(Vec<Line<'static>>, Vec<InlineImage>, Vec<usize>)>,
    out_imgs: Vec<InlineImage>,
}

fn cell_src_hash(cell: &Cell) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    cell.cell_type.hash(&mut h);
    cell.source.hash(&mut h);
    if cell.cell_type == "markdown"
        && let Some(att) = cell.extra.get("attachments")
    {
        att.to_string().hash(&mut h);
    }
    h.finish()
}

fn output_image_hash(output: &Value, full: bool, width: u16, max_rows: u16) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    full.hash(&mut h);
    width.hash(&mut h);
    max_rows.hash(&mut h);
    if let Some(meta) = output.get("metadata") {
        meta.to_string().hash(&mut h);
    }
    if let Some(data) = output.get("data") {
        for mime in ["image/png", "image/jpeg", "image/gif", "image/svg+xml"] {
            if let Some(v) = data.get(mime) {
                mime.hash(&mut h);
                join_multiline(v).hash(&mut h);
                break;
            }
        }
    }
    h.finish()
}

pub struct Rendered {
    pub(super) syntaxes: Syntaxes,
    pub(super) theme: Theme,
    pub(super) ui_theme: super::theme::UiTheme,
    pub(super) picker: Option<Picker>,
    /// Notebook directory: markdown image paths resolve relative to it.
    pub(super) dir: std::path::PathBuf,
    /// Code-cell language (syntect token: "python", "r", ...), from the
    /// notebook's language_info / kernelspec metadata.
    pub(super) lang: String,
    /// The kernel's pygments_lexer and codemirror_mode: tried when no syntax
    /// knows `lang` (a kernel for a language without a grammar names a close one).
    pub(super) lang_hints: Vec<String>,
    /// Body width blocks are wrapped to (0 until the first draw).
    pub(super) width: u16,
    pub(super) src_chrome: u16,
    pub(super) out_chrome: u16,
    /// 40% of viewport height cap for inline/output images (0 = unset).
    pub(super) max_view_img_rows: u16,
    /// Whether images (plots, markdown images, rendered math) are rendered.
    pub(super) render_images: bool,
    /// Record captured output images as `image[1, 2]` placeholders and view via popup.
    pub(super) image_popup: bool,
    /// Cached highlighted+wrapped live editor buffer `(src, lang, line_count, visual, wrap_w, wrapped)`.
    #[allow(clippy::type_complexity)]
    pub(super) editor_cache: Option<(
        String,
        String,
        usize,
        Option<(crate::nvim::ModeKind, (usize, usize), (usize, usize))>,
        u16,
        super::block::Wrapped,
    )>,
    /// Background syntax warmup completion flags (starts true unless
    /// `warmup_syntaxes` is launched).
    md_ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
    code_ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub blocks: Vec<CellBlock>,
    /// Frames drawn, for the blocks' `seen`.
    pub(super) frame: u64,
}

/// Kernel language recorded in the notebook: language_info.name (written by
/// jupyter from the kernel), else kernelspec.language, else python.
pub fn notebook_language(nb: &Notebook) -> String {
    let meta = nb.extra.get("metadata");
    let get = |a: &str, b: &str| meta?.get(a)?.get(b)?.as_str().map(str::to_lowercase);
    get("language_info", "name")
        .or_else(|| get("kernelspec", "language"))
        .unwrap_or_else(|| "python".into())
}

/// Raw cell destined for latex (nbconvert convention: metadata.format mime).
pub fn is_latex_raw(cell: &Cell) -> bool {
    cell.cell_type == "raw"
        && cell
            .extra
            .get("metadata")
            .and_then(|m| m.get("format"))
            .and_then(Value::as_str)
            .is_some_and(|f| f.contains("latex"))
}

/// Highlighting hints in a language_info besides its name: pygments_lexer,
/// then codemirror_mode (a string or {"name": ...}).
fn lexer_hints(info: Option<&Value>) -> Vec<String> {
    let Some(info) = info else { return Vec::new() };
    let mut hints = Vec::new();
    if let Some(p) = info.get("pygments_lexer").and_then(Value::as_str) {
        hints.push(p.to_lowercase());
    }
    let mode = info.get("codemirror_mode");
    if let Some(m) = mode.and_then(|m| m.as_str().or_else(|| m.get("name")?.as_str())) {
        hints.push(m.to_lowercase());
    }
    hints
}

/// `$XDG_CONFIG_HOME/jotter/syntaxes` (default `~/.config/jotter/syntaxes`):
/// extra `.sublime-syntax` grammars, as bat reads them. None in tests, so they
/// never depend on the user's config.
fn user_syntax_dir() -> Option<std::path::PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::config::path().and_then(|p| Some(p.parent()?.join("syntaxes")))
}

static BUNDLED_SYNTAXES: std::sync::OnceLock<SyntaxSet> = std::sync::OnceLock::new();
static DEFAULT_THEMES: std::sync::OnceLock<ThemeSet> = std::sync::OnceLock::new();
static EXTRA_THEMES: std::sync::OnceLock<two_face::theme::EmbeddedLazyThemeSet> =
    std::sync::OnceLock::new();
static TOKYO_NIGHT_THEME: std::sync::OnceLock<Theme> = std::sync::OnceLock::new();

const TOKYO_NIGHT_TMTHEME: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>name</key><string>Tokyo Night</string>
  <key>settings</key>
  <array>
    <dict>
      <key>settings</key>
      <dict>
        <key>background</key><string>#1a1b26</string>
        <key>foreground</key><string>#c0caf5</string>
        <key>caret</key><string>#c0caf5</string>
        <key>selection</key><string>#283457</string>
        <key>lineHighlight</key><string>#24283b</string>
      </dict>
    </dict>
    <dict>
      <key>scope</key><string>comment, punctuation.definition.comment</string>
      <key>settings</key><dict><key>foreground</key><string>#565f89</string><key>fontStyle</key><string>italic</string></dict>
    </dict>
    <dict>
      <key>scope</key><string>string, constant.other.symbol</string>
      <key>settings</key><dict><key>foreground</key><string>#9ece6a</string></dict>
    </dict>
    <dict>
      <key>scope</key><string>constant.numeric, constant.language, constant.character</string>
      <key>settings</key><dict><key>foreground</key><string>#ff9e64</string></dict>
    </dict>
    <dict>
      <key>scope</key><string>keyword, storage.type, storage.modifier, keyword.control</string>
      <key>settings</key><dict><key>foreground</key><string>#bb9af7</string></dict>
    </dict>
    <dict>
      <key>scope</key><string>keyword.operator, punctuation.accessor</string>
      <key>settings</key><dict><key>foreground</key><string>#89ddff</string></dict>
    </dict>
    <dict>
      <key>scope</key><string>entity.name.function, support.function, meta.function-call</string>
      <key>settings</key><dict><key>foreground</key><string>#7aa2f7</string></dict>
    </dict>
    <dict>
      <key>scope</key><string>entity.name.type, entity.name.class, support.type, support.class</string>
      <key>settings</key><dict><key>foreground</key><string>#2ac3de</string></dict>
    </dict>
    <dict>
      <key>scope</key><string>variable.parameter, variable.other.member</string>
      <key>settings</key><dict><key>foreground</key><string>#e0af68</string></dict>
    </dict>
    <dict>
      <key>scope</key><string>variable.language</string>
      <key>settings</key><dict><key>foreground</key><string>#f7768e</string></dict>
    </dict>
    <dict>
      <key>scope</key><string>invalid, invalid.illegal, markup.deleted</string>
      <key>settings</key><dict><key>foreground</key><string>#f7768e</string></dict>
    </dict>
    <dict>
      <key>scope</key><string>markup.heading</string>
      <key>settings</key><dict><key>foreground</key><string>#7aa2f7</string><key>fontStyle</key><string>bold</string></dict>
    </dict>
    <dict>
      <key>scope</key><string>markup.bold</string>
      <key>settings</key><dict><key>foreground</key><string>#ff9e64</string><key>fontStyle</key><string>bold</string></dict>
    </dict>
    <dict>
      <key>scope</key><string>markup.italic</string>
      <key>settings</key><dict><key>foreground</key><string>#bb9af7</string><key>fontStyle</key><string>italic</string></dict>
    </dict>
    <dict>
      <key>scope</key><string>markup.raw, markup.inline.raw</string>
      <key>settings</key><dict><key>foreground</key><string>#73daca</string></dict>
    </dict>
  </array>
</dict>
</plist>
"##;

pub(crate) fn find_syntax_theme(name: &str) -> Option<Theme> {
    use two_face::theme::{EmbeddedLazyThemeSet, EmbeddedThemeName};

    let lower = name.trim().to_ascii_lowercase();
    if matches!(lower.as_str(), "tokyo-night" | "tokyonight") {
        return Some(
            TOKYO_NIGHT_THEME
                .get_or_init(|| {
                    let mut cur = std::io::Cursor::new(TOKYO_NIGHT_TMTHEME.as_bytes());
                    ThemeSet::load_from_reader(&mut cur).expect("bundled Tokyo Night theme")
                })
                .clone(),
        );
    }
    let extra = EXTRA_THEMES.get_or_init(two_face::theme::extra);
    let alias = match lower.as_str() {
        "gruvbox" | "gruvbox-dark" => Some(EmbeddedThemeName::GruvboxDark),
        "gruvbox-light" => Some(EmbeddedThemeName::GruvboxLight),
        "catppuccin-mocha" | "catppuccin" => Some(EmbeddedThemeName::CatppuccinMocha),
        "catppuccin-frappe" => Some(EmbeddedThemeName::CatppuccinFrappe),
        "catppuccin-macchiato" => Some(EmbeddedThemeName::CatppuccinMacchiato),
        "catppuccin-latte" => Some(EmbeddedThemeName::CatppuccinLatte),
        "nord" => Some(EmbeddedThemeName::Nord),
        "dracula" => Some(EmbeddedThemeName::Dracula),
        _ => None,
    };
    if let Some(id) = alias {
        return Some(extra.get(id).clone());
    }
    if let Some(&id) =
        EmbeddedLazyThemeSet::theme_names().iter().find(|t| t.as_name().eq_ignore_ascii_case(name))
    {
        return Some(extra.get(id).clone());
    }
    let themes = &DEFAULT_THEMES.get_or_init(ThemeSet::load_defaults).themes;
    let mapped = match lower.as_str() {
        "minimal-light" => "InspiredGitHub",
        "minimal-dark" => "base16-ocean.dark",
        _ => name,
    };
    themes.get(mapped).cloned()
}

pub(crate) fn resolve_syntax_theme(name: &str) -> Theme {
    find_syntax_theme(name).unwrap_or_else(|| {
        DEFAULT_THEMES
            .get_or_init(ThemeSet::load_defaults)
            .themes
            .get("base16-ocean.dark")
            .expect("bundled theme")
            .clone()
    })
}

/// Code grammars: syntect's own set plus bat's (Julia, TOML, TypeScript, ...),
/// and the user's from their syntaxes folder. Kept as two sets: adding to the
/// prebuilt set would deserialize and re-link every bundled grammar at startup.
#[derive(Clone)]
pub(super) struct Syntaxes {
    bundled: &'static SyntaxSet,
    user: Option<std::sync::Arc<SyntaxSet>>,
}

impl Syntaxes {
    fn load() -> Self {
        Self::with_user_dir(user_syntax_dir())
    }

    pub(super) fn with_user_dir(dir: Option<std::path::PathBuf>) -> Self {
        let bundled = BUNDLED_SYNTAXES.get_or_init(two_face::syntax::extra_newlines);
        Self { bundled, user: dir.and_then(user_set).map(std::sync::Arc::new) }
    }

    /// The grammar for `token` (a name or an extension) and the set it belongs
    /// to, which highlighting needs. A user grammar wins over a bundled one.
    pub(super) fn find(&self, token: &str) -> Option<(&SyntaxReference, &SyntaxSet)> {
        let lookup = |t: &str| {
            self.user
                .as_deref()
                .into_iter()
                .chain([self.bundled])
                .find_map(|set| Some((set.find_syntax_by_token(t)?, set)))
        };
        lookup(token).or_else(|| (token == "bash").then(|| lookup("sh")).flatten())
    }

    fn plain_text(&self) -> (&SyntaxReference, &SyntaxSet) {
        (self.bundled.find_syntax_plain_text(), self.bundled)
    }
}

/// Every `.sublime-syntax` file under `dir`, in name order, as a set of its
/// own. A file that fails to read or parse is skipped with a warning; the
/// rest still load. None when there are none.
fn user_set(dir: std::path::PathBuf) -> Option<SyntaxSet> {
    if !dir.is_dir() {
        return None;
    }
    let mut files = Vec::new();
    syntax_files(&dir, &mut files);
    let mut builder = SyntaxSetBuilder::new();
    let mut any = false;
    for path in files {
        let loaded = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|s| {
            let stem = path.file_stem().and_then(|x| x.to_str());
            SyntaxDefinition::load_from_str(&s, true, stem).map_err(|e| e.to_string())
        });
        match loaded {
            Ok(syntax) => {
                builder.add(syntax);
                any = true;
            }
            Err(e) => log::warn!("skipping the grammar {}: {e}", path.display()),
        }
    }
    any.then(|| builder.build())
}

/// The `.sublime-syntax` files under `dir`, subfolders included, sorted.
fn syntax_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        log::warn!("cannot read the grammar folder {}", dir.display());
        return;
    };
    let mut paths: Vec<_> = entries.filter_map(|e| Some(e.ok()?.path())).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            syntax_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "sublime-syntax") {
            out.push(p);
        }
    }
}

impl Rendered {
    pub fn build(nb: &Notebook, picker: Option<Picker>, dir: std::path::PathBuf) -> Self {
        let syntaxes = Syntaxes::load();
        let cfg = crate::config::get();
        let theme = resolve_syntax_theme(&cfg.theme);
        let ui_theme =
            super::theme::UiTheme::resolve_with_syntax(cfg.ui_theme(), &theme, &cfg.ui.colors);
        let mut r = Self {
            syntaxes,
            theme,
            ui_theme,
            picker,
            dir,
            lang: notebook_language(nb),
            lang_hints: lexer_hints(nb.extra.get("metadata").and_then(|m| m.get("language_info"))),
            width: 0,
            src_chrome: GUTTER,
            out_chrome: 0,
            max_view_img_rows: 0,
            render_images: true,
            image_popup: false,
            editor_cache: None,
            md_ready: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            code_ready: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            blocks: Vec::new(),
            frame: 0,
        };
        r.blocks = nb.cells.iter().map(|_| CellBlock::empty()).collect();
        r
    }

    /// Whether background warmup for `lang` has finished (so live editor
    /// highlighting won't block the UI thread).
    pub fn is_syntax_ready(&self, lang: &str) -> bool {
        use std::sync::atomic::Ordering;
        if lang == "md" {
            self.md_ready.load(Ordering::Relaxed)
        } else if lang == self.code_lang() {
            self.code_ready.load(Ordering::Relaxed)
        } else {
            true
        }
    }

    /// Pre-compile syntect regexes for the notebook's code language and
    /// markdown off the UI thread so entering the first cell doesn't stall.
    pub fn warmup_syntaxes(&self, tx: tokio::sync::mpsc::UnboundedSender<crate::kernel::Event>) {
        use std::sync::atomic::Ordering;
        self.md_ready.store(false, Ordering::Relaxed);
        self.code_ready.store(false, Ordering::Relaxed);

        let spawn_warm =
            |lang: String,
             sample: &'static str,
             flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
             tx: tokio::sync::mpsc::UnboundedSender<crate::kernel::Event>| {
                let syntaxes = self.syntaxes.clone();
                let theme = self.theme.clone();
                std::thread::spawn(move || {
                    let (syntax, set) =
                        syntaxes.find(&lang).unwrap_or_else(|| syntaxes.plain_text());
                    let mut hl = HighlightLines::new(syntax, &theme);
                    for line in LinesWithEndings::from(sample) {
                        let _ = hl.highlight_line(line, set);
                    }
                    flag.store(true, Ordering::Release);
                    let _ = tx.send(crate::kernel::Event::Redraw);
                });
            };

        spawn_warm(
            "md".into(),
            "# h\n\n**b** *i* `c` [l](u) $m$\n\n- item\n\n> q\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```python\nx = 1\n```\n",
            self.md_ready.clone(),
            tx.clone(),
        );
        spawn_warm(
            self.code_lang().to_string(),
            "import x\ndef f(a):\n    return a + 1\n",
            self.code_ready.clone(),
            tx,
        );
    }

    /// The terminal's graphics, once it has been asked (None: no images).
    pub fn set_picker(&mut self, picker: Option<Picker>) {
        self.picker = picker;
    }

    /// Toggle image rendering on/off; evicts cached blocks so they rebuild.
    pub fn set_render_images(&mut self, on: bool) {
        if self.render_images != on {
            self.render_images = on;
            for b in &mut self.blocks {
                b.evict();
                b.laid_for = None;
            }
        }
    }

    /// Toggle popup mode for output images (`image[1, 2]` placeholders);
    /// evicts cached blocks so they rebuild.
    pub fn set_image_popup(&mut self, on: bool) {
        if self.image_popup != on {
            self.image_popup = on;
            for b in &mut self.blocks {
                b.evict();
                b.laid_for = None;
            }
        }
    }

    pub fn has_picker(&self) -> bool {
        self.picker.is_some()
    }

    pub fn tick_spinner(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }

    /// Cap image heights to 40% of the current viewport height.
    pub fn set_viewport_height(&mut self, height: u16) {
        let cap = ((height as usize * 40) / 100).max(3) as u16;
        if self.max_view_img_rows != cap {
            self.max_view_img_rows = cap;
            for b in &mut self.blocks {
                if !b.images.is_empty() {
                    b.laid_for = None;
                }
            }
        }
    }

    pub(super) fn set_ui_theme(&mut self, ui_theme: super::theme::UiTheme) {
        if self.ui_theme != ui_theme {
            self.ui_theme = ui_theme;
            for b in &mut self.blocks {
                b.evict();
                b.laid_for = None;
            }
        }
    }

    /// Update horizontal chrome widths (for bordered vs gutter style);
    /// invalidates laid-out blocks when changed.
    pub fn set_chrome(&mut self, src_chrome: u16, out_chrome: u16) {
        if self.src_chrome != src_chrome || self.out_chrome != out_chrome {
            self.src_chrome = src_chrome;
            self.out_chrome = out_chrome;
            for b in &mut self.blocks {
                b.laid_for = None;
                b.wrap = super::block::Wrapped::default();
            }
        }
    }

    /// Lay every block out for `width`: rendered blocks rewrap, the rest get
    /// measured by a layout pass. Only blocks laid out for another width do
    /// work, so steady-state frames pay nothing.
    pub fn relayout(&mut self, width: u16, nb: &Notebook) {
        self.width = width;
        for (i, cell) in nb.cells.iter().enumerate().take(self.blocks.len()) {
            self.relayout_one(i, width, cell);
        }
    }

    /// Lay out a single cell `i` for `width` (used in fullscreen mode so
    /// toggling fullscreen never re-encodes images in off-screen cells).
    pub fn relayout_one(&mut self, i: usize, width: u16, cell: &Cell) {
        self.width = width;
        let Some(b) = self.blocks.get(i) else { return };
        if b.laid_for == Some(width) {
            return;
        }
        // an image fitted to the old width (or too wide for the new one)
        // changes size: back to a measured block, re-rendered when seen
        let refit = b
            .images
            .iter()
            .any(|im| im.want.is_some_and(|px| self.shown_px(px, false) != Some(im.px)));
        if b.rendered && refit {
            let new = self.render_cell(cell, b.full_images, true);
            self.replace(i, new);
        } else if b.rendered {
            self.blocks[i].rewrap(width, self.src_chrome, self.out_chrome);
        } else {
            let rows = self.render_cell(cell, b.full_images, true).rows;
            let b = &mut self.blocks[i];
            (b.rows, b.laid_for) = (rows, Some(width));
        }
    }

    /// Give block `idx` its content, if it has none. Returns whether it rendered.
    pub fn ensure(&mut self, idx: usize, cell: &Cell) -> bool {
        if self.blocks[idx].rendered {
            return false;
        }
        #[cfg(test)]
        RENDERS.set(RENDERS.get() + 1);
        let new = self.render_cell(cell, self.blocks[idx].full_images, false);
        self.replace(idx, new);
        true
    }

    /// Keep rendered content until it exceeds `RENDER_BUDGET`, then drop the
    /// blocks seen least recently (never those `keep` accepts: the render
    /// window). Distance-based eviction re-rendered every cell on each sweep
    /// through a long notebook (and re-sent every kitty image); with a budget,
    /// a notebook that fits stays rendered once it has been seen.
    pub fn evict(&mut self, keep: impl Fn(usize) -> bool) {
        let mut total: usize = self.blocks.iter().filter(|b| b.rendered).map(CellBlock::cost).sum();
        if total <= RENDER_BUDGET {
            return;
        }
        let mut old: Vec<usize> =
            (0..self.blocks.len()).filter(|&i| self.blocks[i].rendered && !keep(i)).collect();
        old.sort_by_key(|&i| self.blocks[i].seen);
        for i in old {
            if total <= RENDER_BUDGET {
                break;
            }
            total -= self.blocks[i].cost();
            self.blocks[i].evict();
        }
    }

    /// Install `new` at `idx`, keeping the viewport position, image sizing,
    /// timing and anchoring height of the block it replaces.
    fn replace(&mut self, idx: usize, mut new: CellBlock) {
        let old = &self.blocks[idx];
        new.out_scroll = old.out_scroll;
        new.collapsed = old.collapsed;
        new.elapsed = old.elapsed;
        new.full_images = old.full_images;
        new.last_h = old.last_h;
        new.seen = old.seen;
        self.blocks[idx] = new;
    }

    /// Kernel language became known (new notebook): affects later renders.
    pub fn set_language(&mut self, lang: &str) {
        self.lang = lang.to_lowercase();
    }

    /// The kernel's language_info arrived: its name, and its lexer hints.
    pub fn set_language_info(&mut self, info: &Value) {
        if let Some(name) = info["name"].as_str() {
            self.set_language(name);
        }
        self.lang_hints = lexer_hints(Some(info));
    }

    /// Syntax token for code cells: the language if a grammar knows it, else
    /// the first lexer hint one knows.
    fn code_lang(&self) -> &str {
        if self.syntaxes.find(&self.lang).is_some() {
            return &self.lang;
        }
        self.lang_hints.iter().find(|h| self.syntaxes.find(h).is_some()).map_or(&self.lang, |h| h)
    }

    /// Highlighting token for a cell's source.
    pub(super) fn cell_lang(&self, cell: &Cell) -> &str {
        match cell.cell_type.as_str() {
            "code" => {
                if let Some(cm) = crate::magic::parse_cell_magic(&cell.source) {
                    return cm.kind.lang();
                }
                if let Some(lm) = crate::magic::parse_line_magic(&cell.source) {
                    return match lm {
                        crate::magic::LineMagic::Bash(_) => "bash",
                        crate::magic::LineMagic::Sh(_) => "sh",
                        crate::magic::LineMagic::Sql { .. } => "sql",
                    };
                }
                self.code_lang()
            }
            "markdown" => "md",
            _ => "txt",
        }
    }

    /// File extension for the `E` external-edit temp file of `cell`, so
    /// $EDITOR picks the right filetype ("py", "R", "jl", ...).
    pub fn edit_suffix(&self, cell: &Cell) -> String {
        let token = self.cell_lang(cell);
        self.syntaxes
            .find(token)
            .and_then(|(s, _)| s.file_extensions.first().cloned())
            .unwrap_or_else(|| match cell.cell_type.as_str() {
                "code" => token.to_string(),
                _ => "txt".into(),
            })
    }

    /// The cell changed: re-render it if it has content (it is on or near
    /// the screen), else only re-measure it. Reuses unchanged source lines and
    /// unchanged output images so streaming prints never flash or re-transmit plots.
    pub fn rebuild_cell(&mut self, idx: usize, cell: &Cell) {
        let old = &mut self.blocks[idx];
        let src_hash = cell_src_hash(cell);
        let reuse = if old.rendered {
            let mut prev = std::mem::replace(old, CellBlock::empty());
            let keep_src = prev.src_hash == src_hash && prev.src_lines > 0;
            let (src_lines_vec, src_imgs, out_imgs): (Vec<_>, Vec<_>, Vec<_>) = if keep_src {
                let src_lines_vec = prev.lines.drain(..prev.src_lines).collect();
                let mut src_imgs = Vec::new();
                let mut out_imgs = Vec::new();
                for im in prev.images.drain(..) {
                    if im.line < prev.src_lines {
                        src_imgs.push(im);
                    } else if im.key.is_some() && im.proto.is_some() {
                        out_imgs.push(im);
                    }
                }
                (src_lines_vec, src_imgs, out_imgs)
            } else {
                let out_imgs = prev
                    .images
                    .drain(..)
                    .filter(|im| {
                        im.line >= prev.src_lines && im.key.is_some() && im.proto.is_some()
                    })
                    .collect();
                (Vec::new(), Vec::new(), out_imgs)
            };
            let full = prev.full_images;
            // restore metadata into `old` so `replace` keeps it
            old.out_scroll = prev.out_scroll;
            old.collapsed = prev.collapsed;
            old.elapsed = prev.elapsed;
            old.full_images = full;
            old.last_h = prev.last_h;
            old.seen = prev.seen;
            Some(ReuseBlock {
                src: keep_src.then_some((src_lines_vec, src_imgs, prev.src_map)),
                out_imgs,
            })
        } else {
            None
        };
        let full = old.full_images;
        let est = reuse.is_none();
        let new = self.render_cell_inner(cell, full, est, reuse);
        self.replace(idx, new);
    }

    pub fn insert_cell(&mut self, idx: usize) {
        self.blocks.insert(idx, CellBlock::empty());
    }

    pub fn remove_cell(&mut self, idx: usize) {
        self.blocks.remove(idx);
    }

    pub fn swap_cells(&mut self, a: usize, b: usize) {
        self.blocks.swap(a, b);
    }

    /// Re-render every cell (external reload, font-size change).
    pub fn rebuild_all(&mut self, nb: &Notebook) {
        self.editor_cache = None;
        self.blocks = nb.cells.iter().map(|_| CellBlock::empty()).collect();
    }

    pub fn set_syntax_theme(&mut self, name: &str, nb: &Notebook) {
        self.theme = resolve_syntax_theme(name);
        self.rebuild_all(nb);
    }

    /// Terminal resized. Reflow is free, but a *font-size* change (terminal
    /// zoom) invalidates every image's cell dimensions: detect it from the
    /// pixel size the terminal reports (no stdin round-trip) and rebuild.
    pub fn on_resize(&mut self, nb: &Notebook) {
        let Some(picker) = &self.picker else { return };
        let Ok(ws) = crossterm::terminal::window_size() else {
            return;
        };
        if ws.columns == 0 || ws.rows == 0 || ws.width == 0 || ws.height == 0 {
            return; // terminal doesn't report pixels
        }
        let font = ratatui_image::FontSize::new(ws.width / ws.columns, ws.height / ws.rows);
        let cur = picker.font_size();
        if (font.width, font.height) == (cur.width, cur.height) {
            return;
        }
        let ptype = picker.protocol_type();
        #[allow(deprecated)]
        let mut p = Picker::from_fontsize(font);
        p.set_protocol_type(ptype);
        self.picker = Some(p);
        self.rebuild_all(nb);
    }

    /// Graphics protocol + font cell size, for the `D` debug overlay.
    pub fn graphics_summary(&self) -> String {
        match &self.picker {
            Some(p) => {
                let f = p.font_size();
                format!("{:?}, font {}x{} px", p.protocol_type(), f.width, f.height)
            }
            None => "off".into(),
        }
    }

    /// Syntax-highlight source text (used for cached blocks and the live editor).
    /// `lang` may be a name ("rust", "python") or an extension ("rs", "py").
    /// Highlight a `%%bash` / `%%sh` / `%%sql` magic cell by styling line 1 as
    /// a magic header instead of feeding `%%...` into the target language lexer.
    pub(super) fn highlight_magic_cell(&self, source: &str, lang: &str) -> Vec<Line<'static>> {
        let (hdr, rest) = source.split_once('\n').unwrap_or((source, ""));
        let hdr = hdr.trim_end_matches('\r');
        let hdr_line = match hdr.find(char::is_whitespace) {
            Some(ws) => Line::from(vec![
                Span::styled(
                    hdr[..ws].to_string(),
                    Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    hdr[ws..].to_string(),
                    Style::new().fg(Color::DarkGray).add_modifier(Modifier::ITALIC),
                ),
            ]),
            None => Line::styled(
                hdr.to_string(),
                Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            ),
        };
        let mut out = vec![hdr_line];
        if !rest.is_empty() {
            out.extend(self.highlight(rest, lang));
        }
        out
    }

    pub fn highlight(&self, source: &str, lang: &str) -> Vec<Line<'static>> {
        let (syntax, set) = self.syntaxes.find(lang).unwrap_or_else(|| self.syntaxes.plain_text());
        let mut hl = HighlightLines::new(syntax, &self.theme);
        let theme_bg = self.theme.settings.background;
        LinesWithEndings::from(source)
            .map(|line| {
                // a grammar error (a user grammar embedding one its set lacks)
                // leaves the line plain rather than blank
                let Ok(tokens) = hl.highlight_line(line, set) else {
                    return Line::from(show_tabs(line.trim_end_matches('\n'), Style::default()));
                };
                let spans = tokens
                    .into_iter()
                    .flat_map(|(st, txt)| {
                        let (fg, bg) = (st.foreground, st.background);
                        let mut style = Style::default().fg(Color::Rgb(fg.r, fg.g, fg.b));
                        // the terminal's background stands in for the theme's,
                        // but a token's own (invalid code: background-coloured
                        // text on red) must be kept or its text disappears
                        if Some(bg) != theme_bg {
                            style = style.bg(Color::Rgb(bg.r, bg.g, bg.b));
                        }
                        show_tabs(txt.trim_end_matches('\n'), style)
                    })
                    .collect::<Vec<_>>();
                Line::from(spans)
            })
            .collect()
    }

    /// Source lines as `highlight` splits them, uncoloured: a layout pass
    /// wraps these to the same rows.
    pub(super) fn plain(source: &str) -> Vec<Line<'static>> {
        LinesWithEndings::from(source)
            .map(|l| Line::from(show_tabs(l.trim_end_matches('\n'), Style::default())))
            .collect()
    }

    /// Render a cell. `est` is the layout pass: only the row counts of the
    /// result are kept, so it skips highlighting and image decoding (sizes
    /// come from image headers) and guesses rendered math's size.
    pub(super) fn render_cell(&self, cell: &Cell, full_images: bool, est: bool) -> CellBlock {
        self.render_cell_inner(cell, full_images, est, None)
    }

    fn render_cell_inner(
        &self,
        cell: &Cell,
        full_images: bool,
        est: bool,
        mut reuse: Option<ReuseBlock>,
    ) -> CellBlock {
        let src_hash = cell_src_hash(cell);
        let (mut lines, mut images, src_map) = if let Some((src_lines_vec, src_imgs, src_map)) =
            reuse.as_mut().and_then(|r| r.src.take())
        {
            (src_lines_vec, src_imgs, src_map)
        } else if cell.cell_type == "markdown" {
            self.render_markdown(&cell.source, cell.extra.get("attachments"), est)
        } else if is_latex_raw(cell) {
            // raw cell with metadata.format = text/latex: whole cell is math
            let (mut l, mut im) = (Vec::new(), Vec::new());
            self.push_math(cell.source.trim().trim_matches('$'), &mut l, &mut im, est);
            (l, im, Vec::new())
        } else if est {
            (Self::plain(&cell.source), Vec::new(), Vec::new())
        } else if cell.cell_type == "code"
            && crate::magic::parse_cell_magic(&cell.source).is_some()
        {
            (self.highlight_magic_cell(&cell.source, self.cell_lang(cell)), Vec::new(), Vec::new())
        } else {
            (self.highlight(&cell.source, self.cell_lang(cell)), Vec::new(), Vec::new())
        };
        let src_lines = lines.len();
        let mut captured_images: Vec<usize> = Vec::new();
        let multi_out = cell.outputs.as_ref().is_some_and(|o| o.len() > 1);
        let mut prev_had_lines = false;
        for output in cell.outputs.iter().flatten() {
            if self.image_popup && output_image_mime(output).is_some() {
                captured_images.push(captured_images.len() + 1);
                continue;
            }
            if multi_out && prev_had_lines {
                let badge = output_badge(output);
                let sep = format!("── [{badge}] ──");
                lines.push(if est {
                    Line::raw(sep)
                } else {
                    Line::styled(sep, Style::new().fg(Color::DarkGray))
                });
            }
            let before = lines.len();
            let data = output.get("data");
            // A kernel that offers text/html means latex and markdown as
            // stand-ins for it (IRkernel sends all of them for `1:3`, the
            // markdown being a numbered list): text/plain reads better here.
            let typeset = data.is_none_or(|d| d.get("text/html").is_none());
            let img_key = (!est && output_image_mime(output).is_some()).then(|| {
                output_image_hash(output, full_images, self.width, self.max_view_img_rows)
            });
            let cached_img = img_key.and_then(|k| {
                let pool = &mut reuse.as_mut()?.out_imgs;
                let pos = pool.iter().position(|im| im.key == Some(k))?;
                Some(pool.swap_remove(pos))
            });
            if let Some(mut img) = cached_img.or_else(|| {
                let mut im = self.try_image(output, full_images, est)?;
                im.key = img_key;
                Some(im)
            }) {
                img.key = img_key;
                self.push_image(img, &mut lines, &mut images);
            } else if let Some(img) = typeset.then(|| self.try_latex(output, est)).flatten() {
                self.push_image(img, &mut lines, &mut images);
            } else if let Some(csv_val) = data.and_then(|d| d.get("text/csv")) {
                lines.extend(super::csv::render_inline_table(
                    &join_multiline(csv_val),
                    est,
                    &self.ui_theme,
                ));
            } else if let Some(json_val) = data.and_then(|d| d.get("application/json")) {
                let pretty = pretty_json_value(json_val);
                if est {
                    lines.extend(Self::plain(&pretty));
                } else {
                    lines.extend(self.highlight(&pretty, "json"));
                }
            } else if let Some(md) = data.and_then(|d| d.get("text/markdown")).filter(|_| typeset) {
                let (md_lines, md_images, _) = self.render_markdown(&join_multiline(md), None, est);
                let base = lines.len();
                lines.extend(md_lines);
                images.extend(
                    md_images.into_iter().map(|im| InlineImage { line: im.line + base, ..im }),
                );
            } else if est {
                lines.extend(output_lines_est(output));
            } else {
                lines.extend(output_lines(output));
            }
            if lines.len() > before {
                prev_had_lines = true;
            }
        }
        if !captured_images.is_empty() {
            let list =
                captured_images.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
            lines.push(Line::styled(format!("image[{list}]"), OUTPUT_STYLE));
        }
        let mut block = CellBlock {
            lines,
            src_lines,
            images,
            src_map,
            out_scroll: usize::MAX,
            collapsed: false,
            full_images,
            rendered: true,
            src_hash,
            ..CellBlock::empty()
        };
        block.rewrap(self.width, self.src_chrome, self.out_chrome);
        if est {
            block.evict();
        }
        block
    }

    /// Reserve blank lines for `entry` at the current position and record it.
    pub(super) fn push_image(
        &self,
        entry: InlineImage,
        lines: &mut Vec<Line<'static>>,
        images: &mut Vec<InlineImage>,
    ) {
        let entry = InlineImage { line: lines.len(), ..entry };
        for _ in 0..entry.rows {
            lines.push(Line::raw(""));
        }
        images.push(entry);
    }

    /// Wrap a decoded image into a protocol + terminal-cell dimensions.
    /// Whatever its size comes to on screen (see `shown_px`) it is scaled to
    /// once, here, with a real filter; render-time then never rescales (its
    /// default filter is nearest-neighbor, which aliases plot lines badly).
    /// SlicedProtocol transmits once and clips per-row when partially
    /// scrolled off.
    pub(super) fn image_entry(&self, img: image::DynamicImage, full: bool) -> Option<InlineImage> {
        let px = (img.width(), img.height());
        self.image_entry_at(img, px, full)
    }

    /// `image_entry` for an image that asks to be shown at `want` pixels.
    fn image_entry_at(
        &self,
        img: image::DynamicImage,
        want: (u32, u32),
        full: bool,
    ) -> Option<InlineImage> {
        let picker = self.picker.as_ref()?;
        let mut entry = self.sized(want, full)?;
        let (w, h) = entry.px;
        let (from, start) = ((img.width(), img.height()), std::time::Instant::now());
        let img = if (w, h) != (img.width(), img.height()) { resize(img, w, h) } else { img };
        let resized = start.elapsed();
        // kitty: our own id, so the terminal's copy can be deleted on drop
        entry.proto = Some(if picker.protocol_type() == ProtocolType::Kitty {
            use std::sync::atomic::{AtomicU32, Ordering};
            // ids are per kitty window, which under tmux every pane shares:
            // start somewhere of our own, or a second jOtter replaces and
            // deletes this one's images
            static NEXT: std::sync::LazyLock<AtomicU32> = std::sync::LazyLock::new(|| {
                AtomicU32::new(std::process::id().wrapping_mul(0x9E37_79B1))
            });
            let id = NEXT.fetch_add(1, Ordering::Relaxed).max(1);
            let size = ratatui::layout::Size::new(entry.cols, entry.rows);
            let compress = picker.capabilities().contains(&Capability::KittyCompression);
            let tmux = picker.tmux_detected();
            let img = pad_to_cells(img, size, picker.font_size());
            let proto = match kitty_shm(&img, size, id) {
                Some(proto) => proto,
                None => SlicedProtocol::Kitty(Kitty::new(img, size, id, tmux, compress).ok()?),
            };
            entry.kitty = Some(KittyImage { id, tmux });
            KITTY_TRANSMIT.store(true, std::sync::atomic::Ordering::Relaxed);
            proto
        } else {
            SlicedProtocol::new(picker, img, None).ok()?
        });
        // with --log: where an inline animation's frame time goes
        log::debug!(
            "image {from:?} -> {:?}: resize {:.1} ms, encode {:.1} ms",
            (w, h),
            resized.as_secs_f64() * 1e3,
            (start.elapsed() - resized).as_secs_f64() * 1e3
        );
        Some(entry)
    }

    /// Pixel size an image of `px` is shown at: its own, scaled down to the
    /// body width when wider (as JupyterLab does). Then the row cap
    /// (max_image_rows, off by default). `full` skips both. None without
    /// graphics.
    fn shown_px(&self, px: (u32, u32), full: bool) -> Option<(u32, u32)> {
        let font = self.picker.as_ref()?.font_size();
        if full {
            return Some(px);
        }
        // less the gutter: images in a source (markdown) sit right of it
        let max_w = self.width.saturating_sub(self.src_chrome.max(self.out_chrome)) as u32
            * font.width as u32;
        let cfg_rows = max_image_rows();
        let cap_rows = match (cfg_rows, self.max_view_img_rows) {
            (0, 0) => 0,
            (0, v) => v,
            (c, 0) => c,
            (c, v) => c.min(v),
        };
        let max_h = cap_rows as u32 * font.height as u32;
        Some(fit_px(px, max_w, max_h))
    }

    /// Layout pass: an image of `want` pixels, sized in cells (as the
    /// protocols round: up) but not encoded.
    pub(super) fn sized(&self, want: (u32, u32), full: bool) -> Option<InlineImage> {
        let font = self.picker.as_ref()?.font_size();
        let (w, h) = self.shown_px(want, full)?;
        Some(InlineImage {
            line: 0,
            col: 0,
            px: (w, h),
            want: (!full).then_some(want),
            cols: (w.div_ceil(font.width.max(1) as u32) as u16).max(1),
            rows: (h.div_ceil(font.height.max(1) as u32) as u16).max(1),
            proto: None,
            kitty: None,
            key: None,
        })
    }

    /// Layout pass: rendered math, guessed at `cols` x `rows` cells.
    pub(super) fn sized_math(&self, cols: usize, rows: u16) -> Option<InlineImage> {
        let font = self.picker.as_ref()?.font_size();
        self.sized(
            (cols.max(1) as u32 * font.width as u32, rows as u32 * font.height as u32),
            false,
        )
    }

    /// Pixel size of an output's raster/SVG image, from its header.
    fn output_image_px(&self, output: &Value) -> Option<(u32, u32)> {
        let data = output.get("data")?;
        for mime in ["image/png", "image/jpeg", "image/gif"] {
            let Some(v) = data.get(mime) else { continue };
            return b64_head_px(v);
        }
        crate::latex::svg_px(&join_multiline(data.get("image/svg+xml")?))
    }

    /// Decode an output's raster/SVG image at its native size.
    fn decode_output_image(&self, output: &Value) -> Option<image::DynamicImage> {
        let data = output.get("data")?;
        for mime in ["image/png", "image/jpeg", "image/gif"] {
            let Some(v) = data.get(mime) else { continue };
            let start = std::time::Instant::now();
            let img = image::load_from_memory(&b64_bytes(v)?).ok()?;
            let decoded = start.elapsed();
            let img = crate::recolor::apply(img);
            log::debug!(
                "image: decode {:.1} ms, recolor {:.1} ms",
                decoded.as_secs_f64() * 1e3,
                (start.elapsed() - decoded).as_secs_f64() * 1e3
            );
            return Some(img);
        }
        let svg = join_multiline(data.get("image/svg+xml")?);
        Some(crate::recolor::apply(image::DynamicImage::ImageRgba8(crate::latex::render_svg(
            &svg,
        )?)))
    }

    /// If the output carries a raster/SVG image and graphics are available,
    /// build a protocol; `full`: every pixel, unfitted (native-size toggle).
    /// Otherwise it is shown at the size its metadata asks for (see
    /// `display_px`), as JupyterLab does, times `image_scale`.
    fn try_image(&self, output: &Value, full: bool, est: bool) -> Option<InlineImage> {
        if !self.render_images {
            return None;
        }
        let s = image_scale(self.picker.as_ref()?.font_size().height);
        let scaled = |(w, h): (u32, u32)| ((w as f32 * s) as u32, (h as f32 * s) as u32);
        let want = |px| if full { px } else { scaled(display_px(output, px)) };
        if est {
            return self.sized(want(self.output_image_px(output)?), full);
        }
        let img = self.decode_output_image(output)?;
        let want = want((img.width(), img.height()));
        self.image_entry_at(img, want, full)
    }

    /// `z`: the cell's first image output, re-decoded at native resolution and
    /// fitted to the screen for a fullscreen overlay. One-off, nothing cached.
    pub fn zoom_image(&self, cell: &Cell, area: Rect) -> Option<SlicedProtocol> {
        let img = cell.outputs.iter().flatten().find_map(|o| self.decode_output_image(o))?;
        self.fit_protocol(&img, area)
    }

    /// Fit `img` proportionally into `area` and build a display protocol.
    pub fn fit_protocol(&self, img: &image::DynamicImage, area: Rect) -> Option<SlicedProtocol> {
        let picker = self.picker.as_ref()?;
        let font = picker.font_size();
        let (max_w, max_h) = (
            (area.width as u32 * font.width as u32).max(1),
            (area.height as u32 * font.height as u32).max(1),
        );
        // fits the area both ways: a small figure is enlarged, a large one shrinks
        let img = img.resize(max_w, max_h, image::imageops::FilterType::Lanczos3);
        SlicedProtocol::new(picker, img, None).ok()
    }

    /// Decode every captured image output in `cell` for `Overlay::ImagePopup`.
    pub fn collect_popup_images(&self, cell: &Cell) -> Vec<crate::app::PopupImage> {
        let mut out = Vec::new();
        for output in cell.outputs.iter().flatten() {
            let Some(mime) = output_image_mime(output) else { continue };
            if let Some(img) = self.decode_output_image(output) {
                let index = out.len() + 1;
                out.push(crate::app::PopupImage {
                    index,
                    mime: mime.to_string(),
                    img,
                    cached: None,
                });
            }
        }
        out
    }

    /// `Z`: re-render a cell with its output images at native size (or back).
    /// Returns the new state.
    pub fn toggle_full_images(&mut self, idx: usize, cell: &Cell) -> bool {
        let Some(block) = self.blocks.get_mut(idx) else {
            return false;
        };
        block.full_images = !block.full_images;
        let state = block.full_images;
        self.rebuild_cell(idx, cell);
        state
    }

    /// text/latex output (e.g. sympy) -> rendered math image.
    fn try_latex(&self, output: &Value, est: bool) -> Option<InlineImage> {
        if !self.render_images {
            return None;
        }
        let picker = self.picker.as_ref()?;
        let tex = join_multiline(output.get("data")?.get("text/latex")?);
        if est {
            return self.sized_math(1, MATH_ROWS_GUESS.min(crate::config::get().max_math_rows));
        }
        let tex = tex.trim().trim_matches('$').replace("\\displaystyle", "");
        let img = crate::latex::render_math(&tex, picker.font_size().height)?;
        self.image_entry(image::DynamicImage::ImageRgba8(img), false)
    }

    pub(super) fn push_math(
        &self,
        tex: &str,
        lines: &mut Vec<Line<'static>>,
        images: &mut Vec<InlineImage>,
        est: bool,
    ) {
        let rendered = if !self.render_images {
            None
        } else if est {
            self.sized_math(1, MATH_ROWS_GUESS.min(crate::config::get().max_math_rows))
        } else {
            self.picker
                .as_ref()
                .and_then(|p| crate::latex::render_math(tex, p.font_size().height))
                .and_then(|img| self.image_entry(image::DynamicImage::ImageRgba8(img), false))
        };
        match rendered {
            Some(entry) => self.push_image(entry, lines, images),
            None => {
                // no graphics or parse failure: unicode approximation
                for l in crate::latex::to_unicode_approx(tex).lines() {
                    lines.push(Line::styled(
                        format!("    {l}"),
                        Style::new().fg(Color::Magenta).add_modifier(Modifier::ITALIC),
                    ));
                }
            }
        }
    }
}

/// Display math rows a layout pass assumes before rendering (capped by
/// max_math_rows); the real height corrects it once the cell is on screen.
const MATH_ROWS_GUESS: u16 = 2;

/// `px` scaled down, keeping its aspect ratio, to at most `max_w` wide and
/// then `max_h` tall (0: no limit).
pub(super) fn fit_px((mut w, mut h): (u32, u32), max_w: u32, max_h: u32) -> (u32, u32) {
    let scale = |a: u32, to: u32, from: u32| (a as u64 * to as u64 / from as u64).max(1) as u32;
    if max_w > 0 && w > max_w {
        (w, h) = (max_w, scale(h, max_w, w));
    }
    if max_h > 0 && h > max_h {
        (w, h) = (scale(w, max_h, h), max_h);
    }
    (w, h)
}

/// The size an image output of `px` pixels asks to be shown at: `width` and
/// `height` in its metadata (a retina figure asks for half its pixels), a
/// missing one following the aspect ratio.
pub(super) fn display_px(output: &Value, px: (u32, u32)) -> (u32, u32) {
    let meta = ["image/png", "image/jpeg", "image/gif", "image/svg+xml"]
        .iter()
        .find(|m| output["data"].get(**m).is_some())
        .map(|m| &output["metadata"][*m]);
    let get = |k: &str| {
        let v = meta?.get(k)?.as_f64()?;
        (v >= 1.0).then_some(v.min(u32::MAX as f64) as u32)
    };
    let scale =
        |a: u32, to: u32, from: u32| (a as u64 * to as u64 / from.max(1) as u64).max(1) as u32;
    match (get("width"), get("height")) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, scale(px.1, w, px.0)),
        (None, Some(h)) => (scale(px.0, h, px.1), h),
        (None, None) => px,
    }
}

/// Screen pixels per pixel of an image's display size: the `image_scale`
/// config knob, else a terminal row over a JupyterLab code line, so a plot
/// spans as many text rows here as there. Never below 1: shrinking only
/// throws pixels away.
// 17: JupyterLab's default theme (--jp-code-font-size 13px times
// --jp-code-line-height 1.3077); a custom theme there needs image_scale.
pub(super) fn image_scale(font_height: u16) -> f32 {
    match crate::config::get().image_scale {
        s if s > 0.0 => s,
        _ => (font_height as f32 / 17.0).max(1.0),
    }
}

/// `img` at exactly `w` x `h` pixels, Lanczos3, alpha-weighted. SIMD: the
/// image crate's own resize takes 85 ms for a terminal-wide frame, which
/// held an inline animation to a few frames a second.
pub(super) fn resize(img: image::DynamicImage, w: u32, h: u32) -> image::DynamicImage {
    let src = image::DynamicImage::ImageRgba8(img.into_rgba8());
    let mut dst = image::DynamicImage::new_rgba8(w, h);
    match fast_image_resize::Resizer::new().resize(&src, &mut dst, None) {
        Ok(()) => dst,
        Err(_) => src.resize_exact(w, h, image::imageops::FilterType::Lanczos3),
    }
}

/// `img` as kitty image `id` sent through shared memory (see `crate::shm`):
/// its transmit is queued for the next frame, and what comes back only
/// draws the placeholders. None when shared memory is not in use.
pub(super) fn kitty_shm(
    img: &image::DynamicImage,
    size: ratatui::layout::Size,
    id: u32,
) -> Option<SlicedProtocol> {
    if !crate::shm::enabled() {
        return None;
    }
    let rgba = match img.as_rgba8() {
        Some(rgba) => std::borrow::Cow::Borrowed(rgba),
        None => std::borrow::Cow::Owned(img.to_rgba8()),
    };
    let seq = crate::shm::transmit(id, rgba.dimensions(), rgba.as_raw())?;
    queue_kitty_transmit(&seq);
    kitty_placeholders(size, id)
}

/// A kitty image that only draws its placeholders. ratatui-image sends an
/// image's pixels along with its first render, so that render happens
/// here, of a single transparent pixel, into a buffer nobody shows.
pub(super) fn kitty_placeholders(size: ratatui::layout::Size, id: u32) -> Option<SlicedProtocol> {
    use ratatui::widgets::Widget;
    let pixel = image::DynamicImage::new_rgba8(1, 1);
    let proto = SlicedProtocol::Kitty(Kitty::new(pixel, size, id, false, false).ok()?);
    let area = Rect::new(0, 0, 1, 1);
    SlicedImage::new(&proto, SignedPosition { x: 0, y: 0 })
        .render(area, &mut ratatui::buffer::Buffer::empty(area));
    Some(proto)
}

/// `img` centred on a transparent canvas of exactly `size` cells. kitty
/// stretches an image to fill its cells, and those are its size rounded up:
/// unpadded, every image is resampled by a percent or two and its lines blur.
pub(super) fn pad_to_cells(
    img: image::DynamicImage,
    size: ratatui::layout::Size,
    font: ratatui_image::FontSize,
) -> image::DynamicImage {
    let (w, h) = (size.width as u32 * font.width as u32, size.height as u32 * font.height as u32);
    if w <= img.width() && h <= img.height() {
        return img;
    }
    let (w, h) = (w.max(img.width()), h.max(img.height()));
    let img = img.into_rgba8();
    let (x, y) = (((w - img.width()) / 2) as usize, ((h - img.height()) / 2) as usize);
    let mut canvas = image::RgbaImage::new(w, h);
    // whole rows at a time: imageops::overlay blends pixel by pixel, which
    // on a transparent canvas gives the same picture at many times the cost
    let (row, stride) = ((img.width() as usize * 4).max(4), w as usize * 4);
    for (src, dst) in img.chunks_exact(row).zip(canvas.chunks_exact_mut(stride).skip(y)) {
        dst[x * 4..x * 4 + row].copy_from_slice(src);
    }
    image::DynamicImage::ImageRgba8(canvas)
}

/// An output's base64 payload, decoded.
pub(super) fn b64_bytes(v: &Value) -> Option<Vec<u8>> {
    let b64: String = join_multiline(v).split_whitespace().collect();
    base64::engine::general_purpose::STANDARD.decode(b64).ok()
}

/// Fast header-only pixel size from a base64 image without decoding the full payload.
pub(super) fn b64_head_px(v: &Value) -> Option<(u32, u32)> {
    let raw = join_multiline(v);
    let mut head = String::with_capacity(4096);
    for ch in raw.chars() {
        if !ch.is_ascii_whitespace() {
            head.push(ch);
            if head.len() == 4096 {
                break;
            }
        }
    }
    let usable = head.len() - (head.len() % 4);
    if usable >= 32
        && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&head[..usable])
        && let Some(px) = bytes_px(&bytes)
    {
        return Some(px);
    }
    bytes_px(&b64_bytes(v)?)
}

/// Pixel size of an encoded raster image, read from its header.
pub(super) fn bytes_px(bytes: &[u8]) -> Option<(u32, u32)> {
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

/// Source text as spans, with each tab shown as a dim `→` (one column, so
/// char columns still map 1:1 onto the editor cursor). ratatui draws a raw
/// `\t` as zero width: a stray tab would be invisible — and in Python, an
/// IndentationError nobody can see.
pub(super) fn show_tabs(text: &str, style: Style) -> Vec<Span<'static>> {
    if !text.contains('\t') {
        return vec![Span::styled(text.to_string(), style)];
    }
    let tab = Style::new().fg(Color::DarkGray);
    let mut out = Vec::new();
    for (i, part) in text.split('\t').enumerate() {
        if i > 0 {
            out.push(Span::styled("→", tab));
        }
        if !part.is_empty() {
            out.push(Span::styled(part.to_string(), style));
        }
    }
    out
}

/// Expand tabs in output text to 8-column stops (terminal semantics),
/// skipping ANSI escape sequences when counting columns.
pub(super) fn expand_tabs(text: &str) -> String {
    if !text.contains('\t') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + 16);
    let (mut col, mut in_esc) = (0usize, false);
    for c in text.chars() {
        match c {
            '\t' => {
                let n = 8 - col % 8;
                out.extend(std::iter::repeat_n(' ', n));
                col += n;
            }
            '\n' => {
                out.push(c);
                col = 0;
            }
            '\x1b' => {
                out.push(c);
                in_esc = true;
            }
            _ if in_esc => {
                out.push(c);
                in_esc = !c.is_ascii_alphabetic(); // CSI ends at its final letter
            }
            _ => {
                out.push(c);
                col += c.width().unwrap_or(0);
            }
        }
    }
    out
}

fn output_text_bounded(output: &Value) -> Option<(String, Style)> {
    let (text, style) = match output["output_type"].as_str() {
        Some("stream") => (
            join_multiline(&output["text"]),
            if output["name"] == "stderr" { STDERR_STYLE } else { OUTPUT_STYLE },
        ),
        Some("execute_result") | Some("display_data") => {
            let data = &output["data"];
            let plain = join_multiline(&data["text/plain"]);
            if !plain.is_empty() {
                (plain, OUTPUT_STYLE)
            } else {
                let obj = data.as_object()?;
                // no renderable rep (or no graphics): name what's there
                (obj.keys().map(|k| format!("[{k}]")).collect::<Vec<_>>().join(" "), OUTPUT_STYLE)
            }
        }
        Some("error") => (
            match &output["traceback"] {
                Value::Array(tb) => {
                    tb.iter().filter_map(|l| l.as_str()).collect::<Vec<_>>().join("\n")
                }
                other => join_multiline(other),
            },
            ERROR_STYLE,
        ),
        _ => return None,
    };
    // any remaining \r is a pending-overwrite marker from stream collapsing;
    // cap huge lines/outputs so pathological kernel spam never hangs the UI
    let cleaned = text.replace('\r', "");
    let lines_vec: Vec<&str> = cleaned.lines().collect();
    let tail_start = lines_vec.len().saturating_sub(4000);
    let mut bounded = String::new();
    for (idx, l) in lines_vec[tail_start..].iter().enumerate() {
        if idx > 0 {
            bounded.push('\n');
        }
        if l.len() > 4096 {
            let mut cut = 4096;
            while !l.is_char_boundary(cut) {
                cut -= 1;
            }
            bounded.push_str(&l[..cut]);
            bounded.push('…');
        } else {
            bounded.push_str(l);
        }
    }
    Some((expand_tabs(&bounded), style))
}

/// Fast layout-pass output lines: avoids ANSI parsing when there are no
/// escapes, producing identical line widths for wrapping.
pub fn output_badge(output: &Value) -> &'static str {
    match output["output_type"].as_str() {
        Some("stream") => {
            if output["name"] == "stderr" { "stderr" } else { "stdout" }
        }
        Some("error") => "error",
        Some("execute_result") | Some("display_data") => {
            if output_image_mime(output).is_some() {
                "image"
            } else if let Some(d) = output.get("data") {
                if d.get("text/csv").is_some() {
                    "csv"
                } else if d.get("application/json").is_some() {
                    "json"
                } else if d.get("text/markdown").is_some() {
                    "markdown"
                } else if d.get("text/html").is_some() {
                    "html"
                } else {
                    "text"
                }
            } else {
                "output"
            }
        }
        _ => "output",
    }
}

pub fn pretty_json_value(v: &Value) -> String {
    if let Some(s) = v.as_str()
        && let Ok(parsed) = serde_json::from_str::<Value>(s)
    {
        return serde_json::to_string_pretty(&parsed).unwrap_or_else(|_| s.to_string());
    }
    serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputRepKind {
    Rendered,
    Csv,
    Json,
    Markdown,
    Plain,
    Html,
}

#[derive(Clone, Debug)]
pub struct OutputRep {
    pub label: &'static str,
    pub kind: OutputRepKind,
    pub raw: String,
}

/// Collect available representations for `cell`'s outputs so `OutputView` can switch with `m`.
pub fn collect_output_reps(cell: &Cell) -> Vec<OutputRep> {
    let mut reps = vec![OutputRep {
        label: "rendered",
        kind: OutputRepKind::Rendered,
        raw: String::new(),
    }];
    let mut csv_parts = Vec::new();
    let mut json_parts = Vec::new();
    let mut md_parts = Vec::new();
    let mut plain_parts = Vec::new();
    let mut html_parts = Vec::new();

    for output in cell.outputs.iter().flatten() {
        match output["output_type"].as_str() {
            Some("stream") => {
                let t = join_multiline(&output["text"]);
                if !t.is_empty() {
                    plain_parts.push(t);
                }
            }
            Some("error") => {
                if let Some(tb) = output["traceback"].as_array() {
                    let t = tb.iter().filter_map(|l| l.as_str()).collect::<Vec<_>>().join("\n");
                    if !t.is_empty() {
                        plain_parts.push(t);
                    }
                }
            }
            Some("execute_result") | Some("display_data") => {
                if let Some(d) = output.get("data") {
                    if let Some(v) = d.get("text/csv") {
                        csv_parts.push(join_multiline(v));
                    }
                    if let Some(v) = d.get("application/json") {
                        json_parts.push(pretty_json_value(v));
                    }
                    if let Some(v) = d.get("text/markdown") {
                        md_parts.push(join_multiline(v));
                    }
                    if let Some(v) = d.get("text/plain") {
                        let t = join_multiline(v);
                        if !t.is_empty() {
                            if json_parts.is_empty()
                                && (t.trim_start().starts_with('{') || t.trim_start().starts_with('['))
                                && let Ok(parsed) = serde_json::from_str::<Value>(&t)
                                && let Ok(pretty) = serde_json::to_string_pretty(&parsed)
                            {
                                json_parts.push(pretty);
                            }
                            plain_parts.push(t);
                        }
                    }
                    if let Some(v) = d.get("text/html") {
                        html_parts.push(join_multiline(v));
                    }
                }
            }
            _ => {}
        }
    }

    if !csv_parts.is_empty() {
        reps.push(OutputRep { label: "csv", kind: OutputRepKind::Csv, raw: csv_parts.join("\n") });
    }
    if !json_parts.is_empty() {
        reps.push(OutputRep { label: "json", kind: OutputRepKind::Json, raw: json_parts.join("\n") });
    }
    if !md_parts.is_empty() {
        reps.push(OutputRep {
            label: "markdown",
            kind: OutputRepKind::Markdown,
            raw: md_parts.join("\n\n"),
        });
    }
    if !plain_parts.is_empty() {
        reps.push(OutputRep {
            label: "text/plain",
            kind: OutputRepKind::Plain,
            raw: plain_parts.join("\n"),
        });
    }
    if !html_parts.is_empty() {
        reps.push(OutputRep {
            label: "text/html",
            kind: OutputRepKind::Html,
            raw: html_parts.join("\n"),
        });
    }
    reps
}

pub(super) fn output_lines_est(output: &Value) -> Vec<Line<'static>> {
    let Some((text, style)) = output_text_bounded(output) else {
        return vec![];
    };
    if !text.contains('\x1b') && !text.is_empty() {
        return text.lines().map(|l| Line::raw(l.to_string())).collect();
    }
    output_lines_from_text(text, style)
}

pub(super) fn output_lines(output: &Value) -> Vec<Line<'static>> {
    let Some((text, style)) = output_text_bounded(output) else {
        return vec![];
    };
    output_lines_from_text(text, style)
}

/// Short image kind label if `output` carries a raster or SVG image.
pub fn output_image_mime(output: &Value) -> Option<&'static str> {
    let data = output.get("data")?;
    [("image/png", "png"), ("image/jpeg", "jpeg"), ("image/gif", "gif"), ("image/svg+xml", "svg")]
        .into_iter()
        .find_map(|(mime, label)| data.get(mime).map(|_| label))
}

/// Short image kind label + decoded bytes/SVG for saving an output image.
pub fn output_image_bytes(output: &Value) -> Option<(&'static str, Vec<u8>)> {
    let data = output.get("data")?;
    for (mime, ext) in [("image/png", "png"), ("image/jpeg", "jpg"), ("image/gif", "gif")] {
        if let Some(v) = data.get(mime) {
            return Some((ext, b64_bytes(v)?));
        }
    }
    data.get("image/svg+xml").map(|v| ("svg", join_multiline(v).into_bytes()))
}

pub(super) fn output_lines_from_text(text: String, style: Style) -> Vec<Line<'static>> {
    match text.into_text() {
        Ok(t) => t
            .lines
            .into_iter()
            .map(|mut l| {
                if l.spans.iter().all(|s| s.style == Style::default()) {
                    return l.style(style);
                }
                // IPython < 9.14 marks a traceback's error range with only
                // bg:ansiyellow, leaving syntax colours unreadable on it;
                // strip dark neutral ANSI backgrounds (e.g. traceback code blocks)
                // so they inherit the active theme's canvas/panel background.
                for s in &mut l.spans {
                    if matches!(s.style.bg, Some(Color::Yellow | Color::LightYellow)) {
                        s.style.fg = Some(Color::Black);
                    } else if matches!(
                        s.style.bg,
                        Some(
                            Color::Reset
                                | Color::Black
                                | Color::DarkGray
                                | Color::Indexed(232..=242)
                        )
                    ) || matches!(
                        s.style.bg,
                        Some(Color::Rgb(r, g, b)) if r < 60 && g < 60 && b < 60
                    ) {
                        s.style.bg = None;
                    }
                }
                l
            })
            .collect(),
        Err(_) => text.lines().map(|l| Line::styled(l.to_string(), style)).collect(),
    }
}
