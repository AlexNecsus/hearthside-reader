# Hearthside Reader

A cozy pixel-art desktop PDF reader — SumatraPDF's speed and simplicity,
wrapped in a calm, retro reading-room atmosphere. Rust-centered, local-first,
no accounts, no tracking.

> Status: **v1.0.0 shipped**. See `docs/PROJECT_STATE.md` for where the
> project stands and `docs/research.md` for the full plan.

## What's here

| Path | What it is |
|---|---|
| `src/` | App frontend (static HTML/CSS/JS, no bundler) |
| `src-tauri/` | App backend (Tauri v2 + Rust core; PDFium via `pdfium-render`) |
| `mockup/index.html` | Self-contained interactive UI mockup (design prototype, throwaway code) |
| `docs/research.md` | Research & architecture report: stack decisions, feasibility, risks, MVP spec, roadmap |
| `docs/PROJECT_STATE.md` | Single source of truth for project status |
| `tools/fetch-pdfium.sh` | Downloads the prebuilt PDFium library and its license files into `src-tauri/pdfium/` |
| `tools/gen-third-party-notices.mjs` | Regenerates `src-tauri/THIRD_PARTY_NOTICES.txt` (the shipped license notices, also shown in the app) |
| `tools/make-dev-book.mjs` | Generates the 3-page test PDF at `src-tauri/assets/dev-book.pdf` |
| `tools/make-icon.mjs` | Generates `app-icon.png` (run `npx tauri icon app-icon.png` after changing it) |
| `tools/flip-test/` | Puppeteer visual regression harness for the mockup |

## Running the app (dev)

Prerequisites:

- [Rust](https://rustup.rs) with the **MSVC C++ Build Tools** on Windows
  (the default `x86_64-pc-windows-msvc` toolchain needs `link.exe`; install
  "Desktop development with C++" in the Visual Studio Build Tools).
- Node.js (for the Tauri CLI and the asset tooling in `tools/`).
- The WebView2 runtime (preinstalled on Windows 10/11).
- A bash shell with `curl`, `tar` and `sha256sum` for
  `tools/fetch-pdfium.sh` (Git Bash on Windows).

Then, from the repo root:

```bash
tools/fetch-pdfium.sh   # one-time: downloads the PDFium DLL (BSD-3-Clause)
npm install             # one-time: fetches the Tauri CLI
npm run dev             # builds the Rust core and opens the app
```

`cargo test` renders real pages through the same DLL, so run
`tools/fetch-pdfium.sh` before the headless checks.

The app boots to your shelf. An empty library offers **Open the sample
book** — `src-tauri/assets/dev-book.pdf`, bundled as an app resource in
release builds. Open any real PDF with the **Open…** button or by dropping
the file onto the window.

- **Pages:** ‹ › buttons, ←/→ / PgUp/PgDn / Home/End / Space, or the scroll
  wheel. When zoomed in past the window, the wheel scrolls within the page.
- **Zoom:** − / +, Ctrl + mouse wheel, fit-width / fit-page icons, or click
  the % readout to type an exact level. Click the page indicator to type a
  page number.
- **Text:** drag-select or double-click to select, Ctrl+C to copy (invisible
  text layer over the rendered page).
- **Highlights:** select text → color popup (teal/sage/rose); click a
  highlight to remove it.
- **Bookmarks:** ribbon button toggles the current page (animated drop,
  honors the motion setting); list button opens the drawer — jump, remove,
  cycle colors, double-click to edit a label.
- **Share (Windows):** the share icon in the reader toolbar — or
  Ctrl+Shift+S — shares the open PDF. On the shelf, right-click a book (or
  focus it and press the Menu key / Shift+F10) and pick **Share PDF…** to
  share that book without opening it. Either way the Windows Share sheet
  receives the PDF itself as a file (Mail, Nearby sharing, OneDrive, …),
  replacing WebView2's useless "share this page URL" menu entry. Sharing
  fails with a message when no document is open or the file has
  moved; a shelf book whose file is gone has its menu actions disabled.
- **Removing a book:** hover its spine and click the ×. Its bookmarks and
  highlights go with it, the PDF file stays; **UNDO** in the message brings
  everything back until you dismiss it, another message replaces it or the
  app closes.
- **Fullscreen:** F11.
- **Motion:** title-bar button cycles FULL / RED / OFF (defaults to the OS
  reduced-motion preference).
- **Scanned pages** (no text layer) get a one-line notice; dismissal is
  remembered per document.
- **Encrypted PDFs** prompt for the password on open.
- **Persistence:** page position, zoom mode, theme, motion, bookmarks, and
  highlights are saved per document (keyed by content hash — renames don't
  lose state) and restored on reopen.

Test fixtures in `src-tauri/assets/` (drop onto the window): `dev-book.pdf`
(the sample book), `test-corpus.pdf` (two-column / rotated / CJK / scanned
pages), `locked-book.pdf` (encrypted; password `hearthside`).

Headless checks (no window needed):

```bash
cargo test --manifest-path src-tauri/Cargo.toml   # render pipeline,
                                                  # persistence, cache/prefetch,
                                                  # and a 300-page cold-open
                                                  # perf budget probe
```

## Third-party notices

The installer ships `src-tauri/THIRD_PARTY_NOTICES.txt`, and the app shows the
same text under **Settings → Third-party licenses**. It covers the linked Rust
crates, PDFium and the libraries compiled into `pdfium.dll`, the vendored
StPageFlip fork, the Press Start 2P font, and SQLite.

The file is generated — never edit it by hand. After changing a dependency
(or after `tools/fetch-pdfium.sh` updates the PDFium license files):

```bash
tools/fetch-pdfium.sh                      # installs PDFium + licenses/ (if not done)
node tools/gen-third-party-notices.mjs     # rewrites src-tauri/THIRD_PARTY_NOTICES.txt
```

`cargo test` runs the generator in `--check` mode, which exits non-zero when
the committed file is out of date. Commit the regenerated file with the
dependency change.
## Troubleshooting (Windows)

- **The repo path contains `&`:** npm's `.cmd` shims mis-quote such paths, so
  `npm run dev` / `npx tauri` can fail to find the CLI. Call it directly:
  `node node_modules/@tauri-apps/cli/tauri.js dev` (same for `build`).
- **MSI bundler on such a path:** WiX fails; build only the NSIS installer:
  `node node_modules/@tauri-apps/cli/tauri.js build --bundles nsis`.
- **`cargo test` reports PDFium missing:** run `tools/fetch-pdfium.sh` first
  (see prerequisites).

## End-to-end checks (Windows)

The e2e suite drives the real release app through WebView2's DevTools
protocol: CSP/IPC regressions, a hostile PDF opened through the shelf,
page/text-layer alignment, and the bundled sample book plus the runtime
version string. It opens real windows briefly.

```bash
# build the release exe the harness drives
node node_modules/@tauri-apps/cli/tauri.js build --no-bundle
node --test tools/e2e/        # or: npm run test:e2e
```

The app is launched with `HEARTHSIDE_DATA_DIR` pointed at a throwaway temp
directory — `library.db`, `crash.log` and the WebView2 profile all live
there, so the real library is untouched — and the harness kills the window
process tree afterwards. Tests skip themselves on non-Windows hosts and when
the release exe is missing; set `HEARTHSIDE_EXE` to test a build elsewhere.

Set `HEARTHSIDE_SHARE_DRY_RUN=1` to make the Share path build the same
Windows data package it would hand to the Share sheet, but return what would
be shared (file name, path, title, item count) instead of opening the system
sheet. The share e2e test uses this; it also works when running the app by
hand.

## Running the mockup

The mockup is a single HTML file — no build step.

**Option A — just open it:** double-click `mockup/index.html`, or drag it into
any browser.

**Option B — local server** (recommended, avoids any browser file:// quirks):

```bash
# pick one:
npx serve mockup            # Node
python -m http.server 8000 -d mockup   # Python (if installed)
```

Then open http://localhost:3000 (serve) or http://localhost:8000.

If fonts or state look stale after an update, hard-refresh with **Ctrl+Shift+R**.

### Mockup controls

- **Shelf:** click a book to open the reader; click the lamp to toggle its light
- **Pages:** default is a two-page book spread — grab either page's corner and
  drag (curl), or use ‹ › (one sheet = 2 pages), « » (±50), arrow keys
  (Shift = ±50). The **view toggle** next to fit-width switches to **one-page
  mode**: a single page with a drag-follow slide transition (grab page edges)
- **Zoom:** − / + buttons, Ctrl + mouse wheel, and **fit width** — click once
  to fit, click again to restore your previous zoom
- **Bookmarks:** ribbon button toggles; drawer list jumps to a bookmark with a
  fast riffle animation (book view) / quick slide (one-page)
- **Visual tests:** `cd tools/flip-test && npm i && node test.js` writes
  annotated screenshots into `tools/flip-test/shots/`

The flip engine is a vendored MIT-licensed fork of
[StPageFlip](https://github.com/Nodlik/StPageFlip) (in `mockup/vendor/`) —
no internet is needed for the flip engine; only the pixel font loads from
Google Fonts.

## Stack

Tauri v2 (Rust core) · PDFium via `pdfium-render` (prebuilt binaries from
[bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries),
pinned and SHA-256-verified in `tools/fetch-pdfium.sh`) · bundled SQLite
(rusqlite) storage. Rationale and alternatives are in `docs/research.md` §4.

## Workflow

- `main` is always in a working state
- New work happens on branches: `feature/...`, `fix/...`
- Bugs are tracked as GitHub **issues** and closed by the PR that fixes them
- Changes land via **pull requests**, even small ones

## License

Hearthside Reader is released under the [MIT License](LICENSE).
Bundled third-party components (PDFium, StPageFlip, the Press Start 2P font
and the Rust crates) keep their own licenses.
