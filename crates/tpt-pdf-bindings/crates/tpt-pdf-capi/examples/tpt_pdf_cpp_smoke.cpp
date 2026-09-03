// tpt_pdf_cpp_smoke.cpp
//
// Drives the C++ wrapper around the tpt-pdf C ABI. Build with:
//   (Linux)   g++ -std=c++17 -I.../include examples/tpt_pdf_cpp_smoke.cpp \
//                -L target/debug -ltpt_pdf_capi -Wl,-rpath,$PWD/target/debug \
//                -o tpt_pdf_cpp_smoke
//   (Windows) cl /std:c++17 /I ...\include examples\tpt_pdf_cpp_smoke.cpp \
//                /link /LIBPATH:target\debug tpt_pdf_capi.lib
//
// This program: builds a one-page PDF in memory via the fluent builder,
// saves it to disk, re-loads it, and prints the page count.

#include <cassert>
#include <cstdio>
#include <utility>

#include "tpt_pdf.hpp"

int main() {
    std::printf("tpt-pdf version: %s\n", tpt::version().c_str());

    tpt::DocumentBuilder db;
    db.metadata("CppSmoke", "tpt-pdf");
    tpt::PageBuilder page;
    page.size_a4()
        .text("Hello, tpt-pdf!", 12.0, 0.0f, 0.0f, 0.0f, 50.0, 750.0)
        .rect(50.0, 700.0, 200.0, 720.0, /*fill=*/true,
              1.0f, 0.5f, 0.0f, /*stroke=*/false,
              0.0f, 0.0f, 0.0f, 1.0)
        .line(50.0, 750.0, 200.0, 750.0, 1.5, 0.0f, 0.0f, 1.0f);
    db.add_page(std::move(page));

    tpt::Document out = db.build();
    out.save_to_file("tpt_pdf_cpp_smoke.pdf");
    std::printf("wrote tpt_pdf_cpp_smoke.pdf, %lld pages\n",
                static_cast<long long>(out.page_count()));

    tpt::Document in = tpt::Document::load("tpt_pdf_cpp_smoke.pdf");
    std::printf("reloaded %lld pages\n",
                static_cast<long long>(in.page_count()));
    assert(in.page_count() == out.page_count());

    auto box = in.page_media_box(1);
    std::printf("page 1 media box: [%.1f, %.1f] - [%.1f, %.1f]\n",
                box.x1, box.y1, box.x2, box.y2);

    return 0;
}