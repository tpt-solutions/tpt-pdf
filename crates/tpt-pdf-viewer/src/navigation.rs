//! Phase 10.2 — clickable links, back/forward navigation history, and
//! thumbnail rendering.
//!
//! These are deliberately small, framework-agnostic controllers. The
//! crate does not include a UI layer; an embedder's sidebar or toolbar
//! calls these types directly.

use std::collections::VecDeque;

use tpt_pdf_core::{Page, PdfDocument};
use tpt_pdf_render::page::PageRenderer;
use tpt_pdf_render::target::Bitmap;

// =================================================================
// Links
// =================================================================

/// What a clickable link points at.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkTarget {
    /// A page in the current document (1-indexed).
    Internal(usize),
    /// An external URI (http, https, mailto, file, etc.).
    External(String),
    /// A file path embedded in the document.
    File(String),
    /// Unrecognised target (we keep the raw bytes for inspection).
    Other(String),
}

/// One `/Link` annotation extracted from a page.
#[derive(Debug, Clone, PartialEq)]
pub struct PageLink {
    /// Page (1-indexed) the link lives on.
    pub page_1_indexed: usize,
    /// Rect `[x1, y1, x2, y2]` in PDF user units (origin bottom-left).
    pub rect: [f64; 4],
    pub target: LinkTarget,
}

/// Extract every `/Link` annotation on the given page.
pub fn links_on_page(doc: &PdfDocument, page_1_indexed: usize) -> Vec<PageLink> {
    let Some(inner) = doc.inner.as_ref() else {
        return Vec::new();
    };
    let page = match doc.get_page(page_1_indexed) {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };
    let Some(page_dict) = page_object_dict(inner, &page) else {
        return Vec::new();
    };
    let Ok(annots_obj) = page_dict.get(b"Annots") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for annot_ref in array_iter(inner, annots_obj.clone()) {
        let Some(annot) = resolve_dict(inner, annot_ref) else {
            continue;
        };
        let Ok(subtype) = annot.get(b"Subtype") else {
            continue;
        };
        if !matches!(subtype, lopdf::Object::Name(n) if n == b"Link") {
            continue;
        }
        let rect = annot
            .get(b"Rect")
            .ok()
            .and_then(|o| o.as_array().ok().cloned())
            .and_then(|a| rect_from_array(&a))
            .unwrap_or([0.0, 0.0, 0.0, 0.0]);
        let target = annot
            .get(b"Dest")
            .ok()
            .and_then(|o| resolve_dest(inner, o.clone()))
            .or_else(|| {
                annot
                    .get(b"A")
                    .ok()
                    .and_then(|o| action_target(inner, o.clone()))
            })
            .unwrap_or(LinkTarget::Other(String::new()));
        out.push(PageLink {
            page_1_indexed,
            rect,
            target,
        });
    }
    out
}

/// Extract every link from every page.
pub fn all_links(doc: &PdfDocument) -> Vec<PageLink> {
    let mut out = Vec::new();
    for i in 0..doc.page_count() {
        out.extend(links_on_page(doc, i + 1));
    }
    out
}

fn resolve_dest(inner: &lopdf::Document, obj: lopdf::Object) -> Option<LinkTarget> {
    match obj {
        lopdf::Object::Array(a) => {
            let page_id = a.first().and_then(|o| match o {
                lopdf::Object::Reference(id) => Some(*id),
                _ => None,
            })?;
            page_index(inner, page_id).map(LinkTarget::Internal)
        }
        lopdf::Object::String(bytes, _) => {
            let s = String::from_utf8_lossy(&bytes).into_owned();
            Some(LinkTarget::Other(s))
        }
        _ => None,
    }
}

fn action_target(inner: &lopdf::Document, obj: lopdf::Object) -> Option<LinkTarget> {
    let dict = resolve_dict(inner, obj)?;
    let Ok(action) = dict.get(b"S") else {
        return None;
    };
    let action_name = match action {
        lopdf::Object::Name(n) => n.clone(),
        _ => return None,
    };
    match action_name.as_slice() {
        b"URI" => dict.get(b"URI").ok().and_then(|o| match o {
            lopdf::Object::String(bytes, _) => Some(LinkTarget::External(
                String::from_utf8_lossy(bytes).into_owned(),
            )),
            _ => None,
        }),
        b"GoTo" => dict
            .get(b"D")
            .ok()
            .and_then(|o| resolve_dest(inner, o.clone())),
        b"Launch" | b"FileSpec" => dict.get(b"F").ok().and_then(|o| match o {
            lopdf::Object::String(bytes, _) => Some(LinkTarget::File(
                String::from_utf8_lossy(bytes).into_owned(),
            )),
            lopdf::Object::Dictionary(d) => d.get(b"F").ok().and_then(|inner| match inner {
                lopdf::Object::String(bytes, _) => Some(LinkTarget::File(
                    String::from_utf8_lossy(bytes).into_owned(),
                )),
                _ => None,
            }),
            _ => None,
        }),
        _ => Some(LinkTarget::Other(
            String::from_utf8_lossy(&action_name).into_owned(),
        )),
    }
}

fn page_index(inner: &lopdf::Document, page_id: (u32, u16)) -> Option<usize> {
    for (i, id) in inner.page_iter().enumerate() {
        if id == page_id {
            return Some(i + 1);
        }
    }
    None
}

fn page_object_dict(inner: &lopdf::Document, page: &Page) -> Option<lopdf::Dictionary> {
    let page_obj = page.inner_page.as_ref()?;
    let dict = match page_obj {
        lopdf::Object::Dictionary(d) => d.clone(),
        lopdf::Object::Reference(id) => match inner.get_object(*id).ok()? {
            lopdf::Object::Dictionary(d) => d.clone(),
            _ => return None,
        },
        _ => return None,
    };
    Some(dict)
}

fn resolve_dict(inner: &lopdf::Document, obj: lopdf::Object) -> Option<lopdf::Dictionary> {
    match obj {
        lopdf::Object::Dictionary(d) => Some(d),
        lopdf::Object::Reference(id) => match inner.get_object(id).ok()? {
            lopdf::Object::Dictionary(d) => Some(d.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn array_iter(inner: &lopdf::Document, obj: lopdf::Object) -> Vec<lopdf::Object> {
    match obj {
        lopdf::Object::Array(a) => a,
        lopdf::Object::Reference(id) => match inner.get_object(id).ok() {
            Some(lopdf::Object::Array(a)) => a.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn rect_from_array(arr: &[lopdf::Object]) -> Option<[f64; 4]> {
    if arr.len() != 4 {
        return None;
    }
    let mut out = [0.0f64; 4];
    for (i, o) in arr.iter().enumerate() {
        out[i] = match o {
            lopdf::Object::Real(r) => f64::from(*r),
            lopdf::Object::Integer(n) => *n as f64,
            _ => return None,
        };
    }
    Some(out)
}

// =================================================================
// History
// =================================================================

/// One entry in the back/forward navigation stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    /// 1-indexed page the user was on when the entry was pushed.
    pub page_1_indexed: usize,
    /// Optional bookmark name the user jumped from.
    pub from: Option<String>,
}

/// Back / forward navigation stack. Bounded — older entries fall off.
#[derive(Debug, Clone)]
pub struct History {
    back: VecDeque<HistoryEntry>,
    forward: VecDeque<HistoryEntry>,
    max_len: usize,
}

impl Default for History {
    fn default() -> Self {
        Self::new(64)
    }
}

impl History {
    pub fn new(max_len: usize) -> Self {
        Self {
            back: VecDeque::new(),
            forward: VecDeque::new(),
            max_len: max_len.max(1),
        }
    }

    /// Push the page the user just navigated to. Clears the forward
    /// stack (this is a new navigation, not a "back").
    pub fn push(&mut self, entry: HistoryEntry) {
        self.back.push_back(entry);
        while self.back.len() > self.max_len {
            self.back.pop_front();
        }
        self.forward.clear();
    }

    /// Go back one entry. `current` is where the user is now; it is kept on
    /// the forward stack so [`History::go_forward`] can return to it.
    /// Returns the entry to navigate to, or `None` at the start of history.
    pub fn go_back(&mut self, current: HistoryEntry) -> Option<HistoryEntry> {
        let entry = self.back.pop_back()?;
        self.forward.push_back(current);
        Some(entry)
    }

    /// Go forward one entry. `current` is where the user is now; it is kept
    /// on the back stack. Returns the entry to navigate to, or `None` at the
    /// end of forward history.
    pub fn go_forward(&mut self, current: HistoryEntry) -> Option<HistoryEntry> {
        let entry = self.forward.pop_back()?;
        self.back.push_back(current);
        Some(entry)
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn back_len(&self) -> usize {
        self.back.len()
    }

    pub fn forward_len(&self) -> usize {
        self.forward.len()
    }
}

// =================================================================
// Thumbnails
// =================================================================

/// One rendered thumbnail.
#[derive(Debug, Clone)]
pub struct Thumbnail {
    pub page_1_indexed: usize,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Render every page at the given (small) DPI. The MVP does this in
/// serial — embedders that need higher throughput should chunk the
/// page range and call [`thumbnail_for_page`] in parallel.
pub fn thumbnails(doc: &PdfDocument, dpi: f64) -> Vec<Thumbnail> {
    (0..doc.page_count())
        .filter_map(|i| thumbnail_for_page(doc, i + 1, dpi))
        .collect()
}

/// Render one page at the given DPI. Returns `None` on failure (and
/// records nothing — callers decide whether to surface errors).
pub fn thumbnail_for_page(doc: &PdfDocument, page_1_indexed: usize, dpi: f64) -> Option<Thumbnail> {
    let page = doc.get_page(page_1_indexed).ok()?;
    let renderer = PageRenderer::new();
    let bitmap: Bitmap = renderer.render_to_bitmap(doc, &page, dpi).ok()?;
    Some(Thumbnail {
        page_1_indexed,
        width: bitmap.width,
        height: bitmap.height,
        rgba: bitmap.data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Dictionary, Document, Object, Stream};

    fn build_pdf() -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content_id = doc.add_object(Stream::new(
            Dictionary::new(),
            b"BT /F1 12 Tf 50 700 Td (x) Tj ET".to_vec(),
        ));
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
        pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
        pages.set("Count", Object::Integer(1));
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let cid = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(cid));
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    #[test]
    fn history_push_back_forward() {
        let mut h = History::new(8);
        h.push(HistoryEntry {
            page_1_indexed: 1,
            from: None,
        });
        h.push(HistoryEntry {
            page_1_indexed: 5,
            from: None,
        });
        h.push(HistoryEntry {
            page_1_indexed: 10,
            from: None,
        });
        assert!(h.can_go_back());
        // The user is on page 12 now. Back returns to page 10; forward
        // returns to page 12, not to page 10 again.
        let here = HistoryEntry {
            page_1_indexed: 12,
            from: None,
        };
        let back = h.go_back(here.clone()).unwrap();
        assert_eq!(back.page_1_indexed, 10);
        let forward = h.go_forward(back).unwrap();
        assert_eq!(forward, here);
    }

    #[test]
    fn history_push_clears_forward() {
        let mut h = History::new(8);
        h.push(HistoryEntry {
            page_1_indexed: 1,
            from: None,
        });
        h.push(HistoryEntry {
            page_1_indexed: 5,
            from: None,
        });
        let _ = h.go_back(HistoryEntry {
            page_1_indexed: 5,
            from: None,
        });
        assert!(h.can_go_forward());
        h.push(HistoryEntry {
            page_1_indexed: 12,
            from: None,
        });
        assert!(!h.can_go_forward());
    }

    #[test]
    fn history_bounded() {
        let mut h = History::new(3);
        for i in 0..10 {
            h.push(HistoryEntry {
                page_1_indexed: i + 1,
                from: None,
            });
        }
        assert!(h.back_len() <= 3);
    }

    #[test]
    fn links_empty_when_no_annots() {
        let bytes = build_pdf();
        let doc = PdfDocument::load(&bytes).expect("load");
        assert!(links_on_page(&doc, 1).is_empty());
        assert!(all_links(&doc).is_empty());
    }

    #[test]
    fn thumbnails_render() {
        let bytes = build_pdf();
        let doc = PdfDocument::load(&bytes).expect("load");
        let thumbs = thumbnails(&doc, 36.0);
        assert_eq!(thumbs.len(), 1);
        assert!(thumbs[0].width > 0);
        assert!(thumbs[0].height > 0);
        assert_eq!(
            thumbs[0].rgba.len() as u64,
            (thumbs[0].width as u64) * (thumbs[0].height as u64) * 4
        );
    }
}
