//! Back / forward navigation history for the viewer.
//!
//! Web browsers and most PDF readers maintain a stack of "places I've
//! been" so the user can jump back to where a link came from. This
//! module is the framework-agnostic state holder the viewer's window
//! layer drives.
//!
//! A `HistoryEntry` is a `(page, dest_y)` pair in page user-space.
//! When a navigation is "the result of clicking a link / bookmark /
//! outline entry" the viewer calls [`History::push`]; when the user
//! hits Back, [`History::back`] returns the previous entry and moves
//! the cursor; when they hit Forward, [`History::forward`] returns the
//! next entry. Explicit jumps clear the forward stack so the user
//! can't end up in a paradox.
//!
//! The history also has a per-document "did this user just open a
//! new file" sentinel so a `back` immediately after a fresh open goes
//! to "the first page" rather than "the last page of the previous
//! document".

use serde::{Deserialize, Serialize};

/// One entry in the navigation history.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub page: u32,
    /// Optional y position in page user-space for the destination
    /// point. `None` means "the top of the page".
    pub dest_y: Option<f64>,
}

impl HistoryEntry {
    pub const fn top(page: u32) -> Self {
        HistoryEntry {
            page,
            dest_y: None,
        }
    }

    pub fn at(page: u32, dest_y: f64) -> Self {
        HistoryEntry {
            page,
            dest_y: Some(dest_y),
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct History {
    stack: Vec<HistoryEntry>,
    /// Index of the entry the user is currently looking at. Always
    /// `stack.len() - 1` after a normal navigation, or `< stack.len() - 1`
    /// after a `back`.
    cursor: Option<usize>,
    /// Bounded stack size. The default (128) is enough for most uses
    /// and prevents unbounded growth when the user clicks through a
    /// long table of contents.
    capacity: usize,
}

impl History {
    pub fn new() -> Self {
        Self::with_capacity(128)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            stack: Vec::new(),
            cursor: None,
            capacity: capacity.max(1),
        }
    }

    pub fn len(&self) -> usize {
        self.stack.len()
    }

    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }

    pub fn current(&self) -> Option<&HistoryEntry> {
        self.cursor.and_then(|i| self.stack.get(i))
    }

    pub fn can_go_back(&self) -> bool {
        self.cursor.map_or(false, |i| i > 0)
    }

    pub fn can_go_forward(&self) -> bool {
        match self.cursor {
            Some(i) => i + 1 < self.stack.len(),
            None => false,
        }
    }

    /// Reset for a new document. Pushes `first_page` as the only
    /// entry, and clears the forward stack.
    pub fn reset(&mut self, first_page: u32) {
        self.stack.clear();
        self.cursor = None;
        self.push(HistoryEntry::top(first_page));
    }

    /// Record a navigation. The forward stack is dropped so the user
    /// cannot move forward into a state they've abandoned.
    ///
    /// Consecutive duplicates of the current entry are coalesced
    /// (so spamming the same page-link doesn't bloat the stack).
    pub fn push(&mut self, entry: HistoryEntry) {
        // If the new entry matches the current one, do nothing.
        if let Some(cur) = self.current() {
            if *cur == entry {
                return;
            }
        }
        // Drop the forward stack.
        if let Some(cur) = self.cursor {
            self.stack.truncate(cur + 1);
        }
        self.stack.push(entry);
        // Enforce the cap by dropping the oldest entry.
        while self.stack.len() > self.capacity {
            self.stack.remove(0);
        }
        self.cursor = Some(self.stack.len() - 1);
    }

    /// Move the cursor backwards and return the new current entry.
    /// Returns `None` if there is nowhere to go back to.
    pub fn back(&mut self) -> Option<&HistoryEntry> {
        if !self.can_go_back() {
            return None;
        }
        self.cursor = Some(self.cursor.unwrap() - 1);
        self.current()
    }

    /// Move the cursor forwards. Returns `None` if there is nowhere
    /// to go forward to.
    pub fn forward(&mut self) -> Option<&HistoryEntry> {
        if !self.can_go_forward() {
            return None;
        }
        self.cursor = Some(self.cursor.unwrap() + 1);
        self.current()
    }

    /// Replace the most recent entry (used for "navigate without
    /// growing the stack" — e.g. when the user drags the scrollbar
    /// and we don't want every pixel of scroll to become an entry).
    /// The forward stack is *kept* in this case; the move is a
    /// refactor of where we already are, not a new navigation.
    pub fn replace_current(&mut self, entry: HistoryEntry) {
        match self.cursor {
            Some(i) => {
                self.stack[i] = entry;
            }
            None => {
                self.push(entry);
            }
        }
    }

    /// Snapshot the history (read-only view). Useful for tests and
    /// for serialising state into a UI log.
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.stack
    }

    /// Index of the current entry within `entries()`. `None` if the
    /// stack is empty.
    pub fn cursor(&self) -> Option<usize> {
        self.cursor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_seeds_first_page() {
        let mut h = History::new();
        h.reset(5);
        assert_eq!(h.current().unwrap().page, 5);
        assert!(!h.can_go_back());
        assert!(!h.can_go_forward());
    }

    #[test]
    fn push_and_back_and_forward() {
        let mut h = History::new();
        h.reset(1);
        h.push(HistoryEntry::top(3));
        h.push(HistoryEntry::top(7));
        assert_eq!(h.current().unwrap().page, 7);
        assert_eq!(h.back().unwrap().page, 3);
        assert_eq!(h.back().unwrap().page, 1);
        assert!(h.back().is_none());
        assert_eq!(h.forward().unwrap().page, 3);
        assert!(h.can_go_forward());
        assert_eq!(h.forward().unwrap().page, 7);
        assert!(!h.can_go_forward());
    }

    #[test]
    fn push_clears_forward_stack() {
        let mut h = History::new();
        h.reset(1);
        h.push(HistoryEntry::top(2));
        h.push(HistoryEntry::top(3));
        let _ = h.back();
        // Now forward to 3, then jump somewhere new.
        let _ = h.forward();
        h.push(HistoryEntry::top(9));
        assert!(!h.can_go_forward());
        assert_eq!(h.current().unwrap().page, 9);
        assert_eq!(h.back().unwrap().page, 2);
    }

    #[test]
    fn duplicate_push_is_coalesced() {
        let mut h = History::new();
        h.reset(1);
        h.push(HistoryEntry::top(2));
        h.push(HistoryEntry::top(2));
        assert_eq!(h.len(), 2);
    }

    #[test]
    fn capacity_is_enforced() {
        let mut h = History::with_capacity(3);
        h.reset(1);
        h.push(HistoryEntry::top(2));
        h.push(HistoryEntry::top(3));
        h.push(HistoryEntry::top(4));
        h.push(HistoryEntry::top(5));
        assert_eq!(h.len(), 3);
        assert_eq!(h.current().unwrap().page, 5);
    }

    #[test]
    fn replace_current_keeps_forward_stack() {
        let mut h = History::new();
        h.reset(1);
        h.push(HistoryEntry::top(2));
        h.push(HistoryEntry::top(3));
        let _ = h.back();
        let _ = h.back();
        // Cursor at 0. Replace the current entry.
        h.replace_current(HistoryEntry::at(1, 100.0));
        // Forward stack is still there.
        assert!(h.can_go_forward());
        assert_eq!(h.forward().unwrap().page, 2);
    }
}
