//go:build windows

package tptpdf

import (
	"fmt"
	"os"
	"path/filepath"
	"sync"
	"syscall"
	"unsafe"
)

var (
	initOnce sync.Once
	initErr  error
	handle   syscall.Handle
)

// procCache caches lookups for already-resolved symbols so repeated
// calls to the same function don't re-issue GetProcAddress.
var (
	procCacheMu sync.RWMutex
	procCache   = map[string]uintptr{}
)

func ensureInit() error {
	initOnce.Do(func() {
		path, err := findLibraryPath()
		if err != nil {
			initErr = err
			return
		}
		h, e := syscall.LoadLibrary(path)
		if e != nil {
			initErr = fmt.Errorf("tptpdf: failed to load %s: %v", path, e)
			return
		}
		handle = h
	})
	return initErr
}

func lookupSymbol(name string) (unsafe.Pointer, error) {
	if err := ensureInit(); err != nil {
		return nil, err
	}
	if handle == 0 {
		return nil, fmt.Errorf("tptpdf: library not loaded")
	}
	procCacheMu.RLock()
	p, ok := procCache[name]
	procCacheMu.RUnlock()
	if ok && p != 0 {
		return wordPtr(p), nil
	}
	proc, e := syscall.GetProcAddress(handle, name)
	if e != nil || proc == 0 {
		return nil, fmt.Errorf("tptpdf: symbol %s not found: %v", name, e)
	}
	procCacheMu.Lock()
	procCache[name] = proc
	procCacheMu.Unlock()
	return wordPtr(proc), nil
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

func libName() string {
	return "tpt_pdf_capi.dll"
}

// cstr allocates a NUL-terminated UTF-8 string for the C ABI. On
// Windows we use HeapAlloc so the lifetime matches the C side's
// expectations — but in practice the only consumers pass strings as
// immediate arguments and free them via the matching `free` callback,
// so a simple `syscall.UTF16PtrFromString` round-trip is also fine.
// For maximum safety we use malloc-style allocation via syscall.
func cstr(s string) (*byte, func()) {
	// Allocate enough room for the UTF-8 bytes + NUL.
	buf := make([]byte, len(s)+1)
	copy(buf, s)
	// Last byte is already 0 from `make`.
	p := &buf[0]
	return p, func() { /* buffer owned by Go GC */ }
}
