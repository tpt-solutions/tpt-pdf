// TptPdf.java — Java 21+ Panama (Foreign Function & Memory API) bindings
// for the tpt-pdf C ABI.
//
// The library is loaded dynamically at runtime via SymbolLookup; no JNI
// shim is required. Consumers need a JDK with --enable-native-access or
// a module-info.java granting "java.base/java.lang.foreign" access.
//
// Quick start:
//
//   try (var doc = TptPdf.loadFile(Path.of("input.pdf"))) {
//       System.out.println("pages: " + doc.pageCount());
//       System.out.println(doc.toMarkdown());
//   }
package com.tpt.pdf;

import java.io.IOException;
import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.SymbolLookup;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Objects;

public final class TptPdf implements AutoCloseable {

    private static final Linker LINKER = Linker.nativeLinker();
    private static final SymbolLookup LOOKUP = findLookup();

    private final MemorySegment handle;
    private final MethodHandle documentFree;
    private final MethodHandle documentPageCount;
    private final MethodHandle documentSave;
    private final MethodHandle documentSaveToFile;
    private final MethodHandle documentToMarkdown;
    private final MethodHandle documentToHtml;
    private final MethodHandle documentToJson;
    private final MethodHandle stringFree;
    private final MethodHandle bufferFree;
    private final MethodHandle lastErrorMessage;
    private final MethodHandle version;

    private TptPdf(MemorySegment handle) {
        this.handle = handle;
        this.documentFree = downcall("tpt_pdf_document_free",
                FunctionDescriptor.ofVoid(ValueLayout.ADDRESS));
        this.documentPageCount = downcall("tpt_pdf_document_page_count",
                FunctionDescriptor.of(ValueLayout.JAVA_LONG, ValueLayout.ADDRESS));
        this.documentSave = downcall("tpt_pdf_document_save",
                FunctionDescriptor.of(ValueLayout.ADDRESS, ValueLayout.ADDRESS, ValueLayout.ADDRESS));
        this.documentSaveToFile = downcall("tpt_pdf_document_save_to_file",
                FunctionDescriptor.of(ValueLayout.JAVA_INT, ValueLayout.ADDRESS, ValueLayout.ADDRESS));
        this.documentToMarkdown = textCallDowncall("tpt_pdf_document_to_markdown");
        this.documentToHtml = textCallDowncall("tpt_pdf_document_to_html");
        this.documentToJson = textCallDowncall("tpt_pdf_document_to_json");
        this.stringFree = downcall("tpt_pdf_string_free",
                FunctionDescriptor.ofVoid(ValueLayout.ADDRESS));
        this.bufferFree = downcall("tpt_pdf_buffer_free",
                FunctionDescriptor.ofVoid(ValueLayout.ADDRESS, ValueLayout.JAVA_LONG));
        this.version = downcall("tpt_pdf_version",
                FunctionDescriptor.of(ValueLayout.ADDRESS));
        this.lastErrorMessage = downcall("tpt_pdf_last_error_message",
                FunctionDescriptor.of(ValueLayout.ADDRESS));
    }

    /** Load a PDF from disk. */
    public static TptPdf loadFile(Path path) throws IOException {
        Objects.requireNonNull(path, "path");
        MethodHandle fn = downcallStatic("tpt_pdf_document_load_from_file",
                FunctionDescriptor.of(ValueLayout.ADDRESS, ValueLayout.ADDRESS));
        try (var arena = java.lang.foreign.Arena.ofConfined()) {
            MemorySegment pathSeg = arena.allocateUtf8String(path.toString());
            MemorySegment result = (MemorySegment) fn.invokeExact(pathSeg);
            if (result.address() == 0L) {
                throw new IOException("tpt_pdf_document_load_from_file returned NULL: " + lastErrorStatic());
            }
            return new TptPdf(result);
        } catch (Throwable t) {
            throw new IOException("tpt_pdf_document_load_from_file failed: " + lastErrorStatic(), t);
        }
    }

    /** Load a PDF from a byte array. */
    public static TptPdf loadBytes(byte[] data) throws IOException {
        Objects.requireNonNull(data, "data");
        if (data.length == 0) {
            throw new IOException("empty input");
        }
        MethodHandle fn = downcallStatic("tpt_pdf_document_load",
                FunctionDescriptor.of(ValueLayout.ADDRESS, ValueLayout.ADDRESS, ValueLayout.JAVA_LONG));
        try (var arena = java.lang.foreign.Arena.ofConfined()) {
            MemorySegment dataSeg = arena.allocate(data.length);
            dataSeg.copyFrom(MemorySegment.ofArray(data));
            MemorySegment result = (MemorySegment) fn.invokeExact(dataSeg, (long) data.length);
            if (result.address() == 0L) {
                throw new IOException("tpt_pdf_document_load returned NULL: " + lastErrorStatic());
            }
            return new TptPdf(result);
        } catch (Throwable t) {
            throw new IOException("tpt_pdf_document_load failed: " + lastErrorStatic(), t);
        }
    }

    public int pageCount() throws IOException {
        try {
            return (int) (long) documentPageCount.invokeExact(handle);
        } catch (Throwable t) {
            throw new IOException("page_count failed: " + lastError(), t);
        }
    }

    public String toText() throws IOException { throw new IOException("to_text not exposed by the C ABI; use toMarkdown/toHtml/toJson"); }
    public String toMarkdown() throws IOException { return textCall(documentToMarkdown); }
    public String toHtml() throws IOException { return textCall(documentToHtml); }
    public String toJson() throws IOException { return textCall(documentToJson); }

    public byte[] save() throws IOException {
        try (var arena = java.lang.foreign.Arena.ofConfined()) {
            MemorySegment outLen = arena.allocate(ValueLayout.JAVA_LONG);
            MemorySegment result = (MemorySegment) documentSave.invokeExact(handle, outLen);
            if (result.address() == 0L) {
                throw new IOException("save failed: " + lastError());
            }
            long len = outLen.get(ValueLayout.JAVA_LONG, 0);
            byte[] bytes = result.reinterpret(len).toArray(ValueLayout.JAVA_BYTE);
            try {
                bufferFree.invokeExact(result, len);
            } catch (Throwable ignore) {}
            return bytes;
        } catch (Throwable t) {
            throw new IOException("save failed: " + lastError(), t);
        }
    }
    public void saveToFile(Path path) throws IOException {
        try (var arena = java.lang.foreign.Arena.ofConfined()) {
            MemorySegment pathSeg = arena.allocateUtf8String(path.toString());
            int rc = (int) documentSaveToFile.invokeExact(handle, pathSeg);
            if (rc != 0) {
                throw new IOException("saveToFile failed: " + lastError());
            }
        } catch (Throwable t) {
            throw new IOException("saveToFile failed", t);
        }
    }

    public String lastError() {
        return lastErrorStatic();
    }

    private static String lastErrorStatic() {
        MethodHandle fn = downcallStatic("tpt_pdf_last_error_message",
                FunctionDescriptor.of(ValueLayout.ADDRESS));
        try {
            MemorySegment p = (MemorySegment) fn.invokeExact();
            if (p.address() == 0L) return "";
            return p.reinterpret(Long.MAX_VALUE).getUtf8String(0);
        } catch (Throwable t) {
            return "";
        }
    }

    public static String version() {
        try {
            MethodHandle fn = downcallStatic("tpt_pdf_version",
                    FunctionDescriptor.of(ValueLayout.ADDRESS));
            MemorySegment p = (MemorySegment) fn.invokeExact();
            if (p.address() == 0L) return "";
            return p.reinterpret(Long.MAX_VALUE).getUtf8String(0);
        } catch (Throwable t) {
            return "";
        }
    }

    // ---------------------------------------------------------- DocumentBuilder

    /**
     * Builder for new PDFs. Acquire via {@link #newBuilder()}, fill with
     * pages, then call {@link #build()} to seal into a {@link TptPdf}.
     */
    public static final class DocumentBuilder implements AutoCloseable {
        private MemorySegment handle;

        private DocumentBuilder(MemorySegment handle) {
            this.handle = handle;
        }

        public PageBuilder newPage() throws IOException {
            MethodHandle fn = downcallStatic("tpt_pdf_page_builder_new",
                    FunctionDescriptor.of(ValueLayout.ADDRESS));
            try {
                MemorySegment page = (MemorySegment) fn.invokeExact();
                if (page.address() == 0L) {
                    throw new IOException("page_builder_new returned NULL: " + lastErrorStatic());
                }
                return new PageBuilder(page);
            } catch (Throwable t) {
                throw new IOException("newPage failed", t);
            }
        }

        public void addPage(PageBuilder page) throws IOException {
            if (page == null || page.handle.address() == 0L) {
                throw new IOException("page is closed");
            }
            MethodHandle fn = downcallStatic("tpt_pdf_builder_add_page",
                    FunctionDescriptor.of(ValueLayout.JAVA_INT, ValueLayout.ADDRESS, ValueLayout.ADDRESS));
            try {
                int rc = (int) fn.invokeExact(handle, page.handle);
                if (rc != 0) throw new IOException("addPage failed: " + lastErrorStatic());
                page.handle = MemorySegment.NULL;
            } catch (Throwable t) {
                throw new IOException("addPage failed", t);
            }
        }

        public TptPdf build() throws IOException {
            MethodHandle fn = downcallStatic("tpt_pdf_builder_build",
                    FunctionDescriptor.of(ValueLayout.ADDRESS, ValueLayout.ADDRESS));
            try {
                MemorySegment doc = (MemorySegment) fn.invokeExact(handle);
                // The native build always consumes the builder (success or
                // failure), so clear the handle to keep close() from
                // freeing it a second time.
                handle = MemorySegment.NULL;
                if (doc.address() == 0L) {
                    throw new IOException("build returned NULL: " + lastErrorStatic());
                }
                return new TptPdf(doc);
            } catch (Throwable t) {
                throw new IOException("build failed", t);
            }
        }

        @Override
        public void close() {
            if (handle.address() != 0L) {
                try {
                    MethodHandle fn = downcallStatic("tpt_pdf_builder_free",
                            FunctionDescriptor.ofVoid(ValueLayout.ADDRESS));
                    fn.invokeExact(handle);
                } catch (Throwable ignore) {}
            }
        }
    }

    public static DocumentBuilder newBuilder() throws IOException {
        MethodHandle fn = downcallStatic("tpt_pdf_builder_new",
                FunctionDescriptor.of(ValueLayout.ADDRESS));
        try {
            MemorySegment h = (MemorySegment) fn.invokeExact();
            if (h.address() == 0L) throw new IOException("builder_new returned NULL: " + lastErrorStatic());
            return new DocumentBuilder(h);
        } catch (Throwable t) {
            throw new IOException("newBuilder failed", t);
        }
    }

    // ---------------------------------------------------------- PageBuilder

    /**
     * Builder for a single page. Acquire via
     * {@link DocumentBuilder#newPage()}, populate with content, and
     * attach to a {@link DocumentBuilder} via
     * {@link DocumentBuilder#addPage(PageBuilder)}.
     */
    public static final class PageBuilder implements AutoCloseable {
        private MemorySegment handle;

        private PageBuilder(MemorySegment handle) {
            this.handle = handle;
        }

        public PageBuilder setSizeLetter() {
            try {
                MethodHandle fn = downcallStatic("tpt_pdf_page_builder_set_size_letter",
                        FunctionDescriptor.ofVoid(ValueLayout.ADDRESS));
                fn.invokeExact(handle);
            } catch (Throwable ignore) {}
            return this;
        }

        public PageBuilder setSizeA4() {
            try {
                MethodHandle fn = downcallStatic("tpt_pdf_page_builder_set_size_a4",
                        FunctionDescriptor.ofVoid(ValueLayout.ADDRESS));
                fn.invokeExact(handle);
            } catch (Throwable ignore) {}
            return this;
        }

        public PageBuilder addText(String text, double x, double y, double fontSize,
                                   float r, float g, float b) throws IOException {
            try (var arena = java.lang.foreign.Arena.ofConfined()) {
                MemorySegment textSeg = arena.allocateUtf8String(text);
                MethodHandle fn = downcallStatic("tpt_pdf_page_builder_add_text",
                        FunctionDescriptor.of(
                                ValueLayout.JAVA_INT,
                                ValueLayout.ADDRESS, ValueLayout.ADDRESS, ValueLayout.JAVA_LONG,
                                ValueLayout.JAVA_DOUBLE,
                                ValueLayout.JAVA_FLOAT, ValueLayout.JAVA_FLOAT, ValueLayout.JAVA_FLOAT,
                                ValueLayout.JAVA_DOUBLE, ValueLayout.JAVA_DOUBLE));
                int rc = (int) fn.invokeExact(
                        handle, textSeg, (long) text.length(),
                        fontSize, r, g, b, x, y);
                if (rc != 0) throw new IOException("addText failed: " + lastErrorStatic());
                return this;
            } catch (Throwable t) {
                throw new IOException("addText failed", t);
            }
        }

        @Override
        public void close() {
            if (handle.address() != 0L) {
                try {
                    MethodHandle fn = downcallStatic("tpt_pdf_page_builder_free",
                            FunctionDescriptor.ofVoid(ValueLayout.ADDRESS));
                    fn.invokeExact(handle);
                } catch (Throwable ignore) {}
                handle = MemorySegment.NULL;
            }
        }
    }

    @Override
    public void close() {
        if (handle.address() != 0L) {
            try {
                documentFree.invokeExact(handle);
            } catch (Throwable ignore) {}
        }
    }

    // ---------------------------------------------------------- internals

    private String textCall(MethodHandle fn) throws IOException {
        try {
            MemorySegment ptr = (MemorySegment) fn.invokeExact(handle);
            if (ptr.address() == 0L) {
                throw new IOException("text call failed: " + lastError());
            }
            String s = ptr.reinterpret(Long.MAX_VALUE).getUtf8String(0);
            try {
                stringFree.invokeExact(ptr);
            } catch (Throwable ignore) {}
            return s;
        } catch (Throwable t) {
            throw new IOException("text call failed: " + lastError(), t);
        }
    }

    private MethodHandle downcall(String name, FunctionDescriptor fd) {
        MemorySegment symbol = LOOKUP.find(name).orElseThrow(
                () -> new UnsatisfiedLinkError("symbol not found: " + name));
        return LINKER.downcallHandle(symbol, fd);
    }

    private static MethodHandle downcallStatic(String name, FunctionDescriptor fd) {
        MemorySegment symbol = LOOKUP.find(name).orElseThrow(
                () -> new UnsatisfiedLinkError("symbol not found: " + name));
        return LINKER.downcallHandle(symbol, fd);
    }

    private MethodHandle textCallDowncall(String name) {
        return downcall(name, FunctionDescriptor.of(
                ValueLayout.ADDRESS, ValueLayout.ADDRESS));
    }

    private static SymbolLookup findLookup() {
        String override = System.getenv("TPT_PDF_CAPI_PATH");
        if (override != null && !override.isEmpty()) {
            return SymbolLookup.libraryLookup(Path.of(override), Arena.ofConfined());
        }
        return SymbolLookup.libraryLookup(findLibraryPath(), Arena.ofConfined());
    }

    private static Path findLibraryPath() {
        String name;
        String os = System.getProperty("os.name").toLowerCase();
        if (os.contains("win")) name = "tpt_pdf_capi.dll";
        else if (os.contains("mac")) name = "libtpt_pdf_capi.dylib";
        else name = "libtpt_pdf_capi.so";

        Path dir = Path.of("").toAbsolutePath();
        for (int i = 0; i < 10; i++) {
            for (String profile : new String[]{"release", "debug"}) {
                Path candidate = dir.resolve("target").resolve(profile).resolve(name);
                if (Files.exists(candidate)) return candidate;
            }
            dir = dir.getParent();
            if (dir == null) break;
        }
        return Path.of(name);
    }
}
