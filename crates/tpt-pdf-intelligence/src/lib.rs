pub mod content_stream;
pub mod glyphs;
mod converter;
mod detector;
pub mod extractor;
mod subsetter;
pub mod table_export;

pub use content_stream::{ContentStream, PdfOperator};
pub use glyphs::{page_glyphs, Glyph};
pub use converter::FormatConverter;
pub use detector::TableDetector;
pub use extractor::{
    extract_blocks_from_operators, ReadingOrder, Table, TableCell, TextBlock, TextExtractor,
};
pub use subsetter::FontSubsetter;
pub use table_export::{
    col_letter, csv_escape, table_to_csv, table_to_rows, tables_to_csv, tables_to_xlsx_bytes,
    write_csv, write_csv_multi, xml_escape,
};
pub use tpt_pdf_core::{PdfError, PdfResult};
