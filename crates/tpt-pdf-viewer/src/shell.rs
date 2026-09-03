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
        KeyAction::JumpFirstPage => {
            viewer.goto_page(0).is_ok()
        }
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
        rgba.chunks_exact_mut(4).for_each(|px| {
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
        let names: Vec<String> = rf.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["c.pdf", "a.pdf"]);
    }
}