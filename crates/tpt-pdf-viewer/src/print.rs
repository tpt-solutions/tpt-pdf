//! Print job queue.
//!
//! Actual rendering to PostScript / HighDPI happens in Phase 9. This
//! module provides the API surface that the viewer uses to enqueue
//! print jobs and inspect their state. Jobs are held in memory and
//! emitted to a renderer-supplied sink (the Phase 9
//! `tpt-pdf-render::print::PrintJob`).

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use tpt_pdf_core::PdfDocument;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrintJobStatus {
    Queued,
    Rendering,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrintJob {
    pub id: u64,
    pub document: String,
    pub page_range: Option<PrintPageRange>,
    pub copies: u32,
    pub paper: PrintPaper,
    pub status: PrintJobStatus,
    /// Human-readable error, if the job failed.
    pub error: Option<String>,
}

impl PrintJob {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self.status,
            PrintJobStatus::Completed | PrintJobStatus::Failed | PrintJobStatus::Cancelled
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum PrintPaper {
    Letter,
    A4,
    Legal,
    A3,
    Tabloid,
    /// Custom size in PDF user-space units (1/72 inch). Width and
    /// height in points.
    Custom { width: f64, height: f64 },
}

impl PrintPaper {
    pub fn size_points(&self) -> (f64, f64) {
        match self {
            PrintPaper::Letter => (612.0, 792.0),
            PrintPaper::A4 => (595.0, 842.0),
            PrintPaper::Legal => (612.0, 1008.0),
            PrintPaper::A3 => (842.0, 1191.0),
            PrintPaper::Tabloid => (792.0, 1224.0),
            PrintPaper::Custom { width, height } => (*width, *height),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintPageRange {
    pub from: u32,
    pub to: u32,
}

impl PrintPageRange {
    pub fn new(from: u32, to: u32) -> Self {
        Self {
            from: from.min(to),
            to: to.max(from),
        }
    }

    pub fn contains(&self, page: u32) -> bool {
        page >= self.from && page <= self.to
    }
}

#[derive(Debug, Default, Clone)]
pub struct PrintQueue {
    jobs: VecDeque<PrintJob>,
    next_id: u64,
}

impl PrintQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn enqueue(
        &mut self,
        doc: &PdfDocument,
        page_range: Option<PrintPageRange>,
        copies: u32,
        paper: PrintPaper,
    ) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.jobs.push_back(PrintJob {
            id,
            document: describe_document(doc),
            page_range,
            copies: copies.max(1),
            paper,
            status: PrintJobStatus::Queued,
            error: None,
        });
        id
    }

    pub fn jobs(&self) -> impl Iterator<Item = &PrintJob> {
        self.jobs.iter()
    }

    pub fn job(&self, id: u64) -> Option<&PrintJob> {
        self.jobs.iter().find(|j| j.id == id)
    }

    pub fn job_mut(&mut self, id: u64) -> Option<&mut PrintJob> {
        self.jobs.iter_mut().find(|j| j.id == id)
    }

    pub fn cancel(&mut self, id: u64) -> bool {
        if let Some(job) = self.job_mut(id) {
            if !job.is_terminal() {
                job.status = PrintJobStatus::Cancelled;
                return true;
            }
        }
        false
    }

    /// Mark a queued job as rendering. Returns false if the job does
    /// not exist or is already in a terminal state.
    pub fn start(&mut self, id: u64) -> bool {
        if let Some(job) = self.job_mut(id) {
            if job.status == PrintJobStatus::Queued {
                job.status = PrintJobStatus::Rendering;
                return true;
            }
        }
        false
    }

    pub fn complete(&mut self, id: u64) -> bool {
        if let Some(job) = self.job_mut(id) {
            if !job.is_terminal() {
                job.status = PrintJobStatus::Completed;
                return true;
            }
        }
        false
    }

    pub fn fail(&mut self, id: u64, error: impl Into<String>) -> bool {
        if let Some(job) = self.job_mut(id) {
            if !job.is_terminal() {
                job.status = PrintJobStatus::Failed;
                job.error = Some(error.into());
                return true;
            }
        }
        false
    }

    /// Drop completed/failed/cancelled jobs from the queue. Returns the
    /// number of jobs removed.
    pub fn reap(&mut self) -> usize {
        let before = self.jobs.len();
        self.jobs.retain(|j| !j.is_terminal());
        before - self.jobs.len()
    }
}

fn describe_document(doc: &PdfDocument) -> String {
    format!(
        "PDF/{}.{} pages={}",
        doc.version.major,
        doc.version.minor,
        doc.page_count()
    )
}
