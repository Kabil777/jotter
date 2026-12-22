#![allow(deprecated)] // Picker::from_fontsize is the only headless constructor
use base64::Engine;
use ratatui_image::{FontSize, picker::Picker};
use serde_json::Value;
use syntect::highlighting::ThemeSet;

use super::{block::*, cache::*, overlays::*, *};
use crate::notebook::Notebook;

// 1x1 transparent png
const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGNgAAIAAAUAAXpeqz8AAAAASUVORK5CYII=";

/// The resize gives the size asked for and weights colour by alpha: a red
/// line on a transparent background stays red instead of darkening towards
/// the transparent pixels' black.
#[test]
fn resize_keeps_colour_next_to_transparency() {
    let mut img = image::RgbaImage::new(10, 10);
    for y in 0..10 {
        img.put_pixel(5, y, image::Rgba([255, 0, 0, 255]));
    }
    let out = resize(image::DynamicImage::ImageRgba8(img), 23, 17).to_rgba8();
    assert_eq!(out.dimensions(), (23, 17));
    assert!(out.pixels().any(|p| p[3] > 200), "the line is gone");
    for p in out.pixels().filter(|p| p[3] > 32) {
        assert!(p[0] > 230 && p[1] < 16 && p[2] < 16, "{p:?}");
    }
}

/// The placeholders of an image sent through shared memory carry no
/// transmit of their own: the crate's would replace the image with its
/// single pixel.
#[test]
fn kitty_placeholders_transmit_nothing() {
    use ratatui::widgets::Widget;
    let size = ratatui::layout::Size::new(3, 2);
    let proto = kitty_placeholders(size, 7_000_003).unwrap();
    let area = Rect::new(0, 0, 3, 2);
    let mut buf = ratatui::buffer::Buffer::empty(area);
    ratatui_image::sliced::SlicedImage::new(&proto, (0, 0).into()).render(area, &mut buf);
    for cell in buf.content() {
        assert!(cell.symbol().starts_with('\u{10EEEE}'), "{:?}", cell.symbol());
    }
}

/// Shared-memory transmits wait for the flush before the next frame.
#[test]
fn kitty_transmits_wait_for_the_flush() {
    queue_kitty_transmit("\x1b_Gi=7000004,t=s;x\x1b\\");
    let mut out = Vec::new();
    flush_kitty_transmits(&mut out).unwrap();
    assert!(String::from_utf8(out).unwrap().contains("i=7000004,t=s"));
    let mut out = Vec::new();
    flush_kitty_transmits(&mut out).unwrap();
    assert!(!String::from_utf8(out).unwrap().contains("7000004"));
}

/// A dropped image's delete is held back for the flush after the next
/// frame, so its replacement is on screen first.
#[test]
fn kitty_deletes_wait_for_the_flush() {
    drop(KittyImage { id: 7_000_001, tmux: false });
    drop(KittyImage { id: 7_000_002, tmux: true });
    let mut out = Vec::new();
    flush_kitty_deletes(&mut out).unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("\x1b_Ga=d,d=I,i=7000001,q=2\x1b\\"), "{out:?}");
    assert!(out.contains("\x1bPtmux;\x1b\x1b_Ga=d,d=I,i=7000002,q=2\x1b\x1b\\\x1b\\"), "{out:?}");
}

#[test]
fn stderr_is_styled_apart_from_stdout() {
    let style = |name| {
        let out = serde_json::json!({"output_type": "stream", "name": name, "text": "x\n"});
        output_lines(&out)[0].style
    };
    assert_eq!(style("stdout"), OUTPUT_STYLE);
    assert_eq!(style("stderr"), STDERR_STYLE);
}

/// IPython < 9.14 highlights the error range as syntax colours on yellow.
#[test]
fn traceback_highlight_is_black_on_yellow() {
    let out = serde_json::json!({"output_type": "error",
            "traceback": ["x = \x1b[38;5;255;43mf\x1b[38;5;70;43m(a)\x1b[39;49m"]});
    let line = &output_lines(&out)[0];
    let hl: Vec<_> = line.spans.iter().filter(|s| s.style.bg.is_some()).collect();
    assert!(!hl.is_empty());
    assert!(hl.iter().all(|s| s.style.fg == Some(Color::Black)), "{line:?}");
}

/// Invalid code (`f"{}"`, `np.(`) gets the theme's `invalid` style: text in
/// the background colour on a coloured background. It must stay visible.
#[test]
fn invalid_code_stays_visible_in_every_theme() {
    let nb = Notebook { cells: Vec::new(), extra: serde_json::Map::new(), header: None };
    let mut r = Rendered::build(&nb, None, Default::default());
    for (name, theme) in ThemeSet::load_defaults().themes {
        let bg = theme.settings.background.map(|c| Color::Rgb(c.r, c.g, c.b));
        r.theme = theme;
        for src in ["x = f\"{}\"\n", "return np.(x, ddof=1) / np.sqrt(N)\n"] {
            for span in r.highlight(src, "python").iter().flat_map(|l| &l.spans) {
                let hidden = span.style.fg == bg && span.style.bg.is_none();
                assert!(
                    !hidden || span.content.trim().is_empty(),
                    "{name}: {:?} drawn in the background colour",
                    span.content
                );
            }
        }
    }
}

#[test]
fn visual_selection_ranges() {
    use ModeKind::*;
    // charwise, anchor below/after cursor (selection is direction-free)
    assert_eq!(sel_range(Visual, (1, 4), (0, 2), 0, 10), Some((2, 9)));
    assert_eq!(sel_range(Visual, (1, 4), (0, 2), 1, 10), Some((0, 4)));
    assert_eq!(sel_range(Visual, (0, 4), (0, 2), 0, 10), Some((2, 4)));
    assert_eq!(sel_range(Visual, (0, 0), (0, 0), 3, 5), None);
    // linewise: whole line for every row in range
    assert_eq!(sel_range(VisualLine, (0, 3), (2, 0), 1, 7), Some((0, 6)));
    // blockwise: same col range on every row
    assert_eq!(sel_range(VisualBlock, (0, 5), (2, 2), 1, 10), Some((2, 5)));
    assert_eq!(sel_range(Normal, (0, 0), (2, 0), 1, 5), None);
}

#[test]
fn overlay_splits_spans_at_selection_bounds() {
    let mut line = Line::from(vec![Span::raw("abc"), Span::raw("def")]);
    overlay_reversed(&mut line, 2, 4); // "c" + "de"
    let flags: Vec<(String, bool)> = line
        .spans
        .iter()
        .map(|s| (s.content.to_string(), s.style.add_modifier.contains(Modifier::REVERSED)))
        .collect();
    assert_eq!(
        flags,
        [("ab".into(), false), ("c".into(), true), ("de".into(), true), ("f".into(), false)]
    );
    // empty line inside a linewise selection still shows a mark
    let mut empty = Line::raw("");
    overlay_reversed(&mut empty, 0, 0);
    assert_eq!(line_chars(&empty), 1);
}

#[test]
fn try_image_steps() {
    let b64: String = PNG.split_whitespace().collect();
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).expect("b64 decode");
    let img = image::load_from_memory(&bytes).expect("png load");
    assert_eq!((img.width(), img.height()), (1, 1));
}

#[test]
fn image_output_reserves_lines_and_creates_protocol() {
    let cell: Cell = serde_json::from_value(serde_json::json!({
        "cell_type": "code",
        "source": ["x"],
        "outputs": [{"output_type": "display_data", "metadata": {},
                     "data": {"image/png": PNG}}],
        "metadata": {}
    }))
    .unwrap();
    let nb = Notebook { cells: vec![cell], extra: serde_json::Map::new(), header: None };
    let picker = Picker::from_fontsize(FontSize::new(8, 16));
    let mut r = Rendered::build(&nb, Some(picker), Default::default());
    r.ensure(0, &nb.cells[0]);
    let block = &r.blocks[0];
    assert_eq!(block.src_lines, 1);
    assert_eq!(block.images.len(), 1);
    // 1px image -> 1 row reserved
    assert_eq!(block.lines.len(), 1 + block.images[0].rows as usize);

    // without a picker: placeholder text instead
    let mut r = Rendered::build(&nb, None, Default::default());
    r.ensure(0, &nb.cells[0]);
    assert!(r.blocks[0].images.is_empty());
    assert_eq!(r.blocks[0].lines.len(), 2);
}

#[test]
fn images_show_at_their_size_fitted_to_the_width() {
    let nb = Notebook { cells: vec![], extra: serde_json::Map::new(), header: None };
    let picker = Picker::from_fontsize(FontSize::new(8, 16));
    let mut r = Rendered::build(&nb, Some(picker), Default::default());
    let image = || image::DynamicImage::new_rgba8(640, 480);
    // fits the width: its own size, however tall (no row cap by default)
    r.width = 100;
    let entry = r.image_entry(image(), false).unwrap();
    assert_eq!((entry.cols, entry.rows, entry.px), (80, 30, (640, 480)));
    // small image: untouched, ceil to cells
    let entry = r.image_entry(image::DynamicImage::new_rgba8(100, 100), false).unwrap();
    assert_eq!((entry.cols, entry.rows), (13, 7));
    // wider than the body (less the gutter: 38 cols = 304 px): scaled down
    r.width = 40;
    let entry = r.image_entry(image(), false).unwrap();
    assert_eq!((entry.cols, entry.px, entry.want), (38, (304, 228), Some((640, 480))));
    // native-size toggle: its pixels whatever the width, never refitted
    let entry = r.image_entry(image(), true).unwrap();
    assert_eq!((entry.cols, entry.rows, entry.want), (80, 30, None));

    // kitty fills whole cells: padded to them, never stretched
    let padded = pad_to_cells(image(), ratatui::layout::Size::new(54, 19), FontSize::new(12, 26));
    assert_eq!((padded.width(), padded.height()), (648, 494));
    // centred, its pixels untouched (half-transparent ones too), the rest clear
    let mut small = image::RgbaImage::new(3, 2);
    small.pixels_mut().zip(1..).for_each(|(p, i)| *p = image::Rgba([10 * i, 200, 7, 40 * i]));
    let size = ratatui::layout::Size::new(1, 1);
    let padded = pad_to_cells(small.clone().into(), size, FontSize::new(6, 5)).to_rgba8();
    assert_eq!(padded.dimensions(), (6, 5));
    for (x, y, p) in padded.enumerate_pixels() {
        let inside = (1..4).contains(&x) && (1..3).contains(&y);
        let want = if inside { *small.get_pixel(x - 1, y - 1) } else { image::Rgba([0; 4]) };
        assert_eq!(*p, want, "at {x},{y}");
    }

    // the row cap, when set, applies after the width
    assert_eq!(fit_px((640, 480), 0, 0), (640, 480));
    assert_eq!(fit_px((640, 480), 0, 288), (384, 288));
    assert_eq!(fit_px((640, 480), 320, 120), (160, 120));
}

#[test]
fn image_outputs_take_their_size_from_metadata() {
    let out =
        |meta: serde_json::Value| serde_json::json!({"data": {"image/png": ""}, "metadata": meta});
    // retina: twice the pixels, shown at the size of a plain figure
    let retina = out(serde_json::json!({"image/png": {"width": 640, "height": 480}}));
    assert_eq!(display_px(&retina, (1280, 960)), (640, 480));
    // one side given: the other follows the aspect ratio
    let wide = out(serde_json::json!({"image/png": {"width": 320}}));
    assert_eq!(display_px(&wide, (1280, 960)), (320, 240));
    assert_eq!(display_px(&out(serde_json::json!({})), (640, 480)), (640, 480));
    // a 26px row is 26/17 JupyterLab code lines; small fonts never shrink
    assert_eq!((640.0 * image_scale(26)) as u32, 978);
    assert_eq!(image_scale(16), 1.0);
}

#[test]
fn a_width_change_refits_images() {
    let png = {
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(640, 480)
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        base64::engine::general_purpose::STANDARD.encode(buf.into_inner())
    };
    let cell: Cell = serde_json::from_value(serde_json::json!({
        "cell_type": "code", "source": "", "metadata": {},
        "outputs": [{"output_type": "display_data", "data": {"image/png": png}, "metadata": {}}],
    }))
    .unwrap();
    let nb = Notebook { cells: vec![cell], extra: serde_json::Map::new(), header: None };
    let picker = Picker::from_fontsize(FontSize::new(8, 16));
    let mut r = Rendered::build(&nb, Some(picker), Default::default());
    let shown = |r: &mut Rendered, width| {
        r.relayout(width, &nb);
        r.ensure(0, &nb.cells[0]);
        (r.blocks[0].images[0].cols, r.blocks[0].rows.2)
    };
    assert_eq!(shown(&mut r, 100), (80, 30));
    assert_eq!(shown(&mut r, 40), (38, 15)); // narrower: scaled down
    assert_eq!(shown(&mut r, 100), (80, 30)); // and back
    // wide enough either way: the rendered block is kept, only rewrapped
    r.relayout(120, &nb);
    assert!(r.blocks[0].rendered);
}

#[test]
fn all_inline_math_becomes_images() {
    let cell: Cell = serde_json::from_value(serde_json::json!({
            "cell_type": "markdown",
            "metadata": {},
            "source": "on the $\\tau$ grid, and $ \\int_0^\\infty \\frac{1}{x^2} $ too\n## Read off $\\tau_\\mathrm{int}$"
        }))
        .unwrap();
    let nb = Notebook { cells: vec![cell], extra: serde_json::Map::new(), header: None };
    let picker = Picker::from_fontsize(FontSize::new(8, 16));
    let mut r = Rendered::build(&nb, Some(picker), Default::default());
    r.ensure(0, &nb.cells[0]);
    let block = &r.blocks[0];
    assert_eq!(block.images.len(), 3, "heading math renders too");
    assert_eq!((block.images[2].line, block.images[2].col), (1, "Read off ".len() as u16));
    // ALL inline math is exactly one row; too small => author uses $$
    assert!(block.images.iter().all(|i| i.rows == 1));
    assert_eq!(block.images[0].col, "on the ".len() as u16);
    assert_eq!(block.lines.len(), 2);
}

#[test]
fn long_output_windows_scrolls_and_collapses() {
    let text: String = (0..40).map(|i| format!("l{i}")).collect::<Vec<_>>().join("\n");
    let cell: Cell = serde_json::from_value(serde_json::json!({
        "cell_type": "code", "source": "x", "metadata": {},
        "outputs": [{"output_type": "stream", "name": "stdout", "text": text}]
    }))
    .unwrap();
    let nb = Notebook { cells: vec![cell], extra: serde_json::Map::new(), header: None };
    let mut r = Rendered::build(&nb, None, Default::default());
    r.ensure(0, &nb.cells[0]);
    let b = &mut r.blocks[0];
    let len = b.out_len();
    assert!(len > max_output_rows());
    // default follows the tail
    assert_eq!(b.window(), (len - max_output_rows(), max_output_rows(), true));
    b.scroll_output(-5);
    assert_eq!(b.win_start(), len - max_output_rows() - 5);
    b.scroll_output(100); // clamped and re-pinned to the tail
    assert_eq!(b.window().0, len - max_output_rows());
    b.collapsed = true;
    assert_eq!(b.window(), (0, 0, true));
    assert!(!b.output_scrollable());
    // `:rows 3` stands in for the config's limit
    b.collapsed = false;
    assert_eq!(set_max_output_rows(Some(3)), 3);
    assert_eq!(b.window(), (len - 3, 3, true));
    assert_eq!(set_max_output_rows(None), crate::config::get().max_output_rows);
}

#[test]
fn images_never_force_an_output_viewport() {
    let nb = Notebook { cells: vec![], extra: serde_json::Map::new(), header: None };
    let picker = Picker::from_fontsize(FontSize::new(8, 16));
    let r = Rendered::build(&nb, Some(picker), Default::default());
    // a full-size plot: 30 reserved rows, above the 15-row text budget
    let entry = r.image_entry(image::DynamicImage::new_rgba8(640, 480), false).unwrap();
    let rows = entry.rows as usize;
    let mut block = CellBlock {
        lines: vec![Line::raw(""); 1 + rows + 1], // source + image + one text line
        src_lines: 1,
        images: vec![InlineImage { line: 1, ..entry }],
        src_map: Vec::new(),
        out_scroll: usize::MAX,
        collapsed: false,
        full_images: false,
        rendered: true,
        ..CellBlock::empty()
    };
    block.rewrap(0, GUTTER, 0);
    assert_eq!(block.window(), (0, rows + 1, false), "plot arrives whole");
    // only genuine text spam scrolls: image rows extend the budget
    block.lines.extend(vec![Line::raw(""); 40]);
    block.rewrap(0, GUTTER, 0);
    let (start, shown, footer) = block.window();
    assert!(footer);
    assert_eq!(shown, max_output_rows() + rows);
    assert_eq!(start, block.out_len() - shown);
}

#[test]
fn a_language_without_a_grammar_uses_the_kernels_lexer_hint() {
    let cell: Cell = serde_json::from_value(serde_json::json!({
        "cell_type": "code", "metadata": {}, "source": "x := 1", "outputs": []
    }))
    .unwrap();
    let mut extra = serde_json::Map::new();
    extra.insert(
        "metadata".into(),
        serde_json::json!({"language_info": {"name": "giac", "pygments_lexer": "matlab"}}),
    );
    let nb = Notebook { cells: vec![cell], extra, header: None };
    let mut r = Rendered::build(&nb, None, Default::default());
    assert_eq!(r.cell_lang(&nb.cells[0]), "matlab");
    // and when the kernel reports it at run time
    r.set_language_info(
        &serde_json::json!({"name": "giac", "codemirror_mode": {"name": "matlab"}}),
    );
    assert_eq!(r.cell_lang(&nb.cells[0]), "matlab");
    // hints no grammar knows: the name stays, highlighted as plain text
    r.set_language_info(&serde_json::json!({"name": "giac", "pygments_lexer": "nosuchlexer"}));
    assert_eq!(r.cell_lang(&nb.cells[0]), "giac");
    // a known name wins over the hints
    r.set_language_info(&serde_json::json!({"name": "r", "pygments_lexer": "matlab"}));
    assert_eq!(r.cell_lang(&nb.cells[0]), "r");
}

const TOY_SYNTAX: &str = "%YAML 1.2\n---\nname: Toy\nfile_extensions: [toy]\nscope: source.toy\n\
     contexts:\n  main:\n    - match: '\\bfoo\\b'\n      scope: keyword.toy\n";

/// A fresh folder of grammars under the temp dir, removed on drop.
struct GrammarDir(std::path::PathBuf);

impl GrammarDir {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let dir = std::env::temp_dir().join(format!("jotter-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            std::fs::write(dir.join(file), text).unwrap();
        }
        Self(dir)
    }
}

impl Drop for GrammarDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn grammars_in_the_user_syntaxes_folder_are_loaded() {
    let dir = GrammarDir::new("syntaxes", &[("Toy.sublime-syntax", TOY_SYNTAX)]);
    let s = Syntaxes::with_user_dir(Some(dir.0.clone()));
    assert!(s.find("toy").is_some());
    assert!(s.find("python").is_some(), "bundled grammars stay");
    drop(dir);
    // a missing folder is fine
    let s = Syntaxes::with_user_dir(Some(std::env::temp_dir().join("jotter-no-such-dir")));
    assert!(s.find("python").is_some());
}

#[test]
fn a_grammar_that_fails_to_load_is_skipped_and_the_rest_load() {
    // Broken sorts first, so a loader that stops at the first error would miss Toy
    let dir = GrammarDir::new(
        "bad-syntaxes",
        &[("Broken.sublime-syntax", "not: [valid yaml"), ("Toy.sublime-syntax", TOY_SYNTAX)],
    );
    let s = Syntaxes::with_user_dir(Some(dir.0.clone()));
    assert!(s.find("toy").is_some());
    assert!(s.find("python").is_some());
}

/// User grammars live in a set of their own, so highlighting has to run
/// against that set, not the bundled one.
#[test]
fn a_user_grammar_highlights_its_cells() {
    let dir = GrammarDir::new("hl-syntaxes", &[("Toy.sublime-syntax", TOY_SYNTAX)]);
    let nb = Notebook { cells: vec![], extra: Default::default(), header: None };
    let mut r = Rendered::build(&nb, None, Default::default());
    r.syntaxes = Syntaxes::with_user_dir(Some(dir.0.clone()));
    let plain = r.highlight("foo bar", "txt");
    let toy = r.highlight("foo bar", "toy");
    let text = |l: &Vec<ratatui::text::Line>| {
        l[0].spans.iter().map(|s| s.content.to_string()).collect::<String>()
    };
    assert_eq!(text(&toy), "foo bar");
    assert_ne!(toy[0].spans.len(), plain[0].spans.len(), "foo is a keyword: {toy:?}");
}

/// A user grammar can't reach the bundled ones from its own set: one that
/// embeds python still loads, and the embedded part is left plain.
#[test]
fn a_user_grammar_that_embeds_a_bundled_one_still_loads() {
    let embeds = "%YAML 1.2\n---\nname: Wrap\nfile_extensions: [wrap]\nscope: source.wrap\n\
         contexts:\n  main:\n    - match: '<<'\n      embed: scope:source.python\n      escape: '>>'\n";
    let dir = GrammarDir::new("embed-syntaxes", &[("Wrap.sublime-syntax", embeds)]);
    let nb = Notebook { cells: vec![], extra: Default::default(), header: None };
    let mut r = Rendered::build(&nb, None, Default::default());
    r.syntaxes = Syntaxes::with_user_dir(Some(dir.0.clone()));
    assert!(r.syntaxes.find("wrap").is_some());
    let lines = r.highlight("a << x = 1 >> b", "wrap");
    let text: String = lines[0].spans.iter().map(|s| s.content.to_string()).collect();
    assert_eq!(text, "a << x = 1 >> b");
}

#[test]
fn julia_r_and_rust_cells_have_a_syntax_and_an_editor_suffix() {
    for (lang, ext) in [("julia", "jl"), ("r", "R"), ("rust", "rs")] {
        let cell: Cell = serde_json::from_value(serde_json::json!({
            "cell_type": "code", "metadata": {}, "source": "x = 1", "outputs": []
        }))
        .unwrap();
        let mut extra = serde_json::Map::new();
        extra.insert("metadata".into(), serde_json::json!({"kernelspec": {"language": lang}}));
        let nb = Notebook { cells: vec![cell], extra, header: None };
        let r = Rendered::build(&nb, None, Default::default());
        assert!(r.syntaxes.find(lang).is_some(), "{lang}");
        assert_eq!(r.edit_suffix(&nb.cells[0]), ext, "{lang}");
    }
}

#[test]
fn html_capable_outputs_show_their_plain_text() {
    // IRkernel's bundle for `c(1, 4, 9)`; without text/html (IPython's
    // Markdown()) the markdown is what the user asked for
    let text = |data: Value| -> String {
        let cell: Cell = serde_json::from_value(serde_json::json!({
            "cell_type": "code", "metadata": {}, "source": "x",
            "outputs": [{"output_type": "execute_result", "metadata": {}, "data": data}]
        }))
        .unwrap();
        let nb = Notebook { cells: vec![cell], extra: serde_json::Map::new(), header: None };
        let mut r = Rendered::build(&nb, None, Default::default());
        r.ensure(0, &nb.cells[0]);
        let lines = r.blocks[0].lines.iter();
        lines
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let r_vector = text(serde_json::json!({
        "text/html": "<ol><li>1</li><li>4</li><li>9</li></ol>",
        "text/markdown": "1. 1\n2. 4\n3. 9",
        "text/latex": "\\begin{enumerate}\\item 1\\end{enumerate}",
        "text/plain": "[1] 1 4 9"
    }));
    assert!(r_vector.contains("[1] 1 4 9"), "{r_vector}");
    let markdown = text(serde_json::json!({"text/markdown": "**b**", "text/plain": "<Markdown>"}));
    assert!(!markdown.contains("<Markdown>"), "{markdown}");
}

#[test]
fn markdown_click_map_points_at_source_lines() {
    let src = "# title\n\ntext\n| a |\n|---|\n| 1 |\nafter";
    let (_, _, map) = {
        let nb = Notebook { cells: vec![], extra: serde_json::Map::new(), header: None };
        let r = Rendered::build(&nb, None, Default::default());
        r.render_markdown(src, None, false)
    };
    // heading, blank, text, 3 table rows, trailing line -> identity here
    assert_eq!(map, vec![0, 1, 2, 3, 4, 5, 6]);
}

#[test]
fn markdown_links_emphasis_tables() {
    let src = "see [docs](https://x.y) with **bold** or *it*\n| a | b |\n|---|---|\n| 1 | 22 |";
    let cell: Cell = serde_json::from_value(serde_json::json!({
        "cell_type": "markdown", "metadata": {}, "source": src
    }))
    .unwrap();
    let nb = Notebook { cells: vec![cell], extra: serde_json::Map::new(), header: None };
    let mut r = Rendered::build(&nb, None, Default::default());
    r.ensure(0, &nb.cells[0]);
    let text: Vec<String> = r.blocks[0]
        .lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert!(text[0].contains("docs") && text[0].contains("⟨https://x.y⟩"), "{}", text[0]);
    assert!(text[0].contains("bold") && text[0].contains("it") && !text[0].contains('*'));
    assert!(text[1].contains(" a ") && text[1].contains('│'));
    assert!(text[2].contains('┼'));
    assert!(text[3].contains(" 1 ") && text[3].contains(" 22 "));
}

fn buffer_rows(term: &ratatui::Terminal<ratatui::backend::TestBackend>) -> Vec<String> {
    let buf = term.backend().buffer();
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect()
}

#[test]
fn wrap_breaks_at_spaces_hard_breaks_long_words_and_keeps_nbsp() {
    let text = |w: &Wrapped| -> Vec<String> {
        w.rows.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect()).collect()
    };
    let red = Style::new().fg(Color::Red);
    let line = Line::from(vec![Span::raw("aaa bbb "), Span::styled("ccc", red)]);
    let w = wrap_lines(std::slice::from_ref(&line), 8);
    assert_eq!(text(&w), ["aaa bbb ", "ccc"]);
    assert_eq!(w.rows[1].spans[0].style, red, "styles survive the split");
    assert_eq!(w.origin[1], RowOrigin { line: 0, col: 8, x: 8 });
    // unwrapped when it fits, or with width 0
    assert_eq!(wrap_lines(std::slice::from_ref(&line), 11).rows.len(), 1);
    assert_eq!(wrap_lines(&[line], 0).rows.len(), 1);
    // a word longer than the row hard-breaks
    assert_eq!(text(&wrap_lines(&[Line::raw("abcdefghij")], 4)), ["abcd", "efgh", "ij"]);
    // NBSP-reserved inline math moves whole to the next row
    let math = format!("ab {}", "\u{a0}".repeat(4));
    let w = wrap_lines(&[Line::raw(math)], 5);
    assert_eq!(w.rows.len(), 2);
    assert_eq!(w.locate(0, 3), (1, 0), "image column maps onto the new row");
    // wide chars count double
    assert_eq!(text(&wrap_lines(&[Line::raw("日本語")], 4)), ["日本", "語"]);
    // row lookup for the editor cursor
    let w = wrap_lines(&[Line::raw("one two three"), Line::raw("x")], 8);
    assert_eq!(w.row_of_char(0, 10), (1, 8));
    assert_eq!(w.row_of_char(1, 0), (2, 0));
}

#[test]
fn completion_popup_draws_aligned_columns_and_a_scrollbar() {
    use crate::app::Completion;
    let nb_json = serde_json::json!({
        "cells": [{"cell_type": "code", "id": "c", "metadata": {}, "execution_count": null,
                   "outputs": [], "source": ["x = np.li"]}],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    let path = std::env::temp_dir().join(format!("jotter-pop-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    app.open_editor_for_test();
    let mut c = Completion::for_test(6, 9);
    for (i, name) in (0..20).map(|i| (i, format!(".li{i:02}"))) {
        c.push_for_test(
            &name,
            if i % 2 == 0 { "function" } else { "instance" },
            if i % 2 == 0 { "(start, stop, num=50)" } else { "int" },
        );
    }
    c.sel = 13; // scrolled past the first window
    app.completion = Some(c);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(70, 20)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);
    if std::env::var_os("JOTTER_SHOW").is_some() {
        println!("{}", rows.join("\n"));
    }
    let pop: Vec<&String> =
        rows.iter().filter(|r| r.contains("Function") || r.contains("Variable")).collect();
    assert_eq!(pop.len(), 12, "12-row window");
    // text column starts under the token after `np.` ("│  1   x = np." = 14 cols)
    let col = |r: &str, pat: &str| r.find(pat).map(|b| r[..b].chars().count());
    assert!(pop.iter().all(|r| col(r, "li").is_some_and(|c| c == 14)), "{pop:#?}");
    let kind_col = col(pop[0], "Variable").or(col(pop[0], "Function"));
    assert!(pop.iter().all(|r| col(r, "Variable").or(col(r, "Function")) == kind_col));
    assert!(pop.iter().any(|r| r.contains("li13")), "selection visible");
    assert!(pop.iter().any(|r| r.contains('┃')), "border thumb visible");
}

#[test]
fn signature_popup_sits_under_the_line_with_the_argument_highlighted() {
    use crate::app::SigHelp;
    let nb_json = serde_json::json!({
        "cells": [{"cell_type": "code", "id": "c", "metadata": {}, "execution_count": null,
                   "outputs": [], "source": ["x = np.std(a, "]}],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    let path = std::env::temp_dir().join(format!("jotter-sigpop-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    app.open_editor_for_test(); // insert mode, cursor at the end
    app.signature =
        Some(SigHelp::for_test("np.std(a, axis=None, ddof=0)", 1, None).placed(10, "np.std"));
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 10)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);
    let code = rows.iter().position(|r| r.contains("x = np.std(a,")).unwrap();
    let pop = &rows[code + 1];
    assert!(pop.contains("np.std(a, axis=None, ddof=0)"), "{rows:#?}");
    // its text starts under the callee
    let col = |r: &str, pat: &str| r.find(pat).map(|b| r[..b].chars().count());
    assert_eq!(col(pop, "np.std"), col(&rows[code], "np.std"));
    // `axis=None` is highlighted, the rest is not
    let buf = terminal.backend().buffer();
    let x = col(pop, "axis").unwrap() as u16;
    let style = |x: u16| buf[(x, code as u16 + 1)].style();
    assert!(style(x).add_modifier.contains(Modifier::BOLD));
    assert!(!style(x - 3).add_modifier.contains(Modifier::BOLD)); // `a, `
}

#[test]
fn completion_window_scrolls_only_when_the_selection_leaves_it() {
    // down past the bottom: window follows by one
    assert_eq!(scroll_window(0, 12, 12, 30), 1);
    // back up inside the window: window stays put (the reported bug)
    assert_eq!(scroll_window(1, 11, 12, 30), 1);
    assert_eq!(scroll_window(1, 1, 12, 30), 1);
    // above the top: window follows up
    assert_eq!(scroll_window(1, 0, 12, 30), 0);
    // wrap to the last item from the top
    assert_eq!(scroll_window(0, 29, 12, 30), 18);
    assert_eq!(fit("abcdef", 4), "abc…");
    assert_eq!(fit("abc", 4), "abc");
}

#[test]
fn tabs_are_visible_in_source_and_expanded_in_outputs() {
    let spans = show_tabs("\tx = 1", Style::new());
    let text: String = spans.iter().map(|s| s.content.as_ref()).collect();
    assert_eq!(text, "→x = 1", "one visible column per tab");
    assert_eq!(expand_tabs("a\tb\n\x1b[31mab\tc"), "a       b\n\x1b[31mab      c");
}

#[test]
fn long_markdown_wraps_instead_of_clipping() {
    let prose = "word ".repeat(30);
    let nb_json = serde_json::json!({
        "cells": [{"cell_type": "markdown", "id": "m", "metadata": {}, "source": [prose.trim_end()]}],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    let path = std::env::temp_dir().join(format!("jotter-wrap-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 12)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let words: usize = buffer_rows(&terminal).iter().map(|r| r.matches("word").count()).sum();
    assert_eq!(words, 30, "every word visible across wrapped rows");
    // clicks on a continuation row map back to the one source line
    assert!(matches!(app.view.hit[2].kind, crate::app::HitKind::Source { line: 0, .. }));
}

#[test]
fn docs_pager_is_only_as_large_as_its_content() {
    let draw = |text: &str, top: usize| {
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 12)).unwrap();
        let mut pager = crate::app::Pager { title: "docs".into(), text: text.into(), top };
        let theme = UiTheme::from_preset(crate::config::UiThemePreset::Auto);
        t.draw(|f| draw_pager(f, &mut pager, &theme)).unwrap();
        (buffer_rows(&t), pager.top)
    };
    let (rows, _) = draw("Type: int\nDocstring: x", 0);
    let boxed: Vec<&String> = rows.iter().filter(|r| r.contains(['│', '╭', '╰'])).collect();
    assert_eq!(boxed.len(), 4, "two lines + borders:\n{}", rows.join("\n"));
    assert!(boxed[0].trim().chars().count() < 30, "narrow: {}", boxed[0]);
    assert!(boxed[3].contains("any key closes") && !boxed[3].contains("scroll"));
    // more lines than fit: full height, scroll hint, `top` clamped
    let long = (0..30).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
    let (rows, top) = draw(&long, usize::MAX);
    // (and the whole screen: it would cover over 70% of it anyway)
    assert_eq!(top, 30 - 10);
    assert!(rows[0].contains("21–30 of 30") && rows[10].contains("line 29"));
    assert!(rows[11].contains("scroll"), "{}", rows.join("\n"));
    // a line wider than the screen wraps instead of losing its end
    let (rows, _) = draw(&format!("/nix/store/{}/numpy/__init__.py", "x".repeat(90)), 0);
    assert!(rows.join("\n").contains("__init__.py"), "{}", rows.join("\n"));
}

#[test]
fn docs_are_regrouped_and_long_lines_wrap() {
    use ansi_to_tui::IntoText;
    let plain = |t: Text| t.lines.iter().map(Line::to_string).collect::<Vec<_>>();
    // real IPython output for a class
    let class = "\x1b[31mInit signature:\x1b[39m A(x, y=\x1b[32m2\x1b[39m)\n\x1b[31mDocstring:\x1b[39m      Class doc.\n\nType: not a field\n\x1b[31mInit docstring:\x1b[39m init doc\n\x1b[31mFile:\x1b[39m           ~/a.py\n\x1b[31mType:\x1b[39m           type\n\x1b[31mSubclasses:\x1b[39m     ";
    let out = docs_layout(class.into_text().unwrap());
    assert_eq!(
        plain(out.clone()),
        [
            "A(x, y=2)",
            "",
            "Class doc.",
            "",
            "Type: not a field",
            "",
            "Init docstring:",
            "init doc",
            "",
            "File: ~/a.py",
            "Type: type",
        ]
    );
    assert_eq!(out.lines[0].spans[1].style.fg, Some(Color::Green), "colors survive");
    assert_eq!(out.lines[10].spans[0].style.fg, Some(Color::DarkGray));
    // no colored labels (another kernel): untouched
    let other = "Type: int\n  Docstring: x";
    assert_eq!(plain(docs_layout(other.into_text().unwrap())), ["Type: int", "  Docstring: x"]);
}

#[test]
fn overlays_are_padded_and_help_is_grouped() {
    let render = |w: u16, h: u16, f: &dyn Fn(&mut Frame)| {
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
        t.draw(|fr| f(fr)).unwrap();
        buffer_rows(&t)
    };
    let help = |w, h, filter: &str, top| {
        let state =
            std::cell::RefCell::new(crate::app::Help { filter: filter.into(), typing: false, top });
        let theme = UiTheme::from_preset(crate::config::UiThemePreset::Auto);
        let rows = render(w, h, &|f| draw_help(f, &mut state.borrow_mut(), &theme));
        (rows, state.into_inner().top)
    };
    let (rows, _) = help(120, 45, "", 0);
    let all = rows.join("\n");
    if std::env::var_os("JOTTER_SHOW").is_some() {
        let theme = UiTheme::from_preset(crate::config::UiThemePreset::Auto);
        println!("{all}");
        println!(
            "{}",
            render(100, 14, &|f| draw_debug(
                f,
                "jotter 0.1.0\ncell 1/2 · id a1 · code\nrender: src 1 · out 40",
                &theme
            ))
            .join("\n")
        );
    }
    for (heading, _) in HELP {
        assert!(all.contains(heading), "section {heading} missing:\n{all}");
    }
    assert!(all.contains("Navigate") && all.contains("Mouse"));
    // two columns at this width: Navigate and Mouse share a row range
    let row_of = |needle: &str| rows.iter().position(|r| r.contains(needle)).unwrap();
    assert!(row_of("Mouse") < row_of("Inside the editor") + 23);
    // padding: no content glyph directly after the left border
    for r in rows.iter().filter(|r| r.contains('│')) {
        let after = r.split('│').nth(1).unwrap_or("");
        assert!(after.starts_with(' '), "unpadded row: {r:?}");
    }
    // over 70% of the height: the whole screen
    assert!(rows[0].starts_with('╭') && rows[44].starts_with('╰'), "{all}");
    // a filter keeps the headings of what matches and fits one column
    let (rows, _) = help(120, 45, "KERNEL", 0);
    let all = rows.join("\n");
    assert!(all.contains("Run") && all.contains("interrupt kernel"), "{all}");
    assert!(!all.contains("Navigate") && !all.contains("run in place"), "{all}");
    // the panel doesn't shrink with the matches
    assert!(rows[0].starts_with('╭') && rows[44].starts_with('╰'), "{all}");
    assert!(help(120, 45, "no such key", 0).0.join("\n").contains("no match"));
    // a short screen scrolls: the end is reachable, `top` is clamped
    let (rows, top) = help(120, 20, "", usize::MAX);
    let all = rows.join("\n");
    assert!(top > 0 && all.contains("Shift+drag") && all.contains("scroll"), "{all}");
    assert!(!all.contains("Navigate"), "{all}");
}

#[test]
fn draw_windows_long_output_and_renders_cells() {
    let nb_json = serde_json::json!({
        "cells": [
            {"cell_type": "code", "execution_count": 3, "metadata": {},
             "source": ["print('hi')"],
             "outputs": [{"output_type": "stream", "name": "stdout",
                          "text": (0..30).map(|i| format!("line-{i}\n")).collect::<String>()}]},
            {"cell_type": "markdown", "metadata": {}, "source": ["# Big Title"]}
        ],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    let path = std::env::temp_dir().join(format!("jotter-uitest-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    // wide enough for the status line to show the whole temp path (macOS
    // puts it under /var/folders/<random>/T) and still the cell counter
    app.cell_style = crate::config::CellStyle::Gutter;
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 30)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);
    let all = rows.join("\n");
    assert!(
        rows[0].starts_with("▌  In [3] ") && rows[0].trim_end().ends_with('─'),
        "selected prompt: {}",
        rows[0]
    );
    // 30 output lines -> viewport pinned to the tail, footer describes it
    assert!(all.contains("line-29"), "tail visible:\n{all}");
    assert!(!all.contains("line-0 "), "head clipped:\n{all}");
    assert!(all.contains("··· output"), "footer present:\n{all}");
    assert!(all.contains(" markdown  ─") && all.contains("Big Title"), "{all}");
    assert!(rows[29].contains("cell 1/2"), "status line: {}", rows[29]);
    // hit map is window-relative and covers the viewport
    assert!(matches!(app.view.hit[0].kind, crate::app::HitKind::Other));
    assert_eq!(app.view.hit[0].cell, 0);
}

/// The layout pass measures what a render would, without highlighting
/// or decoding: exactly, for everything but math.
#[test]
fn layout_pass_rows_match_the_render() {
    let png = {
        let mut buf = Vec::new();
        image::DynamicImage::new_rgba8(300, 500)
            .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        base64::engine::general_purpose::STANDARD.encode(buf)
    };
    let long = "word ".repeat(20);
    let cells: Vec<Cell> = [
            serde_json::json!({"cell_type": "code", "metadata": {},
                "source": format!("def f(x):\n\treturn x  # {long}\n"),
                "outputs": [
                    {"output_type": "stream", "name": "stdout", "text": format!("a\tb\n{long}\n")},
                    {"output_type": "display_data", "metadata": {}, "data": {"image/png": png}},
                    {"output_type": "execute_result", "metadata": {}, "data": {"text/plain": "3"}}]}),
            serde_json::json!({"cell_type": "markdown", "metadata": {},
                "source": format!("# Title\n- {long}\n```python\nx = 1  # {long}\n```\n| a | b |\n|---|---|\n| 1 | 2 |\n![p](attachment:p.png)"),
                "attachments": {"p.png": {"image/png": png}}}),
        ]
        .into_iter()
        .map(|v| serde_json::from_value(v).unwrap())
        .collect();
    let nb = Notebook { cells, extra: serde_json::Map::new(), header: None };
    let picker = Picker::from_fontsize(FontSize::new(8, 16));
    for p in [Some(picker), None] {
        let mut r = Rendered::build(&nb, p, Default::default());
        for width in [0, 30, 80] {
            r.width = width;
            for (i, cell) in nb.cells.iter().enumerate() {
                let est = r.render_cell(cell, false, true);
                let real = r.render_cell(cell, false, false);
                assert!(!est.rendered && real.rendered);
                assert_eq!(est.rows, real.rows, "cell {i} at width {width}");
            }
        }
    }
}

/// A long notebook renders only what is near the screen, renders the end
/// when it gets there, and keeps the view still when a cell above it
/// turns from estimated to exact height.
#[test]
fn only_cells_near_the_screen_render() {
    let math =
        "$$\\sum_{n=0}^{\\infty} \\frac{x^n}{n!} = \\int_0^1 \\frac{\\mathrm{d}t}{\\sqrt{1-t^2}}$$";
    let cells: Vec<serde_json::Value> = (0..300)
            .map(|i| {
                if i % 2 == 0 {
                    serde_json::json!({"cell_type": "markdown", "metadata": {},
                                       "source": format!("cell {i}\n{math}")})
                } else {
                    serde_json::json!({"cell_type": "code", "metadata": {}, "execution_count": i,
                        "source": format!("print({i})"),
                        "outputs": [{"output_type": "stream", "name": "stdout", "text": format!("out-{i}\n")}]})
                }
            })
            .collect();
    let nb_json =
        serde_json::json!({"cells": cells, "metadata": {}, "nbformat": 4, "nbformat_minor": 5});
    let path = std::env::temp_dir().join(format!("jotter-lazy-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    let picker = Picker::from_fontsize(FontSize::new(8, 16));
    app.rendered.set_picker(Some(picker));
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 20)).unwrap();
    let mut draw_rows = |app: &mut crate::app::App| {
        terminal.draw(|f| draw(f, app)).unwrap();
        buffer_rows(&terminal)
    };
    let count = |app: &crate::app::App| app.rendered.blocks.iter().filter(|b| b.rendered).count();

    draw_rows(&mut app);
    assert!(app.rendered.blocks[0].rendered);
    // the screen plus a screen of margin below: a handful of cells
    assert!(count(&app) < 20, "{} rendered", count(&app));

    // G: the end renders, the cells in between never do (the start stays
    // cached: it fits the memory budget; eviction has its own test)
    app.selected = 299;
    let rows = draw_rows(&mut app);
    assert!(rows.iter().any(|r| r.contains("out-299")), "{rows:#?}");
    assert!(app.rendered.blocks[299].rendered && !app.rendered.blocks[150].rendered);
    assert!(count(&app) < 30, "{} rendered", count(&app));

    // a math cell above the view gets its exact height: the screen stays put
    app.view.manual_scroll = true;
    let before = draw_rows(&mut app);
    let above = (0..299).rev().find(|&i| i % 2 == 0 && !app.rendered.blocks[i].rendered).unwrap();
    let est = app.rendered.blocks[above].rows;
    app.rendered.ensure(above, &app.notebook.cells[above]);
    assert_ne!(app.rendered.blocks[above].rows, est, "the estimate was off");
    let scroll = app.view.scroll;
    assert_eq!(draw_rows(&mut app), before);
    assert_ne!(app.view.scroll, scroll, "the view moved with the content");
}

#[test]
fn markdown_renders_rich() {
    let cell: Cell = serde_json::from_value(serde_json::json!({
        "cell_type": "markdown",
        "metadata": {},
        "source": "# Title\n- item\ncall `f(x)` on $\\tau$\n$$E = \\hbar \\omega^2$$"
    }))
    .unwrap();
    let nb = Notebook { cells: vec![cell], extra: serde_json::Map::new(), header: None };
    let mut r = Rendered::build(&nb, None, Default::default()); // no graphics -> math becomes unicode approx
    r.ensure(0, &nb.cells[0]);
    let text: Vec<String> = r.blocks[0]
        .lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert_eq!(text[0], "Title"); // hashes stripped
    assert_eq!(text[1], "• item");
    assert!(text[2].contains("f(x)") && text[2].contains('τ'));
    assert!(text[3].contains("E = ℏ ω²"));
}

/// Sweeping through a long notebook renders each cell once: content
/// stays cached within the budget instead of being evicted and rendered
/// again on the way back (which also re-sent every kitty image).
#[test]
fn sweeping_a_notebook_renders_each_cell_once() {
    let src =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/showcase.ipynb"))
            .unwrap();
    let mut nb: serde_json::Value = serde_json::from_str(&src).unwrap();
    let cells = nb["cells"].as_array().unwrap().clone();
    nb["cells"] = serde_json::Value::Array((0..5).flat_map(|_| cells.clone()).collect());
    for (i, c) in nb["cells"].as_array_mut().unwrap().iter_mut().enumerate() {
        c["id"] = format!("c{i}").into();
    }
    let path = std::env::temp_dir().join(format!("jotter-sweep-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    let picker = Picker::from_fontsize(FontSize::new(8, 16));
    app.rendered.set_picker(Some(picker));
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 36)).unwrap();
    let before = RENDERS.get();
    let n = app.notebook.cells.len();
    let key = |c| {
        crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char(c),
            crossterm::event::KeyModifiers::NONE,
        )
    };
    term.draw(|f| draw(f, &mut app)).unwrap();
    for _ in 0..3 {
        for c in ['j', 'k'] {
            for _ in 0..n - 1 {
                app.on_key(key(c));
                term.draw(|f| draw(f, &mut app)).unwrap();
            }
        }
    }
    // some slack, without letting a re-render per sweep (3 sweeps x 70
    // cells) through
    let renders = RENDERS.get() - before;
    assert!(renders < 2 * n, "{renders} renders for {n} cells in 3 sweeps");
}

/// Over the budget, the least recently seen blocks go first, and only
/// until the rest fits; the render window is never evicted.
#[test]
fn eviction_drops_least_recently_seen_until_within_budget() {
    let nb = Notebook { cells: Vec::new(), extra: serde_json::Map::new(), header: None };
    let mut r = Rendered::build(&nb, None, Default::default());
    // three blocks of ~31 MiB each (lines cost 256 bytes): 92 MiB > 64
    let big = |seen| {
        let mut b = CellBlock::empty();
        b.lines = vec![Line::default(); 120_000];
        b.rendered = true;
        b.seen = seen;
        b
    };
    r.blocks = vec![big(5), big(1), big(9), big(3)];
    r.evict(|i| i == 1); // block 1 is in the render window
    let kept: Vec<bool> = r.blocks.iter().map(|b| b.rendered).collect();
    // oldest outside the window is 3 (seen 3), then 0 (seen 5): two go
    assert_eq!(kept, [false, true, true, false]);
}

#[test]
fn command_line_draws_as_a_titled_popup() {
    let nb_json = serde_json::json!({
        "cells": [{"cell_type": "code", "metadata": {}, "source": ["x"], "outputs": []}],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    let path = std::env::temp_dir().join(format!("jotter-cmdpop-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.prompt = Some(crate::app::Prompt {
        kind: crate::app::PromptKind::Command,
        buf: "wq".into(),
        menu: None,
    });
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 20)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);
    let top = rows.iter().position(|r| r.contains("─ Cmdline ─")).expect("title");
    assert!(rows[top].trim_start().starts_with('╭'));
    assert!(rows[top + 1].contains("│ › wq"), "{}", rows[top + 1]);
    assert!(!rows.last().unwrap().contains("wq"), "not echoed in the status line");
    // its completions hang below, the chosen one's row reversed
    assert!(rows[top + 4].contains("│ wq  save, then"), "{}", rows[top + 4]);
    app.exec.installed = vec!["python3".into(), "ir".into()];
    app.prompt = Some(crate::app::Prompt {
        kind: crate::app::PromptKind::Command,
        buf: "kernel ir".into(),
        menu: Some(("kernel ".into(), 1)),
    });
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);
    assert!(rows[top + 1].contains("› kernel ir") && rows[top + 4].contains("kernel python3"));
    let cell = &terminal.backend().buffer()
        [(rows[top + 5].find("kernel ir").unwrap() as u16, top as u16 + 5)];
    assert!(
        cell.modifier.contains(Modifier::REVERSED) || cell.modifier.contains(Modifier::BOLD),
        "{}",
        rows[top + 5]
    );
    // nothing completes: no box
    app.prompt.as_mut().unwrap().menu = Some(("nope".into(), 0));
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    assert!(
        buffer_rows(&terminal)[top + 3].trim().is_empty()
            || !buffer_rows(&terminal)[top + 3].contains('╭')
    );
}

#[test]
fn visual_selection_marks_its_cells_in_the_gutter() {
    let nb_json = serde_json::json!({
        "cells": (["a", "b", "c"].map(|s| serde_json::json!(
            {"cell_type": "code", "metadata": {}, "source": [s], "outputs": []}))),
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    let path = std::env::temp_dir().join(format!("jotter-vis-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.visual = Some(0);
    app.selected = 1;
    app.cell_style = crate::config::CellStyle::Gutter;
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(40, 12)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);
    if std::env::var_os("JOTTER_SHOW").is_some() {
        println!("{}", rows.join("\n"));
    }
    // the bar keeps its shape; only its colour marks the selection
    let fg = |src: &str| {
        let y = rows
            .iter()
            .position(|r| r.starts_with("▌") && r.trim_end().ends_with(&format!(" {src}")));
        terminal.backend().buffer()[(0, y.unwrap() as u16)].fg
    };
    let theme = UiTheme::resolve_with_syntax(
        app.ui_theme,
        &app.rendered.theme,
        &crate::config::UiColors::default(),
    );
    assert_eq!((fg("a"), fg("b")), (theme.border_visual, theme.border_visual));
    assert_eq!(fg("c"), theme.code, "outside the selection");
    assert!(rows.last().unwrap().contains("V-LINE"));
}

#[test]
fn zt_zz_zb_place_the_selected_cell() {
    let cells: Vec<_> = (0..30)
            .map(|i| serde_json::json!({"cell_type": "code", "metadata": {}, "source": [format!("c{i}")], "outputs": []}))
            .collect();
    let nb_json =
        serde_json::json!({"cells": cells, "metadata": {}, "nbformat": 4, "nbformat_minor": 5});
    let path = std::env::temp_dir().join(format!("jotter-zt-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(30, 13)).unwrap();
    app.cell_style = crate::config::CellStyle::Gutter;
    app.selected = 15;
    let mut row_of_c15 = |app: &mut crate::app::App, keys: &str| {
        for c in keys.chars() {
            let k = crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char(c),
                crossterm::event::KeyModifiers::NONE,
            );
            app.on_key(k);
        }
        terminal.draw(|f| draw(f, app)).unwrap();
        let rows = buffer_rows(&terminal);
        rows.iter().position(|r| r.starts_with("▌") && r.trim_end().ends_with(" c15")).unwrap()
    };
    // 12 body rows; each cell is header + source + separator
    assert_eq!(row_of_c15(&mut app, "zt"), 1, "header on the top row");
    assert_eq!(row_of_c15(&mut app, "zb"), 11, "source on the bottom row");
    assert_eq!(row_of_c15(&mut app, "zz"), 6, "middle");
    assert_eq!(row_of_c15(&mut app, "j"), 3, "new focused cell centers, shifting c15 up");
}

#[test]
fn page_keys_move_the_selection_and_the_view_together() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let cells: Vec<_> = (0..30)
            .map(|i| serde_json::json!({"cell_type": "code", "metadata": {}, "source": [format!("c{i}")], "outputs": []}))
            .collect();
    let nb_json =
        serde_json::json!({"cells": cells, "metadata": {}, "nbformat": 4, "nbformat_minor": 5});
    let path = std::env::temp_dir().join(format!("jotter-page-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    app.cell_style = crate::config::CellStyle::Gutter;
    // 12 body rows; each cell is header + source + separator: 4 cells a screen
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(30, 13)).unwrap();
    // press, draw; the selected cell and the screen row of its source
    let mut press = |app: &mut crate::app::App, code: KeyCode, mods: KeyModifiers| {
        app.on_key(KeyEvent::new(code, mods));
        terminal.draw(|f| draw(f, app)).unwrap();
        let source = format!(" c{}", app.selected);
        (
            app.selected,
            buffer_rows(&terminal)
                .iter()
                .position(|r| r.starts_with("▌") && r.trim_end().ends_with(&source))
                .unwrap(),
        )
    };
    let (none, ctrl) = (KeyModifiers::NONE, KeyModifiers::CONTROL);
    assert_eq!(press(&mut app, KeyCode::Char('2'), none), (0, 1));
    assert_eq!(press(&mut app, KeyCode::Char('j'), none), (2, 6));
    // a screen is 4 cells, half of one 2; the selection stays centered
    assert_eq!(press(&mut app, KeyCode::PageDown, none), (6, 6));
    assert_eq!(press(&mut app, KeyCode::Char('d'), ctrl), (8, 6));
    assert_eq!(press(&mut app, KeyCode::Char('f'), ctrl), (12, 6));
    assert_eq!(press(&mut app, KeyCode::Char('u'), ctrl), (10, 6));
    assert_eq!(press(&mut app, KeyCode::Char('b'), ctrl), (6, 6));
    assert_eq!(press(&mut app, KeyCode::PageUp, none), (2, 6));
    assert_eq!(press(&mut app, KeyCode::PageUp, none), (0, 1), "stops at the first cell");
    assert_eq!(press(&mut app, KeyCode::PageUp, none), (0, 1));
    // a count repeats
    press(&mut app, KeyCode::Char('3'), none);
    assert_eq!(press(&mut app, KeyCode::PageDown, none).0, 12);
    // Home and End are gg and G, jumps included; page keys are no jumps
    assert_eq!(press(&mut app, KeyCode::End, none), (29, 10));
    assert_eq!(press(&mut app, KeyCode::PageDown, none), (29, 11), "stops at the last cell");
    press(&mut app, KeyCode::Char('k'), none);
    assert_eq!(press(&mut app, KeyCode::Char('k'), none), (27, 6));
    assert_eq!(press(&mut app, KeyCode::PageDown, none), (29, 10), "the view ends where G's does");
    assert_eq!(press(&mut app, KeyCode::Home, none), (0, 1));
    assert_eq!(press(&mut app, KeyCode::PageDown, none).0, 4);
    assert_eq!(press(&mut app, KeyCode::Char('o'), ctrl).0, 29);
    assert_eq!(press(&mut app, KeyCode::Char('o'), ctrl).0, 12);
    // in a V selection they extend it: Ctrl+d is not `d`, Ctrl+f not `f`
    press(&mut app, KeyCode::Char('V'), none);
    press(&mut app, KeyCode::Char('d'), ctrl);
    press(&mut app, KeyCode::Char('f'), ctrl);
    press(&mut app, KeyCode::End, none);
    assert_eq!((app.sel_range(), app.notebook.cells.len()), (12..30, 30));
    // a screen shorter than a cell: still one cell per key
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(30, 3)).unwrap();
    app.on_key(KeyEvent::new(KeyCode::Esc, none));
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    app.on_key(KeyEvent::new(KeyCode::Char('u'), ctrl));
    assert_eq!(app.selected, 28);
}

#[test]
fn marks_show_in_headers_and_a_sidebar() {
    let cells: Vec<_> = ["import numpy as np", "x = 1", "plot(x)"]
            .iter()
            .map(|s| serde_json::json!({"cell_type": "code", "metadata": {}, "source": [s], "outputs": []}))
            .collect();
    let nb_json =
        serde_json::json!({"cells": cells, "metadata": {}, "nbformat": 4, "nbformat_minor": 5});
    let path = std::env::temp_dir().join(format!("jotter-marks-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    let id = |i: usize| app.notebook.cells[i].extra["id"].as_str().unwrap().to_string();
    let (a, b) = (id(2), id(0));
    app.marks.insert('a', a);
    app.marks.insert('b', b);
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(90, 14)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);
    if std::env::var_os("JOTTER_SHOW").is_some() {
        println!("{}", rows.join("\n"));
    }
    assert!(rows[0].contains("In [ ]  'b") && rows[0].contains("Marks"), "{}", rows[0]);
    // sidebar in notebook order: b (cell 1) before a (cell 3)
    let b_row = rows.iter().position(|r| r.contains(" 'b 1 import numpy")).unwrap();
    let a_row = rows.iter().position(|r| r.contains(" 'a 3 plot(x)")).unwrap();
    assert!(b_row < a_row);
    // too narrow: no sidebar, headers still carry the letters
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 14)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);
    assert!(!rows.join("").contains("Marks"));
    assert!(rows[0].contains("'b"));
}

#[test]
fn log_rows_hang_under_the_message() {
    let e = crate::log::Entry {
        secs: 0.14,
        level: log::Level::Info,
        target: "jotter".into(),
        msg: "one two three four five six seven eight nine ten".into(),
    };
    let text = |rows: Vec<Line>| rows.iter().map(Line::to_string).collect::<Vec<_>>();
    // head is " 0.14s INFO  jotter " = 20 columns
    let rows = text(log_rows(&e, 5, 50, false));
    assert!(rows.len() > 1 && rows.iter().all(|r| r.trim_end().width() <= 50), "{rows:?}");
    assert!(rows[0].starts_with(" 0.14s INFO  jotter one"));
    assert!(rows[1..].iter().all(|r| r.starts_with(&" ".repeat(20)) && !r[20..].starts_with(' ')));
    // unwrapped: one row; too narrow to hang: the whole line wraps
    assert_eq!(text(log_rows(&e, 5, 50, true)).len(), 1);
    assert!(text(log_rows(&e, 4, 30, false))[1].starts_with(|c: char| c != ' '));
}

#[test]
fn bordered_cards_render_box_and_output_divider() {
    let path = std::env::temp_dir().join(format!("jotter-bordered-{}.ipynb", std::process::id()));
    let nb_json = serde_json::json!({
        "cells": [{
            "cell_type": "code",
            "execution_count": 1,
            "metadata": {},
            "source": ["x = 42"],
            "outputs": [{"output_type": "stream", "name": "stdout", "text": ["42\n"]}]
        }],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 22)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);
    let all = rows.join("\n");
    assert!(
        rows[0].starts_with("╭─") && rows[0].contains("In [1]") && rows[0].ends_with('╮'),
        "{all}"
    );
    assert!(all.contains("│  1   x = 42"), "{all}");
    assert!(all.contains("├─ output "), "{all}");
    assert!(all.contains("│ 42"), "{all}");
    assert!(all.contains("╰───"), "{all}");

    let out_row = rows.iter().position(|r| r.contains("├─ output ")).unwrap() as u16;
    let out_col = rows[out_row as usize][..rows[out_row as usize].find("output").unwrap()]
        .chars()
        .count() as u16;
    let expected_auto =
        UiTheme::resolve_with_syntax(app.ui_theme, &app.rendered.theme, &Default::default());
    assert_eq!(terminal.backend().buffer()[(out_col, out_row)].fg, expected_auto.output);

    app.ui_theme = crate::config::UiThemePreset::GruvboxDark;
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let gruvbox = UiTheme::from_preset(crate::config::UiThemePreset::GruvboxDark);
    assert_eq!(terminal.backend().buffer()[(out_col, out_row)].fg, gruvbox.output);
    let row0 = &buffer_rows(&terminal)[0];
    let hdr_col = row0[..row0.find("In [1]").unwrap()].chars().count() as u16;
    let hdr_cell = &terminal.backend().buffer()[(hdr_col, 0)];
    assert!(!hdr_cell.modifier.contains(Modifier::REVERSED));
    assert_eq!(hdr_cell.fg, gruvbox.border_active);
}

#[test]
fn fullscreen_stacked_and_split_render_selected_cell_only() {
    let path = std::env::temp_dir().join(format!("jotter-fs-{}.ipynb", std::process::id()));
    let nb_json = serde_json::json!({
        "cells": [
            {
                "cell_type": "code", "execution_count": 1, "metadata": {},
                "source": ["first_cell"], "outputs": [{"output_type": "stream", "name": "stdout", "text": ["out_one\n"]}]
            },
            {
                "cell_type": "code", "execution_count": 2, "metadata": {},
                "source": ["second_cell"], "outputs": []
            }
        ],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    app.fullscreen = true;
    app.fullscreen_layout = crate::config::FullscreenLayout::Stacked;
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 12)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let stacked = buffer_rows(&terminal).join("\n");
    assert!(stacked.contains("first_cell") && stacked.contains("out_one"));
    assert!(!stacked.contains("second_cell"), "other cell hidden in fullscreen:\n{stacked}");
    assert!(stacked.contains("[FULL]"));

    app.fullscreen_layout = crate::config::FullscreenLayout::Split;
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);
    let split = rows.join("\n");
    assert!(split.contains("first_cell") && split.contains("out_one"));
    assert!(split.contains("[SPLIT]"));
    // source on the left, output on the right on the same row
    assert!(rows.iter().any(|r| r.contains("first_cell") && r.contains("out_one")), "{split}");
}

#[test]
fn output_menu_and_viewer_render_and_filter() {
    let menu =
        crate::app::OutputMenu { selected: 0, has_image: false, collapsed: false, out_lines: 3 };
    let theme = UiTheme::from_preset(crate::config::UiThemePreset::Auto);
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 14)).unwrap();
    t.draw(|f| draw_output_menu(f, &menu, None, "⠋", &theme)).unwrap();
    let menu_text = buffer_rows(&t).join("\n");
    assert!(menu_text.contains("output menu · 3 lines"));
    assert!(menu_text.contains("View output fullscreen"));

    let mut block = CellBlock::empty();
    block.lines = vec![Line::raw("src"), Line::raw("alpha line"), Line::raw("beta line")];
    block.src_lines = 1;
    let mut rendered =
        Rendered::build(&crate::notebook::Notebook::new_empty(), None, std::path::PathBuf::new());
    rendered.blocks[0] = block;
    let mut view = crate::app::OutputView { filter: "beta".into(), ..Default::default() };
    t.draw(|f| draw_output_view(f, &mut view, 0, &rendered, &theme)).unwrap();
    let view_text = buffer_rows(&t).join("\n");
    assert!(view_text.contains("beta line"));
    assert!(view_text.contains("[1/1]"));
}

#[test]
fn csv_parser_handles_quotes_delimiters_and_nulls() {
    let raw = "name,score,note\n\"Alice, B.\",42,\"said \"\"hi\"\"\"\nBob,NaN,\n";
    let tbl = super::csv::parse_csv(raw, super::CsvDelimiter::Auto, true).unwrap();
    assert_eq!(tbl.delimiter, ',');
    assert_eq!(tbl.headers, vec!["name", "score", "note"]);
    assert_eq!(tbl.nrows(), 2);
    assert_eq!(tbl.rows[0], vec!["Alice, B.", "42", "said \"hi\""]);
    assert!(super::csv::is_null(&tbl.rows[1][1]));
    assert!(super::csv::is_null(&tbl.rows[1][2]));
    assert_eq!(super::csv::parse_number(" 42 "), Some(42.0));
    assert_eq!(
        super::csv::compare_cells("2", "10"),
        std::cmp::Ordering::Less,
        "numeric sort puts 2 before 10"
    );

    let tsv = "a\tb\tc\n1\t2\t3\n4\t5\t6\n";
    let tsv_tbl = super::csv::parse_csv(tsv, super::CsvDelimiter::Auto, true).unwrap();
    assert_eq!(tsv_tbl.delimiter, '\t');
    assert_eq!(tsv_tbl.ncols(), 3);
}

#[test]
fn csv_and_json_outputs_render_richly_inline() {
    let rendered =
        Rendered::build(&crate::notebook::Notebook::new_empty(), None, std::path::PathBuf::new());
    let mut cell = crate::notebook::Cell::new_code();
    cell.outputs = Some(vec![
        serde_json::json!({
            "output_type": "stream",
            "name": "stdout",
            "text": ["loading...\n"]
        }),
        serde_json::json!({
            "output_type": "execute_result",
            "data": {
                "text/csv": ["city,pop\nParis,2161000\nLyon,513275\n"],
                "text/plain": ["fallback"]
            }
        }),
        serde_json::json!({
            "output_type": "display_data",
            "data": {
                "application/json": {"ok": true, "count": 2}
            }
        }),
    ]);
    let block = rendered.render_cell(&cell, false, false);
    let text: Vec<String> = block.lines[block.src_lines..].iter().map(|l| l.to_string()).collect();
    let joined = text.join("\n");
    assert!(joined.contains("── [csv] ──"), "multi-output badge: {joined}");
    assert!(joined.contains("── [json] ──"), "multi-output json badge: {joined}");
    assert!(joined.contains("city"), "csv header: {joined}");
    assert!(joined.contains("2 rows × 2 cols"), "csv footer: {joined}");
    assert!(joined.contains("\"ok\": true"), "pretty json: {joined}");
}

#[test]
fn output_view_csv_explorer_and_mime_switching() {
    let mut rendered =
        Rendered::build(&crate::notebook::Notebook::new_empty(), None, std::path::PathBuf::new());
    let mut cell = crate::notebook::Cell::new_code();
    cell.outputs = Some(vec![serde_json::json!({
        "output_type": "execute_result",
        "data": {
            "text/csv": ["name,val\nzoe,2\nalpha,10\n"],
            "text/plain": ["plain fallback"]
        }
    })]);
    rendered.blocks.push(rendered.render_cell(&cell, false, false));
    let reps = super::collect_output_reps(&cell);
    let csv_idx = reps.iter().position(|r| r.kind == super::OutputRepKind::Csv).unwrap();
    let mut view = crate::app::OutputView {
        reps,
        rep_idx: csv_idx,
        csv_sort_col: Some(1),
        csv_sort_order: super::SortOrder::Asc,
        ..Default::default()
    };
    let theme = UiTheme::from_preset(crate::config::UiThemePreset::Auto);
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(72, 12)).unwrap();
    t.draw(|f| draw_output_view(f, &mut view, 0, &rendered, &theme)).unwrap();
    let screen = buffer_rows(&t).join("\n");
    assert!(screen.contains("csv · cell 1 · 2×2"), "title: {screen}");
    assert!(screen.contains("val ▲"), "sort indicator: {screen}");
    // Sorted ascending numerically: zoe (2) before alpha (10).
    let zoe_pos = screen.find("zoe").unwrap();
    let alpha_pos = screen.find("alpha").unwrap();
    assert!(zoe_pos < alpha_pos, "2 should sort before 10: {screen}");
}

#[test]
fn inline_output_horizontal_scroll_and_wrap_toggle() {
    let prev = super::output_wrap();
    assert!(!super::set_output_wrap(Some(false)));
    let mut block = CellBlock::empty();
    block.lines = vec![Line::raw("src"), Line::raw("0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ")];
    block.src_lines = 1;
    block.rendered = true;
    block.rewrap(20, 2, 2);
    assert_eq!(block.out_len(), 1, "unwrapped output stays 1 row");
    block.scroll_output_x(10);
    assert_eq!(block.out_x, 10);
    let sliced = super::slice_line_cols(block.wrap.rows[1].clone(), block.out_x, 8);
    assert_eq!(sliced.to_string(), "ABCDEFGH");
    super::set_output_wrap(Some(prev));
}

#[test]
fn magic_cells_route_cell_lang_and_render_header_badge() {
    let mut nb = crate::notebook::Notebook::new_empty();
    nb.cells[0].source = "%%sql\nSELECT 1;".into();
    let mut rendered = Rendered::build(&nb, None, std::path::PathBuf::new());
    assert_eq!(rendered.cell_lang(&nb.cells[0]), "sql");
    assert_eq!(rendered.edit_suffix(&nb.cells[0]), "sql");

    nb.cells[0].source = "%%bash\necho hi".into();
    assert_eq!(rendered.cell_lang(&nb.cells[0]), "bash");

    rendered.relayout(60, &nb);
    let theme = UiTheme::from_preset(crate::config::UiThemePreset::Auto);
    let top = card_top_line(
        &nb.cells[0],
        Pick::Selected,
        None,
        None,
        "⠋",
        false,
        None,
        String::new(),
        60,
        crate::config::BorderStyle::Rounded,
        &theme,
    );
    assert!(top.to_string().contains("· bash"), "header badge: {top}");
}

#[test]
fn ui_theme_presets_and_hex_overrides() {
    let colors = crate::config::UiColors {
        accent: Some("#123456".into()),
        border: Some("red".into()),
        ..Default::default()
    };
    let theme = UiTheme::resolve(crate::config::UiThemePreset::TokyoNight, &colors);
    assert_eq!(theme.accent, ratatui::style::Color::Rgb(0x12, 0x34, 0x56));
    assert_eq!(theme.border, ratatui::style::Color::Red);

    let gruvbox = super::cache::resolve_syntax_theme("gruvbox-dark");
    let ocean = super::cache::resolve_syntax_theme("base16-ocean.dark");
    let expected_auto = UiTheme::resolve_with_syntax(
        crate::config::UiThemePreset::Auto,
        &ocean,
        &crate::config::UiColors::default(),
    );
    assert_ne!(gruvbox.settings.background, ocean.settings.background);
    let tokyo = super::cache::resolve_syntax_theme("tokyo-night");
    assert_ne!(tokyo.settings.background, ocean.settings.background);

    // Non-gruvbox presets and Auto syntax themes resolve to cohesive TrueColor palettes.
    for preset in [
        crate::config::UiThemePreset::CatppuccinMocha,
        crate::config::UiThemePreset::TokyoNight,
        crate::config::UiThemePreset::Nord,
        crate::config::UiThemePreset::MinimalDark,
        crate::config::UiThemePreset::MinimalLight,
    ] {
        let p = UiTheme::from_preset(preset);
        assert!(matches!(p.status_bg, Some(Color::Rgb(_, _, _))));
        assert!(matches!(p.panel_bg, Some(Color::Rgb(_, _, _))));
        assert!(matches!(p.accent, Color::Rgb(_, _, _)));
    }
    let dracula = super::cache::resolve_syntax_theme("dracula");
    let drac_ui = UiTheme::resolve_with_syntax(
        crate::config::UiThemePreset::Auto,
        &dracula,
        &crate::config::UiColors::default(),
    );
    assert!(matches!(drac_ui.accent, Color::Rgb(_, _, _)));
    assert!(matches!(drac_ui.markdown, Color::Rgb(_, _, _)));
    assert!(matches!(drac_ui.kernel_idle, Color::Rgb(_, _, _)));
    assert_ne!(drac_ui.accent, expected_auto.accent);

    let light = super::cache::resolve_syntax_theme("Solarized (light)");
    let light_ui = UiTheme::resolve_with_syntax(
        crate::config::UiThemePreset::Auto,
        &light,
        &crate::config::UiColors::default(),
    );
    assert!(matches!(light_ui.panel_bg, Some(Color::Rgb(r, _, _)) if r > 180));
}

#[test]
fn code_cell_line_numbers_vpadding_and_image_cap() {
    let path = std::env::temp_dir().join(format!("jotter-ln-{}.ipynb", std::process::id()));
    let nb_json = serde_json::json!({
        "cells": [{
            "cell_type": "code",
            "execution_count": 1,
            "metadata": {},
            "source": ["a = 1\nb = 2"],
            "outputs": []
        }],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    assert!(app.show_line_numbers);
    // gl toggles off then back on
    app.on_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('g'),
        crossterm::event::KeyModifiers::NONE,
    ));
    app.on_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('l'),
        crossterm::event::KeyModifiers::NONE,
    ));
    assert!(!app.show_line_numbers);
    app.on_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('g'),
        crossterm::event::KeyModifiers::NONE,
    ));
    app.on_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('l'),
        crossterm::event::KeyModifiers::NONE,
    ));
    assert!(app.show_line_numbers);
    app.message = None;

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 12)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);
    // row 0: top border, row 1: top vpadding, row 2: line 1, row 3: line 2, row 4: bottom vpadding, row 5: bottom border
    assert!(rows[0].starts_with("╭─"), "{rows:?}");
    assert_eq!(
        rows[1].trim(),
        "│                                                          │".trim(),
        "{rows:?}"
    );
    assert!(rows[2].contains(" 1   a = 1"), "{rows:?}");
    assert!(rows[3].contains(" 2   b = 2"), "{rows:?}");
    assert!(rows[5].starts_with("╰─"), "{rows:?}");

    // 40% image height cap
    app.rendered.set_viewport_height(25);
    assert_eq!(app.rendered.max_view_img_rows, 10);
}

#[test]
fn output_lines_est_matches_full_output_line_counts_and_widths() {
    for out in [
        serde_json::json!({"output_type": "stream", "name": "stdout", "text": ""}),
        serde_json::json!({"output_type": "stream", "name": "stdout", "text": "hello\tworld\nline2\r\n"}),
        serde_json::json!({"output_type": "error", "traceback": ["\x1b[31mError\x1b[0m: boom"]}),
        serde_json::json!({"output_type": "execute_result", "data": {"text/plain": "42"}}),
    ] {
        let est = output_lines_est(&out);
        let full = output_lines(&out);
        assert_eq!(est.len(), full.len(), "line count mismatch for {out}");
        for (e, f) in est.iter().zip(&full) {
            assert_eq!(e.width(), f.width(), "width mismatch for {out}");
        }
    }
}

#[test]
fn image_popup_records_indices_and_renders_modal() {
    let path = std::env::temp_dir().join(format!("jotter-imgpop-{}.ipynb", std::process::id()));
    let nb_json = serde_json::json!({
        "cells": [{
            "cell_type": "code",
            "execution_count": 1,
            "metadata": {},
            "source": ["plt.show()"],
            "outputs": [
                {"output_type": "stream", "name": "stdout", "text": "hello\n"},
                {"output_type": "display_data", "metadata": {}, "data": {"image/png": PNG, "text/plain": "<Fig 1>"}},
                {"output_type": "display_data", "metadata": {}, "data": {"image/png": PNG, "text/plain": "<Fig 2>"}}
            ]
        }],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    let picker = Picker::from_fontsize(FontSize::new(8, 16));
    app.rendered = Rendered::build(&app.notebook, Some(picker), Default::default());
    app.image_popup = true;

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let screen = buffer_rows(&terminal).join("\n");
    assert!(screen.contains("hello"), "{screen}");
    assert!(screen.contains("image[1, 2]"), "{screen}");
    assert!(app.rendered.blocks[0].images.is_empty());

    // Open popup via zi (in popup mode) and switch between image 1 and 2
    app.on_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('z'),
        crossterm::event::KeyModifiers::NONE,
    ));
    app.on_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('i'),
        crossterm::event::KeyModifiers::NONE,
    ));
    assert!(matches!(app.overlay, Some(Overlay::ImagePopup(_))));
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let popup_screen = buffer_rows(&terminal).join("\n");
    assert!(popup_screen.contains("image [1/2] · cell 1 · png · 1x1"), "{popup_screen}");

    app.on_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Right,
        crossterm::event::KeyModifiers::NONE,
    ));
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let popup_screen2 = buffer_rows(&terminal).join("\n");
    assert!(popup_screen2.contains("image [2/2] · cell 1 · png · 1x1"), "{popup_screen2}");

    app.on_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Esc,
        crossterm::event::KeyModifiers::NONE,
    ));
    assert!(app.overlay.is_none());
}

#[test]
fn prefix_hint_popup_renders_at_configured_corner() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let k = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);

    let path =
        std::env::temp_dir().join(format!("jotter-prefix-hint-{}.ipynb", std::process::id()));
    let nb_json = serde_json::json!({
        "cells": [{
            "cell_type": "code",
            "execution_count": 1,
            "metadata": {},
            "source": ["x = 1"],
            "outputs": []
        }],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(90, 30)).unwrap();

    // Default: Space sets Prefix::Leader with hint in bottom-right showing +groups.
    app.on_key(k(' '));
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);
    let title_row = rows.iter().find(|r| r.contains("leader (Space)")).expect("leader title");
    let right_col = title_row.find("leader (Space)").unwrap();
    assert!(right_col > 30, "expected bottom-right placement, got col {right_col}: {title_row}");
    let screen = rows.join("\n");
    assert!(screen.contains("run in place"), "{screen}");
    assert!(screen.contains("+ui / toggle"), "{screen}");

    // Pressing `u` enters Prefix::LeaderSub('u') and renders the sub-group hint menu.
    app.on_key(k('u'));
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let sub_screen = buffer_rows(&terminal).join("\n");
    assert!(sub_screen.contains("leader (Space) › u (+ui)"), "{sub_screen}");
    assert!(sub_screen.contains("fullscreen cell"), "{sub_screen}");
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

    // Bottom-left placement with `g` prefix.
    app.prefix_hint = crate::config::PrefixHint::BottomLeft;
    app.on_key(k('g'));
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows_bl = buffer_rows(&terminal);
    let g_row = rows_bl.iter().find(|r| r.contains("prefix g")).expect("prefix g title");
    let left_col = g_row.find("prefix g").unwrap();
    assert!(left_col < 10, "expected bottom-left placement, got col {left_col}: {g_row}");
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

    // Mark hint under `'`.
    app.on_key(k('m'));
    app.on_key(k('a'));
    app.on_key(k('\''));
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let mark_screen = buffer_rows(&terminal).join("\n");
    assert!(mark_screen.contains("prefix '"), "{mark_screen}");
    assert!(mark_screen.contains("cell 1"), "{mark_screen}");
    app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

    // Off hides the hint popup even while pending is active.
    app.prefix_hint = crate::config::PrefixHint::Off;
    app.on_key(k('z'));
    assert!(app.pending.is_some());
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let off_screen = buffer_rows(&terminal).join("\n");
    assert!(!off_screen.contains("prefix z"), "{off_screen}");
}

#[test]
fn completion_popup_has_border_icons_and_fuzzy_match_highlights() {
    use crate::app::Completion;
    let nb_json = serde_json::json!({
        "cells": [{"cell_type": "code", "id": "c", "metadata": {}, "execution_count": null,
                   "outputs": [], "source": ["re"]}],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    let path = std::env::temp_dir().join(format!("jotter-cmp-ui-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    app.open_editor_for_test();
    let mut c = Completion::for_test(0, 2);
    c.push_for_test("require", "word", "");
    c.push_for_test("forline~", "snippet", "");
    app.completion = Some(c);

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(60, 14)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);
    let top = rows.iter().position(|r| r.contains("require")).unwrap();
    assert!(rows[top - 1].contains('┌') && rows[top - 1].contains('┐'), "{rows:#?}");
    assert!(rows[top].contains("Tt Text"), "{}", rows[top]);
    assert!(rows[top + 1].contains("<> Snippet"), "{}", rows[top + 1]);
    assert!(rows[top + 2].contains('└') && rows[top + 2].contains('┘'), "{rows:#?}");

    // Matched characters `r` and `e` in `forline~` use accent + BOLD.
    let buf = terminal.backend().buffer();
    let f_byte = rows[top + 1].find("forline~").unwrap();
    let f_col = rows[top + 1][..f_byte].chars().count() as u16;
    let r_style = buf[(f_col + 2, (top + 1) as u16)].style();
    let o_style = buf[(f_col + 1, (top + 1) as u16)].style();
    assert!(r_style.add_modifier.contains(Modifier::BOLD));
    assert!(!o_style.add_modifier.contains(Modifier::BOLD));
}

#[test]
fn active_cell_renders_inline_error_and_warning_virtual_text() {
    let nb_json = serde_json::json!({
        "cells": [
            {
                "cell_type": "code", "id": "c0", "metadata": {}, "execution_count": 1,
                "source": ["import os\nx = 1 / 0"],
                "outputs": [{
                    "output_type": "error",
                    "ename": "ZeroDivisionError",
                    "evalue": "division by zero",
                    "traceback": ["Cell In[1], line 2\n----> 2 x = 1 / 0"]
                }]
            },
            {
                "cell_type": "code", "id": "c1", "metadata": {}, "execution_count": 2,
                "source": ["y = 2 / 0"],
                "outputs": [{
                    "output_type": "error",
                    "ename": "ZeroDivisionError",
                    "evalue": "division by zero",
                    "traceback": ["Cell In[2], line 1\n----> 1 y = 2 / 0"]
                }]
            }
        ],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    let path = std::env::temp_dir().join(format!("jotter-diag-ui-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    app.apply_kernel_event(crate::kernel::Event::Diagnostics {
        epoch: 0,
        cell_id: "c0".into(),
        source: "import os\nx = 1 / 0".into(),
        items: vec![crate::app::Diagnostic {
            line: 0,
            severity: crate::app::DiagSeverity::Warning,
            message: "`os` imported but unused".into(),
        }],
    });

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 20)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);

    // Active cell (0) shows inline warning (white dim) on line 1 & error on line 2; inactive cell (1) does not.
    let c0_line1 = rows.iter().find(|r| r.contains("import os")).unwrap();
    assert!(c0_line1.contains("▲ `os` imported but unused"), "{c0_line1}");
    let warn_row =
        rows.iter().position(|r| r.contains("▲ `os` imported but unused")).unwrap() as u16;
    let warn_col = rows[warn_row as usize][..rows[warn_row as usize].find('▲').unwrap()]
        .chars()
        .count() as u16;
    let warn_style = terminal.backend().buffer()[(warn_col, warn_row)].style();
    let expected_warn = UiTheme::resolve_with_syntax(
        app.ui_theme,
        &app.rendered.theme,
        &crate::config::UiColors::default(),
    )
    .warn;
    assert_eq!(warn_style.fg, Some(expected_warn));
    assert!(warn_style.add_modifier.contains(Modifier::DIM));
    assert!(warn_style.add_modifier.contains(Modifier::ITALIC));

    let c0_line2 = rows.iter().find(|r| r.contains("x = 1 / 0")).unwrap();
    assert!(c0_line2.contains("■ ZeroDivisionError: division by zero"), "{c0_line2}");
    let c1_line1 = rows.iter().find(|r| r.contains("y = 2 / 0")).unwrap();
    assert!(!c1_line1.contains("■"), "{c1_line1}");

    // Entering Insert mode hides inline diagnostics; Esc returns to Normal mode and shows them again.
    app.on_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('i'),
        crossterm::event::KeyModifiers::NONE,
    ));
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let insert_screen = buffer_rows(&terminal).join("\n");
    assert!(!insert_screen.contains("ZeroDivisionError: division by zero"), "{insert_screen}");
    assert!(!insert_screen.contains("imported but unused"), "{insert_screen}");

    app.on_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Esc,
        crossterm::event::KeyModifiers::NONE,
    ));
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let normal_screen = buffer_rows(&terminal).join("\n");
    assert!(normal_screen.contains("■ ZeroDivisionError: division by zero"), "{normal_screen}");
    assert!(normal_screen.contains("▲ `os` imported but unused"), "{normal_screen}");
}

#[test]
fn notify_toast_renders_top_right_and_status_aligns_with_theme() {
    let nb_json = serde_json::json!({
        "cells": [{"cell_type": "code", "id": "c0", "metadata": {}, "execution_count": 1, "source": ["x = 1"], "outputs": []}],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    let path = std::env::temp_dir().join(format!("jotter-notify-ui-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.rendered = Rendered::build(&app.notebook, None, Default::default());
    app.rendered.set_syntax_theme("dracula", &app.notebook);
    app.message = Some("kernel 'python3' ready".into());

    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(90, 20)).unwrap();
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let rows = buffer_rows(&terminal);

    // Top-right notify.nvim toast shows Messages title, rule, and text; bottom bar stays clean.
    assert!(rows[2].contains("Messages"), "{}", rows[2]);
    assert!(rows[2].contains('╭') || rows[1].contains('╭'), "{rows:#?}");
    assert!(rows[4].contains("kernel 'python3' ready"), "{}", rows[4]);
    let status_row = &rows[19];
    assert!(!status_row.contains("kernel 'python3' ready"), "{status_row}");
    assert!(status_row.contains("cell 1/1") && status_row.contains("no kernel"), "{status_row}");
    // Dracula derives both status and toast panel backgrounds rather than default Reset.
    let buf = terminal.backend().buffer();
    assert!(matches!(buf[(10, 19)].bg, Color::Rgb(_, _, _)));
    let msg_x = rows[2].find("Messages").unwrap() as u16;
    assert!(matches!(buf[(msg_x, 2)].bg, Color::Rgb(_, _, _)));

    // Error messages classify as Error toast.
    app.message = Some("save failed: permission denied".into());
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let err_rows = buffer_rows(&terminal);
    assert!(err_rows[2].contains("Error"), "{}", err_rows[2]);
    assert!(err_rows[4].contains("permission denied"), "{}", err_rows[4]);

    // Confirm::Quit renders in the floating top-right toast, keeping the bottom status bar clean.
    app.confirm = Some(crate::app::Confirm::Quit);
    terminal.draw(|f| draw(f, &mut app)).unwrap();
    let confirm_rows = buffer_rows(&terminal);
    assert!(confirm_rows[2].contains("Unsaved Changes"), "{}", confirm_rows[2]);
    assert!(confirm_rows[5].contains("[s] save & quit"), "{}", confirm_rows[5]);
    assert!(!confirm_rows[19].contains("unsaved"), "{}", confirm_rows[19]);
    assert!(confirm_rows[19].contains("cell 1/1"), "{}", confirm_rows[19]);
}

#[test]
fn markdown_renders_data_uri_title_and_html_images() {
    use ratatui_image::picker::Picker;

    let dir = std::env::temp_dir().join(format!("jotter-md-img-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let img_path = dir.join("local shot.png");
    std::fs::write(&img_path, base64::engine::general_purpose::STANDARD.decode(PNG).unwrap())
        .unwrap();

    let md = format!(
        "![local](<local shot.png>)\n![titled](local%20shot.png \"cap\")\n<p align=\"center\"><img src=\"data:image/png;base64,{PNG}\" alt=\"inline\"/></p>\nBefore ![mid](local%20shot.png) after"
    );
    let cell =
        Cell { cell_type: "markdown".into(), source: md, outputs: None, extra: Default::default() };
    let nb = Notebook { cells: vec![cell], extra: Default::default(), header: None };
    let rendered = Rendered::build(&nb, Some(Picker::halfblocks()), dir.clone());
    let mut rendered = rendered;
    rendered.width = 80;
    let block = rendered.render_cell(&nb.cells[0], false, false);
    assert_eq!(block.images.len(), 4, "all 4 markdown image variants should render");
    assert!(block.images.iter().all(|im| im.proto.is_some()));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn streaming_output_reuses_unchanged_images_and_shows_loaders() {
    use ratatui_image::picker::Picker;

    let nb_json = serde_json::json!({
        "cells": [{
            "cell_type": "code",
            "id": "c0",
            "metadata": {},
            "execution_count": 1,
            "source": ["print(1)"],
            "outputs": [{"output_type": "display_data", "metadata": {}, "data": {"image/png": PNG, "text/plain": "<Fig>"}}]
        }],
        "metadata": {}, "nbformat": 4, "nbformat_minor": 5
    });
    let path = std::env::temp_dir().join(format!("jotter-stream-{}.ipynb", std::process::id()));
    std::fs::write(&path, nb_json.to_string()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(path.clone(), None, tx).unwrap();
    std::fs::remove_file(&path).ok();
    app.rendered = Rendered::build(&app.notebook, Some(Picker::halfblocks()), Default::default());
    app.rendered.width = 80;
    let first = app.rendered.render_cell(&app.notebook.cells[0], false, false);
    assert_eq!(first.images.len(), 1);
    app.rendered.blocks[0] = first;
    app.rendered.blocks[0].rendered = true;
    let key_before = app.rendered.blocks[0].images[0].key;
    assert!(key_before.is_some());
    // Set an explicit synthetic marker on the source line to confirm source is reused on stream updates.
    app.rendered.blocks[0].lines[0] = Line::raw("cached-src-line");
    app.notebook.cells[0].push_output(serde_json::json!({
        "output_type": "stream", "name": "stdout", "text": ["tick\n"]
    }));
    app.rendered.rebuild_cell(0, &app.notebook.cells[0]);
    assert_eq!(app.rendered.blocks[0].lines[0].to_string(), "cached-src-line");
    assert_eq!(app.rendered.blocks[0].images[0].key, key_before);

    // Within RUN_VISUAL_DELAY, fast executions do not flash spinner or waiting loader.
    app.notebook.cells[0].outputs = Some(Vec::new());
    app.rendered.rebuild_cell(0, &app.notebook.cells[0]);
    app.exec.running.insert("req1".into(), 0);
    app.exec.started.insert("req1".into(), std::time::Instant::now());

    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 18)).unwrap();
    term.draw(|f| draw(f, &mut app)).unwrap();
    let immediate = buffer_rows(&term).join("\n");
    assert!(!immediate.contains("running") && !immediate.contains("waiting for output"));

    // Once past RUN_VISUAL_DELAY, loader, OutputMenu, and ImagePopup appear cleanly with fixed height.
    let past_delay = std::time::Instant::now()
        - crate::app::RUN_VISUAL_DELAY
        - std::time::Duration::from_millis(50);
    app.exec.started.insert("req1".into(), past_delay);
    term.draw(|f| draw(f, &mut app)).unwrap();
    let card_rows = buffer_rows(&term);
    let card_screen = card_rows.join("\n");
    assert!(
        card_screen.contains("running") && card_screen.contains("waiting for output"),
        "{card_screen}"
    );
    let top_row = card_rows.iter().find(|r| r.contains("In [")).unwrap();
    assert!(top_row.contains("running"), "expected running badge in top header: {top_row}");
    let out_div = card_rows.iter().position(|r| r.contains("output")).unwrap();
    assert!(!card_rows[out_div].contains("running"), "{}", card_rows[out_div]);
    // fixed_output_window keeps max_output_rows + 1 (footer slot) across waiting, short, and long outputs.
    let bot_row = card_rows.iter().rposition(|r| r.contains('╰')).unwrap();
    let waiting_h = bot_row - out_div - 1;
    assert_eq!(waiting_h, crate::config::Config::default().max_output_rows + 1);

    let overflow: String = (0..20).map(|i| format!("row {i}\n")).collect();
    app.notebook.cells[0].push_output(
        serde_json::json!({"output_type": "stream", "name": "stdout", "text": [overflow]}),
    );
    app.rendered.rebuild_cell(0, &app.notebook.cells[0]);
    term.draw(|f| draw(f, &mut app)).unwrap();
    let ov_rows = buffer_rows(&term);
    let ov_div = ov_rows.iter().position(|r| r.contains("output")).unwrap();
    let ov_bot = ov_rows.iter().rposition(|r| r.contains('╰')).unwrap();
    assert_eq!(ov_bot - ov_div - 1, waiting_h);
    app.notebook.cells[0].outputs = Some(Vec::new());
    app.rendered.rebuild_cell(0, &app.notebook.cells[0]);

    app.on_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('O'),
        crossterm::event::KeyModifiers::NONE,
    ));
    term.draw(|f| draw(f, &mut app)).unwrap();
    let menu_screen = buffer_rows(&term).join("\n");
    assert!(menu_screen.contains("running output"), "{menu_screen}");
    app.overlay = None;

    app.on_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('z'),
        crossterm::event::KeyModifiers::NONE,
    ));
    app.on_key(crossterm::event::KeyEvent::new(
        crossterm::event::KeyCode::Char('p'),
        crossterm::event::KeyModifiers::NONE,
    ));
    assert!(matches!(app.overlay, Some(crate::app::Overlay::ImagePopup(_))));
    term.draw(|f| draw(f, &mut app)).unwrap();
    let img_screen = buffer_rows(&term).join("\n");
    assert!(img_screen.contains("Waiting for image output"), "{img_screen}");
}

#[test]
fn nvdash_and_project_tree_render_snapshots() {
    let dir = std::env::temp_dir().join(format!("jotter-ui-tree-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let nb = dir.join("demo.ipynb");
    let empty_nb = serde_json::json!({"cells": [], "metadata": {}, "nbformat": 4, "nbformat_minor": 5});
    std::fs::write(&nb, empty_nb.to_string()).unwrap();
    std::fs::write(dir.join("helper.py"), "pass\n").unwrap();

    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = crate::app::App::open(std::path::PathBuf::new(), None, tx).unwrap();
    app.dashboard.recent = vec![nb];
    app.tree = crate::ui::ProjectTree::new(dir.clone());

    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();
    term.draw(|f| draw(f, &mut app)).unwrap();
    let dash_screen = buffer_rows(&term).join("\n");
    assert!(dash_screen.contains("New scratchpad notebook"), "{dash_screen}");
    assert!(dash_screen.contains("Browse project tree"), "{dash_screen}");
    assert!(dash_screen.contains("demo.ipynb"), "{dash_screen}");

    app.tree.open = true;
    app.tree.focused = true;
    term.draw(|f| draw(f, &mut app)).unwrap();
    let tree_screen = buffer_rows(&term).join("\n");
    assert_eq!(app.view.tree_area.width, crate::ui::TREE_W);
    assert!(tree_screen.contains("󰠮"), "{tree_screen}");
    assert!(tree_screen.contains("demo.ipynb"), "{tree_screen}");
    assert!(tree_screen.contains("py "), "{tree_screen}");
    assert!(tree_screen.contains("helper.py"), "{tree_screen}");
    assert!(tree_screen.contains('│'), "{tree_screen}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bash_magic_highlight_and_style4_csv_filter_stats_md() {
    let mut nb = crate::notebook::Notebook::new_empty();
    nb.cells[0].source = "%%bash\necho \"hello\"".into();
    let rendered = Rendered::build(&nb, None, std::path::PathBuf::new());
    let lines = rendered.highlight_magic_cell(&nb.cells[0].source, rendered.cell_lang(&nb.cells[0]));
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].to_string(), "%%bash");
    assert_eq!(lines[0].style.fg.or(lines[0].spans[0].style.fg), Some(Color::Cyan));

    let csv_txt = "city,pop\nTokyo,14\nParis,2\nZurich,0.4\n";
    let theme = UiTheme::from_preset(crate::config::UiThemePreset::Auto);
    let table_lines: Vec<String> = super::csv::render_inline_table(csv_txt, false, &theme)
        .iter()
        .map(ToString::to_string)
        .collect();
    let joined = table_lines.join("\n");
    assert!(joined.starts_with('╭') && joined.contains('├') && joined.contains('╌') && joined.contains('╰'), "{joined}");

    let tbl = super::parse_csv(csv_txt, super::CsvDelimiter::Auto, true).unwrap();
    assert!(super::matches_csv_filter(&tbl.headers, &tbl.rows[0], "pop>10 !Paris", false, 0));
    assert!(!super::matches_csv_filter(&tbl.headers, &tbl.rows[1], "pop>10", false, 0));
    assert!(super::matches_csv_filter(&tbl.headers, &tbl.rows[0], "col:Tokyo", false, 0));
    assert!(super::matches_csv_filter(&tbl.headers, &tbl.rows[0], "city:", false, 0));
    let stats = super::compute_column_stats(&tbl, 1);
    assert!(stats.contains("pop: n=3") && stats.contains("min=0.400"), "{stats}");
    let md = super::table_to_markdown(&tbl, 10);
    assert!(md.contains("| city | pop |") && md.contains("| Tokyo | 14 |"), "{md}");
}
