#!/usr/bin/env bash
#
# Tests for tools/fetch-pdfium.sh.
#
# Offline by default: every case builds a throw-away sandbox repo under
# $TMP (the script is copied to $sandbox/repo/tools/fetch-pdfium.sh, so its
# ROOT/DEST point into the sandbox) and puts a fake `curl` first on PATH.
# The fake curl logs its argv and either copies a fixture archive to the -o
# target or exits 22, depending on the case.
#
# Usage:
#   bash tools/tests/fetch-pdfium.test.sh
#   PDFIUM_ONLINE_TEST=1 bash tools/tests/fetch-pdfium.test.sh
#
set -euo pipefail

TEST_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPT="$(cd "$TEST_DIR/.." && pwd)/fetch-pdfium.sh"

FAILS=0

if [ ! -f "$SCRIPT" ]; then
  printf 'not ok - fetch-pdfium.sh not found at %s\n' "$SCRIPT"
  exit 1
fi

BASE="$(mktemp -d)"
trap 'rm -rf "$BASE"' EXIT

ok() { printf 'ok - %s\n' "$1"; }
not_ok() { FAILS=$((FAILS + 1)); printf 'not ok - %s\n' "$1"; }
skip() { printf 'skip - %s\n' "$1"; }
note() { printf '# %s\n' "$*" >&2; }

# --- helpers ---------------------------------------------------------------

run_case() {
  local name=$1 fn=$2
  if "$fn"; then
    ok "$name"
  else
    not_ok "$name"
  fi
}

# Create $1/repo/tools/fetch-pdfium.sh (copy of the real script) and
# $1/bin/curl (fake curl first on PATH).
new_sandbox() {
  local dir=$1
  mkdir -p "$dir/repo/tools" "$dir/bin"
  cp "$SCRIPT" "$dir/repo/tools/fetch-pdfium.sh"
  chmod +x "$dir/repo/tools/fetch-pdfium.sh"
  cat > "$dir/bin/curl" <<'FAKE_CURL'
#!/usr/bin/env bash
# Fake curl used by fetch-pdfium.test.sh. Behaviour is driven by env vars:
#   FAKE_CURL_LOG      file that receives one argv element per line
#   FAKE_CURL_MODE     "copy" (copy FAKE_CURL_FIXTURE to -o target) or "error" (exit 22)
#   FAKE_CURL_FIXTURE  archive to copy in "copy" mode
set -u
log="${FAKE_CURL_LOG:-}"
if [ -n "$log" ]; then
  for arg in "$@"; do
    printf '%s\n' "$arg" >> "$log"
  done
  printf '%s\n' '---' >> "$log"
fi
out=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "-o" ]; then
    out="$arg"
  fi
  prev="$arg"
done
case "${FAKE_CURL_MODE:-error}" in
  copy)
    if [ -z "$out" ] || [ -z "${FAKE_CURL_FIXTURE:-}" ]; then
      printf 'fake curl: missing -o target or fixture\n' >&2
      exit 2
    fi
    cp "$FAKE_CURL_FIXTURE" "$out"
    exit 0
    ;;
  error)
    exit 22
    ;;
  *)
    printf 'fake curl: unknown mode %s\n' "${FAKE_CURL_MODE:-}" >&2
    exit 2
    ;;
esac
FAKE_CURL
  chmod +x "$dir/bin/curl"
}

# Archive with the layout fetch-pdfium.sh expects (win-x64 flavour), but with
# content that cannot match the pinned digest. The root LICENSE stands for the
# pdfium-binaries packaging license; licenses/ holds PDFium's own license and
# the licenses of the libraries compiled into the DLL.
make_fixture() {
  local dir=$1
  mkdir -p "$dir/fixture/bin" "$dir/fixture/licenses"
  printf 'not a real dll\n' > "$dir/fixture/bin/pdfium.dll"
  printf 'fake wrapper license (MIT)\n' > "$dir/fixture/LICENSE"
  printf 'BUILD=0\n' > "$dir/fixture/VERSION"
  printf 'fake pdfium license text\n' > "$dir/fixture/licenses/pdfium.txt"
  printf 'fake freetype license text\n' > "$dir/fixture/licenses/freetype.txt"
  printf 'fake icu license text\n' > "$dir/fixture/licenses/icu.txt"
  printf 'fake zlib license text\n' > "$dir/fixture/licenses/zlib.txt"
  tar -czf "$dir/fixture.tgz" -C "$dir/fixture" bin LICENSE VERSION licenses
}

# Same archive, but without licenses/pdfium.txt (the real PDFium license).
make_fixture_missing_pdfium_license() {
  local dir=$1
  make_fixture "$dir" || return 1
  rm "$dir/fixture/licenses/pdfium.txt"
  rm -f "$dir/fixture.tgz"
  tar -czf "$dir/fixture.tgz" -C "$dir/fixture" bin LICENSE VERSION licenses
}

script_tag() {
  local content re='TAG="([^"]+)"'
  content="$(< "$SCRIPT")"
  if [[ "$content" =~ $re ]]; then
    printf '%s' "${BASH_REMATCH[1]}"
    return 0
  fi
  return 1
}

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

# Point the sandbox copy's pinned win-x64 digest at $dir/fixture.tgz, so the
# success-path cases can install a fixture archive without switching off the
# hash check (the real script must keep it enabled).
patch_sha_for_fixture() {
  local dir=$1 digest
  digest="$(sha256_of "$dir/fixture.tgz")" || return 1
  sed -i \
    "s|^  win-x64)     SHA256=\"[0-9a-f]*\"|  win-x64)     SHA256=\"$digest\"|" \
    "$dir/repo/tools/fetch-pdfium.sh"
  if ! grep -q "$digest" "$dir/repo/tools/fetch-pdfium.sh"; then
    note "could not patch the fixture digest into the sandbox script"
    return 1
  fi
}

# An existing install whose contents are easy to tell apart from a fresh
# one, used by the swap/rollback cases.
make_existing_install() {
  local dir=$1 dest="$1/repo/src-tauri/pdfium"
  mkdir -p "$dest/licenses"
  printf 'old dll\n' > "$dest/pdfium.dll"
  printf 'MAJOR=0\nMINOR=0\nBUILD=1\nPATCH=0\n' > "$dest/VERSION.txt"
  printf 'old pdfium license\n' > "$dest/LICENSE.pdfium"
  printf 'old wrapper license\n' > "$dest/LICENSE.pdfium-binaries"
  printf 'old freetype license\n' > "$dest/licenses/freetype.txt"
  printf 'old-only license\n' > "$dest/licenses/old-only.txt"
}

assert_existing_install_intact() {
  local dir=$1 dest="$1/repo/src-tauri/pdfium"
  if [ ! -f "$dest/pdfium.dll" ] || [ "$(< "$dest/pdfium.dll")" != "old dll" ]; then
    note "the existing pdfium.dll was not preserved"
    return 1
  fi
  if [ ! -f "$dest/VERSION.txt" ] || [ "$(< "$dest/VERSION.txt")" != "$(printf 'MAJOR=0\nMINOR=0\nBUILD=1\nPATCH=0')" ]; then
    note "the existing VERSION.txt was not preserved"
    return 1
  fi
  local f
  for f in LICENSE.pdfium LICENSE.pdfium-binaries licenses/freetype.txt licenses/old-only.txt; do
    if [ ! -f "$dest/$f" ]; then
      note "$f from the existing install is missing"
      return 1
    fi
  done
  if [ "$(< "$dest/LICENSE.pdfium")" != "old pdfium license" ] ||
     [ "$(< "$dest/licenses/freetype.txt")" != "old freetype license" ] ||
     [ "$(< "$dest/licenses/old-only.txt")" != "old-only license" ]; then
    note "an existing license file was modified"
    return 1
  fi
  if [ -e "$dir/repo/src-tauri/pdfium.new" ]; then
    note "pdfium.new was left behind"
    return 1
  fi
  if [ -e "$dir/repo/src-tauri/pdfium.old" ]; then
    note "pdfium.old was left behind"
    return 1
  fi
  return 0
}

# Put a fake `mv` first on PATH that fails for exactly the given two
# arguments and delegates everything else to the real mv (so the rollback
# path is exercised too).
add_failing_mv() {
  local dir=$1 src=$2 dest=$3 real
  real="$(command -v mv)" || return 1
  cat > "$dir/bin/mv" <<FAKE_MV
#!/usr/bin/env bash
if [ "\$#" -eq 2 ] && [ "\$1" = "$src" ] && [ "\$2" = "$dest" ]; then
  printf 'fake mv: injected failure moving %s\n' "\$1" >&2
  exit 1
fi
exec "$real" "\$@"
FAKE_MV
  chmod +x "$dir/bin/mv"
}

# Globals filled by run_script.
RUN_OUT=""
RUN_RC=0
FAKE_MODE=error
FAKE_FIXTURE=""

run_script() {
  local dir=$1
  shift
  local rc=0
  : > "$dir/curl.log"
  RUN_OUT="$(cd "$dir/repo" && \
    PATH="$dir/bin:$PATH" \
    FAKE_CURL_LOG="$dir/curl.log" \
    FAKE_CURL_MODE="$FAKE_MODE" \
    FAKE_CURL_FIXTURE="$FAKE_FIXTURE" \
    bash tools/fetch-pdfium.sh "$@" 2>&1)" || rc=$?
  RUN_RC=$rc
}

# Does $log contain $want as a full line?
log_has_line() {
  local log=$1 want=$2 line
  if [ ! -f "$log" ]; then
    return 1
  fi
  while IFS= read -r line || [ -n "$line" ]; do
    if [ "$line" = "$want" ]; then
      return 0
    fi
  done < "$log"
  return 1
}

# Do the given arguments appear consecutively (one per line) in $log?
log_has_seq() {
  local log=$1
  shift
  local -a have=()
  local -a want=()
  want=("$@")
  local w=${#want[@]}
  local line i j n
  if [ "$w" -eq 0 ]; then
    return 0
  fi
  if [ ! -f "$log" ]; then
    return 1
  fi
  while IFS= read -r line || [ -n "$line" ]; do
    have+=("$line")
  done < "$log"
  n=${#have[@]}
  for ((i = 0; i + w <= n; i++)); do
    for ((j = 0; j < w; j++)); do
      if [ "${have[i + j]}" != "${want[j]}" ]; then
        continue 2
      fi
    done
    return 0
  done
  return 1
}

# --- cases -----------------------------------------------------------------

case_tampered_archive() {
  local dir="$BASE/case1"
  new_sandbox "$dir"
  make_fixture "$dir" || { note "could not build fixture"; return 1; }
  FAKE_MODE=copy
  FAKE_FIXTURE="$dir/fixture.tgz"
  run_script "$dir" win-x64

  if [ "$RUN_RC" -eq 0 ]; then
    note "expected non-zero exit for a bad hash, got 0"
    return 1
  fi
  case "$RUN_OUT" in
    *"SHA-256 mismatch"*) ;;
    *)
      note "output did not mention the SHA-256 mismatch"
      printf '%s\n' "$RUN_OUT" >&2
      return 1
      ;;
  esac
  if [ -e "$dir/repo/src-tauri/pdfium" ]; then
    note "src-tauri/pdfium was created even though the hash did not match"
    return 1
  fi
  return 0
}

case_unknown_platform() {
  local dir="$BASE/case2"
  new_sandbox "$dir"
  FAKE_MODE=error
  FAKE_FIXTURE=""
  run_script "$dir" no-such-platform

  if [ "$RUN_RC" -eq 0 ]; then
    note "expected non-zero exit for an unknown platform, got 0"
    return 1
  fi
  if [ -s "$dir/curl.log" ]; then
    note "fake curl was invoked despite the unsupported platform"
    return 1
  fi
  if [ -e "$dir/repo/src-tauri" ]; then
    note "something was installed for an unsupported platform"
    return 1
  fi
  return 0
}

case_http_failure() {
  local dir="$BASE/case3"
  new_sandbox "$dir"
  FAKE_MODE=error
  FAKE_FIXTURE=""
  run_script "$dir" win-x64

  if [ "$RUN_RC" -eq 0 ]; then
    note "expected non-zero exit when curl fails, got 0"
    return 1
  fi
  if [ ! -s "$dir/curl.log" ]; then
    note "fake curl was never invoked"
    return 1
  fi
  if [ -e "$dir/repo/src-tauri" ]; then
    note "something was installed after an HTTP failure"
    return 1
  fi
  return 0
}

case_hardened_invocation() {
  local dir="$BASE/case4" tag url
  new_sandbox "$dir"
  make_fixture "$dir" || { note "could not build fixture"; return 1; }
  tag="$(script_tag)" || { note "could not parse TAG from $SCRIPT"; return 1; }
  url="https://github.com/bblanchon/pdfium-binaries/releases/download/$tag/pdfium-win-x64.tgz"
  FAKE_MODE=copy
  FAKE_FIXTURE="$dir/fixture.tgz"
  run_script "$dir" win-x64

  if ! log_has_line "$dir/curl.log" "--fail"; then
    note "curl invocation lacks --fail"
    cat "$dir/curl.log" >&2
    return 1
  fi
  if ! log_has_seq "$dir/curl.log" --proto '=https'; then
    note "curl invocation lacks --proto =https"
    cat "$dir/curl.log" >&2
    return 1
  fi
  if ! log_has_seq "$dir/curl.log" --proto-redir '=https'; then
    note "curl invocation lacks --proto-redir =https"
    cat "$dir/curl.log" >&2
    return 1
  fi
  if ! log_has_line "$dir/curl.log" "--tlsv1.2"; then
    note "curl invocation lacks --tlsv1.2"
    cat "$dir/curl.log" >&2
    return 1
  fi
  if ! log_has_line "$dir/curl.log" "$url"; then
    note "curl invocation does not use the pinned release URL $url"
    cat "$dir/curl.log" >&2
    return 1
  fi
  return 0
}

case_installs_licenses() {
  local dir="$BASE/case5" dest f
  new_sandbox "$dir"
  make_fixture "$dir" || { note "could not build fixture"; return 1; }
  FAKE_MODE=copy
  FAKE_FIXTURE="$dir/fixture.tgz"
  patch_sha_for_fixture "$dir" || return 1
  run_script "$dir" win-x64
  if [ "$RUN_RC" -ne 0 ]; then
    note "install failed with exit $RUN_RC"
    printf '%s\n' "$RUN_OUT" >&2
    return 1
  fi

  dest="$dir/repo/src-tauri/pdfium"
  for f in pdfium.dll VERSION.txt LICENSE.pdfium LICENSE.pdfium-binaries; do
    if [ ! -f "$dest/$f" ]; then
      note "$f was not installed"
      return 1
    fi
  done
  # LICENSE.pdfium must be PDFium's own license (from licenses/), while the
  # archive's root LICENSE is the packaging wrapper's, kept separately.
  if ! cmp -s "$dest/LICENSE.pdfium" "$dir/fixture/licenses/pdfium.txt"; then
    note "LICENSE.pdfium is not licenses/pdfium.txt from the archive"
    return 1
  fi
  if ! cmp -s "$dest/LICENSE.pdfium-binaries" "$dir/fixture/LICENSE"; then
    note "LICENSE.pdfium-binaries is not the archive's root LICENSE"
    return 1
  fi
  for f in pdfium.txt freetype.txt icu.txt zlib.txt; do
    if [ ! -f "$dest/licenses/$f" ]; then
      note "licenses/$f was not installed"
      return 1
    fi
    if ! cmp -s "$dest/licenses/$f" "$dir/fixture/licenses/$f"; then
      note "licenses/$f does not match the archive's copy"
      return 1
    fi
  done
  return 0
}

case_missing_pdfium_license() {
  local dir="$BASE/case6"
  new_sandbox "$dir"
  make_fixture_missing_pdfium_license "$dir" || { note "could not build fixture"; return 1; }
  FAKE_MODE=copy
  FAKE_FIXTURE="$dir/fixture.tgz"
  patch_sha_for_fixture "$dir" || return 1
  run_script "$dir" win-x64

  if [ "$RUN_RC" -eq 0 ]; then
    note "expected non-zero exit without licenses/pdfium.txt, got 0"
    return 1
  fi
  case "$RUN_OUT" in
    *"licenses/pdfium.txt"*) ;;
    *)
      note "output did not mention the missing licenses/pdfium.txt"
      printf '%s\n' "$RUN_OUT" >&2
      return 1
      ;;
  esac
  if [ -e "$dir/repo/src-tauri/pdfium" ]; then
    note "a partial src-tauri/pdfium was left behind after the failure"
    return 1
  fi
  return 0
}

case_swap_first_rename_failure() {
  local dir="$BASE/case7"
  new_sandbox "$dir"
  make_fixture "$dir" || { note "could not build fixture"; return 1; }
  patch_sha_for_fixture "$dir" || return 1
  make_existing_install "$dir"
  # Fail the first swap step: pdfium -> pdfium.old.
  add_failing_mv "$dir" \
    "$dir/repo/src-tauri/pdfium" "$dir/repo/src-tauri/pdfium.old" || return 1
  FAKE_MODE=copy
  FAKE_FIXTURE="$dir/fixture.tgz"
  run_script "$dir" win-x64

  if [ "$RUN_RC" -eq 0 ]; then
    note "expected non-zero exit when moving pdfium aside fails"
    return 1
  fi
  assert_existing_install_intact "$dir" || return 1
  return 0
}

case_swap_second_rename_failure_rolls_back() {
  local dir="$BASE/case8"
  new_sandbox "$dir"
  make_fixture "$dir" || { note "could not build fixture"; return 1; }
  patch_sha_for_fixture "$dir" || return 1
  make_existing_install "$dir"
  # Fail the second swap step: pdfium.new -> pdfium. The rollback
  # (pdfium.old -> pdfium) uses different arguments and must still work.
  add_failing_mv "$dir" \
    "$dir/repo/src-tauri/pdfium.new" "$dir/repo/src-tauri/pdfium" || return 1
  FAKE_MODE=copy
  FAKE_FIXTURE="$dir/fixture.tgz"
  run_script "$dir" win-x64

  if [ "$RUN_RC" -eq 0 ]; then
    note "expected non-zero exit when moving pdfium.new into place fails"
    return 1
  fi
  case "$RUN_OUT" in
    *"previous install was restored"*) ;;
    *)
      note "output did not report the rollback"
      printf '%s\n' "$RUN_OUT" >&2
      return 1
      ;;
  esac
  assert_existing_install_intact "$dir" || return 1
  return 0
}

case_unwritable_dll_aborts() {
  local dir="$BASE/case9" dest
  new_sandbox "$dir"
  make_fixture "$dir" || { note "could not build fixture"; return 1; }
  patch_sha_for_fixture "$dir" || return 1
  make_existing_install "$dir"
  dest="$dir/repo/src-tauri/pdfium"
  # Stand-in for a loaded DLL: the install's library cannot be opened for
  # writing, so the script must refuse before it changes anything.
  chmod a-w "$dest/pdfium.dll"
  FAKE_MODE=copy
  FAKE_FIXTURE="$dir/fixture.tgz"
  run_script "$dir" win-x64
  chmod u+w "$dest/pdfium.dll"

  if [ "$RUN_RC" -eq 0 ]; then
    note "expected non-zero exit for an unwritable DLL"
    return 1
  fi
  case "$RUN_OUT" in
    *"Nothing was changed"*) ;;
    *)
      note "output did not say that nothing was changed"
      printf '%s\n' "$RUN_OUT" >&2
      return 1
      ;;
  esac
  assert_existing_install_intact "$dir" || return 1
  return 0
}

case_online() {
  local dir="$BASE/online" tag build version
  new_sandbox "$dir"
  tag="$(script_tag)" || { note "could not parse TAG from $SCRIPT"; return 1; }
  build="${tag##*/}"

  local rc=0 out
  out="$(cd "$dir/repo" && bash tools/fetch-pdfium.sh 2>&1)" || rc=$?
  if [ "$rc" -ne 0 ]; then
    note "online fetch failed with exit $rc"
    printf '%s\n' "$out" >&2
    return 1
  fi
  if [ ! -f "$dir/repo/src-tauri/pdfium/pdfium.dll" ]; then
    note "pdfium.dll was not installed"
    return 1
  fi
  if [ ! -f "$dir/repo/src-tauri/pdfium/VERSION.txt" ]; then
    note "VERSION.txt was not installed"
    return 1
  fi
  version="$(< "$dir/repo/src-tauri/pdfium/VERSION.txt")"
  case "$version" in
    *"$build"*) ;;
    *)
      note "VERSION.txt does not contain the build number $build: $version"
      return 1
      ;;
  esac

  local pdfium_dir="$dir/repo/src-tauri/pdfium" f
  for f in pdfium.txt freetype.txt icu.txt harfbuzz.txt libpng.txt zlib.txt; do
    if [ ! -f "$pdfium_dir/licenses/$f" ]; then
      note "real archive did not install licenses/$f"
      return 1
    fi
  done
  if [ ! -f "$pdfium_dir/LICENSE.pdfium-binaries" ]; then
    note "LICENSE.pdfium-binaries was not installed"
    return 1
  fi
  if ! grep -q "PDFium" "$pdfium_dir/LICENSE.pdfium"; then
    note "LICENSE.pdfium is not PDFium's own license"
    return 1
  fi
  if grep -q "Benoit Blanchon" "$pdfium_dir/LICENSE.pdfium"; then
    note "LICENSE.pdfium still contains the pdfium-binaries wrapper license"
    return 1
  fi
  if ! grep -q "Benoit Blanchon" "$pdfium_dir/LICENSE.pdfium-binaries"; then
    note "LICENSE.pdfium-binaries is not the pdfium-binaries wrapper license"
    return 1
  fi
  return 0
}

# --- run -------------------------------------------------------------------

run_case "tampered archive: hash mismatch aborts before install" case_tampered_archive
run_case "unknown platform: rejected before any download or install" case_unknown_platform
run_case "HTTP failure: non-zero exit, nothing installed" case_http_failure
run_case "hardened curl flags and pinned release URL" case_hardened_invocation
run_case "install: PDFium and bundled-library licenses are installed" case_installs_licenses
run_case "missing licenses/pdfium.txt: aborts, no partial install" case_missing_pdfium_license
run_case "swap failure (pdfium -> pdfium.old): old install intact" case_swap_first_rename_failure
run_case "swap failure (pdfium.new -> pdfium): rolled back" case_swap_second_rename_failure_rolls_back
run_case "unwritable DLL: aborts before changing anything" case_unwritable_dll_aborts

if [ "${PDFIUM_ONLINE_TEST:-0}" = "1" ]; then
  run_case "online: real download installs pdfium with matching VERSION" case_online
else
  skip "online download (set PDFIUM_ONLINE_TEST=1 to enable)"
fi

if [ "$FAILS" -ne 0 ]; then
  printf '# %d case(s) failed\n' "$FAILS" >&2
  exit 1
fi
exit 0
