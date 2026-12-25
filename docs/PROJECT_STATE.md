# Hearthside Reader — Project State

Single source of truth for where the project stands. Update this file whenever
a milestone completes, a decision changes, or a new constraint is discovered.

Last updated: v1.1.0 — shelf/window polish merged (PR #36): F11
fullscreen, shelf × + undo toast, status line → sticky toast, window cap →
warning; orwrkr review fixes folded in.

---

## 1. Vision (one paragraph)

A cozy pixel-art desktop PDF reader: SumatraPDF's speed and restraint inside a
calm retro reading-room atmosphere. Rust-centered, local-first, no accounts,
no tracking, no gold/amber/warm tones. The document always dominates the
screen; pixel-art details (ribbon bookmarks, segmented progress bars, a rainy
window) are seasoning, never the meal. No XP, streaks, or game systems.

Full rationale: `docs/research.md` (product assessment, reference analysis,
UI direction, stack comparison, feasibility, risk register, MVP spec, roadmap).

## 2. Workflow (how we work)

- Repo: `github.com/AlexNecsus/hearthside-reader` (**private**).
- `main` is always in a working state. All work on `feature/...` / `fix/...`
  branches, landed via **pull requests**.
- Bugs get **GitHub issues**; PRs close them (`Closes #N`).
- Commits explain *why*, not just *what*.
- UI/animation changes are verified with the **Puppeteer screenshot harness**
  (`tools/flip-test`) — no "looks fine to me" without screenshots.

## 3. Status: v1.0.0

### Done
- Research report: all 8 sections, stack decided (see §4).
- Interactive mockup (`mockup/index.html`, self-contained): shelf scene
  (rain, lamp toggle), book view + one-page view, drag page turns, zoom
  (buttons/Ctrl+wheel/fit-width toggle), ribbon bookmarks + drawer,
  text selection + 3-color highlights, dark/light themes, motion settings
  (full/reduced/off), localStorage persistence.
- Visual regression harness: `tools/flip-test` (npm i && node test.js).
- 5 bug-fix/feature PRs merged through the full issue→branch→PR cycle.
- **M0 — Tauri + PDFium skeleton** (PR #14): Tauri v2 scaffold, static
  no-bundler frontend, Rust engine module (`src-tauri/src/engine/`) loading
  PDFium via `pdfium-render` (`sync` feature), IPC commands, theme tokens
  for both themes + bundled pixel font, generated dev book, headless render
  test. Gate passed: real PDF page in dev build.
- **M1 — Reading core**: page-mode navigation (buttons, ←/→/PgUp/PgDn/
  Home/End/Space, scroll wheel with in-page scroll when zoomed past fit),
  zoom 25–400% with visible % + FIT W/FIT P + Ctrl+wheel, 5% scale buckets,
  LRU render cache (256 MB) + ±2 background prefetch, async commands (UI
  thread never blocks), file open dialog + drag-drop, SQLite sidecar at
  `%LOCALAPPDATA%/hearthside/library.db` (content-hash keyed reading
  state + theme setting, write-through per turn), position/zoom/theme
  restored on open. Perf: cold open + first render of generated 300-page
  PDF ≈ 167 ms (budget 500 ms) after `profile.dev.package."*" opt-level
  = 2`.
  Gate passed: user-verified incl. real-PDF open and position restore.
- **M2 — Text layer** (PR #17): PDFium text extraction → geometric line
  grouping (column-gutter splits, word-gap spaces) → invisible DOM overlay
  with per-line scaleX stretch → native selection (drag, double-click,
  copy). Rotation handled by rotating the whole layer (lines stay in
  unrotated space). Scanned-page notice (dismissal remembered per document).
  Encrypted-PDF password prompt (markers `password-required`/`password-wrong`;
  RC4-encrypted fixture via `tools/make-locked-book.mjs`). Gate passed:
  user-verified selection, corpus pages, unlock flow end-to-end.
- **M3 — Highlights & bookmarks** (PR #19): selection popup (teal/sage/rose)
  committing highlights as `[x,y,w,h]` quads in unrotated page points
  (screen rects mapped back through the layer's inverse rotation); highlight
  layer above the text layer with pointer-events only on the quads, click →
  remove chip. Ribbon bookmark toggle with 3-step settle animation honoring
  the new motion setting (FULL/RED/OFF, persisted, OS default), bookmark
  drawer (jump, remove, color cycle, label edit, auto-caption from page
  text). Highlight prev/next navigation deliberately deferred. Gate passed:
  user-verified.
- **M4 — Shelf & polish** (PR #20): app boots to a bookshelf (recents
  from the documents table: pastel spines, vertical pixel titles with `…`
  truncation, glowing progress strips, bookmark-color tabs, "+" tile),
  mockup scene ported 1:1 (window + moon + stepped rain, lamp dims the whole
  scene, caption, desk), floating chamfered auto-hiding footer (2.5 s),
  settings modal (theme/motion), pixel-heart logo doubles as back-to-shelf.
  App-side screenshot harness: `tools/preview-shelf.html` +
  `tools/flip-test/preview.js` / `shot-mockup.js`. Gate: user-verified
  side-by-side against the mockup; zero network verified statically.
- **M5 — Hardening** (PR #21): installer fixed (`bundle.resources`
  map values are full destination file paths — the trailing-slash form
  collided both PDFium files into one `pdfium`; NSIS 5.82 MiB + MSI
  7.95 MiB now build, `pdfium/` verified beside the exe, release exe
  smoke-tested); crash handling (panic hook appends payload/location/
  thread/backtrace to `%LOCALAPPDATA%/hearthside/crash.log`, installed as
  `run()`'s first statement, never panics itself; E2E-verified); perf
  pass (release cold open + first render of 300-page PDF **34 ms**,
  budget 500); accessibility pass (`:focus-visible` outlines incl. the
  clip-path negative-offset workaround and dark `--spine-ink` on teal
  spines, `--ink-dim` raised to WCAG AA in both themes, mockup synced,
  screenshot-verified). Found & fixed a release-only render bug en route:
  brownfield IPC delivers raw bytes as number Arrays and `Blob()`
  stringified them (see §5) — every page silently failed to decode.
- **Shelf/window polish** (branch `feature/shelf-window-polish`, PR #36):
  F11 fullscreen toggle. Shelf books removable via a top-right × (a
  SIBLING of the book button — nested `<button>`s are invalid HTML) with
  an UNDO toast: the delete is one transaction, and the full undo
  payload (document + bookmarks + highlights) stays in the engine's memory:
  it holds the file path, so `restore_document` takes only the id of a
  document this process removed. One UNDO covers several removals in a row. The old bottom-left status line is
  gone — errors/results use a STICKY toast (auto-fade only for info
  nudges like the window-count warning; toast timers reset on re-show;
  sticky toasts dismiss by ×). Five-window hard cap removed (user
  decision): slots scan to 128, window #6+ warns instead of being
  blocked. orwrkr review fixes folded in: e2e tests no longer read the
  deleted `#status`, delete is transactional, undo added, toast
  dismissibility, doc drift.
- **Multi-window identity (cap 5) + real moon phases** (branch
  `feature/multi-windows-moon`, PR pending): named-mutex slots 1–5
  (atomic claim, OS-released on exit/crash; since replaced by per-user
  lock files, see §5), titlebar chip in a palette
  color + OS title "Hearthside Reader #N" (user-approved), cap notice +
  ~3.5 s auto-close on a 6th launch (user-approved). Multi-window was
  actually BROKEN before this — the shared WebView2 UDF crashed the
  second instance (see §5) — fixed with per-slot data dirs. SQLite
  opened with busy_timeout 5000 + WAL for parallel writers. Shelf moon
  tracks the real phase (8-sector quantization off the synodic period,
  sky-colored shadow disc occluding the octagon); all 8 phases
  screenshot-verified, tonight's phase cross-checked externally
  (waning crescent). Live-verified: five concurrent windows boot with
  chips/titles 1–5, the sixth shows the notice and closes itself.
- **M6 — Book view (page-turn animation port)** (branch
  `feature/m6-book-view`, PR #23): two-page spread via the vendored
  StPageFlip fork (`src/vendor/page-flip.js`; its self-injected
  stylesheet extracted to `src/vendor/page-flip.css` because CSP
  style-src 'self' blocks runtime `<style>` injection). Lazy blob-img
  render ±3 around the spread with pruning, +2-per-sheet flips, riffle
  bookmark jumps with adaptive speed, zoom/fit rebuild, 1PG/2PG view
  toggle (persisted), spread ribbon placed on the bookmarked page, and
  the one-page drag-follow slide (outer-28% drag zones; text/highlight
  layers rebuild on finalize). Verified live: spreads render (7/7 lazy
  pages decode), flip animates (mid-flip screenshot), even-left sheet
  semantics +2 per flip, riffle lands correctly, ribbon/bookmark,
  mode persistence. Text layer/selection/highlights in spread are
  stage-2 follow-up (they stay one-page-mode-only for now).
- **Security hardening** (branch `fix/security-hardening`): PDFium pinned
  to chromium/8206 with a per-platform SHA-256 check before extraction
  (`tools/fetch-pdfium.sh`, offline tests in `tools/tests/`); CSP adds
  `object-src 'none'; base-uri 'none'; form-action 'none'` and the missing
  `connect-src ipc: http://ipc.localhost` (see §5); rusqlite 0.41 /
  SQLite 3.54 (RUSTSEC-2026-0459); render size capped (16384 px side,
  50 MP), non-finite scales and sub-point pages rejected; text extraction
  capped at 100k chars/page (`truncated` flag); every `PdfDocument` is
  closed under `PDFIUM_LOCK` (tracked per thread, self-healing). End-to-end
  tests drive the real release build over WebView2 DevTools
  (`tools/e2e/`, `npm run test:e2e`) against a throwaway
  `HEARTHSIDE_DATA_DIR`.
- **Library moved to LocalAppData** (branch `fix/local-app-data`):
  `library.db` and `crash.log` now live in `%LOCALAPPDATA%/hearthside`
  instead of roaming `%APPDATA%`, which on domain machines syncs document
  paths plus bookmark/highlight text to the server. One-time startup
  migration (Windows-only) under a new-directory file lock that waits at
  most 30 s. The cutover uses an exclusive gate: a `CreateFileW` on the
  legacy `library.db` with DELETE access and share mode 0 fails while any
  process — an older build included — has the database open (SQLite does
  not share DELETE), and while the gate is held nobody can open the file.
  Under it the sidecars are renamed, then the main file last through the
  gate handle, so the database can never be reopened without its sidecars.
  There is no rollback: a failed copy keeps the session on the claimed
  family and the next start retries; the copy is an online backup into a
  temp file, published with a no-replace rename. Sessions that keep using
  a legacy location open it read-write without CREATE, so a stale decision
  can never leave an empty database behind; if the fallback file vanished,
  the decision is re-run. A lock still held at the deadline stops startup
  with a native "start it again in a moment" message (or uses a database
  another window published meanwhile). After a publish, nothing named
  `library.db*` in the legacy directory is renamed or deleted; only
  `library.db.claimed*` leftovers are cleaned, and a reappeared legacy
  database is reported, never merged. `crash.log` is claimed by rename
  (`crash.log.migrating`), appended idempotently and only then deleted.
  `HEARTHSIDE_DATA_DIR` still wins and disables migration; outcomes are
  recorded in `migration.log`.
- **Mixed page sizes** (branch `fix/mixed-size-pages`): `DocInfo.pageSizes`
  exposes every page's displayed (post-/Rotate) size, collected on open via
  `FPDF_GetPageSizeByIndexF` — dictionary-only work, no per-page load
  (1200-page open incl. sizes measured at ~39 ms in `tests/perf.rs`; the
  300-page cold-open probe stays ~74 ms against its 500 ms budget). The
  one-page view now sizes `.page-wrap` from the *current* page and computes
  fit width / fit page per page; slide slots are sized to the incoming page
  and centered (uniform documents reduce to the old ±100% slide). Book view
  keeps the flip engine's single reference sheet and draws each bitmap at
  its own point size × zoom inside its half, centered and downscaled only
  when it would overflow — correct but letterboxed. Uniform documents are
  unchanged. `tools/e2e/mixed-sizes.test.mjs` checks bitmap aspect, frame
  and text-layer alignment on every page in both fit modes and both book
  spreads over the real app; it failed on the pre-fix build (page 2 bitmap
  stuck at the first page's 0.77 aspect instead of 1.29).
- **Share the PDF file (Windows)** (branch `fix/share-file`): WebView2's
  built-in "Share" only shared `http://tauri.localhost`. Now the Windows
  Share sheet (`IDataTransferManagerInterop`) gets the PDF itself as a
  read-only StorageFile: reader toolbar icon / Ctrl+Shift+S / native
  context menu "Share PDF…" (built-in share removed at any menu depth)
  share the open book; the shelf has its own Open / Share PDF… menu that
  shares the right-clicked book by library id (`share_recent`). One share
  at a time; `HEARTHSIDE_SHARE_DRY_RUN=1` returns what would be shared
  (used by e2e). Still needs a human look: the real Share sheet.
- **Third-party license compliance** (branch `chore/third-party-licenses`):
  `tools/fetch-pdfium.sh` now installs PDFium's own license
  (`licenses/pdfium.txt` → `LICENSE.pdfium`), the pdfium-binaries wrapper
  license (`LICENSE.pdfium-binaries`) and every `licenses/*` file for the
  libraries compiled into the DLL — all validated and assembled in a temp
  dir before `src-tauri/pdfium/` is touched, so a failed fetch never installs
  a partial or mislabelled set. `tools/gen-third-party-notices.mjs` generates
  the committed `src-tauri/THIRD_PARTY_NOTICES.txt` from `cargo metadata`
  (Windows `x86_64-pc-windows-msvc`, normal non-build/non-dev/non-proc-macro
  closure) plus the PDFium, StPageFlip, Press Start 2P and SQLite notices,
  grouping crates that share identical license texts; `--check` fails when
  the file is stale and runs from `cargo test`. The notices and
  `pdfium/licenses/*` are bundled by `tauri.conf.json`, and Settings →
  Third-party licenses opens a scrollable read-only view IPC-fed by
  `get_third_party_notices` (bundled resource, source-tree fallback in dev).
  The vendored StPageFlip copies gained `LICENSE.StPageFlip` and upstream
  attribution/modification headers. E2E: `tools/e2e/licenses.test.mjs`.
- **Release polish & repo hygiene** (branch `chore/repo-hygiene`): sample
  book bundled as an app resource and resolved through the Tauri resource
  dir at runtime — release builds no longer open the build machine's source
  path — with an e2e test that opens it from an empty shelf; settings modal
  reads its version via `app.getVersion()` (no hardcoded string) and the
  lockfile root matches `package.json`; installer metadata (publisher,
  copyright, category, short description, homepage) set for the bundles;
  README status/prerequisites/sample-book wording refreshed (MSVC, Git Bash
  tools, `&`-path and MSI troubleshooting); mockup text no longer claims a
  CDN-loaded flip engine; `.gitignore` covers editor state, `.env` and PDBs.

### Next step
**v1.0.0 shipped.** Remaining verification: clean install on a fresh
Windows VM from the bundles; dogfood one full book.
Then: Phase 2 re-evaluation (see `docs/research.md` §8).

## 4. Locked decisions

| Area | Decision | Why |
|---|---|---|
| App architecture | **Tauri v2 + Rust core** | Webview solves text-selection overlay; all heavy work (PDFium, cache, SQLite) in Rust |
| PDF engine | **PDFium via `pdfium-render`** + bblanchon prebuilt binaries | BSD license, Chrome-grade rendering; MuPDF ruled out (AGPL), hayro too young |
| Storage | **SQLite sidecar** (rusqlite), docs keyed by content hash | PDFs never modified; renames don't lose data |
| Page turning — book view | **Vendored MIT StPageFlip fork** (`src/vendor/page-flip.js`, its self-injected stylesheet extracted to `src/vendor/page-flip.css` for CSP), landscape spread, host pinned to 2 page widths | Physically anchored flips both directions; fork adds deterministic `singlePage` + O(1) clearing |
| Page turning — one-page view | **Custom drag-follow slide** (~100 lines) + stack-edge anchor | A lone centered page has no coherent curl physics (verified by testing stock + forked portrait modes) |
| Dictionary | **Postponed** (Phase 2/3), selection architecture kept dictionary-ready | Offline DBs verified feasible (kaikki.org, WordNet) |
| Page curl shaders / WebGL | **Rejected** | Cost/complexity vs benefit |
| Themes | Dark "Rainy Night" (default) + light "Overcast Morning"; **no gold/amber/sepia anywhere** | User requirement |
| Scope cuts | achievements/XP/streaks (never), sounds, shelf customization, OCR | Anti-bloat discipline |

## 5. Hard-won technical knowledge (do not relearn)

**App (Tauri/PDFium)**
- **`pdfium-render` feature flags:** `thread_safe` only adds the internal
  library mutex — it is `sync` (which implies `thread_safe`) that marks
  `Pdfium`/`PdfDocument`/etc. Send + Sync. Tauri managed state requires
  this; without `sync` you get a wall of E0277.
- **`sync` does NOT serialize PDFium calls** — its marshall mutex is taken
  once at init and held, not per call (read `bindings/thread_safe.rs`).
  Parallel calls segfaulted (0xc0000005). ALL FFI — load, render, text
  extraction, even document/page drops — must hold our own process-wide
  `PDFIUM_LOCK` in `engine/mod.rs`. Lock order: doc mutex → PDFIUM_LOCK,
  never the reverse.
- **PDFium char boxes are in *unrotated* page space** while page dims and
  rendering apply /Rotate. Group lines in unrotated space (where text reads
  left-to-right), send page `rotation_deg` separately, and rotate the whole
  text-layer div in CSS — never transform individual chars.
- **PDFium synthesizes \r\n at text-object boundaries** in the chars
  iterator — skip control chars or line text gets polluted.
- **`load_pdf_from_file` borrows the password for the document's lifetime**
  (`Option<&'a str>` tied to the doc) — the password path must use
  `load_pdf_from_byte_vec` (owned bytes) instead.
- **`tauri://drag-*` events need `core:event:default`** in capabilities —
  `core:default` does NOT include it. Symptom: listen() promises reject
  silently (unawaited), drops do nothing, no console error.
- **`[hidden]` loses to any author `display:` rule** (grid/flex) — the modal
  and notice were permanently visible until a global
  `[hidden]{display:none!important}` rule was added.
- **PDFium DLL is not committed.** `tools/fetch-pdfium.sh` fetches the pinned
  bblanchon release into the gitignored `src-tauri/pdfium/`. Engine lookup
  order: `<exe dir>/pdfium/` (release bundle resource) → `src-tauri/pdfium/`
  (dev).
- **Smoke-test kills:** Git Bash `kill` does not reliably terminate the
  Windows GUI app — a surviving `hearthside.exe` holds `target/release/`
  files open and the next build fails with `os error 32`. Use
  `taskkill //PID //F` (and check `tasklist`) instead. And boot smoke
  tests are not enough: the release app once booted to a perfect shelf
  while every page render was broken (raw-byte IPC, below) — smoke tests
  must open a document and render a page.
- **`bundle.resources` map values are full destination FILE paths, not
  directories.** `"pdfium/pdfium.dll": "pdfium/"` (trailing slash) treats
  both files as a target literally named `pdfium`: the build script copies
  both OVER each other into `target/release/pdfium` (one clobbers the
  other), WiX fails with ICE30 "installed by two different components", and
  NSIS would have silently clobbered likewise. Once the config is fixed,
  that stray FILE makes the next build fail with
  `os error 183` (create_dir_all on a path occupied by a file) — delete
  `target/{debug,release}/pdfium` to recover (both profiles were affected). Correct form:
  `"pdfium/pdfium.dll": "pdfium/pdfium.dll"` (verified in tauri-bundler
  msi/mod.rs + nsis/mod.rs: Name = target's `file_name()`, dirs = target's
  parent components).
- **WebView2 user data folders are exclusive per process.** Tauri forces
  every window's UDF to the shared app-local-data dir by default, so a
  second `hearthside.exe` launch panicked at webview creation
  (0x8007139F — caught by the crash hook). Fix: create the window in
  `setup()` and give `WebviewWindowBuilder::data_directory` a
  per-instance path — unique by the same claim that guarantees slot
  exclusivity. Now: slot N = an exclusively opened (share mode 0)
  `app_local_data_dir()/slots/slot-N.lock` held for the process lifetime,
  profile `window-<slot>` (renamed from `instance-<slot>` so an old
  mutex-based build running alongside can never share a folder); no hard
  cap anymore — slots scan to 128 and window #6+ gets a warning toast
  instead of being blocked (user decision; warn trigger is the slot
  number, not the live window count — an accepted approximation). Any
  same-user process can still block slots (DoS only). Nothing app-side uses
  localStorage (all state is SQLite), so per-instance profiles share
  nothing.
- **Tauri IPC needs `connect-src ipc: http://ipc.localhost`** — without it
  `connect-src` falls back to `default-src 'self'`, the custom-protocol
  fetch fails, and Tauri silently switches to the `postMessage` channel
  (slower, and it JSON-serializes raw bytes). Symptom in DevTools: "IPC
  custom protocol failed, Tauri will now use the postMessage interface
  instead". The same warning also appears for requests aborted by a page
  reload — e2e checks only the current document's log for that reason.
- **CSP `style-src 'self'` blocks runtime `<style>` injection** — the
  StPageFlip fork injects its stylesheet as a `<style>` element at load;
  our CSP silently blocks it (fpages stay `display:none`/`position:
  static`). Extracted to `src/vendor/page-flip.css`; a same-origin
  `<link>` passes CSP. JS-set inline styles (`el.style.x = ...`) are
  NOT blocked.
- **Embedded frontend assets aren't greppable in the exe** — "did the
  re-embed happen?" can't be answered by searching strings (even
  HEARTHSIDE isn't found). The sub-3s-Finished heuristic is unreliable;
  verify functionally instead (`touch src-tauri/build.rs` forces the
  re-embed).
- **Killed host processes leave WebView2 orphans holding the debug
  port** — puppeteer then connects to a STALE page (old DOM state,
  phantom "not clickable" errors). Kill `msedgewebview2.exe` children
  by command-line match on the app's user data dir
  (`com.hearthside.reader`) before re-probing.
- **Probe-only gotcha**: the auto-hiding footer eats the first puppeteer
  click after >2.5 s inactivity (hover re-shows it) — the second click
  lands. Not an app bug.
- **Raw byte IPC is bytes-direct only in dev.** On the brownfield
  (postMessage JSON) channel that release builds use, a command returning
  `tauri::ipc::Response` reaches JS as a plain number Array —
  `new Blob([bytes])` stringifies it into ASCII digits and the page image
  never decodes (0×0, no console error; every render silently broken
  while boot looks fine). Wrap first: `new Blob([new Uint8Array(bytes)])`
  — a harmless copy when bytes do arrive raw. This was the
  user-reported "pages not loading" bug (M5).
- **WebView2 remote debugging can drive the release app.** Launch with
  `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`
  and Puppeteer connects at `http://127.0.0.1:9222` (browserURL): click
  shelf books, read DOM state (e.g. `img.naturalWidth`), screenshot the
  live window, and call `window.__TAURI__.core.invoke` from
  page.evaluate to probe the whole IPC→blob→decode chain without UI
  automation.
- **Sync commands run on the main thread.** Heavy work (render, SQLite) must
  be in `async fn` commands, which run on the async runtime's worker threads.
- **Debug-profile dependency code is slow.** The `image`/PNG encode path in
  `opt-level = 0` made first render ~300 ms; `[profile.dev.package."*"]
  opt-level = 2` keeps our code debuggable while deps stay optimized.
- **`tauri dev` watches `src-tauri/` only**, and the frontend is embedded
  into the exe at compile time — frontend changes need a dev-process restart.
  A sub-3s "Finished" build means the re-embed was skipped; `touch
  src-tauri/build.rs` to force it. Never run cargo builds while a dev
  session is live (target-dir lock contention stalled a build for hours).
- **Flex column children won't scroll without `min-height: 0`** — without it
  the stage grew past the window and the *window* scrolled instead (white,
  unstyleable viewport scrollbar). Also: `color-scheme` alone doesn't
  reliably theme WebView2 classic scrollbars — use explicit
  `::-webkit-scrollbar` rules.

**Mockup (StPageFlip)**
- **StPageFlip config:** host must be exactly N page widths (1 = portrait,
  2 = landscape); wider host silently degrades portrait → landscape spread.
- **`destroy()` removes the host element itself** (`this.block.remove()`) —
  always re-insert the host before re-initializing.
- **Library leaves `min-width`/`min-height` on the host** after destroy —
  reset them on rebuild or sizing breaks.
- **`flipPrev()` silently no-ops if corner-click is disabled** — its
  hardcoded corner point fails the corner check. Keep
  `disableFlipByClick: false`.
- **Events:** `flip` (page landed), `changeState`
  (`user_fold`/`fold_corner`/`flipping`/`read`) — used to hide the ribbon at
  turn start and to pre-render target pages.
- **`pageFlip.flip(target, corner)`** riffles through sheets; runtime
  `getSettings().flippingTime` is mutable (used for fast bookmark riffles).
- **Perspective override:** `.stf__block{perspective:4200px}` calms the
  default dramatic tilt.
- **Portrait back-flip is inherently broken visually** for a centered
  single page (page swings in from empty room) — this is a physics problem,
  not a bug; that's why one-page mode is a slide.

## 6. Known mockup limitations (accepted, not bugs)

- Book content is one repeated text sample; page numbers pretend a 300-page book.
- Highlights spanning multiple paragraphs may only persist partially.
- ±50 jumps and bookmark jumps in book view: riffle ≤ ~5 sheets feels great;
  longer jumps intentionally fast-flip (not instant).
- One-page slide: drag zones are the outer ~28% edges; center is for selection.

## 7. File map

- `README.md` — project intro, app dev guide, mockup run guide, controls, workflow
- `docs/research.md` — full research & architecture report (the "why")
- `docs/PROJECT_STATE.md` — this file (the "where we are")
- `src/` — app frontend: static HTML/CSS/JS, no bundler (`withGlobalTauri`)
- `src-tauri/` — Tauri v2 app + Rust core (`src/engine/` PDFium wrapper +
  render cache + SQLite store + text extraction, `src/commands.rs` async IPC)
- `src-tauri/src/share.rs` — Windows Share sheet + WebView2 context-menu
  rewrite (Share PDF…)
- `src-tauri/tests/` — headless gates: `render.rs` (pipeline, persistence,
  prefetch), `perf.rs` (300-page cold-open budget), `text.rs` (extraction,
  column grouping, rotation, CJK, scanned detection, password flow),
  `annotate.rs` (bookmarks/highlights CRUD, captions, per-doc scoping)
- `src-tauri/assets/` — committed fixtures: `dev-book.pdf` (3 pages, boot
  default), `test-corpus.pdf` (columns/rotated/CJK/scanned),
  `locked-book.pdf` (RC4-encrypted, password "hearthside")
- `src-tauri/pdfium/` — PDFium DLL, gitignored; run `tools/fetch-pdfium.sh`
- `tools/fetch-pdfium.sh` — fetches pinned bblanchon PDFium release
  (SHA-256 verified); `tools/tests/fetch-pdfium.test.sh` — its offline tests
- `tools/e2e/` — end-to-end tests over WebView2 DevTools (`harness.mjs`,
  `pdf.mjs` generator, `*.test.mjs`); run after a release build
- `tools/make-dev-book.mjs` / `make-test-corpus.mjs` / `make-locked-book.mjs`
  / `make-icon.mjs` — asset generators
- `mockup/index.html` — interactive design mockup (throwaway UI code)
- `mockup/vendor/page-flip.js` — vendored MIT flip engine fork
- `tools/flip-test/` — Puppeteer visual regression harness

## 8. Requested features (user, not yet scheduled)

- Nothing currently requested.
