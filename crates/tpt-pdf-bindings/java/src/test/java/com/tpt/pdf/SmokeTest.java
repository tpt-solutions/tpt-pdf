package com.tpt.pdf;

import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;

/** Smoke test for the Panama-based TptPdf bindings. Requires the
 *  native library to be on the path or in target/release. Skips if
 *  not present. */
public class SmokeTest {
    public static void main(String[] args) throws Exception {
        System.out.println("start");
        Path lib = findLibrary();
        if (lib == null || !Files.exists(lib)) {
            System.out.println("skip: native library not found");
            return;
        }
        System.out.println("lib=" + lib);
        System.setProperty("TPT_PDF_CAPI_PATH", lib.toString());

        // Round-trip build → save → load → extract.
        try (var b = TptPdf.newBuilder()) {
            System.out.println("builder=" + b);
            try (var page = b.newPage()) {
                System.out.println("page=" + page);
                page.setSizeLetter();
                page.addText("Java smoke test", 72.0, 720.0, 18.0, 0f, 0f, 0f);
                System.out.println("text added");
                b.addPage(page);
                System.out.println("page added");
            }
            try (var doc = b.build()) {
                System.out.println("built");
                int n = doc.pageCount();
                if (n != 1) throw new IllegalStateException("expected 1 page, got " + n);
                System.out.println("before save");
                byte[] saved = doc.save();
                System.out.println("saved " + saved.length + " bytes");
                if (saved.length == 0) throw new IllegalStateException("save returned empty");
                System.out.println("before loadBytes");
                TptPdf roundtrip = TptPdf.loadBytes(saved);
                System.out.println("reloaded");
                if (roundtrip.pageCount() != 1) throw new IllegalStateException("roundtrip page count");
                String md = roundtrip.toMarkdown();
                if (!md.contains("Java smoke test")) {
                    throw new IllegalStateException("expected extracted text, got: " + md);
                }
                System.out.println("extracted " + md.length() + " chars");
                roundtrip.close();
            }
        }
        System.out.println("ok");
    }

    private static Path findLibrary() {
        String name;
        String os = System.getProperty("os.name").toLowerCase();
        if (os.contains("win")) name = "tpt_pdf_capi.dll";
        else if (os.contains("mac")) name = "libtpt_pdf_capi.dylib";
        else name = "libtpt_pdf_capi.so";
        Path dir = Paths.get("").toAbsolutePath();
        for (int i = 0; i < 12; i++) {
            for (String profile : new String[]{"release", "debug"}) {
                Path cand = dir.resolve("target").resolve(profile).resolve(name);
                if (Files.exists(cand)) return cand;
            }
            dir = dir.getParent();
            if (dir == null) break;
        }
        return Paths.get(name);
    }
}
