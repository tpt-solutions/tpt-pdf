use thiserror::Error;

#[derive(Error, Debug)]
pub enum PdfError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Parse error: {0}")]
    Parse(String),

    #[error("Unsupported feature: {0}")]
    Unsupported(String),

    #[error("Encryption error: {0}")]
    Encryption(String),

    #[error("Render error: {0}")]
    Render(String),

    #[error("Generation error: {0}")]
    Generation(String),

    #[error("Viewer error: {0}")]
    Viewer(String),
}

pub type PdfResult<T> = Result<T, PdfError>;
