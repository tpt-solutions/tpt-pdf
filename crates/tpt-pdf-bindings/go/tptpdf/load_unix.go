//go:build !windows

package tptpdf

/*
#include <stdlib.h>
#include <dlfcn.h>
*/
import "C"

import (
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"sync"
	"unsafe"
)

var (
	initOnce sync.Once
	initErr  error
	handle   unsafe.Pointer
)

func ensureInit() error {
	initOnce.Do(func() {
		path, err := findLibraryPath()
		if err != nil {
			initErr = err
			return
		}
		cPath := C.CString(path)
		defer C.free(unsafe.Pointer(cPath))
		h, dlErr := C.dlopen(cPath, C.RTLD_NOW|C.RTLD_LOCAL)
		if dlErr != nil || h == nil {
			initErr = fmt.Errorf("tptpdf: failed to load %s: %v", path, dlErr)
			return
		}
		handle = unsafe.Pointer(h)
	})
	return initErr
}

func lookupSymbol(name string) (unsafe.Pointer, error) {
	if err := ensureInit(); err != nil {
		return nil, err
	}
	if handle == nil {
		return nil, fmt.Errorf("tptpdf: library not loaded")
	}
	cName := C.CString(name)
	defer C.free(unsafe.Pointer(cName))
	p, dlErr := C.dlsym(handle, cName)
	if dlErr != nil || p == nil {
		return nil, fmt.Errorf("tptpdf: symbol %s not found: %v", name, dlErr)
	}
	return unsafe.Pointer(p), nil
}

func libName() string {
	switch runtime.GOOS {
	case "darwin":
		return "libtpt_pdf_capi.dylib"
	default:
		return "libtpt_pdf_capi.so"
	}
}

func findLibraryPath() (string, error) {
	if override := os.Getenv("TPT_PDF_CAPI_PATH"); override != "" {
		// Accept either the library file itself or a directory that holds it.
		if fi, err := os.Stat(override); err == nil && fi.IsDir() {
			return filepath.Join(override, libName()), nil
		}
		return override, nil
	}
	name := libName()
	if exe, err := os.Executable(); err == nil {
		dir := filepath.Dir(exe)
		for i := 0; i < 10; i++ {
			for _, profile := range []string{"release", "debug"} {
				candidate := filepath.Join(dir, "target", profile, name)
				if _, err := os.Stat(candidate); err == nil {
					return candidate, nil
				}
			}
			dir = filepath.Dir(dir)
		}
	}
	return name, nil
}

func cstr(s string) (*byte, func()) {
	cs := C.CString(s)
	return (*byte)(unsafe.Pointer(cs)), func() { C.free(unsafe.Pointer(cs)) }
}
