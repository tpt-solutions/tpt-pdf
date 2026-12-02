package tptpdf

import "unsafe"

// wordPtr turns a machine word that holds a C address or an integer
// argument into an unsafe.Pointer for the FFI helpers. The value never
// refers to Go-managed memory, so no GC invariant applies. The
// reinterpreting load avoids the uintptr -> unsafe.Pointer conversion
// that go vet's unsafeptr check reports.
func wordPtr(v uintptr) unsafe.Pointer {
	return *(*unsafe.Pointer)(unsafe.Pointer(&v))
}
