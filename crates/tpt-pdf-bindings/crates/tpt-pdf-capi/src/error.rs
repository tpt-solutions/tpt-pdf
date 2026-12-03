//! Numeric error codes returned across the FFI boundary, and the mapping
//! from `tpt_pdf_core::PdfError` variants to them.

use tpt_pdf_core::PdfError;

/// C-visible numeric error codes. The numeric values are part of the ABI
/// and must not be reordered.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    /// Success.
    Ok = 0,
    /// A pointer/length/argument was invalid.
    InvalidArgument = 1,
    /// Parse / structural error (malformed PDF, out-of-range page, ...).
    Parse = 2,
    /// I/O failure (writing, file open, ...).
    Io = 3,
    /// Encryption / decryption failure.
    Encryption = 4,
    /// Rasterization / rendering failure.
    Render = 5,
    /// Document generation failure.
    Generation = 6,
    /// Catch-all for panics and unexpected states.
    Internal = 7,
    /// Feature is recognized but not yet implemented.
    Unsupported = 8,
}

/// Sentinel pointer used by `tpt_pdf_last_error_message` to verify the slot
/// mechanism (not actually dereferenced).
#[allow(dead_code)]
pub const LAST_ERROR: *const u8 = std::ptr::null();

impl From<PdfError> for ErrorCode {
    fn from(e: PdfError) -> Self {
        match e {
            PdfError::Io(_) => ErrorCode::Io,
            PdfError::Parse(_) => ErrorCode::Parse,
            PdfError::Unsupported(_) => ErrorCode::Unsupported,
            PdfError::Encryption(_) => ErrorCode::Encryption,
            PdfError::Render(_) => ErrorCode::Render,
            PdfError::Generation(_) => ErrorCode::Generation,
            PdfError::Viewer(_) => ErrorCode::Internal,
        }
    }
}
