# Security policy

## Supported versions

Only the latest release receives security fixes while the project is pre-1.0.

## Reporting a vulnerability

Please report security issues privately through GitHub's advisory form:
<https://github.com/TPT-Solutions/tpt-pdf/security/advisories/new>.

Do not open a public issue for a vulnerability. Include the crate and version,
a description of the impact, and a minimal PDF or code path that reproduces it
if you can. We aim to acknowledge reports within 5 working days.

## Scope and known limits

- The parsers are designed to reject malformed input without panicking. Fuzz
  targets for the xref loader and content-stream parser are in `fuzz/`. A panic
  or unbounded memory use on untrusted input is a bug; report it.
- Redaction (`tpt-pdf redact`, `tpt-pdf-core::redact`) draws an opaque overlay.
  The text under it remains in the content stream. Do not rely on it to remove
  sensitive content until content-level removal is implemented.
- Digital signatures produced with a self-signed certificate prove integrity
  of the bytes, not the identity of the signer.
