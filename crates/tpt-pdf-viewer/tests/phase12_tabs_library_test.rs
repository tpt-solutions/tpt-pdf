//! Phase 10.5 / 10.7 — library-wide text search and multi-document tabs.

use std::path::PathBuf;

use tpt_pdf_viewer::{
    extras::{DocumentLibrary, LibraryEntry},
    fixtures, KeyAction, TabbedViewer,
};

fn write_fixture(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("phase12");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn library_search_finds_text_across_files_and_reports_unreadable_ones() {
    let readable = write_fixture("simple_for_library.pdf", &fixtures::simple());
    let missing = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("phase12/does_not_exist.pdf");

    let mut lib = DocumentLibrary::new();
    lib.add(LibraryEntry::new(readable.clone(), "simple"));
    lib.add(LibraryEntry::new(missing.clone(), "missing"));

    let report = lib.search_text("simple fixture");
    assert!(
        report
            .hits
            .iter()
            .any(|h| h.path == readable && h.page_1_indexed == 1),
        "expected a hit in the readable file: {:?}",
        report.hits
    );
    assert_eq!(report.unreadable, vec![missing]);

    // No match in any file: no hits, and the unreadable list is unchanged.
    let none = lib.search_text("zzz-not-in-any-file");
    assert!(none.hits.is_empty());
    assert_eq!(none.unreadable.len(), 1);
}

#[test]
fn tabs_open_switch_and_close_keep_viewers_aligned() {
    let a = write_fixture("tab_a.pdf", &fixtures::simple());
    let b = write_fixture("tab_b.pdf", &fixtures::multi_page(3));

    let mut tabs = TabbedViewer::new();
    assert!(tabs.is_empty());
    assert_eq!(tabs.open_file(&a).unwrap(), 0);
    assert_eq!(tabs.open_file(&b).unwrap(), 1);
    assert_eq!(tabs.len(), 2);
    // The newest tab is active, and its viewer shows its own document.
    assert_eq!(tabs.active_index(), Some(1));
    assert_eq!(tabs.active().unwrap().page_count(), 3);

    // Ctrl+Tab and Ctrl+Shift+Tab walk the tabs and wrap.
    assert!(tabs.apply_tab_action(KeyAction::NextTab));
    assert_eq!(tabs.active_index(), Some(0));
    assert_eq!(tabs.active().unwrap().page_count(), 1);
    assert!(tabs.apply_tab_action(KeyAction::PreviousTab));
    assert_eq!(tabs.active_index(), Some(1));

    // Ctrl+w closes the active tab; the remaining viewer is the one that stays.
    assert!(tabs.apply_tab_action(KeyAction::CloseTab));
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs.tabs().len(), 1);
    assert_eq!(tabs.active().unwrap().page_count(), 1);
    assert_eq!(tabs.tabs()[0].path, a);
}

#[test]
fn a_failed_open_adds_no_tab() {
    let mut tabs = TabbedViewer::new();
    let missing = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("phase12/nope.pdf");
    assert!(tabs.open_file(&missing).is_err());
    assert!(tabs.is_empty());
    assert!(tabs.tabs().is_empty());
}

// ------------------------------------------------- tiles and lazy loading

#[test]
fn lazy_loading_evicts_pages_far_from_the_current_page() {
    use std::time::Duration;
    let doc = tpt_pdf_core::PdfDocument::load(&fixtures::multi_page(10)).unwrap();
    let mut v = tpt_pdf_viewer::PdfViewer::new(doc).unwrap();
    v.render_current(Duration::from_secs(10))
        .expect("render page 1");
    assert!(
        v.is_page_cached(1),
        "page 1 should be cached after rendering"
    );

    // Jump far away: page 1 is outside the window and must be evicted.
    v.goto_page(8).unwrap();
    assert!(!v.is_page_cached(1), "page 1 should have been evicted");
}

#[test]
fn tiles_cover_the_viewport_only_at_high_zoom() {
    use std::time::Duration;
    let doc = tpt_pdf_core::PdfDocument::load(&fixtures::simple()).unwrap();
    let mut v = tpt_pdf_viewer::PdfViewer::new(doc).unwrap();

    // A 2000 x 2000 window holds the page at 100%: no tiles.
    v.resize(2000, 2000);
    assert!(v
        .render_visible_tiles(256, Duration::from_secs(5))
        .unwrap()
        .is_empty());

    // At 2x the page (1632 x 2112 px) is larger than a 1000 x 1000 window:
    // visible tiles come back,
    // each with its position and a bitmap of the tile's size.
    v.resize(1000, 1000);
    v.set_zoom(2.0);
    // A 5 s timeout: the tiles take milliseconds, so a lost wakeup in the
    // pool shows up as a timeout here.
    let tiles = v.render_visible_tiles(256, Duration::from_secs(5)).unwrap();
    assert!(!tiles.is_empty(), "expected tiles at high zoom");
    for t in &tiles {
        let spec = t.request.tile.expect("tile position");
        assert_eq!(t.bitmap.width, spec.width);
        assert_eq!(t.bitmap.height, spec.height);
    }
}

#[test]
fn region_render_matches_the_same_crop_of_the_full_page() {
    use tpt_pdf_render::page::PageRenderer;
    let doc = tpt_pdf_core::PdfDocument::load(&fixtures::simple()).unwrap();
    let page = doc.get_page(1).unwrap();
    let renderer = PageRenderer::new();
    let full = renderer.render_to_bitmap(&doc, &page, 96.0).unwrap();
    let (x, y, w, h) = (37u32, 41u32, 150u32, 90u32);
    let region = renderer
        .render_region(&doc, &page, 96.0, (x, y, w, h))
        .unwrap();
    assert_eq!((region.width, region.height), (w, h));
    for row in 0..h {
        for col in 0..w {
            let fi = (((y + row) * full.width + (x + col)) * 4) as usize;
            let ri = ((row * w + col) * 4) as usize;
            assert_eq!(
                &region.data[ri..ri + 4],
                &full.data[fi..fi + 4],
                "pixel ({col},{row}) differs"
            );
        }
    }
}
