//! Phase 10.5 — multi-document tabs.
//!
//! [`TabManager`] keeps the tab list and the active tab. This module adds the
//! document side: each tab owns a [`PdfViewer`], so a tab keeps its own page,
//! zoom, overlay and undo history. The two lists are kept the same length;
//! every open and close goes through [`TabbedViewer`] so they cannot drift.

use std::path::Path;

use tpt_pdf_core::{PdfDocument, PdfResult};

use crate::app::PdfViewer;
use crate::shell::{KeyAction, Tab, TabManager};

/// Tabs with one viewer per open document.
pub struct TabbedViewer {
    tabs: TabManager,
    viewers: Vec<PdfViewer>,
}

impl Default for TabbedViewer {
    fn default() -> Self {
        Self::new()
    }
}

impl TabbedViewer {
    pub fn new() -> Self {
        Self {
            tabs: TabManager::new(),
            viewers: Vec::new(),
        }
    }

    /// Open a PDF from disk in a new tab and make it active. Returns the index
    /// of the new tab. On failure no tab is added.
    pub fn open_file(&mut self, path: &Path) -> PdfResult<usize> {
        let doc = PdfDocument::load_from_file(path)?;
        let page_count = doc.page_count();
        let viewer = PdfViewer::new(doc)?;
        self.tabs.open(path.to_path_buf(), page_count);
        self.viewers.push(viewer);
        Ok(self.viewers.len() - 1)
    }

    /// Close the tab at `index`, dropping its viewer. Focus follows
    /// [`TabManager::close`].
    pub fn close(&mut self, index: usize) -> Option<Tab> {
        let tab = self.tabs.close(index)?;
        self.viewers.remove(index);
        Some(tab)
    }

    pub fn len(&self) -> usize {
        self.viewers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.viewers.is_empty()
    }

    pub fn tabs(&self) -> &[Tab] {
        self.tabs.tabs()
    }

    pub fn active_index(&self) -> Option<usize> {
        self.tabs.active_index()
    }

    pub fn set_active(&mut self, index: usize) -> bool {
        self.tabs.set_active(index)
    }

    /// The viewer of the active tab, if any tab is open.
    pub fn active(&self) -> Option<&PdfViewer> {
        self.tabs.active_index().and_then(|i| self.viewers.get(i))
    }

    pub fn active_mut(&mut self) -> Option<&mut PdfViewer> {
        let i = self.tabs.active_index()?;
        self.viewers.get_mut(i)
    }

    /// The viewer at `index`, for tabs that are not the active one.
    pub fn viewer(&self, index: usize) -> Option<&PdfViewer> {
        self.viewers.get(index)
    }

    /// Handle the tab keys: CloseTab (Ctrl+w), NextTab (Ctrl+Tab) and
    /// PreviousTab (Ctrl+Shift+Tab). Other actions are not tab actions and
    /// return `false`; send them to the active viewer with `apply_action`.
    pub fn apply_tab_action(&mut self, action: KeyAction) -> bool {
        match action {
            KeyAction::CloseTab => match self.tabs.active_index() {
                Some(i) => self.close(i).is_some(),
                None => false,
            },
            KeyAction::NextTab => self.tabs.next_tab(),
            KeyAction::PreviousTab => self.tabs.previous_tab(),
            _ => false,
        }
    }
}
