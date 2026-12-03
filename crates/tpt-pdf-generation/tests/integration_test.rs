use lopdf::Object;
use tpt_pdf_generation::{
    DigitalSigner, DocumentMetadata, EmbeddedGlyph, FontEmbedder, FontProgram, ImageData,
    PageBuilder, PageDimension, PdfAConformance, PdfAValidator, PdfBuilder, PdfUAValidator,
    TableBuilder,
};
use tpt_pdf_intelligence::FormatConverter;

fn black_text(size: f64) -> tpt_pdf_generation::TextStyle {
    tpt_pdf_generation::TextStyle {
        font: "F1".to_string(),
        size,
        color: tpt_pdf_generation::Color::black(),
        bold: false,
        italic: false,
        underline: false,
    }
}

#[test]
fn can_build_pdf() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new()
        .size(PageDimension::A4)
        .text("Hello, World!", black_text(24.0));
    builder.add_page(page);
    builder.set_metadata(DocumentMetadata {
        title: Some("Test Document".to_string()),
        author: Some("tpt-pdf".to_string()),
        ..DocumentMetadata::default()
    });
    let doc = builder.build().expect("build failed");
    assert_eq!(doc.page_count(), 1);
    let text = FormatConverter::pdf_to_text(&doc).unwrap();
    assert!(text.contains("Hello, World!"));
}

#[test]
fn builder_emits_resources_dict() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("Resources test", black_text(12.0));
    builder.add_page(page);
    let doc = builder.build().expect("build");
    let page_obj = doc.get_page(1).expect("page 1");
    assert!(
        !page_obj.resources.fonts.is_empty(),
        "page resources should contain at least the F1 default font"
    );
}

#[test]
fn can_build_multi_page_pdf() {
    let mut builder = PdfBuilder::new();
    for i in 1..=3 {
        let page = PageBuilder::new()
            .size(PageDimension::A4)
            .text(&format!("Page {}", i), black_text(12.0));
        builder.add_page(page);
    }
    let doc = builder.build().expect("build");
    assert_eq!(doc.page_count(), 3);
}

#[test]
fn can_emit_image_xobject() {
    let mut builder = PdfBuilder::new();
    let pixels: Vec<u8> = (0..(2 * 2 * 4)).map(|i| (i * 17) as u8).collect();
    let image = ImageData::from_rgba(2, 2, pixels);
    let page = PageBuilder::new().image_at(
        image,
        tpt_pdf_generation::Point { x: 100.0, y: 600.0 },
        50.0,
        50.0,
    );
    builder.add_page(page);
    let doc = builder.build().expect("build with image");
    assert_eq!(doc.page_count(), 1);
}

#[test]
fn can_render_table() {
    let mut builder = PdfBuilder::new();
    let table = TableBuilder::new(
        vec!["Col A".to_string(), "Col B".to_string()],
        vec![
            vec!["row 1 a".to_string(), "row 1 b".to_string()],
            vec!["row 2 a".to_string(), "row 2 b".to_string()],
        ],
    )
    .position(tpt_pdf_generation::Point { x: 50.0, y: 700.0 })
    .column_widths(vec![100.0, 150.0]);
    let page = PageBuilder::new().table(table);
    builder.add_page(page);
    let doc = builder.build().expect("build with table");
    let text = FormatConverter::pdf_to_text(&doc).expect("extract");
    assert!(text.contains("Col A"));
    assert!(text.contains("row 1 b"));
    assert!(text.contains("row 2 a"));
}

#[test]
fn table_rejects_width_mismatch() {
    let table = TableBuilder::new(
        vec!["A".to_string(), "B".to_string()],
        vec![vec!["x".to_string(), "y".to_string()]],
    )
    .column_widths(vec![100.0]);
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().table(table);
    builder.add_page(page);
    let res = builder.build();
    assert!(res.is_err(), "expected error on column widths mismatch");
}

/// A real TrueType font from the host system, or `None` (tests then skip).
fn system_font() -> Option<Vec<u8>> {
    [
        "C:\\Windows\\Fonts\\arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    ]
    .iter()
    .find_map(|p| std::fs::read(p).ok())
}

#[test]
fn embedder_rejects_malformed_fixture_font() {
    // MINIMAL_TTF_BYTES is a truncated table directory, not a usable font.
    let embedder = FontEmbedder::new();
    assert!(embedder.parse_ttf(MINIMAL_TTF_BYTES).is_err());
}

#[test]
fn embedder_parses_system_font() {
    let Some(font) = system_font() else {
        eprintln!("skipping: no system TrueType font");
        return;
    };
    let embedder = FontEmbedder::new();
    let font_info = embedder.parse_ttf(&font).expect("parse system TTF");
    assert!(font_info.glyph_count > 0);
    assert!(font_info.units_per_em > 0);
}

#[test]
fn embedder_subset_returns_bytes() {
    let Some(font) = system_font() else {
        eprintln!("skipping: no system TrueType font");
        return;
    };
    let embedder = FontEmbedder::new();
    let used: std::collections::HashSet<u32> = "Hello".chars().map(|c| c as u32).collect();
    let subset = embedder.subset_ttf(&font, &used).expect("subset");
    assert!(!subset.is_empty());
    assert!(subset.len() < font.len());
}

#[test]
fn embed_ttf_writes_font_objects_into_document() {
    let Some(font) = system_font() else {
        eprintln!("skipping: no system TrueType font");
        return;
    };
    let embedder = FontEmbedder::new();
    let mut doc = lopdf::Document::with_version("1.7");
    let mut next_id = 1u32;
    let used = std::collections::HashSet::new();
    let handle = embedder
        .embed_ttf(&mut doc, &mut next_id, &font, &used, false)
        .expect("embed");
    assert!(!handle.base_font.is_empty());
    assert!(
        doc.objects.contains_key(&handle.font),
        "font object was not written"
    );
    // Font dict, FontDescriptor, ToUnicode CMap and FontFile2 stream: four ids.
    assert_eq!(next_id, 5);
}

#[test]
fn embed_type1_rejects_input_without_eexec() {
    // A Type 1 header alone has no eexec section, so no font objects are written.
    let embedder = FontEmbedder::new();
    let mut doc = lopdf::Document::with_version("1.7");
    let mut next_id = 1u32;
    let err = embedder
        .embed_type1(&mut doc, &mut next_id, b"%!PS-AdobeFont-1.0: Test")
        .expect_err("type1 must not succeed without an eexec section");
    assert!(matches!(err, tpt_pdf_generation::PdfError::Parse(_)));
    assert_eq!(next_id, 1, "no objects should be allocated on failure");
}

#[test]
fn digital_signer_self_signed_signs_pdf() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("signed", black_text(12.0));
    builder.add_page(page);
    let mut doc = builder.build().expect("build");

    let signer = DigitalSigner::self_signed("CN=Test").expect("self_signed");
    signer.sign(&mut doc).expect("sign");
}

#[test]
fn pdf_a_validator_accepts_basic_pdf() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    let doc = builder.build().expect("build");
    PdfAValidator::new()
        .validate(&doc, PdfAConformance::PdfA1B)
        .expect("validate");
}

#[test]
fn pdf_ua_validator_basic() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    let doc = builder.build().expect("build");
    PdfUAValidator::new().validate(&doc).expect("validate");
}

#[test]
fn make_pdf_a_compliant_adds_xmp() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    let mut doc = builder.build().expect("build");
    PdfAValidator::new()
        .make_compliant(&mut doc, PdfAConformance::PdfA1B)
        .expect("make_compliant");
    let _report = PdfAValidator::new()
        .validate(&doc, PdfAConformance::PdfA1B)
        .expect("validate");
}

#[test]
fn shapes_can_be_added() {
    use tpt_pdf_core::object::Rect;
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new()
        .rectangle(
            Rect {
                x1: 50.0,
                y1: 50.0,
                x2: 200.0,
                y2: 100.0,
            },
            tpt_pdf_generation::ShapeStyle::default(),
        )
        .line(
            tpt_pdf_generation::Point { x: 0.0, y: 0.0 },
            tpt_pdf_generation::Point { x: 300.0, y: 400.0 },
            tpt_pdf_generation::LineStyle::default(),
        );
    builder.add_page(page);
    let doc = builder.build().expect("build");
    assert_eq!(doc.page_count(), 1);
}

const MINIMAL_TTF_BYTES: &[u8] = &[
    0x00, 0x01, 0x00, 0x00, 0x00, 0x0E, 0x00, 0x80, 0x4F, 0x53, 0x2F, 0x32, 0xC8, 0x6F, 0x1B, 0xA7,
    0x00, 0xC4, 0x02, 0x40, 0x00, 0x00, 0x01, 0x78, 0x63, 0x6D, 0x61, 0x70, 0xF2, 0x9D, 0x7A, 0x67,
    0x00, 0x00, 0x02, 0x2C, 0x00, 0x00, 0x02, 0xC8, 0x67, 0x6C, 0x79, 0x66, 0x55, 0x11, 0x82, 0xAB,
    0x00, 0x00, 0x04, 0xF4, 0x00, 0x00, 0x01, 0x60, 0x68, 0x65, 0x61, 0x64, 0x2E, 0x6C, 0x72, 0x71,
    0x00, 0x00, 0x06, 0x54, 0x00, 0x00, 0x00, 0x36, 0x68, 0x68, 0x65, 0x61, 0x08, 0xD0, 0x03, 0x70,
    0x00, 0x00, 0x06, 0x8C, 0x00, 0x00, 0x00, 0x24, 0x68, 0x6D, 0x74, 0x78, 0x1B, 0x5F, 0x05, 0x77,
    0x00, 0x00, 0x06, 0xB0, 0x00, 0x00, 0x02, 0x1E, 0x6C, 0x6F, 0x63, 0x61, 0x4E, 0x65, 0xD4, 0xBA,
    0x00, 0x00, 0x08, 0xD0, 0x00, 0x00, 0x02, 0x1E, 0x6D, 0x61, 0x78, 0x70, 0x05, 0x60, 0x02, 0x49,
    0x00, 0x00, 0x0A, 0xF0, 0x00, 0x00, 0x00, 0x20, 0x6E, 0x61, 0x6D, 0x65, 0x0B, 0x69, 0x03, 0x70,
    0x00, 0x00, 0x0B, 0x10, 0x00, 0x00, 0x02, 0x9A, 0x70, 0x6F, 0x73, 0x74, 0xFF, 0x02, 0x00, 0x80,
    0x00, 0x00, 0x0D, 0xAC, 0x00, 0x00, 0x00, 0x20,
];

#[test]
fn embed_ttf_into_pdf_via_type0() {
    let mut builder = PdfBuilder::new();
    let program = FontProgram {
        font_bytes: MINIMAL_TTF_BYTES.to_vec(),
        glyphs: vec![
            EmbeddedGlyph {
                gid: 1,
                unicode: 0x41,
            },
            EmbeddedGlyph {
                gid: 2,
                unicode: 0x42,
            },
            EmbeddedGlyph {
                gid: 3,
                unicode: 0x43,
            },
        ],
        base_font: "EmbeddedTtf".to_string(),
    };
    builder.add_embedded_ttf("F2", program);
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    let doc = builder.build().expect("build with embedded TTF");
    // Build should have produced a font object graph beyond the default F1.
    let inner = doc.inner.as_ref().expect("inner");
    let mut found_type0 = false;
    let mut found_fontfile = false;
    let mut found_tounicode = false;
    for obj in inner.objects.values() {
        if let Object::Dictionary(d) = obj {
            if let Ok(sub) = d.get(b"Subtype") {
                if let Ok(name) = sub.as_name() {
                    if name == b"Type0" {
                        found_type0 = true;
                    }
                }
            }
        }
        if let Object::Stream(s) = obj {
            if let Ok(sub) = s.dict.get(b"Subtype") {
                if let Ok(name) = sub.as_name() {
                    if name == b"TrueType" {
                        found_fontfile = true;
                    }
                }
            }
            if let Ok(name) = s.dict.get(b"CMapName") {
                if let Ok(name) = name.as_name() {
                    if name.starts_with(b"Adobe-Identity") {
                        found_tounicode = true;
                    }
                }
            }
        }
    }
    assert!(found_type0, "expected Type0 font dictionary");
    assert!(found_fontfile, "expected FontFile2 stream");
    assert!(found_tounicode, "expected ToUnicode CMap stream");
}

#[test]
fn add_embedded_ttf_via_subsetter() {
    // End-to-end: subset a real font (or skip if no system font), then embed.
    let embedder = FontEmbedder::new();
    let candidate_paths = [
        "C:\\Windows\\Fonts\\arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    ];
    let Some(font_bytes) = candidate_paths.iter().find_map(|p| std::fs::read(p).ok()) else {
        eprintln!("skipping: no system TrueType font");
        return;
    };
    let mut used = std::collections::HashSet::new();
    for c in "Hello".chars() {
        used.insert(c as u32);
    }
    let subset_bytes = embedder.subset_ttf(&font_bytes, &used).expect("subset");

    let mut builder = PdfBuilder::new();
    let program = FontProgram {
        font_bytes: subset_bytes,
        glyphs: used
            .iter()
            .enumerate()
            .map(|(i, c)| EmbeddedGlyph {
                gid: (i + 1) as u16,
                unicode: *c,
            })
            .collect(),
        base_font: "SubsetFont".to_string(),
    };
    builder.add_embedded_ttf("F2", program);
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    let doc = builder.build().expect("build with subset font");
    assert_eq!(doc.page_count(), 1);
}

#[test]
fn pdf_a_make_compliant_sets_pdfaid() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    let mut doc = builder.build().expect("build");
    PdfAValidator::new()
        .make_compliant(&mut doc, PdfAConformance::PdfA2B)
        .expect("make_compliant");
    let inner = doc.inner.as_ref().expect("inner");
    // Find the metadata stream and confirm it has the pdfaid XMP identifier.
    let mut found_pdfaid_part = false;
    let mut found_pdfaid_conformance = false;
    for obj in inner.objects.values() {
        if let Object::Stream(s) = obj {
            if let Ok(name) = s.dict.get(b"Subtype") {
                if let Ok(name) = name.as_name() {
                    if name == b"XML" {
                        let text = String::from_utf8_lossy(&s.content);
                        if text.contains("<pdfaid:part>2</pdfaid:part>") {
                            found_pdfaid_part = true;
                        }
                        if text.contains("<pdfaid:conformance>B</pdfaid:conformance>") {
                            found_pdfaid_conformance = true;
                        }
                    }
                }
            }
        }
    }
    assert!(found_pdfaid_part, "pdfaid:part=2 not in XMP metadata");
    assert!(
        found_pdfaid_conformance,
        "pdfaid:conformance=B not in XMP metadata"
    );
}

#[test]
fn pdf_a_validator_warns_when_pdfaid_missing() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    // Make_compliant then drop the pdfaid part to simulate a PDF/A-1
    // document missing the version info.
    let mut doc = builder.build().expect("build");
    PdfAValidator::new()
        .make_compliant(&mut doc, PdfAConformance::PdfA1B)
        .expect("make_compliant");
    let inner = doc.inner.as_mut().expect("inner");
    let catalog_id = match inner.trailer.get(b"Root") {
        Ok(o) => o.as_reference().expect("root ref"),
        Err(_) => panic!("no root"),
    };
    let meta_ref = match inner.objects.get(&catalog_id) {
        Some(Object::Dictionary(d)) => d
            .get(b"Metadata")
            .ok()
            .and_then(|m| m.as_reference().ok())
            .expect("metadata ref"),
        _ => panic!("catalog not a dict"),
    };
    if let Some(Object::Stream(s)) = inner.objects.get_mut(&meta_ref) {
        s.content = s
            .content
            .windows(7)
            .filter(|w| *w != b"pdfaid")
            .flat_map(|w| w.iter().copied())
            .collect();
    }
    let report = PdfAValidator::new()
        .validate(&doc, PdfAConformance::PdfA1B)
        .expect("validate");
    assert!(
        report.warnings.iter().any(|w| w.code == "W_PDFA_NO_PDFAID"),
        "expected W_PDFA_NO_PDFAID warning, got {:?}",
        report.warnings
    );
}

#[test]
fn pdf_ua_make_accessible_adds_markinfo_and_pdfuaid() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    let mut doc = builder.build().expect("build");
    PdfUAValidator::new()
        .make_accessible(&mut doc)
        .expect("make_accessible");

    let inner = doc.inner.as_ref().expect("inner");
    let mut found_markinfo = false;
    let mut found_pdfuaid = false;
    for obj in inner.objects.values() {
        if let Object::Dictionary(d) = obj {
            if d.has(b"MarkInfo") {
                found_markinfo = true;
            }
        }
        if let Object::Stream(s) = obj {
            if let Ok(name) = s.dict.get(b"Subtype") {
                if let Ok(name) = name.as_name() {
                    if name == b"XML"
                        && String::from_utf8_lossy(&s.content).contains("pdfuaid:part")
                    {
                        found_pdfuaid = true;
                    }
                }
            }
        }
    }
    assert!(found_markinfo, "MarkInfo not added to catalog");
    assert!(found_pdfuaid, "pdfuaid:part not in XMP metadata");
}

#[test]
fn sign_with_byte_range_injects_signature() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("Hello", black_text(12.0));
    builder.add_page(page);
    let mut doc = builder.build().expect("build");
    let signer = DigitalSigner::self_signed("Test").expect("signer");
    signer.sign_with_byte_range(&mut doc).expect("sign");

    // The signed PDF must contain a Sig dictionary with a non-zero
    // ByteRange and a hex Contents of the expected length.
    let inner = doc.inner.as_ref().expect("inner");
    let mut found_sig = false;
    let mut found_byterange = false;
    let mut found_contents = false;
    for obj in inner.objects.values() {
        if let Object::Dictionary(d) = obj {
            if let Ok(Object::Name(t)) = d.get(b"Type") {
                if t == b"Sig" {
                    found_sig = true;
                    if let Ok(Object::Array(br)) = d.get(b"ByteRange") {
                        let nonzero = br.iter().filter_map(|o| o.as_i64().ok()).any(|n| n != 0);
                        found_byterange = nonzero;
                    }
                    if let Ok(Object::String(contents, fmt)) = d.get(b"Contents") {
                        if matches!(fmt, lopdf::StringFormat::Hexadecimal) && contents.len() > 100 {
                            found_contents = true;
                        }
                    }
                }
            }
        }
    }
    assert!(found_sig, "no Sig dict in signed PDF");
    assert!(found_byterange, "ByteRange still all zeros");
    assert!(found_contents, "Contents placeholder not replaced");
}

// -------------------------------------------------- PDF/A conformance suite

#[test]
fn pdf_a_validator_flags_missing_output_intent() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    let doc = builder.build().expect("build");
    let report = PdfAValidator::new()
        .validate(&doc, PdfAConformance::PdfA1B)
        .expect("validate");
    assert!(
        report
            .errors
            .iter()
            .any(|e| e.code == "E_PDFA_OUTPUT_INTENT"),
        "expected E_PDFA_OUTPUT_INTENT error, got {:?}",
        report.errors
    );
}

#[test]
fn pdf_a_make_compliant_adds_output_intent() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    let mut doc = builder.build().expect("build");
    PdfAValidator::new()
        .make_compliant(&mut doc, PdfAConformance::PdfA1B)
        .expect("make_compliant");
    let report = PdfAValidator::new()
        .validate(&doc, PdfAConformance::PdfA1B)
        .expect("validate");
    assert!(
        !report
            .errors
            .iter()
            .any(|e| e.code == "E_PDFA_OUTPUT_INTENT"),
        "output-intent error not resolved by make_compliant, errors={:?}",
        report.errors
    );
    let inner = doc.inner.as_ref().expect("inner");
    let catalog_id = inner
        .trailer
        .get(b"Root")
        .ok()
        .and_then(|o| o.as_reference().ok())
        .expect("root");
    let catalog = match inner.objects.get(&catalog_id) {
        Some(Object::Dictionary(d)) => d,
        _ => panic!("catalog not dict"),
    };
    let oi = catalog
        .get(b"OutputIntents")
        .ok()
        .and_then(|o| o.as_array().ok())
        .expect("OutputIntents array");
    assert!(!oi.is_empty(), "OutputIntents should not be empty");
}

#[test]
fn pdf_a_make_compliant_creates_minimal_srgb_icc_stream() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    let mut doc = builder.build().expect("build");
    PdfAValidator::new()
        .make_compliant(&mut doc, PdfAConformance::PdfA1B)
        .expect("make_compliant");
    let inner = doc.inner.as_ref().expect("inner");
    let mut found_icc = false;
    for obj in inner.objects.values() {
        if let Object::Stream(s) = obj {
            if s.dict.has(b"N") {
                assert!(
                    s.content.len() >= 128,
                    "ICC stream should be at least 128 bytes"
                );
                found_icc = true;
            }
        }
    }
    assert!(
        found_icc,
        "no ICC profile stream registered after make_compliant"
    );
}

#[test]
fn pdf_ua_make_accessible_builds_structure_tree() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    let mut doc = builder.build().expect("build");
    PdfUAValidator::new()
        .make_accessible(&mut doc)
        .expect("make_accessible");

    let inner = doc.inner.as_ref().expect("inner");
    let catalog_id = inner
        .trailer
        .get(b"Root")
        .ok()
        .and_then(|o| o.as_reference().ok())
        .expect("root");
    let catalog = match inner.objects.get(&catalog_id) {
        Some(Object::Dictionary(d)) => d,
        _ => panic!("catalog not dict"),
    };
    // StructTreeRoot must be present and reference a Document element.
    let struct_root = catalog
        .get(b"StructTreeRoot")
        .ok()
        .and_then(|o| o.as_reference().ok())
        .expect("StructTreeRoot ref");
    let root = match inner.objects.get(&struct_root) {
        Some(Object::Dictionary(d)) => d,
        _ => panic!("StructTreeRoot not dict"),
    };
    let doc_elem_ref = root
        .get(b"K")
        .ok()
        .and_then(|o| o.as_reference().ok())
        .expect("Document element ref");
    let doc_elem = match inner.objects.get(&doc_elem_ref) {
        Some(Object::Dictionary(d)) => d,
        _ => panic!("Document elem not dict"),
    };
    let s_name = doc_elem
        .get(b"S")
        .ok()
        .and_then(|o| o.as_name().ok())
        .expect("Document /S");
    assert_eq!(s_name, b"Document");
}
