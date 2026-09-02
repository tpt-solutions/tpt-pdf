use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use crate::PdfResult;

pub fn list_pdfs(dir: impl AsRef<Path>) -> Vec<PathBuf> {
    WalkDir::new(dir.as_ref())
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter(|e| {
            e.path()
                .extension()
                .and_then(|x| x.to_str())
                .map(|x| x.eq_ignore_ascii_case("pdf"))
                .unwrap_or(false)
        })
        .map(|e| e.path().to_path_buf())
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchOutcome {
    Success,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, Default)]
pub struct BatchSummary {
    pub total: usize,
    pub success: usize,
    pub failed: usize,
    pub skipped: usize,
}

impl BatchSummary {
    pub fn record(&mut self, outcome: BatchOutcome) {
        self.total += 1;
        match outcome {
            BatchOutcome::Success => self.success += 1,
            BatchOutcome::Failed => self.failed += 1,
            BatchOutcome::Skipped => self.skipped += 1,
        }
    }
}

/// Run an operation against every PDF in `dir`, writing outputs into
/// `out_dir` (preserving the relative path under `dir`).
pub fn batch<F>(dir: &Path, out_dir: &Path, mut op: F) -> PdfResult<BatchSummary>
where
    F: FnMut(&Path, &Path) -> PdfResult<()>,
{
    let mut summary = BatchSummary::default();
    std::fs::create_dir_all(out_dir)?;
    let inputs = list_pdfs(dir);
    for path in inputs {
        let rel = path.strip_prefix(dir).unwrap_or(&path);
        let target = out_dir.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match op(&path, &target) {
            Ok(()) => summary.record(BatchOutcome::Success),
            Err(_) => summary.record(BatchOutcome::Failed),
        }
    }
    Ok(summary)
}
