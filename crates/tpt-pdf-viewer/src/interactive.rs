//! Navigation, zoom, bookmarks, and links — the parts of the viewer's
//! interaction layer that don't belong in the data model.
//!
//! Phase 10.2 keeps these as pure-Rust, framework-agnostic state
//! holders. The windowing layer (Phase 10.1) wires them to the
//! actual event loop.

use serde::{Deserialize, Serialize};
use tpt_pdf_core::object::Rect;
use tpt_pdf_core::PdfDocument;

use crate::annotation::Point;

/// Discrete zoom step. The controller rounds to the nearest step on
/// `zoom_in` / `zoom_out`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ZoomMode {
    /// Zoom level is a multiplier (1.0 = 100%). Manual zoom.
    Manual(f64),
    /// Page fits the viewport width, height is allowed to overflow.
    FitWidth,
    /// Whole page fits in the viewport, preserving aspect ratio.
    FitPage,
}

impl Default for ZoomMode {
    fn default() -> Self {
        ZoomMode::FitPage
    }
}

#[derive(Debug, Default, Clone)]
pub struct ZoomController {
    mode: ZoomMode,
    last_viewport: Option<(f64, f64)>,
    cached_page_size: Option<(f64, f64)>,
}

impl ZoomController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mode(&self) -> ZoomMode {
        self.mode
    }

    pub fn factor(&self) -> f64 {
        match self.mode {
            ZoomMode::Manual(v) => v,
            ZoomMode::FitWidth => 1.0,
            ZoomMode::FitPage => 1.0,
        }
    }

    pub fn set_viewport(&mut self, width: f64, height: f64) {
        self.last_viewport = Some((width.max(1.0), height.max(1.0)));
        match self.mode {
            ZoomMode::FitWidth => {
                if let Some(p) = self.cached_page_size {
                    self.mode = ZoomMode::Manual(width / p.0);
                }
            }
            ZoomMode::FitPage => {
                if let Some(p) = self.cached_page_size {
                    let sx = width / p.0;
                    let sy = height / p.1;
                    self.mode = ZoomMode::Manual(sx.min(sy));
                }
            }
            ZoomMode::Manual(_) => {}
        }
    }

    pub fn set_page_size(&mut self, width: f64, height: f64) {
        self.cached_page_size = Some((width.max(1.0), height.max(1.0)));
    }

    pub fn zoom_in(&mut self) {
        let current = self.factor();
        self.mode = ZoomMode::Manual((current * 1.25).clamp(0.1, 10.0));
    }

    pub fn zoom_out(&mut self) {
        let current = self.factor();
        self.mode = ZoomMode::Manual((current / 1.25).clamp(0.1, 10.0));
    }

    pub fn zoom_to_fit(&mut self) {
        self.mode = ZoomMode::FitPage;
        if let Some((w, h)) = self.last_viewport {
            self.set_viewport(w, h);
        }
    }

    pub fn zoom_to_width(&mut self) {
        self.mode = ZoomMode::FitWidth;
        if let Some((w, h)) = self.last_viewport {
            self.set_viewport(w, h);
        }
    }

    pub fn set_zoom(&mut self, factor: f64) {
        self.mode = ZoomMode::Manual(factor.max(0.1).min(10.0));
    }
}

#[derive(Debug, Default, Clone)]
pub struct PanController {
    offset: Point,
    drag_anchor: Option<Point>,
}

impl PanController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn offset(&self) -> Point {
        self.offset
    }

    pub fn begin_drag(&mut self, anchor: Point) {
        self.drag_anchor = Some(anchor);
    }

    pub fn update_drag(&mut self, current: Point) {
        if let Some(anchor) = self.drag_anchor {
            self.offset = Point::new(
                self.offset.x + (current.x - anchor.x),
                self.offset.y + (current.y - anchor.y),
            );
            self.drag_anchor = Some(current);
        }
    }

    pub fn end_drag(&mut self) {
        self.drag_anchor = None;
    }

    pub fn reset(&mut self) {
        self.offset = Point::new(0.0, 0.0);
        self.drag_anchor = None;
    }
}

/// Bookmark / outline controller. Reads the `/Outlines` tree from the
/// catalog and flattens it for sidebar display.
#[derive(Debug, Default, Clone)]
pub struct BookmarkController {
    entries: Vec<BookmarkEntry>,
    cursor: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookmarkEntry {
    pub title: String,
    pub page: u32,
    /// Vertical position in page user-space, when the bookmark targets
    /// a specific point rather than just the page.
    pub dest_y: Option<f64>,
    pub children: Vec<BookmarkEntry>,
}

impl BookmarkController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entries(&self) -> &[BookmarkEntry] {
        &self.entries
    }

    pub fn current(&self) -> Option<&BookmarkEntry> {
        self.cursor.and_then(|i| self.flat().get(i).copied())
    }

    pub fn set_cursor(&mut self, flat_index: usize) {
        if flat_index < self.flat().len() {
            self.cursor = Some(flat_index);
        }
    }

    /// Replace the outline tree, e.g. after loading a new document.
    pub fn load_from_document(&mut self, doc: &PdfDocument) {
        self.entries = read_outline(doc);
        self.cursor = None;
    }

    /// Flatten the tree depth-first, in display order. Useful for
    /// keyboard navigation.
    pub fn flat(&self) -> Vec<&BookmarkEntry> {
        let mut out = Vec::new();
        for e in &self.entries {
            flatten_into(e, &mut out);
        }
        out
    }
}

fn flatten_into<'a>(e: &'a BookmarkEntry, out: &mut Vec<&'a BookmarkEntry>) {
    out.push(e);
    for c in &e.children {
        flatten_into(c, out);
    }
}

fn read_outline(doc: &PdfDocument) -> Vec<BookmarkEntry> {
    let Some(inner) = doc.inner.as_ref() else {
        return Vec::new();
    };
    let catalog = match inner.catalog() {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let outlines = match catalog.get(b"Outlines").and_then(|o| o.as_dict()) {
        Ok(o) => o,
        Err(_) => return Vec::new(),
    };
    let first = outlines
        .get(b"First")
        .ok()
        .and_then(|f| f.as_reference().ok());
    let mut out = Vec::new();
    if let Some(first_id) = first {
        read_outline_recursive(inner, first_id, &mut out);
    }
    out
}

fn read_outline_recursive(
    doc: &lopdf::Document,
    id: (u32, u16),
    out: &mut Vec<BookmarkEntry>,
) {
    let obj = match doc.get_object(id) {
        Ok(o) => o,
        Err(_) => return,
    };
    let dict = match obj.as_dict() {
        Ok(d) => d,
        Err(_) => return,
    };
    let title = dict
        .get(b"Title")
        .ok()
        .and_then(|t| t.as_str().ok())
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let (page, dest_y) = dest_to_page(
        doc,
        dict.get(b"Dest").ok().or_else(|| dict.get(b"A").ok()),
    );
    let mut children = Vec::new();
    if let Ok(first) = dict.get(b"First").and_then(|f| f.as_reference()) {
        read_outline_recursive(doc, first, &mut children);
    }
    out.push(BookmarkEntry {
        title,
        page,
        dest_y,
        children,
    });
    if let Ok(next) = dict.get(b"Next").and_then(|n| n.as_reference()) {
        read_outline_recursive(doc, next, out);
    }
}

fn dest_to_page(doc: &lopdf::Document, target: Option<&lopdf::Object>) -> (u32, Option<f64>) {
    let Some(obj) = target else {
        return (0, None);
    };
    match obj {
        lopdf::Object::Array(arr) => dest_array_to_page(doc, arr),
        lopdf::Object::Reference(id) => {
            if let Ok(d) = doc.get_object(*id) {
                if let lopdf::Object::Array(arr) = d {
                    return dest_array_to_page(doc, arr);
                }
            }
            (0, None)
        }
        _ => (0, None),
    }
}

fn dest_array_to_page(doc: &lopdf::Document, arr: &[lopdf::Object]) -> (u32, Option<f64>) {
    if arr.is_empty() {
        return (0, None);
    }
    let page_ref = match &arr[0] {
        lopdf::Object::Reference(r) => *r,
        _ => return (0, None),
    };
    let page_index = page_index_for_ref(doc, page_ref) as u32;
    let dest_y = arr.get(2).and_then(|v| match v {
        lopdf::Object::Real(r) => Some(*r as f64),
        lopdf::Object::Integer(i) => Some(*i as f64),
        _ => None,
    });
    (page_index, dest_y)
}

fn page_index_for_ref(doc: &lopdf::Document, page_ref: (u32, u16)) -> usize {
    let pages = doc.get_pages();
    for (page_num, id) in pages.iter() {
        if *id == page_ref {
            return *page_num as usize;
        }
    }
    0
}

/// Hyperlink / GoTo target returned by the link controller. The
/// `Rect` is in page user-space; clicking on the corresponding
/// viewport rectangle triggers a navigation to `page` at `dest_y`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkTarget {
    pub page: u32,
    pub dest_y: Option<f64>,
    pub rect: Rect,
    pub kind: LinkKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkKind {
    Internal,
    External,
}

#[derive(Debug, Default, Clone)]
pub struct LinkController {
    /// Links for the page currently shown.
    current: Vec<LinkTarget>,
}

impl LinkController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn current(&self) -> &[LinkTarget] {
        &self.current
    }

    /// Read all link annotations for `page` and cache them for the
    /// hit-tester to consume.
    pub fn load_page(&mut self, doc: &PdfDocument, page: u32) {
        self.current = read_links(doc, page);
    }

    /// Return the topmost link whose rect contains `point` (in page
    /// user-space, y-up).
    pub fn hit(&self, point: Point) -> Option<&LinkTarget> {
        self.current
            .iter()
            .rev()
            .find(|l| point_in_rect(point, l.rect))
    }
}

fn point_in_rect(p: Point, r: Rect) -> bool {
    p.x >= r.x1 && p.x <= r.x2 && p.y >= r.y1 && p.y <= r.y2
}

fn read_links(doc: &PdfDocument, page: u32) -> Vec<LinkTarget> {
    let Some(inner) = doc.inner.as_ref() else {
        return Vec::new();
    };
    let page_ref = match doc.pages.get((page as usize).saturating_sub(1)) {
        Some(p) => p,
        None => return Vec::new(),
    };
    let object_id = (page_ref.object_number as u32, 0);
    let obj = match inner.get_object(object_id) {
        Ok(o) => o,
        Err(_) => return Vec::new(),
    };
    let dict = match obj.as_dict() {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };
    let annots = match dict.get(b"Annots").and_then(|a| a.as_array()) {
        Ok(a) => a,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for entry in annots {
        let id = match entry.as_reference() {
            Ok(r) => r,
            Err(_) => continue,
        };
        let ann_obj = match inner.get_object(id) {
            Ok(o) => o,
            Err(_) => continue,
        };
        let ann = match ann_obj.as_dict() {
            Ok(d) => d,
            Err(_) => continue,
        };
        let subtype = ann
            .get(b"Subtype")
            .ok()
            .and_then(|s| s.as_name().ok())
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .unwrap_or_default();
        if subtype != "Link" {
            continue;
        }
        let rect = match ann.get(b"Rect").and_then(|r| r.as_array()) {
            Ok(arr) if arr.len() >= 4 => {
                let x1 = as_f64(&arr[0]).unwrap_or(0.0);
                let y1 = as_f64(&arr[1]).unwrap_or(0.0);
                let x2 = as_f64(&arr[2]).unwrap_or(0.0);
                let y2 = as_f64(&arr[3]).unwrap_or(0.0);
                Rect::new(x1, y1, x2, y2)
            }
            _ => continue,
        };
        if let Some(dest) = ann.get(b"Dest").ok() {
            let (p, y) = dest_to_page(inner, Some(dest));
            if p != 0 {
                out.push(LinkTarget {
                    page: p,
                    dest_y: y,
                    rect,
                    kind: LinkKind::Internal,
                });
                continue;
            }
        }
        if let Some(action) = ann.get(b"A").ok() {
            if let Ok(dict) = action.as_dict() {
                if let Ok(subtype) = dict.get(b"S").and_then(|s| s.as_name()) {
                    if subtype == b"URI" {
                        out.push(LinkTarget {
                            page,
                            dest_y: None,
                            rect,
                            kind: LinkKind::External,
                        });
                        continue;
                    }
                }
            }
            let (p, y) = dest_to_page(inner, Some(action));
            if p != 0 {
                out.push(LinkTarget {
                    page: p,
                    dest_y: y,
                    rect,
                    kind: LinkKind::Internal,
                });
            }
        }
    }
    out
}

fn as_f64(obj: &lopdf::Object) -> Option<f64> {
    match obj {
        lopdf::Object::Real(r) => Some(*r as f64),
        lopdf::Object::Integer(i) => Some(*i as f64),
        _ => None,
    }
}

/// Search controller placeholder — the real search is in
/// `crate::search::SearchController`. This thin wrapper keeps
/// `crate::interactive::SearchController` available for callers
/// that prefer to import everything from the interactive layer.
#[derive(Debug, Default, Clone)]
pub struct SearchController;

impl SearchController {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug, Default, Clone)]
pub struct SearchResult;

#[derive(Debug, Default, Clone)]
pub struct AnnotationController;

impl AnnotationController {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug, Default, Clone)]
pub struct InteractiveFeatures {
    pub zoom: ZoomController,
    pub pan: PanController,
    pub search: SearchController,
    pub bookmarks: BookmarkController,
    pub annotations: AnnotationController,
}

impl InteractiveFeatures {
    pub fn new() -> Self {
        Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_round_trip() {
        let mut z = ZoomController::new();
        z.set_page_size(100.0, 200.0);
        z.set_viewport(400.0, 800.0);
        let f = z.factor();
        assert!(f > 0.0);
        z.zoom_in();
        assert!(z.factor() > f);
        z.zoom_out();
        z.zoom_out();
        assert!(z.factor() < f + 0.001);
    }

    #[test]
    fn pan_drag_updates_offset() {
        let mut p = PanController::new();
        p.begin_drag(Point::new(0.0, 0.0));
        p.update_drag(Point::new(10.0, 5.0));
        assert_eq!(p.offset().x, 10.0);
        assert_eq!(p.offset().y, 5.0);
        p.end_drag();
        p.update_drag(Point::new(100.0, 100.0));
        // After end_drag, drag updates should be no-ops.
        assert_eq!(p.offset().x, 10.0);
    }

    #[test]
    fn bookmark_loads_empty_for_no_outline() {
        use tpt_pdf_generation::{PageBuilder, PdfBuilder};
        let mut builder = PdfBuilder::new();
        builder.add_page(PageBuilder::new());
        let doc = builder.build().unwrap();
        let mut bm = BookmarkController::new();
        bm.load_from_document(&doc);
        assert!(bm.entries().is_empty());
    }

    #[test]
    fn link_controller_loads_with_no_links() {
        use tpt_pdf_generation::{PageBuilder, PdfBuilder};
        let mut builder = PdfBuilder::new();
        builder.add_page(PageBuilder::new());
        let doc = builder.build().unwrap();
        let mut lc = LinkController::new();
        lc.load_page(&doc, 1);
        assert!(lc.current().is_empty());
        assert!(lc.hit(Point::new(50.0, 700.0)).is_none());
    }
}
