//! PFA coverage for `FontEmbedder::embed_type1`. The PFB fixture named by
//! `TPT_PDF_TYPE1_FIXTURE` is converted to PFA in a temporary directory:
//! the ASCII segment is copied as-is, the binary eexec segment is hex-encoded
//! in 64-character lines, and the trailer segment is appended. The PFA bytes
//! must produce the same embedding as the original PFB.
//!
//! Without `TPT_PDF_TYPE1_FIXTURE` (or when it is not a PFB) the test prints a
//! skip message and passes.

use lopdf::{Dictionary, Document, Object, Stream};
use tpt_pdf_generation::FontEmbedder;

/// Splits a PFB into (ASCII head, binary eexec, ASCII trailer). Returns `None`
/// if the input is not a PFB.
fn split_pfb(data: &[u8]) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    if data.len() < 6 || data[0] != 0x80 || data[1] != 0x01 {
        return None;
    }
    let mut ascii_head = Vec::new();
    let mut binary = Vec::new();
    let mut trailer = Vec::new();
    let mut seen_binary = false;
    let mut i = 0usize;
    while i + 1 < data.len() && data[i] == 0x80 {
        match data[i + 1] {
            3 => break,
            kind @ (1 | 2) => {
                let len = u32::from_le_bytes([data[i + 2], data[i + 3], data[i + 4], data[i + 5]])
                    as usize;
                let payload = &data[i + 6..i + 6 + len];
                match (kind, seen_binary) {
                    (1, false) => ascii_head.extend_from_slice(payload),
                    (1, true) => trailer.extend_from_slice(payload),
                    _ => {
                        seen_binary = true;
                        binary.extend_from_slice(payload);
                    }
                }
                i += 6 + len;
            }
            _ => return None,
        }
    }
    Some((ascii_head, binary, trailer))
}

/// Builds a PFA byte stream from a PFB: ASCII head, hex eexec in 64-character
/// lines, then the ASCII trailer.
fn pfb_to_pfa(pfb: &[u8]) -> Option<Vec<u8>> {
    let (head, binary, trailer) = split_pfb(pfb)?;
    let mut out = head;
    for chunk in binary.chunks(32) {
        for byte in chunk {
            out.extend_from_slice(format!("{byte:02x}").as_bytes());
        }
        out.push(b'\n');
    }
    out.extend_from_slice(&trailer);
    Some(out)
}

/// Embeds `bytes` into a fresh document and returns the document, font handle,
/// and the Widths array (as integers).
fn embed(bytes: &[u8]) -> (Document, (u32, u16), Vec<i64>) {
    let embedder = FontEmbedder::new();
    let mut doc = Document::with_version("1.7");
    let mut next_id = 1u32;
    let handle = embedder
        .embed_type1(&mut doc, &mut next_id, bytes)
        .unwrap_or_else(|e| panic!("embed_type1 failed: {e:?}"));
    let font = dict_of(&doc, handle.font);
    let widths: Vec<i64> = font
        .get(b"Widths")
        .and_then(Object::as_array)
        .expect("Widths array")
        .iter()
        .map(|w| w.as_i64().expect("integer width"))
        .collect();
    (doc, handle.font, widths)
}

/// Bundled synthetic PFB (see `tests/fixtures/make_type1_fixture.py`). Setting
/// `TPT_PDF_TYPE1_FIXTURE` to another PFB runs the same checks on that font.
fn fixture_path() -> std::path::PathBuf {
    match std::env::var_os("TPT_PDF_TYPE1_FIXTURE") {
        Some(p) => std::path::PathBuf::from(p),
        None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tptest.pfb"),
    }
}

#[test]
fn embed_type1_pfa_matches_pfb() {
    let path = fixture_path();
    let pfb = std::fs::read(&path)
        .unwrap_or_else(|e| panic!("reading Type 1 fixture {}: {e}", path.display()));
    let pfa = pfb_to_pfa(&pfb).unwrap_or_else(|| panic!("{} is not a PFB", path.display()));

    // Write the PFA into a temporary directory and read it back, so the test
    // exercises the same file-based path a caller would use.
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("type1_pfa_test");
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let pfa_path = dir.join("fixture.pfa");
    std::fs::write(&pfa_path, &pfa).expect("write PFA");
    let pfa_bytes = std::fs::read(&pfa_path).expect("read PFA back");
    assert!(
        pfa_bytes.starts_with(b"%!"),
        "PFA must start with the PostScript header"
    );

    let (pfb_doc, pfb_font_id, pfb_widths) = embed(&pfb);
    let (mut doc, font_id, widths) = embed(&pfa_bytes);

    // Same glyph metrics from either container.
    assert_eq!(widths.len(), 95, "Widths must cover codes 32..=126");
    assert_eq!(
        widths, pfb_widths,
        "PFA and PFB must yield identical Widths"
    );
    assert!(
        widths.iter().any(|w| *w > 0),
        "at least one glyph width must be non-zero"
    );

    let font = dict_of(&doc, font_id);
    assert_eq!(name_of(font, b"Subtype"), b"Type1");

    // CapHeight comes from the H outline: the synthetic glyphs are 100 units
    // tall, so the descriptor must say 100, not the 700 fallback.
    let descriptor = dict_of(
        &doc,
        font.get(b"FontDescriptor")
            .and_then(Object::as_reference)
            .expect("descriptor"),
    );
    assert_eq!(
        descriptor
            .get(b"CapHeight")
            .and_then(Object::as_i64)
            .unwrap(),
        100
    );

    // ToUnicode carries a bfchar section.
    let to_unicode_ref = font
        .get(b"ToUnicode")
        .and_then(Object::as_reference)
        .expect("ToUnicode reference");
    let cmap = stream_of(&doc, to_unicode_ref);
    assert!(
        String::from_utf8_lossy(&cmap.content).contains("beginbfchar"),
        "ToUnicode has no bfchar section"
    );

    // FontFile lengths must cover the payload, and the eexec section must be
    // binary (not hex) as PDF requires.
    let descriptor = dict_of(
        &doc,
        font.get(b"FontDescriptor")
            .and_then(Object::as_reference)
            .expect("FontDescriptor reference"),
    );
    let file_ref = descriptor
        .get(b"FontFile")
        .and_then(Object::as_reference)
        .expect("FontFile reference");
    let file = stream_of(&doc, file_ref);
    let length = |key: &[u8]| {
        file.dict
            .get(key)
            .and_then(Object::as_i64)
            .unwrap_or_else(|_| panic!("FontFile missing /{}", String::from_utf8_lossy(key)))
    };
    let (l1, l2, l3) = (length(b"Length1"), length(b"Length2"), length(b"Length3"));
    assert!(
        l1 > 0 && l2 > 0 && l3 >= 0,
        "lengths {l1}/{l2}/{l3} out of range"
    );
    assert_eq!(
        l1 + l2 + l3,
        file.content.len() as i64,
        "Length1 + Length2 + Length3 must equal the FontFile payload"
    );
    assert!(
        file.content.starts_with(b"%!"),
        "FontFile payload must start with the header"
    );
    let eexec_start = l1 as usize;
    let eexec = &file.content[eexec_start..eexec_start + l2 as usize];
    assert!(
        !eexec[..4].iter().all(u8::is_ascii_hexdigit),
        "Length2 section must be binary eexec data, not hex"
    );
    // The binary eexec section of the PFA must match the PFB's section.
    let pfb_file = stream_of(&pfb_doc, {
        let pfb_font = dict_of(&pfb_doc, pfb_font_id);
        let pfb_desc = dict_of(
            &pfb_doc,
            pfb_font
                .get(b"FontDescriptor")
                .and_then(Object::as_reference)
                .expect("PFB FontDescriptor"),
        );
        pfb_desc
            .get(b"FontFile")
            .and_then(Object::as_reference)
            .expect("PFB FontFile")
    });
    let pfb_l1 = pfb_file
        .dict
        .get(b"Length1")
        .and_then(Object::as_i64)
        .unwrap();
    let pfb_l2 = pfb_file
        .dict
        .get(b"Length2")
        .and_then(Object::as_i64)
        .unwrap();
    assert_eq!(
        eexec,
        &pfb_file.content[pfb_l1 as usize..(pfb_l1 + pfb_l2) as usize],
        "eexec section decoded from PFA must equal the PFB binary section"
    );

    // Attach to a page, save, and reload with lopdf.
    let pages_id = (next_id_after(&doc), 0);
    let page_id = (pages_id.0 + 1, 0);
    let catalog_id = (pages_id.0 + 2, 0);
    doc.max_id = pages_id.0 + 2;
    let mut fonts = Dictionary::new();
    fonts.set("F1", Object::Reference(font_id));
    let mut resources = Dictionary::new();
    resources.set("Font", Object::Dictionary(fonts));
    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(pages_id));
    page.set(
        "MediaBox",
        Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
    );
    page.set("Resources", Object::Dictionary(resources));
    doc.objects.insert(page_id, Object::Dictionary(page));
    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
    pages.set("Count", Object::Integer(1));
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    doc.objects.insert(catalog_id, Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(catalog_id));

    let mut out = Vec::new();
    doc.save_to(&mut out).expect("save document");
    let reloaded = Document::load_mem(&out).expect("lopdf reload of PFA-embedded document");
    assert_eq!(reloaded.get_pages().len(), 1);
    assert!(
        reloaded
            .get_object(font_id)
            .expect("font survives round trip")
            .as_dict()
            .is_ok(),
        "font object is a dictionary"
    );
}

/// Smallest object number above every object already in `doc`.
fn next_id_after(doc: &Document) -> u32 {
    doc.objects.keys().map(|(n, _)| *n).max().unwrap_or(0) + 1
}

fn dict_of(doc: &Document, id: (u32, u16)) -> &Dictionary {
    match doc.get_object(id).expect("object exists") {
        Object::Dictionary(d) => d,
        other => panic!("object {id:?} is not a dictionary: {other:?}"),
    }
}

fn stream_of(doc: &Document, id: (u32, u16)) -> &Stream {
    match doc.get_object(id).expect("object exists") {
        Object::Stream(s) => s,
        other => panic!("object {id:?} is not a stream: {other:?}"),
    }
}

fn name_of<'a>(dict: &'a Dictionary, key: &[u8]) -> &'a [u8] {
    dict.get(key)
        .and_then(Object::as_name)
        .unwrap_or_else(|_| panic!("missing name /{}", String::from_utf8_lossy(key)))
}
