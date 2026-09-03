// tpt_pdf.hpp — C++ RAII wrapper over the tpt-pdf C ABI.
//
// This is a header-only wrapper. It re-declares just enough of the C
// ABI to expose a small, idiomatic C++ surface — constructors,
// destructors, std::string/std::vector interop, exception-based error
// handling. Everything that needs to be freed on the C side lives in
// a unique_ptr-style handle that calls the matching `tpt_pdf_*_free`
// function.
//
// Header-only means: include this from any translation unit, link the
// tpt_pdf C library once, and you can use:
//
//   #include "tpt_pdf.hpp"
//
//   int main() {
//       tpt::Document doc = tpt::Document::load("input.pdf");
//       std::cout << "pages: " << doc.page_count() << "\n";
//       tpt::Document out = tpt::Document::Builder()
//           .metadata("title", "author")
//           .page().size_letter().text("Hello", 12.0, {0,0,0}, 50, 750)
//           .build();
//       out.save("out.pdf");
//   }
//
// Errors from the C layer are converted into tpt::Error exceptions.

#ifndef TPT_PDF_HPP
#define TPT_PDF_HPP

#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

namespace tpt {

// Forward declarations of the C ABI surface. We re-declare them here
// so callers don't need to include tpt_pdf.h alongside tpt_pdf.hpp,
// but you may include both — the declarations match.
extern "C" {
struct TptPdfPdfDocument;
struct TptPdfPdfBuilder;
struct TptPdfPdfPageBuilder;
struct TptPdfPdfBitmap {
    std::uint32_t width;
    std::uint32_t height;
    std::uint8_t* data;
    std::size_t data_len;
};
struct TptPdfRect {
    double x1, double y1, double x2, double y2;
};

void tpt_pdf_document_free(struct TptPdfPdfDocument* doc);
void tpt_pdf_builder_free(struct TptPdfPdfBuilder* builder);
void tpt_pdf_page_builder_free(struct TptPdfPdfPageBuilder* page);
void tpt_pdf_bitmap_free(struct TptPdfPdfBitmap* bitmap);
void tpt_pdf_string_free(std::uint8_t* ptr);
void tpt_pdf_buffer_free(std::uint8_t* ptr, std::size_t len);

const std::uint8_t* tpt_pdf_version(void);
std::uint8_t* tpt_pdf_last_error_message(void);

struct TptPdfPdfDocument* tpt_pdf_document_load(const std::uint8_t* data, std::size_t len);
struct TptPdfPdfDocument* tpt_pdf_document_load_from_file(const char* path);
std::int64_t tpt_pdf_document_page_count(struct TptPdfPdfDocument* doc);
std::uint8_t* tpt_pdf_document_save(struct TptPdfPdfDocument* doc, std::size_t* out_len);
std::int32_t tpt_pdf_document_save_to_file(struct TptPdfPdfDocument* doc, const char* path);
struct TptPdfRect tpt_pdf_document_page_media_box(struct TptPdfPdfDocument* doc, std::size_t page_number);

struct TptPdfPdfBuilder* tpt_pdf_builder_new(void);
std::int32_t tpt_pdf_builder_set_metadata(
    struct TptPdfPdfBuilder* builder,
    const std::uint8_t* title, std::size_t title_len,
    const std::uint8_t* author, std::size_t author_len);
std::int32_t tpt_pdf_builder_add_page(
    struct TptPdfPdfBuilder* builder,
    struct TptPdfPdfPageBuilder* page);
struct TptPdfPdfDocument* tpt_pdf_builder_build(struct TptPdfPdfBuilder* builder);

struct TptPdfPdfPageBuilder* tpt_pdf_page_builder_new(void);
void tpt_pdf_page_builder_set_size_letter(struct TptPdfPdfPageBuilder* p);
void tpt_pdf_page_builder_set_size_a4(struct TptPdfPdfPageBuilder* p);
std::int32_t tpt_pdf_page_builder_add_text(
    struct TptPdfPdfPageBuilder* p,
    const std::uint8_t* text, std::size_t text_len,
    double font_size,
    float r, float g, float b,
    double x, double y);
std::int32_t tpt_pdf_page_builder_add_rect(
    struct TptPdfPdfPageBuilder* p,
    double x1, double y1, double x2, double y2,
    std::uint8_t has_fill, float fr, float fg, float fb,
    std::uint8_t has_stroke, float sr, float sg, float sb,
    double stroke_width);
std::int32_t tpt_pdf_page_builder_add_line(
    struct TptPdfPdfPageBuilder* p,
    double x1, double y1, double x2, double y2,
    double width,
    float r, float g, float b);
}  // extern "C"

class Error : public std::runtime_error {
public:
    explicit Error(const std::string& msg) : std::runtime_error(msg) {}
};

// ---- helpers -----------------------------------------------------------

namespace detail {

inline std::string take_last_error() {
    std::uint8_t* p = tpt_pdf_last_error_message();
    if (!p) return {};
    std::string s(reinterpret_cast<const char*>(p));
    tpt_pdf_string_free(p);
    return s;
}

inline void check(int32_t rc) {
    if (rc != 0) throw Error(take_last_error());
}

// A deleter for a C handle that calls its matching `*_free` function
// and is a no-op on nullptr.
template <auto Free>
struct CHandleDeleter {
    template <typename T>
    void operator()(T* p) const noexcept {
        if (p) Free(p);
    }
};

template <typename T, auto Free>
using OwnedHandle = std::unique_ptr<T, CHandleDeleter<Free>>;

using DocumentHandle = OwnedHandle<TptPdfPdfDocument, tpt_pdf_document_free>;
using BuilderHandle = OwnedHandle<TptPdfPdfBuilder, tpt_pdf_builder_free>;
using PageBuilderHandle = OwnedHandle<TptPdfPdfPageBuilder, tpt_pdf_page_builder_free>;

inline DocumentHandle acquire_document(TptPdfPdfDocument* raw) {
    if (!raw) throw Error(take_last_error());
    return DocumentHandle(raw);
}
inline BuilderHandle acquire_builder(TptPdfPdfBuilder* raw) {
    if (!raw) throw Error(take_last_error());
    return BuilderHandle(raw);
}
inline PageBuilderHandle acquire_page_builder(TptPdfPdfPageBuilder* raw) {
    if (!raw) throw Error(take_last_error());
    return PageBuilderHandle(raw);
}

// An owned buffer freed with tpt_pdf_buffer_free when it goes out of
// scope. Used for `tpt_pdf_document_save` outputs.
struct OwnedBuffer {
    std::uint8_t* data{nullptr};
    std::size_t len{0};

    OwnedBuffer() = default;
    OwnedBuffer(std::uint8_t* d, std::size_t l) : data(d), len(l) {}
    OwnedBuffer(const OwnedBuffer&) = delete;
    OwnedBuffer& operator=(const OwnedBuffer&) = delete;
    OwnedBuffer(OwnedBuffer&& o) noexcept : data(o.data), len(o.len) {
        o.data = nullptr; o.len = 0;
    }
    OwnedBuffer& operator=(OwnedBuffer&& o) noexcept {
        if (data) tpt_pdf_buffer_free(data, len);
        data = o.data; len = o.len;
        o.data = nullptr; o.len = 0;
        return *this;
    }
    ~OwnedBuffer() {
        if (data) tpt_pdf_buffer_free(data, len);
    }

    std::vector<std::uint8_t> copy_bytes() const {
        return std::vector<std::uint8_t>(data, data + len);
    }
};

// Custom deleter for the bitmap descriptor; the underlying pixel
// buffer is freed by tpt_pdf_bitmap_free too, so this just hands the
// whole struct back.
struct BitmapDeleter {
    void operator()(TptPdfPdfBitmap* p) const noexcept {
        if (p) tpt_pdf_bitmap_free(p);
    }
};
using BitmapHandle = std::unique_ptr<TptPdfPdfBitmap, BitmapDeleter>;

}  // namespace detail

// ---- public surface ----------------------------------------------------

/// Owning handle for a parsed PDF document.
class Document {
public:
    /// Load from a path on disk.
    static Document load(const std::string& path) {
        TptPdfPdfDocument* raw = tpt_pdf_document_load_from_file(path.c_str());
        if (!raw) throw Error(detail::take_last_error());
        return Document(detail::acquire_document(raw));
    }

    /// Load from an in-memory byte buffer.
    static Document load_bytes(const void* data, std::size_t len) {
        TptPdfPdfDocument* raw = tpt_pdf_document_load(
            static_cast<const std::uint8_t*>(data), len);
        if (!raw) throw Error(detail::take_last_error());
        return Document(detail::acquire_document(raw));
    }

    /// Wrap an existing raw handle. Takes ownership; the handle is
    /// released via `tpt_pdf_document_free` when this object drops.
    explicit Document(detail::DocumentHandle h) : handle_(std::move(h)) {}

    Document(Document&&) noexcept = default;
    Document& operator=(Document&&) noexcept = default;
    Document(const Document&) = delete;
    Document& operator=(const Document&) = delete;

    std::int64_t page_count() const {
        return tpt_pdf_document_page_count(handle_.get());
    }

    /// MediaBox for a 1-indexed page number.
    struct Rect { double x1, y1, x2, y2; };
    Rect page_media_box(std::size_t page_number_1_indexed) const {
        TptPdfRect r = tpt_pdf_document_page_media_box(
            handle_.get(), page_number_1_indexed);
        return Rect{r.x1, r.y1, r.x2, r.y2};
    }

    /// Serialize to an in-memory byte vector.
    std::vector<std::uint8_t> save_to_bytes() {
        std::size_t out_len = 0;
        std::uint8_t* raw = tpt_pdf_document_save(handle_.get(), &out_len);
        if (!raw) throw Error(detail::take_last_error());
        detail::OwnedBuffer buf(raw, out_len);
        return buf.copy_bytes();
    }

    /// Save straight to disk.
    void save_to_file(const std::string& path) {
        detail::check(tpt_pdf_document_save_to_file(handle_.get(), path.c_str()));
    }

    /// Underlying raw handle — escape hatch for code that wants to
    /// talk to the C ABI directly.
    TptPdfPdfDocument* raw() const noexcept { return handle_.get(); }

private:
    detail::DocumentHandle handle_;
};

/// Page builder — accumulating text/rect/line/image elements for one
/// page. Either `attach()`ed to a `Document::Builder` or destroyed.
class PageBuilder {
public:
    PageBuilder() : handle_(detail::acquire_page_builder(tpt_pdf_page_builder_new())) {}

    PageBuilder& size_letter() { tpt_pdf_page_builder_set_size_letter(handle_.get()); return *this; }
    PageBuilder& size_a4()     { tpt_pdf_page_builder_set_size_a4(handle_.get()); return *this; }

    PageBuilder& text(const std::string& s, double size_pt,
                      float r, float g, float b, double x_pt, double y_pt) {
        detail::check(tpt_pdf_page_builder_add_text(
            handle_.get(),
            reinterpret_cast<const std::uint8_t*>(s.data()), s.size(),
            size_pt, r, g, b, x_pt, y_pt));
        return *this;
    }

    PageBuilder& rect(double x1, double y1, double x2, double y2,
                      bool fill, float fr, float fg, float fb,
                      bool stroke, float sr, float sg, float sb,
                      double stroke_width) {
        detail::check(tpt_pdf_page_builder_add_rect(
            handle_.get(),
            x1, y1, x2, y2,
            fill ? std::uint8_t{1} : std::uint8_t{0}, fr, fg, fb,
            stroke ? std::uint8_t{1} : std::uint8_t{0}, sr, sg, sb,
            stroke_width));
        return *this;
    }

    PageBuilder& line(double x1, double y1, double x2, double y2,
                      double width, float r, float g, float b) {
        detail::check(tpt_pdf_page_builder_add_line(
            handle_.get(), x1, y1, x2, y2, width, r, g, b));
        return *this;
    }

    /// Borrow the raw page-builder handle for advanced use.
    TptPdfPdfPageBuilder* raw() const noexcept { return handle_.get(); }

private:
    detail::PageBuilderHandle handle_;
    friend class DocumentBuilder;
};

/// Document builder — fluent API for building a new PDF.
class DocumentBuilder {
public:
    DocumentBuilder()
        : handle_(detail::acquire_builder(tpt_pdf_builder_new())) {}

    DocumentBuilder& metadata(const std::string& title, const std::string& author) {
        detail::check(tpt_pdf_builder_set_metadata(
            handle_.get(),
            reinterpret_cast<const std::uint8_t*>(title.data()), title.size(),
            reinterpret_cast<const std::uint8_t*>(author.data()), author.size()));
        return *this;
    }

    /// Construct a fresh `PageBuilder`. Note: the returned object owns
    /// the C handle and must outlive the call to `add_page`.
    PageBuilder page() { return PageBuilder{}; }

    /// Consume a page builder and attach it to the document.
    DocumentBuilder& add_page(PageBuilder&& p) {
        // Steal the handle so PageBuilder's destructor doesn't free it.
        TptPdfPdfPageBuilder* raw = p.handle_.release();
        detail::check(tpt_pdf_builder_add_page(handle_.get(), raw));
        return *this;
    }

    /// Build the document. This always consumes the builder, even on
    /// failure — match the C ABI's contract.
    Document build() {
        TptPdfPdfDocument* raw = tpt_pdf_builder_build(handle_.get());
        handle_.release();  // always consumed
        if (!raw) throw Error(detail::take_last_error());
        return Document(detail::acquire_document(raw));
    }

    TptPdfPdfBuilder* raw() const noexcept { return handle_.get(); }

private:
    detail::BuilderHandle handle_;
};

/// Library version as a static C string.
inline std::string version() {
    const std::uint8_t* p = tpt_pdf_version();
    return p ? std::string(reinterpret_cast<const char*>(p)) : std::string{};
}

}  // namespace tpt

#endif  // TPT_PDF_HPP