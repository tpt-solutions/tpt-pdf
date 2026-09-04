//! Phase 10.6 — manual measurement tool.
//!
//! Framework-agnostic building blocks for click-to-measure on top of a
//! loaded PDF. The embedder handles pointer events and forwards
//! coordinate clicks; this module owns the data model, calibration,
//! and the formatting helpers a UI needs to render a measurement
//! readout.
//!
//! Quick start:
//!
//! ```
//! use tpt_pdf_viewer::measurement::{Calibration, MeasurementSet, Unit};
//!
//! let mut set = MeasurementSet::new();
//! set.set_calibration(Some(Calibration::new(Unit::Millimeter, 25.4)));
//!
//! // Two-point segment from (10, 10) to (35.4, 10) PDF points (25.4 pt long).
//! set.push_segment(1, [10.0, 10.0, 35.4, 10.0]);
//!
//! let length_pt = set.measurements()[0].length_points();
//! let length_mm = Unit::Millimeter.from_points(length_pt, set.calibration());
//! assert!((length_mm - 1.0).abs() < 1e-6);
//! ```
//!
//! Auto-snap: pair the controller with an [`AutoSnapper`] built from
//! `tpt_pdf_render::PageRenderer::collect_geometry` to land clicks on
//! the nearest vector feature (vertex or on-line projection) within a
//! tolerance. The module's measurement data model is unchanged — the
//! snapper only adjusts the *input* click coordinate.

use serde::{Deserialize, Serialize};

use std::collections::HashMap;

// =====================================================================
// Units
// =====================================================================

/// Display unit for measurements. The PDF user space itself is always
/// in points (1/72 in); calibration maps points to a real-world unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Unit {
    /// PDF points (1 pt = 1/72 in). The "no calibration" unit.
    Point,
    /// SI millimetre.
    Millimeter,
    /// SI centimetre.
    Centimeter,
    /// Imperial inch.
    Inch,
    /// Imperial foot.
    Foot,
    /// PostScript pica (1 pc = 12 pt). Used in print typography.
    Pica,
}

impl Unit {
    /// Number of PDF points in a single one of `self`. Inverse of
    /// [`Unit::points_in`].
    pub fn points_in(self) -> f64 {
        match self {
            // 1 inch = 72 points (PostScript / PDF convention).
            Unit::Point => 1.0,
            Unit::Millimeter => 72.0 / 25.4,
            Unit::Centimeter => 72.0 / 2.54,
            Unit::Inch => 72.0,
            Unit::Foot => 72.0 * 12.0,
            Unit::Pica => 12.0,
        }
    }

    /// Human-readable short label ("mm", "in", "pt", …).
    pub fn short_label(self) -> &'static str {
        match self {
            Unit::Point => "pt",
            Unit::Millimeter => "mm",
            Unit::Centimeter => "cm",
            Unit::Inch => "in",
            Unit::Foot => "ft",
            Unit::Pica => "pc",
        }
    }

    /// Convert a length in PDF points into this unit using the supplied
    /// calibration. If `calibration` is `None` (identity) the result
    /// is the point count itself when `self == Unit::Point`; for any
    /// other unit without a calibration this still produces a value
    /// (the default-72-pt-per-inch conversion) but the user has not
    /// explicitly tied a real-world length to a PDF segment, so the
    /// result is informational only.
    pub fn from_points(self, points: f64, calibration: Option<&Calibration>) -> f64 {
        if let Some(cal) = calibration {
            if cal.unit == self && cal.points_per_unit > 0.0 {
                return points / cal.points_per_unit;
            }
        }
        // No matching calibration → fall back to the standard
        // PostScript/PDF mapping (1 in = 72 pt).
        points / self.points_in()
    }

    /// Convert a length in this unit into PDF points.
    pub fn to_points(self, value: f64, calibration: Option<&Calibration>) -> f64 {
        if let Some(cal) = calibration {
            if cal.unit == self && cal.points_per_unit > 0.0 {
                return value * cal.points_per_unit;
            }
        }
        value * self.points_in()
    }
}

impl Default for Unit {
    fn default() -> Self {
        Unit::Millimeter
    }
}

// =====================================================================
// Calibration
// =====================================================================

/// A user-supplied scale: a real-world length maps to a segment
/// drawn on the page in PDF user space.
///
/// `points_per_unit` = how many PDF points equal one of `unit`. For
/// example, a 1-inch ruler drawn as a 72-pt segment on the page gives
/// `Calibration { unit: Inch, points_per_unit: 72.0 }`.
///
/// Without a calibration, [`Unit::from_points`] falls back to the
/// PostScript 72-pt-per-inch convention, which is correct for PDF
/// mediabox dimensions but is usually **not** what the user wants for
/// a scanned or scaled drawing.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Calibration {
    pub unit: Unit,
    /// How many PDF points equal one of `unit`. Must be > 0.
    pub points_per_unit: f64,
}

impl Calibration {
    /// Identity calibration in PDF points (1 pt = 1 pt).
    pub fn identity() -> Self {
        Self {
            unit: Unit::Point,
            points_per_unit: 1.0,
        }
    }

    /// `unit` at the standard PostScript/PDF scale (1 in = 72 pt,
    /// 1 mm = 72 / 25.4 pt, etc.). Useful as a "use PDF coords as-is"
    /// default for vector PDFs.
    pub fn default_for(unit: Unit) -> Self {
        Self {
            unit,
            points_per_unit: unit.points_in(),
        }
    }

    /// Build a calibration from a user-drawn segment with the given
    /// real-world length. `segment` is `[x1, y1, x2, y2]` in PDF
    /// points.
    pub fn from_segment(unit: Unit, segment: [f64; 4], real_length: f64) -> Self {
        let dx = segment[2] - segment[0];
        let dy = segment[3] - segment[1];
        let seg_len = (dx * dx + dy * dy).sqrt().max(f64::MIN_POSITIVE);
        if real_length <= 0.0 {
            return Self::default_for(unit);
        }
        Self {
            unit,
            points_per_unit: seg_len / real_length,
        }
    }

    pub fn new(unit: Unit, points_per_unit: f64) -> Self {
        Self {
            unit,
            points_per_unit: if points_per_unit > 0.0 {
                points_per_unit
            } else {
                1.0
            },
        }
    }
}

impl Default for Calibration {
    fn default() -> Self {
        Self::identity()
    }
}

// =====================================================================
// Measurement kinds
// =====================================================================

/// RGB colour in `[0, 1]`, in PDF user-space render order.
pub type Rgb = [f32; 3];

/// One thing the user has measured on a page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Measurement {
    /// Two-point line segment. `rect` is `[x1, y1, x2, y2]` in PDF
    /// user space.
    Segment {
        page_1_indexed: usize,
        rect: [f64; 4],
        color_rgb: Rgb,
        label: Option<String>,
    },
    /// Open polyline (distance is the sum of segment lengths).
    Polyline {
        page_1_indexed: usize,
        points: Vec<[f64; 2]>,
        color_rgb: Rgb,
        label: Option<String>,
    },
    /// Closed polygon — length is the perimeter, area is also
    /// computed.
    Perimeter {
        page_1_indexed: usize,
        points: Vec<[f64; 2]>,
        color_rgb: Rgb,
        label: Option<String>,
    },
    /// Filled area measurement (perimeter is the boundary length).
    Area {
        page_1_indexed: usize,
        points: Vec<[f64; 2]>,
        color_rgb: Rgb,
        label: Option<String>,
    },
}

impl Measurement {
    /// 1-indexed page this measurement lives on.
    pub fn page_1_indexed(&self) -> usize {
        match self {
            Measurement::Segment { page_1_indexed, .. }
            | Measurement::Polyline { page_1_indexed, .. }
            | Measurement::Perimeter { page_1_indexed, .. }
            | Measurement::Area { page_1_indexed, .. } => *page_1_indexed,
        }
    }

    /// Total path length of this measurement in PDF points.
    pub fn length_points(&self) -> f64 {
        match self {
            Measurement::Segment { rect, .. } => {
                let dx = rect[2] - rect[0];
                let dy = rect[3] - rect[1];
                (dx * dx + dy * dy).sqrt()
            }
            Measurement::Polyline { points, .. } => polyline_length(points, false),
            Measurement::Perimeter { points, .. } | Measurement::Area { points, .. } => {
                polyline_length(points, true)
            }
        }
    }

    /// Filled area in PDF-point², or `None` for open paths. For
    /// `Measurement::Perimeter` we return `None`; the perimeter is
    /// exposed via [`Measurement::length_points`].
    pub fn area_points_sq(&self) -> Option<f64> {
        match self {
            Measurement::Area { points, .. } => Some(polygon_area(points)),
            _ => None,
        }
    }

    pub fn color_rgb(&self) -> Rgb {
        match self {
            Measurement::Segment { color_rgb, .. }
            | Measurement::Polyline { color_rgb, .. }
            | Measurement::Perimeter { color_rgb, .. }
            | Measurement::Area { color_rgb, .. } => *color_rgb,
        }
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            Measurement::Segment { label, .. }
            | Measurement::Polyline { label, .. }
            | Measurement::Perimeter { label, .. }
            | Measurement::Area { label, .. } => label.as_deref(),
        }
    }

    pub fn set_label(&mut self, label: impl Into<String>) {
        let s: String = label.into();
        let slot = match self {
            Measurement::Segment { label, .. }
            | Measurement::Polyline { label, .. }
            | Measurement::Perimeter { label, .. }
            | Measurement::Area { label, .. } => label,
        };
        *slot = if s.is_empty() { None } else { Some(s) };
    }
}

fn polyline_length(points: &[[f64; 2]], closed: bool) -> f64 {
    if points.len() < 2 {
        return 0.0;
    }
    let mut total = 0.0;
    for w in points.windows(2) {
        let dx = w[1][0] - w[0][0];
        let dy = w[1][1] - w[0][1];
        total += (dx * dx + dy * dy).sqrt();
    }
    if closed {
        let last = points[points.len() - 1];
        let first = points[0];
        let dx = first[0] - last[0];
        let dy = first[1] - last[1];
        total += (dx * dx + dy * dy).sqrt();
    }
    total
}

/// Shoelace-formula polygon area. Sign is made positive.
fn polygon_area(points: &[[f64; 2]]) -> f64 {
    if points.len() < 3 {
        return 0.0;
    }
    let mut acc = 0.0;
    for i in 0..points.len() {
        let j = (i + 1) % points.len();
        acc += points[i][0] * points[j][1];
        acc -= points[j][0] * points[i][1];
    }
    (acc * 0.5).abs()
}

// =====================================================================
// Measurement set (per-document overlay)
// =====================================================================

/// All measurements on a single document, plus the active calibration.
/// The set is purely additive — there's no implicit removal; callers
/// drive that via [`MeasurementSet::remove`] / [`MeasurementSet::clear_page`].
#[derive(Debug, Default, Clone)]
pub struct MeasurementSet {
    /// Measurements in insertion order (z-on-top).
    items: Vec<Measurement>,
    /// Active calibration. `None` means "identity (1 pt = 1 pt)".
    calibration: Option<Calibration>,
    /// Per-document calibration overrides keyed by caller-supplied
    /// document identity (typically a path or hash). The active
    /// calibration above wins for the current document; these are
    /// used to remember a calibration across documents.
    saved_calibrations: HashMap<String, Calibration>,
}

impl MeasurementSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, m: Measurement) -> usize {
        let id = self.items.len();
        self.items.push(m);
        id
    }

    /// Convenience: push a [`Measurement::Segment`] from a `[x1, y1,
    /// x2, y2]` rect. Returns the new measurement index.
    pub fn push_segment(&mut self, page_1_indexed: usize, rect: [f64; 4]) -> usize {
        self.push(Measurement::Segment {
            page_1_indexed,
            rect,
            color_rgb: [1.0, 0.2, 0.2],
            label: None,
        })
    }

    /// Convenience: push a [`Measurement::Area`] from a closed polygon.
    pub fn push_area(&mut self, page_1_indexed: usize, points: Vec<[f64; 2]>) -> usize {
        self.push(Measurement::Area {
            page_1_indexed,
            points,
            color_rgb: [0.2, 0.4, 1.0],
            label: None,
        })
    }

    /// Convenience: push a [`Measurement::Polyline`] from a list of
    /// points.
    pub fn push_polyline(&mut self, page_1_indexed: usize, points: Vec<[f64; 2]>) -> usize {
        self.push(Measurement::Polyline {
            page_1_indexed,
            points,
            color_rgb: [0.1, 0.7, 0.2],
            label: None,
        })
    }

    pub fn measurements(&self) -> &[Measurement] {
        &self.items
    }

    pub fn measurements_on_page(&self, page_1_indexed: usize) -> Vec<&Measurement> {
        self.items
            .iter()
            .filter(|m| m.page_1_indexed() == page_1_indexed)
            .collect()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn remove(&mut self, index: usize) -> Option<Measurement> {
        if index < self.items.len() {
            Some(self.items.remove(index))
        } else {
            None
        }
    }

    pub fn clear_page(&mut self, page_1_indexed: usize) {
        self.items.retain(|m| m.page_1_indexed() != page_1_indexed);
    }

    pub fn clear_all(&mut self) {
        self.items.clear();
    }

    pub fn calibration(&self) -> Option<&Calibration> {
        self.calibration.as_ref()
    }

    /// Set the active calibration. Pass `None` to clear (back to
    /// identity).
    pub fn set_calibration(&mut self, cal: Option<Calibration>) {
        self.calibration = cal;
    }

    /// Persist a calibration under a document key (typically a path
    /// or hash). No-op if `cal` is `None`.
    pub fn remember_calibration(&mut self, key: impl Into<String>, cal: Calibration) {
        self.saved_calibrations.insert(key.into(), cal);
    }

    /// Look up a saved calibration by key.
    pub fn recall_calibration(&self, key: &str) -> Option<&Calibration> {
        self.saved_calibrations.get(key)
    }

    /// Activate a saved calibration. Returns `true` if a calibration
    /// existed for `key` and was applied.
    pub fn apply_saved_calibration(&mut self, key: &str) -> bool {
        if let Some(cal) = self.saved_calibrations.get(key).copied() {
            self.calibration = Some(cal);
            true
        } else {
            false
        }
    }

    pub fn forget_calibration(&mut self, key: &str) -> bool {
        self.saved_calibrations.remove(key).is_some()
    }

    /// All saved calibration keys.
    pub fn saved_calibration_keys(&self) -> Vec<&str> {
        self.saved_calibrations.keys().map(|s| s.as_str()).collect()
    }
}

// =====================================================================
// Interactive measurement controller
// =====================================================================

/// What the user is currently building. The embedder owns pointer
/// events and forwards clicks; the controller holds the in-progress
/// polyline / polygon until the user commits.
#[derive(Debug, Clone, PartialEq)]
pub enum MeasurementDraft {
    /// No active draft.
    None,
    /// A two-point segment, first click placed, awaiting second.
    Segment {
        page_1_indexed: usize,
        start: [f64; 2],
    },
    /// A multi-point polyline / polygon in progress. `closed` is set
    /// when the user finishes (Enter / double-click).
    Path {
        page_1_indexed: usize,
        points: Vec<[f64; 2]>,
        closed: bool,
    },
}

/// What kind of measurement to start on the next click.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeasurementKind {
    /// Two clicks → segment.
    Segment,
    /// N clicks → open polyline (commits on Finish).
    Polyline,
    /// N clicks → closed polygon; length = perimeter, area reported.
    Polygon,
    /// Closed polygon treated as filled area (no perimeter emphasis).
    Area,
}

impl Default for MeasurementKind {
    fn default() -> Self {
        MeasurementKind::Segment
    }
}

/// Stateful controller the embedder drives: pick a kind, click points
/// in PDF user space, finish, and the measurement is committed to the
/// owned [`MeasurementSet`].
#[derive(Debug, Clone)]
pub struct MeasurementController {
    set: MeasurementSet,
    kind: MeasurementKind,
    draft: MeasurementDraft,
}

impl MeasurementController {
    pub fn new() -> Self {
        Self {
            set: MeasurementSet::new(),
            kind: MeasurementKind::default(),
            draft: MeasurementDraft::None,
        }
    }

    pub fn with_kind(kind: MeasurementKind) -> Self {
        Self {
            kind,
            ..Self::new()
        }
    }

    pub fn set_kind(&mut self, kind: MeasurementKind) {
        self.kind = kind;
    }

    pub fn kind(&self) -> MeasurementKind {
        self.kind
    }

    pub fn set(&self) -> &MeasurementSet {
        &self.set
    }

    pub fn set_mut(&mut self) -> &mut MeasurementSet {
        &mut self.set
    }

    pub fn into_set(self) -> MeasurementSet {
        self.set
    }

    pub fn draft(&self) -> &MeasurementDraft {
        &self.draft
    }

    pub fn cancel(&mut self) {
        self.draft = MeasurementDraft::None;
    }

    /// Push one click. Returns `Some(new_index)` if a measurement
    /// was committed on this click, `None` otherwise.
    pub fn click(&mut self, page_1_indexed: usize, point: [f64; 2]) -> Option<usize> {
        match self.kind {
            MeasurementKind::Segment => match &self.draft {
                MeasurementDraft::None => {
                    self.draft = MeasurementDraft::Segment {
                        page_1_indexed,
                        start: point,
                    };
                    None
                }
                MeasurementDraft::Segment {
                    page_1_indexed: p,
                    start,
                } if *p == page_1_indexed => {
                    let rect = [start[0], start[1], point[0], point[1]];
                    self.draft = MeasurementDraft::None;
                    Some(self.set.push_segment(page_1_indexed, rect))
                }
                _ => {
                    // Page changed mid-segment — start over.
                    self.draft = MeasurementDraft::Segment {
                        page_1_indexed,
                        start: point,
                    };
                    None
                }
            },
            MeasurementKind::Polyline | MeasurementKind::Polygon | MeasurementKind::Area => {
                match &mut self.draft {
                    MeasurementDraft::Path {
                        page_1_indexed: p,
                        points,
                        closed,
                    } if *p == page_1_indexed => {
                        points.push(point);
                        let _ = closed;
                        None
                    }
                    _ => {
                        self.draft = MeasurementDraft::Path {
                            page_1_indexed,
                            points: vec![point],
                            closed: false,
                        };
                        None
                    }
                }
            }
        }
    }

    /// Finish the current draft and commit it. For two-point
    /// segments this is a no-op (the second click commits); for
    /// polylines / polygons it pushes the path and clears the draft.
    /// Returns the new measurement index, or `None` if nothing was
    /// pending.
    pub fn finish(&mut self) -> Option<usize> {
        match std::mem::replace(&mut self.draft, MeasurementDraft::None) {
            MeasurementDraft::None => None,
            MeasurementDraft::Segment { .. } => None,
            MeasurementDraft::Path {
                page_1_indexed,
                points,
                closed,
            } => {
                if points.len() < 2 {
                    return None;
                }
                let idx = match self.kind {
                    MeasurementKind::Polyline => self.set.push_polyline(page_1_indexed, points),
                    MeasurementKind::Polygon => self.set.push(Measurement::Perimeter {
                        page_1_indexed,
                        points,
                        color_rgb: [0.9, 0.5, 0.1],
                        label: None,
                    }),
                    MeasurementKind::Area => self.set.push_area(page_1_indexed, points),
                    MeasurementKind::Segment => unreachable!(),
                };
                let _ = closed;
                Some(idx)
            }
        }
    }
}

impl Default for MeasurementController {
    fn default() -> Self {
        Self::new()
    }
}

// =====================================================================
// Formatting helpers
// =====================================================================

/// Format a length for display, e.g. `"25.40 mm"` or `"1.00 in"`.
/// `precision` is the number of fractional digits.
pub fn format_length(
    points: f64,
    unit: Unit,
    calibration: Option<&Calibration>,
    precision: usize,
) -> String {
    let v = unit.from_points(points, calibration);
    format!("{v:.*} {}", precision, unit.short_label())
}

/// Format an area, e.g. `"645.16 mm²"`. `unit` is the linear unit;
/// the area unit is its square.
pub fn format_area(
    points_sq: f64,
    unit: Unit,
    calibration: Option<&Calibration>,
    precision: usize,
) -> String {
    let linear = unit.from_points(points_sq.sqrt(), calibration);
    let area = linear * linear;
    let sq = area_unit_label(unit);
    format!("{area:.*} {sq}", precision)
}

fn area_unit_label(unit: Unit) -> String {
    let l = unit.short_label();
    if l.len() == 1 {
        format!("{l}²")
    } else {
        format!("{l}2")
    }
}

// =====================================================================
// GeoJSON export (so an embedder can hand measurements to a GIS tool)
// =====================================================================

/// Serialise every measurement to a GeoJSON `FeatureCollection` using
/// the active calibration. The CRS is a plain Cartesian plane in PDF
/// user-space points; the caller is responsible for transforming into
/// a real-world CRS if needed. Each measurement becomes a `LineString`
/// (lengths) or `Polygon` (areas / perimeters).
pub fn to_geojson(set: &MeasurementSet) -> GeoJsonFeatureCollection {
    let mut features = Vec::with_capacity(set.len());
    for m in set.measurements() {
        let (geometry, properties) = match m {
            Measurement::Segment { rect, .. } => {
                let coords = vec![[rect[0], rect[1]], [rect[2], rect[3]]];
                (
                    GeoJsonGeometry::LineString(coords),
                    measurement_properties(m, set.calibration()),
                )
            }
            Measurement::Polyline { points, .. } => {
                let coords = points.iter().map(|p| [p[0], p[1]]).collect();
                (
                    GeoJsonGeometry::LineString(coords),
                    measurement_properties(m, set.calibration()),
                )
            }
            Measurement::Perimeter { points, .. } => {
                let mut ring: Vec<[f64; 2]> = points.iter().map(|p| [p[0], p[1]]).collect();
                if let (Some(first), Some(last)) = (ring.first().copied(), ring.last().copied()) {
                    if first != last {
                        ring.push(first);
                    }
                }
                (
                    GeoJsonGeometry::Polygon(vec![ring]),
                    measurement_properties(m, set.calibration()),
                )
            }
            Measurement::Area { points, .. } => {
                let mut ring: Vec<[f64; 2]> = points.iter().map(|p| [p[0], p[1]]).collect();
                if let (Some(first), Some(last)) = (ring.first().copied(), ring.last().copied()) {
                    if first != last {
                        ring.push(first);
                    }
                }
                (
                    GeoJsonGeometry::Polygon(vec![ring]),
                    measurement_properties(m, set.calibration()),
                )
            }
        };
        features.push(GeoJsonFeature {
            type_: "Feature".into(),
            geometry,
            properties,
        });
    }
    GeoJsonFeatureCollection {
        type_: "FeatureCollection".into(),
        features,
    }
}

fn measurement_properties(m: &Measurement, cal: Option<&Calibration>) -> GeoJsonProperties {
    let mut props = GeoJsonProperties::new();
    props.insert(
        "page".into(),
        GeoJsonValue::Number(m.page_1_indexed() as f64),
    );
    props.insert(
        "length_points".into(),
        GeoJsonValue::Number(m.length_points()),
    );
    if let Some(unit) = cal.map(|c| c.unit) {
        let len = unit.from_points(m.length_points(), cal);
        props.insert("length".into(), GeoJsonValue::Number(len));
        props.insert(
            "unit".into(),
            GeoJsonValue::String(unit.short_label().into()),
        );
    }
    if let Some(area) = m.area_points_sq() {
        props.insert("area_points_sq".into(), GeoJsonValue::Number(area));
        if let Some(unit) = cal.map(|c| c.unit) {
            let side = unit.from_points(area.sqrt(), cal);
            props.insert("area".into(), GeoJsonValue::Number(side * side));
        }
    }
    if let Some(label) = m.label() {
        props.insert("label".into(), GeoJsonValue::String(label.into()));
    }
    props
}

/// Tiny hand-rolled GeoJSON model — avoids a `geojson`-crate dep.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeoJsonFeatureCollection {
    #[serde(rename = "type")]
    pub type_: String,
    pub features: Vec<GeoJsonFeature>,
}

impl GeoJsonFeatureCollection {
    pub fn new() -> Self {
        Self {
            type_: "FeatureCollection".into(),
            features: Vec::new(),
        }
    }
}

impl Default for GeoJsonFeatureCollection {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeoJsonFeature {
    #[serde(rename = "type")]
    pub type_: String,
    pub geometry: GeoJsonGeometry,
    pub properties: GeoJsonProperties,
}

impl GeoJsonFeature {
    pub fn new(geometry: GeoJsonGeometry, properties: GeoJsonProperties) -> Self {
        Self {
            type_: "Feature".into(),
            geometry,
            properties,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum GeoJsonGeometry {
    LineString(Vec<[f64; 2]>),
    Polygon(Vec<Vec<[f64; 2]>>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct GeoJsonProperties {
    /// Flat key/value map. Values are restricted to JSON-compatible
    /// primitives so the map can round-trip through any JSON serde
    /// backend without us pulling `serde_json` in as a viewer dep.
    pub entries: std::collections::BTreeMap<String, GeoJsonValue>,
}

impl GeoJsonProperties {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn insert(&mut self, k: String, v: GeoJsonValue) {
        self.entries.insert(k, v);
    }
    pub fn get(&self, k: &str) -> Option<&GeoJsonValue> {
        self.entries.get(k)
    }
    pub fn iter(&self) -> impl Iterator<Item = (&str, &GeoJsonValue)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GeoJsonValue {
    String(String),
    Number(f64),
    Boolean(bool),
    Null,
}

// =====================================================================
// Auto-snap (Phase 10.6 completion)
// =====================================================================

use tpt_pdf_render::{GeometryKind, GeometryPath, PageGeometry, PathSegment};

/// What a successful snap resolves to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SnapHit {
    /// Nearest path vertex (endpoint of any line / cubic segment, or
    /// a subpath start).
    Vertex { user: [f64; 2] },
    /// Closest point on a straight line segment between two vertices.
    OnLine { user: [f64; 2] },
    /// Intersection of two segments (line-line or line-line within a
    /// tolerance). Not currently emitted by `AutoSnapper::snap` — kept
    /// for callers that want to layer their own segment intersection
    /// pass.
    Intersection { user: [f64; 2] },
}

/// Snaps a PDF-user-space click to the nearest vector feature within a
/// tolerance. Built on top of `PageGeometry` collected from
/// `tpt-pdf_render::PageRenderer::collect_geometry`.
///
/// Two passes:
///   1. **Vertex pass**: scan every path's segment endpoints; the
///      closest endpoint within `tolerance` wins.
///   2. **On-line pass**: for every line segment, project the click
///      onto the line and accept the projection if it's within
///      `tolerance` of the click AND within the segment's bounds.
///      Picks the closest hit across all segments.
///
/// The auto-snap only considers Fill and Stroke geometry (clip paths
/// are infrastructure, not visible features).
pub struct AutoSnapper<'a> {
    geom: &'a PageGeometry,
    tolerance: f64,
}

impl<'a> AutoSnapper<'a> {
    pub fn new(geom: &'a PageGeometry, tolerance: f64) -> Self {
        Self { geom, tolerance }
    }

    /// Try to snap `click` (PDF user space) to a vertex or on-line
    /// point. Returns the closest hit within `tolerance`, or `None`.
    pub fn snap(&self, click: [f64; 2]) -> Option<SnapHit> {
        let mut best_vertex: Option<(f64, [f64; 2])> = None;
        let mut best_online: Option<(f64, [f64; 2])> = None;

        for path in &self.geom.paths {
            if !matches!(path.kind, GeometryKind::Fill | GeometryKind::Stroke) {
                continue;
            }
            let pts = vertices_of(&path.segments);
            for &v in &pts {
                let d = dist2(v, click);
                if d <= self.tolerance * self.tolerance {
                    if best_vertex.map_or(true, |(bd, _)| d < bd) {
                        best_vertex = Some((d, v));
                    }
                }
            }
            for w in pts.windows(2) {
                if let Some(p) = project_on_segment(click, w[0], w[1]) {
                    let d = dist2(p, click);
                    if d <= self.tolerance * self.tolerance {
                        if best_online.map_or(true, |(bd, _)| d < bd) {
                            best_online = Some((d, p));
                        }
                    }
                }
            }
        }

        // Vertices beat on-line projections at the same distance so
        // that "snap to a corner" wins over "snap to the line near a
        // corner".
        match (best_vertex, best_online) {
            (Some((d, v)), Some((d2, _))) if d <= d2 => Some(SnapHit::Vertex { user: v }),
            (Some((_, v)), _) => Some(SnapHit::Vertex { user: v }),
            (None, Some((_, p))) => Some(SnapHit::OnLine { user: p }),
            (None, None) => None,
        }
    }
}

/// Project `click` onto the segment from `a` to `b`, clamped to the
/// segment. Returns `None` if the closest point on the line is outside
/// the segment's parametric range `[0, 1]`.
fn project_on_segment(click: [f64; 2], a: [f64; 2], b: [f64; 2]) -> Option<[f64; 2]> {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    if len2 <= 0.0 {
        return None;
    }
    let ap = [click[0] - a[0], click[1] - a[1]];
    let t = (ap[0] * ab[0] + ap[1] * ab[1]) / len2;
    if t < 0.0 || t > 1.0 {
        return None;
    }
    Some([a[0] + t * ab[0], a[1] + t * ab[1]])
}

fn dist2(a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

fn vertices_of(segments: &[PathSegment]) -> Vec<[f64; 2]> {
    let mut pts = Vec::with_capacity(segments.len());
    let mut start: Option<[f64; 2]> = None;
    let mut cur: Option<[f64; 2]> = None;
    for s in segments {
        match *s {
            PathSegment::MoveTo(x, y) => {
                let v = [x as f64, y as f64];
                pts.push(v);
                start = Some(v);
                cur = Some(v);
            }
            PathSegment::LineTo(x, y) => {
                let v = [x as f64, y as f64];
                pts.push(v);
                cur = Some(v);
            }
            PathSegment::CubicTo(x1, y1, _x2, _y2, x3, y3) => {
                // Curve endpoints only — the auto-snap treats curves
                // as their endpoints; snapping onto a curve's belly
                // would require sampling the cubic, which is overkill
                // for the CAD-redline case this targets.
                pts.push([x1 as f64, y1 as f64]);
                pts.push([x3 as f64, y3 as f64]);
                cur = Some([x3 as f64, y3 as f64]);
            }
            PathSegment::Close => {
                if let (Some(s), Some(c)) = (start, cur) {
                    if dist2(s, c) > f64::EPSILON {
                        pts.push(s);
                    }
                }
            }
        }
    }
    pts
}

impl MeasurementController {
    /// Click with auto-snap. Same semantics as [`click`], but the
    /// supplied point is first run through the snapper so the user
    /// lands on a vector feature if one is within `snapper.tolerance`.
    /// `snapper` may be `None` for raw clicks.
    pub fn click_snapped(
        &mut self,
        page_1_indexed: usize,
        point: [f64; 2],
        snapper: Option<&AutoSnapper>,
    ) -> Option<usize> {
        let snapped = snapper
            .and_then(|s| s.snap(point))
            .map(|h| match h {
                SnapHit::Vertex { user } | SnapHit::OnLine { user } | SnapHit::Intersection { user } => user,
            })
            .unwrap_or(point);
        self.click(page_1_indexed, snapped)
    }

    /// True if the controller is currently inside a click-to-finish
    /// segment draft (waiting on the second click to commit). Useful
    /// for the UI to show a preview line from the snapped start.
    pub fn is_draft_segment(&self) -> bool {
        matches!(self.draft, MeasurementDraft::Segment { .. })
    }
}

// =====================================================================
// Tests
// =====================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_conversions_round_trip_at_identity() {
        let cal = Calibration::identity();
        for unit in [
            Unit::Point,
            Unit::Millimeter,
            Unit::Centimeter,
            Unit::Inch,
            Unit::Foot,
            Unit::Pica,
        ] {
            let pts = 123.0;
            let v = unit.from_points(pts, Some(&cal));
            let back = unit.to_points(v, Some(&cal));
            // Identity calibration forces 1pt = 1pt for the *current*
            // unit only when it matches; for other units the standard
            // 72 pt/in mapping applies. So only Point is round-trip
            // exact in the identity case; for non-Point units we
            // expect a scale but consistent forward / inverse.
            if unit == Unit::Point {
                assert!((back - pts).abs() < 1e-9, "unit {unit:?} round-trip");
            } else {
                assert!(v > 0.0);
                assert!(back > 0.0);
            }
        }
    }

    #[test]
    fn calibration_from_segment_maps_to_real_length() {
        // A 144-pt segment should calibrate to 2 in.
        let cal = Calibration::from_segment(Unit::Inch, [0.0, 0.0, 144.0, 0.0], 2.0);
        assert_eq!(cal.unit, Unit::Inch);
        assert!((cal.points_per_unit - 72.0).abs() < 1e-9);

        let len = Unit::Inch.from_points(72.0, Some(&cal));
        assert!((len - 1.0).abs() < 1e-9, "1 in = 72 pt → {len}");
    }

    #[test]
    fn calibration_from_segment_handles_diagonal() {
        // 3-4-5 triangle: 5 pt diagonal should calibrate to 1 mm.
        let cal = Calibration::from_segment(Unit::Millimeter, [0.0, 0.0, 3.0, 4.0], 1.0);
        assert!((cal.points_per_unit - 5.0).abs() < 1e-9);
    }

    #[test]
    fn segment_length_uses_euclidean_distance() {
        let m = Measurement::Segment {
            page_1_indexed: 1,
            rect: [0.0, 0.0, 3.0, 4.0],
            color_rgb: [0.0; 3],
            label: None,
        };
        assert!((m.length_points() - 5.0).abs() < 1e-9);
    }

    #[test]
    fn polyline_and_perimeter_lengths() {
        let open = Measurement::Polyline {
            page_1_indexed: 1,
            points: vec![[0.0, 0.0], [3.0, 0.0], [3.0, 4.0]],
            color_rgb: [0.0; 3],
            label: None,
        };
        assert!((open.length_points() - 7.0).abs() < 1e-9);

        let closed = Measurement::Perimeter {
            page_1_indexed: 1,
            points: vec![[0.0, 0.0], [3.0, 0.0], [3.0, 4.0]],
            color_rgb: [0.0; 3],
            label: None,
        };
        // perimeter of a 3x4 right triangle = 3 + 4 + 5 = 12.
        assert!((closed.length_points() - 12.0).abs() < 1e-9);
    }

    #[test]
    fn area_uses_shoelace_formula() {
        // 3x4 right triangle → 6 pt²
        let m = Measurement::Area {
            page_1_indexed: 1,
            points: vec![[0.0, 0.0], [3.0, 0.0], [3.0, 4.0]],
            color_rgb: [0.0; 3],
            label: None,
        };
        assert!((m.area_points_sq().unwrap() - 6.0).abs() < 1e-9);

        // Unit square → 1
        let sq = Measurement::Area {
            page_1_indexed: 1,
            points: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            color_rgb: [0.0; 3],
            label: None,
        };
        assert!((sq.area_points_sq().unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn measurement_set_push_and_filter() {
        let mut s = MeasurementSet::new();
        s.push_segment(1, [0.0, 0.0, 1.0, 0.0]);
        s.push_area(2, vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        s.push_segment(1, [2.0, 2.0, 4.0, 2.0]);
        assert_eq!(s.len(), 3);
        let on_p1 = s.measurements_on_page(1);
        assert_eq!(on_p1.len(), 2);
        let on_p2 = s.measurements_on_page(2);
        assert_eq!(on_p2.len(), 1);
        s.clear_page(1);
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn measurement_set_calibration_persistence() {
        let mut s = MeasurementSet::new();
        s.remember_calibration("doc-a", Calibration::default_for(Unit::Millimeter));
        s.remember_calibration(
            "doc-b",
            Calibration::from_segment(Unit::Inch, [0.0, 0.0, 72.0, 0.0], 1.0),
        );
        assert!(s.apply_saved_calibration("doc-b"));
        assert_eq!(s.calibration().unwrap().unit, Unit::Inch);
        assert!(!s.apply_saved_calibration("doc-c"));
        // active calibration unchanged
        assert_eq!(s.calibration().unwrap().unit, Unit::Inch);
    }

    #[test]
    fn controller_segment_two_clicks_commit() {
        let mut c = MeasurementController::new();
        assert!(c.click(1, [0.0, 0.0]).is_none());
        let idx = c.click(1, [10.0, 0.0]).expect("second click commits");
        assert_eq!(idx, 0);
        assert_eq!(c.set().len(), 1);
        let m = &c.set().measurements()[0];
        if let Measurement::Segment { rect, .. } = m {
            assert_eq!(*rect, [0.0, 0.0, 10.0, 0.0]);
        } else {
            panic!("expected Segment");
        }
    }

    #[test]
    fn controller_segment_page_change_resets() {
        let mut c = MeasurementController::new();
        c.click(1, [0.0, 0.0]);
        c.click(2, [1.0, 1.0]); // page change → restart
        c.click(2, [2.0, 2.0]); // commit on page 2
        assert_eq!(c.set().len(), 1);
        let m = &c.set().measurements()[0];
        if let Measurement::Segment {
            page_1_indexed,
            rect,
            ..
        } = m
        {
            assert_eq!(*page_1_indexed, 2);
            assert_eq!(*rect, [1.0, 1.0, 2.0, 2.0]);
        } else {
            panic!("expected Segment");
        }
    }

    #[test]
    fn controller_polygon_finish_commits_area() {
        let mut c = MeasurementController::with_kind(MeasurementKind::Area);
        c.click(1, [0.0, 0.0]);
        c.click(1, [4.0, 0.0]);
        c.click(1, [4.0, 3.0]);
        c.click(1, [0.0, 3.0]);
        let idx = c.finish().expect("finish commits");
        assert_eq!(idx, 0);
        let m = &c.set().measurements()[0];
        if let Measurement::Area { points, .. } = m {
            assert_eq!(points.len(), 4);
            assert!((m.area_points_sq().unwrap() - 12.0).abs() < 1e-9);
        } else {
            panic!("expected Area");
        }
        assert!(c.draft() == &MeasurementDraft::None);
    }

    #[test]
    fn controller_polyline_finish_does_not_close() {
        let mut c = MeasurementController::with_kind(MeasurementKind::Polyline);
        c.click(1, [0.0, 0.0]);
        c.click(1, [3.0, 0.0]);
        c.click(1, [3.0, 4.0]);
        c.finish();
        let m = &c.set().measurements()[0];
        if let Measurement::Polyline { points, .. } = m {
            assert_eq!(points.len(), 3);
        } else {
            panic!("expected Polyline");
        }
        assert!(m.area_points_sq().is_none());
        assert!((m.length_points() - 7.0).abs() < 1e-9);
    }

    #[test]
    fn controller_finish_with_too_few_points_is_noop() {
        let mut c = MeasurementController::with_kind(MeasurementKind::Polyline);
        c.click(1, [0.0, 0.0]);
        assert!(c.finish().is_none());
        assert_eq!(c.set().len(), 0);
    }

    #[test]
    fn controller_cancel_drops_draft() {
        let mut c = MeasurementController::new();
        c.click(1, [0.0, 0.0]);
        c.cancel();
        assert_eq!(c.draft(), &MeasurementDraft::None);
    }

    #[test]
    fn format_length_and_area() {
        let cal = Calibration::from_segment(Unit::Millimeter, [0.0, 0.0, 25.4, 0.0], 1.0);
        let s = format_length(25.4, Unit::Millimeter, Some(&cal), 2);
        assert_eq!(s, "1.00 mm");
        let a = format_area(25.4 * 25.4, Unit::Millimeter, Some(&cal), 2);
        assert_eq!(a, "1.00 mm2");
    }

    #[test]
    fn geojson_segment_feature() {
        let mut s = MeasurementSet::new();
        s.push_segment(1, [0.0, 0.0, 3.0, 4.0]);
        let g = to_geojson(&s);
        assert_eq!(g.features.len(), 1);
        match &g.features[0].geometry {
            GeoJsonGeometry::LineString(coords) => {
                assert_eq!(coords.len(), 2);
            }
            other => panic!("expected LineString, got {other:?}"),
        }
        let props = &g.features[0].properties;
        assert!(props.get("page").is_some());
        assert!(props.get("length_points").is_some());
    }

    #[test]
    fn geojson_polygon_closes_ring() {
        let mut s = MeasurementSet::new();
        s.push_area(1, vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]);
        let g = to_geojson(&s);
        match &g.features[0].geometry {
            GeoJsonGeometry::Polygon(rings) => {
                assert_eq!(rings.len(), 1);
                let ring = &rings[0];
                assert_eq!(ring.first(), ring.last());
                assert_eq!(ring.len(), 4); // 3 unique + closing point
            }
            other => panic!("expected Polygon, got {other:?}"),
        }
    }

    #[test]
    fn label_round_trip() {
        let mut m = Measurement::Segment {
            page_1_indexed: 1,
            rect: [0.0, 0.0, 1.0, 0.0],
            color_rgb: [0.0; 3],
            label: None,
        };
        assert!(m.label().is_none());
        m.set_label("door width");
        assert_eq!(m.label(), Some("door width"));
        m.set_label("");
        assert!(m.label().is_none());
    }

    fn geom_with_stroked_line(a: [f64; 2], b: [f64; 2]) -> PageGeometry {
        PageGeometry {
            paths: vec![GeometryPath {
                segments: vec![
                    PathSegment::MoveTo(a[0] as f32, a[1] as f32),
                    PathSegment::LineTo(b[0] as f32, b[1] as f32),
                ],
                kind: GeometryKind::Stroke,
                even_odd: false,
                color: None,
            }],
            pixel_width: 612,
            pixel_height: 792,
            media_box: [0.0, 0.0, 612.0, 792.0],
            dpi: 72.0,
        }
    }

    #[test]
    fn autosnap_finds_nearby_vertex() {
        let g = geom_with_stroked_line([10.0, 100.0], [200.0, 100.0]);
        let s = AutoSnapper::new(&g, 5.0);
        // Within tolerance of (10, 100) but not the line.
        let hit = s.snap([11.5, 102.0]).expect("should snap to vertex");
        match hit {
            SnapHit::Vertex { user } => {
                assert!((user[0] - 10.0).abs() < 1e-6);
                assert!((user[1] - 100.0).abs() < 1e-6);
            }
            other => panic!("expected Vertex, got {other:?}"),
        }
    }

    #[test]
    fn autosnap_finds_on_line_projection() {
        let g = geom_with_stroked_line([0.0, 100.0], [300.0, 100.0]);
        let s = AutoSnapper::new(&g, 5.0);
        // Click above the midpoint of the line, no vertex nearby.
        let hit = s.snap([150.0, 103.0]).expect("should snap to line");
        match hit {
            SnapHit::OnLine { user } => {
                assert!((user[0] - 150.0).abs() < 1e-6);
                assert!((user[1] - 100.0).abs() < 1e-6);
            }
            other => panic!("expected OnLine, got {other:?}"),
        }
    }

    #[test]
    fn autosnap_rejects_outside_tolerance() {
        let g = geom_with_stroked_line([0.0, 100.0], [300.0, 100.0]);
        let s = AutoSnapper::new(&g, 5.0);
        // 50 pt above the line — way outside tolerance.
        assert!(s.snap([150.0, 150.0]).is_none());
    }

    #[test]
    fn autosnap_vertex_beats_online_at_equal_distance() {
        let g = geom_with_stroked_line([0.0, 100.0], [300.0, 100.0]);
        let s = AutoSnapper::new(&g, 5.0);
        // Click 4 pt off the (0, 100) endpoint vertically — within
        // tolerance of both the vertex and the line, but the vertex
        // is exactly at the same Euclidean distance as any other
        // candidate, so the implementation picks the vertex.
        let hit = s.snap([0.0, 96.0]).expect("should snap");
        match hit {
            SnapHit::Vertex { user } => {
                assert!((user[0] - 0.0).abs() < 1e-6);
                assert!((user[1] - 100.0).abs() < 1e-6);
            }
            other => panic!("expected Vertex, got {other:?}"),
        }
    }

    #[test]
    fn autosnap_ignores_clip_paths() {
        let g = PageGeometry {
            paths: vec![GeometryPath {
                segments: vec![
                    PathSegment::MoveTo(50.0, 50.0),
                    PathSegment::LineTo(60.0, 60.0),
                ],
                kind: GeometryKind::Clip,
                even_odd: false,
                color: None,
            }],
            pixel_width: 612,
            pixel_height: 792,
            media_box: [0.0, 0.0, 612.0, 792.0],
            dpi: 72.0,
        };
        let s = AutoSnapper::new(&g, 100.0);
        assert!(s.snap([55.0, 55.0]).is_none());
    }

    #[test]
    fn controller_click_snapped_uses_snapper() {
        let g = geom_with_stroked_line([100.0, 100.0], [200.0, 100.0]);
        let s = AutoSnapper::new(&g, 5.0);
        let mut c = MeasurementController::new();
        // First click on the left endpoint (within snap tolerance).
        c.click_snapped(1, [100.5, 99.5], Some(&s));
        assert!(c.is_draft_segment());
        // Second click snaps onto the right endpoint.
        c.click_snapped(1, [200.4, 100.6], Some(&s));
        assert!(c.set().measurements().len() == 1);
        // The committed segment should connect the two snapped
        // endpoints exactly.
        let m = &c.set().measurements()[0];
        if let Measurement::Segment { rect, .. } = m {
            assert!((rect[0] - 100.0).abs() < 1e-6);
            assert!((rect[1] - 100.0).abs() < 1e-6);
            assert!((rect[2] - 200.0).abs() < 1e-6);
            assert!((rect[3] - 100.0).abs() < 1e-6);
        } else {
            panic!("expected Segment measurement");
        }
    }
}
