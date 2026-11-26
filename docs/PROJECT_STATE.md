# Hearthside Reader — Project State

Single source of truth for where the project stands. Update this file whenever
a milestone completes, a decision changes, or a new constraint is discovered.

Last updated: after mockup completion (PR #12).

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

## 3. Status: design phase complete

### Done
- Research report: all 8 sections, stack decided (see §4).
- Interactive mockup (`mockup/index.html`, self-contained): shelf scene
  (rain, lamp toggle), book view + one-page view, drag page turns, zoom
  (buttons/Ctrl+wheel/fit-width toggle), ribbon bookmarks + drawer,
  text selection + 3-color highlights, dark/light themes, motion settings
  (full/reduced/off), localStorage persistence.
- Visual regression harness: `tools/flip-test` (npm i && node test.js).
- 5 bug-fix/feature PRs merged through the full issue→branch→PR cycle.

### Next step
**M0 — Tauri + PDFium skeleton** (branch `feature/m0-skeleton`):
Tauri v2 scaffold, load PDFium (bblanchon binary), render a real PDF page
to screen. Gate: real page visible in a dev build.

Then per roadmap: M1 reading core → M2 text layer → M3 highlights/bookmarks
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

- `README.md` — project intro, mockup run guide, controls, workflow
- `docs/research.md` — full research & architecture report (the "why")
- `docs/PROJECT_STATE.md` — this file (the "where we are")
- `mockup/index.html` — interactive design mockup (throwaway UI code)
- `mockup/vendor/page-flip.js` — vendored MIT flip engine fork
- `tools/flip-test/` — Puppeteer visual regression harness
