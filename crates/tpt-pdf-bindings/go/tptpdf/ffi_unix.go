//go:build !windows

package tptpdf

/*
#include <stdint.h>
#include <stdlib.h>

// Trampolines that forward through a function pointer at fn. We do
// this in C so that the calling convention is C's problem, not Go's.
static inline void *invoke_p_1(void *fn, void *a) {
    return ((void*(*)(void*))fn)(a);
}
static inline void *invoke_p_2(void *fn, void *a, void *b) {
    return ((void*(*)(void*,void*))fn)(a, b);
}
static inline void *invoke_p_5(void *fn, void *a, void *b, void *c, double d, double e, double f) {
    return ((void*(*)(void*,void*,void*,double,double,double))fn)(a, b, c, d, e, f);
}
static inline void  invoke_v_1(void *fn, void *a) {
    ((void(*)(void*))fn)(a);
}
static inline void  invoke_v_2(void *fn, void *a, void *b) {
    ((void(*)(void*,void*))fn)(a, b);
}
static inline int32_t invoke_i32_1(void *fn, void *a) {
    return ((int32_t(*)(void*))fn)(a);
}
static inline int32_t invoke_i32_2(void *fn, void *a, void *b) {
    return ((int32_t(*)(void*,void*))fn)(a, b);
}
static inline int32_t invoke_i32_3(void *fn, void *a, void *b, void *c) {
    return ((int32_t(*)(void*,void*,void*))fn)(a, b, c);
}
static inline int32_t invoke_i32_9_mixed(void *fn, void *a, void *b, void *c, double d, double e, double f, double g, double h, double i) {
    return ((int32_t(*)(void*,void*,void*,double,double,double,double,double,double))fn)(a, b, c, d, e, f, g, h, i);
}
static inline int32_t invoke_i32_5(void *fn, void *a, void *b, void *c, double d, double e, double f) {
    return ((int32_t(*)(void*,void*,void*,double,double,double))fn)(a, b, c, d, e, f);
}
static inline int64_t invoke_i64_1(void *fn, void *a) {
    return ((int64_t(*)(void*))fn)(a);
}
*/
import "C"

import "unsafe"

func callPtr1(fn unsafe.Pointer, a unsafe.Pointer) unsafe.Pointer {
	return C.invoke_p_1(fn, a)
}
func callPtr2(fn unsafe.Pointer, a, b unsafe.Pointer) unsafe.Pointer {
	return C.invoke_p_2(fn, a, b)
}
func callVoid1(fn unsafe.Pointer, a unsafe.Pointer) {
	C.invoke_v_1(fn, a)
}
func callVoid2(fn unsafe.Pointer, a, b unsafe.Pointer) {
	C.invoke_v_2(fn, a, b)
}
func callI321(fn unsafe.Pointer, a unsafe.Pointer) int32 {
	return int32(C.invoke_i32_1(fn, a))
}
func callI322(fn unsafe.Pointer, a, b unsafe.Pointer) int32 {
	return int32(C.invoke_i32_2(fn, a, b))
}
func callI323(fn unsafe.Pointer, a, b, c unsafe.Pointer) int32 {
	return int32(C.invoke_i32_3(fn, a, b, c))
}
func callI328(fn unsafe.Pointer, a, b, c unsafe.Pointer, d, e, f, g, h, i float64) int32 {
	return int32(C.invoke_i32_9_mixed(fn, a, b, c, C.double(d), C.double(e), C.double(f), C.double(g), C.double(h), C.double(i)))
}
func callI641(fn unsafe.Pointer, a unsafe.Pointer) int64 {
	return int64(C.invoke_i64_1(fn, a))
}
