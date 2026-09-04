//go:build windows

package tptpdf

import (
	"syscall"
	"unsafe"
)

// On Windows we use SyscallN to invoke C ABI function pointers by
// hand. The C ABI uses cdecl on x86_64 (which Windows SyscallN
// matches); all arguments smaller than a register are zero-extended
// to 8 bytes (uintptr), and float64 lives in the XMM registers per
// the Microsoft x64 calling convention, which SyscallN handles
// transparently when we pass them as raw values via `uintptr(*float64)`.

func callPtr1(fn unsafe.Pointer, a unsafe.Pointer) unsafe.Pointer {
	r, _, _ := syscall.SyscallN(uintptr(fn), uintptr(a))
	return unsafe.Pointer(r)
}
func callPtr2(fn unsafe.Pointer, a, b unsafe.Pointer) unsafe.Pointer {
	r, _, _ := syscall.SyscallN(uintptr(fn), uintptr(a), uintptr(b))
	return unsafe.Pointer(r)
}
func callVoid1(fn unsafe.Pointer, a unsafe.Pointer) {
	_, _, _ = syscall.SyscallN(uintptr(fn), uintptr(a))
}
func callVoid2(fn unsafe.Pointer, a, b unsafe.Pointer) {
	_, _, _ = syscall.SyscallN(uintptr(fn), uintptr(a), uintptr(b))
}
func callI321(fn unsafe.Pointer, a unsafe.Pointer) int32 {
	r, _, _ := syscall.SyscallN(uintptr(fn), uintptr(a))
	return int32(r)
}
func callI322(fn unsafe.Pointer, a, b unsafe.Pointer) int32 {
	r, _, _ := syscall.SyscallN(uintptr(fn), uintptr(a), uintptr(b))
	return int32(r)
}
func callI323(fn unsafe.Pointer, a, b, c unsafe.Pointer) int32 {
	r, _, _ := syscall.SyscallN(uintptr(fn), uintptr(a), uintptr(b), uintptr(c))
	return int32(r)
}
func callI328(fn unsafe.Pointer, a, b, c unsafe.Pointer, d, e, f, g, h, i float64) int32 {
	// 3 pointer args + 6 doubles. On Windows x64 each double lives
	// in its own XMM register, passed as a uintptr reinterpreting
	// the IEEE-754 bit pattern.
	r, _, _ := syscall.SyscallN(
		uintptr(fn),
		uintptr(a), uintptr(b), uintptr(c),
		uintptr(*(*uint64)(unsafe.Pointer(&d))),
		uintptr(*(*uint64)(unsafe.Pointer(&e))),
		uintptr(*(*uint64)(unsafe.Pointer(&f))),
		uintptr(*(*uint64)(unsafe.Pointer(&g))),
		uintptr(*(*uint64)(unsafe.Pointer(&h))),
		uintptr(*(*uint64)(unsafe.Pointer(&i))),
	)
	return int32(r)
}
func callI641(fn unsafe.Pointer, a unsafe.Pointer) int64 {
	r, _, _ := syscall.SyscallN(uintptr(fn), uintptr(a))
	return int64(r)
}
