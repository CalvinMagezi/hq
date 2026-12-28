//! Compile a [`Document`] with Typst and write PDF, SVG or PNG.

use std::path::PathBuf;

use typst_as_lib::{TypstEngine, typst_kit_options::TypstKitFontOptions};
use typst_layout::PagedDocument;

use crate::doc::Document;
use crate::error::ExportError;
use crate::theme::Theme;
use crate::typst_markup::{self, PageMode};

/// Longest PNG side we will produce, in pixels. Larger pages are scaled down
/// instead of exhausting memory on a very long note.
const MAX_PNG_SIDE: f64 = 16_000.0;

#[derive(Debug, Clone)]
pub struct RenderOptions {
    pub theme: Theme,
    /// Images are read only from below this directory. With `None`, no image
    /// is embedded.
    pub asset_root: Option<PathBuf>,
    /// Pixels per typographic point for PNG output (2.0 is about 144 dpi).
    pub png_pixels_per_pt: f64,
    /// Extra directories searched for fonts, after `HQ_EXPORT_FONT_DIR` and
    /// `~/.hq/fonts`.
    pub font_dirs: Vec<PathBuf>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        RenderOptions {
            theme: Theme::default(),
            asset_root: None,
            png_pixels_per_pt: 2.0,
            font_dirs: Vec::new(),
        }
    }
}

/// Where Android keeps the fonts every app may read. `fontdb`, which finds system fonts for
/// Typst, knows no Android location, and the Android build carries no fonts of its own.
#[cfg(target_os = "android")]
const PLATFORM_FONT_DIRS: &[&str] = &["/system/fonts", "/product/fonts"];
#[cfg(not(target_os = "android"))]
const PLATFORM_FONT_DIRS: &[&str] = &[];

/// Directories searched for fonts besides the system ones. This is how a
/// machine gets CJK or brand fonts without them being bundled in the binary.
fn font_dirs(extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = PLATFORM_FONT_DIRS.iter().map(PathBuf::from).collect();
    if let Some(dir) = std::env::var_os("HQ_EXPORT_FONT_DIR") {
        dirs.extend(std::env::split_paths(&dir));
    }
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join(".hq").join("fonts"));
    }
    dirs.extend(extra.iter().cloned());
    dirs.retain(|d| d.is_dir());
    dirs
}

/// Which fonts Typst may use besides the directories from [`font_dirs`].
#[derive(Debug, Clone, Copy)]
struct FontSearch {
    /// The places `fontdb` knows for this OS (none on Android).
    system: bool,
    /// Typst's own fonts compiled into the binary. The Android build has none (see Cargo.toml).
    bundled: bool,
}

const PLATFORM_FONTS: FontSearch = FontSearch {
    system: true,
    bundled: cfg!(not(target_os = "android")),
};

fn font_options(search: FontSearch, dirs: Vec<PathBuf>) -> TypstKitFontOptions {
    let options = TypstKitFontOptions::default()
        .include_system_fonts(search.system)
        .include_dirs(dirs);
    #[cfg(not(target_os = "android"))]
    let options = options.include_embedded_fonts(search.bundled);
    #[cfg(target_os = "android")]
    debug_assert!(!search.bundled, "the Android build has no bundled fonts");
    options
}

/// Brand fonts carried in the binary on every platform. See `fonts/poppins/README.md`.
const BRAND_FONTS: [&[u8]; 4] = [
    include_bytes!("../fonts/poppins/Poppins-Regular.ttf"),
    include_bytes!("../fonts/poppins/Poppins-Italic.ttf"),
    include_bytes!("../fonts/poppins/Poppins-Bold.ttf"),
    include_bytes!("../fonts/poppins/Poppins-BoldItalic.ttf"),
];

/// Whether a PDF made here can use the font family `name`: it is built in, installed, or in
/// `dirs`. Without it the text is drawn in the next font of the list, so a caller should say so.
pub fn has_font(name: &str, dirs: &[PathBuf]) -> bool {
    let source = format!("#set text(font: {})\nx", typst_markup::literal(name.trim()));
    let engine = TypstEngine::builder()
        .main_file(source.as_str())
        .fonts(BRAND_FONTS)
        .search_fonts_with(font_options(PLATFORM_FONTS, font_dirs(dirs)))
        .build();
    !engine
        .compile::<PagedDocument>()
        .warnings
        .iter()
        .any(|w| w.message.contains("unknown font family"))
}

fn compile(
    doc: &Document,
    opts: &RenderOptions,
    mode: PageMode,
) -> Result<PagedDocument, ExportError> {
    let mut dirs = opts.font_dirs.clone();
    dirs.extend(opts.theme.brand.iter().flat_map(|b| b.font_dirs()));
    let fonts = || font_options(PLATFORM_FONTS, font_dirs(&dirs));
    match compile_once(doc, opts, mode, opts.asset_root.as_deref(), fonts()) {
        Err(ExportError::Layout(msg)) if opts.asset_root.is_some() && msg.contains("image") => {
            // An attachment the engine cannot decode (corrupt, truncated, or a
            // format it does not support) must not cost the reader the whole
            // note. Retry with images off: they print as "[image unavailable: alt]".
            tracing::warn!(error = %msg, "export retried without images");
            compile_once(doc, opts, mode, None, fonts())
        }
        other => other,
    }
}

fn compile_once(
    doc: &Document,
    opts: &RenderOptions,
    mode: PageMode,
    asset_root: Option<&std::path::Path>,
    fonts: TypstKitFontOptions,
) -> Result<PagedDocument, ExportError> {
    let markup = typst_markup::build(doc, &opts.theme, mode, asset_root);
    let assets: Vec<(&str, &[u8])> = markup
        .assets
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let engine = TypstEngine::builder()
        .main_file(markup.source.as_str())
        .fonts(BRAND_FONTS)
        .search_fonts_with(fonts)
        .with_static_file_resolver(assets)
        .build();
    let warned = engine.compile::<PagedDocument>();
    for w in &warned.warnings {
        tracing::debug!(warning = %w.message, "typst warning");
    }
    warned
        .output
        .map_err(|e| ExportError::Layout(e.to_string()))
}

/// A paginated A4 PDF.
pub fn pdf(doc: &Document, opts: &RenderOptions) -> Result<Vec<u8>, ExportError> {
    let compiled = compile(doc, opts, PageMode::Paged)?;
    typst_pdf::pdf(&compiled, &Default::default()).map_err(|e| {
        let msgs: Vec<String> = e.iter().map(|d| d.message.to_string()).collect();
        ExportError::Render(msgs.join("; "))
    })
}

/// SVG of the whole note as one tall page.
pub fn svg(doc: &Document, opts: &RenderOptions) -> Result<String, ExportError> {
    let compiled = compile(doc, opts, PageMode::Single)?;
    let page = compiled
        .pages()
        .first()
        .ok_or_else(|| ExportError::Render("document has no pages".into()))?;
    Ok(typst_svg::svg(page, &Default::default()))
}

fn png_of(page: &typst_layout::Page, pixels_per_pt: f64) -> Result<Vec<u8>, ExportError> {
    let size = page.frame.size();
    let longest = size.x.to_pt().max(size.y.to_pt()).max(1.0);
    let scale = pixels_per_pt.min(MAX_PNG_SIDE / longest);
    let options = typst_render::RenderOptions {
        pixel_per_pt: typst_utils::Scalar::new(scale),
        ..Default::default()
    };
    typst_render::render(page, &options)
        .encode_png()
        .map_err(|e| ExportError::Render(e.to_string()))
}

/// PNG of the whole note as one tall image.
pub fn png(doc: &Document, opts: &RenderOptions) -> Result<Vec<u8>, ExportError> {
    let compiled = compile(doc, opts, PageMode::Single)?;
    let page = compiled
        .pages()
        .first()
        .ok_or_else(|| ExportError::Render("document has no pages".into()))?;
    png_of(page, opts.png_pixels_per_pt)
}

/// Typst source the caller wrote itself (a deck laid out as pages, say), compiled with the same
/// fonts as a note. `assets` are the files the source names, such as `chart0.svg`; `extra_fonts`
/// are more folders to look for fonts in.
fn compile_source(
    source: &str,
    assets: &[(String, Vec<u8>)],
    extra_fonts: &[PathBuf],
) -> Result<PagedDocument, ExportError> {
    let files: Vec<(&str, &[u8])> = assets
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let engine = TypstEngine::builder()
        .main_file(source)
        .fonts(BRAND_FONTS)
        .search_fonts_with(font_options(PLATFORM_FONTS, font_dirs(extra_fonts)))
        .with_static_file_resolver(files)
        .build();
    engine
        .compile::<PagedDocument>()
        .output
        .map_err(|e| ExportError::Layout(e.to_string()))
}

/// How many pages Typst source lays out to.
pub fn source_page_count(
    source: &str,
    assets: &[(String, Vec<u8>)],
    extra_fonts: &[PathBuf],
) -> Result<usize, ExportError> {
    Ok(compile_source(source, assets, extra_fonts)?.pages().len())
}

/// Typst source as a PDF, one PDF page per laid-out page.
pub fn source_pdf(
    source: &str,
    assets: &[(String, Vec<u8>)],
    extra_fonts: &[PathBuf],
) -> Result<Vec<u8>, ExportError> {
    let compiled = compile_source(source, assets, extra_fonts)?;
    typst_pdf::pdf(&compiled, &Default::default()).map_err(|e| {
        let msgs: Vec<String> = e.iter().map(|d| d.message.to_string()).collect();
        ExportError::Render(msgs.join("; "))
    })
}

/// Typst source as PNGs, the first `max_pages` pages, and how many pages there are in all.
pub fn source_pngs(
    source: &str,
    assets: &[(String, Vec<u8>)],
    extra_fonts: &[PathBuf],
    pixels_per_pt: f64,
    max_pages: usize,
) -> Result<(Vec<Vec<u8>>, usize), ExportError> {
    let compiled = compile_source(source, assets, extra_fonts)?;
    let total = compiled.pages().len();
    let pngs = compiled
        .pages()
        .iter()
        .take(max_pages)
        .map(|p| png_of(p, pixels_per_pt))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((pngs, total))
}

/// The paged (print) layout of a note as PNGs, the first `max_pages` pages, and the page count.
/// This is what the PDF looks like, page by page.
pub fn pages_png(
    doc: &Document,
    opts: &RenderOptions,
    pixels_per_pt: f64,
    max_pages: usize,
) -> Result<(Vec<Vec<u8>>, usize), ExportError> {
    let compiled = compile(doc, opts, PageMode::Paged)?;
    let total = compiled.pages().len();
    let pngs = compiled
        .pages()
        .iter()
        .take(max_pages)
        .map(|p| png_of(p, pixels_per_pt))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((pngs, total))
}

/// A drawable chart as a PNG, for writers that carry pictures but no drawing (Word, PowerPoint).
/// `None` for a chart this crate cannot draw, or when the engine fails: the caller then writes the
/// chart's table, so nothing is dropped. The picture is 960 pixels wide (twice a 480 pt page).
pub fn chart_png(
    chart: &crate::chart::Chart,
    accent: &str,
    brand: Option<&crate::BrandLook>,
) -> Option<Vec<u8>> {
    let svg = chart.svg_for(accent, brand)?;
    let fonts = brand.map(crate::BrandLook::font_dirs).unwrap_or_default();
    let source = "#set page(width: auto, height: auto, margin: 0pt, fill: white)\n#image(\"chart.svg\", width: 480pt)\n";
    let assets: Vec<(&str, &[u8])> = vec![("chart.svg", svg.as_bytes())];
    let engine = TypstEngine::builder()
        .main_file(source)
        .search_fonts_with(font_options(PLATFORM_FONTS, font_dirs(&fonts)))
        .with_static_file_resolver(assets)
        .build();
    let compiled = engine.compile::<PagedDocument>().output.ok()?;
    let page = compiled.pages().first()?;
    png_of(page, 2.0).ok()
}

/// An SVG logo as a PNG on a clear background, 800 pixels wide.
pub(crate) fn svg_logo_png(svg: &[u8]) -> Option<Vec<u8>> {
    let source = "#set page(width: auto, height: auto, margin: 0pt, fill: none)\n#image(\"logo.svg\", width: 400pt)\n";
    let page = compile_source(source, &[("logo.svg".to_owned(), svg.to_vec())], &[]).ok()?;
    png_of(page.pages().first()?, 2.0).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a phone export sees: no fonts in the binary, nothing `fontdb` knows, only a font
    /// directory (`/system/fonts` there). The note must still lay out, with the directory's faces.
    #[test]
    fn a_pdf_needs_only_a_font_directory() {
        let dir = tempfile::tempdir().unwrap();
        for (i, data) in typst_assets::fonts().enumerate() {
            std::fs::write(dir.path().join(format!("font-{i}.otf")), data).unwrap();
        }
        let doc = Document::from_markdown(
            "Phone export",
            "Some **bold** and *italic* text.\n\n```\nlet x = 1;\n```\n",
        );
        let opts = RenderOptions::default();
        let search = FontSearch {
            system: false,
            bundled: false,
        };
        let compiled = compile_once(
            &doc,
            &opts,
            PageMode::Paged,
            None,
            font_options(search, vec![dir.path().to_path_buf()]),
        )
        .unwrap();
        let pdf = typst_pdf::pdf(&compiled, &Default::default()).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("LibertinusSerif"),
            "body font from the directory"
        );
        assert!(
            text.contains("DejaVuSansMono"),
            "code font from the directory"
        );
    }
}
