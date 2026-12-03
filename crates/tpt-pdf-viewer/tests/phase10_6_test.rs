//! Phase 10.6 — manual measurement tool integration tests.
//!
//! Drives the `PdfViewer` measurement entry points against PDFs built
//! on the fly. Exercises the controller state machine, the per-page
//! measurement set, calibration persistence keyed by document, and
//! the formatting helpers that a UI would call to render a readout.

use lopdf::{Dictionary, Document, Object, Stream as LoStream};
use tpt_pdf_core::PdfDocument;
use tpt_pdf_render::PageRenderer;
use tpt_pdf_viewer::{
    format_length, measurement::AutoSnapper, to_geojson, Calibration, Measurement,
    MeasurementController, MeasurementKind, MeasurementSet, PdfViewer, Unit,
};

fn build_two_page_pdf() -> Vec<u8> {
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let mut page_ids = Vec::new();
    for text in ["page 1", "page 2"] {
        let content = format!(
            "BT /F1 18 Tf 72 720 Td ({}) Tj ET",
            text.replace('\\', "\\\\").replace(')', "\\)")
        )
        .into_bytes();
        let mut font = Dictionary::new();
        font.set("Type", Object::Name(b"Font".to_vec()));
        font.set("Subtype", Object::Name(b"Type1".to_vec()));
        font.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
        let font_id = doc.add_object(Object::Dictionary(font));
        let mut fonts = Dictionary::new();
        fonts.set("F1", Object::Reference(font_id));
        let mut resources = Dictionary::new();
        resources.set("Font", Object::Dictionary(fonts));
        let content_id = doc.add_object(LoStream::new(Dictionary::new(), content));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
        );
        page.set("Resources", Object::Dictionary(resources));
        page.set("Contents", Object::Reference(content_id));
        let page_id = doc.add_object(Object::Dictionary(page));
        page_ids.push(page_id);
    }
    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Count", Object::Integer(page_ids.len() as i64));
    pages.set(
        "Kids",
        Object::Array(page_ids.iter().map(|id| Object::Reference(*id)).collect()),
    );
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let catalog_id = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(catalog_id));
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

fn make_viewer() -> PdfViewer {
    let bytes = build_two_page_pdf();
    let doc = PdfDocument::load(&bytes).expect("parse");
    PdfViewer::new(doc).expect("viewer")
}

#[test]
fn segment_two_clicks_via_viewer_commits_one_measurement() {
    let mut v = make_viewer();
    assert!(v.measurement_click(1, [10.0, 10.0]).is_none());
    let idx = v.measurement_click(1, [110.0, 10.0]).expect("commit");
    assert_eq!(idx, 0);
    let set: &MeasurementSet = v.measurement().set();
    assert_eq!(set.len(), 1);
    let m = &set.measurements()[0];
    if let Measurement::Segment { rect, .. } = m {
        assert_eq!(*rect, [10.0, 10.0, 110.0, 10.0]);
    } else {
        panic!("expected Segment, got {m:?}");
    }
}

#[test]
fn area_finish_via_viewer_commits_polygon() {
    let mut v = make_viewer();
    v.set_measurement_kind(MeasurementKind::Area);
    v.measurement_click(1, [0.0, 0.0]);
    v.measurement_click(1, [50.0, 0.0]);
    v.measurement_click(1, [50.0, 30.0]);
    v.measurement_click(1, [0.0, 30.0]);
    let idx = v.measurement_finish().expect("finish");
    assert_eq!(idx, 0);
    let m = &v.measurement().set().measurements()[0];
    if let Measurement::Area { points, .. } = m {
        assert_eq!(points.len(), 4);
        assert!((m.area_points_sq().unwrap() - 1500.0).abs() < 1e-9);
    } else {
        panic!("expected Area, got {m:?}");
    }
}

#[test]
fn calibration_persists_across_documents() {
    let mut v = make_viewer();
    v.measurement_calibrate("doc-1", Unit::Millimeter, [0.0, 0.0, 25.4, 0.0], 1.0);
    let cal = v
        .measurement()
        .set()
        .calibration()
        .copied()
        .expect("calibrated");
    assert_eq!(cal.unit, Unit::Millimeter);
    assert!((cal.points_per_unit - 25.4).abs() < 1e-9);

    // 72-pt segment → 72 / 25.4 ≈ 2.835 mm
    v.measurement_click(1, [0.0, 0.0]);
    v.measurement_click(1, [72.0, 0.0]);
    let m = &v.measurement().set().measurements()[0];
    let mm = Unit::Millimeter.from_points(m.length_points(), Some(&cal));
    assert!((mm - 72.0 / 25.4).abs() < 1e-9);
    assert!((mm - 2.834_645_669_291_338_5).abs() < 1e-6);

    // Recall on a different key is a no-op.
    assert!(!v.measurement_recall_calibration("other-doc"));

    // Save under a second key, recall, swap.
    v.measurement_calibrate("doc-1-imperial", Unit::Inch, [0.0, 0.0, 72.0, 0.0], 1.0);
    assert!(v.measurement_recall_calibration("doc-1-imperial"));
    assert_eq!(
        v.measurement().set().calibration().unwrap().unit,
        Unit::Inch
    );
}

#[test]
fn measurements_are_filterable_by_page() {
    let mut v = make_viewer();
    v.measurement_click(1, [0.0, 0.0]);
    v.measurement_click(1, [10.0, 0.0]);
    v.measurement_click(2, [0.0, 0.0]);
    v.measurement_click(2, [20.0, 0.0]);
    let set = v.measurement().set();
    assert_eq!(set.len(), 2);
    assert_eq!(set.measurements_on_page(1).len(), 1);
    assert_eq!(set.measurements_on_page(2).len(), 1);
}

#[test]
fn cancel_drops_in_progress_draft() {
    let mut v = make_viewer();
    v.measurement_click(1, [0.0, 0.0]);
    v.measurement_cancel();
    // No second click → no commit, no measurements.
    assert_eq!(v.measurement().set().len(), 0);
    // Draft is reset, so a fresh click starts a new segment.
    v.measurement_click(1, [10.0, 0.0]);
    v.measurement_click(1, [20.0, 0.0]);
    assert_eq!(v.measurement().set().len(), 1);
}

#[test]
fn finish_without_enough_points_is_noop() {
    let mut v = make_viewer();
    v.set_measurement_kind(MeasurementKind::Polyline);
    v.measurement_click(1, [0.0, 0.0]);
    assert!(v.measurement_finish().is_none());
    assert_eq!(v.measurement().set().len(), 0);
}

#[test]
fn format_length_uses_active_calibration() {
    let mut v = make_viewer();
    v.measurement_calibrate("k", Unit::Inch, [0.0, 0.0, 72.0, 0.0], 1.0);
    v.measurement_click(1, [0.0, 0.0]);
    v.measurement_click(1, [72.0, 0.0]);
    let m = &v.measurement().set().measurements()[0];
    let s = format_length(
        m.length_points(),
        Unit::Inch,
        v.measurement().set().calibration(),
        2,
    );
    assert_eq!(s, "1.00 in");
}

#[test]
fn geojson_export_contains_lines_and_polygons() {
    let mut v = make_viewer();
    v.measurement_click(1, [0.0, 0.0]);
    v.measurement_click(1, [100.0, 0.0]);
    v.set_measurement_kind(MeasurementKind::Area);
    v.measurement_click(2, [0.0, 0.0]);
    v.measurement_click(2, [10.0, 0.0]);
    v.measurement_click(2, [10.0, 10.0]);
    v.measurement_finish();
    let g = to_geojson(v.measurement().set());
    assert_eq!(g.features.len(), 2);
    // LineString for the segment, Polygon for the area.
    let geoms: Vec<&str> = g
        .features
        .iter()
        .map(|f| match &f.geometry {
            tpt_pdf_viewer::GeoJsonGeometry::LineString(_) => "LineString",
            tpt_pdf_viewer::GeoJsonGeometry::Polygon(_) => "Polygon",
        })
        .collect();
    assert!(geoms.contains(&"LineString"));
    assert!(geoms.contains(&"Polygon"));
}

#[test]
fn independent_controller_round_trip() {
    // Sanity check: MeasurementController works without a PdfViewer.
    let mut c = MeasurementController::with_kind(MeasurementKind::Polygon);
    c.click(1, [0.0, 0.0]);
    c.click(1, [4.0, 0.0]);
    c.click(1, [4.0, 3.0]);
    c.click(1, [0.0, 3.0]);
    let idx = c.finish().expect("finish");
    assert_eq!(idx, 0);
    let m = &c.set().measurements()[0];
    if let Measurement::Perimeter { points, .. } = m {
        assert_eq!(points.len(), 4);
        // 4x3 rectangle perimeter = 4 + 3 + 4 + 3 = 14.
        assert!((m.length_points() - 14.0).abs() < 1e-9);
    } else {
        panic!("expected Perimeter, got {m:?}");
    }
}

#[test]
fn calibration_identity_with_no_unit_set() {
    let mut set = MeasurementSet::new();
    // No calibration → identity.
    assert!(set.calibration().is_none());
    set.push_segment(1, [0.0, 0.0, 72.0, 0.0]);
    let pts = set.measurements()[0].length_points();
    let v = Unit::Point.from_points(pts, None);
    assert!((v - 72.0).abs() < 1e-9);

    // Set a millimetre calibration, points in mm = 72 / (72/25.4) = 25.4.
    set.set_calibration(Some(Calibration::default_for(Unit::Millimeter)));
    let mm = Unit::Millimeter.from_points(pts, set.calibration());
    assert!((mm - 25.4).abs() < 1e-9);
}

#[test]
fn autosnap_end_to_end_on_real_pdf() {
    // Build a PDF whose only content stream is two stroked lines so
    // the auto-snap has clean features to lock onto.
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    // Two horizontal lines: y=200 from x=100..300, and y=400 from
    // x=100..300. Snap target: a click just above (300, 400) should
    // resolve to (300, 400).
    let content = b"\
        1 w \
        100 200 m 300 200 l S \
        100 400 m 300 400 l S"
        .to_vec();
    let content_id = doc.add_object(LoStream::new(Dictionary::new(), content));
    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(pages_id));
    page.set(
        "MediaBox",
        Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
    );
    page.set("Contents", Object::Reference(content_id));
    let page_id = doc.add_object(Object::Dictionary(page));
    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Count", Object::Integer(1));
    pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let catalog_id = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(catalog_id));
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();

    let pdf = PdfDocument::load(&buf).unwrap();
    let page = pdf.get_page(1).unwrap();

    // Render and collect geometry, then convert to user space.
    let bitmap = PageRenderer::new()
        .render_to_bitmap(&pdf, &page, 72.0)
        .unwrap();
    let geom = PageRenderer::new()
        .collect_geometry(&pdf, &page, 72.0)
        .unwrap()
        .to_user_space();
    assert!(!geom.paths.is_empty(), "expected captured paths");

    // Snap to the right endpoint of the y=400 line.
    let snapper = AutoSnapper::new(&geom, 5.0);
    let hit = snapper.snap([301.0, 403.0]).expect("should snap");
    match hit {
        tpt_pdf_viewer::measurement::SnapHit::Vertex { user } => {
            assert!((user[0] - 300.0).abs() < 1e-6);
            assert!((user[1] - 400.0).abs() < 1e-6);
        }
        other => panic!("expected Vertex, got {other:?}"),
    }

    // Drive a controller through the snapper end-to-end.
    let mut c = MeasurementController::new();
    c.click_snapped(1, [99.0, 200.0], Some(&snapper));
    c.click_snapped(1, [299.0, 400.0], Some(&snapper));
    assert_eq!(c.set().measurements().len(), 1);
    let m = &c.set().measurements()[0];
    if let Measurement::Segment { rect, .. } = m {
        // Both endpoints should land exactly on the line vertices
        // (100, 200) and (300, 400).
        assert!((rect[0] - 100.0).abs() < 1e-6);
        assert!((rect[1] - 200.0).abs() < 1e-6);
        assert!((rect[2] - 300.0).abs() < 1e-6);
        assert!((rect[3] - 400.0).abs() < 1e-6);
        let _ = bitmap; // silence unused warning if compile elides
    } else {
        panic!("expected Segment measurement");
    }
}
