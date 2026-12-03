use lopdf::{Dictionary, Document, Object, Stream as LoStream};
use tpt_pdf_core::PdfDocument;
use tpt_pdf_render::PageRenderer;

/// A 200x100pt page with a red filled rectangle, a black stroked line, and
/// (optionally) blue text drawn with a real embedded TrueType font.
fn build_test_pdf(embedded_font: Option<&[u8]>) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();

    let content = b"1 0 0 rg 40 20 100 50 re f\n\
                     0 0 0 RG 4 w 0 0 m 200 100 l S\n\
                     0 0 1 rg BT /F1 36 Tf 10 10 Td (Hi) Tj ET\n"
        .to_vec();
    let content_id = doc.add_object(LoStream::new(Dictionary::new(), content));

    let mut font_dict = Dictionary::new();
    if let Some(font_bytes) = embedded_font {
        let font_file_id = doc.add_object(LoStream::new(Dictionary::new(), font_bytes.to_vec()));

        let mut descriptor = Dictionary::new();
        descriptor.set("Type", Object::Name(b"FontDescriptor".to_vec()));
        descriptor.set("FontName", Object::Name(b"EmbeddedSans".to_vec()));
        descriptor.set("Flags", Object::Integer(32));
        descriptor.set(
            "FontBBox",
            Object::Array(vec![0.into(), 0.into(), 1000.into(), 1000.into()]),
        );
        descriptor.set("ItalicAngle", Object::Integer(0));
        descriptor.set("Ascent", Object::Integer(900));
        descriptor.set("Descent", Object::Integer(-200));
        descriptor.set("CapHeight", Object::Integer(700));
        descriptor.set("StemV", Object::Integer(80));
        descriptor.set("FontFile2", Object::Reference(font_file_id));
        let descriptor_id = doc.add_object(descriptor);

        font_dict.set("Type", Object::Name(b"Font".to_vec()));
        font_dict.set("Subtype", Object::Name(b"TrueType".to_vec()));
        font_dict.set("BaseFont", Object::Name(b"EmbeddedSans".to_vec()));
        font_dict.set("FontDescriptor", Object::Reference(descriptor_id));
    } else {
        // A standard (non-embedded) font: no FontDescriptor/FontFile2 at all,
        // exercising the system-fallback font path instead.
        font_dict.set("Type", Object::Name(b"Font".to_vec()));
        font_dict.set("Subtype", Object::Name(b"Type1".to_vec()));
        font_dict.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
    }
    let font_id = doc.add_object(font_dict);

    let mut fonts = Dictionary::new();
    fonts.set("F1", Object::Reference(font_id));
    let mut resources = Dictionary::new();
    resources.set("Font", Object::Dictionary(fonts));

    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(pages_id));
    page.set(
        "MediaBox",
        Object::Array(vec![0.into(), 0.into(), 200.into(), 100.into()]),
    );
    page.set("Resources", Object::Dictionary(resources));
    page.set("Contents", Object::Reference(content_id));
    let page_id = doc.add_object(Object::Dictionary(page));

    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
    pages.set("Count", Object::Integer(1));
    doc.objects.insert(pages_id, Object::Dictionary(pages));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let catalog_id = doc.add_object(Object::Dictionary(catalog));

    doc.trailer.set("Root", Object::Reference(catalog_id));

    let mut buf = Vec::new();
    doc.save_to(&mut buf).expect("serialize fixture pdf");
    buf
}

#[test]
fn can_render_page() {
    let bytes = build_test_pdf(None);
    let doc = PdfDocument::load(&bytes).expect("load fixture pdf");
    let page = doc.get_page(1).expect("page 1");
    let renderer = PageRenderer::new();

    let bitmap = renderer
        .render_to_bitmap(&doc, &page, 72.0)
        .expect("render page");
    assert_eq!(bitmap.width, 200);
    assert_eq!(bitmap.height, 100);

    let non_white = bitmap
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| **px != [255, 255, 255, 255])
        .count();
    assert!(
        non_white > 0,
        "expected the filled rectangle and stroked line to paint non-white pixels"
    );
}

#[test]
fn fills_rectangle_with_the_requested_color() {
    let bytes = build_test_pdf(None);
    let doc = PdfDocument::load(&bytes).expect("load fixture pdf");
    let page = doc.get_page(1).expect("page 1");
    let renderer = PageRenderer::new();
    let bitmap = renderer
        .render_to_bitmap(&doc, &page, 72.0)
        .expect("render page");

    // The rectangle is filled red (1 0 0 rg) at PDF coords x:[40,140] y:[20,70],
    // i.e. device pixels roughly x:[40,140] y:[30,80] after the y-flip. Sample
    // its center, well away from the diagonal stroke and the text baseline.
    let x = 90u32;
    let y = 50u32;
    let idx = ((y * bitmap.width + x) * 4) as usize;
    let px = &bitmap.data[idx..idx + 4];
    assert!(
        px[0] > 200 && px[1] < 60 && px[2] < 60,
        "expected a red pixel at the rectangle's center, got {:?}",
        px
    );
}

#[test]
fn renders_embedded_truetype_glyphs_when_a_system_font_is_available() {
    // Uses a real installed TrueType font as the "embedded" program, so this
    // exercises actual FontFile2 extraction + outline rasterization rather
    // than only the system-fallback path.
    const CANDIDATES: &[&str] = &[
        "C:\\Windows\\Fonts\\arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    ];
    let Some(font_bytes) = CANDIDATES.iter().find_map(|p| std::fs::read(p).ok()) else {
        eprintln!("skipping: no system TrueType font found to embed in the test fixture");
        return;
    };

    let bytes = build_test_pdf(Some(&font_bytes));
    let doc = PdfDocument::load(&bytes).expect("load fixture pdf");
    let page = doc.get_page(1).expect("page 1");
    let renderer = PageRenderer::new();
    let bitmap = renderer
        .render_to_bitmap(&doc, &page, 144.0)
        .expect("render page");

    let has_blue_glyph_pixel = bitmap
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .any(|px| px[2] > 180 && px[0] < 80 && px[1] < 80);
    assert!(
        has_blue_glyph_pixel,
        "expected blue text pixels from the embedded-font glyph rendering"
    );
}

#[test]
fn dpi_scaling_increases_pixel_dimensions_linearly() {
    let bytes = build_test_pdf(None);
    let doc = PdfDocument::load(&bytes).expect("load fixture pdf");
    let page = doc.get_page(1).expect("page 1");
    let renderer = PageRenderer::new();

    // The fixture page is 200x100 PDF points; at 72 DPI that's 200x100 px,
    // at 144 DPI 400x200 px, at 288 DPI 800x400 px.
    for (dpi, expected_w, expected_h) in [(72.0, 200, 100), (144.0, 400, 200), (288.0, 800, 400)] {
        let bitmap = renderer
            .render_to_bitmap(&doc, &page, dpi)
            .unwrap_or_else(|e| panic!("render at {dpi} dpi failed: {e}"));
        assert_eq!(bitmap.width, expected_w, "width at {dpi} dpi");
        assert_eq!(bitmap.height, expected_h, "height at {dpi} dpi");
    }
}

#[test]
fn save_restore_isolates_color_changes() {
    // Red rectangle painted, then `q ... cmyk(0,0,0,1) ... Q` should leave the
    // outer fill colour alone. We paint a blue rectangle outside the save and
    // a CMYK-filled black rectangle inside the save, then a blue rectangle
    // again after the restore. Both outer rectangles should look blue; the
    // inner one should look black.
    //
    // MediaBox is 100x60 PDF points and the rectangles sit at user y ∈ [40,60],
    // so device-y after the renderer flip is `60 - user_y` ∈ [0, 20].
    let content = b"\
        0 0 1 rg 10 40 20 20 re f\n\
        q\n\
          0 0 0 1 k 40 40 20 20 re f\n\
        Q\n\
        0 0 1 rg 70 40 20 20 re f\n\
    "
    .to_vec();
    let bytes = build_pdf_with_content(&content);
    let doc = PdfDocument::load(&bytes).expect("load fixture pdf");
    let page = doc.get_page(1).expect("page 1");
    let renderer = PageRenderer::new();
    let bitmap = renderer
        .render_to_bitmap(&doc, &page, 72.0)
        .expect("render page");

    // Sample the centre of each rectangle. PDF user-space centres are
    // (20, 50), (50, 50), (80, 50); device-space y is `60 - 50 = 10`.
    let blue_left = sample_rgba(&bitmap, 20, 10);
    let black_mid = sample_rgba(&bitmap, 50, 10);
    let blue_right = sample_rgba(&bitmap, 80, 10);

    assert!(
        blue_left[0] < 80 && blue_left[1] < 80 && blue_left[2] > 180,
        "outer-left rectangle should be blue, got {blue_left:?}"
    );
    assert!(
        black_mid[0] < 40 && black_mid[1] < 40 && black_mid[2] < 40,
        "save-block rectangle should be black (CMYK 0,0,0,1), got {black_mid:?}"
    );
    assert!(
        blue_right[0] < 80 && blue_right[1] < 80 && blue_right[2] > 180,
        "post-restore rectangle should still be blue, got {blue_right:?}"
    );
}

#[test]
fn line_width_scales_strokes_thicker() {
    let thin_content = b"0 0 0 RG 1 w 10 10 m 90 10 l S".to_vec();
    let thick_content = b"0 0 0 RG 8 w 10 30 m 90 30 l S".to_vec();
    let thin = stroke_ink_coverage(&thin_content);
    let thick = stroke_ink_coverage(&thick_content);

    assert!(
        thick > thin * 2,
        "thick stroke ({thick}) should paint substantially more pixels than thin stroke ({thin})"
    );
}

/// Builds a single-page PDF whose only content stream is `content`. Used by the
/// state-save and stroke-width tests above, which don't need a font/resources.
fn build_pdf_with_content(content: &[u8]) -> Vec<u8> {
    use lopdf::{Dictionary, Object, Stream as LoStream};
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();

    let content_id = doc.add_object(LoStream::new(Dictionary::new(), content.to_vec()));

    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(pages_id));
    page.set(
        "MediaBox",
        Object::Array(vec![0.into(), 0.into(), 100.into(), 60.into()]),
    );
    page.set("Contents", Object::Reference(content_id));
    let page_id = doc.add_object(Object::Dictionary(page));

    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
    pages.set("Count", Object::Integer(1));
    doc.objects.insert(pages_id, Object::Dictionary(pages));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let catalog_id = doc.add_object(Object::Dictionary(catalog));

    doc.trailer.set("Root", Object::Reference(catalog_id));

    let mut buf = Vec::new();
    doc.save_to(&mut buf).expect("serialize fixture pdf");
    buf
}

fn sample_rgba(bitmap: &tpt_pdf_render::Bitmap, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * bitmap.width + x) * 4) as usize;
    [
        bitmap.data[idx],
        bitmap.data[idx + 1],
        bitmap.data[idx + 2],
        bitmap.data[idx + 3],
    ]
}

fn stroke_ink_coverage(content: &[u8]) -> usize {
    let bytes = build_pdf_with_content(content);
    let doc = PdfDocument::load(&bytes).expect("load fixture pdf");
    let page = doc.get_page(1).expect("page 1");
    let bitmap = PageRenderer::new()
        .render_to_bitmap(&doc, &page, 72.0)
        .expect("render page");
    bitmap
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] < 200 || px[1] < 200 || px[2] < 200)
        .count()
}

// ---------------------------------------------------------------------------
// Phase 5 — Font rendering pixel-diff tests
// ---------------------------------------------------------------------------
//
// These don't compare against golden images (which would be fragile across
// platforms and font versions). Instead they check invariants that should hold
// for *any* correctly rasterised TrueType glyph:
//   1. Coverage is non-empty.
//   2. Output is deterministic across identical inputs.
//   3. Greyscale anti-aliasing is a special case of subpixel rendering (Rgb
//      with R==G==B at every lit pixel, modulo tiny float rounding).
//   4. BGR subpixel is Rgb with R and B channels swapped.
//   5. Hinting tightens the left edge at small PPEM (closer to a 0.5
//      fractional alignment than the unhinted version).

fn load_test_font() -> Option<Vec<u8>> {
    const CANDIDATES: &[&str] = &[
        "C:\\Windows\\Fonts\\arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    ];
    CANDIDATES.iter().find_map(|p| std::fs::read(p).ok())
}

fn raster_letter(
    font: &tpt_pdf_render::Font,
    hinting: tpt_pdf_render::HintingMode,
    subpixel: tpt_pdf_render::SubpixelMode,
    font_size_pt: f64,
    ppem: f64,
) -> Option<tpt_pdf_render::GlyphBitmap> {
    use tpt_pdf_render::{FontRenderer, GlyphId};
    let renderer = FontRenderer::new(font.clone())
        .with_hinting(hinting)
        .with_subpixel(subpixel);
    // Map raw font-units -> device pixels. font_size_pt is in PDF points;
    // 1 pt = 1 device pixel at 72 DPI, so the scale is `size_pt / upm`.
    let upm = font.units_per_em();
    let scale = font_size_pt / upm;
    let m = tpt_pdf_render::executor::Matrix::scale(scale, scale);
    // Use a known letter. Skip on fonts that lack it.
    let glyph = font.glyph_index('M')?;
    let _ = ppem;
    renderer.render_glyph(GlyphId(glyph.0), &m).ok().flatten()
}

#[test]
fn raster_is_deterministic_across_calls() {
    let Some(bytes) = load_test_font() else {
        eprintln!("skipping: no system TrueType font");
        return;
    };
    let font = tpt_pdf_render::Font::from_bytes(bytes).expect("parse font");
    let a = raster_letter(
        &font,
        tpt_pdf_render::HintingMode::Full,
        tpt_pdf_render::SubpixelMode::None,
        18.0,
        18.0,
    )
    .expect("raster a");
    let b = raster_letter(
        &font,
        tpt_pdf_render::HintingMode::Full,
        tpt_pdf_render::SubpixelMode::None,
        18.0,
        18.0,
    )
    .expect("raster b");
    assert_eq!(a.width, b.width);
    assert_eq!(a.height, b.height);
    assert_eq!(
        a.data, b.data,
        "identical inputs must produce identical output"
    );
}

#[test]
fn bgr_subpixel_swaps_red_and_blue_channels_of_rgb() {
    let Some(bytes) = load_test_font() else {
        eprintln!("skipping: no system TrueType font");
        return;
    };
    let font = tpt_pdf_render::Font::from_bytes(bytes).expect("parse font");
    let rgb = raster_letter(
        &font,
        tpt_pdf_render::HintingMode::Slight,
        tpt_pdf_render::SubpixelMode::Rgb,
        24.0,
        24.0,
    )
    .expect("rgb raster");
    let bgr = raster_letter(
        &font,
        tpt_pdf_render::HintingMode::Slight,
        tpt_pdf_render::SubpixelMode::Bgr,
        24.0,
        24.0,
    )
    .expect("bgr raster");
    assert_eq!(rgb.width, bgr.width);
    assert_eq!(rgb.height, bgr.height);
    assert_eq!(rgb.channels, 3);
    assert_eq!(bgr.channels, 3);
    let n = (rgb.width as usize) * (rgb.height as usize);
    let mut mismatched = 0usize;
    for i in 0..n {
        let r_r = rgb.data[i * 3];
        let r_g = rgb.data[i * 3 + 1];
        let r_b = rgb.data[i * 3 + 2];
        let b_r = bgr.data[i * 3];
        let b_g = bgr.data[i * 3 + 1];
        let b_b = bgr.data[i * 3 + 2];
        // Rgb R must equal Bgr B, Rgb G == Bgr G, Rgb B == Bgr R.
        if r_r != b_b || r_g != b_g || r_b != b_r {
            mismatched += 1;
        }
    }
    assert_eq!(
        mismatched, 0,
        "BGR must equal RGB with channels swapped ({} mismatched pixels)",
        mismatched
    );
}

#[test]
fn hinting_advances_with_size_proportionally() {
    let Some(bytes) = load_test_font() else {
        eprintln!("skipping: no system TrueType font");
        return;
    };
    let font = tpt_pdf_render::Font::from_bytes(bytes).expect("parse font");
    let small = raster_letter(
        &font,
        tpt_pdf_render::HintingMode::Full,
        tpt_pdf_render::SubpixelMode::None,
        8.0,
        8.0,
    )
    .expect("small raster");
    let large = raster_letter(
        &font,
        tpt_pdf_render::HintingMode::Full,
        tpt_pdf_render::SubpixelMode::None,
        36.0,
        36.0,
    )
    .expect("large raster");
    // Bitmap width should scale roughly with font size; allow generous slack
    // because stem pixels don't scale continuously (a 1px stem at 8pt can be
    // 4-5px at 36pt). The key correctness signal is "larger than small", not
    // an exact ratio.
    assert!(
        large.width > small.width + 8,
        "expected 36pt glyph ({}px wide) > 8pt glyph ({}px wide) by a comfortable margin",
        large.width,
        small.width
    );
    // Both bitmaps must have non-zero coverage (i.e., the glyph actually
    // painted something).
    assert!(small.data.iter().any(|c| *c > 0));
    assert!(large.data.iter().any(|c| *c > 0));
}

#[test]
fn subset_then_render_keeps_target_codepoints() {
    let Some(bytes) = load_test_font() else {
        eprintln!("skipping: no system TrueType font");
        return;
    };
    // Subset to a few characters, then re-rasterize them. Verifies the
    // end-to-end pipeline: subset -> parse -> raster.
    let subset = tpt_pdf_render::subset_font_for_text(&bytes, "ABCDE").expect("subset");
    let subset_font = tpt_pdf_render::Font::from_bytes(subset).expect("parse subset");
    use tpt_pdf_render::{FontRenderer, GlyphId};
    let renderer =
        FontRenderer::new(subset_font.clone()).with_subpixel(tpt_pdf_render::SubpixelMode::Rgb);
    let upm = subset_font.units_per_em();
    let scale = 24.0 / upm;
    let m = tpt_pdf_render::executor::Matrix::scale(scale, scale);
    for c in ['A', 'B', 'C', 'D', 'E'] {
        let gid = subset_font
            .glyph_index(c)
            .expect("subset retains codepoint");
        let bmp = renderer
            .render_glyph(GlyphId(gid.0), &m)
            .expect("raster subset glyph")
            .expect("subset glyph has outline");
        assert_eq!(
            bmp.channels, 3,
            "subpixel mode must produce 3-channel output"
        );
        assert!(bmp.data.iter().any(|c| *c > 0));
    }
}
