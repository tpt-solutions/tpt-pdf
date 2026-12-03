//! End-to-end check of `FontEmbedder::embed_type1` against a real Type 1 font
//! program supplied at runtime. No font is shipped or copied into the repo.
//!
//! Run with a path to any PFB or PFA file:
//!
//! ```text
//! set TPT_PDF_TYPE1_FIXTURE=C:\path\to\font.pfb
//! cargo test -p tpt-pdf-generation --test type1_fixture_test -- --nocapture
//! ```
//!
//! Without the variable the test prints a skip message and passes.

use lopdf::{Dictionary, Document, Object, Stream};
use tpt_pdf_generation::FontEmbedder;

#[test]
fn embed_type1_fixture_end_to_end() {
    let Some(path) = std::env::var_os("TPT_PDF_TYPE1_FIXTURE") else {
        eprintln!(
            "skipping embed_type1_fixture_end_to_end: set TPT_PDF_TYPE1_FIXTURE to a .pfb or .pfa file"
        );
        return;
    };
    let path = std::path::PathBuf::from(path);
    let bytes = std::fs::read(&path)
        .unwrap_or_else(|e| panic!("reading TPT_PDF_TYPE1_FIXTURE {}: {e}", path.display()));

    let embedder = FontEmbedder::new();
    let mut doc = Document::with_version("1.7");
    let mut next_id = 1u32;
    let handle = embedder
        .embed_type1(&mut doc, &mut next_id, &bytes)
        .unwrap_or_else(|e| panic!("embed_type1 failed for {}: {e:?}", path.display()));

    // Font dictionary: Widths covers codes 32..=126, and ToUnicode is present.
    let font = dict_of(&doc, handle.font);
    assert_eq!(name_of(font, b"Subtype"), b"Type1");
    let widths = font
        .get(b"Widths")
        .and_then(Object::as_array)
        .expect("Widths array");
    assert_eq!(widths.len(), 95, "Widths must cover codes 32..=126");
    assert!(
        widths.iter().any(|w| w.as_i64().unwrap_or(0) > 0),
        "at least one glyph width must be non-zero"
    );
    let to_unicode_ref = font
        .get(b"ToUnicode")
        .and_then(Object::as_reference)
        .expect("ToUnicode reference");
    let cmap = stream_of(&doc, to_unicode_ref);
    let cmap_text = String::from_utf8_lossy(&cmap.content);
    assert!(
        cmap_text.contains("beginbfchar"),
        "ToUnicode has no bfchar section"
    );

    // FontFile: Length1 + Length2 + Length3 must add up to the stream payload.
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
    assert!(l1 > 0, "Length1 (cleartext) must be positive");
    assert!(l2 > 0, "Length2 (eexec) must be positive");
    assert!(l3 >= 0, "Length3 must not be negative");
    assert_eq!(
        l1 + l2 + l3,
        file.content.len() as i64,
        "Length1 + Length2 + Length3 must equal the FontFile payload"
    );
    assert!(
        file.content.starts_with(b"%!"),
        "FontFile payload must start with the PostScript header"
    );

    // Attach the font to a one-page document, save it, and reload with lopdf.
    let pages_id = (next_id, 0);
    let page_id = (next_id + 1, 0);
    let catalog_id = (next_id + 2, 0);
    // Objects were inserted by id, not through add_object, so lopdf's
    // max_id must cover them or the saved xref omits them.
    doc.max_id = next_id + 2;
    let mut fonts = Dictionary::new();
    fonts.set("F1", Object::Reference(handle.font));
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
    let reloaded = Document::load_mem(&out).expect("lopdf reload of embedded Type 1 document");
    assert_eq!(reloaded.get_pages().len(), 1);
    let reloaded_font = reloaded
        .get_object(handle.font)
        .expect("font object survives round trip");
    assert!(
        reloaded_font.as_dict().is_ok(),
        "font object is a dictionary"
    );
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
