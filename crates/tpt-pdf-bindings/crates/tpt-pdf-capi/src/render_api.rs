//! `tpt-pdf-render` entry points: rasterize a page to an RGBA8 bitmap.

use tpt_pdf_render::{Bitmap, PageRenderer};

use crate::error::ErrorCode;
use crate::{run_ffi, slice_to_c_buffer, write_err, DocumentInner, PdfBitmap, PdfDocument};

/// Render a single page (1-indexed) to an RGBA8 bitmap at the given DPI.
/// The returned `PdfBitmap*` owns both the descriptor and the pixel
/// buffer; the caller frees it with [`crate::tpt_pdf_bitmap_free`].
///
/// On failure returns NULL.
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_render_page_bitmap(
    doc: *mut PdfDocument,
    page_number: usize,
    dpi: f64,
) -> *mut PdfBitmap {
    run_ffi(|slot| {
        if doc.is_null() {
            write_err(slot, b"null document".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        if !(1.0..=2400.0).contains(&dpi) {
            write_err(
                slot,
                format!("dpi {dpi} out of range [1, 2400]").into_bytes(),
            );
            return Err(ErrorCode::InvalidArgument);
        }
        let doc_ref = &(*(doc as *mut DocumentInner)).0;
        let page = doc_ref.get_page(page_number).map_err(|e| {
            write_err(slot, format!("get_page failed: {e}").into_bytes());
            ErrorCode::Parse
        })?;
        let bitmap: Bitmap = PageRenderer::new()
            .render_to_bitmap(doc_ref, &page, dpi)
            .map_err(|e| {
                write_err(slot, format!("render failed: {e}").into_bytes());
                ErrorCode::Render
            })?;
        let (data_ptr, data_len) = slice_to_c_buffer(&bitmap.data);
        let handle = Box::new(PdfBitmap {
            width: bitmap.width,
            height: bitmap.height,
            data: data_ptr,
            data_len,
        });
        Ok(Box::into_raw(handle) as *mut _)
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Render a single page directly to a PNG byte buffer (uses the
/// `image` crate's PNG encoder). Caller frees with
/// [`crate::tpt_pdf_buffer_free`].
#[no_mangle]
pub unsafe extern "C" fn tpt_pdf_document_render_page_png(
    doc: *mut PdfDocument,
    page_number: usize,
    dpi: f64,
    out_len: *mut usize,
) -> *mut u8 {
    use image::ImageEncoder;

    run_ffi(|slot| {
        if doc.is_null() {
            write_err(slot, b"null document".to_vec());
            return Err(ErrorCode::InvalidArgument);
        }
        if !(1.0..=2400.0).contains(&dpi) {
            write_err(
                slot,
                format!("dpi {dpi} out of range [1, 2400]").into_bytes(),
            );
            return Err(ErrorCode::InvalidArgument);
        }
        let doc_ref = &(*(doc as *mut DocumentInner)).0;
        let page = doc_ref.get_page(page_number).map_err(|e| {
            write_err(slot, format!("get_page failed: {e}").into_bytes());
            ErrorCode::Parse
        })?;
        let bitmap = PageRenderer::new()
            .render_to_bitmap(doc_ref, &page, dpi)
            .map_err(|e| {
                write_err(slot, format!("render failed: {e}").into_bytes());
                ErrorCode::Render
            })?;
        let mut buf = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut buf);
        encoder
            .write_image(
                &bitmap.data,
                bitmap.width,
                bitmap.height,
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| {
                write_err(slot, format!("PNG encode failed: {e}").into_bytes());
                ErrorCode::Render
            })?;
        let (ptr, len) = slice_to_c_buffer(&buf);
        if !out_len.is_null() {
            *out_len = len;
        }
        Ok(ptr)
    })
    .unwrap_or(std::ptr::null_mut())
}
