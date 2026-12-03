//! MVP criterion 1 probe: cold-open a 300-page PDF and render its first page
//! in under 500 ms (docs/research.md §7). Uses a generated document, so this
//! exercises the open/parse/render path — real-world pages with heavy content
//! still need a manual check during the M1 gate.

use std::path::PathBuf;
use std::time::Instant;

use hearthside_lib::engine::store::Store;
use hearthside_lib::engine::EngineState;

/// Writes a minimal but valid multi-page PDF (correct xref table).
fn generate_pdf(path: &PathBuf, page_count: usize) {
    let font_obj = 3 + page_count;
    let first_content = font_obj + 1;
    let mut objects = vec![String::new(); first_content + page_count];
    objects[1] = "<< /Type /Catalog /Pages 2 0 R >>".into();
    let kids = (0..page_count)
        .map(|i| format!("{} 0 R", 3 + i))
        .collect::<Vec<_>>()
        .join(" ");
    objects[2] = format!("<< /Type /Pages /Kids [{kids}] /Count {page_count} >>");
    for (i, slot) in objects.iter_mut().enumerate().take(3 + page_count).skip(3) {
        *slot = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
             /Resources << /Font << /F1 {font_obj} 0 R >> >> /Contents {} 0 R >>",
            first_content + i - 3
        );
    }
    objects[font_obj] =
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into();
    for i in 0..page_count {
        let stream = format!("BT /F1 24 Tf 72 700 Td (Perf test page {} of {page_count}) Tj ET", i + 1);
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

#[test]
fn cold_open_and_first_render_under_budget() {
    let dir = std::env::temp_dir().join(format!("hearthside-perf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let pdf = dir.join("perf-300.pdf");
    generate_pdf(&pdf, 300);

    let state = EngineState::with_store(
        Store::open_at(dir.join("perf.db")).expect("temp store"),
    );

    let t0 = Instant::now();
    let info = state
        .open(Some(pdf.to_string_lossy().into_owned()), None)
        .expect("open 300-page pdf");
    let t_open = t0.elapsed();
    let t1 = Instant::now();
    let png = state.render_page_png(0, 1.5).expect("render first page");
    let t_render = t1.elapsed();
    let elapsed = t0.elapsed();

    assert_eq!(info.page_count, 300);
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    eprintln!("cold open + first render of 300-page PDF: {elapsed:?} (open {t_open:?}, render {t_render:?})");
    assert!(
        elapsed.as_millis() < 500,
        "MVP criterion 1 exceeded: {elapsed:?} >= 500ms"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
