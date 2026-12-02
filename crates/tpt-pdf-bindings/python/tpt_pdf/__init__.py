"""tpt-pdf — Python bindings over the tpt_pdf C ABI.

Loads the shared library with `ctypes` and exposes a small, idiomatic
Python surface for the most common operations:

  >>> import tpt_pdf
  >>> doc = tpt_pdf.Document.load("input.pdf")
  >>> print(doc.page_count)
  3
  >>> text = doc.extract_page_text(1)
  >>> print(text)

  >>> out = (
  ...     tpt_pdf.DocumentBuilder()
  ...     .metadata("title", "author")
  ...     .add_page(
  ...         tpt_pdf.PageBuilder()
  ...         .size_a4()
  ...         .text("Hello, tpt-pdf!", 12.0, 0.0, 0.0, 0.0, 50.0, 750.0)
  ...     )
  ...     .build()
  ... )
  >>> out.save("out.pdf")
"""

from __future__ import annotations

import ctypes
import os
import sys
from pathlib import Path
from typing import Optional, Union

__all__ = [
    "Document",
    "DocumentBuilder",
    "PageBuilder",
    "Error",
    "version",
]


# --------------------------------------------------------------------------
# Library loading
# --------------------------------------------------------------------------

_LIB_NAME = "tpt_pdf_capi"


def _find_library() -> ctypes.CDLL:
    """Locate and load the tpt_pdf_capi shared library.

    Search order:
    1. ``TPT_PDF_CAPI_PATH`` env var (absolute path).
    2. ``target/release`` and ``target/debug`` siblings of the project
       root (handy for local development).
    3. The OS dynamic loader path (``ctypes.util.find_library``).
    """
    explicit = os.environ.get("TPT_PDF_CAPI_PATH")
    if explicit:
        return ctypes.CDLL(explicit)

    here = Path(__file__).resolve()
    for candidate in (
        here.parent,  # bundled copy shipped inside the wheel
        here.parent.parent.parent.parent.parent / "target" / "release",
        here.parent.parent.parent.parent.parent / "target" / "debug",
        here.parent.parent.parent.parent / "target" / "release",
        here.parent.parent.parent.parent / "target" / "debug",
    ):
        if not candidate.is_dir():
            continue
        if sys.platform == "win32":
            dll = candidate / f"{_LIB_NAME}.dll"
        elif sys.platform == "darwin":
            dll = candidate / f"lib{_LIB_NAME}.dylib"
        else:
            dll = candidate / f"lib{_LIB_NAME}.so"
        if dll.exists():
            return ctypes.CDLL(str(dll))

    if sys.platform == "win32":
        name = f"{_LIB_NAME}.dll"
    elif sys.platform == "darwin":
        name = f"lib{_LIB_NAME}.dylib"
    else:
        name = f"lib{_LIB_NAME}.so"
    return ctypes.CDLL(name)


_lib = _find_library()


# --------------------------------------------------------------------------
# Function bindings
# --------------------------------------------------------------------------

def _bind(name: str, argtypes: list, restype=ctypes.c_int):
    fn = getattr(_lib, name)
    fn.argtypes = argtypes
    fn.restype = restype
    return fn


_c_void = ctypes.c_void_p
_c_byte = ctypes.c_uint8
_c_ubyte = ctypes.c_uint8
_c_int = ctypes.c_int
_c_int32 = ctypes.c_int32
_c_int64 = ctypes.c_int64
_c_size_t = ctypes.c_size_t
_c_double = ctypes.c_double
_c_float = ctypes.c_float
_c_char_p = ctypes.c_char_p


class _Rect(ctypes.Structure):
    _fields_ = [
        ("x1", ctypes.c_double),
        ("y1", ctypes.c_double),
        ("x2", ctypes.c_double),
        ("y2", ctypes.c_double),
    ]


class _CBitmap(ctypes.Structure):
    _fields_ = [
        ("width", ctypes.c_uint32),
        ("height", ctypes.c_uint32),
        ("data", ctypes.POINTER(ctypes.c_uint8)),
        ("data_len", ctypes.c_size_t),
    ]


# Library metadata
_version_fn = _bind("tpt_pdf_version", [], ctypes.POINTER(ctypes.c_uint8))
_last_error_fn = _bind(
    "tpt_pdf_last_error_message", [], ctypes.POINTER(ctypes.c_uint8)
)

# Handle lifecycle
_document_free_fn = _bind("tpt_pdf_document_free", [_c_void], _c_void)
_builder_free_fn = _bind("tpt_pdf_builder_free", [_c_void], _c_void)
_page_builder_free_fn = _bind("tpt_pdf_page_builder_free", [_c_void], _c_void)
_bitmap_free_fn = _bind("tpt_pdf_bitmap_free", [_c_void], _c_void)
_string_free_fn = _bind("tpt_pdf_string_free", [_c_void], _c_void)
_buffer_free_fn = _bind("tpt_pdf_buffer_free", [_c_void, _c_size_t], _c_void)

# Core
_load_fn = _bind("tpt_pdf_document_load", [_c_void, _c_size_t], _c_void)
_load_file_fn = _bind(
    "tpt_pdf_document_load_from_file", [_c_char_p], _c_void
)
_page_count_fn = _bind("tpt_pdf_document_page_count", [_c_void], _c_int64)
_page_media_box_fn = _bind(
    "tpt_pdf_document_page_media_box", [_c_void, _c_size_t], _Rect
)
_save_fn = _bind(
    "tpt_pdf_document_save", [_c_void, _c_void], _c_void
)
_save_to_file_fn = _bind(
    "tpt_pdf_document_save_to_file", [_c_void, _c_char_p], _c_int32
)

# Intelligence (text + format conversion)
_extract_page_text_fn = _bind(
    "tpt_pdf_document_extract_page_text", [_c_void, _c_size_t], _c_void
)
_extract_page_markdown_fn = _bind(
    "tpt_pdf_document_extract_page_markdown", [_c_void, _c_size_t], _c_void
)
_extract_page_html_fn = _bind(
    "tpt_pdf_document_extract_page_html", [_c_void, _c_size_t], _c_void
)
_to_markdown_fn = _bind(
    "tpt_pdf_document_to_markdown", [_c_void], _c_void
)
_to_html_fn = _bind("tpt_pdf_document_to_html", [_c_void], _c_void)
_to_json_fn = _bind("tpt_pdf_document_to_json", [_c_void], _c_void)

# Render
_render_to_bitmap_fn = _bind(
    "tpt_pdf_document_render_page_bitmap",
    [_c_void, _c_size_t, _c_double],
    _c_void,
)

# Builder
_builder_new_fn = _bind("tpt_pdf_builder_new", [], _c_void)
_builder_set_metadata_fn = _bind(
    "tpt_pdf_builder_set_metadata",
    [_c_void, _c_void, _c_size_t, _c_void, _c_size_t],
    _c_int32,
)
_builder_add_page_fn = _bind(
    "tpt_pdf_builder_add_page", [_c_void, _c_void], _c_int32
)
_builder_build_fn = _bind("tpt_pdf_builder_build", [_c_void], _c_void)

_page_builder_new_fn = _bind("tpt_pdf_page_builder_new", [], _c_void)
_page_builder_set_size_letter_fn = _bind(
    "tpt_pdf_page_builder_set_size_letter", [_c_void], None
)
_page_builder_set_size_a4_fn = _bind(
    "tpt_pdf_page_builder_set_size_a4", [_c_void], None
)
_page_builder_add_text_fn = _bind(
    "tpt_pdf_page_builder_add_text",
    [_c_void, _c_void, _c_size_t, _c_double,
     _c_float, _c_float, _c_float, _c_double, _c_double],
    _c_int32,
)
_page_builder_add_rect_fn = _bind(
    "tpt_pdf_page_builder_add_rect",
    [_c_void,
     _c_double, _c_double, _c_double, _c_double,
     _c_ubyte, _c_float, _c_float, _c_float,
     _c_ubyte, _c_float, _c_float, _c_float,
     _c_double],
    _c_int32,
)
_page_builder_add_line_fn = _bind(
    "tpt_pdf_page_builder_add_line",
    [_c_void,
     _c_double, _c_double, _c_double, _c_double,
     _c_double, _c_float, _c_float, _c_float],
    _c_int32,
)


# --------------------------------------------------------------------------
# Helpers
# --------------------------------------------------------------------------

def _check(rc: int) -> None:
    if rc != 0:
        raise Error(_take_last_error())


def _take_last_error() -> str:
    """Pop the last-error message and free the C string."""
    if _last_error_fn is None:
        return ""
    ptr = _last_error_fn()
    if not ptr:
        return ""
    try:
        return ctypes.string_at(ptr).decode("utf-8", errors="replace")
    finally:
        _string_free_fn(ptr)


def _c_bytes(b: Union[bytes, bytearray, str]) -> tuple[ctypes.Array, int]:
    if isinstance(b, str):
        b = b.encode("utf-8")
    return (ctypes.cast(b, ctypes.POINTER(ctypes.c_uint8)),
            len(b))


# --------------------------------------------------------------------------
# Public surface
# --------------------------------------------------------------------------

class Error(RuntimeError):
    """Raised when the C API reports an error."""


def version() -> str:
    """Return the linked library version (a static string; do not free)."""
    ptr = _version_fn()
    return ctypes.string_at(ptr).decode("utf-8", errors="replace")


class Document:
    """A loaded PDF document. Owns the underlying C handle."""

    __slots__ = ("_handle",)

    def __init__(self, handle: int) -> None:
        self._handle = handle

    def __del__(self) -> None:
        if getattr(self, "_handle", None):
            _document_free_fn(self._handle)
            self._handle = None

    def __enter__(self) -> "Document":
        return self

    def __exit__(self, exc_type, exc, tb) -> None:
        self.__del__()

    # ---- factories ----------------------------------------------------

    @classmethod
    def load(cls, path: Union[str, os.PathLike]) -> "Document":
        """Load a PDF from a path on disk."""
        if isinstance(path, os.PathLike):
            path = os.fspath(path)
        handle = _load_file_fn(path.encode("utf-8"))
        if not handle:
            raise Error(_take_last_error())
        return cls(handle)

    @classmethod
    def from_bytes(cls, data: Union[bytes, bytearray, memoryview]) -> "Document":
        """Load a PDF from an in-memory byte buffer."""
        data = bytes(data)
        handle = _load_fn(
            ctypes.cast(data, ctypes.POINTER(ctypes.c_uint8)),
            len(data),
        )
        if not handle:
            raise Error(_take_last_error())
        return cls(handle)

    # ---- queries ------------------------------------------------------

    @property
    def page_count(self) -> int:
        return _page_count_fn(self._handle)

    def page_media_box(self, page_number_1_indexed: int) -> tuple:
        """Return ``(x1, y1, x2, y2)`` of the page's MediaBox."""
        r = _page_media_box_fn(self._handle, page_number_1_indexed)
        return (r.x1, r.y1, r.x2, r.y2)

    # ---- extraction ---------------------------------------------------

    def extract_page_text(self, page_number_1_indexed: int) -> str:
        ptr = _extract_page_text_fn(self._handle, page_number_1_indexed)
        if not ptr:
            raise Error(_take_last_error())
        try:
            return ctypes.string_at(ptr).decode("utf-8", errors="replace")
        finally:
            _string_free_fn(ptr)

    def extract_page_markdown(self, page_number_1_indexed: int) -> str:
        ptr = _extract_page_markdown_fn(self._handle, page_number_1_indexed)
        if not ptr:
            raise Error(_take_last_error())
        try:
            return ctypes.string_at(ptr).decode("utf-8", errors="replace")
        finally:
            _string_free_fn(ptr)

    def extract_page_html(self, page_number_1_indexed: int) -> str:
        ptr = _extract_page_html_fn(self._handle, page_number_1_indexed)
        if not ptr:
            raise Error(_take_last_error())
        try:
            return ctypes.string_at(ptr).decode("utf-8", errors="replace")
        finally:
            _string_free_fn(ptr)

    def to_markdown(self) -> str:
        ptr = _to_markdown_fn(self._handle)
        if not ptr:
            raise Error(_take_last_error())
        try:
            return ctypes.string_at(ptr).decode("utf-8", errors="replace")
        finally:
            _string_free_fn(ptr)

    def to_html(self) -> str:
        ptr = _to_html_fn(self._handle)
        if not ptr:
            raise Error(_take_last_error())
        try:
            return ctypes.string_at(ptr).decode("utf-8", errors="replace")
        finally:
            _string_free_fn(ptr)

    def to_json(self) -> str:
        ptr = _to_json_fn(self._handle)
        if not ptr:
            raise Error(_take_last_error())
        try:
            return ctypes.string_at(ptr).decode("utf-8", errors="replace")
        finally:
            _string_free_fn(ptr)

    # ---- rendering ----------------------------------------------------

    def render_page(
        self,
        page_number_1_indexed: int,
        dpi: float = 96.0,
    ) -> "_Bitmap":
        """Render a page to an RGBA8 bitmap; returns a ``_Bitmap`` value."""
        ptr = _render_to_bitmap_fn(
            self._handle, page_number_1_indexed, float(dpi)
        )
        if not ptr:
            raise Error(_take_last_error())
        bmp = _CBitmap.from_address(ptr)
        # Copy the pixel buffer into a Python bytes object so the
        # caller can use it without holding onto the C descriptor.
        result = _Bitmap(bmp.width, bmp.height, bmp.data_len)
        result._buf = ctypes.string_at(bmp.data, bmp.data_len)
        _bitmap_free_fn(ptr)
        return result

    # ---- persistence --------------------------------------------------

    def save(self, path: Union[str, os.PathLike]) -> None:
        """Save the document to a path on disk."""
        if isinstance(path, os.PathLike):
            path = os.fspath(path)
        rc = _save_to_file_fn(self._handle, str(path).encode("utf-8"))
        _check(rc)

    def to_bytes(self) -> bytes:
        """Serialize the document to an in-memory byte buffer."""
        out_len = ctypes.c_size_t(0)
        ptr = _save_fn(self._handle, ctypes.byref(out_len))
        if not ptr:
            raise Error(_take_last_error())
        try:
            return ctypes.string_at(ptr, out_len.value)
        finally:
            _buffer_free_fn(ptr, out_len.value)


# `_Bitmap` — thin wrapper around the C-side bitmap layout. The pixel
# buffer is copied out of the C heap immediately on receipt so the
# caller can hold the `_Bitmap` without worrying about C lifetimes.
class _Bitmap:
    __slots__ = ("width", "height", "_buf")

    def __init__(self, width: int, height: int, buf: bytes) -> None:
        self.width = int(width)
        self.height = int(height)
        self._buf = buf

    def __len__(self) -> int:
        return len(self._buf)

    def to_bytes(self) -> bytes:
        return bytes(self._buf)


class PageBuilder:
    """A page under construction. Either passed to ``add_page`` or freed."""

    __slots__ = ("_handle",)

    def __init__(self) -> None:
        self._handle = _page_builder_new_fn()
        if not self._handle:
            raise Error(_take_last_error())

    def __del__(self) -> None:
        if getattr(self, "_handle", None):
            _page_builder_free_fn(self._handle)
            self._handle = None

    def size_letter(self) -> "PageBuilder":
        _page_builder_set_size_letter_fn(self._handle)
        return self

    def size_a4(self) -> "PageBuilder":
        _page_builder_set_size_a4_fn(self._handle)
        return self

    def text(
        self,
        text: str,
        font_size: float,
        r: float,
        g: float,
        b: float,
        x: float,
        y: float,
    ) -> "PageBuilder":
        data, length = _c_bytes(text)
        _check(_page_builder_add_text_fn(
            self._handle, data, length,
            float(font_size), float(r), float(g), float(b),
            float(x), float(y),
        ))
        return self

    def rect(
        self,
        x1: float, y1: float, x2: float, y2: float,
        fill: bool = False, fr: float = 0.0, fg: float = 0.0, fb: float = 0.0,
        stroke: bool = False, sr: float = 0.0, sg: float = 0.0, sb: float = 0.0,
        stroke_width: float = 1.0,
    ) -> "PageBuilder":
        _check(_page_builder_add_rect_fn(
            self._handle,
            float(x1), float(y1), float(x2), float(y2),
            1 if fill else 0, float(fr), float(fg), float(fb),
            1 if stroke else 0, float(sr), float(sg), float(sb),
            float(stroke_width),
        ))
        return self

    def line(
        self,
        x1: float, y1: float, x2: float, y2: float,
        width: float = 1.0,
        r: float = 0.0, g: float = 0.0, b: float = 0.0,
    ) -> "PageBuilder":
        _check(_page_builder_add_line_fn(
            self._handle,
            float(x1), float(y1), float(x2), float(y2),
            float(width), float(r), float(g), float(b),
        ))
        return self


class DocumentBuilder:
    """Builder for a new PDF document."""

    __slots__ = ("_handle", "_attached_pages")

    def __init__(self) -> None:
        self._handle = _builder_new_fn()
        if not self._handle:
            raise Error(_take_last_error())
        # Track pages we've handed off so their destructors don't free
        # the underlying handle twice (the capi consumes it on
        # `add_page`).
        self._attached_pages: list[PageBuilder] = []

    def __del__(self) -> None:
        if getattr(self, "_handle", None):
            _builder_free_fn(self._handle)
            self._handle = None

    def metadata(self, title: str, author: str) -> "DocumentBuilder":
        t_data, t_len = _c_bytes(title)
        a_data, a_len = _c_bytes(author)
        _check(_builder_set_metadata_fn(
            self._handle, t_data, t_len, a_data, a_len,
        ))
        return self

    def add_page(self, page: PageBuilder) -> "DocumentBuilder":
        if not isinstance(page, PageBuilder):
            raise TypeError("add_page expects a PageBuilder")
        # Steal the handle: the C side consumes the page.
        handle = page._handle
        page._handle = None
        _check(_builder_add_page_fn(self._handle, handle))
        self._attached_pages.append(page)
        return self

    def build(self) -> Document:
        """Seal the builder into a Document. Always consumes the builder."""
        raw = _builder_build_fn(self._handle)
        self._handle = None
        if not raw:
            raise Error(_take_last_error())
        return Document(raw)