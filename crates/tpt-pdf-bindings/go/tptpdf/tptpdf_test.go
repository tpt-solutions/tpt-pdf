package tptpdf

import (
	"os"
	"path/filepath"
	"testing"
)

// findCapi returns the path to the compiled C ABI library. Tests skip if
// the library isn't present.
func findCapi(t *testing.T) string {
	t.Helper()
	if path := os.Getenv("TPT_PDF_CAPI_PATH"); path != "" {
		if _, err := os.Stat(path); err == nil {
			return path
		}
	}
	cwd, _ := os.Getwd()
	dir := cwd
	name := libName()
	for i := 0; i < 12; i++ {
		for _, profile := range []string{"release", "debug"} {
			candidate := filepath.Join(dir, "target", profile, name)
			if _, err := os.Stat(candidate); err == nil {
				return candidate
			}
		}
		dir = filepath.Dir(dir)
	}
	t.Skipf("C ABI library not found (%s). Set TPT_PDF_CAPI_PATH or run `cargo build -p tpt-pdf-capi --release` first.", name)
	return ""
}

func TestVersion(t *testing.T) {
	lib := findCapi(t)
	t.Setenv("TPT_PDF_CAPI_PATH", lib)
	v := Version()
	if v == "" {
		t.Errorf("expected non-empty version")
	}
}

func TestLoadBytesRejectsEmpty(t *testing.T) {
	lib := findCapi(t)
	t.Setenv("TPT_PDF_CAPI_PATH", lib)
	if _, err := LoadBytes(nil); err == nil {
		t.Errorf("expected error on empty input")
	}
}

func TestBuildSaveReloadRoundTrip(t *testing.T) {
	lib := findCapi(t)
	t.Setenv("TPT_PDF_CAPI_PATH", lib)

	b, err := NewBuilder()
	if err != nil {
		t.Skipf("builder unavailable in this C ABI: %v", err)
	}
	defer b.Close()
	page, err := NewPageBuilder()
	if err != nil {
		t.Skipf("page builder unavailable: %v", err)
	}
	if err := page.SetSizeLetter(); err != nil {
		page.Close()
		t.Fatalf("SetSizeLetter: %v", err)
	}
	if err := page.AddText("Hello, tpt-pdf", 72, 720, 18, 0, 0, 0); err != nil {
		page.Close()
		t.Fatalf("AddText: %v", err)
	}
	if err := b.AddPage(page); err != nil {
		page.Close()
		t.Fatalf("AddPage: %v", err)
	}
	doc, err := b.Build()
	if err != nil {
		t.Fatalf("Build: %v", err)
	}
	defer doc.Close()
	data, err := doc.Save()
	if err != nil {
		t.Fatalf("doc.Save: %v", err)
	}
	if len(data) == 0 {
		t.Fatalf("expected non-empty PDF bytes")
	}

	roundtrip, err := LoadBytes(data)
	if err != nil {
		t.Fatalf("LoadBytes: %v", err)
	}
	defer roundtrip.Close()
	if n, err := roundtrip.PageCount(); err != nil || n != 1 {
		t.Errorf("expected 1 page, got %d (err=%v)", n, err)
	}
}

func TestToTextExtractsInsertedText(t *testing.T) {
	lib := findCapi(t)
	t.Setenv("TPT_PDF_CAPI_PATH", lib)

	b, err := NewBuilder()
	if err != nil {
		t.Skipf("builder unavailable: %v", err)
	}
	defer b.Close()
	page, err := NewPageBuilder()
	if err != nil {
		t.Skipf("page builder unavailable: %v", err)
	}
	if err := page.SetSizeLetter(); err != nil {
		page.Close()
		t.Fatalf("SetSizeLetter: %v", err)
	}
	if err := page.AddText("Go smoke test", 72, 720, 18, 0, 0, 0); err != nil {
		page.Close()
		t.Fatalf("AddText: %v", err)
	}
	if err := b.AddPage(page); err != nil {
		page.Close()
		t.Fatalf("AddPage: %v", err)
	}
	doc, err := b.Build()
	if err != nil {
		t.Fatalf("Build: %v", err)
	}
	defer doc.Close()
	text, err := doc.ToMarkdown()
	if err != nil {
		t.Fatalf("ToMarkdown: %v", err)
	}
	if !contains(text, "Go smoke test") {
		t.Errorf("expected extracted text to contain 'Go smoke test', got %q", text)
	}
}

func contains(haystack, needle string) bool {
	for i := 0; i+len(needle) <= len(haystack); i++ {
		if haystack[i:i+len(needle)] == needle {
			return true
		}
	}
	return false
}
