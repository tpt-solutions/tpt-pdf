//! Phase 10.2 / 10.3 / 10.5 / 10.7 wiring tests: search stepping, the
//! comment review panel, the stamp library, undo/redo through `PdfViewer`,
//! keymap actions, page history with link following, and the sign-request
//! sidecar file.

use tpt_pdf_core::PdfDocument;
use tpt_pdf_viewer::{
    apply_action, fixtures, sign_request_sidecar_path, write_sign_request, CommentFilter,
    KeyAction, LinkTarget, OverlayAnnotation, PdfViewer, SearchHit, SearchSession, STAMP_LIBRARY,
};

fn viewer_with_pages(n: usize) -> PdfViewer {
    let doc = PdfDocument::load(&fixtures::multi_page(n)).expect("load multi-page fixture");
    PdfViewer::new(doc).expect("viewer")
}

fn hit(page: usize, offset: usize) -> SearchHit {
    SearchHit {
        page_1_indexed: page,
        char_offset: offset,
        length: 3,
        context: String::new(),
    }
}

// ---------------------------------------------------------------- search

#[test]
fn search_session_steps_forward_and_wraps() {
    let mut s = SearchSession::new(vec![hit(1, 0), hit(2, 5), hit(3, 9)]);
    assert_eq!(s.current_index(), None);
    assert_eq!(s.next_hit().map(|h| h.page_1_indexed), Some(1));
    assert_eq!(s.next_hit().map(|h| h.page_1_indexed), Some(2));
    assert_eq!(s.next_hit().map(|h| h.page_1_indexed), Some(3));
    // Wraps from the last hit back to the first.
    assert_eq!(s.next_hit().map(|h| h.page_1_indexed), Some(1));
}

#[test]
fn search_session_steps_backward_and_wraps() {
    let mut s = SearchSession::new(vec![hit(1, 0), hit(2, 5), hit(3, 9)]);
    // The first backward step from "no current hit" lands on the last hit.
    assert_eq!(s.prev_hit().map(|h| h.page_1_indexed), Some(3));
    assert_eq!(s.prev_hit().map(|h| h.page_1_indexed), Some(2));
    assert_eq!(s.prev_hit().map(|h| h.page_1_indexed), Some(1));
    assert_eq!(s.prev_hit().map(|h| h.page_1_indexed), Some(3));
}

#[test]
fn search_session_empty_returns_none() {
    let mut s = SearchSession::new(Vec::new());
    assert!(s.is_empty());
    assert!(s.next_hit().is_none());
    assert!(s.prev_hit().is_none());
    assert!(s.current().is_none());
}

#[test]
fn search_session_filters_hits_by_page() {
    let s = SearchSession::new(vec![hit(1, 0), hit(2, 5), hit(2, 40)]);
    assert_eq!(s.hits_on_page(2).len(), 2);
    assert_eq!(s.hits_on_page(7).len(), 0);
}

// ------------------------------------------------------- comment review panel

#[test]
fn comment_panel_filters_by_author_page_and_resolution() {
    let mut v = viewer_with_pages(3);
    let o = v.overlay_mut();
    let a = o.add_comment(
        1,
        Some([10.0, 10.0, 50.0, 30.0]),
        "check this",
        "alice",
        100,
    );
    let b = o.add_comment(2, None, "page note", "bob", 200);
    let c = o.add_comment(1, None, "follow up", "alice", 300);
    assert!(o.set_comment_resolved(a, true));
    assert!(o.add_comment_reply(c, "done", "bob", 400).is_some());

    let all = o.comment_panel(&CommentFilter::default());
    assert_eq!(all.len(), 3);
    // Oldest first.
    assert_eq!(
        all.iter().map(|r| r.index).collect::<Vec<_>>(),
        vec![a, b, c]
    );
    assert_eq!(all[2].reply_count, 1);

    let alice = o.comment_panel(&CommentFilter {
        author: Some("alice".into()),
        ..Default::default()
    });
    assert_eq!(alice.len(), 2);

    let open_on_page_1 = o.comment_panel(&CommentFilter {
        page_1_indexed: Some(1),
        resolved: Some(false),
        ..Default::default()
    });
    assert_eq!(open_on_page_1.len(), 1);
    assert_eq!(open_on_page_1[0].index, c);
}

#[test]
fn comment_jump_target_reports_page_and_anchor() {
    let mut v = viewer_with_pages(3);
    let o = v.overlay_mut();
    let anchored = o.add_comment(2, Some([1.0, 2.0, 3.0, 4.0]), "x", "alice", 1);
    let page_level = o.add_comment(3, None, "y", "alice", 2);
    assert_eq!(
        o.comment_jump_target(anchored),
        Some((2, Some([1.0, 2.0, 3.0, 4.0])))
    );
    assert_eq!(o.comment_jump_target(page_level), Some((3, None)));
    // Not a comment: a stamp at index 0 is rejected.
    let stamp = OverlayAnnotation::library_stamp(1, [0.0; 4], "Draft", None).unwrap();
    let idx = o.push_annotation(stamp) as usize;
    assert_eq!(o.comment_jump_target(idx), None);
    assert!(!o.set_comment_resolved(idx, true));
    assert!(o.add_comment_reply(idx, "nope", "a", 0).is_none());
}

// ------------------------------------------------------------ stamp library

#[test]
fn stamp_library_accepts_only_library_names() {
    assert!(STAMP_LIBRARY.contains(&"Approved"));
    assert!(OverlayAnnotation::library_stamp(1, [0.0; 4], "Approved", None).is_some());
    assert!(OverlayAnnotation::library_stamp(1, [0.0; 4], "Bogus", None).is_none());
    match OverlayAnnotation::library_stamp(2, [1.0; 4], "Void", Some("carol".into())) {
        Some(OverlayAnnotation::Stamp {
            page_1_indexed,
            name,
            author,
            custom_image,
            ..
        }) => {
            assert_eq!(page_1_indexed, 2);
            assert_eq!(name, "Void");
            assert_eq!(author.as_deref(), Some("carol"));
            assert!(custom_image.is_none());
        }
        other => panic!("expected a stamp, got {other:?}"),
    }
}

// ------------------------------------------------------- undo through viewer

#[test]
fn edit_overlay_undo_and_redo() {
    let mut v = viewer_with_pages(2);
    assert!(!v.can_undo_edit());

    let stamp = OverlayAnnotation::library_stamp(1, [0.0; 4], "Draft", None).unwrap();
    v.edit_overlay("add draft stamp", |o| {
        o.push_annotation(stamp);
    });
    assert_eq!(v.overlay().annotations().len(), 1);
    assert!(v.can_undo_edit());

    assert_eq!(v.undo_edit().as_deref(), Some("add draft stamp"));
    assert!(v.overlay().annotations().is_empty());
    assert!(v.can_redo_edit());

    assert_eq!(v.redo_edit().as_deref(), Some("add draft stamp"));
    assert_eq!(v.overlay().annotations().len(), 1);
    assert!(!v.can_redo_edit());
    assert!(v.undo_edit().is_some());
    assert!(v.overlay().annotations().is_empty());
}

#[test]
fn new_edit_discards_redo_steps() {
    let mut v = viewer_with_pages(1);
    v.edit_overlay("first", |o| {
        o.add_comment(1, None, "a", "x", 1);
    });
    v.undo_edit();
    assert!(v.can_redo_edit());
    v.edit_overlay("second", |o| {
        o.add_comment(1, None, "b", "x", 2);
    });
    assert!(!v.can_redo_edit());
}

#[test]
fn undo_and_redo_keymap_actions_drive_the_stack() {
    let mut v = viewer_with_pages(1);
    assert!(
        !apply_action(&mut v, KeyAction::Undo),
        "nothing to undo yet"
    );
    v.edit_overlay("note", |o| {
        o.add_comment(1, None, "a", "x", 1);
    });
    assert!(apply_action(&mut v, KeyAction::Undo));
    assert!(v.overlay().annotations().is_empty());
    assert!(apply_action(&mut v, KeyAction::Redo));
    assert_eq!(v.overlay().annotations().len(), 1);
    // Find is embedder-owned, so the viewer reports no state change.
    assert!(!apply_action(&mut v, KeyAction::Find));
}

// ----------------------------------------------------- history and links

#[test]
fn history_back_and_forward_restore_pages() {
    let mut v = viewer_with_pages(5);
    assert_eq!(v.current_page(), 0);
    v.navigate_to(2).unwrap();
    v.navigate_to(4).unwrap();
    assert_eq!(v.current_page(), 4);

    assert!(v.history_back());
    assert_eq!(v.current_page(), 2);
    assert!(v.history_back());
    assert_eq!(v.current_page(), 0);
    assert!(!v.history_back(), "start of history");

    assert!(v.history_forward());
    assert_eq!(v.current_page(), 2);
    assert!(v.history_forward());
    assert_eq!(v.current_page(), 4);
    assert!(!v.history_forward());
}

#[test]
fn navigate_to_out_of_range_records_nothing() {
    let mut v = viewer_with_pages(2);
    assert!(v.navigate_to(9).is_err());
    assert_eq!(v.current_page(), 0);
    assert!(!v.can_history_back());
}

#[test]
fn follow_link_navigates_internal_and_ignores_external() {
    let mut v = viewer_with_pages(5);
    // Link targets are 1-indexed.
    assert!(v.follow_link(&LinkTarget::Internal(3)).unwrap());
    assert_eq!(v.current_page(), 2);
    assert!(v.can_history_back());

    assert!(!v
        .follow_link(&LinkTarget::External("https://example.com".into()))
        .unwrap());
    assert!(!v.follow_link(&LinkTarget::File("x.pdf".into())).unwrap());
    assert_eq!(v.current_page(), 2, "external links do not move the viewer");
}

// ---------------------------------------------------- sign-request sidecar

#[test]
fn write_sign_request_creates_sidecar_next_to_pdf() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("phase11_sign");
    std::fs::create_dir_all(&dir).unwrap();
    let pdf = dir.join("contract.pdf");
    std::fs::write(&pdf, fixtures::simple()).unwrap();

    let expected = sign_request_sidecar_path(&pdf);
    assert!(expected
        .to_string_lossy()
        .ends_with("contract.pdf.sign-request.json"));

    let written = write_sign_request(
        &pdf,
        1,
        [72.0, 72.0, 240.0, 120.0],
        "signer@example.com",
        None,
    )
    .expect("write sign request");
    assert_eq!(written, expected);
    let json = std::fs::read_to_string(&written).expect("read sidecar");
    assert!(json.contains("\"document_sha256\""));
    assert!(json.contains("signer@example.com"));
}

// ------------------------------------------------------------- prefetch

#[test]
fn prefetch_neighbours_renders_pages_around_the_current_page() {
    let mut v = viewer_with_pages(5);
    v.navigate_to(2).unwrap(); // current page is 3 (1-indexed)
    let queued = v.prefetch_neighbours(2);
    assert_eq!(queued, 2, "two neighbours requested");

    // Background workers fill the cache; wait for both neighbours.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !(v.is_page_cached(2) && v.is_page_cached(4)) {
        assert!(
            std::time::Instant::now() < deadline,
            "prefetch did not complete"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // Prefetching again skips pages that are already cached.
    assert_eq!(v.prefetch_neighbours(2), 0);
}

// ------------------------------------------------------- search highlights

fn pdf_with_content(content: &str) -> Vec<u8> {
    use lopdf::{Dictionary, Document, Object, Stream};
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(Dictionary::new(), content.as_bytes().to_vec()));
    let mut font = Dictionary::new();
    font.set("Type", Object::Name(b"Font".to_vec()));
    font.set("Subtype", Object::Name(b"Type1".to_vec()));
    font.set("BaseFont", Object::Name(b"Courier".to_vec()));
    let font_id = doc.add_object(font);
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
    page.set("Contents", Object::Reference(content_id));
    page.set("Resources", Object::Dictionary(resources));
    let page_id = doc.add_object(page);
    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
    pages.set("Count", Object::Integer(1));
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let catalog_id = doc.add_object(catalog);
    doc.trailer.set("Root", Object::Reference(catalog_id));
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn search_highlight_sits_inside_the_matched_text_block() {
    // "Hello World" starts at x = 100, y = 700, 12 pt Courier.
    let bytes = pdf_with_content("BT /F1 12 Tf 100 700 Td (Hello World) Tj ET");
    let doc = PdfDocument::load(&bytes).unwrap();
    let rects = tpt_pdf_viewer::search::highlight_rects(&doc, 1, "world").unwrap();
    assert_eq!(rects.len(), 1, "one match: {rects:?}");
    let [x1, y1, x2, y2] = rects[0];
    // The block spans x = 100..166 (11 characters at 6 pt). "World" starts at
    // character 6, so its estimated span is 136..166.
    // Courier is 600 units per glyph, so at 12 pt each glyph is 7.2 pt.
    // "World" starts at glyph 6: 100 + 6 * 7.2 = 143.2, and ends at 179.2.
    assert!((x1 - 143.2).abs() < 1e-6, "x1 = {x1}");
    assert!((x2 - 179.2).abs() < 1e-6, "x2 = {x2}");
    assert!(
        y1 <= 700.0 && y2 >= 700.0,
        "vertical span {y1}..{y2} must include the baseline"
    );
    // Case-insensitive, one rectangle per match: "Hello World" has three l's.
    let ls = tpt_pdf_viewer::search::highlight_rects(&doc, 1, "L").unwrap();
    assert_eq!(ls.len(), 3, "{ls:?}");
    // Missing text gives no rectangles.
    assert!(tpt_pdf_viewer::search::highlight_rects(&doc, 1, "zzz")
        .unwrap()
        .is_empty());
}

// ------------------------------------------------- table overlay, real table

#[test]
fn table_overlay_finds_a_real_text_grid() {
    // 3 x 3 grid of short cell texts on aligned baselines, 100 pt apart in x
    // and 30 pt apart in y, with ruled lines drawn between them.
    let mut content = String::new();
    let labels = [["A1", "B1", "C1"], ["A2", "B2", "C2"], ["A3", "B3", "C3"]];
    for (r, row) in labels.iter().enumerate() {
        for (c, label) in row.iter().enumerate() {
            let x = 100 + c * 100;
            let y = 600 - r * 30;
            content.push_str(&format!("BT /F1 12 Tf {x} {y} Td ({label}) Tj ET\n"));
        }
    }
    for r in 0..=3 {
        let y = 590 - r * 30;
        content.push_str(&format!("100 {y} m 400 {y} l S\n"));
    }
    let bytes = pdf_with_content(&content);
    let doc = PdfDocument::load(&bytes).unwrap();
    let (bitmap, cells) = tpt_pdf_viewer::table_grid_preview(&doc, 1, 72.0).unwrap();
    assert!(
        cells >= 9,
        "expected at least the 9 cells of the grid, got {cells}"
    );
    assert_eq!(bitmap.width, 612);
    assert_eq!(bitmap.height, 792);
    // Some overlay colour must be present.
    let magenta = (0..bitmap.data.len() / 4)
        .filter(|i| bitmap.data[i * 4..i * 4 + 4] == tpt_pdf_viewer::GRID_RGBA)
        .count();
    assert!(magenta > 0, "no overlay pixels drawn");
}
