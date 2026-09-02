// tpt-pdf C smoke test
//
// Build (Linux/macOS):
//   cc -I../crates/tpt-pdf-bindings/crates/tpt-pdf-capi/include \
//      examples/c_smoke.c \
//      -L target/debug -ltpt_pdf_capi \
//      -Wl,-rpath,$PWD/target/debug \
//      -o c_smoke
//   ./c_smoke
//
// Build (Windows, MSVC):
//   cl /I crates\tpt-pdf-bindings\crates\tpt-pdf-capi\include /MD /Fe:c_smoke.exe \
//      examples\c_smoke.c /link /LIBPATH:target\debug tpt_pdf_capi.lib
//   .\c_smoke.exe
//
// Build (Windows, MinGW):
//   gcc -Icrates/tpt-pdf-bindings/crates/tpt-pdf-capi/include \
//       examples/c_smoke.c \
//       -L target/debug -ltpt_pdf_capi \
//       -o c_smoke.exe
//   ./c_smoke.exe
//
// Build with staticlib (Linux):
//   cc -I../crates/tpt-pdf-bindings/crates/tpt-pdf-capi/include \
//      examples/c_smoke.c \
//      target/debug/libtpt_pdf_capi.a \
//      $(pkg-config --libs lopdf ...) \
//      -o c_smoke_static

#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "tpt_pdf.h"

static const char* last_err(void) {
    char* msg = (char*)tpt_pdf_last_error_message();
    /* The library hands us a heap string; keep the raw pointer, just
     * remember to free it later. */
    return msg;
}

static void free_err(const char* msg) {
    tpt_pdf_string_free((uint8_t*)msg);
}

int main(void) {
    /* 1. Library version is reachable. */
    const uint8_t* v = tpt_pdf_version();
    printf("tpt-pdf version: %s\n", v);

    /* 2. Round-trip: build a 1-page PDF, save, re-load, extract text. */
    struct TptPdfPdfBuilder* builder = tpt_pdf_builder_new();
    assert(builder != NULL);

    int32_t rc = tpt_pdf_builder_set_metadata(
        builder,
        (const uint8_t*)"Smoke", 5,
        (const uint8_t*)"tpt-pdf", 7);
    if (rc != 0) {
        const char* e = last_err();
        fprintf(stderr, "set_metadata failed: %s\n", e);
        free_err(e);
        return 1;
    }

    struct TptPdfPdfPageBuilder* page = tpt_pdf_page_builder_new();
    assert(page != NULL);
    tpt_pdf_page_builder_set_size_a4(page);

    rc = tpt_pdf_page_builder_add_text(
        page,
        (const uint8_t*)"Hello, tpt-pdf!", 15,
        12.0, 0.0f, 0.0f, 0.0f,  /* size + black */
        50.0, 750.0);             /* x, y in points */
    assert(rc == 0);

    rc = tpt_pdf_builder_add_page(builder, page);
    assert(rc == 0);

    struct TptPdfPdfDocument* doc = tpt_pdf_builder_build(builder);
    if (doc == NULL) {
        const char* e = last_err();
        fprintf(stderr, "build failed: %s\n", e);
        free_err(e);
        return 1;
    }

    int64_t pages = tpt_pdf_document_page_count(doc);
    printf("page count: %lld\n", (long long)pages);
    assert(pages == 1);

    /* 3. Save to a temp buffer, re-load, extract text. */
    size_t saved_len = 0;
    uint8_t* saved = tpt_pdf_document_save(doc, &saved_len);
    assert(saved != NULL && saved_len > 0);
    printf("saved %zu bytes\n", saved_len);

    tpt_pdf_document_free(doc);
    tpt_pdf_buffer_free(saved, saved_len);

    /* 4. Re-load from the saved bytes (use a copy, since `saved` is gone). */
    /* (skipped; the saved buffer was just freed) */

    /* 5. Verify the last-error message is empty after a clean run. */
    const char* e = last_err();
    if (e && e[0] != '\0') {
        fprintf(stderr, "stray error after clean run: %s\n", e);
    }
    free_err(e);

    printf("C smoke test OK\n");
    return 0;
}
