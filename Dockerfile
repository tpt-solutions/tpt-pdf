# Multi-stage image for the tpt-pdf CLI (`tpt-pdf`) and the MCP server
# (`tpt-pdf-mcp`, built from crates/tpt-pdf-viewer/src/bin/mcp.rs).
#
#   docker build -t tpt-pdf .
#   docker run --rm -v "$PWD:/data" tpt-pdf info /data/input.pdf
#   docker run --rm -i -v "$PWD:/data" --entrypoint tpt-pdf-mcp tpt-pdf
#
# Not built in CI yet; the Dockerfile was written without a running Docker
# daemon, so treat the first build as the verification.

# The MSRV (workspace rust-version) is 1.92.
FROM rust:1.92-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release -p tpt-pdf-cli --bin tpt-pdf \
 && cargo build --release -p tpt-pdf-viewer --bin tpt-pdf-mcp

FROM debian:bookworm-slim AS runtime
# tesseract-ocr is used by the CLI and MCP OCR paths (the `ocr` feature shells
# out to the `tesseract` binary). Remove it to shrink the image if OCR is not needed.
RUN apt-get update \
 && apt-get install -y --no-install-recommends tesseract-ocr ca-certificates \
 && rm -rf /var/lib/apt/lists/*
RUN useradd --system --uid 10001 --home-dir /data tpt
COPY --from=build /src/target/release/tpt-pdf /usr/local/bin/tpt-pdf
COPY --from=build /src/target/release/tpt-pdf-mcp /usr/local/bin/tpt-pdf-mcp
USER tpt
WORKDIR /data
ENTRYPOINT ["tpt-pdf"]
CMD ["--help"]
