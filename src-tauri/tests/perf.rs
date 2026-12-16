//! MVP criterion 1 probe: cold-open a 300-page PDF and render its first page
//! in under 500 ms (docs/research.md §7). Uses a generated document, so this
//! exercises the open/parse/render path — real-world pages with heavy content
//! still need a manual check during the M1 gate.
//!
//! Also probes the per-page size collection that `DocInfo` exposes
//! (`FPDF_GetPageSizeByIndexF`): it must stay dictionary-only work for
//! 1000+ pages, never a full page load each.

use std::path::{Path, PathBuf};
use std::time::Instant;

use hearthside_lib::engine::store::Store;
use hearthside_lib::engine::{DocInfo, EngineState};

/// Removes its directory on drop, so a failed assertion cannot leak temp
/// files (each test gets a pid+tag unique directory).
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("hearthside-{tag}-{}", std::process::id()));
        // A previous crashed run may have left state behind; start clean.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A generated page: MediaBox size in points and intrinsic /Rotate.
#[derive(Clone, Copy)]
struct PageSpec {
    width: f32,
    height: f32,
    rotate: u16,
}

fn page(width: f32, height: f32) -> PageSpec {
    PageSpec {
        width,
        height,
        rotate: 0,
    }
}

fn uniform_pages(count: usize, width: f32, height: f32) -> Vec<PageSpec> {
    vec![page(width, height); count]
}

/// Writes a minimal but valid multi-page PDF (correct xref table).
fn generate_pdf(path: &Path, pages: &[PageSpec]) {
    let page_count = pages.len();
    let font_obj = 3 + page_count;
    let first_content = font_obj + 1;
    let mut objects = vec![String::new(); first_content + page_count];
    objects[1] = "<< /Type /Catalog /Pages 2 0 R >>".into();
    let kids = (0..page_count)
        .map(|i| format!("{} 0 R", 3 + i))
        .collect::<Vec<_>>()
        .join(" ");
    objects[2] = format!("<< /Type /Pages /Kids [{kids}] /Count {page_count} >>");
    for (i, spec) in pages.iter().enumerate() {
        // /Rotate makes the displayed size differ from the MediaBox; the
        // engine must report the displayed (post-rotation) size.
        let rotate = if spec.rotate != 0 {
            format!(" /Rotate {}", spec.rotate)
        } else {
            String::new()
        };
        objects[3 + i] = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}]{} \
             /Resources << /Font << /F1 {font_obj} 0 R >> >> /Contents {} 0 R >>",
            spec.width,
            spec.height,
            rotate,
            first_content + i
        );
    }
    objects[font_obj] =
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into();
    for (i, spec) in pages.iter().enumerate() {
        let y = spec.height - 92.0;
        let stream = format!(
            "BT /F1 24 Tf 72 {y} Td (Perf test page {} of {page_count}) Tj ET",
            i + 1
        );
        objects[first_content + i] =
            format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len());
    }

    let mut pdf = String::from("%PDF-1.4\n");
    let mut offsets = vec![0usize; objects.len()];
    for n in 1..objects.len() {
        offsets[n] = pdf.len();
        pdf.push_str(&format!("{n} 0 obj\n{}\nendobj\n", objects[n]));
    }
    let xref_start = pdf.len();
    pdf.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len()));
    for n in 1..objects.len() {
        pdf.push_str(&format!("{:010} 00000 n \n", offsets[n]));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_start}\n%%EOF\n",
        objects.len()
    ));
    std::fs::write(path, pdf).expect("write generated pdf");
}

fn open_generated(
    dir: &TempDir,
    name: &str,
    pages: &[PageSpec],
) -> (EngineState, std::time::Duration, DocInfo) {
    let pdf = dir.join(name);
    generate_pdf(&pdf, pages);
    let db = dir.join(&format!("{name}.db"));
    let state = EngineState::with_store(Store::open_at(db).expect("temp store"));
    let t0 = Instant::now();
    let info = state
        .open(Some(pdf.to_string_lossy().into_owned()), None)
        .expect("open generated pdf");
    (state, t0.elapsed(), info)
}

#[test]
fn cold_open_and_first_render_under_budget() {
    let dir = TempDir::new("perf");
    let pages = uniform_pages(300, 612.0, 792.0);

    let (state, t_open, info) = open_generated(&dir, "perf-300.pdf", &pages);
    let t1 = Instant::now();
    let png = state.render_page_png(0, 1.5).expect("render first page");
    let t_render = t1.elapsed();
    let elapsed = t_open + t_render;

    assert_eq!(info.page_count, 300);
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    eprintln!("cold open + first render of 300-page PDF: {elapsed:?} (open {t_open:?}, render {t_render:?})");
    assert!(
        elapsed.as_millis() < 500,
        "MVP criterion 1 exceeded: {elapsed:?} >= 500ms"
    );
}

#[test]
fn page_sizes_report_displayed_dimensions() {
    let dir = TempDir::new("page-sizes");
    let pages = [
        page(612.0, 792.0),
        page(792.0, 612.0),
        page(300.0, 500.0),
        // A portrait page with /Rotate 90 displays as landscape.
        PageSpec {
            width: 612.0,
            height: 792.0,
            rotate: 90,
        },
    ];
    let (_state, _open, info) = open_generated(&dir, "mixed-sizes.pdf", &pages);

    assert_eq!(info.page_count, 4);
    assert_eq!(info.page_sizes.len(), 4, "one size per page");
    let expected = [
        [612.0, 792.0],
        [792.0, 612.0],
        [300.0, 500.0],
        [792.0, 612.0], // /Rotate 90 swaps the displayed dims
    ];
    for (index, (got, want)) in info.page_sizes.iter().zip(expected).enumerate() {
        assert!(
            (got[0] - want[0]).abs() < 0.5 && (got[1] - want[1]).abs() < 0.5,
            "page {index}: got {got:?}, expected {want:?}"
        );
    }
    // The first page remains the book view's reference sheet.
    assert!((info.page_width - 612.0).abs() < 0.5);
    assert!((info.page_height - 792.0).abs() < 0.5);
}

#[test]
fn page_sizes_are_cheap_for_1200_pages() {
    let dir = TempDir::new("page-sizes-perf");
    let pages = uniform_pages(1200, 612.0, 792.0);

    let (_state, elapsed, info) = open_generated(&dir, "perf-1200.pdf", &pages);

    assert_eq!(info.page_sizes.len(), 1200);
    assert!(info
        .page_sizes
        .iter()
        .all(|s| (s[0] - 612.0).abs() < 0.5 && (s[1] - 792.0).abs() < 0.5));
    eprintln!("open of 1200-page PDF incl. per-page sizes: {elapsed:?}");
    // A full page load per page would take far longer than this; the
    // by-index call parses only the page dictionary. Generous enough not to
    // flake on a loaded machine.
    assert!(
        elapsed.as_millis() < 1000,
        "page-size collection is not cheap: {elapsed:?} for 1200 pages"
    );
}
