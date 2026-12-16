//! Pages whose visible box does not start at the page-space origin (cropped
//! scans, for example) must keep the text layer on the glyphs. PDFium reports
//! text boxes in unrotated page space with the MediaBox origin, so the text
//! extraction must shift them to the effective crop box origin the bitmap is
//! rendered from — before the frontend applies /Rotate. The generated page
//! draws a solid black marker rectangle with the text line inside it, so the
//! test can sample the rendered pixels under the extracted text box.

use std::path::{Path, PathBuf};

use hearthside_lib::engine::store::Store;
use hearthside_lib::engine::{DocInfo, EngineState};

/// Removes its directory on drop, so a failed assertion cannot leak temp
/// files (each test gets a pid+tag unique directory).
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("hearthside-crop-{tag}-{}", std::process::id()));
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

/// A solid black rectangle at a known content-space position, with the text
/// line inside it. After normalisation the line box lies inside these raw
/// coordinates shifted by the effective box origin.
const BOX_X: f32 = 160.0;
const BOX_Y: f32 = 300.0;
const BOX_W: f32 = 200.0;
const BOX_H: f32 = 40.0;

/// Writes a one-page PDF whose MediaBox is `media = [left, bottom, right,
/// top]`, optionally cropped, with a black marker rectangle and the text
/// "CROP" inside it. `rotate` becomes the page's /Rotate.
fn generate_pdf(path: &Path, rotate: u16, media: [f32; 4], crop: Option<[f32; 4]>) {
    let rotate_entry = if rotate != 0 {
        format!(" /Rotate {rotate}")
    } else {
        String::new()
    };
    let crop_entry = crop.map_or_else(String::new, |[l, b, r, t]| {
        format!(" /CropBox [{l} {b} {r} {t}]")
    });
    let [media_l, media_b, media_r, media_t] = media;
    // rg = fill colour, re = rectangle, f = fill; black is the default colour
    // but spell it out so the marker is unambiguous.
    let stream = format!(
        "0 g {} {} {} {} re f BT /F1 24 Tf {} {} Td (CROP) Tj ET",
        BOX_X,
        BOX_Y,
        BOX_W,
        BOX_H,
        BOX_X + 8.0,
        BOX_Y + 12.0
    );
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!(
            "<< /Type /Page /Parent 2 0 R \
             /MediaBox [{media_l} {media_b} {media_r} {media_t}]{crop_entry}{rotate_entry} \
             /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_string(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
    ];

    let mut pdf = String::from("%PDF-1.4\n");
    let mut offsets = vec![0usize; objects.len()];
    for (index, object) in objects.iter().enumerate() {
        let n = index + 1;
        offsets[index] = pdf.len();
        pdf.push_str(&format!("{n} 0 obj\n{object}\nendobj\n"));
    }
    let xref_start = pdf.len();
    pdf.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
    for offset in &offsets {
        pdf.push_str(&format!("{offset:010} 00000 n \n"));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_start}\n%%EOF\n",
        objects.len() + 1
    ));
    std::fs::write(path, pdf).expect("write generated pdf");
}

fn open_pdf(
    dir: &TempDir,
    name: &str,
    rotate: u16,
    media: [f32; 4],
    crop: Option<[f32; 4]>,
) -> (EngineState, DocInfo) {
    let pdf = dir.join(name);
    generate_pdf(&pdf, rotate, media, crop);
    let state = EngineState::with_store(
        Store::open_at(dir.join(&format!("{name}.db"))).expect("temp store"),
    );
    let info = state
        .open(Some(pdf.to_string_lossy().into_owned()), None)
        .expect("open generated pdf");
    (state, info)
}

/// Displayed (post-/Rotate) page size in points for an unrotated page of
/// `page_w × page_h`.
fn displayed_size(rotate: u16, page_w: f32, page_h: f32) -> (f32, f32) {
    if rotate == 90 || rotate == 270 {
        (page_h, page_w)
    } else {
        (page_w, page_h)
    }
}

/// Top-left pixel rectangle occupied by an unrotated, box-relative rectangle
/// (x0..x1, y0..y1, bottom-left origin) after PDFium applies `rotate`.
fn display_pixels(
    rotate: u16,
    page_w: f32,
    page_h: f32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
) -> (u32, u32, u32, u32) {
    // Frontend layer space: x keeps the box-relative x, y is flipped so the
    // layer's origin is top-left, then the whole layer is rotated clockwise.
    let lx0 = x0;
    let lx1 = x1;
    let ly0 = page_h - y1;
    let ly1 = page_h - y0;
    let (disp_w, disp_h) = displayed_size(rotate, page_w, page_h);
    let (dx0, dx1, dy0, dy1) = match rotate {
        90 => (disp_w - ly1, disp_w - ly0, lx0, lx1),
        180 => (disp_w - lx1, disp_w - lx0, disp_h - ly1, disp_h - ly0),
        270 => (ly0, ly1, disp_h - lx1, disp_h - lx0),
        _ => (lx0, lx1, ly0, ly1),
    };
    (
        dx0.round().max(0.0) as u32,
        dy0.round().max(0.0) as u32,
        dx1.round().min(disp_w) as u32,
        dy1.round().min(disp_h) as u32,
    )
}

fn dark_fraction(image: &image::RgbaImage, rect: (u32, u32, u32, u32)) -> (f64, u64) {
    // Ignore a couple of pixels at the box edge (antialiasing, rounding).
    let inset = 2;
    let (x0, y0, x1, y1) = rect;
    let x0 = x0 + inset;
    let y0 = y0 + inset;
    let x1 = x1.saturating_sub(inset);
    let y1 = y1.saturating_sub(inset);
    let mut dark = 0u64;
    let mut total = 0u64;
    for y in y0..y1.min(image.height()) {
        for x in x0..x1.min(image.width()) {
            let [r, g, b, _] = image.get_pixel(x, y).0;
            total += 1;
            let luminance = 0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
            if luminance < 96.0 {
                dark += 1;
            }
        }
    }
    (if total == 0 { 0.0 } else { dark as f64 / total as f64 }, total)
}

/// The extracted line must be box-relative and, in the rendered bitmap, sit
/// on the black marker. `origin` is the effective (crop) box origin.
fn assert_line_over_marker(
    state: &EngineState,
    info: &DocInfo,
    rotate: u16,
    page_w: f32,
    page_h: f32,
    origin: (f32, f32),
) {
    let (disp_w, disp_h) = displayed_size(rotate, page_w, page_h);
    assert_eq!(info.page_sizes.len(), 1);
    let [size_w, size_h] = info.page_sizes[0];
    assert!(
        (size_w - disp_w).abs() < 0.5 && (size_h - disp_h).abs() < 0.5,
        "rotate {rotate}: page_sizes {:?}, expected {disp_w}x{disp_h}",
        info.page_sizes[0]
    );

    let page = state.get_text_page(0).expect("text page");
    assert_eq!(page.rotation_deg, rotate);
    let line = page
        .lines
        .iter()
        .find(|line| line.text.contains("CROP"))
        .unwrap_or_else(|| panic!("rotate {rotate}: no CROP line in {:?}", page.lines));

    // Glyph boxes must be relative to the effective box: the text starts at
    // content x=168, so its box begins 8 points inside the marker's left edge
    // and lies within the marker vertically.
    let expected_x = BOX_X + 8.0 - origin.0;
    assert!(
        (line.x - expected_x).abs() < 1.0,
        "rotate {rotate}: line.x {} is not box-relative (expected {expected_x})",
        line.x
    );
    let box_bottom = BOX_Y - origin.1;
    let box_top = box_bottom + BOX_H;
    assert!(
        line.y >= box_bottom - 2.0 && line.y + line.height <= box_top + 2.0,
        "rotate {rotate}: line y {}..{} is outside the marker {box_bottom}..{box_top}",
        line.y,
        line.y + line.height
    );

    // Pixel check: the rendered bitmap is the visible box, and the pixels
    // under the displayed text box must be the black marker.
    let png = state.render_page_png(0, 1.0).expect("render page");
    let image = image::load_from_memory(&png)
        .expect("decode png")
        .to_rgba8();
    assert_eq!(
        (image.width(), image.height()),
        (disp_w as u32, disp_h as u32),
        "rotate {rotate}: rendered bitmap is not the box's displayed size"
    );
    let text_rect = display_pixels(
        rotate,
        page_w,
        page_h,
        line.x,
        line.y,
        line.x + line.width,
        line.y + line.height,
    );
    let (fraction, total) = dark_fraction(&image, text_rect);
    assert!(total > 100, "rotate {rotate}: text rect too small to sample");
    assert!(
        fraction > 0.9,
        "rotate {rotate}: text box is not over the rendered marker \
         ({:.1}% dark, rect {text_rect:?})",
        fraction * 100.0
    );
}

#[test]
fn text_and_bitmap_agree_on_an_offset_crop_box_for_every_rotation() {
    let dir = TempDir::new("origin");
    // MediaBox 612×792; CropBox starts at (60, 90) and ends at (552, 702),
    // so the visible page is 492×612 points.
    let media = [0.0, 0.0, 612.0, 792.0];
    let crop = [60.0, 90.0, 552.0, 702.0];
    for rotate in [0u16, 90, 180, 270] {
        let (state, info) = open_pdf(
            &dir,
            &format!("crop-{rotate}.pdf"),
            rotate,
            media,
            Some(crop),
        );
        assert_line_over_marker(&state, &info, rotate, 492.0, 612.0, (60.0, 90.0));
    }
}

#[test]
fn text_and_bitmap_agree_on_an_offset_media_box_without_a_crop_box() {
    let dir = TempDir::new("media-origin");
    // No CropBox: the effective box is the MediaBox itself, which starts at
    // (10, 20) — PDFium still reports glyph boxes from the page-space origin.
    let media = [10.0, 20.0, 622.0, 812.0];
    for rotate in [0u16, 90] {
        let (state, info) = open_pdf(
            &dir,
            &format!("media-{rotate}.pdf"),
            rotate,
            media,
            None,
        );
        assert_line_over_marker(&state, &info, rotate, 612.0, 792.0, (10.0, 20.0));
    }
}
