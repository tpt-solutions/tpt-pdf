//! Closed vector paths under the measurement click flow.
//!
//! Builds PDFs with filled shapes, collects the page geometry the same way
//! the viewer does, and checks that clicking on a shape reports its area and
//! perimeter through `MeasurementController::click_geometry`.
//!
//! Expected values come from closed-form formulas, not hand-rounded numbers:
//!
//! * Square of side `s`: area `s^2`, perimeter `4 s`.
//! * Ring (square with a square hole): area `outer^2 - inner^2`, perimeter
//!   `4 outer + 4 inner`.
//! * Circle of radius `r`, drawn as four cubic arcs and flattened with
//!   `CURVE_CHORDS = 32` chords per arc, so `n = 4 * 32 = 128` chords in
//!   total. The flattened polygon's area and perimeter are compared with the
//!   regular `n`-gon inscribed in radius `r`:
//!   area      = 0.5 * n * r^2 * sin(2 pi / n)
//!   perimeter = n * 2 r * sin(pi / n)

use lopdf::{Dictionary, Document, Object, Stream as LoStream};
use tpt_pdf_core::PdfDocument;
use tpt_pdf_render::PageRenderer;
use tpt_pdf_viewer::{
    measurement::{AutoSnapper, SnapHit},
    Calibration, GeometryClick, Measurement, MeasurementController, MeasurementKind, Unit,
};

/// Chords per cubic segment in `tpt_pdf_viewer::measurement`.
const CHORDS_PER_ARC: usize = 32;

/// Area of a regular `n`-gon inscribed in a circle of radius `r`.
fn ngon_area(n: usize, r: f64) -> f64 {
    let n = n as f64;
    0.5 * n * r * r * (2.0 * std::f64::consts::PI / n).sin()
}

/// Perimeter of a regular `n`-gon inscribed in a circle of radius `r`.
fn ngon_perimeter(n: usize, r: f64) -> f64 {
    let n = n as f64;
    n * 2.0 * r * (std::f64::consts::PI / n).sin()
}

/// Filled rectangle 300 x 150 pt at (100, 200), then a filled circle of
/// radius 50 centred on (500, 500) made of four cubic arcs (kappa =
/// 0.5522848). Rectangle: area 300 * 150 = 45000, perimeter 2 (300 + 150) = 900.
const SHAPES: &str = "\
    100 200 300 150 re f \
    550 500 m \
    550 527.614 527.614 550 500 550 c \
    472.386 550 450 527.614 450 500 c \
    450 472.386 472.386 450 500 450 c \
    527.614 450 550 472.386 550 500 c \
    h f";

/// Square ring: 200 x 200 outer square at (100, 100), counter-clockwise, with
/// a 100 x 100 hole at (150, 150) wound clockwise so nonzero cuts it out.
/// Area = 200^2 - 100^2 = 30000, perimeter = 4 * 200 + 4 * 100 = 1200.
const RING: &str = "\
    100 100 200 200 re \
    150 150 m 150 250 l 250 250 l 250 150 l h \
    f";

/// Same geometry as `RING` but the hole has the outer square's winding and
/// the operator is `f*` (even-odd). Both rules cut the hole out.
const RING_EVEN_ODD: &str = "\
    100 100 200 200 re 150 150 100 100 re f*";

/// Same winding for both subpaths under nonzero: the inner square has winding
/// 2 and is filled, so it is not a hole. Area = 200^2 = 40000, perimeter 800.
const RING_NONZERO_SAME_WINDING: &str = "100 100 200 200 re 150 150 100 100 re f";

/// Two disjoint squares in one fill: 50 x 50 at (100, 100) and 80 x 80 at
/// (300, 300).
const TWO_SQUARES: &str = "100 100 50 50 re 300 300 80 80 re f";

fn build_pdf(content: &str) -> Vec<u8> {
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(LoStream::new(Dictionary::new(), content.as_bytes().to_vec()));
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
    buf
}

fn page_geometry(content: &str) -> tpt_pdf_render::PageGeometry {
    let bytes = build_pdf(content);
    let pdf = PdfDocument::load(&bytes).unwrap();
    let page = pdf.get_page(1).unwrap();
    PageRenderer::new()
        .collect_geometry(&pdf, &page, 72.0)
        .unwrap()
        .to_user_space()
}

#[test]
fn click_inside_rectangle_reports_area_and_perimeter() {
    let geom = page_geometry(SHAPES);
    let mut c = MeasurementController::with_kind(MeasurementKind::Area);
    let reading = match c.click_geometry(1, [250.0, 275.0], &geom, 2.0) {
        GeometryClick::ClosedPath(r) => r,
        other => panic!("expected a closed-path capture, got {other:?}"),
    };
    // 300 x 150 rectangle: area 45000, perimeter 900.
    assert!((reading.area_points_sq - 45_000.0).abs() < 1e-6);
    assert!((reading.perimeter_points - 900.0).abs() < 1e-6);
    assert!(!reading.approximate, "rectangle has no curves");
    assert_eq!(c.set().measurements().len(), 1, "capture is committed");
    assert_eq!(reading.index, 0);
    match &c.set().measurements()[reading.index] {
        Measurement::Area { points, holes, .. } => {
            assert_eq!(points.len(), 4);
            assert!(holes.is_empty());
        }
        other => panic!("expected Area, got {other:?}"),
    }
}

#[test]
fn calibration_scales_reported_labels() {
    let geom = page_geometry(SHAPES);
    let mut c = MeasurementController::with_kind(MeasurementKind::Polygon);
    // 72 pt per inch: 45000 pt^2 is 8.68 in^2, 900 pt is 12.50 in.
    c.set_mut()
        .set_calibration(Some(Calibration::new(Unit::Inch, 72.0)));
    let GeometryClick::ClosedPath(reading) = c.click_geometry(1, [250.0, 275.0], &geom, 2.0) else {
        panic!("expected a closed-path capture");
    };
    assert_eq!(reading.area_label, "8.68 in2");
    assert_eq!(reading.perimeter_label, "12.50 in");
    // The stored values stay in points; only the labels use the calibration.
    assert!((reading.area_points_sq - 45_000.0).abs() < 1e-6);
}

#[test]
fn click_on_curved_circle_is_flattened_and_marked_approximate() {
    let geom = page_geometry(SHAPES);
    let mut c = MeasurementController::with_kind(MeasurementKind::Area);
    let GeometryClick::ClosedPath(reading) = c.click_geometry(1, [500.0, 500.0], &geom, 2.0) else {
        panic!("expected a closed-path capture");
    };
    assert!(reading.approximate);
    // Four arcs x CHORDS_PER_ARC chords = 128-gon. Measured error against
    // the formula: area 2.8e-4, perimeter 1.4e-4 (relative).
    let n = 4 * CHORDS_PER_ARC;
    let area = ngon_area(n, 50.0);
    let perimeter = ngon_perimeter(n, 50.0);
    assert!(
        (reading.area_points_sq / area - 1.0).abs() < 1e-3,
        "area {} vs {}",
        reading.area_points_sq,
        area
    );
    assert!(
        (reading.perimeter_points / perimeter - 1.0).abs() < 1e-3,
        "perimeter {} vs {}",
        reading.perimeter_points,
        perimeter
    );
}

#[test]
fn tolerance_decides_whether_an_outline_click_hits() {
    let geom = page_geometry(SHAPES);
    // Two points beyond the rectangle's bottom edge (y = 200).
    let mut near = MeasurementController::with_kind(MeasurementKind::Area);
    assert!(matches!(
        near.click_geometry(1, [250.0, 198.0], &geom, 5.0),
        GeometryClick::ClosedPath(_)
    ));
    let mut far = MeasurementController::with_kind(MeasurementKind::Area);
    assert_eq!(
        far.click_geometry(1, [250.0, 198.0], &geom, 1.0),
        GeometryClick::Click(None)
    );
    assert!(far.set().measurements().is_empty());
}

#[test]
fn click_away_from_shapes_falls_through_to_normal_click() {
    let geom = page_geometry(SHAPES);
    let mut c = MeasurementController::with_kind(MeasurementKind::Area);
    assert_eq!(
        c.click_geometry(1, [20.0, 20.0], &geom, 2.0),
        GeometryClick::Click(None)
    );
    assert!(c.set().measurements().is_empty());
}

#[test]
fn other_kinds_and_open_drafts_do_not_capture() {
    let geom = page_geometry(SHAPES);
    // Segment mode never captures closed paths; the click starts a segment.
    let mut seg = MeasurementController::with_kind(MeasurementKind::Segment);
    assert_eq!(
        seg.click_geometry(1, [250.0, 275.0], &geom, 2.0),
        GeometryClick::Click(None)
    );
    assert!(seg.is_draft_segment());

    // Polyline mode never captures either.
    let mut poly = MeasurementController::with_kind(MeasurementKind::Polyline);
    assert_eq!(
        poly.click_geometry(1, [250.0, 275.0], &geom, 2.0),
        GeometryClick::Click(None)
    );

    // An Area draft already in progress takes the click as a vertex.
    let mut area = MeasurementController::with_kind(MeasurementKind::Area);
    assert_eq!(
        area.click_geometry(1, [10.0, 10.0], &geom, 2.0),
        GeometryClick::Click(None)
    );
    assert_eq!(
        area.click_geometry(1, [250.0, 275.0], &geom, 2.0),
        GeometryClick::Click(None)
    );
    assert!(area.set().measurements().is_empty());
}

#[test]
fn snapped_corner_click_still_captures_the_rectangle() {
    // The embedder may run the snapper first and then the capture-aware
    // click. A click near the rectangle's corner snaps to it and captures.
    let geom = page_geometry(SHAPES);
    let snapper = AutoSnapper::new(&geom, 3.0);
    let click = [101.0, 201.0];
    let snapped = match snapper.snap(click) {
        Some(SnapHit::Vertex { user }) | Some(SnapHit::OnLine { user }) => user,
        _ => click,
    };
    let mut c = MeasurementController::with_kind(MeasurementKind::Area);
    assert!(matches!(
        c.click_geometry(1, snapped, &geom, 3.0),
        GeometryClick::ClosedPath(_)
    ));
}

#[test]
fn square_with_square_hole_subtracts_the_hole() {
    let geom = page_geometry(RING);
    let mut c = MeasurementController::with_kind(MeasurementKind::Area);
    // Click in the ring, away from the hole.
    let GeometryClick::ClosedPath(reading) = c.click_geometry(1, [120.0, 120.0], &geom, 2.0) else {
        panic!("expected a closed-path capture in the ring");
    };
    // outer 200^2 - inner 100^2 = 30000; perimeter 4*200 + 4*100 = 1200.
    assert!((reading.area_points_sq - (200.0_f64.powi(2) - 100.0_f64.powi(2))).abs() < 1e-6);
    assert!((reading.perimeter_points - (4.0 * 200.0 + 4.0 * 100.0)).abs() < 1e-6);
    assert!(!reading.approximate);
    match &c.set().measurements()[reading.index] {
        Measurement::Area { holes, .. } => assert_eq!(holes.len(), 1),
        other => panic!("expected Area, got {other:?}"),
    }
    assert!((c.set().measurements()[reading.index].area_points_sq().unwrap() - 30_000.0).abs() < 1e-6);
}

#[test]
fn click_inside_hole_reports_in_hole_and_commits_nothing() {
    let geom = page_geometry(RING);
    let mut c = MeasurementController::with_kind(MeasurementKind::Area);
    assert_eq!(
        c.click_geometry(1, [200.0, 200.0], &geom, 2.0),
        GeometryClick::InHole
    );
    assert!(c.set().measurements().is_empty());
}

#[test]
fn even_odd_fill_also_cuts_the_hole() {
    let geom = page_geometry(RING_EVEN_ODD);
    let mut c = MeasurementController::with_kind(MeasurementKind::Area);
    let GeometryClick::ClosedPath(reading) = c.click_geometry(1, [120.0, 120.0], &geom, 2.0) else {
        panic!("expected a closed-path capture in the ring");
    };
    assert!((reading.area_points_sq - 30_000.0).abs() < 1e-6);
    assert!((reading.perimeter_points - 1200.0).abs() < 1e-6);
    assert_eq!(
        c.click_geometry(1, [200.0, 200.0], &geom, 2.0),
        GeometryClick::InHole
    );
}

#[test]
fn nonzero_inner_square_with_same_winding_is_filled() {
    let geom = page_geometry(RING_NONZERO_SAME_WINDING);
    let mut c = MeasurementController::with_kind(MeasurementKind::Area);
    let GeometryClick::ClosedPath(reading) = c.click_geometry(1, [200.0, 200.0], &geom, 2.0) else {
        panic!("nonzero winding 2 is filled, so the click captures");
    };
    assert!((reading.area_points_sq - 40_000.0).abs() < 1e-6);
    assert!((reading.perimeter_points - 800.0).abs() < 1e-6);
}

#[test]
fn two_disjoint_squares_report_only_the_clicked_one() {
    let geom = page_geometry(TWO_SQUARES);
    let mut c = MeasurementController::with_kind(MeasurementKind::Area);
    let GeometryClick::ClosedPath(first) = c.click_geometry(1, [125.0, 125.0], &geom, 2.0) else {
        panic!("expected a capture of the first square");
    };
    // 50^2 = 2500; perimeter 4 * 50 = 200.
    assert!((first.area_points_sq - 2_500.0).abs() < 1e-6);
    assert!((first.perimeter_points - 200.0).abs() < 1e-6);

    let GeometryClick::ClosedPath(second) = c.click_geometry(1, [340.0, 340.0], &geom, 2.0) else {
        panic!("expected a capture of the second square");
    };
    // 80^2 = 6400; perimeter 4 * 80 = 320.
    assert!((second.area_points_sq - 6_400.0).abs() < 1e-6);
    assert!((second.perimeter_points - 320.0).abs() < 1e-6);
    assert_eq!(c.set().measurements().len(), 2);
}
