//! `tpt-pdf-core` entry points: parse, save, query page count / MediaBox.

use tpt_pdf_core::PdfDocument as CorePdfDocument;

use crate::error::ErrorCode;
use crate::{run_ffi, slice_to_c_buffer, write_err, DocumentInner, PdfDocument};

/// Load a PDF from an in-memory byte buffer. Returns NULL on failure; the
/// caller must inspect [`crate::tpt_pdf_last_error_message`] for details.
///
/// `data` is borrowed for the duration of the call; the returned
/// `PdfDocument*` owns its own copy of the parsed document.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_load(
    data: *const u8,
    len: usize,
) -> *mut PdfDocument {
    run_ffi(|slot| {
        if data.is_null() && len > 0 {
            write_err(slot, b"null data pointer with non-zero length".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        let slice = if len == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(data, len)
        };
        match CorePdfDocument::load(slice) {
            Ok(doc) => Ok(Box::into_raw(Box::new(DocumentInner(doc))) as *mut PdfDocument),
            Err(e) => {
                write_err(slot, format!("load failed: {e}").into_bytes());
                Err(ErrorCode::Parse)
            }
        }
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Serialize a document to a heap-allocated byte buffer. The caller frees
/// the buffer with [`crate::tpt_pdf_buffer_free`]. Returns NULL on failure.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_save(
    doc: *mut PdfDocument,
    out_len: *mut usize,
) -> *mut u8 {
    run_ffi(|slot| {
        if doc.is_null() {
            write_err(slot, b"null document".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        let doc = &(*(doc as *mut DocumentInner)).0;
        let mut buf = Vec::new();
        doc.save(&mut buf).map_err(|e| {
            write_err(slot, format!("save failed: {e}").into_bytes());
            ErrorCode::Io
        })?;
        let (ptr, len) = slice_to_c_buffer(&buf);
        if !out_len.is_null() {
            *out_len = len;
        }
        Ok(ptr)
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Return the number of pages in the document. Returns `-1` on error.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_page_count(doc: *mut PdfDocument) -> i64 {
    run_ffi(|slot| {
        if doc.is_null() {
            write_err(slot, b"null document".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        Ok((*(doc as *mut DocumentInner)).0.page_count() as i64)
    })
    .unwrap_or(-1)
}

/// Layout of a single page's MediaBox. Returned by value.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Rect {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

/// Return the MediaBox for `page_number` (1-indexed). On error returns a
/// zero-initialized rect.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_page_media_box(
    doc: *mut PdfDocument,
    page_number: usize,
) -> Rect {
    run_ffi(|slot| {
        if doc.is_null() {
            write_err(slot, b"null document".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        let doc = &(*(doc as *mut DocumentInner)).0;
        match doc.get_page(page_number) {
            Ok(p) => {
                let m = p.media_box();
                Ok(Rect {
                    x1: m.x1,
                    y1: m.y1,
                    x2: m.x2,
                    y2: m.y2,
                })
            }
            Err(e) => {
                write_err(slot, format!("get_page failed: {e}").into_bytes());
                Err(ErrorCode::Parse)
            }
        }
    })
    .unwrap_or(Rect {
        x1: 0.0,
        y1: 0.0,
        x2: 0.0,
        y2: 0.0,
    })
}

/// Convenience: load a PDF from a path on disk. Returns NULL on failure;
/// the caller must inspect [`crate::tpt_pdf_last_error_message`] for
/// details.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_load_from_file(
    path: *const u8,
) -> *mut PdfDocument {
    run_ffi(|slot| {
        if path.is_null() {
            write_err(slot, b"null path".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        let cstr = std::ffi::CStr::from_ptr(path as *const i8);
        let path_str = match cstr.to_str() {
            Ok(s) => s,
            Err(_) => {
                write_err(slot, b"path is not valid UTF-8".to_vec());
                return Err(ErrorCode::InvalidArgument);
            }
        };
        let data = std::fs::read(path_str).map_err(|e| {
            write_err(slot, format!("read {path_str} failed: {e}").into_bytes());
            ErrorCode::Io
        })?;
        match CorePdfDocument::load(&data) {
            Ok(doc) => Ok(Box::into_raw(Box::new(DocumentInner(doc))) as *mut PdfDocument),
            Err(e) => {
                write_err(slot, format!("parse failed: {e}").into_bytes());
                Err(ErrorCode::Parse)
            }
        }
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Convenience: write a document straight to disk. Returns 0 on success or a
/// non-zero [`crate::ErrorCode`].
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_save_to_file(
    doc: *mut PdfDocument,
    path: *const u8,
) -> i32 {
    run_ffi(|slot| {
        if doc.is_null() {
            write_err(slot, b"null document".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        if path.is_null() {
            write_err(slot, b"null path".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        let cstr = std::ffi::CStr::from_ptr(path as *const i8);
        let path_str = match cstr.to_str() {
            Ok(s) => s,
            Err(_) => {
                write_err(slot, b"path is not valid UTF-8".to_vec());
                return Err(ErrorCode::InvalidArgument);
            }
        };
        let mut file = std::fs::File::create(path_str).map_err(|e| {
            write_err(slot, format!("open {path_str} failed: {e}").into_bytes());
            ErrorCode::Io
        })?;
        (*(doc as *mut DocumentInner)).0
            .save(&mut file)
            .map_err(|e| {
                write_err(slot, format!("save failed: {e}").into_bytes());
                ErrorCode::Io
            })?;
        Ok(0)
    })
    .map(|_| 0)
    .unwrap_or_else(|()| ErrorCode::Internal as i32)
}