use thiserror::Error;

#[derive(Error, Debug)]
pub enum PdfError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Parse error: {0}")]
    Parse(String),

    #[error("Unsupported feature: {0}")]
    Unsupported(String),

    #[error("Viewer error: {0}")]
    Viewer(String),
}

pub type PdfResult<T> = Result<T, PdfError>;
