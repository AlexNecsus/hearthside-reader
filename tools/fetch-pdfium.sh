#!/usr/bin/env bash
# Fetches a prebuilt PDFium library (BSD-3-Clause, from bblanchon/pdfium-binaries)
# into src-tauri/pdfium/, together with the licenses of PDFium and every library
# compiled into it (licenses/). The packaging wrapper's own MIT license is kept
# as LICENSE.pdfium-binaries. Re-run after bumping the version below.
#
# Usage: tools/fetch-pdfium.sh [platform]
#   platform: bblanchon platform name, default win-x64 (e.g. mac-arm64, linux-x64)
#
# The archive's SHA-256 is checked against the digest pinned below BEFORE it is
# extracted. This DLL parses untrusted PDFs inside the app process, so a
# swapped archive must never reach src-tauri/pdfium/.
set -euo pipefail

PLATFORM="${1:-win-x64}"
# Pinned release tag. Check https://github.com/bblanchon/pdfium-binaries/releases
# monthly (see docs/research.md risk R7).
TAG="chromium/8206"

# SHA-256 of each platform archive for $TAG. When bumping TAG, refresh these
# from the release's asset digests, e.g.:
#   gh api repos/bblanchon/pdfium-binaries/releases/tags/<tag> \
#     --jq '.assets[] | "\(.name) \(.digest)"'
case "$PLATFORM" in
  win-x64)     SHA256="6b24b1d1247e2471ef90042546ec8500bffc3d6948b03c367bc148e87dd45489" ;;
  win-x86)     SHA256="0ce22c01f1553bd20c0bf45035098f1055f0f9f2dbe6bf9d21812e4237c4e23a" ;;
  win-arm64)   SHA256="3cc5480ae11832940b54d974b7f1030fb42503361ae8d9ffd235673d3c6cf93d" ;;
  mac-arm64)   SHA256="ff8b91a67548f723170700a4b6ca68d4facf40c12996b503f33b7a8b440fbc45" ;;
  mac-x64)     SHA256="db2e919b147fb3135ee7a8c4ee6266facf0639c29c15f4b057b13d57a0101122" ;;
  mac-univ)    SHA256="e10ba3e47c70dbd9d16f087d132568d543d3bc8bf243136e66aa853323318bbf" ;;
  linux-x64)   SHA256="d9a0530e58ba813240eb699ad47c1c699e4dd6f967941b4a76ca1e9e61f38d89" ;;
  linux-arm64) SHA256="f45c3e58b3d1a478533ac19fd8a508e19c6bb847a98de6b320c0e51b14628971" ;;
  *)
    echo "No pinned SHA-256 for platform '$PLATFORM' at $TAG; add it to $0." >&2
    exit 1
    ;;
esac

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEST="$ROOT/src-tauri/pdfium"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "Fetching pdfium-binaries $TAG ($PLATFORM)..."
# --fail: an HTTP error must not leave an HTML page posing as the archive.
# --proto: refuse any redirect off HTTPS.
curl --fail --silent --show-error --location \
  --proto '=https' --proto-redir '=https' --tlsv1.2 --retry 3 \
  -o "$TMP/pdfium.tgz" \
  "https://github.com/bblanchon/pdfium-binaries/releases/download/$TAG/pdfium-$PLATFORM.tgz"

ACTUAL="$(sha256_of "$TMP/pdfium.tgz")"
if [ "$ACTUAL" != "$SHA256" ]; then
  echo "SHA-256 mismatch for pdfium-$PLATFORM.tgz ($TAG):" >&2
  echo "  expected $SHA256" >&2
  echo "  actual   $ACTUAL" >&2
  echo "Nothing was installed." >&2
  exit 1
fi
echo "SHA-256 verified: $ACTUAL"

tar -xzf "$TMP/pdfium.tgz" -C "$TMP"

# The archive's root LICENSE is the license of the bblanchon/pdfium-binaries
# *packaging* (MIT), not PDFium's. PDFium's own BSD-3-Clause license, plus the
# licenses of every library compiled into the DLL, live in licenses/. The app
# ships these to the user, so a missing license is a hard failure — and the
# whole install is assembled in $TMP first, so a failure here never leaves a
# partial (or wrongly-labelled) src-tauri/pdfium/ behind.
STAGE="$TMP/install"
LIB_SRC=""
for candidate in bin/pdfium.dll lib/libpdfium.dylib lib/libpdfium.so; do
  if [ -f "$TMP/$candidate" ]; then
    LIB_SRC="$TMP/$candidate"
    break
  fi
done
if [ -z "$LIB_SRC" ]; then
  echo "archive has no PDFium library (looked for bin/pdfium.dll, lib/libpdfium.dylib, lib/libpdfium.so)" >&2
  echo "Nothing was installed." >&2
  exit 1
fi
if [ ! -f "$TMP/LICENSE" ] || [ ! -f "$TMP/VERSION" ]; then
  echo "archive is missing its LICENSE or VERSION file" >&2
  echo "Nothing was installed." >&2
  exit 1
fi
if [ ! -f "$TMP/licenses/pdfium.txt" ]; then
  echo "archive has no licenses/pdfium.txt (PDFium's own license)" >&2
  echo "Nothing was installed." >&2
  exit 1
fi

mkdir -p "$STAGE/licenses"
cp "$LIB_SRC" "$STAGE/"
cp "$TMP/LICENSE" "$STAGE/LICENSE.pdfium-binaries"
cp "$TMP/licenses/pdfium.txt" "$STAGE/LICENSE.pdfium"
cat "$TMP/VERSION" > "$STAGE/VERSION.txt"
cp "$TMP"/licenses/* "$STAGE/licenses/"

mkdir -p "$DEST"
rm -rf "$DEST/licenses"
cp -R "$STAGE"/. "$DEST"/

echo "Installed to $DEST:"
ls -la "$DEST"
echo "Bundled library licenses in $DEST/licenses:"
ls -la "$DEST/licenses"
