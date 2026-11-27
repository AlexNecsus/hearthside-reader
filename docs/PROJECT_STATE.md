# Hearthside Reader — Project State

Single source of truth for where the project stands. Update this file whenever
a milestone completes, a decision changes, or a new constraint is discovered.

Last updated: after M0 skeleton (PR #14).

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

## 3. Status: M0 skeleton complete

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
  PDFium via `pdfium-render` (`sync` feature), IPC commands
  (`open_document`/`render_page`/`close_document`, raw PNG byte responses),
  theme tokens for both themes + bundled pixel font, generated 3-page dev
  book, headless render test (`cargo test`). Gate passed: real PDF page in
  dev build.

### Next step
**M1 — Reading core** (branch `feature/m1-reading-core`):
navigation, page mode, zoom + scale buckets, render thread pool + LRU cache,
fit-width/page, footer bar, position persistence (SQLite sidecar).
Gate: MVP criteria 1–3 on a 300-page real-world PDF (see `docs/research.md` §7).

Then per roadmap: M2 text layer → M3 highlights/bookmarks
→ M4 shelf & polish → M5 hardening/release.

## 4. Locked decisions

| Area | Decision | Why |
|---|---|---|
| App architecture | **Tauri v2 + Rust core** | Webview solves text-selection overlay; all heavy work (PDFium, cache, SQLite) in Rust |
| PDF engine | **PDFium via `pdfium-render`** + bblanchon prebuilt binaries | BSD license, Chrome-grade rendering; MuPDF ruled out (AGPL), hayro too young |
| Storage | **SQLite sidecar** (rusqlite), docs keyed by content hash | PDFs never modified; renames don't lose data |
| Page turning — book view | **Vendored MIT StPageFlip fork** (`mockup/vendor/page-flip.js`), landscape spread, host pinned to 2 page widths | Physically anchored flips both directions; fork adds deterministic `singlePage` + O(1) clearing |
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
- **PDFium DLL is not committed.** `tools/fetch-pdfium.sh` fetches the pinned
  bblanchon release into the gitignored `src-tauri/pdfium/`. Engine lookup
  order: `<exe dir>/pdfium/` (release bundle resource) → `src-tauri/pdfium/`
  (dev). Release bundling is declared in `tauri.conf.json` `bundle.resources`
  but untested until M5.
- **Raw byte IPC:** return `tauri::ipc::Response` from a command and the JS
  side gets bytes directly (`new Blob([bytes])`) — no base64/JSON overhead.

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
- `src-tauri/` — Tauri v2 app + Rust core (`src/engine/` PDFium wrapper,
  `src/commands.rs` IPC, `tests/render.rs` headless render gate)
- `src-tauri/assets/dev-book.pdf` — generated 3-page test document (committed)
- `src-tauri/pdfium/` — PDFium DLL, gitignored; run `tools/fetch-pdfium.sh`
- `tools/fetch-pdfium.sh` — fetches pinned bblanchon PDFium release
- `tools/make-dev-book.mjs` / `tools/make-icon.mjs` — asset generators
- `mockup/index.html` — interactive design mockup (throwaway UI code)
- `mockup/vendor/page-flip.js` — vendored MIT flip engine fork
- `tools/flip-test/` — Puppeteer visual regression harness
