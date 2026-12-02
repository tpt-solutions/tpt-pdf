//! Phase 10.5 — keyboard shortcuts, dark-mode inversion, recent-files,
//! and a multi-document tab model.
//!
//! These are framework-agnostic building blocks. The actual winit
//! event loop translates keystrokes into [`KeyAction`] calls; the
//! embedder that drives `PdfViewer` does the same.

use std::path::PathBuf;

use crate::PdfViewer;

/// One named, semantic action the viewer can take. Embedders map their
/// keymap (or UI buttons) to these instead of hard-coding behavior in
/// `PdfViewer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    NextPage,
    PreviousPage,
    JumpFirstPage,
    JumpLastPage,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ZoomFitWidth,
    PanUp,
    PanDown,
    PanLeft,
    PanRight,
    ToggleDarkMode,
    CloseTab,
    NextTab,
    PreviousTab,
    OpenFile,
    /// Phase 10.5 polish: enter / leave presentation mode.
    TogglePresentation,
    /// Phase 10.5 polish: advance one slide (only meaningful in
    /// presentation mode).
    PresentationNext,
    PresentationPrevious,
    /// Undo the last edit recorded with `PdfViewer::edit_overlay`.
    Undo,
    /// Redo the last undone edit.
    Redo,
    /// Open the find box. Search state lives with the embedder (see
    /// `SearchSession`), so `apply_action` does not handle this.
    Find,
    /// Step to the next search hit (embedder-owned, like `Find`).
    FindNext,
    /// Step to the previous search hit (embedder-owned, like `Find`).
    FindPrevious,
}

/// Default keymap. Embedders can ignore this and roll their own — the
/// `KeyAction` enum is the contract.
///
/// Mapping (mnemonic, not a literal keycode):
///   PgDn / Space   → NextPage
///   PgUp / b       → PreviousPage
///   Home           → JumpFirstPage
///   End            → JumpLastPage
///   Ctrl + + / =   → ZoomIn
///   Ctrl + -       → ZoomOut
///   Ctrl + 0       → ZoomReset
///   Ctrl + 9       → ZoomFitWidth
///   Arrow keys     → Pan
///   Ctrl + d       → ToggleDarkMode
///   Ctrl + w       → CloseTab
///   Ctrl + Tab     → NextTab
///   Ctrl + Shift+Tab → PreviousTab
///   Ctrl + o       → OpenFile
///   Ctrl + z       → Undo
///   Ctrl + y       → Redo
///   Ctrl + f       → Find
///   Ctrl + g       → FindNext
///   Ctrl + Shift+g → FindPrevious
pub fn default_keymap(action: KeyAction) -> &'static str {
    match action {
        KeyAction::NextPage => "PageDown | Space",
        KeyAction::PreviousPage => "PageUp | b",
        KeyAction::JumpFirstPage => "Home",
        KeyAction::JumpLastPage => "End",
        KeyAction::ZoomIn => "Ctrl+=",
        KeyAction::ZoomOut => "Ctrl+-",
        KeyAction::ZoomReset => "Ctrl+0",
        KeyAction::ZoomFitWidth => "Ctrl+9",
        KeyAction::PanUp => "ArrowUp",
        KeyAction::PanDown => "ArrowDown",
        KeyAction::PanLeft => "ArrowLeft",
        KeyAction::PanRight => "ArrowRight",
        KeyAction::ToggleDarkMode => "Ctrl+d",
        KeyAction::CloseTab => "Ctrl+w",
        KeyAction::NextTab => "Ctrl+Tab",
        KeyAction::PreviousTab => "Ctrl+Shift+Tab",
        KeyAction::OpenFile => "Ctrl+o",
        KeyAction::TogglePresentation => "F5",
        KeyAction::PresentationNext => "PageDown | Space | ArrowRight",
        KeyAction::PresentationPrevious => "PageUp | ArrowLeft",
        KeyAction::Undo => "Ctrl+z",
        KeyAction::Redo => "Ctrl+y",
        KeyAction::Find => "Ctrl+f",
        KeyAction::FindNext => "Ctrl+g",
        KeyAction::FindPrevious => "Ctrl+Shift+g",
    }
}

/// Apply a [`KeyAction`] to a [`PdfViewer`]. Returns true if the
/// action produced a state change the caller might want to redraw for.
pub fn apply_action(viewer: &mut PdfViewer, action: KeyAction) -> bool {
    match action {
        KeyAction::NextPage => {
            viewer.next_page();
            true
        }
        KeyAction::PreviousPage => {
            viewer.previous_page();
            true
        }
        KeyAction::JumpFirstPage => viewer.goto_page(0).is_ok(),
        KeyAction::JumpLastPage => {
            let last = viewer.page_count().saturating_sub(1);
            viewer.goto_page(last).is_ok()
        }
        KeyAction::ZoomIn => {
            viewer.zoom_by(1.25);
            true
        }
        KeyAction::ZoomOut => {
            viewer.zoom_by(0.8);
            true
        }
        KeyAction::ZoomReset => {
            viewer.zoom_reset();
            true
        }
        KeyAction::ZoomFitWidth => {
            // No window-size info available in the framework-agnostic
            // viewer; collapse to zoom_reset as the best default.
            viewer.zoom_reset();
            true
        }
        KeyAction::PanUp => {
            let vp = viewer.viewport();
            viewer.pan_by(0.0, -vp.zoom * 32.0);
            true
        }
        KeyAction::PanDown => {
            let vp = viewer.viewport();
            viewer.pan_by(0.0, vp.zoom * 32.0);
            true
        }
        KeyAction::PanLeft => {
            let vp = viewer.viewport();
            viewer.pan_by(-vp.zoom * 32.0, 0.0);
            true
        }
        KeyAction::PanRight => {
            let vp = viewer.viewport();
            viewer.pan_by(vp.zoom * 32.0, 0.0);
            true
        }
        KeyAction::ToggleDarkMode => {
            viewer.renderer_mut().toggle_dark_mode();
            true
        }
        KeyAction::CloseTab | KeyAction::NextTab | KeyAction::PreviousTab => {
            // Tab management is owned by `TabManager`, not the viewer.
            false
        }
        KeyAction::OpenFile => false,
        KeyAction::Find | KeyAction::FindNext | KeyAction::FindPrevious => {
            // Search state is owned by the embedder's find UI.
            false
        }
        KeyAction::Undo => viewer.undo_edit().is_some(),
        KeyAction::Redo => viewer.redo_edit().is_some(),
        KeyAction::TogglePresentation => {
            if viewer.is_presentation_active() {
                viewer.exit_presentation();
            } else {
                viewer.enter_presentation();
            }
            true
        }
        KeyAction::PresentationNext => viewer.presentation_next(),
        KeyAction::PresentationPrevious => viewer.presentation_previous(),
    }
}

// ================================================================
// Dark-mode inversion
// ================================================================

/// Toggle for the dark-mode overlay applied to the most recent bitmap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DarkMode {
    enabled: bool,
}

impl DarkMode {
    pub fn new() -> Self {
        Self { enabled: false }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn toggle(&mut self) {
        self.enabled = !self.enabled;
    }

    /// Apply dark-mode inversion in place to an RGBA8 buffer. Pure
    /// function — `pixel_in` is the original byte, `pixel_out` is the
    /// returned byte. Uses the simple `(255 - r, 255 - g, 255 - b)`
    /// inversion; alpha is preserved.
    pub fn apply(&self, rgba: &mut [u8]) {
        if !self.enabled {
            return;
        }
        rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|px| {
            px[0] = 255 - px[0];
            px[1] = 255 - px[1];
            px[2] = 255 - px[2];
            // alpha unchanged
        });
    }
}

// ================================================================
// Tab management (multi-document)
// ================================================================

/// One open document in the tab strip.
#[derive(Debug, Clone)]
pub struct Tab {
    pub path: PathBuf,
    pub title: String,
    pub page_count: usize,
}

/// Multi-document tab manager. Newest tab is the active one; closing
/// moves focus to the right neighbour (or the left if you closed the
/// last one).
#[derive(Debug, Clone, Default)]
pub struct TabManager {
    tabs: Vec<Tab>,
    active: Option<usize>,
}

impl TabManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open(&mut self, path: PathBuf, page_count: usize) {
        let title = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        self.tabs.push(Tab {
            path,
            title,
            page_count,
        });
        self.active = Some(self.tabs.len() - 1);
    }

    pub fn close(&mut self, index: usize) -> Option<Tab> {
        if index >= self.tabs.len() {
            return None;
        }
        let removed = self.tabs.remove(index);
        match self.active {
            Some(a) if a >= self.tabs.len() => {
                self.active = if self.tabs.is_empty() {
                    None
                } else {
                    Some(self.tabs.len() - 1)
                };
            }
            Some(a) if a > index => {
                self.active = Some(a - 1);
            }
            _ => {}
        }
        Some(removed)
    }

    pub fn active(&self) -> Option<&Tab> {
        self.active.and_then(|i| self.tabs.get(i))
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    pub fn set_active(&mut self, index: usize) -> bool {
        if index < self.tabs.len() {
            self.active = Some(index);
            true
        } else {
            false
        }
    }

    pub fn next_tab(&mut self) -> bool {
        if self.tabs.is_empty() {
            return false;
        }
        let next = (self.active.unwrap_or(0) + 1) % self.tabs.len();
        self.active = Some(next);
        true
    }

    pub fn previous_tab(&mut self) -> bool {
        if self.tabs.is_empty() {
            return false;
        }
        let len = self.tabs.len();
        let prev = (self.active.unwrap_or(0) + len - 1) % len;
        self.active = Some(prev);
        true
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }
}

// ================================================================
// Recent files
// ================================================================

#[derive(Debug, Clone, Default)]
pub struct RecentFiles {
    paths: Vec<PathBuf>,
    max_len: usize,
}

impl RecentFiles {
    pub fn new(max_len: usize) -> Self {
        Self {
            paths: Vec::new(),
            max_len: max_len.max(1),
        }
    }

    /// Add `path` to the top of the list, deduplicating and bounding
    /// the length.
    pub fn push(&mut self, path: PathBuf) {
        self.paths.retain(|p| p != &path);
        self.paths.insert(0, path);
        while self.paths.len() > self.max_len {
            self.paths.pop();
        }
    }

    pub fn iter(&self) -> std::slice::Iter<'_, PathBuf> {
        self.paths.iter()
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }
}

// ================================================================
// Drag-and-drop file opening
// ================================================================

/// Classify a drop event payload into a PDF we can open, a recognised
/// non-PDF (e.g. an image dropped on a viewer), or junk we should
/// silently ignore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropKind {
    /// A file path that looks like a PDF (by extension) and exists on
    /// disk. Embedders can hand it straight to `open_dropped_path`.
    Pdf(PathBuf),
    /// A file path that exists but doesn't have a `.pdf` extension.
    /// Useful for surfacing a "wrong file type" message to the user.
    NonPdf(PathBuf),
    /// A URI (`file://…` from a browser drop) that decodes to a PDF
    /// path. Use [`decode_file_uri`] first to convert.
    FileUri(PathBuf),
    /// Raw bytes dropped (e.g. from another app that hands us the
    /// payload directly rather than a path). Caller is responsible
    /// for deciding whether to write to a temp file or pass straight to
    /// `PdfDocument::load`.
    Bytes,
    /// Anything else — empty string, plain-text, an HTML link, etc.
    Unknown,
}

/// Quick test for a `.pdf` (or `.PDF`) extension. Does not touch the
/// filesystem; pair with [`std::path::Path::exists`] before opening.
pub fn looks_like_pdf(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("pdf"))
}

/// Decode a `file://` URI into a local [`PathBuf`]. Returns `None` for
/// URIs that aren't `file:` scheme or that can't be percent-decoded.
/// Windows drive letters (`file:///C:/foo`) are handled.
pub fn decode_file_uri(uri: &str) -> Option<PathBuf> {
    let stripped = uri.strip_prefix("file://")?;
    let decoded = percent_decode(stripped);
    if let Some(rest) = stripped.strip_prefix('/') {
        // Windows drive letter: `file:///C:/foo` → `/C:/foo`; the
        // leading slash is part of the URI encoding, not a true
        // absolute path.
        if rest.len() >= 2 && rest.as_bytes()[0].is_ascii_alphabetic() && rest.as_bytes()[1] == b':'
        {
            return Some(PathBuf::from(percent_decode(rest)));
        }
        // Unix-style `file:///home/me/x.pdf` → `/home/me/x.pdf`.
        return Some(PathBuf::from(format!("/{}", percent_decode(rest))));
    }
    Some(PathBuf::from(decoded))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Classify a single drop event payload (a path or a string URI). Empty
/// strings and non-paths return [`DropKind::Unknown`] so callers can
/// decide whether to ignore them.
pub fn classify_drop(payload: &str) -> DropKind {
    if payload.is_empty() {
        return DropKind::Unknown;
    }
    if payload.starts_with("file://") {
        if let Some(path) = decode_file_uri(payload) {
            if looks_like_pdf(&path) {
                return DropKind::Pdf(path);
            }
            return DropKind::FileUri(path);
        }
        return DropKind::Unknown;
    }
    let path = PathBuf::from(payload);
    if !path.exists() {
        return DropKind::Unknown;
    }
    if looks_like_pdf(&path) {
        DropKind::Pdf(path)
    } else {
        DropKind::NonPdf(path)
    }
}

/// Read a dropped PDF path from disk and load it as a [`PdfDocument`].
/// Convenience over `PdfDocument::load(&std::fs::read(path)?)`. Returns
/// an [`Io`](tpt_pdf_core::PdfError::Io) error if the read fails and
/// a [`Parse`](tpt_pdf_core::PdfError::Parse) error if the bytes
/// aren't a valid PDF.
pub fn open_dropped_path(
    path: &std::path::Path,
) -> tpt_pdf_core::PdfResult<tpt_pdf_core::PdfDocument> {
    let bytes = std::fs::read(path)?;
    tpt_pdf_core::PdfDocument::load(&bytes)
}

/// Open one or more drop payloads into a vec of opened documents,
/// skipping anything that isn't a PDF. Each opening is independent — a
/// single failure doesn't abort the rest. Useful when a user drops a
/// folder of mixed files and you want to silently skip non-PDFs.
pub fn open_dropped_paths(
    payloads: &[String],
) -> Vec<(PathBuf, tpt_pdf_core::PdfResult<tpt_pdf_core::PdfDocument>)> {
    payloads
        .iter()
        .filter_map(|p| {
            let kind = classify_drop(p);
            match kind {
                DropKind::Pdf(path) => Some((path.clone(), open_dropped_path(&path))),
                _ => None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymap_lists_every_action() {
        for action in [
            KeyAction::NextPage,
            KeyAction::PreviousPage,
            KeyAction::JumpFirstPage,
            KeyAction::JumpLastPage,
            KeyAction::ZoomIn,
            KeyAction::ZoomOut,
            KeyAction::ZoomReset,
            KeyAction::ZoomFitWidth,
            KeyAction::PanUp,
            KeyAction::PanDown,
            KeyAction::PanLeft,
            KeyAction::PanRight,
            KeyAction::ToggleDarkMode,
            KeyAction::CloseTab,
            KeyAction::NextTab,
            KeyAction::PreviousTab,
            KeyAction::OpenFile,
            KeyAction::TogglePresentation,
            KeyAction::PresentationNext,
            KeyAction::PresentationPrevious,
            KeyAction::Undo,
            KeyAction::Redo,
            KeyAction::Find,
            KeyAction::FindNext,
            KeyAction::FindPrevious,
        ] {
            assert!(!default_keymap(action).is_empty());
        }
    }

    #[test]
    fn dark_mode_inverts_pixels() {
        let mut dm = DarkMode::new();
        assert!(!dm.enabled());
        let mut buf = vec![10, 20, 30, 255, 100, 150, 200, 128];
        dm.apply(&mut buf);
        assert_eq!(buf, vec![10, 20, 30, 255, 100, 150, 200, 128]); // unchanged

        dm.toggle();
        assert!(dm.enabled());
        dm.apply(&mut buf);
        assert_eq!(buf, vec![245, 235, 225, 255, 155, 105, 55, 128]); // RGB inverted, A preserved
    }

    #[test]
    fn tab_manager_lifecycle() {
        let mut tm = TabManager::new();
        tm.open(PathBuf::from("a.pdf"), 1);
        tm.open(PathBuf::from("b.pdf"), 2);
        tm.open(PathBuf::from("c.pdf"), 3);
        assert_eq!(tm.len(), 3);
        assert_eq!(tm.active().unwrap().title, "c.pdf");

        assert!(tm.previous_tab());
        assert_eq!(tm.active().unwrap().title, "b.pdf");

        assert!(tm.next_tab());
        assert_eq!(tm.active().unwrap().title, "c.pdf");

        let removed = tm.close(2);
        assert_eq!(removed.unwrap().title, "c.pdf");
        assert_eq!(tm.active().unwrap().title, "b.pdf"); // active moved to last remaining
    }

    #[test]
    fn recent_files_dedupes_and_bounds() {
        let mut rf = RecentFiles::new(2);
        rf.push(PathBuf::from("a.pdf"));
        rf.push(PathBuf::from("b.pdf"));
        rf.push(PathBuf::from("a.pdf")); // moves to top, dedupes b
        rf.push(PathBuf::from("c.pdf"));
        let names: Vec<String> = rf
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["c.pdf", "a.pdf"]);
    }

    #[test]
    fn looks_like_pdf_matches_extensions_case_insensitively() {
        assert!(looks_like_pdf(&PathBuf::from("a.pdf")));
        assert!(looks_like_pdf(&PathBuf::from("A.PDF")));
        assert!(looks_like_pdf(&PathBuf::from("/tmp/foo.bar/baz.Pdf")));
        assert!(!looks_like_pdf(&PathBuf::from("a.txt")));
        assert!(!looks_like_pdf(&PathBuf::from("pdf"))); // no extension
        assert!(!looks_like_pdf(&PathBuf::from("")));
    }

    #[test]
    fn decode_file_uri_handles_unix_and_windows_paths() {
        assert_eq!(
            decode_file_uri("file:///home/me/file.pdf"),
            Some(PathBuf::from("/home/me/file.pdf"))
        );
        assert_eq!(
            decode_file_uri("file:///C:/Users/me/file.pdf"),
            Some(PathBuf::from("C:/Users/me/file.pdf"))
        );
        assert_eq!(
            decode_file_uri("file:///home/me/a%20b.pdf"),
            Some(PathBuf::from("/home/me/a b.pdf"))
        );
        assert_eq!(decode_file_uri("http://example.com/x.pdf"), None);
    }

    #[test]
    fn classify_drop_handles_paths_uris_and_junk() {
        // Path that exists with a .pdf extension → Pdf
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let p = tmp.path().with_extension("pdf");
        std::fs::write(&p, b"%PDF-1.4\n").unwrap();
        match classify_drop(p.to_str().unwrap()) {
            DropKind::Pdf(got) => assert_eq!(got, p),
            other => panic!("expected Pdf, got {other:?}"),
        }
        std::fs::remove_file(&p).ok();

        // Path that exists but isn't a PDF → NonPdf
        let txt = tempfile::NamedTempFile::new().unwrap();
        match classify_drop(txt.path().to_str().unwrap()) {
            DropKind::NonPdf(got) => assert_eq!(got, txt.path()),
            other => panic!("expected NonPdf, got {other:?}"),
        }

        // Junk
        assert_eq!(classify_drop(""), DropKind::Unknown);
        assert_eq!(
            classify_drop("https://example.com/x.pdf"),
            DropKind::Unknown
        );
    }

    #[test]
    fn open_dropped_paths_skips_non_pdfs() {
        let pdf = tempfile::Builder::new().suffix(".pdf").tempfile().unwrap();
        std::fs::write(pdf.path(), b"%PDF-1.4\nnot really a pdf\n").unwrap();
        let txt = tempfile::Builder::new().suffix(".txt").tempfile().unwrap();

        let payloads = vec![
            pdf.path().to_string_lossy().into_owned(),
            txt.path().to_string_lossy().into_owned(),
            "".to_string(),
        ];
        let opened = open_dropped_paths(&payloads);
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].0, pdf.path());
        // Bytes won't parse as a real PDF, but we still attempted.
        assert!(opened[0].1.is_err());
    }
}
