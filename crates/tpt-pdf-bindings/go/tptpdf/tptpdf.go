package tptpdf

import (
	"errors"
	"fmt"
	"unsafe"
)

// ErrorCode mirrors the C-side TPT_PDF_ERR_* enum.
type ErrorCode int32

const (
	ErrOk          ErrorCode = 0
	ErrInvalidArg  ErrorCode = 1
	ErrParse       ErrorCode = 2
	ErrUnsupported ErrorCode = 3
	ErrInternal    ErrorCode = 4
	ErrEncryption  ErrorCode = 5
	ErrIo          ErrorCode = 6
	ErrNotFound    ErrorCode = 7
)

// Document is a handle to an in-memory PDF.
type Document struct {
	handle unsafe.Pointer
}

// LoadFile loads a PDF from disk.
func LoadFile(path string) (*Document, error) {
	fn, err := lookupSymbol("tpt_pdf_document_load_from_file")
	if err != nil {
		return nil, err
	}
	cs, free := cstr(path)
	defer free()
	h := callPtr1(fn, unsafe.Pointer(cs))
	if h == nil {
		return nil, fmt.Errorf("tptpdf: load_from_file failed: %s", LastError())
	}
	return &Document{handle: h}, nil
}

// LoadBytes loads a PDF from a byte slice.
func LoadBytes(data []byte) (*Document, error) {
	if len(data) == 0 {
		return nil, errors.New("tptpdf: empty input")
	}
	fn, err := lookupSymbol("tpt_pdf_document_load")
	if err != nil {
		return nil, err
	}
	h := callPtr2(fn, unsafe.Pointer(&data[0]), wordPtr(uintptr(len(data))))
	if h == nil {
		return nil, fmt.Errorf("tptpdf: load failed: %s", LastError())
	}
	return &Document{handle: h}, nil
}

// Close releases the document. Safe to call multiple times.
func (d *Document) Close() error {
	if d == nil || d.handle == nil {
		return nil
	}
	fn, err := lookupSymbol("tpt_pdf_document_free")
	if err != nil {
		return err
	}
	callVoid1(fn, d.handle)
	d.handle = nil
	return nil
}

// PageCount returns the number of pages in the document.
func (d *Document) PageCount() (int, error) {
	if d == nil || d.handle == nil {
		return 0, errors.New("tptpdf: document is closed")
	}
	fn, err := lookupSymbol("tpt_pdf_document_page_count")
	if err != nil {
		return 0, err
	}
	return int(callI641(fn, d.handle)), nil
}

// ToMarkdown returns the document's text as Markdown.
func (d *Document) ToMarkdown() (string, error) {
	return d.textCall("tpt_pdf_document_to_markdown", "to_markdown")
}

// ToHTML returns the document's text as HTML.
func (d *Document) ToHTML() (string, error) {
	return d.textCall("tpt_pdf_document_to_html", "to_html")
}

// ToJSON returns the document's text as JSON.
func (d *Document) ToJSON() (string, error) {
	return d.textCall("tpt_pdf_document_to_json", "to_json")
}

// ToText is not directly available in the C ABI; use ToMarkdown with
// downstream conversion if needed, or load the doc and read it via
// the intelligence crate.
func (d *Document) ToText() (string, error) {
	return "", errors.New("tptpdf: ToText is not exposed by the C ABI; use ToMarkdown/ToHTML/ToJSON")
}

// Save returns the document as a byte slice.
func (d *Document) Save() ([]byte, error) {
	if d == nil || d.handle == nil {
		return nil, errors.New("tptpdf: document is closed")
	}
	fn, err := lookupSymbol("tpt_pdf_document_save")
	if err != nil {
		return nil, err
	}
	var outLen uintptr
	h := callPtr2(fn, d.handle, unsafe.Pointer(&outLen))
	if h == nil {
		return nil, fmt.Errorf("tptpdf: save failed: %s", LastError())
	}
	defer func() {
		f, _ := lookupSymbol("tpt_pdf_buffer_free")
		if f != nil {
			callVoid2(f, h, wordPtr(outLen))
		}
	}()
	return goBytes(h, int(outLen)), nil
}

// SaveToFile writes the document to a path.
func (d *Document) SaveToFile(path string) error {
	if d == nil || d.handle == nil {
		return errors.New("tptpdf: document is closed")
	}
	fn, err := lookupSymbol("tpt_pdf_document_save_to_file")
	if err != nil {
		return err
	}
	cs, free := cstr(path)
	defer free()
	rc := callI322(fn, d.handle, unsafe.Pointer(cs))
	if ErrorCode(rc) != ErrOk {
		return fmt.Errorf("tptpdf: save_to_file failed: %s", LastError())
	}
	return nil
}

// DocumentBuilder is a handle to a builder for new PDFs.
type DocumentBuilder struct {
	handle unsafe.Pointer
}

// NewBuilder creates a new document builder.
func NewBuilder() (*DocumentBuilder, error) {
	fn, err := lookupSymbol("tpt_pdf_builder_new")
	if err != nil {
		return nil, err
	}
	h := callPtr1(fn, nil)
	if h == nil {
		return nil, errors.New("tptpdf: builder_new returned null")
	}
	return &DocumentBuilder{handle: h}, nil
}

// Close releases the builder.
func (b *DocumentBuilder) Close() error {
	if b == nil || b.handle == nil {
		return nil
	}
	fn, err := lookupSymbol("tpt_pdf_builder_free")
	if err != nil {
		return err
	}
	callVoid1(fn, b.handle)
	b.handle = nil
	return nil
}

// PageBuilder is a handle to a page being assembled. Created by
// [NewPageBuilder], filled with text/rect/line/image content, and
// attached to a [DocumentBuilder] via [(*DocumentBuilder).AddPage].
// The page builder is consumed by AddPage on success; on failure
// callers must call Close to release the page state.
type PageBuilder struct {
	handle unsafe.Pointer
}

// NewPageBuilder creates a new page builder.
func NewPageBuilder() (*PageBuilder, error) {
	fn, err := lookupSymbol("tpt_pdf_page_builder_new")
	if err != nil {
		return nil, err
	}
	h := callPtr1(fn, nil)
	if h == nil {
		return nil, errors.New("tptpdf: page_builder_new returned null")
	}
	return &PageBuilder{handle: h}, nil
}

// SetSizeLetter sets the page dimensions to US Letter (8.5" x 11").
func (p *PageBuilder) SetSizeLetter() error {
	if p == nil || p.handle == nil {
		return errors.New("tptpdf: page is closed")
	}
	fn, err := lookupSymbol("tpt_pdf_page_builder_set_size_letter")
	if err != nil {
		return err
	}
	callVoid1(fn, p.handle)
	return nil
}

// SetSizeA4 sets the page dimensions to ISO A4 (210 mm x 297 mm).
func (p *PageBuilder) SetSizeA4() error {
	if p == nil || p.handle == nil {
		return errors.New("tptpdf: page is closed")
	}
	fn, err := lookupSymbol("tpt_pdf_page_builder_set_size_a4")
	if err != nil {
		return err
	}
	callVoid1(fn, p.handle)
	return nil
}

// AddText adds a text element at (x, y) with the given font size and
// RGB colour. Colour components are in [0, 1].
func (p *PageBuilder) AddText(text string, x, y, fontSize float64, r, g, b float32) error {
	if p == nil || p.handle == nil {
		return errors.New("tptpdf: page is closed")
	}
	fn, err := lookupSymbol("tpt_pdf_page_builder_add_text")
	if err != nil {
		return err
	}
	cs, free := cstr(text)
	defer free()
	rc := callI328(fn, p.handle, unsafe.Pointer(cs), wordPtr(uintptr(len(text))),
		fontSize, float64(r), float64(g), float64(b), x, y)
	if ErrorCode(rc) != ErrOk {
		return fmt.Errorf("tptpdf: add_text failed: %s", LastError())
	}
	return nil
}

// Close releases the page builder. The page builder is also freed
// automatically on a successful (*DocumentBuilder).AddPage call.
func (p *PageBuilder) Close() error {
	if p == nil || p.handle == nil {
		return nil
	}
	fn, err := lookupSymbol("tpt_pdf_page_builder_free")
	if err != nil {
		return err
	}
	callVoid1(fn, p.handle)
	p.handle = nil
	return nil
}

// AddPage attaches a finished page to the builder. The page builder
// is consumed on success; pass nil afterwards.
func (b *DocumentBuilder) AddPage(page *PageBuilder) error {
	if b == nil || b.handle == nil {
		return errors.New("tptpdf: builder is closed")
	}
	if page == nil || page.handle == nil {
		return errors.New("tptpdf: page is closed")
	}
	fn, err := lookupSymbol("tpt_pdf_builder_add_page")
	if err != nil {
		return err
	}
	rc := callI322(fn, b.handle, page.handle)
	if ErrorCode(rc) != ErrOk {
		return fmt.Errorf("tptpdf: add_page failed: %s", LastError())
	}
	page.handle = nil
	return nil
}

// Build seals the builder into a finished document. The native build
// always consumes the builder, on success and on failure, so the
// handle is cleared before the result is checked; Close is then a no-op.
func (b *DocumentBuilder) Build() (*Document, error) {
	if b == nil || b.handle == nil {
		return nil, errors.New("tptpdf: builder is closed")
	}
	fn, err := lookupSymbol("tpt_pdf_builder_build")
	if err != nil {
		return nil, err
	}
	h := callPtr1(fn, b.handle)
	b.handle = nil
	if h == nil {
		return nil, fmt.Errorf("tptpdf: build failed: %s", LastError())
	}
	return &Document{handle: h}, nil
}

// LastError returns the most recent error message recorded by the C
// library. Returns "" if no error has been recorded.
func LastError() string {
	fn, err := lookupSymbol("tpt_pdf_last_error_message")
	if err != nil {
		return ""
	}
	h := callPtr1(fn, nil)
	if h == nil {
		return ""
	}
	return goCString(h)
}

// Version returns the tpt_pdf library version string.
func Version() string {
	fn, err := lookupSymbol("tpt_pdf_version")
	if err != nil {
		return ""
	}
	h := callPtr1(fn, nil)
	if h == nil {
		return ""
	}
	return goCString(h)
}

func (d *Document) textCall(sym, name string) (string, error) {
	if d == nil || d.handle == nil {
		return "", errors.New("tptpdf: document is closed")
	}
	fn, err := lookupSymbol(sym)
	if err != nil {
		return "", err
	}
	h := callPtr1(fn, d.handle)
	if h == nil {
		return "", fmt.Errorf("tptpdf: %s failed: %s", name, LastError())
	}
	defer func() {
		f, _ := lookupSymbol("tpt_pdf_string_free")
		if f != nil {
			callVoid1(f, h)
		}
	}()
	return goCString(h), nil
}
