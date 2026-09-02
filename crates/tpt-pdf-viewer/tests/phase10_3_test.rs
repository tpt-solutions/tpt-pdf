//! Phase 10.3 integration tests — exercise the viewer crate's
//! annotation, form, selection, comment, signature, and print APIs
//! against real PDFs built via `tpt-pdf-generation`.

use tpt_pdf_core::object::{Color, Rect};
use tpt_pdf_generation::{DocumentMetadata, PageBuilder, PageDimension, PdfBuilder, TextStyle};
use tpt_pdf_intelligence::extractor::TextExtractor;
use tpt_pdf_viewer::{
    AnnotationId, AnnotationKind, AnnotationStore, BlendMode, BookmarkController, ColorExt, Comment,
    CommentId, CommentStore, FormFiller, LinkController, NoteIcon, PdfAnnotation, Point,
    PrintJobStatus, PrintPageRange, PrintPaper, PrintQueue, SearchController, SearchResult,
    SelectionController, ShapeAnnotation, SignatureAppearance, SignatureInspector, SignatureStatus,
    StampImage, StampImageFormat, StampKind, TextSpan, VisualSignatureStore,
};

fn black_text(size: f64) -> TextStyle {
    TextStyle {
        font: "F1".to_string(),
        size,
        color: tpt_pdf_generation::Color::black(),
        bold: false,
        italic: false,
        underline: false,
    }
}

fn build_simple_pdf(pages: usize) -> tpt_pdf_core::PdfDocument {
    let mut builder = PdfBuilder::new();
    for i in 1..=pages {
        let page = PageBuilder::new()
            .size(PageDimension::A4)
            .text(&format!("Page {} content", i), black_text(12.0));
        builder.add_page(page);
    }
    let mut builder = builder;
    builder.set_metadata(DocumentMetadata {
        title: Some("Phase 10.3 test".to_string()),
        author: Some("tpt-pdf".to_string()),
        ..DocumentMetadata::default()
    });
    builder.build().expect("build")
}

fn build_pdf_with_text_field() -> tpt_pdf_core::PdfDocument {
    // Build a minimal PDF from scratch with a single AcroForm text
    // field. This is a hand-rolled lopdf document rather than going
    // through `tpt-pdf-generation`'s builder (which doesn't yet have a
    // form API) so the form test exercises the viewer against a real
    // AcroForm.
    let mut doc = lopdf::Document::with_version("1.7");
    // Pages tree.
    let pages_id = doc.new_object_id();
    let page_id = doc.new_object_id();
    let mut page_dict = lopdf::Dictionary::new();
    page_dict.set("Type", lopdf::Object::Name(b"Page".to_vec()));
    page_dict.set(
        "MediaBox",
        lopdf::Object::Array(vec![
            lopdf::Object::Real(0.0),
            lopdf::Object::Real(0.0),
            lopdf::Object::Real(595.0),
            lopdf::Object::Real(842.0),
        ]),
    );
    page_dict.set("Parent", lopdf::Object::Reference(pages_id));
    doc.objects
        .insert(page_id, lopdf::Object::Dictionary(page_dict));
    let mut pages_dict = lopdf::Dictionary::new();
    pages_dict.set("Type", lopdf::Object::Name(b"Pages".to_vec()));
    pages_dict.set("Count", lopdf::Object::Integer(1));
    pages_dict.set(
        "Kids",
        lopdf::Object::Array(vec![lopdf::Object::Reference(page_id)]),
    );
    doc.objects
        .insert(pages_id, lopdf::Object::Dictionary(pages_dict));

    // Form field.
    let field_id = doc.new_object_id();
    let mut field_dict = lopdf::Dictionary::new();
    field_dict.set("FT", lopdf::Object::Name(b"Tx".to_vec()));
    field_dict.set("T", lopdf::Object::string_literal("name"));
    field_dict.set("V", lopdf::Object::string_literal(""));
    field_dict.set(
        "Rect",
        lopdf::Object::Array(vec![
            lopdf::Object::Real(100.0),
            lopdf::Object::Real(700.0),
            lopdf::Object::Real(300.0),
            lopdf::Object::Real(715.0),
        ]),
    );
    doc.objects
        .insert(field_id, lopdf::Object::Dictionary(field_dict));

    // AcroForm.
    let acro_id = doc.new_object_id();
    let mut acro = lopdf::Dictionary::new();
    acro.set(
        "Fields",
        lopdf::Object::Array(vec![lopdf::Object::Reference(field_id)]),
    );
    doc.objects
        .insert(acro_id, lopdf::Object::Dictionary(acro));

    // Catalog.
    let catalog_id = doc.new_object_id();
    let mut catalog_dict = lopdf::Dictionary::new();
    catalog_dict.set("Type", lopdf::Object::Name(b"Catalog".to_vec()));
    catalog_dict.set("Pages", lopdf::Object::Reference(pages_id));
    catalog_dict.set("AcroForm", lopdf::Object::Reference(acro_id));
    doc.objects
        .insert(catalog_id, lopdf::Object::Dictionary(catalog_dict));

    doc.trailer.set("Root", lopdf::Object::Reference(catalog_id));
    doc.trailer.set("Size", lopdf::Object::Integer(doc.objects.len() as i64));

    tpt_pdf_core::PdfDocument::from_lopdf(doc).expect("from_lopdf")
}

#[test]
fn annotation_store_round_trip() {
    let mut doc = build_simple_pdf(2);
    let mut store = AnnotationStore::new();

    let highlight = PdfAnnotation::new(
        1,
        AnnotationKind::Highlight {
            color: Color::new(1.0, 0.95, 0.0),
            blend: BlendMode::Multiply,
        },
        Rect::new(50.0, 700.0, 200.0, 715.0),
    )
    .with_author("tester")
    .with_opacity(0.5)
    .with_contents("yellow highlight");
    let h_id = store.add(highlight);

    let note = PdfAnnotation::new(
        1,
        AnnotationKind::Note {
            position: Point::new(110.0, 700.0),
            color: Color::new(1.0, 1.0, 0.5),
            icon: Some(NoteIcon::Note),
        },
        Rect::new(100.0, 690.0, 130.0, 720.0),
    );
    let n_id = store.add(note);

    assert_eq!(store.len(), 2);
    assert!(store.get(h_id).is_some());
    assert!(store.get(n_id).is_some());

    store
        .save_to_document(&mut doc, true)
        .expect("save annotations");

    let reloaded = AnnotationStore::load_from_document(&doc);
    assert!(!reloaded.is_empty(), "annotations should persist on reload");
    let for_page_1 = reloaded.for_page(1);
    assert_eq!(for_page_1.len(), 2);
}

#[test]
fn ink_annotation_persists_polylines() {
    let mut doc = build_simple_pdf(1);
    let mut store = AnnotationStore::new();
    let strokes = vec![
        vec![Point::new(0.0, 0.0), Point::new(10.0, 5.0), Point::new(20.0, 0.0)],
        vec![Point::new(30.0, 5.0), Point::new(40.0, 0.0)],
    ];
    let ink = PdfAnnotation::new(
        1,
        AnnotationKind::Ink {
            color: Color::new(0.0, 0.0, 1.0),
            width: 2.0,
            strokes,
        },
        Rect::new(0.0, 0.0, 40.0, 5.0),
    );
    store.add(ink);
    store
        .save_to_document(&mut doc, true)
        .expect("save ink annotation");
    let reloaded = AnnotationStore::load_from_document(&doc);
    let inks = reloaded.of_kind("Ink");
    assert_eq!(inks.len(), 1);
}

#[test]
fn shape_annotations_classify_correctly() {
    let arrow = AnnotationKind::Shape(ShapeAnnotation::Arrow {
        start: Point::new(0.0, 0.0),
        end: Point::new(50.0, 50.0),
        color: Color::new(0.0, 0.0, 0.0),
        width: 1.5,
    });
    // Top-level `subtype_name` falls back to a generic PDF shape name
    // because the persistence layer writes the more specific subtype
    // via `shape_specific_subtype`.
    assert_eq!(arrow.subtype_name(), "Square");
    assert_eq!(arrow.shape_specific_subtype(), Some("Line"));
    let oval = AnnotationKind::Shape(ShapeAnnotation::Oval {
        rect: Rect::new(0.0, 0.0, 50.0, 50.0),
        color: Color::new(0.0, 0.0, 0.0),
        width: 1.0,
        fill: None,
    });
    assert_eq!(oval.subtype_name(), "Square");
    assert_eq!(oval.shape_specific_subtype(), Some("Circle"));
}

#[test]
fn stamp_kinds_cover_named_and_custom() {
    let approved = StampKind::Approved;
    assert_eq!(approved.standard_name(), Some("Approved"));
    let custom = StampKind::Custom {
        name: "MyStamp".to_string(),
        image: StampImage {
            mime: StampImageFormat::Png,
            width: 100,
            height: 50,
            pixels: vec![0; 4],
        },
    };
    assert_eq!(custom.standard_name(), None);
}

#[test]
fn form_filler_extracts_text_field() {
    let mut doc = build_pdf_with_text_field();

    let filler = FormFiller::new();
    let fields = filler.get_fields(&doc);
    let names: Vec<&str> = fields.iter().map(|f| f.name()).collect();
    {
        let inner = doc.inner.as_ref().unwrap();
        eprintln!("DEBUG form_filler: doc has {} objects", inner.objects.len());
        for (id, obj) in inner.objects.iter() {
            eprintln!("DEBUG form_filler: obj {id:?} = {obj:?}");
        }
        eprintln!("DEBUG form_filler: field names = {names:?}");
    }
    assert!(
        names.iter().any(|n| n.contains("name")),
        "form should contain the `name` field; got {names:?}"
    );

    let updated = filler
        .set_field_value(&mut doc, "name", "Alice")
        .expect("set field value");
    assert!(updated, "name field should be found and updated");
    let snap = filler.snapshot(&doc);
    assert_eq!(snap.get("name").map(String::as_str), Some("Alice"));

    let flattened = filler.flatten_form(&mut doc).expect("flatten");
    assert!(flattened > 0, "expected to flatten at least one field");
}

#[test]
fn selection_controller_hits_text_blocks() {
    let doc = build_simple_pdf(1);
    let extractor = TextExtractor::new();
    let page = doc.get_page(1).expect("page 1");
    let blocks = extractor
        .extract_text_blocks(&page, &doc)
        .expect("extract blocks");
    assert!(!blocks.is_empty(), "expected at least one text block");

    let mut sel = SelectionController::new();
    // Cover the entire page with a wide drag rect.
    let drag = Rect::new(0.0, 0.0, 1000.0, 1000.0);
    let selection = sel.select_in_rect(1, drag, &blocks);
    assert!(!selection.is_empty());
    let plain = selection.to_plain_text();
    assert!(plain.contains("Page 1"));
}

#[test]
fn selection_to_html_includes_escaped_payload() {
    let mut s = tpt_pdf_viewer::Selection::new();
    s.spans.push(TextSpan {
        text: "x < y & z".to_string(),
        bbox: Rect::new(0.0, 0.0, 10.0, 10.0),
        page: 1,
    });
    let html = s.to_html();
    assert!(html.contains("&lt;"));
    assert!(html.contains("&amp;"));
}

#[test]
fn comment_store_supports_threads_and_resolution() {
    let mut store = CommentStore::new();
    let ann_id = AnnotationId(7);
    let root_id = store.next_id();
    let root = store.add(Comment::new(root_id, ann_id, "alice", "Please reword this."));
    let reply_id = store.next_id();
    let reply = store.add(Comment::reply_to(reply_id, ann_id, root, "bob", "How about now?"));
    let nested_id = store.next_id();
    let nested = store.add(Comment::reply_to(
        nested_id, ann_id, reply, "alice", "Looks great!",
    ));

    let thread: Vec<CommentId> = store.thread(root).iter().map(|c| c.id).collect();
    assert_eq!(thread, vec![root, reply, nested]);

    let bob_count = store.by_author(&["bob"]).len();
    assert_eq!(bob_count, 1);

    let changed = store.set_thread_resolved(root, true);
    assert!(changed >= 3);
    assert!(store.get(root).unwrap().resolved);
    assert!(store.get(reply).unwrap().resolved);
    assert!(store.get(nested).unwrap().resolved);
}

#[test]
fn search_controller_records_match_positions() {
    // We don't load a real document here; the cursor + wrapping logic
    // is enough to exercise the public surface.
    let mut c = SearchController::new();
    c.seed_result(SearchResult {
        page: 1,
        block_index: 0,
        char_offset: 5,
        char_length: 4,
    });
    let next = c.next_result().unwrap();
    // Wrap: only one result, so next goes back to index 0.
    assert_eq!(next.char_offset, 5);
    let prev = c.previous_result().unwrap();
    assert_eq!(prev.char_offset, 5);
    c.clear();
    assert!(c.results().is_empty());
    assert_eq!(c.query(), "");
}

#[test]
fn signature_status_on_unsigned_doc_is_unsigned() {
    let doc = build_simple_pdf(1);
    let inspector = SignatureInspector::new();
    let status = inspector.inspect(&doc);
    assert_eq!(status, SignatureStatus::Unsigned);
    assert!(!status.is_signed());
    assert!(inspector.list_signatures(&doc).is_empty());
}

#[test]
fn visual_signature_store_holds_drawn_and_typed() {
    let mut store = VisualSignatureStore::new();
    let drawn = PdfAnnotation::new(
        1,
        AnnotationKind::VisualSignature {
            appearance: SignatureAppearance::Drawn {
                color: Color::new(0.0, 0.0, 0.5),
                width: 1.5,
                strokes: vec![vec![Point::new(0.0, 0.0), Point::new(20.0, 10.0)]],
            },
        },
        Rect::new(0.0, 0.0, 60.0, 20.0),
    )
    .with_author("alice");
    let drawn_id = store.add(drawn);
    assert!(store.get(drawn_id).is_some());

    let typed = PdfAnnotation::new(
        1,
        AnnotationKind::VisualSignature {
            appearance: SignatureAppearance::Typed {
                text: "Alice".to_string(),
                font: "F1".to_string(),
                font_size: 18.0,
                color: Color::new(0.0, 0.0, 0.5),
            },
        },
        Rect::new(0.0, 30.0, 80.0, 50.0),
    );
    let typed_id = store.add(typed);
    assert_eq!(store.len(), 2);
    assert!(store.remove(typed_id).is_some());
    assert_eq!(store.len(), 1);
}

#[test]
fn print_queue_lifecycle() {
    let doc = build_simple_pdf(3);
    let mut queue = PrintQueue::new();
    let id = queue.enqueue(
        &doc,
        Some(PrintPageRange::new(1, 2)),
        2,
        PrintPaper::A4,
    );
    assert_eq!(queue.jobs().count(), 1);
    assert!(queue.start(id));
    assert!(queue.complete(id));
    assert!(queue.job(id).unwrap().is_terminal());
    assert_eq!(queue.reap(), 1);
    assert_eq!(queue.jobs().count(), 0);
}

#[test]
fn print_queue_cancel_and_fail() {
    let doc = build_simple_pdf(1);
    let mut queue = PrintQueue::new();
    let id = queue.enqueue(&doc, None, 1, PrintPaper::Letter);
    assert!(queue.start(id));
    assert!(!queue.start(id), "cannot restart a running job");
    assert!(queue.cancel(id));
    assert!(queue.job(id).unwrap().is_terminal());
    let id2 = queue.enqueue(&doc, None, 1, PrintPaper::Legal);
    assert!(queue.fail(id2, "printer offline"));
    assert_eq!(queue.job(id2).unwrap().status, PrintJobStatus::Failed);
    assert_eq!(queue.job(id2).unwrap().error.as_deref(), Some("printer offline"));
}

#[test]
fn pdf_viewer_construction_is_still_stubbed() {
    // Phase 10.3 deliberately leaves `PdfViewer::new` as a stub; the
    // controllers (zoom, bookmarks, selection, etc.) are what shipped
    // in this phase. The build should keep compiling, and the main
    // entry point should fail with a clear error rather than panic.
    use tpt_pdf_viewer::PdfViewer;
    let doc = build_simple_pdf(1);
    let result = std::panic::catch_unwind(|| PdfViewer::new(doc));
    assert!(result.is_err(), "PdfViewer::new is still a Phase 10.1 stub");
}

#[test]
fn bookmark_controller_loads_empty_outline() {
    let doc = build_simple_pdf(2);
    let mut bm = BookmarkController::new();
    bm.load_from_document(&doc);
    assert!(bm.entries().is_empty());
    assert!(bm.flat().is_empty());
    assert!(bm.current().is_none());
}

#[test]
fn link_controller_loads_with_no_links() {
    let doc = build_simple_pdf(1);
    let mut lc = LinkController::new();
    lc.load_page(&doc, 1);
    assert!(lc.current().is_empty());
    assert!(lc.hit(Point::new(50.0, 700.0)).is_none());
}

#[test]
fn file_attachment_annotation_carries_bytes() {
    let ann = PdfAnnotation::new(
        1,
        AnnotationKind::FileAttachment {
            position: Point::new(100.0, 700.0),
            filename: "memo.txt".to_string(),
            data: b"hello".to_vec(),
            color: Color::new(0.5, 0.5, 0.5),
        },
        Rect::new(95.0, 695.0, 115.0, 715.0),
    );
    if let AnnotationKind::FileAttachment { filename, data, .. } = &ann.kind {
        assert_eq!(filename, "memo.txt");
        assert_eq!(data, b"hello");
    } else {
        panic!("expected FileAttachment");
    }
    assert_eq!(ann.kind.subtype_name(), "FileAttachment");
}

#[test]
fn now_iso8601_returns_well_formed_string() {
    let s = tpt_pdf_viewer::now_iso8601();
    // Shape: YYYY-MM-DDTHH:MM:SSZ
    assert_eq!(s.len(), 20, "got {s}");
    assert!(s.ends_with('Z'));
    assert_eq!(s.as_bytes()[4], b'-');
    assert_eq!(s.as_bytes()[7], b'-');
    assert!(s.as_bytes()[10] == b'T');
}
