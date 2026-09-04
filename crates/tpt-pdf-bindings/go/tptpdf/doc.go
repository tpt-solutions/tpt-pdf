// Package tptpdf provides Go bindings for the tpt_pdf C ABI.
//
// The bindings are dynamically loaded at runtime via dlopen / LoadLibrary
// (no cgo wrapper around the C headers is required at build time). The
// shared library is located via TPT_PDF_CAPI_PATH or by walking up from
// the executable looking for a target/{release,debug} directory.
//
// Quick start:
//
//	doc, err := tptpdf.LoadFile("input.pdf")
//	if err != nil { ... }
//	defer doc.Close()
//	fmt.Println(doc.PageCount())
//
//	markdown, err := doc.ToMarkdown()
//	if err != nil { ... }
//	fmt.Println(markdown)
package tptpdf
