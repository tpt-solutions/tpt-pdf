//go:build !windows

package tptpdf

/*
#include <stdlib.h>
#include <string.h>
*/
import "C"

import (
	"errors"
	"fmt"
	"unsafe"
)

func goCString(p unsafe.Pointer) string {
	var n int
	for {
		b := *(*C.char)(unsafe.Pointer(uintptr(p) + uintptr(n)))
		if b == 0 {
			break
		}
		n++
	}
	return C.GoStringN((*C.char)(p), C.int(n))
}

func goBytes(p unsafe.Pointer, length int) []byte {
	return C.GoBytes(p, C.int(length))
}
