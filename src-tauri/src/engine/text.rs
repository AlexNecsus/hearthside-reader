//! Text extraction: PDFium text page → positioned lines for the frontend
//! selection overlay (the PDF.js text-layer pattern from docs/research.md §4).
//!
//! Line coordinates are page points in the page's *unrotated* space
//! (bottom-left origin, shifted to the CropBox origin so they match the
//! rendered bitmap) — the space where text reads left-to-right and geometric
//! line grouping is correct. The page's intrinsic /Rotate is reported
//! separately as `rotation_deg`; the frontend rotates the whole text layer to
//! match the rendered bitmap (which PDFium renders with /Rotate applied).
//! `page_width`/`page_height` are the *displayed* (post-rotation) dims,
//! matching the bitmap.

use pdfium_render::prelude::*;
use serde::Serialize;

use super::pdfium_lock;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextLine {
    /// Bottom-left corner in crop-box-relative unrotated page points.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub font_size: f32,
    /// Text rotation within unrotated page space, degrees (0 = normal
    /// horizontal text). Page rotation comes from TextPageInfo, not here.
    pub angle_deg: f32,
    pub text: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextPageInfo {
    pub page_index: u16,
    /// Total chars on the page; 0 means scanned image (no text layer).
    pub char_count: i32,
    /// True when the page has more chars than MAX_TEXT_CHARS_PER_PAGE and
    /// the list below was cut short; `char_count` is still the real total.
    pub truncated: bool,
    /// Displayed (post-rotation) page size in points — matches the bitmap.
    pub page_width: f32,
    pub page_height: f32,
    /// Intrinsic /Rotate of the page: 0, 90, 180, or 270 (clockwise).
    pub rotation_deg: u16,
    pub lines: Vec<TextLine>,
}

struct CharBox {
    c: char,
    left: f32,
    right: f32,
    bottom: f32,
    top: f32,
    font_size: f32,
    angle_deg: f32,
}

/// Upper bound on chars collected from one page. A dense real page (A4 at
/// 8 pt) is ~3-5k chars; even a poster of tiny type stays under ~50k, so
/// 100k leaves ample headroom for legitimate documents. The cap matters
/// because each char costs a PDFium FFI call (`loose_bounds`,
/// `scaled_font_size`, …) made while PDFIUM_LOCK is held, which blocks all
/// rendering: an untrusted page claiming millions of chars would stall the
/// app, spike memory, and flood the frontend with DOM nodes.
const MAX_TEXT_CHARS_PER_PAGE: usize = 100_000;

/// Fraction of the font size that a baseline may drift while still counting
/// as the same line.
const BASELINE_TOLERANCE: f32 = 0.3;
/// Horizontal gap (× font size) that inserts a space into the line text.
const WORD_GAP: f32 = 0.18;
/// Horizontal gap (× font size) that splits into a new line (column gutter).
const COLUMN_GAP: f32 = 2.0;

pub fn extract_text_page(document: &PdfDocument, index: u16) -> Result<TextPageInfo, String> {
    let _pdf = pdfium_lock();
    let page = document
        .pages()
        .get(index)
        .map_err(|_| format!("page {index} out of range"))?;
    let text = page.text().map_err(|e| format!("text extraction: {e}"))?;
    let char_count = text.len();

    let rotation_deg = match page.rotation().unwrap_or(PdfPageRenderRotation::None) {
        PdfPageRenderRotation::None => 0,
        PdfPageRenderRotation::Degrees90 => 90,
        PdfPageRenderRotation::Degrees180 => 180,
        PdfPageRenderRotation::Degrees270 => 270,
    };

    // PDFium's char boxes are in the page's original (MediaBox-origin) space,
    // while the bitmap is rendered from the effective crop origin — cropped
    // scans often start the CropBox away from (0, 0). Shift here, once,
    // before line grouping and regardless of /Rotate, so selection and
    // highlights land on the glyphs; the frontend then rotates this
    // crop-relative space exactly as it rotates the bitmap. With no CropBox
    // the effective box is the MediaBox, whose origin can be non-zero too.
    let (origin_x, origin_y) = page
        .boundaries()
        .crop()
        .or_else(|_| page.boundaries().media())
        .map(|boundary| (boundary.bounds.left().value, boundary.bounds.bottom().value))
        .unwrap_or((0.0, 0.0));

    let mut chars: Vec<CharBox> = Vec::new();
    let mut truncated = false;
    for ch in text.chars().iter() {
        if chars.len() >= MAX_TEXT_CHARS_PER_PAGE {
            truncated = true;
            break;
        }
        let Some(c) = ch.unicode_char() else { continue };
        // PDFium synthesizes \r\n at text-object boundaries; control chars
        // have no box on screen and would pollute line text.
        if c.is_control() {
            continue;
        }
        let Ok(bounds) = ch.loose_bounds() else { continue };
        let font_size = ch.scaled_font_size().value;
        if font_size <= 0.0 {
            continue;
        }
        chars.push(CharBox {
            c,
            left: bounds.left().value - origin_x,
            right: bounds.right().value - origin_x,
            bottom: bounds.bottom().value - origin_y,
            top: bounds.top().value - origin_y,
            font_size,
            angle_deg: ch.angle_degrees().unwrap_or(0.0),
        });
    }

    Ok(TextPageInfo {
        page_index: index,
        char_count,
        truncated,
        page_width: page.width().value,
        page_height: page.height().value,
        rotation_deg,
        lines: group_lines(chars),
    })
}

/// Groups chars into lines by rotation + shared baseline, then splits rows at
/// large horizontal gaps (column gutters) and inserts spaces at word gaps.
/// The PDF content order is ignored — grouping is purely geometric, which is
/// what makes multi-column text come out in reading order per column.
fn group_lines(mut chars: Vec<CharBox>) -> Vec<TextLine> {
    // Sort: angle, then baseline top-to-bottom (page y desc), then x.
    chars.sort_by(|a, b| {
        a.angle_deg
            .partial_cmp(&b.angle_deg)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.bottom.partial_cmp(&a.bottom).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.left.partial_cmp(&b.left).unwrap_or(std::cmp::Ordering::Equal))
    });

    let mut lines: Vec<TextLine> = Vec::new();
    let mut row: Vec<CharBox> = Vec::new();
    let mut row_baseline = 0.0f32;
    let mut row_angle = 0.0f32;

    let flush = |row: &mut Vec<CharBox>, lines: &mut Vec<TextLine>| {
        if row.is_empty() {
            return;
        }
        row.sort_by(|a, b| a.left.partial_cmp(&b.left).unwrap_or(std::cmp::Ordering::Equal));
        let mut line: Option<TextLine> = None;
        for ch in row.drain(..) {
            let gap = line
                .as_ref()
                .map(|l: &TextLine| ch.left - (l.x + l.width))
                .unwrap_or(0.0);
            let split = gap > ch.font_size * COLUMN_GAP;
            let space = gap > ch.font_size * WORD_GAP;
            match line.as_mut() {
                Some(l) if !split => {
                    if space {
                        l.text.push(' ');
                    }
                    l.text.push(ch.c);
                    l.width = l.width.max(ch.right - l.x);
                    l.height = l.height.max(ch.top - l.y);
                }
                _ => {
                    if let Some(l) = line.take() {
                        lines.push(l);
                    }
                    line = Some(TextLine {
                        x: ch.left,
                        y: ch.bottom,
                        width: ch.right - ch.left,
                        height: ch.top - ch.bottom,
                        font_size: ch.font_size,
                        angle_deg: ch.angle_deg,
                        text: ch.c.to_string(),
                    });
                }
            }
        }
        if let Some(l) = line.take() {
            lines.push(l);
        }
    };

    for ch in chars.into_iter() {
        let same_row = !row.is_empty()
            && (ch.angle_deg - row_angle).abs() < 0.5
            && (ch.bottom - row_baseline).abs() < ch.font_size * BASELINE_TOLERANCE;
        if !same_row {
            flush(&mut row, &mut lines);
            row_baseline = ch.bottom;
            row_angle = ch.angle_deg;
        }
        row.push(ch);
    }
    flush(&mut row, &mut lines);

    lines
}
