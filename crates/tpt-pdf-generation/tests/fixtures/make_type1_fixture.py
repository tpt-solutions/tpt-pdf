#!/usr/bin/env python3
"""Generate a small synthetic Type 1 font (PFB) for the embed_type1 tests.

Stdlib only. The font has a correctly encrypted eexec section and encrypted
charstrings (lenIV 4), so the Rust reader exercises the real decryption path.
Glyphs are simple rectangles; the advance widths are the only metrics the
tests check. This is NOT a usable typeface.

Usage: python make_type1_fixture.py [output.pfb]
Default output: tptest.pfb next to this script.
"""

import os
import struct
import sys

EEXEC_KEY = 55665
CHARSTRING_KEY = 4330
C1 = 52845
C2 = 22719

# (glyph name, advance width) for ASCII 32..=126 in StandardEncoding order.
GLYPHS = [
    ("space", 250), ("exclam", 333), ("quotedbl", 408), ("numbersign", 500),
    ("dollar", 500), ("percent", 833), ("ampersand", 778), ("quoteright", 333),
    ("parenleft", 333), ("parenright", 333), ("asterisk", 500), ("plus", 564),
    ("comma", 250), ("hyphen", 333), ("period", 250), ("slash", 278),
    ("zero", 500), ("one", 500), ("two", 500), ("three", 500), ("four", 500),
    ("five", 500), ("six", 500), ("seven", 500), ("eight", 500), ("nine", 500),
    ("colon", 278), ("semicolon", 278), ("less", 564), ("equal", 564),
    ("greater", 564), ("question", 444), ("at", 921),
    ("A", 722), ("B", 667), ("C", 722), ("D", 722), ("E", 667), ("F", 611),
    ("G", 778), ("H", 722), ("I", 278), ("J", 500), ("K", 667), ("L", 556),
    ("M", 833), ("N", 722), ("O", 778), ("P", 667), ("Q", 778), ("R", 722),
    ("S", 667), ("T", 611), ("U", 722), ("V", 667), ("W", 944), ("X", 667),
    ("Y", 667), ("Z", 611), ("bracketleft", 333), ("backslash", 278),
    ("bracketright", 333), ("asciicircum", 469), ("underscore", 500),
    ("quoteleft", 333), ("a", 444), ("b", 500), ("c", 444), ("d", 500),
    ("e", 444), ("f", 333), ("g", 500), ("h", 500), ("i", 278), ("j", 278),
    ("k", 500), ("l", 278), ("m", 778), ("n", 500), ("o", 500), ("p", 500),
    ("q", 500), ("r", 333), ("s", 389), ("t", 278), ("u", 500), ("v", 500),
    ("w", 722), ("x", 500), ("y", 500), ("z", 444), ("braceleft", 480),
    ("bar", 200), ("braceright", 480), ("asciitilde", 541),
]


def encrypt(plain: bytes, key: int, prefix: bytes) -> bytes:
    """Type 1 encryption: prefix bytes followed by plain text."""
    r = key
    out = bytearray()
    for p in prefix + plain:
        c = p ^ (r >> 8)
        out.append(c)
        r = ((c + r) * C1 + C2) & 0xFFFF
    return bytes(out)


def encode_number(n: int) -> bytes:
    """Type 1 charstring number encoding (integers only)."""
    if -107 <= n <= 107:
        return bytes([n + 139])
    if 108 <= n <= 1131:
        n -= 108
        return bytes([(n >> 8) + 247, n & 0xFF])
    if -1131 <= n <= -108:
        n = -n - 108
        return bytes([(n >> 8) + 251, n & 0xFF])
    return bytes([255]) + struct.pack(">i", n)


def charstring(width: int) -> bytes:
    """hsbw(0, width), then a 100x100 square, closepath, endchar."""
    body = bytearray()
    body += encode_number(0) + encode_number(width) + bytes([13])  # hsbw
    body += encode_number(0) + encode_number(0) + bytes([21])  # rmoveto
    body += encode_number(100) + encode_number(0) + bytes([5])  # rlineto
    body += encode_number(0) + encode_number(100) + bytes([5])
    body += encode_number(-100) + encode_number(0) + bytes([5])
    body += bytes([9])  # closepath
    body += bytes([14])  # endchar
    return bytes(body)


def build_clear() -> bytes:
    text = (
        "%!PS-AdobeFont-1.0: TptTest 001\n"
        "11 dict begin\n"
        "/FontInfo 1 dict dup begin\n"
        "/FullName (TPT Synthetic Test Font) readonly def\n"
        "end readonly def\n"
        "/FontName /TptTest def\n"
        "/PaintType 0 def\n"
        "/FontType 1 def\n"
        "/FontMatrix [0.001 0 0 0.001 0 0] readonly def\n"
        "/FontBBox {0 -200 1000 900} readonly def\n"
        "/Encoding StandardEncoding def\n"
        "/isFixedPitch false def\n"
        "/ItalicAngle 0 def\n"
        "currentdict end\n"
        "currentfile eexec\n"
    )
    return text.encode("ascii")


def build_private() -> bytes:
    head = (
        "dup /Private 8 dict dup begin\n"
        "/RD{string currentfile exch readstring pop}executeonly def\n"
        "/ND{noaccess def}executeonly def\n"
        "/NP{noaccess put}executeonly def\n"
        "/lenIV 4 def\n"
        "/Subrs 0 array\n"
        "ND\n"
        f"2 index /CharStrings {len(GLYPHS)} dict dup begin\n"
    ).encode("ascii")
    entries = bytearray()
    for name, width in GLYPHS:
        cs = encrypt(charstring(width), CHARSTRING_KEY, bytes([0, 0, 0, 0]))
        entries += f"/{name} {len(cs)} RD ".encode("ascii") + cs + b" ND\n"
    tail = (
        b"end\n"
        b"end\n"
        b"readonly put\n"
        b"noaccess put\n"
        b"dup /FontName get exch definefont pop\n"
        b"mark currentfile closefile\n"
    )
    return head + bytes(entries) + tail


def build_trailer() -> bytes:
    zeros = ("0" * 64 + "\n") * 8
    return (zeros + "cleartomark\n").encode("ascii")


def build_pfb() -> bytes:
    clear = build_clear()
    # Private section: 4 random-looking prefix bytes are part of the plaintext
    # block; the fixed prefix keeps the fixture byte-for-byte reproducible.
    private_plain = build_private()
    binary = encrypt(private_plain, EEXEC_KEY, bytes([0x12, 0x34, 0x56, 0x78]))
    trailer = build_trailer()

    def segment(kind: int, payload: bytes) -> bytes:
        return bytes([0x80, kind]) + struct.pack("<I", len(payload)) + payload

    return (
        segment(1, clear)
        + segment(2, binary)
        + segment(1, trailer)
        + bytes([0x80, 3])
    )


def main() -> None:
    here = os.path.dirname(os.path.abspath(__file__))
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.join(here, "tptest.pfb")
    with open(out, "wb") as f:
        f.write(build_pfb())
    print(f"wrote {out}")


if __name__ == "__main__":
    main()
