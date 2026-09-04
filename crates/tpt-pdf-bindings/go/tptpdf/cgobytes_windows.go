//go:build windows

package tptpdf

import "unsafe"

func goCString(p unsafe.Pointer) string {
	// Walk the buffer until NUL.
	var n int
	for {
		b := *(*byte)(unsafe.Pointer(uintptr(p) + uintptr(n)))
		if b == 0 {
			break
		}
		n++
	}
	return string(unsafe.Slice((*byte)(p), n))
}

func goBytes(p unsafe.Pointer, length int) []byte {
	out := make([]byte, length)
	copy(out, unsafe.Slice((*byte)(p), length))
	return out
}
