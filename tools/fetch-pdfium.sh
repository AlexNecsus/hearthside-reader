#!/usr/bin/env bash
# Fetches a prebuilt PDFium library (BSD-3-Clause, from bblanchon/pdfium-binaries)
# into src-tauri/pdfium/. Re-run after bumping the version below.
#
# Usage: tools/fetch-pdfium.sh [platform]
#   platform: bblanchon platform name, default win-x64 (e.g. mac-arm64, linux-x64)
set -euo pipefail

PLATFORM="${1:-win-x64}"
# Pinned release tag. Check https://github.com/bblanchon/pdfium-binaries/releases
# monthly (see docs/research.md risk R7).
TAG="chromium/8179"

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="$ROOT/src-tauri/pdfium"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "Fetching pdfium-binaries $TAG ($PLATFORM)..."
curl -sL -o "$TMP/pdfium.tgz" \
  "https://github.com/bblanchon/pdfium-binaries/releases/download/$TAG/pdfium-$PLATFORM.tgz"

tar -xzf "$TMP/pdfium.tgz" -C "$TMP"

mkdir -p "$DEST"
cp "$TMP/bin/pdfium.dll" "$DEST/" 2>/dev/null \
  || cp "$TMP/lib/libpdfium.dylib" "$DEST/" 2>/dev/null \
  || cp "$TMP/lib/libpdfium.so" "$DEST/"
cp "$TMP/LICENSE" "$DEST/LICENSE.pdfium"
cat "$TMP/VERSION" > "$DEST/VERSION.txt"

echo "Installed to $DEST:"
ls -la "$DEST"
