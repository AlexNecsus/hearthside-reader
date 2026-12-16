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
NEW="$ROOT/src-tauri/pdfium.new"
OLD="$ROOT/src-tauri/pdfium.old"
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
LIB_NAME="$(basename "$LIB_SRC")"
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

# Install transactionally. The complete new tree is assembled beside the
# destination, then swapped in by renaming:
#   1. refuse to touch an install whose library is in use (a running app);
#   2. stage everything in src-tauri/pdfium.new/;
#   3. rename pdfium -> pdfium.old, then pdfium.new -> pdfium;
#   4. roll the old tree back on any failure;
#   5. delete pdfium.old only after the swap has succeeded.
# A crash between the two renames leaves pdfium.old and no pdfium; the next
# run restores it before doing anything else.

if [ ! -d "$DEST" ] && [ -d "$OLD" ]; then
  echo "Restoring the previous install left at $OLD by an interrupted run..."
  if ! mv "$OLD" "$DEST"; then
    echo "could not restore $OLD to $DEST; fix or remove it and re-run" >&2
    exit 1
  fi
fi

if [ -f "$DEST/$LIB_NAME" ]; then
  # Open the library read-write without truncating it. On Windows a loaded
  # DLL cannot be opened for writing, so this aborts before anything in
  # src-tauri/ changes while the app is running.
  if ! ( : <> "$DEST/$LIB_NAME" ) 2>/dev/null; then
    echo "$DEST/$LIB_NAME is in use (is Hearthside Reader running?) or read-only." >&2
    echo "Nothing was changed." >&2
    exit 1
  fi
fi

# A leftover pdfium.old (swap succeeded, cleanup failed) or a half-copied
# pdfium.new must not block the swap.
if [ -d "$OLD" ]; then
  if ! rm -rf "$OLD"; then
    echo "could not remove the stale $OLD; nothing was changed" >&2
    exit 1
  fi
fi
rm -rf "$NEW"
mkdir -p "$NEW"
if ! cp -R "$STAGE"/. "$NEW"/; then
  rm -rf "$NEW"
  echo "Could not assemble $NEW; nothing was changed." >&2
  exit 1
fi

HAD_INSTALL=0
if [ -d "$DEST" ]; then
  HAD_INSTALL=1
  if ! mv "$DEST" "$OLD"; then
    rm -rf "$NEW"
    echo "Could not move the existing install aside; nothing was changed." >&2
    exit 1
  fi
fi

if ! mv "$NEW" "$DEST"; then
  rm -rf "$NEW"
  if [ "$HAD_INSTALL" -eq 1 ]; then
    if ! mv "$OLD" "$DEST"; then
      echo "Install failed and the rollback failed: the previous install is at" >&2
      echo "$OLD; move it back to $DEST by hand." >&2
      exit 1
    fi
  fi
  echo "Install failed; the previous install was restored." >&2
  exit 1
fi

if [ -d "$OLD" ] && ! rm -rf "$OLD"; then
  echo "The new install is in place, but the old one could not be removed:" >&2
  echo "  $OLD" >&2
  echo "Remove it by hand (a file in it may still be open)." >&2
  exit 1
fi

echo "Installed to $DEST:"
ls -la "$DEST"
echo "Bundled library licenses in $DEST/licenses:"
ls -la "$DEST/licenses"
