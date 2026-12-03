//! Phase 9 (print production) and Phase 11.C (render fixes) tests.
//!
//! Covers PostScript output (DSC structure, end-to-end from a PDF, optional
//! Ghostscript validation), high-DPI target sizes, print marks and bleed
//! geometry, CMYK conversion and separation, and the renderer fixes that
//! changed image handling (inline images, compressed image XObjects, decode
//! placeholders, PNG output, device colour conversion).

use lopdf::{Dictionary, Document, Object, Stream as LoStream};
use tpt_pdf_core::PdfDocument;
use tpt_pdf_render::{
    bleed_extended_pixel_size,
    color::ColorManager,
    executor::{Matrix, Path, PathSegment},
    print::{page_device_matrix, px_size},
    Bitmap, BitmapRenderTarget, ColorSpace, HighDpiRenderTarget, PageRenderer, PaintOptions,
    PostScriptWriter, PrintMarks, PxRect, RasterFormat, RenderTarget, DRAFT_DPI, PREMIUM_DPI,
    PRESS_DPI, SCREEN_DPI,
};
use tpt_pdf_render::{rgb_to_cmyk, separate_cmyk, CmykChannel, Color};

// ------------------------------------------------------------------ helpers

/// Builds a one-page PDF (100 x 60 pt) with the given content stream and
/// image XObjects registered under the given resource names.
fn build_pdf(content: &[u8], xobjects: Vec<(&str, LoStream)>) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(LoStream::new(Dictionary::new(), content.to_vec()));

    let mut resources = Dictionary::new();
    if !xobjects.is_empty() {
        let mut xo = Dictionary::new();
        for (name, stream) in xobjects {
            let id = doc.add_object(stream);
            xo.set(name, Object::Reference(id));
        }
        resources.set("XObject", Object::Dictionary(xo));
    }

    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(pages_id));
    page.set(
        "MediaBox",
        Object::Array(vec![0.into(), 0.into(), 100.into(), 60.into()]),
    );
    page.set("Contents", Object::Reference(content_id));
    page.set("Resources", Object::Dictionary(resources));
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

/// A 2 x 2 RGB image: red, green on top; blue, white below.
fn rgb_2x2_image(filter: Option<&[u8]>, data: Vec<u8>) -> LoStream {
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"XObject".to_vec()));
    dict.set("Subtype", Object::Name(b"Image".to_vec()));
    dict.set("Width", Object::Integer(2));
    dict.set("Height", Object::Integer(2));
    dict.set("BitsPerComponent", Object::Integer(8));
    dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    let mut stream = LoStream::new(dict, data);
    if let Some(f) = filter {
        stream.dict.set("Filter", Object::Name(f.to_vec()));
    }
    stream
}

const RGB_2X2: [u8; 12] = [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];

fn render(bytes: &[u8]) -> Bitmap {
    let doc = PdfDocument::load(bytes).expect("load fixture pdf");
    let page = doc.get_page(1).expect("page 1");
    PageRenderer::new()
        .render_to_bitmap(&doc, &page, 72.0)
        .expect("render page")
}

fn px(bitmap: &Bitmap, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * bitmap.width + x) * 4) as usize;
    [
        bitmap.data[idx],
        bitmap.data[idx + 1],
        bitmap.data[idx + 2],
        bitmap.data[idx + 3],
    ]
}

fn assert_near(actual: [u8; 4], expected: [u8; 3], what: &str) {
    for c in 0..3 {
        assert!(
            (actual[c] as i32 - expected[c] as i32).abs() <= 3,
            "{what}: got {actual:?}, expected {expected:?}"
        );
    }
}

fn ps_for_pdf(bytes: &[u8]) -> String {
    let doc = PdfDocument::load(bytes).expect("load fixture pdf");
    let page = doc.get_page(1).expect("page 1");
    let mut out = Vec::new();
    PageRenderer::new()
        .render_to_postscript(&doc, &page, &mut out)
        .expect("render to postscript");
    String::from_utf8(out).expect("postscript is ascii")
}

// --------------------------------------------------------- PostScript output

#[test]
fn ps_dsc_header_and_trailer() {
    let ps = PostScriptWriter::new(Vec::new(), 100.0, 60.0)
        .unwrap()
        .finish()
        .unwrap();
    let text = String::from_utf8(ps).unwrap();
    assert!(text.starts_with("%!PS-Adobe-3.0\n"), "{text}");
    assert!(text.contains("%%BoundingBox: 0 0 100 60\n"), "{text}");
    assert!(text.contains("%%EndComments\n"));
    assert!(text.contains("%%BeginProlog") && text.contains("%%EndProlog"));
    assert!(text.contains("%%Page: 1 1\n"));
    assert!(text.contains("showpage\n"));
    assert!(text.trim_end().ends_with("%%EOF"), "{text}");
}

#[test]
fn ps_bounding_box_rounds_fractional_page_up() {
    let ps = PostScriptWriter::new(Vec::new(), 612.2, 792.0)
        .unwrap()
        .finish()
        .unwrap();
    let text = String::from_utf8(ps).unwrap();
    assert!(text.contains("%%BoundingBox: 0 0 613 792\n"), "{text}");
}

#[test]
fn ps_writer_paths_clips_and_balanced_state() {
    let mut w = PostScriptWriter::new(Vec::new(), 100.0, 60.0).unwrap();
    let square = Path {
        segments: vec![
            PathSegment::MoveTo(10.0, 10.0),
            PathSegment::LineTo(40.0, 10.0),
            PathSegment::CubicTo(40.0, 20.0, 30.0, 30.0, 20.0, 30.0),
            PathSegment::Close,
        ],
    };
    let opts = PaintOptions {
        even_odd: true,
        ..PaintOptions::default()
    };
    w.push_clip(&square, true, PaintOptions::default());
    assert_eq!(w.clip_depth(), 1);
    w.fill_path(&square, Color::rgb(1.0, 0.0, 0.0), opts);
    w.stroke_path(
        &square,
        Color::gray(0.0),
        2.0,
        tiny_skia::LineCap::Round,
        tiny_skia::LineJoin::Bevel,
        4.0,
        PaintOptions::default(),
    );
    w.pop_clip();
    assert_eq!(w.clip_depth(), 0);
    let text = String::from_utf8(w.finish().unwrap()).unwrap();
    assert!(text.contains("10 10 moveto"));
    assert!(text.contains("40 10 lineto"));
    assert!(text.contains("curveto"));
    assert!(text.contains("closepath"));
    assert!(text.contains("eoclip"));
    assert!(text.contains("eofill"));
    assert!(text.contains("1 0 0 setrgbcolor"));
    assert!(text.contains("2 setlinewidth 1 setlinecap 2 setlinejoin"));
    assert!(text.contains("stroke"));
    let gsaves = text.matches("gsave").count();
    let grestores = text.matches("grestore").count();
    assert_eq!(gsaves, grestores, "unbalanced gsave/grestore:\n{text}");
}

#[test]
fn ps_finish_closes_clips_left_open() {
    let mut w = PostScriptWriter::new(Vec::new(), 10.0, 10.0).unwrap();
    let sq = Path {
        segments: vec![
            PathSegment::MoveTo(0.0, 0.0),
            PathSegment::LineTo(5.0, 0.0),
            PathSegment::Close,
        ],
    };
    w.push_clip(&sq, false, PaintOptions::default());
    let text = String::from_utf8(w.finish().unwrap()).unwrap();
    assert_eq!(
        text.matches("gsave").count(),
        text.matches("grestore").count()
    );
}

#[test]
fn ps_end_to_end_from_fixture_pdf() {
    let content = b"1 0 0 rg 10 10 30 20 re f \
        0 0 1 RG 4 w 5 5 m 95 55 l S \
        0.5 g 60 10 m 90 10 l 90 30 l h f \
        q 20 0 0 20 60 30 cm /Im1 Do Q";
    let pdf = build_pdf(
        content,
        vec![("Im1", rgb_2x2_image(None, RGB_2X2.to_vec()))],
    );
    let ps = ps_for_pdf(&pdf);
    assert!(ps.starts_with("%!PS-Adobe-3.0"));
    assert!(ps.contains("%%BoundingBox: 0 0 100 60"));
    assert!(ps.contains("setrgbcolor"), "no colour set:\n{ps}");
    assert!(ps.contains("fill") && ps.contains("stroke"));
    assert!(ps.contains("colorimage"), "image not emitted");
    // Red top-left sample, hex encoded.
    assert!(ps.contains("ff0000"), "image samples missing");
    assert!(ps.trim_end().ends_with("%%EOF"));
}

#[test]
fn ps_passes_ghostscript_when_available() {
    let content = b"1 0 0 rg 10 10 30 20 re f 0 0 1 RG 3 w 5 5 m 95 55 l S";
    let pdf = build_pdf(content, vec![]);
    let ps = ps_for_pdf(&pdf);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.ps");
    std::fs::write(&path, &ps).unwrap();
    let candidates = ["gs", "gswin64c", "gswin32c"];
    let Some(gs) = candidates.iter().find(|c| {
        std::process::Command::new(c)
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }) else {
        eprintln!("skipping: Ghostscript not found on PATH");
        return;
    };
    let output = std::process::Command::new(gs)
        .args(["-q", "-dNOPAUSE", "-dBATCH", "-dSAFER", "-sDEVICE=nullpage"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "ghostscript rejected the output: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

// --------------------------------------------------------- high-DPI targets

#[test]
fn high_dpi_presets_have_expected_resolutions() {
    assert_eq!(DRAFT_DPI, 72.0);
    assert_eq!(SCREEN_DPI, 150.0);
    assert_eq!(PRESS_DPI, 300.0);
    assert_eq!(PREMIUM_DPI, 600.0);
}

#[test]
fn high_dpi_presets_scale_pixel_dimensions() {
    // US Letter in points.
    let (w, h) = (612.0, 792.0);
    let draft = HighDpiRenderTarget::draft(w, h).unwrap();
    assert_eq!((draft.width(), draft.height()), (612, 792));
    let screen = HighDpiRenderTarget::screen(w, h).unwrap();
    assert_eq!((screen.width(), screen.height()), (1275, 1650));
    let press = HighDpiRenderTarget::press(w, h).unwrap();
    assert_eq!((press.width(), press.height()), (2550, 3300));
    assert_eq!(press.dpi(), 300.0);
    assert!((press.scale() - 300.0 / 72.0).abs() < 1e-12);
    let premium = HighDpiRenderTarget::premium(w, h).unwrap();
    assert_eq!((premium.width(), premium.height()), (5100, 6600));
}

#[test]
fn high_dpi_target_paints_through_to_bitmap() {
    let mut target = HighDpiRenderTarget::press(100.0, 50.0).unwrap();
    // Device-space square (pixels), so it covers the top-left 50 x 50 px.
    let sq = Path {
        segments: vec![
            PathSegment::MoveTo(0.0, 0.0),
            PathSegment::LineTo(50.0, 0.0),
            PathSegment::LineTo(50.0, 50.0),
            PathSegment::LineTo(0.0, 50.0),
            PathSegment::Close,
        ],
    };
    target.fill_path(&sq, Color::BLACK, PaintOptions::default());
    let bitmap = target.into_bitmap();
    assert_eq!((bitmap.width, bitmap.height), (417, 209));
    assert_eq!(px(&bitmap, 25, 25)[0], 0);
    assert_eq!(px(&bitmap, 100, 100)[0], 255);
}

// ----------------------------------------------------------- print marks

#[test]
fn print_marks_defaults_and_none() {
    let d = PrintMarks::default();
    assert!(d.crop && d.bleed && d.registration);
    assert_eq!(d.offset_pt, 9.0);
    assert_eq!(d.length_pt, 18.0);
    assert_eq!(d.margin_pt(), 27.0);

    let n = PrintMarks::none();
    assert!(!n.crop && !n.bleed && !n.registration);
    assert_eq!(n.margin_pt(), 0.0);
}

#[test]
fn crop_marks_paint_outside_trim_only() {
    // 72 dpi so 1 pt == 1 px. Trim box at (50,50) 100 x 100.
    let mut target = BitmapRenderTarget::new(200, 200, 72.0).unwrap();
    let trim = PxRect {
        x: 50.0,
        y: 50.0,
        width: 100.0,
        height: 100.0,
    };
    let marks = PrintMarks {
        bleed: false,
        registration: false,
        ..PrintMarks::default()
    };
    marks.paint(&mut target, trim, 0.0, 72.0);
    let bitmap = target.into_bitmap();
    // Horizontal crop mark at the top-left corner runs from x = 23 to 41 at y = 50.
    assert!(px(&bitmap, 32, 50)[0] < 128, "crop mark not painted");
    // Vertical mark above the top-left corner: x = 50, y from 23 to 41.
    assert!(
        px(&bitmap, 50, 32)[0] < 128,
        "vertical crop mark not painted"
    );
    // Trim interior stays white.
    assert_eq!(px(&bitmap, 100, 100), [255, 255, 255, 255]);
}

#[test]
fn print_marks_none_paints_nothing() {
    let mut target = BitmapRenderTarget::new(200, 200, 72.0).unwrap();
    let trim = PxRect {
        x: 50.0,
        y: 50.0,
        width: 100.0,
        height: 100.0,
    };
    PrintMarks::none().paint(&mut target, trim, 10.0, 72.0);
    let bitmap = target.into_bitmap();
    assert!(bitmap
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| *p == [255, 255, 255, 255]));
}

#[test]
fn registration_marks_paint_circle_and_crosshair() {
    let mut target = BitmapRenderTarget::new(200, 200, 72.0).unwrap();
    let trim = PxRect {
        x: 50.0,
        y: 50.0,
        width: 100.0,
        height: 100.0,
    };
    let marks = PrintMarks {
        crop: false,
        bleed: false,
        ..PrintMarks::default()
    };
    marks.paint(&mut target, trim, 0.0, 72.0);
    let bitmap = target.into_bitmap();
    // Top registration mark centre: x = 100, y = 50 - 9 - 9 = 32.
    assert!(
        px(&bitmap, 100, 32)[0] < 200,
        "registration mark centre not painted"
    );
}

#[test]
fn bleed_extended_pixel_size_math() {
    // 100 x 50 pt trim with 3 pt bleed, at 72 dpi: 106 x 56 px.
    assert_eq!(bleed_extended_pixel_size(100.0, 50.0, 3.0, 72.0), (106, 56));
    // Zero bleed is just the trim box.
    assert_eq!(bleed_extended_pixel_size(100.0, 50.0, 0.0, 72.0), (100, 50));
    // US Letter with 9 pt bleed at 300 dpi: (612 + 18) * 300 / 72 = 2625 and
    // (792 + 18) * 300 / 72 = 3375.
    assert_eq!(
        bleed_extended_pixel_size(612.0, 792.0, 9.0, 300.0),
        (2625, 3375)
    );
    assert_eq!(px_size(612.0, 792.0, 300.0), (2550, 3300));
}

#[test]
fn sheet_size_includes_bleed_and_marks() {
    // 100 pt trim, 3 pt bleed, default marks (27 pt margin each side), 72 dpi.
    let marks = PrintMarks::default();
    assert_eq!(marks.sheet_pixel_size(100.0, 50.0, 3.0, 72.0), (160, 110));
    assert_eq!(
        PrintMarks::none().sheet_pixel_size(100.0, 50.0, 0.0, 72.0),
        (100, 50)
    );
}

#[test]
fn page_device_matrix_flips_y() {
    let m: Matrix = page_device_matrix(0.0, 60.0, 1.0);
    assert_eq!(m.apply(0.0, 60.0), (0.0, 0.0));
    assert_eq!(m.apply(0.0, 0.0), (0.0, 60.0));
}

// ------------------------------------------------------------------ CMYK

#[test]
fn rgb_to_cmyk_red_black_white() {
    let red = rgb_to_cmyk(1.0, 0.0, 0.0);
    assert_eq!(red, [0.0, 1.0, 1.0, 0.0]);
    let black = rgb_to_cmyk(0.0, 0.0, 0.0);
    assert_eq!(black, [0.0, 0.0, 0.0, 1.0]);
    let white = rgb_to_cmyk(1.0, 1.0, 1.0);
    assert_eq!(white, [0.0, 0.0, 0.0, 0.0]);
    let grey = rgb_to_cmyk(0.5, 0.5, 0.5);
    assert!((grey[3] - 0.5).abs() < 1e-12);
    assert!(grey[0].abs() < 1e-12);
}

#[test]
fn cmyk_channel_order() {
    assert_eq!(
        CmykChannel::all(),
        [
            CmykChannel::Cyan,
            CmykChannel::Magenta,
            CmykChannel::Yellow,
            CmykChannel::Black
        ]
    );
}

#[test]
fn separate_cmyk_plates_for_red_black_white_transparent() {
    let bitmap = Bitmap {
        width: 4,
        height: 1,
        data: vec![
            255, 0, 0, 255, // red
            0, 0, 0, 255, // black
            255, 255, 255, 255, // white
            0, 0, 0, 0, // fully transparent: composites to white, no ink
        ],
    };
    let plates = separate_cmyk(&bitmap);
    let by = |c: CmykChannel| plates.iter().find(|p| p.channel == c).unwrap();
    assert_eq!(by(CmykChannel::Cyan).data, vec![0, 0, 0, 0]);
    assert_eq!(by(CmykChannel::Magenta).data, vec![255, 0, 0, 0]);
    assert_eq!(by(CmykChannel::Yellow).data, vec![255, 0, 0, 0]);
    assert_eq!(by(CmykChannel::Black).data, vec![0, 255, 0, 0]);
    for p in &plates {
        assert_eq!((p.width, p.height), (4, 1));
    }
}

#[test]
fn separate_cmyk_blends_semitransparent_black_to_white() {
    // Black at 50% alpha is mid-grey over white, so about half K ink.
    let bitmap = Bitmap {
        width: 1,
        height: 1,
        data: vec![0, 0, 0, 128],
    };
    let plates = separate_cmyk(&bitmap);
    let k = plates[3].data[0] as i32;
    assert!((k - 127).abs() <= 2, "K ink was {k}");
    assert_eq!(plates[0].data[0], 0);
}

// ------------------------------------------------------------ colour conversion

#[test]
fn convert_color_device_spaces() {
    let cm = ColorManager::default();
    let cmyk = cm
        .convert_color(
            &[1.0, 0.0, 0.0],
            ColorSpace::DeviceRGB,
            ColorSpace::DeviceCMYK,
        )
        .unwrap();
    assert_eq!(cmyk, vec![0.0, 1.0, 1.0, 0.0]);
    let rgb = cm
        .convert_color(
            &[0.0, 0.0, 0.0, 1.0],
            ColorSpace::DeviceCMYK,
            ColorSpace::DeviceRGB,
        )
        .unwrap();
    assert_eq!(rgb, vec![0.0, 0.0, 0.0]);
    let gray = cm
        .convert_color(
            &[1.0, 0.0, 0.0],
            ColorSpace::DeviceRGB,
            ColorSpace::DeviceGray,
        )
        .unwrap();
    assert!((gray[0] - 0.299).abs() < 1e-9);
    let back = cm
        .convert_color(&[0.25], ColorSpace::DeviceGray, ColorSpace::DeviceRGB)
        .unwrap();
    assert_eq!(back, vec![0.25, 0.25, 0.25]);
}

#[test]
fn convert_color_rejects_icc_and_special_spaces() {
    let cm = ColorManager::default();
    assert!(cm
        .convert_color(
            &[0.1, 0.2, 0.3],
            ColorSpace::ICCBased,
            ColorSpace::DeviceRGB
        )
        .is_err());
    assert!(cm
        .convert_color(&[0.5], ColorSpace::Separation, ColorSpace::DeviceGray)
        .is_err());
}

// --------------------------------------------------------- render fixes

#[test]
fn inline_image_is_drawn() {
    let mut content = b"q 20 0 0 20 10 10 cm BI /W 2 /H 2 /BPC 8 /CS /RGB ID ".to_vec();
    content.extend_from_slice(&RGB_2X2);
    content.extend_from_slice(b"\nEI Q");
    let bitmap = render(&build_pdf(&content, vec![]));
    // Image occupies device x 10..30, y 30..50; top-left sample is red.
    assert_near(px(&bitmap, 12, 32), [255, 0, 0], "top-left");
    assert_near(px(&bitmap, 27, 32), [0, 255, 0], "top-right");
    assert_near(px(&bitmap, 12, 47), [0, 0, 255], "bottom-left");
    assert_near(px(&bitmap, 27, 47), [255, 255, 255], "bottom-right");
}

#[test]
fn inline_image_ascii_hex_filter_is_drawn() {
    let mut content = b"q 20 0 0 20 10 10 cm BI /W 2 /H 2 /BPC 8 /CS /RGB /F /AHx ID ".to_vec();
    content.extend_from_slice(b"ff0000 00ff00 0000ff ffffff>");
    content.extend_from_slice(b"\nEI Q");
    let bitmap = render(&build_pdf(&content, vec![]));
    assert_near(px(&bitmap, 12, 32), [255, 0, 0], "top-left");
    assert_near(px(&bitmap, 12, 47), [0, 0, 255], "bottom-left");
}

#[test]
fn text_around_inline_image_still_renders() {
    let mut content = b"1 0 0 rg 0 0 100 10 re f BI /W 1 /H 1 /BPC 8 /CS /G ID ".to_vec();
    content.push(0x80);
    content.extend_from_slice(b"\nEI 0 0 1 rg 0 50 100 10 re f");
    let bitmap = render(&build_pdf(&content, vec![]));
    // Red bar along the bottom (device y 50..60), blue bar at top (y 0..10).
    assert_near(px(&bitmap, 50, 55), [255, 0, 0], "bottom bar");
    assert_near(px(&bitmap, 50, 5), [0, 0, 255], "top bar");
}

#[test]
fn flate_compressed_image_xobject_is_decoded() {
    // Large and uniform so that Flate actually shrinks it (lopdf keeps the
    // uncompressed form when compression does not help). Left half red,
    // right half white.
    let (w, h) = (40usize, 40usize);
    let mut raw = Vec::with_capacity(w * h * 3);
    for _y in 0..h {
        for x in 0..w {
            raw.extend_from_slice(if x < w / 2 {
                &[255, 0, 0]
            } else {
                &[255, 255, 255]
            });
        }
    }
    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"XObject".to_vec()));
    dict.set("Subtype", Object::Name(b"Image".to_vec()));
    dict.set("Width", Object::Integer(w as i64));
    dict.set("Height", Object::Integer(h as i64));
    dict.set("BitsPerComponent", Object::Integer(8));
    dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    let mut stream = LoStream::new(dict, raw);
    stream.compress().expect("compress image");
    assert!(
        stream.dict.get(b"Filter").is_ok(),
        "test image did not compress; pick a more compressible pattern"
    );
    let content = b"q 20 0 0 20 60 30 cm /Im1 Do Q";
    let bitmap = render(&build_pdf(content, vec![("Im1", stream)]));
    assert_near(px(&bitmap, 63, 13), [255, 0, 0], "decoded left half");
    assert_near(px(&bitmap, 77, 27), [255, 255, 255], "decoded right half");
}

#[test]
fn undecodable_image_draws_grey_placeholder_and_warning() {
    let bad = rgb_2x2_image(Some(b"DCTDecode"), b"not a jpeg".to_vec());
    let content = b"q 20 0 0 20 60 30 cm /Im1 Do Q";
    let pdf = build_pdf(content, vec![("Im1", bad)]);
    let doc = PdfDocument::load(&pdf).unwrap();
    let page = doc.get_page(1).unwrap();
    let (bitmap, warnings) = PageRenderer::new()
        .render_to_bitmap_with_warnings(&doc, &page, 72.0)
        .unwrap();
    assert!(!warnings.is_empty(), "decode failure must be reported");
    assert!(warnings[0].contains("image not drawn"), "{warnings:?}");
    // Placeholder is mid-grey (0.75 -> 191), not white.
    assert_near(px(&bitmap, 70, 20), [191, 191, 191], "placeholder");
}

#[test]
fn render_to_png_has_signature_and_size() {
    let pdf = build_pdf(b"0 0 1 rg 0 0 100 60 re f", vec![]);
    let doc = PdfDocument::load(&pdf).unwrap();
    let page = doc.get_page(1).unwrap();
    let bytes = PageRenderer::new()
        .render_to_image(&doc, &page, 72.0, RasterFormat::Png)
        .unwrap();
    assert_eq!(&bytes[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
    let decoded = image::load_from_memory(&bytes).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (100, 60));
}

#[test]
fn render_to_jpeg_still_works() {
    let pdf = build_pdf(b"0 0 1 rg 0 0 100 60 re f", vec![]);
    let doc = PdfDocument::load(&pdf).unwrap();
    let page = doc.get_page(1).unwrap();
    let bytes = PageRenderer::new()
        .render_to_image(&doc, &page, 72.0, RasterFormat::Jpeg { quality: 90 })
        .unwrap();
    assert_eq!(&bytes[..2], &[0xFF, 0xD8]);
}

#[test]
fn raw_bitmap_target_fills_rectangle_without_scale_surprises() {
    // Sanity check that the shared device-matrix path maps points to pixels.
    let mut target = BitmapRenderTarget::new(200, 120, 144.0).unwrap();
    let ctm = page_device_matrix(0.0, 60.0, 2.0);
    let mut path = Path::default();
    let (x0, y0) = ctm.apply(0.0, 0.0);
    let (x1, y1) = ctm.apply(10.0, 10.0);
    path.segments = vec![
        PathSegment::MoveTo(x0 as f32, y0 as f32),
        PathSegment::LineTo(x1 as f32, y0 as f32),
        PathSegment::LineTo(x1 as f32, y1 as f32),
        PathSegment::LineTo(x0 as f32, y1 as f32),
        PathSegment::Close,
    ];
    target.fill_path(&path, Color::BLACK, PaintOptions::default());
    let bitmap = target.into_bitmap();
    // Points (0..10, 50..60) at 2 px/pt -> pixels x 0..20, y 100..120.
    assert_eq!(px(&bitmap, 5, 110)[0], 0);
    assert_eq!(px(&bitmap, 50, 110)[0], 255);
}

#[test]
fn non_ascii_text_bytes_do_not_fail_the_page() {
    // Raw 0xE9 inside a text string used to make the whole page fail to parse.
    let mut content = b"BT /F1 12 Tf 10 10 Td (caf".to_vec();
    content.push(0xE9);
    content.extend_from_slice(b") Tj ET 0 0 1 rg 0 50 100 10 re f");
    let bitmap = render(&build_pdf(&content, vec![]));
    assert_near(px(&bitmap, 50, 5), [0, 0, 255], "bar drawn after text");
}
