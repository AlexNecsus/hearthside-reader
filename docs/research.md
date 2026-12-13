# Cozy Pixel-Art PDF Reader — Research & Architecture Report

Working title: **Hearthside Reader** (placeholder, rename freely)

Status: research complete, awaiting design review before implementation.
Date: 2026-12 (researched against current sources).

---

## 1. Product assessment

### The strongest version of this idea

The winning product is **SumatraPDF wearing a hand-knitted sweater**. All of its
value lives in one loop:

> Open book → page renders instantly → reading feels calm → placing a bookmark
> feels *tactile* → closing the app and reopening lands exactly where you left off.

Everything that strengthens that loop is core. Everything that competes with the
page for attention is a bug, no matter how charming.

The differentiator is not "PDF reader with pixel art" — it is **restraint**:
a reader with the atmospheric confidence of *Virtual Cottage 2* applied to a tool
you trust with a 900-page technical manual. The cozy layer is seasoning, not the meal.

### Features to remove or postpone

| Idea from brief | Verdict | Why |
|---|---|---|
| Dictionary + vocabulary collection | **Postpone to Phase 2/3** (as you already suspected) | It doubles the data model, needs an offline dictionary DB (~50–200 MB processed), and is useless until selection + highlighting are rock solid. Keep the *selection architecture* dictionary-ready so it's an add-on later, not a rewrite. |
| Elaborate bookshelf / room customization | **Cut for MVP, minimal shelf later** | Unpacking-style object placement is a game feature. A simple, auto-organized shelf grid delivers 90% of the feeling for 10% of the cost. |
| Page-curl physics (shader/mesh simulation) | **Postpone; ship a CSS 3D transform flip** | A true curl needs GPU shaders and buys realism we don't need. A **rotateY leaf flip** (cloned page face rotating around the spine, transform-only) is cheap, looks convincing, and automatically adapts to any zoom because it inherits the page's own CSS geometry — see mockup v2. |
| Ambient sounds (rain etc.) | **Postpone to Phase 3, if ever** | Audio in a reader is the first thing users mute and the easiest way to stop feeling "lightweight". The *visual* rain in the mockup costs nothing; audio costs trust. |
| Two-page spread view | **Phase 2** | Genuine value for books, but layout math + cache strategy complexity. Single-page continuous + page mode covers MVP. |
| Anki export | **Phase 3, only if vocabulary ships** | CSV export is trivial *once the data exists*. It must never drive the data model. |
| Achievements / XP / streaks | **Permanently cut** | Explicitly against your philosophy; agree fully. |

### What the MVP *is*

A fast single-window reader: open PDF (drag-drop + file picker + recent files),
crisp page rendering, zoom controls with visible %, text selection + highlight,
ribbon bookmarks, position persistence, one dark cozy theme and one light theme.
That's it. If that loop isn't delightful, nothing else matters.

---

## 2. Reference analysis

A visual reference board is expressed directly in the interactive mockup
(`mockup/index.html`) rather than as scraped screenshots — redistributing
game artwork is legally murky and a mood-board of links rots. For each
reference: what to look at, and exactly what we take.

### PDF / e-book software

**SumatraPDF** (sumatrapdfreader.org)
- *Look at:* the settings dialog (one page), the toolbar (almost none), startup time.
- *Take:* the discipline that **the document is the UI**. Chrome appears on
  demand and disappears. Open-file → first-pixels time is a feature; we treat it
  as a budget (<500 ms for typical files on this machine).

**Calibre** (calibre-ebook.com)
- *Look at:* its reader's page-progress footer, bookmark list, position restore.
- *Take:* per-book persistent state done right (position, zoom mode, bookmarks).
- *Leave:* the library-management surface. Calibre is a database with a reader
  attached; we are a reader with a small shelf.

**Okular** (okular.kde.org)
- *Look at:* selection behavior and the annotation model (highlights as
  geometric quads over the page, not raster paint).
- *Take:* annotations stored as **page + quad coordinates** so they survive
  zoom, reflow of the window, and engine swaps. This is the single most
  important technical borrowing in the document.

**Icecream Ebook Reader**
- *Look at:* bookshelf grid and reading-progress per book.
- *Take:* the shelf as a *progress dashboard* — each spine shows a thin
  progress strip. Books are objects you want to return to.
- *Leave:* skeuomorphic page-flip realism.

### Pixel-art software

**Aseprite** (aseprite.org)
- *Look at:* iconography at 16×16 and 32×32, the restrained 2–3 shade ramp per
  UI element, how panels are separated by 1 px darker lines instead of shadows.
- *Take:* our icon system. Pixel UI stays legible because of **limited per-icon
  palettes and hard edges** — not because everything is tiny.

**LibreSprite / Pixelorama**
- *Look at:* theme systems (both are user-themeable).
- *Take:* themes as a small token set (background, panel, ink, accent ×2,
  paper, paper-ink) — 8–10 variables, not 60. Two built-in themes at launch,
  tokens make future themes free.

### Cozy games

**Virtual Cottage 2** (Steam)
- *Look at:* how atmosphere comes from *one* animated element (weather at the
  window) while everything functional is still.
- *Take:* **one ambient animation maximum**. Our window-with-rain sits in the
  shelf view and behind the reader's margins — it never overlaps the page.

**Unpacking** (unpackinggame.com)
- *Look at:* the placement "snap" and tiny settle animation when an object
  lands correctly.
- *Take:* the bookmark interaction you described — a ribbon that *snaps* onto
  the page edge with a 2-frame pixel bounce, then becomes quiet. Satisfaction
  comes from soundness of the metaphor, not particle effects.

**Spirit City: Lofi Sessions**
- *Look at:* atmosphere as *adjustable* (sliders for rain, lighting).
- *Take:* coziness controls are optional settings, not defaults demanding
  attention. Reduced-motion and "no ambient animation" are first-class
  settings, not afterthoughts.

### Visual concepts A–F

- **A (reading room)** → the shelf view scene: desk, window, rain, shelf.
  Reader view keeps only the *mood*, not the furniture.
- **B (personal bookshelf)** → shelf grid, one row per ~8 books, spines
  generated from document metadata (title → spine label), progress strip.
- **C (stationery)** → bookmarks = ribbons; highlights = translucent marker
  swipes (not pixelated — ink must stay smooth); note cards = Phase 2.
- **D (RPG chrome)** → confined to: progress bar (segmented pixel bar),
  bookmark ribbons, page indicator ("Pg 42 / 300" in pixel numerals).
  Nothing else. This is the discipline line.
- **E (night atmosphere)** → the dark theme: charcoal room, cool light.
- **F (minimal reading interface)** → the reader view: page 78% of screen,
  controls in a slim auto-hiding footer bar.

---

## 3. UI direction

Three directions were considered:

1. **"Rainy Night Study"** — charcoal + muted teal, lavender secondary, cool
   off-white paper. *(Your chosen lead.)*
2. **"Overcast Morning"** — light cool grays, sage accent, navy ink. Becomes
   the **light theme** — same tokens, inverted values.
3. **"Midnight Navy"** — deep navy + desaturated blue. Rejected: too cold and
   monotone; teal reads "cozy", pure blue reads "terminal".

### Palette (Dark — "Rainy Night Study")

| Token | Hex | Use |
|---|---|---|
| `room` | #1a1d23 | App background (the room) |
| `panel` | #22262e | Bars, shelf surface |
| `panel-edge` | #12141a | 1 px panel separators |
| `ink` | #c9d1d9 | UI text |
| `ink-dim` | #7d8794 | Secondary text |
| `teal` | #5aa3a3 | Primary accent (active, links, progress) |
| `teal-bright` | #7fc4c4 | Hover / focus |
| `lavender` | #9a8fc9 | Secondary accent (bookmarks' default ribbon) |
| `sage` | #7fa88a | Third ribbon color / success |
| `rose` | #b8788f | Highlight color option (muted, not warm) |
| `paper` | #ece9e2 | PDF page underlay (cool off-white) |
| `paper-ink` | #26292e | Placeholder text on paper |

Light theme ("Overcast Morning"): `room` #e8eaed, `panel` #f4f5f6,
`ink` #2b323a, `paper` #fbfaf7, same accents darkened ~15%.

**No gold, amber, brass, sepia, or warm yellow anywhere** — verified against
the token set; warmth comes from lavender/sage counterpoint, not temperature.

### Typography

- **UI chrome:** *Press Start 2P* at 8–10 px-equivalent for labels and numbers
  only. It is illegible for sentences and glorious for "PG 42 / 300".
- **Reading/UI body:** system serif for rendered book placeholder text in the
  mockup; in production the PDF's own embedded fonts rule the page, and the UI
  body uses the platform UI font (Segoe UI on Windows) at 13–14 px.
- Pixel font is **never** used for paragraphs — one RPG flavor, applied where
  it can't hurt readability.

### Pixel-art style

- Hand-authored 16×16 / 24×24 SVG-based pixel icons (crisp `shape-rendering:
  crispEdges`), 2–3 shade ramps, 1 px outlines in `panel-edge`.
- Ambient scene (window + rain) built from CSS boxes with **stepped**
  keyframe animation (`steps()` easing) so motion itself feels 16-bit.
- `image-rendering: pixelated` on anything scaled.

### Panels & toolbar

- One slim footer bar in reader view (44 px): prev/next, page indicator,
  zoom −/%/+, fit-width, bookmark toggle, menu. Auto-hides after 2.5 s of
  reading; reappears on pointer movement near bottom edge or any key.
- No top toolbar in reader view. Window title bar carries only app mark,
  book title, theme/motion toggles.
- Shelf view gets a header scene (window + rain + lamp silhouette) — the one
  place we spend atmosphere.

### Bookmark appearance (the signature interaction)

- A 12×28 px pixel ribbon, notched tail, draped over the **top-right edge of
  the paper**, 4 px overlap onto the page like a real ribbon caught in a book.
- Placement: 3-step micro-animation — (1) ribbon drops from above page edge
  8 px, (2) 1-frame overshoot, (3) settle. Total ~160 ms, `steps()` easing.
- Removal: ribbon slides up and away (~120 ms).
- Colors: teal / lavender / sage / rose (cycle on long-press or pick in
  bookmark list). Default lavender.
- Bookmark list = right-edge drawer styled as a paper index card stack,
  each entry: ribbon chip, page, optional label, first line of page text as
  auto-caption.

### Reading view layout

- Vertically centered paper column, max-width follows zoom; margins show the
  dimmed room (and faint rain at the window edge) — the room *frames* the page.
- Page shadow: 1 px hard pixel shadow, not a soft blur — keeps the aesthetic.

### Page transition

- **Two modes, two correct physics** (validated in mockup):
  - **Book view (default):** full two-page spread with a center spine.
    Corner-grab drag curl in both directions — sheets stay physically
    attached to the book (StPageFlip landscape geometry).
  - **One-page view:** single page with a **drag-follow slide transition**
    (grab page edges, release past 25% to commit). A slide is the honest
    animation for a lone centered page — a curl's page would have to fly in
    from empty room on the left (verified in testing). This mirrors Apple's
    own Slide/Curl/None model.
- **Engine:** a vendored MIT fork of [StPageFlip](https://github.com/Nodlik/StPageFlip)
  (marvellousPtc/react-pageflip core, bundled standalone) — adds a
  deterministic `singlePage` mode and a much cheaper page-clearing loop
  (O(1) per frame vs O(n) over all pages). Used for book view only;
  one-page view is a ~100-line custom slider (no library risk).
  Configuration notes (host sizing, destroy() host removal, min-width
  cleanup, flipPrev corner quirk) are encoded in the mockup and
  `tools/flip-test` regression harness.
- **Bookmark ribbon timing:** the ribbon folds back the moment a turn starts
  (`changeState` ≠ read) and reappears on landing — it never rides the sheet.
- **Preloading:** target pages render before the turn begins, so no blank
  page is ever visible mid-flip.
- **Setting:** Motion: Full (~700 ms curl / 260 ms slide) / Reduced
  (~200/120 ms) / Off (instant). Defaults to OS reduced-motion.
- **Rejected:** stock portrait curl (ghost-plane back-flip), vendoring the
  fork's React wrapper (unmaintainable extraction), shader/canvas curl
  (GPU cost, zoom complexity).

---

## 4. Technical stack comparison

### Desktop framework decision matrix

| Criterion | **Tauri v2 + Rust core** | egui | iced | Slint |
|---|---|---|---|---|
| Performance | Webview UI is GPU-accelerated; Rust does all heavy lifting | Excellent | Excellent | Excellent |
| Pixel-art UI freedom | **Total** (CSS/SVG/canvas, `steps()` animations, custom fonts) | Hard (custom painting for everything) | Hard–moderate | Moderate (custom elements in Rust) |
| PDF text layer (selection overlay) | **Solved pattern** (positioned DOM over canvas, PDF.js-style) | Must hand-roll hit-testing | Must hand-roll | Must hand-roll |
| Ease of development | High (web skills + Rust commands) | High for tools-UIs, low for bespoke look | Moderate | Moderate |
| Binary size / footprint | ~10–20 MB + PDFium DLL (~10 MB) | Smallest | Small | Small |
| Windows-first, port later | Win/mac/linux/ mobile from one codebase | Same | Same (wayland quirks) | Same |
| Maintenance / momentum | Very active, v2 stable, large ecosystem | Active | Active | Active, company-backed |
| Licensing | MIT/Apache (framework); system webview | MIT/Apache | MIT | **GPLv3 or paid** for proprietary |
| Development complexity | Two languages, IPC boundary | One language, more custom code | One language | DSL + Rust |

**Recommendation: Tauri v2 with a Rust core** (confirmed by your choice).
Decisive factors: (1) the text-selection overlay problem is *already solved*
in DOM-land — in immediate-mode GUIs it is weeks of custom work; (2) the
pixel-art aesthetic is cheap and precise in CSS/SVG; (3) all performance-critical
work (PDFium, rendering, caching, SQLite) lives in Rust regardless — the
webview never touches a PDF byte.

The Rust core owns: document lifecycle, PDFium, render cache, text extraction,
annotations/bookmarks/vocab stores, settings. The frontend owns: pixels.
IPC via Tauri commands with a thin typed protocol (serde). This keeps the
door open to swapping the frontend later without touching the engine.

### PDF engine decision matrix

| Criterion | **PDFium (pdfium-render)** | MuPDF | hayro (pure Rust) |
|---|---|---|---|
| Rendering quality | Reference-grade (powers Chrome/Edge) | Excellent | Good, gaps on exotic content |
| Performance | Excellent | Excellent | Good |
| Text extraction + selection geometry | **Full API** (text page, char rects) | Full API | Immature/limited |
| Annotations support | Read support strong | Strong | Minimal |
| Font handling / CJK / embedded fonts | Battle-tested on the open web | Battle-tested | Known weak spots |
| License | **BSD-3-Clause** — proprietary OK | **AGPL v3** — must open-source app or buy license | Apache/MIT |
| Rust integration | [pdfium-render 0.8.x](https://crates.io/crates/pdfium-render) — maintained, idiomatic wrapper | mupdf crate, less polished | Native |
| Binary distribution | [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries) prebuilt per-OS (actively released, e.g. v160.x) | Build from C source | None |
| Risk | Native DLL shipping + unsafe FFI boundary (well-trodden) | License is a hard blocker for a closed-source app | Correctness risk on real-world PDFs |

**Recommendation: PDFium via `pdfium-render`, bundled from
`bblanchon/pdfium-binaries`.** A mature engine with a permissive license beats
a pure-Rust engine for a *reader*, where rendering correctness IS the product.
Track hayro — it is [actively developed](https://github.com/LaurenzV/hayro)
and the most credible Rust-native future — as a possible Phase-3+ alternative,
but do not bet the MVP on it. MuPDF's AGPL makes it a non-starter unless you
decide to go fully open source (if you do, it becomes a strong #2).

### Key architecture: rendering & selection pipeline

```
PDFium (Rust, background threads)
  ├─ render page N (±cache radius) → RGBA bitmap → frontend <canvas>/<img>
  └─ extract text page → char boxes (page coords) → JSON → frontend
Frontend
  ├─ draws bitmap
  └─ overlays invisible text spans at scaled positions (PDF.js text-layer pattern)
       → native selection, double-click words, drag-select, highlight hit-testing
```

This pattern gives us **native-feeling selection without canvas text hacks**,
keeps highlights as quad-geometry (Okular's lesson), and makes the dictionary
feature later "just" a selection event + lookup.

### Performance plan

- Render on a dedicated thread pool (rayon), never on the UI thread; Tauri
  commands are async.
- Cache: LRU of rendered bitmaps keyed by (doc, page, scale-bucket); keep
  current ±2 at full res, ±6 at thumbnail. Memory cap ~256 MB, evict LRU.
- Scale bucketing: quantize zoom to 5% steps for cache keys so pinch-zoom
  doesn't thrash.
- First paint: render page 1 (or restored page) at window size before
  anything else; extract metadata + ToC in background.
- Text extraction: lazy per page, cached in SQLite after first extraction.

### Storage

- **SQLite via `rusqlite`** (bundled, no server). One DB in
  `%LOCALAPPDATA%/hearthside/library.db`.
- Documents keyed by **content hash** (blake3 of first/last 1 MB + size) →
  renaming or moving a file doesn't lose its bookmarks; also store path for
  reopening.
- **PDFs are never modified.** All bookmarks/highlights live in the sidecar
  DB. Export (JSON, later PDF-embedded annotations) is explicit user action.
- Tables: `documents`, `bookmarks`, `highlights`, `reading_state`,
  `settings`, (`vocabulary` added by migration when that feature lands).

### Dictionary (pre-research for later)

- Offline is practical: [kaikki.org](https://kaikki.org) provides English
  Wiktionary as JSONL (CC BY-SA 3.0 — attribution + share-alike on the data,
  fine for lookup display with credit); Princeton **WordNet** has a permissive
  BSD-like license and gives clean C1-style glosses; frequency lists (e.g.
  COCA-derived) can approximate CEFR flags.
- Translation: offline via Argos Translate (MIT) models is possible later;
  cloud APIs (Google/DeepL) cost money and leak selected text — **off by
  default, explicit opt-in only**.
- Scanned PDFs: no text layer → selection/dictionary impossible without OCR.
  MVP behavior: detect and show a gentle one-line notice ("This document is
  scanned — selection unavailable"), no OCR in MVP.

---

## 5. Feature feasibility

| Feature | Class | Notes |
|---|---|---|
| Open/render/navigate PDF | **Easy–Moderate** | PDFium does the work; care in threading + cache |
| Zoom (%, fit-width/page) | **Easy** | Re-render at scale bucket; keep text layer in sync |
| Continuous scroll vs page mode | **Moderate** | MVP: page mode + scroll-wheel paging; continuous in Phase 2 |
| Text selection (text-layer pattern) | **Moderate** | Solved pattern; fiddly at line breaks & ligatures |
| Highlighting (quad geometry, persisted) | **Moderate** | Geometry from selection rects; colors trivial |
| Ribbon bookmarks (+list, labels) | **Easy–Moderate** | The animation is CSS; data is trivial |
| Position/zoom persistence | **Easy** | Save on navigate (debounced) + on close |
| Bookshelf (recent + progress) | **Easy** | Driven entirely by DB we already have |
| Page-flip transition (3D leaf, transform-only) | **Moderate** | CSS rotateY on a cloned face; zoom-independent; lock nav during flip |
| Shader page-curl effect | **Difficult, low value** | WebGL territory; **cut from roadmap** |
| Reduced-motion support | **Easy** | One setting + `prefers-reduced-motion` default |
| Password-protected PDFs | **Easy–Moderate** | PDFium supports unlock; needs a small dialog |
| Scanned PDFs | **Easy (detect) / Difficult (OCR)** | Detect + notice in MVP; OCR stays out |
| Malformed PDFs | **Moderate** | PDFium is forgiving; wrap failures in friendly errors |
| Offline dictionary lookup | **Moderate** | DB prep is the bulk of the work; UI is small |
| Vocabulary collection + CSV export | **Easy–Moderate** | Once dictionary exists |
| Cloud translation | **High-risk (privacy/cost)** | Opt-in only, Phase 3, maybe never |
| Linux/macOS ports | **Moderate** | Tauri + PDFium prebuilts exist for all three; test matrix grows |

---

## 6. Risk register

| # | Risk | Type | Likelihood | Impact | Mitigation |
|---|---|---|---|---|---|
| R1 | PDFium DLL shipping/loading issues on user machines (wrong arch, missing VC runtime) | Technical | Medium | High | Static-link CRT build from bblanchon; bundle x64 DLL beside exe; load-time fallback error message; MSI/NSIS installer |
| R2 | Text-layer misalignment on odd PDFs (rotated pages, unusual encodings) | Technical | Medium | Medium | Derive all overlay geometry from PDFium's own char rects; rotation-aware transform; known limitation note |
| R3 | Selection feels "webby" (laggy) | UX | Low–Medium | High | Text layer is plain DOM; no per-keystroke IPC; selection handled fully client-side, only *commit* crosses IPC |
| R4 | Memory bloat on huge documents | Performance | Medium | Medium | Hard LRU cap; bitmap pooling; never keep full-res beyond ±2 pages |
| R5 | Webview font/animation inconsistency across WebView2 versions | UX | Low | Low | Bundle fonts; CSS `steps()` animations; test on oldest supported WebView2 |
| R6 | Scope creep into game territory | Product | Medium | High | The discipline line in §2-D; every UI element must justify itself as reading aid |
| R7 | PDFium security bugs (it parses hostile files) | Security | Medium | High | Track bblanchon releases monthly; auto-update mechanism in Tauri (built-in updater); PDFium is Chromium-hardened and sandboxing the parser is a documented Phase-2 hardening option |
| R8 | Dictionary data license (CC BY-SA) attribution | Licensing | Low | Low | Ship attribution file; WordNet fallback is BSD-like |
| R9 | Privacy expectations (a "private" app phoning home) | Privacy | Low | High | Zero network calls in MVP; updater checks are the only traffic and are disclosed + disableable |
| R10 | Two-language (TS+Rust) complexity slows iteration | Process | Medium | Low | Thin, typed IPC; frontend is deliberately dumb; mockup-first workflow (this doc) |
| R11 | Scanned-PDF users think app is broken | UX | Medium | Medium | The gentle notice (§4) + per-book badge |
| R12 | Animation causes perceived lag on page turn | Performance | Low | Medium | Animation never gates rendering: target page is already cached; transition is transform-only (no repaint) |

---

## 7. MVP specification

### Scope (Phase 1)

**Reader**
- Open PDF via: file picker, drag-drop onto window, "recently read" shelf.
- Page mode navigation: buttons, scroll wheel, ←/→ keys, PageUp/PageDown.
  (Justification for the only keys: they are discoverable — shown as tooltips —
  and map to muscle memory from every reader ever.)
- Zoom: buttons + Ctrl+wheel, 25%–400%, visible % readout, fit-width,
  fit-page. Zoom controls show tooltips with the shortcut — no hidden system.
- Themes: Rainy Night (dark, default) / Overcast Morning (light); instant
  token swap; persisted.
- Motion: Full / Reduced / Off; defaults from OS `prefers-reduced-motion`.

**Bookmarks**
- Ribbon toggle button in footer (and on page edge hover zone).
- 3-step settle animation (Full motion), instant in Reduced/Off.
- Colors: lavender default; teal/sage/rose selectable in bookmark drawer.
- Drawer: list of bookmarks for the open book (page, auto-caption = first
  line of page text, optional user label), click to jump, right-click/X to
  remove (slide-up animation).

**Text & highlights**
- Text-layer selection: drag, double-click word.
- Selection popup (small, pixel-styled): 3 highlight colors + clear.
- Highlights persist; clicking a highlight offers "remove".
- Highlight navigation: prev/next highlight buttons in footer overflow menu
  (keeps the bar minimal).

**Persistence**
- Per-book: last page, zoom mode, bookmarks, highlights — restored on open.
- DB: SQLite sidecar; PDFs never written to.

**Graceful degradation**
- Scanned PDF: one-line notice bar ("Scanned document — text selection
  unavailable"), dismissal remembered per document.
- Corrupt/encrypted: friendly dialog; password prompt for encrypted files.

**Explicitly NOT in MVP:** dictionary, vocabulary, continuous-scroll mode,
two-page spread, notes, sounds, shelf customization, annotations export,
auto-updater (manual releases first), any network call.

### Definition of done for MVP

1. Cold open of a 300-page PDF → first page visible < 500 ms on dev machine.
2. Page turns cached: next-page render already resident ≥90% of the time.
3. Scroll/keys never block UI thread (no frame > 33 ms during navigation).
4. Select → highlight → close → reopen: highlight and exact position restored.
5. Ribbon interaction feels good with motion on, and is instant with motion off.
6. Zero network traffic (verified via firewall/proxy during testing).

---

## 8. Development roadmap

Milestones are dependency-ordered; each has a verification gate, no dates.

**M0 — Skeleton (foundation)**
Tauri v2 scaffold; Rust core module layout; load PDFium DLL; render page 1
of a test PDF to canvas; theme token system in place.
*Gate:* real PDF page on screen in dev build.

**M1 — Reading core**
Navigation, page-mode, zoom + buckets, render thread pool + LRU cache,
fit-width/page, footer bar, position persistence (SQLite).
*Gate:* MVP criteria 1–3 on a 300-page real-world PDF.

**M2 — Text layer**
Extraction pipeline, selection overlay, misalignment fixes, scanned-PDF
notice, encrypted-PDF prompt.
*Gate:* selection pixel-accurate on a test corpus (multi-column, rotated,
CJK sample).

**M3 — Highlights & bookmarks**
Selection popup, highlight persistence, ribbon interaction + drawer,
motion settings honored.
*Gate:* MVP criteria 4–5; full loop demo to yourself feels satisfying.

**M4 — Shelf & polish**
Bookshelf view with spines + progress strips, recent files, window scene
(window/rain, respecting motion setting), light theme, settings screen.
*Gate:* all MVP criteria incl. 6; design review against this doc.

**M5 — Hardening & release**
Installer, crash handling, PDFium update process, perf pass, accessibility
pass (focus states, contrast).
*Gate:* clean install on a fresh Windows VM; dogfood one full book.

**Phase 2 (after M5, re-evaluate):** continuous scroll, two-page spread,
labels/notes, themes pack, dictionary spike (kaikki→SQLite prototype,
double-click lookup popup, offline only).

**Phase 3:** vocabulary notebook + CSV export, shelf customization,
auto-updater, Linux/macOS builds, PDF-embedded annotation export.

---

## Appendix — verified sources

- pdfium-render crate: https://crates.io/crates/pdfium-render (0.8.x, maintained)
- PDFium prebuilt binaries: https://github.com/bblanchon/pdfium-binaries (actively released)
- PDFium license: BSD-3-Clause (Chromium project)
- Tauri v2: stable, MIT/Apache — https://v2.tauri.app
- hayro (Rust-native PDF, promising, young): https://github.com/LaurenzV/hayro
- MuPDF license: AGPL v3 / commercial — https://mupdf.com
- Offline dictionary data: https://kaikki.org (CC BY-SA 3.0), WordNet (princeton.edu, BSD-like)
- Argos Translate (offline translation, MIT): https://github.com/argosopentech/argos-translate
