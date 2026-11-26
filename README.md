# Hearthside Reader

A cozy pixel-art desktop PDF reader — SumatraPDF's speed and simplicity,
wrapped in a calm, retro reading-room atmosphere. Rust-centered, local-first,
no accounts, no tracking.

> Status: **design phase** — interactive UI mockup + technical research.
> No application code yet. See `docs/research.md` for the full plan.

## What's here

| Path | What it is |
|---|---|
| `mockup/index.html` | Self-contained interactive UI mockup (design prototype, throwaway code) |
| `docs/research.md` | Research & architecture report: stack decisions, feasibility, risks, MVP spec, roadmap |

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
no internet needed for the mockup; only the pixel font loads from a CDN.
- **Bookmark:** ribbon button toggles; list button opens the bookmark drawer
- **Highlight:** select text on the page → color popup; click a highlight to remove
- **Title bar:** theme (dark/light) and motion (full/reduced/off) toggles

## Planned stack

Tauri v2 (Rust core) · PDFium via `pdfium-render` · SQLite sidecar storage.
Rationale and alternatives are in `docs/research.md` §4.

## Workflow

- `main` is always in a working state
- New work happens on branches: `feature/...`, `fix/...`
- Bugs are tracked as GitHub **issues** and closed by the PR that fixes them
- Changes land via **pull requests**, even small ones
