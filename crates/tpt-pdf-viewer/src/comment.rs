//! Comments and review threads attached to annotations.
//!
//! PDF has two related mechanisms: a `/Popup` annotation paired with a
//! "main" annotation (the popup holds the comment), and a separate
//! `/IRT` (inter-relationship) reference for reply chains. This module
//! models the reply-tree directly; the persistence layer is responsible
//! for writing the corresponding `/IRT` links and `/Popup` objects at
//! save time.
//!
//! The store is independent of the `AnnotationStore` so that
//! multiple reviewers' comments can exist on the same annotation.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::annotation::AnnotationId;

/// Stable identifier for a comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CommentId(pub u64);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Comment {
    pub id: CommentId,
    pub annotation: AnnotationId,
    pub parent: Option<CommentId>,
    pub author: String,
    pub created: String,
    pub body: String,
    pub resolved: bool,
}

impl Comment {
    pub fn new(
        id: CommentId,
        annotation: AnnotationId,
        author: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            id,
            annotation,
            parent: None,
            author: author.into(),
            created: crate::annotation::now_iso8601(),
            body: body.into(),
            resolved: false,
        }
    }

    pub fn reply_to(
        id: CommentId,
        annotation: AnnotationId,
        parent: CommentId,
        author: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            id,
            annotation,
            parent: Some(parent),
            author: author.into(),
            created: crate::annotation::now_iso8601(),
            body: body.into(),
            resolved: false,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct CommentStore {
    next_id: u64,
    items: BTreeMap<CommentId, Comment>,
}

impl CommentStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn next_id(&mut self) -> CommentId {
        self.next_id += 1;
        CommentId(self.next_id)
    }

    pub fn add(&mut self, comment: Comment) -> CommentId {
        let id = comment.id;
        self.items.insert(id, comment);
        id
    }

    pub fn get(&self, id: CommentId) -> Option<&Comment> {
        self.items.get(&id)
    }

    pub fn get_mut(&mut self, id: CommentId) -> Option<&mut Comment> {
        self.items.get_mut(&id)
    }

    pub fn remove(&mut self, id: CommentId) -> Option<Comment> {
        self.items.remove(&id)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// All comments for a given annotation, in id order.
    pub fn for_annotation(&self, ann: AnnotationId) -> Vec<&Comment> {
        self.items
            .values()
            .filter(|c| c.annotation == ann)
            .collect()
    }

    /// Build a thread: the comment with `root` plus every descendant in
    /// parent-before-children order.
    pub fn thread(&self, root: CommentId) -> Vec<&Comment> {
        let mut out = Vec::new();
        if let Some(c) = self.items.get(&root) {
            out.push(c);
            self.collect_descendants(root, &mut out);
        }
        out
    }

    fn collect_descendants<'a>(&'a self, parent: CommentId, out: &mut Vec<&'a Comment>) {
        let child_ids: Vec<CommentId> = self
            .items
            .values()
            .filter(|c| c.parent == Some(parent))
            .map(|c| c.id)
            .collect();
        for id in child_ids {
            if let Some(c) = self.items.get(&id) {
                out.push(c);
            }
            self.collect_descendants(id, out);
        }
    }

    /// Filter by author. Multiple authors can be passed; the result
    /// contains comments by any of them.
    pub fn by_author<'a>(&'a self, authors: &[&str]) -> Vec<&'a Comment> {
        self.items
            .values()
            .filter(|c| authors.contains(&c.author.as_str()))
            .collect()
    }

    /// Mark every comment in the thread rooted at `id` as resolved (or
    /// back to unresolved if `resolved` is false). Returns the number of
    /// comments that changed state.
    pub fn set_thread_resolved(&mut self, id: CommentId, resolved: bool) -> usize {
        let mut changed = 0;
        let mut stack = vec![id];
        while let Some(cid) = stack.pop() {
            if let Some(c) = self.items.get_mut(&cid) {
                if c.resolved != resolved {
                    c.resolved = resolved;
                    changed += 1;
                }
            }
            for c in self.items.values() {
                if c.parent == Some(cid) {
                    stack.push(c.id);
                }
            }
        }
        changed
    }
}
