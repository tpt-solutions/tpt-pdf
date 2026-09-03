"""Round-trip smoke test for the Python bindings.

Builds a one-page PDF in memory, saves it to a temp file, reloads it,
and exercises text extraction and rendering. Requires that the C ABI
library has been built (``cargo build -p tpt-pdf-capi --release``).
"""

import os
import tempfile
import unittest

import tpt_pdf


class SmokeTest(unittest.TestCase):
    def test_version(self):
        v = tpt_pdf.version()
        self.assertTrue(v)

    def test_build_save_reload(self):
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "out.pdf")

            doc = (
                tpt_pdf.DocumentBuilder()
                .metadata("PySmoke", "tpt-pdf")
                .add_page(
                    tpt_pdf.PageBuilder()
                    .size_a4()
                    .text("Hello from Python!", 12.0, 0.0, 0.0, 0.0, 50.0, 750.0)
                    .rect(50.0, 700.0, 200.0, 720.0, fill=True,
                          fr=1.0, fg=0.5, fb=0.0)
                    .line(50.0, 750.0, 200.0, 750.0, 1.5, 0.0, 0.0, 1.0)
                )
                .build()
            )
            self.assertEqual(doc.page_count, 1)
            doc.save(path)

            reloaded = tpt_pdf.Document.load(path)
            self.assertEqual(reloaded.page_count, 1)
            x1, y1, x2, y2 = reloaded.page_media_box(1)
            self.assertGreater(x2 - x1, 0)
            self.assertGreater(y2 - y1, 0)

            text = reloaded.extract_page_text(1)
            self.assertIsInstance(text, str)

            md = reloaded.to_markdown()
            self.assertIsInstance(md, str)
            self.assertGreater(len(md), 0)

            html = reloaded.to_html()
            self.assertIsInstance(html, str)
            self.assertIn("<", html)

            data = reloaded.to_bytes()
            self.assertTrue(data.startswith(b"%PDF-"))

            bmp = reloaded.render_page(1, dpi=72.0)
            self.assertGreater(bmp.width, 0)
            self.assertGreater(bmp.height, 0)
            self.assertGreater(len(bmp), 0)

    def test_load_bytes_round_trip(self):
        doc = (
            tpt_pdf.DocumentBuilder()
            .add_page(tpt_pdf.PageBuilder().size_a4().text("Bytes", 12.0, 0, 0, 0, 50, 750))
            .build()
        )
        data = doc.to_bytes()
        reloaded = tpt_pdf.Document.from_bytes(data)
        self.assertEqual(reloaded.page_count, 1)


if __name__ == "__main__":
    unittest.main()