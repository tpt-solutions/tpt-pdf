//! Optional content (OCG/OCMD) visibility: content inside a `/OC` marked-content
//! block whose layer is off must not be painted, while state operators inside
//! that block still take effect.

use std::ops::Range;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use tempfile::NamedTempFile;
use tpt_pdf_render::target::Bitmap;
use tpt_pdf_render::PageRenderer;

#[derive(Clone, Copy)]
enum Config {
    /// `/OCProperties /D /OFF [B]`: layer B is hidden, A is visible.
    OffList,
    /// `/D /BaseState /OFF /ON [A]`: everything off except A.
    BaseOffWithOn,
    /// No optional content at all: everything is visible.
    NoOptionalContent,
}

fn name(s: &str) -> Vec<u8> {
    s.as_bytes().to_vec()
}

fn refs(ids: &[ObjectId]) -> Object {
    Object::Array(ids.iter().map(|id| Object::Reference(*id)).collect())
}

/// Builds a 100x100 pt page with layers `LA` (OCG A), `LB` (OCG B) and `LM`
/// (OCMD over A and B, policy AllOn), then renders it at 72 dpi.
fn render(content: &[u8], config: Config) -> Bitmap {
    let mut doc = Document::with_version("1.5");
    let ocg = |doc: &mut Document| {
        doc.add_object(Dictionary::from_iter(vec![(
            name("Type"),
            Object::Name(name("OCG")),
        )]))
    };
    let a = ocg(&mut doc);
    let b = ocg(&mut doc);
    let m = doc.add_object(Dictionary::from_iter(vec![
        (name("Type"), Object::Name(name("OCMD"))),
        (name("OCGs"), refs(&[a, b])),
        (name("P"), Object::Name(name("AllOn"))),
    ]));

    let font = Dictionary::from_iter(vec![
        (name("Type"), Object::Name(name("Font"))),
        (name("Subtype"), Object::Name(name("Type1"))),
        (name("BaseFont"), Object::Name(name("Helvetica"))),
    ]);
    let properties = Dictionary::from_iter(vec![
        (name("LA"), Object::Reference(a)),
        (name("LB"), Object::Reference(b)),
        (name("LM"), Object::Reference(m)),
    ]);
    let resources = Dictionary::from_iter(vec![
        (
            name("Font"),
            Object::Dictionary(Dictionary::from_iter(vec![(
                name("F1"),
                Object::Dictionary(font),
            )])),
        ),
        (name("Properties"), Object::Dictionary(properties)),
    ]);

    let content_id = doc.add_object(Stream::new(Dictionary::new(), content.to_vec()));
    let page_id = doc.new_object_id();
    let pages_id = doc.new_object_id();
    doc.objects.insert(
        page_id,
        Object::Dictionary(Dictionary::from_iter(vec![
            (name("Type"), Object::Name(name("Page"))),
            (name("Parent"), Object::Reference(pages_id)),
            (
                name("MediaBox"),
                Object::Array(vec![
                    Object::Integer(0),
                    Object::Integer(0),
                    Object::Integer(100),
                    Object::Integer(100),
                ]),
            ),
            (name("Contents"), Object::Reference(content_id)),
            (name("Resources"), Object::Dictionary(resources)),
        ])),
    );
    doc.objects.insert(
        pages_id,
        Object::Dictionary(Dictionary::from_iter(vec![
            (name("Type"), Object::Name(name("Pages"))),
            (name("Kids"), refs(&[page_id])),
            (name("Count"), Object::Integer(1)),
        ])),
    );

    let mut catalog = Dictionary::from_iter(vec![
        (name("Type"), Object::Name(name("Catalog"))),
        (name("Pages"), Object::Reference(pages_id)),
    ]);
    let ocgs = refs(&[a, b]);
    let oc_props = match config {
        Config::OffList => Some(Dictionary::from_iter(vec![
            (name("OCGs"), ocgs),
            (
                name("D"),
                Object::Dictionary(Dictionary::from_iter(vec![(name("OFF"), refs(&[b]))])),
            ),
        ])),
        Config::BaseOffWithOn => Some(Dictionary::from_iter(vec![
            (name("OCGs"), ocgs),
            (
                name("D"),
                Object::Dictionary(Dictionary::from_iter(vec![
                    (name("BaseState"), Object::Name(name("OFF"))),
                    (name("ON"), refs(&[a])),
                ])),
            ),
        ])),
        Config::NoOptionalContent => None,
    };
    if let Some(props) = oc_props {
        catalog.set("OCProperties", Object::Dictionary(props));
    }
    let catalog_id = doc.add_object(catalog);
    doc.trailer.set("Root", Object::Reference(catalog_id));

    let mut tmp = NamedTempFile::new().unwrap();
    doc.save_to(tmp.as_file_mut()).unwrap();
    let loaded = tpt_pdf_core::PdfDocument::load_from_file(tmp.path()).unwrap();
    let page = loaded.get_page(1).unwrap().clone();
    PageRenderer::new()
        .render_to_bitmap(&loaded, &page, 72.0)
        .unwrap()
}

fn pixel(bmp: &Bitmap, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * bmp.width + x) * 4) as usize;
    [bmp.data[i], bmp.data[i + 1], bmp.data[i + 2]]
}

fn count_in_rows(bmp: &Bitmap, rows: Range<u32>, pred: impl Fn([u8; 3]) -> bool) -> usize {
    let mut n = 0;
    for y in rows {
        for x in 0..bmp.width {
            if pred(pixel(bmp, x, y)) {
                n += 1;
            }
        }
    }
    n
}

fn is_red(p: [u8; 3]) -> bool {
    p[0] > 200 && p[1] < 60 && p[2] < 60
}

fn is_blue(p: [u8; 3]) -> bool {
    p[0] < 60 && p[1] < 60 && p[2] > 200
}

fn is_green(p: [u8; 3]) -> bool {
    p[0] < 60 && p[1] > 200 && p[2] < 60
}

fn is_ink(p: [u8; 3]) -> bool {
    p[0] < 128 || p[1] < 128 || p[2] < 128
}

const TWO_LAYER_RECTS: &[u8] = b"/OC /LA BDC 1 0 0 rg 10 10 30 30 re f EMC \
      /OC /LB BDC 0 0 1 rg 60 10 30 30 re f EMC";

#[test]
fn hidden_layer_rectangle_is_not_painted() {
    // Device y = 100 - user y, so user y 10..40 is device rows 60..90.
    let bmp = render(TWO_LAYER_RECTS, Config::OffList);
    assert!(
        count_in_rows(&bmp, 60..90, is_red) > 500,
        "visible layer must paint"
    );
    assert_eq!(
        count_in_rows(&bmp, 60..90, is_blue),
        0,
        "hidden layer must not paint"
    );
}

#[test]
fn hidden_layer_text_is_not_painted() {
    // Visible text at device rows ~20..45, hidden text at device rows ~60..85.
    let content = b"/OC /LA BDC BT /F1 24 Tf 5 60 Td (VISIBLE) Tj ET EMC \
          /OC /LB BDC BT /F1 24 Tf 5 20 Td (HIDDEN) Tj ET EMC";
    let bmp = render(content, Config::OffList);
    assert!(
        count_in_rows(&bmp, 15..50, is_ink) > 20,
        "visible text must paint"
    );
    assert_eq!(
        count_in_rows(&bmp, 55..100, is_ink),
        0,
        "hidden text must not paint"
    );
}

#[test]
fn state_operators_inside_hidden_block_still_apply() {
    // The blue fill is set inside the hidden block; the rectangle after the
    // block has no colour of its own, so it must inherit blue.
    let content = b"/OC /LB BDC 0 0 1 rg 0 0 1 1 re f EMC 10 10 20 20 re f";
    let bmp = render(content, Config::OffList);
    assert!(
        is_blue(pixel(&bmp, 20, 80)),
        "colour set in hidden block must persist"
    );
    assert!(
        count_in_rows(&bmp, 70..90, is_blue) > 300,
        "later rectangle must paint"
    );
    // The hidden 1x1 rectangle sits at user (0,0), i.e. device pixel (0, 99).
    assert!(
        !is_blue(pixel(&bmp, 0, 99)),
        "hidden rectangle must not paint"
    );
}

#[test]
fn visible_layer_after_hidden_block_is_painted() {
    let content = b"/OC /LB BDC 1 0 0 rg 0 0 100 5 re f EMC \
          /OC /LA BDC 0 1 0 rg 10 60 30 30 re f EMC";
    let bmp = render(content, Config::OffList);
    assert!(
        is_green(pixel(&bmp, 25, 25)),
        "visible block after a hidden one must paint"
    );
    assert_eq!(
        count_in_rows(&bmp, 95..100, is_red),
        0,
        "hidden strip must not paint"
    );
}

#[test]
fn membership_dictionary_follows_its_policy() {
    // AllOn over {A, B}: B is off, so the OCMD is hidden.
    let content = b"/OC /LM BDC 1 0 0 rg 10 10 30 30 re f EMC";
    let bmp = render(content, Config::OffList);
    assert_eq!(count_in_rows(&bmp, 60..90, is_red), 0);
}

#[test]
fn base_state_off_hides_groups_not_listed_in_on() {
    // With BaseState OFF and ON [A], A is visible and B is hidden.
    let bmp = render(TWO_LAYER_RECTS, Config::BaseOffWithOn);
    assert!(count_in_rows(&bmp, 60..90, is_red) > 500);
    assert_eq!(count_in_rows(&bmp, 60..90, is_blue), 0);
}

#[test]
fn document_without_optional_content_paints_everything() {
    let bmp = render(TWO_LAYER_RECTS, Config::NoOptionalContent);
    assert!(count_in_rows(&bmp, 60..90, is_red) > 500);
    assert!(count_in_rows(&bmp, 60..90, is_blue) > 500);
}
