//! `~/.config/jotter/config.toml`, read once at startup into a global.
//! Every field is optional; missing file means defaults.

use std::{ffi::OsStr, path::PathBuf, sync::OnceLock};

use serde::{Deserialize, Serialize};

/// The values of `editor`. An enum, so a typo such as `"neovim"` is a config
/// error instead of silently meaning the builtin editor.
#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum EditorChoice {
    Auto,
    Nvim,
    Builtin,
}

impl EditorChoice {
    /// Whether to start Neovim. `Auto` looks for `nvim` in `path`, the value
    /// of `PATH`; callers resolve this once at startup.
    pub fn wants_nvim(self, path: Option<&OsStr>) -> bool {
        match self {
            Self::Nvim => true,
            Self::Builtin => false,
            Self::Auto => {
                path.is_some_and(|p| std::env::split_paths(p).any(|d| d.join("nvim").is_file()))
            }
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum UiThemePreset {
    Auto,
    CatppuccinMocha,
    TokyoNight,
    GruvboxDark,
    Nord,
    MinimalDark,
    MinimalLight,
}

impl UiThemePreset {
    /// Map a unified `theme` name to its matching UI chrome preset.
    pub fn from_theme_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "catppuccin-mocha" | "catppuccin" | "catppuccin mocha" => Self::CatppuccinMocha,
            "tokyo-night" | "tokyonight" => Self::TokyoNight,
            "gruvbox-dark" | "gruvbox" => Self::GruvboxDark,
            "nord" => Self::Nord,
            "minimal-dark" => Self::MinimalDark,
            "minimal-light" => Self::MinimalLight,
            _ => Self::Auto,
        }
    }
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CellStyle {
    Bordered,
    Gutter,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum BorderStyle {
    Rounded,
    Plain,
    Double,
    Thick,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum StatusBarMode {
    Full,
    Minimal,
    Hidden,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FullscreenLayout {
    Stacked,
    Split,
}

#[derive(Deserialize, Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum PrefixHint {
    BottomRight,
    BottomLeft,
    Off,
}

/// Optional per-token color overrides under `[ui.colors]`. Values can be
/// hex (`"#89b4fa"`) or terminal ANSI names (`"cyan"`, `"dark_gray"`, etc.).
#[derive(Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct UiColors {
    /// Primary UI accent color used for titles, prompts, and highlights.
    pub accent: Option<String>,
    /// Border color for unfocused cells and panels.
    pub border: Option<String>,
    /// Border color for the focused cell.
    pub border_active: Option<String>,
    /// Border color for visually selected cells (`V`).
    pub border_visual: Option<String>,
    /// Accent color for code cell headers and indicators.
    pub code: Option<String>,
    /// Accent color for markdown cell headers.
    pub markdown: Option<String>,
    /// Accent color for raw/LaTeX cell headers.
    pub raw: Option<String>,
    /// Color for the bold `output` divider label and primary output framing.
    pub output: Option<String>,
    /// Color for `stderr` output text and labels.
    pub stderr: Option<String>,
    /// Color for tracebacks and inline diagnostic error (`■`) messages.
    pub error: Option<String>,
    /// Secondary muted text color (line numbers, dividers, hints).
    pub muted: Option<String>,
    /// Status bar background color.
    pub status_bg: Option<String>,
    /// Status bar foreground text color.
    pub status_fg: Option<String>,
    /// Foreground text color inside solid mode badges (`VIEW`, `NORMAL`, `INSERT`).
    pub badge_fg: Option<String>,
    /// Color for cell marks (`ma`, sidebar marks).
    pub mark: Option<String>,
    /// Background fill color for floating panels (completion, output menu, which-key).
    pub panel_bg: Option<String>,
    /// Highlight background color for the selected row inside floating panels.
    pub panel_sel: Option<String>,
}

/// UI layout, border, and mode defaults under `[ui]`.
#[derive(Deserialize, Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct UiConfig {
    /// Cell presentation style: `"bordered"` (minimalist cards) or `"gutter"` (`▌ ` bar).
    pub cell_style: CellStyle,
    /// Box border style when `cell_style = "bordered"`: `"rounded"`, `"plain"`, `"double"`, or `"thick"`.
    pub border_type: BorderStyle,
    /// Horizontal padding inside cell borders (in columns).
    pub cell_padding: u16,
    /// Vertical top and bottom padding inside bordered code cells (in rows).
    pub cell_vpadding: u16,
    /// Blank rows between cell cards.
    pub cell_gap: u16,
    /// Show 1-based line numbers inside code cells.
    pub show_line_numbers: bool,
    /// Show cell execution duration in the cell header.
    pub show_execution_time: bool,
    /// Show the marks sidebar when marks exist and the terminal is wide enough.
    pub show_marks_sidebar: bool,
    /// Keep a fixed output window height (`max_output_rows`) in normal view whenever a cell has output.
    pub fixed_output_window: bool,
    /// Render inline and output images (toggle live with `gi` or `:images`).
    pub render_images: bool,
    /// Record captured output images as `image[1, 2]` placeholders and view them in a popup (toggle live with `gp` or `:imagepopup`).
    pub image_popup: bool,
    /// Automatically center the focused cell in the viewport when navigating.
    pub center_focused_cell: bool,
    /// Status bar density: `"full"`, `"minimal"`, or `"hidden"`.
    pub status_bar: StatusBarMode,
    /// Default layout in cell fullscreen mode (`zf`): `"stacked"` or `"split"`.
    pub fullscreen_layout: FullscreenLayout,
    /// Automatically enter cell fullscreen mode when editing a cell.
    pub fullscreen_on_edit: bool,
    /// Wrap long output lines in the fullscreen output viewer (`O` -> view).
    pub output_wrap: bool,
    /// Horizontal outer margin (columns on each side) for minimalist/zen framing (`0` = full width).
    pub zen_margins: u16,
    /// Where to show the which-key style hint menu when a prefix key (`<leader>`, `g`, `z`, `d`, `y`, `m`, `'`, `` ` ``) is pressed: `"bottom-right"`, `"bottom-left"`, or `"off"`.
    pub prefix_hint: PrefixHint,
    /// Per-token color overrides (`[ui.colors]`).
    pub colors: UiColors,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            cell_style: CellStyle::Bordered,
            border_type: BorderStyle::Rounded,
            cell_padding: 1,
            cell_vpadding: 1,
            cell_gap: 0,
            show_line_numbers: true,
            show_execution_time: true,
            show_marks_sidebar: true,
            fixed_output_window: true,
            render_images: true,
            image_popup: false,
            center_focused_cell: true,
            status_bar: StatusBarMode::Full,
            fullscreen_layout: FullscreenLayout::Stacked,
            fullscreen_on_edit: false,
            output_wrap: true,
            zen_margins: 0,
            prefix_hint: PrefixHint::BottomRight,
            colors: UiColors::default(),
        }
    }
}

#[derive(Deserialize, Serialize, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    // These doc comments are the user documentation: `jotter --generate`
    // turns them into the docs site's configuration reference (markdown;
    // an empty `///` line starts a new paragraph).
    /// Images taller than this many terminal rows are scaled down to fit. `0`, the default, means
    /// no limit: an image is shown at its own size and only scaled down when it is wider than the
    /// window. Set a limit to keep tall plots from pushing the next cell off the
    /// screen. See [images and plots](/jotter/guides/outputs/#images).
    pub max_image_rows: u16,
    /// How many screen pixels one pixel of an output image's size takes. `0`, the default, picks
    /// it from your terminal's font size, so that a plot is as large next to the text as it is in
    /// JupyterLab; on a HiDPI screen that enlarges plots, and matplotlib's `retina` format keeps
    /// them sharp. Set `1` to show images pixel for pixel. See [images and
    /// plots](/jotter/guides/outputs/#images).
    pub image_scale: f32,
    /// The format matplotlib draws inline figures in, set on every Python kernel jOtter starts:
    /// `"retina"` (matplotlib's name for PNGs with twice the pixels, which stay sharp when
    /// enlarged, on any screen), `"png"` or `"svg"`. Empty, the default, leaves the kernel's own
    /// setting alone. `"retina"` makes saved notebooks larger. It is the same as running `%config
    /// InlineBackend.figure_format = "retina"` in a cell. See
    /// [images](/jotter/guides/outputs/#images).
    pub figure_format: String,
    /// Display math taller than this many terminal rows is scaled down to fit: `$$…$$` in
    /// markdown, latex cells, and LaTeX outputs such as SymPy's. Inline `$…$` math always takes
    /// one row. See [math](/jotter/guides/math/).
    pub max_math_rows: u16,
    /// Outputs taller than this many rows are shown in a scrollable viewport instead of in full.
    /// Scroll it with `[` and `]` or the mouse wheel; `:rows 30` changes the limit until you quit.
    /// See [long outputs](/jotter/guides/outputs/#long-outputs).
    pub max_output_rows: usize,
    /// How often, in seconds, jOtter writes an autosave when there are unsaved changes. Autosaves
    /// go to `~/.local/state/jotter/autosave/`, never next to the notebook; see [data
    /// safety](/jotter/guides/data-safety/#autosave-and-recovery). Values below 1 count as 1.
    pub autosave_secs: u64,
    /// Theme for both code/editor syntax highlighting and UI chrome (borders, status bar, overlays).
    /// Supports presets (`"gruvbox-dark"`, `"catppuccin-mocha"`, `"tokyo-night"`, `"nord"`,
    /// `"minimal-dark"`, `"minimal-light"`), and syntax themes (`"base16-ocean.dark"`,
    /// `"base16-ocean.light"`, `"base16-eighties.dark"`, `"base16-mocha.dark"`, `"InspiredGitHub"`,
    /// `"Solarized (dark)"`, `"Solarized (light)"`, `"gruvbox-light"`, `"dracula"`).
    ///
    /// On a light terminal background, use `minimal-light`, `base16-ocean.light`, `InspiredGitHub`
    /// or `Solarized (light)`. See them all in the [theme gallery](/jotter/reference/themes/).
    pub theme: String,
    /// The cell editor. `"auto"`, the default, uses an embedded Neovim with your config and
    /// plugins when `nvim` is on your `PATH`, and jOtter's own vim-style editor otherwise.
    /// `"nvim"` asks for Neovim and says so in the status line when it can't start. `"builtin"`
    /// always uses jOtter's own editor.
    ///
    /// If Neovim fails to start or crashes, jOtter falls back to the builtin editor for the rest
    /// of the session. See [embedded Neovim](/jotter/guides/neovim/).
    pub editor: EditorChoice,
    /// When Neovim is the cell editor: load your Neovim config and plugins. jOtter sets
    /// `g:jotter = 1` before your config runs, so you can skip plugins that make no sense inside a
    /// cell. Set to `false` for a clean Neovim (`-u NONE`).
    pub nvim_user_config: bool,
    /// Python kernels: use IPython's Jedi completer for every completion. Jedi completes names
    /// from code that hasn't run yet, but is slow. When `false`, jOtter uses IPython's fast
    /// completer and asks Jedi only when the fast one finds nothing; see
    /// [completion](/jotter/guides/completion/#where-completions-come-from-python).
    pub jedi: bool,
    /// Open completion automatically when you type `.` after a name or inside a function call.
    /// When `false`, completion opens only with `complete_key`.
    pub complete_on_dot: bool,
    /// Key that triggers completion manually in insert mode: `"ctrl+space"` (default), `"tab"`,
    /// `"ctrl+<char>"`, `"alt+<char>"`, or `"none"` to disable manual triggering.
    ///
    /// Note: when `"ctrl+space"` (the default) or another non-`Tab` binding is used, `Tab`
    /// inserts indentation when the menu is closed and still cycles candidates once open.
    pub complete_key: String,
    /// Show the signature of the function you are calling, in a popup under the line, with the
    /// argument you are typing highlighted. It opens when you type `(` after a name and follows
    /// the cursor through the call. The kernel only knows functions that exist, so a function from
    /// a cell that hasn't run shows nothing. See
    /// [completion](/jotter/guides/completion/#signature-help).
    pub signature_help: bool,
    /// Show plots in your terminal's colours: a figure's white background becomes the terminal
    /// background and black text and axes become the terminal foreground, while coloured lines
    /// keep their hue. Only the display changes; the notebook, its saved outputs and files written
    /// with `savefig` keep their original colours. It applies to images with a large white
    /// background and no transparency, and to the white frame around a picture, so photos and
    /// figures you styled yourself are left alone.
    /// See [outputs](/jotter/guides/outputs/#plots-in-your-terminals-colours).
    pub recolor_plots: bool,
    /// The command that formats a code cell with `f` (or every code cell with `F`). It gets the
    /// cell's source on standard input and must print the formatted source on standard output. It
    /// runs through `sh` in the notebook's directory, so pipelines such as `isort - | black -q -`
    /// work and your project's formatter settings (`pyproject.toml`, `ruff.toml`) apply. If it
    /// fails, for example on a syntax error, the cell is left as it was. See
    /// [formatting](/jotter/guides/formatting/) for commands for other formatters and languages.
    pub formatter: String,
    /// Format every code cell with `formatter` each time you save with `w`, `W` or `:w`. Autosaves
    /// don't format.
    pub format_on_save: bool,
    /// Leader prefix key in notebook mode, like Neovim's `mapleader`: `" "` (Space, default),
    /// `"\\"`, `","`, `";"`, or `"none"` to disable.
    pub leader: String,
    /// UI layout, border, and mode configuration (`[ui]` and `[ui.colors]`).
    pub ui: UiConfig,
    /// SQL connection defaults and named aliases (`[sql]`).
    pub sql: SqlConfig,
}

/// SQL execution defaults and named connection aliases (`[sql]`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct SqlConfig {
    /// Default SQL DSN or connection alias when a `%%sql` cell omits one.
    pub default_dsn: Option<String>,
    /// Default row limit for SQL queries when `--limit` is omitted (`0` = unlimited).
    pub default_limit: usize,
    /// Named SQL connection aliases (supports `$ENV_VAR` expansion).
    pub connections: std::collections::HashMap<String, String>,
    /// SQL LSP server (`"auto"`, `"sqls"`, `"sql-language-server"`, or `"off"`).
    pub lsp: String,
}

impl Default for SqlConfig {
    fn default() -> Self {
        Self {
            default_dsn: None,
            default_limit: 500,
            connections: std::collections::HashMap::new(),
            lsp: "auto".into(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_image_rows: 0,
            image_scale: 0.0,
            figure_format: String::new(),
            max_math_rows: 4,
            max_output_rows: 5,
            autosave_secs: 30,
            theme: "base16-ocean.dark".into(),
            editor: EditorChoice::Auto,
            nvim_user_config: true,
            jedi: false,
            complete_on_dot: true,
            complete_key: "ctrl+space".into(),
            signature_help: true,
            recolor_plots: true,
            formatter: "ruff format -".into(),
            format_on_save: false,
            leader: " ".into(),
            ui: UiConfig::default(),
            sql: SqlConfig::default(),
        }
    }
}

impl Config {
    /// Parse `leader` string into its trigger character (`None` disables leader).
    pub fn parse_leader(s: &str) -> Option<char> {
        let lower = s.trim().to_ascii_lowercase();
        if s == " " || lower == "space" || lower == "<space>" {
            return Some(' ');
        }
        if lower.is_empty() || lower == "none" || lower == "off" {
            return None;
        }
        let mut chars = s.chars();
        let ch = chars.next()?;
        chars.next().is_none().then_some(ch)
    }

    pub fn leader_char(&self) -> Option<char> {
        Self::parse_leader(&self.leader)
    }

    /// True if `key` matches the configured manual completion shortcut (`complete_key`).
    pub fn matches_complete_key(&self, key: crossterm::event::KeyEvent) -> bool {
        use crossterm::event::{KeyCode, KeyModifiers};
        let raw = self.complete_key.trim().to_ascii_lowercase();
        let norm = raw.trim_start_matches('<').trim_end_matches('>');
        if norm.is_empty() || norm == "none" || norm == "off" {
            return false;
        }
        if norm == "ctrl+space" || norm == "c-space" || norm == "ctrl-space" {
            return matches!(key.code, KeyCode::Char(' ') | KeyCode::Char('\0'))
                && key.modifiers == KeyModifiers::CONTROL;
        }
        if norm == "tab" {
            return key.code == KeyCode::Tab && key.modifiers == KeyModifiers::NONE;
        }
        if let Some(rest) = norm
            .strip_prefix("ctrl+")
            .or_else(|| norm.strip_prefix("c-"))
            .or_else(|| norm.strip_prefix("ctrl-"))
            && let Some(ch) = single_char(rest)
        {
            return key.code == KeyCode::Char(ch) && key.modifiers == KeyModifiers::CONTROL;
        }
        if let Some(rest) = norm
            .strip_prefix("alt+")
            .or_else(|| norm.strip_prefix("a-"))
            .or_else(|| norm.strip_prefix("alt-"))
            && let Some(ch) = single_char(rest)
        {
            return key.code == KeyCode::Char(ch) && key.modifiers == KeyModifiers::ALT;
        }
        false
    }

    pub fn leader_label(c: char) -> String {
        if c == ' ' { "Space".into() } else { c.to_string() }
    }

    pub fn ui_theme(&self) -> UiThemePreset {
        UiThemePreset::from_theme_name(&self.theme)
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub fn get() -> &'static Config {
    // unit tests never load a file: pin them to the builtin editor, so they
    // don't depend on whether nvim is installed
    #[cfg(test)]
    let default = || Config { editor: EditorChoice::Builtin, ..Config::default() };
    #[cfg(not(test))]
    let default = Config::default;
    CONFIG.get_or_init(default)
}

pub fn path() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|d| d.join("jotter/config.toml"))
}

/// `$XDG_STATE_HOME/jotter` (default `~/.local/state/jotter`): autosaves.
pub fn state_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .map(|d| d.join("jotter"))
}

/// Load the config file (once, before `get`). Returns a user-facing warning
/// if the file exists but is invalid; defaults apply either way.
pub fn init() -> Option<String> {
    let path = path()?;
    let text = std::fs::read_to_string(&path).ok()?;
    match toml::from_str(&text) {
        Ok(c) => {
            let _ = CONFIG.set(c);
            None
        }
        Err(e) => Some(format!("config ignored ({}): {e}", path.display())),
    }
}

fn single_char(s: &str) -> Option<char> {
    let mut chars = s.chars();
    let ch = chars.next()?;
    chars.next().is_none().then_some(ch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_config_parses_and_unknown_keys_error() {
        let c: Config = toml::from_str("max_output_rows = 30").unwrap();
        assert_eq!(c.max_output_rows, 30);
        assert_eq!(c.max_image_rows, 0); // default kept
        assert!(toml::from_str::<Config>("max_outpt_rows = 30").is_err()); // typo caught
    }

    #[test]
    fn editor_is_auto_by_default_and_a_typo_is_an_error() {
        assert_eq!(Config::default().editor, EditorChoice::Auto);
        let c: Config = toml::from_str(r#"editor = "nvim""#).unwrap();
        assert_eq!(c.editor, EditorChoice::Nvim);
        let err = toml::from_str::<Config>(r#"editor = "neovim""#).unwrap_err().to_string();
        assert!(err.contains("neovim") && err.contains("builtin"), "{err}");
    }

    /// `auto` in both directions: `nvim` on `PATH` means Neovim, none means builtin.
    #[test]
    fn auto_uses_nvim_only_when_it_is_on_path() {
        let dir = std::env::temp_dir().join(format!("jotter-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("nvim"), "").unwrap();
        let with = std::env::join_paths([std::env::temp_dir().join("no-such-dir"), dir.clone()]);
        let with = with.unwrap();
        assert!(EditorChoice::Auto.wants_nvim(Some(&with)));
        assert!(!EditorChoice::Auto.wants_nvim(Some(OsStr::new(""))));
        assert!(!EditorChoice::Auto.wants_nvim(None));
        assert!(EditorChoice::Nvim.wants_nvim(None));
        assert!(!EditorChoice::Builtin.wants_nvim(Some(&with)));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn ui_config_and_theme_parse_with_unknown_field_checks() {
        let c: Config = toml::from_str(
            r##"
            theme = "tokyo-night"
            [ui]
            cell_style = "gutter"
            border_type = "plain"
            status_bar = "minimal"
            fullscreen_layout = "split"
            image_popup = true
            prefix_hint = "bottom-left"
            zen_margins = 4
            [ui.colors]
            accent = "#7aa2f7"
            border = "dark_gray"
            "##,
        )
        .unwrap();
        assert_eq!(c.theme, "tokyo-night");
        assert_eq!(c.ui_theme(), UiThemePreset::TokyoNight);
        assert_eq!(c.ui.cell_style, CellStyle::Gutter);
        assert_eq!(c.ui.border_type, BorderStyle::Plain);
        assert_eq!(c.ui.status_bar, StatusBarMode::Minimal);
        assert_eq!(c.ui.fullscreen_layout, FullscreenLayout::Split);
        assert!(c.ui.image_popup);
        assert_eq!(c.ui.prefix_hint, PrefixHint::BottomLeft);
        assert_eq!(c.ui.zen_margins, 4);
        assert_eq!(c.ui.colors.accent.as_deref(), Some("#7aa2f7"));
        assert!(toml::from_str::<Config>("[ui]\nbad_key = 1").is_err());
        assert!(toml::from_str::<Config>("[ui.colors]\nbad_color = \"red\"").is_err());
    }

    #[test]
    fn leader_and_prefix_hint_defaults_and_parsing() {
        let def = Config::default();
        assert_eq!(def.leader, " ");
        assert_eq!(def.leader_char(), Some(' '));
        assert_eq!(def.ui.prefix_hint, PrefixHint::BottomRight);
        assert_eq!(Config::leader_label(' '), "Space");
        assert_eq!(Config::leader_label('\\'), "\\");

        let bs: Config = toml::from_str(r#"leader = "\\""#).unwrap();
        assert_eq!(bs.leader_char(), Some('\\'));

        let sp: Config = toml::from_str(r#"leader = "space""#).unwrap();
        assert_eq!(sp.leader_char(), Some(' '));

        let none: Config = toml::from_str(r#"leader = "none""#).unwrap();
        assert_eq!(none.leader_char(), None);

        let off: Config = toml::from_str("[ui]\nprefix_hint = \"off\"").unwrap();
        assert_eq!(off.ui.prefix_hint, PrefixHint::Off);
    }

    #[test]
    fn complete_key_defaults_and_matching() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let def = Config::default();
        assert_eq!(def.complete_key, "ctrl+space");
        assert!(def.matches_complete_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL)));
        assert!(
            def.matches_complete_key(KeyEvent::new(KeyCode::Char('\0'), KeyModifiers::CONTROL))
        );
        assert!(!def.matches_complete_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)));

        let tab_cfg: Config = toml::from_str(r#"complete_key = "tab""#).unwrap();
        assert!(tab_cfg.matches_complete_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)));

        let ctrl_n: Config = toml::from_str(r#"complete_key = "ctrl+k""#).unwrap();
        assert!(
            ctrl_n.matches_complete_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL))
        );

        let none: Config = toml::from_str(r#"complete_key = "none""#).unwrap();
        assert!(
            !none.matches_complete_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL))
        );
    }
}
