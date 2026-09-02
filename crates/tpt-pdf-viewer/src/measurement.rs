use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tpt_pdf_core::object::Rect;
use tpt_pdf_intelligence::extractor::TextBlock;
use tpt_pdf_intelligence::Table;

use crate::PdfResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnitSystem {
    Imperial,
    Metric,
}

impl Default for UnitSystem {
    fn default() -> Self {
        UnitSystem::Metric
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeasurementScale {
    /// PDF user-space units that correspond to one real-world unit.
    pub pts_per_unit: f64,
    pub unit: UnitSystem,
    pub label: String,
}

impl Default for MeasurementScale {
    fn default() -> Self {
        Self {
            pts_per_unit: 1.0,
            unit: UnitSystem::Metric,
            label: "pt".to_string(),
        }
    }
}

impl MeasurementScale {
    /// Build a scale from a known real-world distance: `real` units = `pdf_pts` PDF points.
    pub fn from_calibration(pdf_pts: f64, real: f64, unit: UnitSystem) -> Self {
        let label = match unit {
            UnitSystem::Imperial => "in",
            UnitSystem::Metric => "mm",
        };
        Self {
            pts_per_unit: pdf_pts / real,
            unit,
            label: label.to_string(),
        }
    }

    pub fn real_to_pts(&self, real: f64) -> f64 {
        real * self.pts_per_unit
    }

    pub fn pts_to_real(&self, pts: f64) -> f64 {
        pts / self.pts_per_unit
    }

    pub fn format(&self, pts: f64) -> String {
        format!("{:.2} {}", self.pts_to_real(pts), self.label)
    }
}

/// Sidecar path for storing per-document calibration alongside the PDF.
pub fn sidecar_path(pdf: impl AsRef<Path>) -> PathBuf {
    let mut p = pdf.as_ref().to_path_buf();
    let new_ext = match p.extension().and_then(|e| e.to_str()) {
        Some(ext) => format!("{ext}.tptscale.json"),
        None => "tptscale.json".to_string(),
    };
    p.set_extension(new_ext);
    p
}

pub fn load_scale(pdf: impl AsRef<Path>) -> Option<MeasurementScale> {
    let p = sidecar_path(pdf);
    let bytes = std::fs::read(&p).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn save_scale(pdf: impl AsRef<Path>, scale: &MeasurementScale) -> PdfResult<()> {
    let p = sidecar_path(pdf);
    let bytes = serde_json::to_vec_pretty(scale)
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("scale encode: {e}")))?;
    std::fs::write(&p, bytes)?;
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub struct Measurement {
    pub start: (f64, f64),
    pub end: (f64, f64),
}

impl Measurement {
    pub fn distance_pts(&self) -> f64 {
        let dx = self.end.0 - self.start.0;
        let dy = self.end.1 - self.start.1;
        (dx * dx + dy * dy).sqrt()
    }

    pub fn format(&self, scale: &MeasurementScale) -> String {
        scale.format(self.distance_pts())
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AreaMeasurement {
    pub polygon: Vec<(f64, f64)>,
}

impl AreaMeasurement {
    /// Shoelace formula in PDF user-space points squared.
    pub fn area_pts2(&self) -> f64 {
        if self.polygon.len() < 3 {
            return 0.0;
        }
        let mut sum = 0.0;
        for i in 0..self.polygon.len() {
            let (x1, y1) = self.polygon[i];
            let (x2, y2) = self.polygon[(i + 1) % self.polygon.len()];
            sum += x1 * y2 - x2 * y1;
        }
        (sum / 2.0).abs()
    }

    pub fn perimeter_pts(&self) -> f64 {
        if self.polygon.len() < 2 {
            return 0.0;
        }
        let mut total = 0.0;
        for i in 0..self.polygon.len() {
            let (x1, y1) = self.polygon[i];
            let (x2, y2) = self.polygon[(i + 1) % self.polygon.len()];
            total += ((x2 - x1).powi(2) + (y2 - y1).powi(2)).sqrt();
        }
        total
    }

    pub fn format_area(&self, scale: &MeasurementScale) -> String {
        let real_area = self.area_pts2() / (scale.pts_per_unit * scale.pts_per_unit);
        let unit_sq = match scale.unit {
            UnitSystem::Imperial => "in²",
            UnitSystem::Metric => "mm²",
        };
        format!("{real_area:.2} {unit_sq}")
    }

    pub fn format_perimeter(&self, scale: &MeasurementScale) -> String {
        scale.format(self.perimeter_pts())
    }
}

/// Best-effort dimension extraction: given the table on a page, return the
/// minimum and maximum (width, height) across all cells in PDF points. This
/// is the "auto measurement" path: a user clicking on a table column gets
/// a sensible default. Vector snapping to exact line geometry is deferred
/// until `tpt-pdf-render` exposes the underlying Path objects.
pub fn auto_table_dimensions(table: &Table) -> Option<(f64, f64)> {
    if table.rows.is_empty() {
        return None;
    }
    let mut max_w = 0.0_f64;
    let mut max_h = 0.0_f64;
    for row in &table.rows {
        for cell in row {
            max_w = max_w.max(cell.bbox.width());
            max_h = max_h.max(cell.bbox.height());
        }
    }
    if max_w == 0.0 && max_h == 0.0 {
        None
    } else {
        Some((max_w, max_h))
    }
}

/// Compute scale assuming a printed table cell is, say, 8.5mm wide (a common
/// table-cell default). Returns None if the inferred scale is degenerate.
pub fn scale_from_table(table: &Table, assumed_cell_pts: f64, unit: UnitSystem) -> Option<MeasurementScale> {
    let (w, _h) = auto_table_dimensions(table)?;
    if w <= 0.0 {
        return None;
    }
    Some(MeasurementScale::from_calibration(w, assumed_cell_pts, unit))
}

pub fn blocks_within(blocks: &[TextBlock], rect: &Rect) -> Vec<&TextBlock> {
    blocks
        .iter()
        .filter(|b| {
            b.bbox.x1 >= rect.x1
                && b.bbox.x2 <= rect.x2
                && b.bbox.y1 >= rect.y1
                && b.bbox.y2 <= rect.y2
        })
        .collect()
}
